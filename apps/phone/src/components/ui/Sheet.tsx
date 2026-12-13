import { createContext, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type RefObject } from "react";
import { Platform, Pressable, StyleSheet, useWindowDimensions, View, type ScrollViewProps, type ViewInstance } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, {
  cancelAnimation,
  runOnJS,
  useAnimatedRef,
  useAnimatedScrollHandler,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  withTiming,
  type SharedValue,
} from "react-native-reanimated";
import { haptic } from "../../state/app/haptics";
import {
  clampedProgress,
  trayDragDismisses,
  trayDragOffset,
  trayDragTranslation,
  trayVelocity,
} from "../../lib/trayMotion";
import { floatingSheetHalfRest, floatingSheetScale, floatingSheetTravel, halfSheetPosition, sheetDetentAfterDrag, sheetHalfRest } from "../../lib/sheetDetent";
import { androidSheetLayout, GLASS_SHEET_TOP_GAP, sheetSideInsets } from "../../lib/sheetFrame";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useCoverFocus } from "./coverFocus";
import { reducedFade, reducedMotionMs, tabsMotion, trayMotion, velocityTowards } from "./motion";
import { useTheme } from "./theme";
import { concentricRadius, floatingPanelLayout, floatingSheetLayout, menuLayout, sheetInk, tabsLayout } from "./tokens";
import { screenCornerRadius } from "../../state/app/displayCorner";
import { useReduceMotion, useScreenReader } from "./contrast";
import { MenuFrostProvider } from "./Menu";
import { useDesign } from "./design";
import { MaterialSheet } from "./MaterialSurfaces";
import { closingGate } from "./ModalOverlay";
import { dismissWords } from "../../lib/sharedWords";
import { FabricCatchUp } from "./FabricCatchUp";

const SHEET_REDUCED_MS = reducedMotionMs(trayMotion.reduced);
const SHEET_SETTLE = { ...trayMotion.settle, overshootClamping: true };

const HIDE_FALLBACK_MS = 900;
const DIM_TRAVEL_RADII = 8;
const AT_TOP_SLOP = 0.5;
const FLOATING_BOTTOM_RADIUS = concentricRadius(screenCornerRadius(tabsLayout.displayCornerRadius), floatingSheetLayout.inset);

export const sheetMaxHeight = (height: number, safeTop: number) => Math.max(height - safeTop - menuLayout.sheetTopGap, 0);

export const floatingSheetMaxHeight = (height: number, safeTop: number) => Math.max(height - safeTop - floatingSheetLayout.topGap, 0);

export const sheetPullTranslation = (translationY: number, scrolls: boolean, atTop: boolean) => {
  "worklet";
  if (!scrolls) return translationY;
  return atTop && translationY > 0 ? translationY : 0;
};

export const sheetPullOffset = (translationY: number, scrolls: boolean, atTop: boolean) => {
  "worklet";
  return trayDragOffset(sheetPullTranslation(translationY, scrolls, atTop));
};

export type SheetScroll = { native: ReturnType<typeof Gesture.Native>; atTop: SharedValue<boolean>; scrolls: SharedValue<boolean>; locked?: boolean };

export const SheetScrollContext = createContext<SheetScroll | null>(null);

export function SheetScrollView({ children, onLayout, onContentSizeChange, scrollEnabled, topFor, ...rest }: ScrollViewProps & { topFor?: number }) {
  const sheet = useContext(SheetScrollContext);
  const [frame, setFrame] = useState({ view: 0, content: 0 });
  const listRef = useAnimatedRef<Animated.ScrollView>();
  const locked = sheet?.locked ?? false;
  useEffect(() => {
    if (!locked || !sheet) return;
    listRef.current?.scrollTo({ y: 0, animated: true });
    sheet.atTop.value = true;
  }, [locked]);
  useLayoutEffect(() => {
    if (topFor === undefined) return;
    listRef.current?.scrollTo({ y: 0, animated: false });
    if (sheet) sheet.atTop.value = true;
  }, [topFor]);
  useEffect(() => {
    if (sheet) sheet.scrolls.value = frame.content > frame.view + AT_TOP_SLOP;
  }, [sheet, frame]);
  useEffect(
    () => () => {
      if (sheet) sheet.scrolls.value = false;
    },
    [sheet],
  );
  const onScroll = useAnimatedScrollHandler((event) => {
    if (sheet) sheet.atTop.value = event.contentOffset.y <= AT_TOP_SLOP;
  });
  const list = (
    <Animated.ScrollView bounces={false} overScrollMode="never"
      {...rest}
      ref={listRef}
      scrollEnabled={locked ? false : scrollEnabled}
      scrollEventThrottle={16}
      onScroll={onScroll}
      onLayout={(event) => {
        onLayout?.(event);
        const view = event.nativeEvent.layout.height;
        setFrame((was) => (was.view === view ? was : { ...was, view }));
      }}
      onContentSizeChange={(width, content) => {
        onContentSizeChange?.(width, content);
        setFrame((was) => (was.content === content ? was : { ...was, content }));
      }}
    >
      {children}
    </Animated.ScrollView>
  );
  return sheet ? <GestureDetector gesture={sheet.native}>{list}</GestureDetector> : list;
}

export function usePresence(open: boolean): {
  mounted: boolean;
  hidden: () => void;
} {
  const [mounted, setMounted] = useState(open);
  useEffect(() => {
    if (open) setMounted(true);
  }, [open]);
  return { mounted: open || mounted, hidden: () => setMounted(false) };
}

type Props = {
  open: boolean;
  onDismiss: () => void;
  onBack?: () => void;
  onHidden: () => void;
  fill?: string;
  onTapAway?: () => void;
  halfOpen?: boolean;
  grabber?: boolean;
  floating?: boolean;
  adaptOnWideWindows?: boolean;
  onExpand?: () => void;
  onShown?: () => void;
  catchUpPingMs?: number;
  contentHeight?: number;
  children: ReactNode;
};

export function Sheet(props: Props) {
  return useDesign() === "material" ? <MaterialSheet open={props.open} onDismiss={props.onDismiss} onTapAway={props.onTapAway} onBack={props.onBack} onHidden={props.onHidden} adaptOnWideWindows={props.adaptOnWideWindows}>{props.children}</MaterialSheet> : <ClassicSheet {...props} />;
}

function ClassicSheet({ open, onDismiss, onHidden, fill, onTapAway, halfOpen: wantsHalf, grabber: wantsGrabber = false, floating = false, adaptOnWideWindows = true, onExpand, onShown, catchUpPingMs, contentHeight, children }: Props) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const { height, width } = useWindowDimensions();
  const { docked, compactFrame } = androidSheetLayout(width, insets.left, insets.right, floatingPanelLayout.inset);
  const bounded = Platform.OS === "android" && adaptOnWideWindows && docked;
  const sideInsets = bounded ? sheetSideInsets(width, compactFrame) : { left: insets.left, right: insets.right };
  const halfOpen = wantsHalf ?? floating;
  const floatScale = bounded ? 1 : floatingSheetScale(width - insets.left - insets.right, floatingSheetLayout.inset);
  const shown = useSharedValue(0);
  const panel = useRef<ViewInstance>(null);
  useCoverFocus(panel, open);
  const sheetHeight = useSharedValue(height);
  const drag = useSharedValue(0);
  const releaseSpeed = useSharedValue(0);
  const reduceMotion = useReduceMotion();
  const screenReader = useScreenReader();
  const atTop = useSharedValue(true);
  const scrolls = useSharedValue(false);
  const native = useMemo(() => Gesture.Native(), []);
  const grabber = menuLayout.sheetGrabber ?? (halfOpen || wantsGrabber ? menuLayout.halfSheetGrabber : null);
  const grabberRoom = menuLayout.sheetGrabber ? 0 : grabber ? grabber.top + grabber.height : 0;
  const tallest = bounded ? Math.max(height - insets.top - GLASS_SHEET_TOP_GAP, 0) : floating ? floatingSheetMaxHeight(height, insets.top) : sheetMaxHeight(height, insets.top);
  const settled = contentHeight === undefined || (!halfOpen && !floating) ? tallest : Math.min(tallest, contentHeight + insets.bottom + (floating ? 0 : grabberRoom));
  const halfRestNow = !halfOpen || screenReader ? 0 : floating ? floatingSheetHalfRest(settled, height, floatingSheetLayout.halfShare, floatScale) : sheetHalfRest(settled, height);
  const halfRest = useSharedValue(halfRestNow);
  const rest = useSharedValue(halfRestNow);
  const presentationTravel = () => {
    "worklet";
    return floating ? floatingSheetTravel(sheetHeight.value, rest.value + drag.value, halfRest.value, floatingSheetLayout.inset) : sheetHeight.value;
  };
  const startedFull = useSharedValue(halfRestNow === 0);
  const committedFull = useSharedValue(halfRestNow === 0);
  const [full, setFull] = useState(halfRestNow === 0);
  const scroll = useMemo<SheetScroll>(() => ({ native, atTop, scrolls, locked: !full }), [native, full]);
  const reached = (nowFull: boolean) => {
    setFull(nowFull);
    if (nowFull) onExpand?.();
  };
  useEffect(() => {
    halfRest.value = halfRestNow;
    if (!full || halfRestNow === 0) {
      cancelAnimation(rest);
      rest.value = halfRestNow;
      committedFull.value = halfRestNow === 0;
      setFull(halfRestNow === 0);
    }
  }, [halfRestNow]);
  useEffect(() => {
    cancelAnimation(shown);
    if (open) {
      drag.value = 0;
      cancelAnimation(rest);
      rest.value = halfRest.value;
      committedFull.value = halfRest.value === 0;
      setFull(halfRest.value === 0);
      atTop.value = true;
      const arrived = (finished?: boolean) => {
        "worklet";
        if (finished && onShown) runOnJS(onShown)();
      };
      shown.value = reduceMotion
        ? withTiming(
            1,
            reducedFade(SHEET_REDUCED_MS),
            arrived,
          )
        : withSpring(1, tabsMotion.sheetIn, arrived);
      return;
    }
    const hidden = (finished?: boolean) => {
      "worklet";
      if (finished) runOnJS(onHidden)();
    };
    shown.value = reduceMotion
      ? withTiming(
          0,
          reducedFade(SHEET_REDUCED_MS),
          hidden,
        )
      : withSpring(0, { ...tabsMotion.sheetOut, velocity: -releaseSpeed.value / Math.max(presentationTravel(), 1) }, hidden);
    releaseSpeed.value = 0;
    const fallback = setTimeout(onHidden, HIDE_FALLBACK_MS);
    return () => clearTimeout(fallback);
  }, [open]);
  const panActive = useSharedValue(false);
  const grabbed = useSharedValue(0);
  const pull = Gesture.Pan()
    .withTestId("sheetDrag")
    .enabled(open)
    .activeOffsetY([-12, 12])
    .failOffsetX([-24, 24])
    .simultaneousWithExternalGesture(native)
    .onStart(() => {
      panActive.value = true;
      cancelAnimation(rest);
      cancelAnimation(drag);
      if (!reduceMotion && shown.value < 1) {
        cancelAnimation(shown);
        const rising = (1 - shown.value) * presentationTravel();
        shown.value = 1;
        if (halfRest.value === 0 || rest.value <= AT_TOP_SLOP) drag.value += rising;
        else rest.value += rising;
      }
      startedFull.value = rest.value <= AT_TOP_SLOP;
      grabbed.value = halfRest.value === 0 || startedFull.value ? trayDragTranslation(drag.value) : 0;
    })
    .onUpdate((event) => {
      if (halfRest.value === 0 || startedFull.value) {
        const pulled =
          scrolls.value && grabbed.value > 0 && event.translationY < 0
            ? Math.max(grabbed.value + event.translationY, 0) - grabbed.value
            : sheetPullTranslation(event.translationY, scrolls.value, atTop.value);
        drag.value = trayDragOffset(grabbed.value + pulled);
        return;
      }
      drag.value = halfSheetPosition(rest.value, event.translationY) - rest.value;
    })
    .onEnd((event, success) => {
      if (!success) return;
      panActive.value = false;
      const base = grabbed.value;
      grabbed.value = 0;
      if (halfRest.value > 0) {
        if (startedFull.value && scrolls.value && drag.value <= 0) {
          const to = committedFull.value ? 0 : halfRest.value;
          if (rest.value !== to) {
            rest.value = reduceMotion
              ? withTiming(to, reducedFade(SHEET_REDUCED_MS))
              : withSpring(to, SHEET_SETTLE);
          }
          return;
        }
        const position = rest.value + drag.value;
        const target = sheetDetentAfterDrag(position, event.velocityY, halfRest.value, sheetHeight.value - halfRest.value);
        if (target === "dismiss") {
          releaseSpeed.value = Math.max(event.velocityY, 0);
          runOnJS(onDismiss)();
          return;
        }
        const to = target === "full" ? 0 : halfRest.value;
        const rawVelocity = position < 0 ? trayVelocity(trayDragTranslation(position), event.velocityY) : event.velocityY;
        const velocity = velocityTowards(position, to, rawVelocity);
        rest.value = position;
        drag.value = 0;
        rest.value = reduceMotion
          ? withTiming(to, reducedFade(SHEET_REDUCED_MS))
          : withSpring(to, { ...SHEET_SETTLE, velocity });
        const nextFull = to === 0;
        if (nextFull !== committedFull.value) {
          committedFull.value = nextFull;
          haptic("land");
          runOnJS(reached)(nextFull);
        }
        return;
      }
      const pulled =
        scrolls.value && base > 0 && event.translationY < 0
          ? Math.max(base + event.translationY, 0) - base
          : sheetPullTranslation(event.translationY, scrolls.value, atTop.value);
      const translation = base + pulled;
      const speed = pulled === 0 ? 0 : event.velocityY;
      if ((!scrolls.value || drag.value > 0) && trayDragDismisses(translation, speed, sheetHeight.value)) {
        releaseSpeed.value = Math.max(speed, 0);
        runOnJS(onDismiss)();
        return;
      }
      const rawVelocity = trayVelocity(translation, speed);
      const velocity = velocityTowards(drag.value, 0, rawVelocity);
      if (drag.value === 0 && velocity === 0) return;
      drag.value = reduceMotion
        ? withTiming(0, reducedFade(SHEET_REDUCED_MS))
        : withSpring(0, { ...SHEET_SETTLE, velocity });
    })
    .onFinalize((_event, success) => {
      if (success || !panActive.value) return;
      panActive.value = false;
      grabbed.value = 0;
      if (halfRest.value > 0) {
        const position = rest.value + drag.value;
        const to = committedFull.value ? 0 : halfRest.value;
        rest.value = position;
        drag.value = 0;
        if (rest.value !== to) {
          rest.value = reduceMotion
            ? withTiming(to, reducedFade(SHEET_REDUCED_MS))
            : withSpring(to, SHEET_SETTLE);
        }
        return;
      }
      if (drag.value !== 0) {
        drag.value = reduceMotion
          ? withTiming(0, reducedFade(SHEET_REDUCED_MS))
          : withSpring(0, SHEET_SETTLE);
      }
    });
  const dim = useAnimatedStyle(() => ({
    opacity:
      Math.min(Math.max(shown.value, 0), 1) *
      (1 -
        clampedProgress(rest.value + drag.value - halfRest.value, menuLayout.sheetRadius * DIM_TRAVEL_RADII)),
  }));
  const slide = useAnimatedStyle(() => {
    if (reduceMotion) return { opacity: Math.min(Math.max(shown.value, 0), 1), transform: [{ translateY: rest.value + drag.value }] };
    return { opacity: 1, transform: [{ translateY: (1 - shown.value) * sheetHeight.value + rest.value + drag.value }] };
  }, [reduceMotion]);
  const sheetMotionNow = () => {
    "worklet";
    return (reduceMotion ? 0 : (1 - shown.value) * presentationTravel()) + rest.value + drag.value;
  };
  const dimLayer = (
    <Animated.View style={[StyleSheet.absoluteFill, dim]}>
      <Pressable
        accessibilityLabel={dismissWords.close}
        style={[StyleSheet.absoluteFill, { backgroundColor: theme.trayDim }]}
        onPress={() => {
          if (menuLayout.sheetGrabber) onTapAway?.();
          onDismiss();
        }}
      />
    </Animated.View>
  );
  if (floating) {
    return (
      <View style={StyleSheet.absoluteFill} collapsable={false} {...closingGate(!open, "box-none")}>
        {open ? <FabricCatchUp motion={sheetMotionNow} testID="sheetFabricCatchUp" pingMs={catchUpPingMs} /> : null}
        {dimLayer}
        <FloatingCard
          gesture={pull}
          panel={panel}
          motion={{ shown, rest, drag, halfRest, sheetHeight }}
          reduceMotion={reduceMotion}
          scale={floatScale}
          height={settled}
          insets={{ ...sideInsets, bottom: insets.bottom }}
          fill={fill ?? (theme.dark ? sheetInk.fill.dark : sheetInk.fill.light)}
          handleInk={theme.tertiaryLabel}
          onEscape={open ? onDismiss : undefined}
        >
          <SheetScrollContext.Provider value={scroll}>
            <MenuFrostProvider value={null}>{children}</MenuFrostProvider>
          </SheetScrollContext.Provider>
        </FloatingCard>
      </View>
    );
  }
  return (
    <View
      style={StyleSheet.absoluteFill}
      collapsable={false}
      {...closingGate(!open, "box-none")}
    >
      {open ? <FabricCatchUp motion={sheetMotionNow} testID="sheetFabricCatchUp" pingMs={catchUpPingMs} /> : null}
      {dimLayer}
      <GestureDetector gesture={pull}>
        <Animated.View
          ref={panel}
          accessibilityViewIsModal
          onAccessibilityEscape={open ? onDismiss : undefined}
          onLayout={(event) => {
            sheetHeight.value = event.nativeEvent.layout.height;
          }}
          style={[
            styles.sheet,
            {
              ...(halfOpen ? { height: settled } : { maxHeight: settled }),
              paddingTop: grabberRoom,
              ...sideInsets,
              paddingBottom: insets.bottom,
              shadowColor: theme.trayShadow,
            },
            slide,
          ]}
        >
          <View testID="sheetFill" style={[StyleSheet.absoluteFill, { backgroundColor: fill ?? (theme.dark ? sheetInk.fill.dark : sheetInk.fill.light) }]} />
          <SheetScrollContext.Provider value={grabber ? scroll : null}>
            <MenuFrostProvider value={null}>{children}</MenuFrostProvider>
          </SheetScrollContext.Provider>
          {grabber ? (
            <View
              testID="sheetGrabber"
              pointerEvents="none"
              importantForAccessibility="no-hide-descendants"
              accessibilityElementsHidden
              style={[styles.grabber, { top: grabber.top, width: grabber.width, height: grabber.height, borderRadius: grabber.height / 2, marginLeft: -grabber.width / 2, backgroundColor: theme.tertiaryLabel }]}
            />
          ) : null}
        </Animated.View>
      </GestureDetector>
    </View>
  );
}

type FloatingMotion = { shown: SharedValue<number>; rest: SharedValue<number>; drag: SharedValue<number>; halfRest: SharedValue<number>; sheetHeight: SharedValue<number> };

type FloatingCardProps = {
  gesture: ReturnType<typeof Gesture.Pan>;
  panel: RefObject<ViewInstance | null>;
  motion: FloatingMotion;
  scale: number;
  height: number;
  insets: { left: number; right: number; bottom: number };
  fill: string;
  handleInk: string;
  onEscape?: () => void;
  reduceMotion: boolean;
  children: ReactNode;
};

function FloatingCard({ gesture, panel, motion: { shown, rest, drag, halfRest, sheetHeight }, scale, height, insets, fill, handleInk, onEscape, reduceMotion, children }: FloatingCardProps) {
  const card = useAnimatedStyle(() => {
    const y = rest.value + drag.value;
    const window = Math.min(y, halfRest.value);
    const lifted = halfRest.value > 0 ? clampedProgress(window, halfRest.value) : 0;
    const away = reduceMotion ? 0 : (1 - shown.value) * floatingSheetTravel(sheetHeight.value, y, halfRest.value, floatingSheetLayout.inset);
    return { opacity: reduceMotion ? Math.min(Math.max(shown.value, 0), 1) : 1, transform: [{ translateY: away + Math.max(y - halfRest.value, 0) - lifted * floatingSheetLayout.inset }, { scale: 1 - lifted * (1 - scale) }] };
  }, [reduceMotion]);
  const top = useAnimatedStyle(() => ({ transform: [{ translateY: Math.min(rest.value + drag.value, halfRest.value) }] }));
  const rows = useAnimatedStyle(() => ({ transform: [{ translateY: Math.min(rest.value + drag.value, halfRest.value) }] }));
  const bottom = useAnimatedStyle(() => ({ transform: [{ translateY: -Math.min(rest.value + drag.value, halfRest.value) }] }));
  const bottomCorners = useAnimatedStyle(() => {
    const window = Math.min(rest.value + drag.value, halfRest.value);
    const radius = (halfRest.value > 0 ? clampedProgress(window, halfRest.value) : 0) * (FLOATING_BOTTOM_RADIUS / scale);
    return { borderBottomLeftRadius: radius, borderBottomRightRadius: radius };
  });
  const handle = floatingSheetLayout.grabber;
  return (
    <GestureDetector gesture={gesture}>
      <Animated.View
        ref={panel}
        testID="floatingSheetCard"
        accessibilityViewIsModal
        onAccessibilityEscape={onEscape}
        onLayout={(event) => {
          sheetHeight.value = event.nativeEvent.layout.height;
        }}
        style={[styles.floatingCard, { height, left: insets.left, right: insets.right }, card]}
      >
        <Animated.View testID="floatingSheetTop" style={[styles.floatingTop, { height }, top]}>
          <Animated.View testID="sheetFill" style={[styles.floatingBottom, { backgroundColor: fill }, bottomCorners, bottom]}>
            <Animated.View testID="floatingSheetContent" style={[styles.floatingContent, { paddingBottom: insets.bottom }, rows]}>
              {children}
              <View
                testID="sheetGrabber"
                pointerEvents="none"
                importantForAccessibility="no-hide-descendants"
                accessibilityElementsHidden
                style={[styles.grabber, { top: handle.top, width: handle.width, height: handle.height, borderRadius: handle.height / 2, marginLeft: -handle.width / 2, backgroundColor: handleInk }]}
              />
            </Animated.View>
          </Animated.View>
        </Animated.View>
      </Animated.View>
    </GestureDetector>
  );
}

const styles = StyleSheet.create({
  sheet: {
    position: "absolute",
    left: 0,
    right: 0,
    bottom: 0,
    overflow: "hidden",
    borderTopLeftRadius: menuLayout.sheetRadius,
    borderTopRightRadius: menuLayout.sheetRadius,
    elevation: 12,
  },
  grabber: { position: "absolute", left: "50%" },
  floatingCard: { position: "absolute", bottom: 0, transformOrigin: "50% 100%" },
  floatingTop: {
    overflow: "hidden",
    borderTopLeftRadius: menuLayout.sheetRadius,
    borderTopRightRadius: menuLayout.sheetRadius,
  },
  floatingBottom: {
    flex: 1,
    overflow: "hidden",
    borderTopLeftRadius: menuLayout.sheetRadius,
    borderTopRightRadius: menuLayout.sheetRadius,
  },
  floatingContent: { flex: 1 },
});
