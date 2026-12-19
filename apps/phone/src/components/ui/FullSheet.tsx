import { createContext, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { Platform, Pressable, StyleSheet, useWindowDimensions, View, type ViewInstance, type LayoutChangeEvent } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, {
  cancelAnimation,
  runOnJS,
  useAnimatedReaction,
  useAnimatedScrollHandler,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  withTiming,
  type ScrollHandlerProcessed,
  type SharedValue,
} from "react-native-reanimated";
import { useCoverFocus } from "./coverFocus";
import { useReduceMotion } from "./contrast";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { backgroundScale, draggedOffset, fullSheetStyle, sheetDismisses, sheetProgress } from "../../lib/sheetDrag";
import { androidSheetLayout, GLASS_SHEET_TOP_GAP, sheetSideInsets } from "../../lib/sheetFrame";
import { initialPresence, presenceSettled, presenceShown, presenceTarget } from "../../lib/sheetPresence";
import { reducedFade, reducedMotionMs, tabsMotion, velocityTowards } from "./motion";
import { screenCornerRadius } from "../../state/app/displayCorner";
import { useTheme } from "./theme";
import { floatingPanelLayout, sheetInk, sheetLayout, smoothCorners, tabsLayout } from "./tokens";
import { MenuFrostProvider } from "./Menu";
import { useDesign } from "./design";
import { withAlpha } from "../../lib/color";
import { MATERIAL_STATE } from "./materialRoles";
import { useMaterialTheme } from "./materialTheme";
import { materialDuration, materialMotion, materialMove, materialShape, materialSize } from "./materialTokens";
import { FabricCatchUp } from "./FabricCatchUp";
import { beginInteraction, INTERACTION_WINDOW_MS, interactionPerfEnabled } from "../../state/app/interactionPerf";

const SHEET_REDUCED_MS = reducedMotionMs(tabsMotion.sheetReduced);

const HIDE_FALLBACK_MS = 900;
const DRAG_SLOP = 12;

type ListProps = {
  onScroll: ScrollHandlerProcessed<Record<string, unknown>>;
  onLayout: (event: LayoutChangeEvent) => void;
  scrollEventThrottle: number;
};

type SheetFrame = { top: number; fullScreen: boolean; scrollTop: SharedValue<number>; list: (refreshesOnPull: boolean) => ListProps };

const SheetFrameContext = createContext<SheetFrame | null>(null);

export const useSheetFrame = (): SheetFrame | null => useContext(SheetFrameContext);

export const SheetHiddenContext = createContext(false);

type Props<T extends string> = { sheet: T | null; progress: SharedValue<number>; onDismiss: () => void; fullScreenSheet?: T | null; dragEnabled?: boolean; warm?: T | null; children: (shown: T) => ReactNode };

export function FullSheet<T extends string>({ sheet, progress, onDismiss, fullScreenSheet = null, dragEnabled = true, warm = null, children }: Props<T>) {
  const insets = useSafeAreaInsets();
  const window = useWindowDimensions();
  const reduceMotion = useReduceMotion();
  const material = useDesign() === "material";
  const { scheme } = useMaterialTheme();
  const presence = useRef(initialPresence(sheet));
  const shown = sheet ?? presenceShown(presence.current);
  const drawn = shown ?? warm;
  const sheetView = useRef<ViewInstance>(null);
  useCoverFocus(sheetView, sheet === "settings");
  const fullScreen = material && shown !== null && shown === fullScreenSheet;
  const { docked, compactFrame } = androidSheetLayout(window.width, insets.left, insets.right, material ? undefined : floatingPanelLayout.inset);
  const bounded = Platform.OS === "android" && docked && drawn !== fullScreenSheet;
  const sideInsets = bounded ? sheetSideInsets(window.width, compactFrame) : { left: insets.left, right: insets.right };
  const topGap = bounded ? (material ? materialSize.topAppBar : GLASS_SHEET_TOP_GAP) : (material ? 0 : sheetLayout.iPhoneTopGap);
  const top = fullScreen ? 0 : insets.top + topGap;
  const bottomCorner = material ? 0 : screenCornerRadius(tabsLayout.displayCornerRadius);
  const enter = fullScreen ? materialMotion.sharedAxisIn : materialMotion.sheetEnter;
  const exit = fullScreen ? materialMotion.sharedAxisOut : materialMotion.sheetExit;
  const [, redraw] = useState(0);
  const initialHeight = Math.max(1, window.height - top);
  const height = useSharedValue(initialHeight);
  const offset = useSharedValue(sheet ? 0 : initialHeight);
  const fade = useSharedValue(sheet ? 1 : 0);
  const dragFrom = useSharedValue(0);
  const panActive = useSharedValue(false);
  const releaseSpeed = useSharedValue<number | null>(null);
  const closing = useSharedValue(sheet === null);
  const scrollTop = useSharedValue(0);
  const touch = useSharedValue({ x: 0, y: 0, inList: false });
  const listTop = useSharedValue(0);
  const listPulls = useSharedValue(false);
  const framedFullScreen = useRef(fullScreen);
  const resize = (next: number) => {
    height.value = next;
    if (presence.current.mounted === null) offset.value = next;
  };
  useEffect(() => {
    resize(Math.max(1, window.height - top));
  }, [window.height, top]);

  useEffect(() => {
    const step = presenceTarget(presence.current, sheet);
    presence.current = step.presence;
    if (step.motion === "none") return;
    if (step.motion === "in") {
      closing.value = false;
      scrollTop.value = 0;
      const changesFrame = framedFullScreen.current !== fullScreen;
      framedFullScreen.current = fullScreen;
      releaseSpeed.value = null;
      if (reduceMotion) {
        if (step.fromHidden) offset.value = 0;
        else if (offset.value !== 0) offset.value = withTiming(0, reducedFade(SHEET_REDUCED_MS));
        fade.value = withTiming(1, reducedFade(SHEET_REDUCED_MS));
      } else {
        fade.value = 1;
        cancelAnimation(offset);
        if (step.fromHidden) offset.value = height.value;
        else if (changesFrame) offset.value = fullScreen ? 0 : height.value;
        offset.value = material ? materialMove(0, enter.easing, enter.durationMs) : withSpring(0, tabsMotion.sheetRise);
      }
      return;
    }
    closing.value = true;
    const generation = step.presence.generation;
    const settle = (finished: boolean) => {
      const next = presenceSettled(presence.current, generation, finished);
      if (next === presence.current) return;
      presence.current = next;
      fade.value = 0;
      redraw((count) => count + 1);
    };
    const settled = (finished?: boolean) => {
      "worklet";
      runOnJS(settle)(finished === true);
    };
    const speed = releaseSpeed.value;
    releaseSpeed.value = null;
    cancelAnimation(offset);
    if (reduceMotion) fade.value = withTiming(0, reducedFade(SHEET_REDUCED_MS), settled);
    else if (material && speed === null) offset.value = materialMove(height.value, exit.easing, exit.durationMs, settled);
    else offset.value = withSpring(height.value, { ...tabsMotion.sheetDismiss, velocity: speed ?? 0 }, settled);
    const fallback = setTimeout(() => settle(true), HIDE_FALLBACK_MS);
    return () => clearTimeout(fallback);
  }, [sheet]);

  useEffect(() => {
    if (framedFullScreen.current === fullScreen) return;
    framedFullScreen.current = fullScreen;
    if (presence.current.target !== null) offset.value = 0;
  }, [fullScreen]);

  useAnimatedReaction(
    () => sheetProgress(offset.value, height.value) * fade.value,
    (now) => {
      progress.value = now;
    },
  );

  const probesFrames = interactionPerfEnabled();
  const drag = useMemo(
    () =>
      Gesture.Pan()
        .withTestId("fullSheetDrag")
        .enabled(dragEnabled && !fullScreen)
        .manualActivation(true)
        .onTouchesDown((event) => {
          const first = event.allTouches[0];
          if (first) touch.value = { x: first.absoluteX, y: first.absoluteY, inList: first.absoluteY - top - offset.value >= listTop.value };
        })
        .onTouchesMove((event, manager) => {
          const first = event.allTouches[0];
          if (!first) return;
          const dx = first.absoluteX - touch.value.x;
          const dy = first.absoluteY - touch.value.y;
          if (Math.abs(dx) > DRAG_SLOP && Math.abs(dx) > Math.abs(dy)) manager.fail();
          else if (dy < -DRAG_SLOP) manager.fail();
          else if (dy > DRAG_SLOP && dy > Math.abs(dx)) {
            if (!touch.value.inList || (scrollTop.value <= 0 && !listPulls.value)) manager.activate();
            else manager.fail();
          }
        })
        .onStart(() => {
          if (closing.value) return;
          panActive.value = true;
          cancelAnimation(offset);
          dragFrom.value = offset.value;
          if (probesFrames) runOnJS(beginInteraction)("sheet drag", INTERACTION_WINDOW_MS.sheetDrag);
        })
        .onUpdate((event) => {
          if (closing.value || !panActive.value) return;
          offset.value = draggedOffset(dragFrom.value, event.translationY, height.value);
        })
        .onEnd((event, success) => {
          if (!success || !panActive.value) return;
          panActive.value = false;
          if (closing.value) return;
          if (sheetDismisses(offset.value, height.value, event.velocityY)) {
            releaseSpeed.value = velocityTowards(offset.value, height.value, event.velocityY);
            runOnJS(onDismiss)();
          } else {
            const velocity = velocityTowards(offset.value, 0, event.velocityY);
            offset.value = reduceMotion ? withTiming(0, reducedFade(SHEET_REDUCED_MS)) : withSpring(0, { ...tabsMotion.sheetRise, velocity });
          }
        })
        .onFinalize((_event, success) => {
          if (success || !panActive.value) return;
          panActive.value = false;
          if (closing.value) return;
          if (offset.value !== 0) {
            if (reduceMotion) offset.value = withTiming(0, reducedFade(SHEET_REDUCED_MS));
            else offset.value = material ? materialMove(0, "standard", materialDuration.short4) : withSpring(0, tabsMotion.sheetRise);
          }
        }),
    [onDismiss, top, material, fullScreen, dragEnabled, probesFrames, reduceMotion],
  );

  const onListScroll = useAnimatedScrollHandler((event) => {
    scrollTop.value = event.contentOffset.y;
  });

  const frame = useMemo<SheetFrame>(
    () => ({
      top,
      fullScreen,
      scrollTop,
      list: (refreshesOnPull) => ({
        scrollEventThrottle: 1,
        onScroll: onListScroll,
        onLayout: (event) => {
          listTop.value = event.nativeEvent.layout.y;
          listPulls.value = refreshesOnPull;
        },
      }),
    }),
    [top, fullScreen, onListScroll, scrollTop],
  );

  const scrim = useAnimatedStyle(() => ({ opacity: fullScreen ? 0 : progress.value }));
  const slide = useAnimatedStyle(() => fullSheetStyle(offset.value, height.value, fade.value, fullScreen, reduceMotion));
  const sheetMotionNow = () => {
    "worklet";
    return offset.value;
  };
  if (!drawn) return null;
  return (
    <View style={StyleSheet.absoluteFill} pointerEvents={sheet ? "auto" : "none"} collapsable={false} importantForAccessibility={sheet ? "auto" : "no-hide-descendants"} accessibilityElementsHidden={!sheet}>
      {sheet ? <FabricCatchUp motion={sheetMotionNow} testID="fullSheetFabricCatchUp" /> : null}
      <Animated.View style={[StyleSheet.absoluteFill, material ? { backgroundColor: withAlpha(scheme.scrim, MATERIAL_STATE.scrim) } : styles.scrim, scrim]} accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
        {bounded && sheet ? <Pressable style={StyleSheet.absoluteFill} onPress={onDismiss} /> : null}
      </Animated.View>
      <GestureDetector gesture={drag}>
        <Animated.View
          ref={sheetView}
          testID="fullSheet"
          accessibilityViewIsModal
          onLayout={(event) => {
            resize(Math.max(1, event.nativeEvent.layout.height));
          }}
          style={[
            styles.sheet,
            fullScreen
              ? { top, left: 0, right: 0, borderTopLeftRadius: 0, borderTopRightRadius: 0, borderBottomLeftRadius: 0, borderBottomRightRadius: 0, backgroundColor: scheme.surfaceContainer }
              : { top, ...sideInsets, borderBottomLeftRadius: bottomCorner, borderBottomRightRadius: bottomCorner },
            material && !fullScreen ? { borderTopLeftRadius: materialShape.extraLarge, borderTopRightRadius: materialShape.extraLarge, backgroundColor: scheme.surfaceContainerLow } : null,
            slide,
          ]}
        >
          <SheetFrameContext.Provider value={frame}>
            <SheetHiddenContext.Provider value={shown === null}>
              <MenuFrostProvider value={null}>{children(drawn)}</MenuFrostProvider>
            </SheetHiddenContext.Provider>
          </SheetFrameContext.Provider>
        </Animated.View>
      </GestureDetector>
    </View>
  );
}

export function SheetBackground({ progress, children }: { progress: SharedValue<number>; children: ReactNode }) {
  const theme = useTheme();
  const material = useDesign() === "material";
  const reduceMotion = useReduceMotion();
  const shrink = useAnimatedStyle(() => ({ transform: [{ scale: material || reduceMotion ? 1 : backgroundScale(progress.value) }] }));
  const corners = useAnimatedStyle(() => ({ borderRadius: !material && progress.value > 0 ? sheetLayout.backgroundRadius : 0 }));
  return (
    <View style={[StyleSheet.absoluteFill, { backgroundColor: theme.canvas }]}>
      <Animated.View style={[StyleSheet.absoluteFill, styles.clip, corners, shrink]}>{children}</Animated.View>
    </View>
  );
}

const styles = StyleSheet.create({
  scrim: { backgroundColor: sheetInk.scrim },
  sheet: {
    position: "absolute",
    left: 0,
    right: 0,
    bottom: 0,
    overflow: "hidden",
    borderTopLeftRadius: sheetLayout.radius,
    borderTopRightRadius: sheetLayout.radius,
  },
  clip: { overflow: "hidden", ...smoothCorners },
});
