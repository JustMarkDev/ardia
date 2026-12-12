import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useMiniPlayerBeside, useMiniPlayerRoom } from "../../state/media/store";
import { AccessibilityInfo, Keyboard, Platform, StyleSheet, Text, useWindowDimensions, View, type AccessibilityActionEvent, type ViewInstance } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, { cancelAnimation, ReduceMotion, runOnJS, useAnimatedKeyboard, useAnimatedStyle, useSharedValue, withDelay, withSpring, withTiming, type SharedValue } from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { keyboardIsUp } from "../../lib/trayMotion";
import { haptic } from "../../state/app/haptics";
import { backdropIsDark, compositeOver } from "../../lib/readableInk";
import { useBottomLift } from "../search/useKeyboardHeight";
import { useSurface } from "../../state/browse/hooks";
import { useDeckBarTop, usePageBarDark, usePageBarShown, useToast } from "../../state/toasts/hooks";
import { floatingBarClearance, floatingPillClearance, materialPillClearance, pageBarClearance, shownBarClearance, TOAST_MOTION, toastCorner, toastInnerCorner, toastMotionStyle, toastPlace, toastSideInset, type ToastPlacement } from "../../state/toasts/placement";
import { IDLE_TOAST_TOUCH, toastTouchDown, toastTouchDrag, toastTouchMove, toastTouchUp, type ToastTouch } from "../../state/toasts/touch";
import { collapsedPillCenter, FLOATING_BAR_PLACE, floatingBarCenter } from "../../lib/deckGeometry";
import { activatesToast, dismissesToast, toastAnnouncement, toastDragReturn, toastSemantics } from "../../state/toasts/semantics";
import { dismissToast, holdToast, noteToastHostVisible, noteToastRoom, tapToast, watchToastOutcomes, type Toast, type ToastAction, type ToastIcon, type ToastTile } from "../../state/toasts/store";
import { browseLayout, chromeLayout, concentricRadius, font, PlateSymbol, PlateText, press, space, stroke, SurfaceInkProvider, Symbol, tabsLayout, tabsMotion, toastLayout, toastMotion, useDesign, useReduceMotion, useSurfaceInk, useTheme, type SymbolName } from "../ui";
import { toastGesture, toastTileInk } from "./toastTokens";
import { screenCornerRadius } from "../../state/app/displayCorner";
import { reducedFade, velocityTowards } from "../ui/motion";
import { releaseDelayMs } from "../ui/PressInPlace";
import { materialBarPill, materialBottomBar } from "../ui/materialTokens";
import { IncognitoLook, rolesFor } from "../ui/theme";
import { useIncognito } from "../../state/tabs/hooks";
import { hostPillLayout } from "../browsing/hostPillTokens";

const ICONS: Record<ToastIcon, SymbolName> = {
  checkmark: "checkmark",
  warning: "exclamationmarkTriangleFill",
  blocking: "handRaised",
  link: "link",
  laptop: "laptop",
  star: "starFill",
  sent: "paperplane",
  calculation: "equalCircleFill",
  iphone: "iphone",
  swipe: "handDrawFill",
};

export function ToastHost({ covered = false }: { covered?: boolean }) {
  useLayoutEffect(() => {
    noteToastHostVisible(!covered);
    return () => noteToastHostVisible(false);
  }, [covered]);
  const material = useDesign() === "material";
  const incognito = useIncognito();
  return (
    <IncognitoLook value={incognito && !material}>
      <ToastLayer covered={covered} />
    </IncognitoLook>
  );
}

type ToastSpot = ToastPlacement & { fold: SharedValue<number> | null; foldClearance: number; safeTop: number; side: number; corner: number };

function ToastLayer({ covered }: { covered: boolean }) {
  const insets = useSafeAreaInsets();
  const surface = useSurface();
  const barTop = useDeckBarTop();
  const pageBar = usePageBarShown();
  const design = useDesign();
  const frame = useRef<ViewInstance>(null);
  const [hostBottom, setHostBottom] = useState(0);
  const gap = space.s;
  const floatingCenter = floatingBarCenter(insets.bottom, Platform.OS);
  const full = design === "redesigned" ? floatingBarClearance(floatingCenter, FLOATING_BAR_PLACE.control, gap, insets.bottom) : design === "material" ? pageBarClearance(materialBottomBar, 0, gap) : toastLayout.barClearance;
  const pill = design === "redesigned" ? floatingPillClearance(collapsedPillCenter(insets.bottom, Platform.OS, hostPillLayout.height), FLOATING_BAR_PLACE.control, hostPillLayout.height, gap, insets.bottom, true) : design === "material" ? materialPillClearance(materialBottomBar, materialBarPill.height, gap) : null;
  const browsing = surface === "browsing";
  const barSide = design === "redesigned" ? chromeLayout.barSideInset : design === "material" ? materialBottomBar.edge : browseLayout.barSideInset - 4;
  const side = toastSideInset(barSide, Math.max(insets.left, insets.right));
  const miniPlayer = useMiniPlayerRoom((s) => s.room);
  const progress = useMiniPlayerBeside((s) => s.fold);
  const fold = Platform.OS === "ios" && design === "redesigned" && browsing && !covered && pageBar !== "gone" && miniPlayer === 0 ? progress : null;
  const spot: ToastSpot = {
    fold,
    foldClearance: fold && pill !== null ? full - pill : 0,
    safeTop: insets.top,
    keyboardLift: null,
    safeBottom: insets.bottom,
    barClearance: miniPlayer > 0 ? full + miniPlayer : browsing ? shownBarClearance({ full, pill }, fold ? "pill" : pageBar) : full,
    hostBottomY: hostBottom,
    barTopY: browsing || barTop === null ? null : barTop - miniPlayer,
    covered,
    gap,
    side,
    corner: toastCorner(screenCornerRadius(tabsLayout.displayCornerRadius), side, toastLayout.radius, toastLayout.minHeight),
  };
  return (
    <View
      ref={frame}
      testID="toastLayer"
      collapsable={false}
      style={StyleSheet.absoluteFill}
      pointerEvents="box-none"
      onLayout={() => frame.current?.measureInWindow((_x, y, _width, height) => setHostBottom(y + height))}
    >
      <ToastView spot={spot} />
    </View>
  );
}

function useKeyboardRide(spot: ToastSpot, resting: number, arrivedOverKeyboard: boolean, keyboardHeight: SharedValue<number>) {
  const screenHeight = useWindowDimensions().height;
  const fold = spot.fold;
  const reduceMotion = useReduceMotion();
  const clearance = spot.foldClearance;
  const belowHost = spot.hostBottomY > 0 ? Math.max(0, screenHeight - spot.hostBottomY) : 0;
  return useAnimatedStyle(() => {
    if (arrivedOverKeyboard) return { transform: [{ translateY: 0 }] };
    const above = keyboardHeight.value - belowHost + spot.gap;
    const progress = fold ? Math.max(0, Math.min(1, fold.value)) : 1;
    const lift = clearance * (reduceMotion ? Number(progress < 0.5) : 1 - progress);
    return { transform: [{ translateY: -Math.max(lift, above - resting) }] };
  }, [arrivedOverKeyboard, belowHost, resting, spot.gap, fold, reduceMotion, clearance]);
}

type PlaceProps = { spot: ToastSpot; toastId: number; children: ReactNode };

function KeyboardRidingPlace({ spot, toastId, children }: PlaceProps) {
  const keyboard = useAnimatedKeyboard();
  const keyboardNow = () => Math.max(keyboard.height.value, Keyboard.isVisible() ? (Keyboard.metrics()?.height ?? 0) : 0);
  const [arrival, setArrival] = useState(() => ({ toastId, overKeyboard: keyboardIsUp(keyboardNow()) }));
  if (arrival.toastId !== toastId) setArrival({ toastId, overKeyboard: keyboardIsUp(keyboardNow()) });
  const arrivedOverKeyboard = arrival.toastId === toastId ? arrival.overKeyboard : keyboardIsUp(keyboardNow());
  const place = toastPlace({ ...spot, keyboardLift: arrivedOverKeyboard ? keyboardNow() : null });
  const resting = "bottom" in place ? place.bottom : 0;
  const ride = useKeyboardRide(spot, resting, arrivedOverKeyboard, keyboard.height);
  return (
    <Animated.View testID="toastPlace" collapsable={false} style={[styles.host, { left: spot.side, right: spot.side }, place, ride]} pointerEvents="box-none">
      {children}
    </Animated.View>
  );
}

function ResizedPlace({ spot, children }: PlaceProps) {
  const { lift, keyboard } = useBottomLift();
  return (
    <View testID="toastPlace" collapsable={false} style={[styles.host, { left: spot.side, right: spot.side }, toastPlace({ ...spot, keyboardLift: keyboard ? lift : null })]} pointerEvents="box-none">
      {children}
    </View>
  );
}

const ToastPlace = Platform.OS === "ios" ? KeyboardRidingPlace : ResizedPlace;

function useShownToast(reduceMotion: boolean) {
  const toast = useToast();
  const [leaving, setLeaving] = useState<Toast | null>(null);
  const last = useRef<Toast | null>(null);
  const appear = useSharedValue(0);
  const departing = useSharedValue(0);
  const shownId = toast?.id ?? null;
  useLayoutEffect(() => watchToastOutcomes(haptic), []);
  useLayoutEffect(() => {
    if (toast) last.current = toast;
  }, [toast]);
  useLayoutEffect(() => {
    if (toast) {
      last.current = toast;
      setLeaving(null);
      departing.value = 0;
      appear.value = 0;
      appear.value = reduceMotion ? withTiming(1, reducedFade(tabsMotion.surfaceFade)) : withSpring(1, toastMotion.snappy);
      return;
    }
    const gone = last.current;
    last.current = null;
    if (!gone) return;
    setLeaving(gone);
    departing.value = 1;
    cancelAnimation(appear);
    const settle = (finished?: boolean) => {
      "worklet";
      if (finished) runOnJS(setLeaving)(null);
    };
    appear.value = reduceMotion ? withTiming(0, reducedFade(tabsMotion.surfaceFade), settle) : withSpring(0, toastMotion.snappy, settle);
  }, [shownId]);
  return { toast, card: toast ?? leaving, appear, departing };
}

function ToastView({ spot }: { spot: ToastSpot }) {
  const reduceMotion = useReduceMotion();
  const { toast, card, appear, departing } = useShownToast(reduceMotion);
  const [height, setHeight] = useState(0);
  useLayoutEffect(() => {
    if (Platform.OS === "android") noteToastRoom(card ? height + spot.gap : 0);
    return () => {
      if (Platform.OS === "android") noteToastRoom(0);
    };
  }, [card?.id, height, spot.gap]);
  const drag = useSharedValue(0);
  const pressed = useSharedValue(0);
  const actionable = useSharedValue(false);
  const touch = useSharedValue<ToastTouch>(IDLE_TOAST_TOUCH);
  const actionLabel = toast?.action?.label ?? null;
  const semantics = toastSemantics(actionLabel, Platform.OS);
  useLayoutEffect(() => {
    actionable.value = semantics.pressable;
  }, [semantics.pressable]);
  useEffect(() => {
    if (!toast) return;
    drag.value = 0;
    pressed.value = 0;
    touch.value = IDLE_TOAST_TOUCH;
  }, [toast?.id]);
  useEffect(() => {
    if (toast && semantics.announcement === "announceForAccessibility") AccessibilityInfo.announceForAccessibility(toastAnnouncement(toast.spoken, actionLabel));
  }, [toast?.id, toast?.stage]);
  const id = card?.id;
  const gesture = useMemo(() => toastTouchGesture({ id, touch, drag, pressed, actionable, departing, reduceMotion }), [id, reduceMotion]);
  const shown = useAnimatedStyle(() => toastMotionStyle(appear.value, drag.value, pressed.value ? press.filledOpacity : 1, departing.value === 1, reduceMotion));
  if (!card) return null;
  const live = toast !== null;
  const dismiss = () => dismissToast(card.id);
  const onAccessibilityAction = (event: AccessibilityActionEvent) => {
    const name = event.nativeEvent.actionName;
    if (dismissesToast(name)) dismiss();
    else if (activatesToast(name) && semantics.pressable) tapToast(card.id);
  };
  const escape = semantics.escapes ? dismiss : undefined;
  const spokenLabel = toastAnnouncement(card.spoken, card.action?.label ?? null);
  return (
    <ToastPlace spot={spot} toastId={card.id}>
      <GestureDetector gesture={gesture}>
        <Animated.View
          testID="toast"
          onLayout={(event) => setHeight(event.nativeEvent.layout.height)}
          collapsable={false}
          accessible={live}
          importantForAccessibility={live ? "yes" : "no-hide-descendants"}
          accessibilityElementsHidden={!live}
          accessibilityRole={semantics.role}
          accessibilityLabel={spokenLabel}
          accessibilityLiveRegion={semantics.liveRegion}
          accessibilityActions={semantics.actions}
          onAccessibilityAction={onAccessibilityAction}
          onAccessibilityEscape={escape}
          pointerEvents={live ? "auto" : "none"}
          style={[styles.origin, styles.press, { borderRadius: spot.corner }, shown]}
        >
          <ToastPlate corner={spot.corner}>
            <ToastTileView tile={card.tile} corner={toastInnerCorner(spot.corner, toastLayout.inset)} />
            <TextBlock toast={card} />
            {card.action ? <ToastButton action={card.action} corner={toastInnerCorner(spot.corner, toastLayout.inset)} /> : null}
          </ToastPlate>
        </Animated.View>
      </GestureDetector>
    </ToastPlace>
  );
}

type TouchValues = { id: number | undefined; touch: SharedValue<ToastTouch>; drag: SharedValue<number>; pressed: SharedValue<number>; actionable: SharedValue<boolean>; departing: SharedValue<number>; reduceMotion: boolean };

export function toastTouchGesture({ id, touch, drag, pressed, actionable, departing, reduceMotion }: TouchValues) {
  if (id === undefined) return Gesture.Manual();
  const now = () => {
    "worklet";
    return Date.now();
  };
  return Gesture.Manual()
    .withTestId("toastTouch")
    .onTouchesDown((event, manager) => {
      const point = event.changedTouches[0];
      if (!point || departing.value || event.numberOfTouches > 1) {
        manager.fail();
        return;
      }
      touch.value = toastTouchDown(point.absoluteX, point.absoluteY, now());
      pressed.value = actionable.value ? 1 : 0;
    })
    .onTouchesMove((event, manager) => {
      const point = event.allTouches[0];
      if (!point) return;
      const before = touch.value.phase;
      const next = toastTouchMove(touch.value, point.absoluteX, point.absoluteY, now());
      touch.value = next;
      if (next.phase === "gone") {
        pressed.value = 0;
        manager.fail();
        return;
      }
      if (next.phase !== "dragging") return;
      if (before !== "dragging") {
        pressed.value = 0;
        manager.activate();
        runOnJS(holdToast)(true, id);
      }
      drag.value = toastTouchDrag(next);
    })
    .onTouchesUp((_event, manager) => {
      const released = touch.value;
      const upAt = now();
      const end = toastTouchUp(released, upAt);
      touch.value = IDLE_TOAST_TOUCH;
      const wait = end === "tap" && actionable.value ? releaseDelayMs(released.startAt, upAt) : 0;
      pressed.value = wait > 0 ? withDelay(wait, withTiming(0, reducedFade(0)), ReduceMotion.Never) : 0;
      if (end === "tap") {
        if (actionable.value) runOnJS(tapToast)(id);
        manager.end();
        return;
      }
      if (end === "dismiss") {
        if (!reduceMotion) drag.value = withSpring(toastTouchDrag(released) + TOAST_MOTION.flingDistance, { ...toastMotion.snappy, velocity: Math.max(released.velocityY, 0) });
        runOnJS(dismissToast)(id);
        manager.end();
        return;
      }
      if (end === "settle") {
        runOnJS(holdToast)(false, id);
        drag.value = toastDragReturn(reduceMotion) === "snap" ? 0 : withSpring(0, { ...toastMotion.snappy, velocity: velocityTowards(drag.value, 0, released.velocityY) });
      }
      manager.end();
    })
    .onTouchesCancelled((_event, manager) => {
      if (touch.value.phase === "dragging") {
        runOnJS(holdToast)(false, id);
        drag.value = toastDragReturn(reduceMotion) === "snap" ? 0 : withSpring(0, toastMotion.snappy);
      }
      touch.value = IDLE_TOAST_TOUCH;
      pressed.value = 0;
      manager.fail();
    });
}

function TextBlock({ toast }: { toast: Toast }) {
  const fade = useSharedValue(1);
  const stage = `${toast.key}|${toast.stage}`;
  const seen = useRef(stage);
  useEffect(() => {
    if (seen.current === stage) return;
    seen.current = stage;
    fade.value = 0;
    fade.value = withTiming(1, reducedFade(tabsMotion.surfaceFade));
  }, [stage]);
  const faded = useAnimatedStyle(() => ({ opacity: fade.value }));
  return (
    <Animated.View testID="toastText" style={[styles.lines, faded]}>
      <PlateText testID="toastTitle" inkRole="toastLabel" style={[font.subheadline, styles.title]} numberOfLines={toast.titleLines} ellipsizeMode="tail">
        {toast.title}
      </PlateText>
      {toast.detail ? (
        <PlateText testID="toastDetail" inkRole="toastDetail" style={[font.footnote, styles.detail]} numberOfLines={2}>
          {toast.detail}
        </PlateText>
      ) : null}
    </Animated.View>
  );
}

function useCardRoles() {
  const theme = useTheme();
  const material = useDesign() === "material";
  const browsing = useSurface() === "browsing";
  const pageBarDark = usePageBarDark();
  const dark = !material && browsing && pageBarDark !== null ? pageBarDark : theme.dark;
  return { dark, roles: dark === theme.dark ? theme : rolesFor(dark) };
}

function usePlateDark(): boolean {
  const ink = useSurfaceInk();
  const theme = useTheme();
  return useDesign() === "material" ? backdropIsDark([compositeOver(theme.toastFill, "#808080")]) : ink.dark;
}

function ToastTileView({ tile, corner }: { tile: ToastTile; corner: number }) {
  const dark = usePlateDark();
  if (tile.icon === "warning") {
    return (
      <View testID="toastTile" style={[styles.tile, { borderRadius: corner, backgroundColor: toastTileInk.warning }]}>
        <Symbol name={ICONS.warning} size={toastLayout.iconSize} color={toastTileInk.warningGlyph} />
      </View>
    );
  }
  return (
    <View testID="toastTile" style={[styles.tile, { borderRadius: corner, backgroundColor: dark ? toastTileInk.neutral.dark : toastTileInk.neutral.light }]}>
      <PlateSymbol name={ICONS[tile.icon]} size={toastLayout.iconSize} role="toastLabel" />
    </View>
  );
}

function ToastButton({ action, corner }: { action: ToastAction; corner: number }) {
  const ink = useSurfaceInk();
  const { roles } = useCardRoles();
  const dark = usePlateDark();
  const fill = compositeOver(roles.toastFill, dark ? "#000000" : "#FFFFFF");
  return (
    <View style={[styles.button, { borderRadius: corner, backgroundColor: ink.roles.toastLabel }]}>
      <Text testID="toastAction" numberOfLines={1} style={[font.footnote, styles.buttonText, { color: fill }]}>
        {action.label}
      </Text>
    </View>
  );
}

function ToastPlate({ corner, children }: { corner: number; children: ReactNode }) {
  const { dark, roles } = useCardRoles();
  const material = useDesign() === "material";
  const rounded = { borderRadius: corner };
  const face = [styles.plate, rounded, { backgroundColor: roles.toastFill, borderColor: roles.panelBorder, shadowColor: roles.toastShadow }];
  if (material) {
    return (
      <View testID="toastPlate" style={[face, styles.materialPlate]}>
        <View style={[styles.clip, rounded]}>{children}</View>
      </View>
    );
  }
  return (
    <View testID="toastPlate" style={[face, styles.cardPlate]}>
      <SurfaceInkProvider dark={dark}>
        <View style={[styles.clip, rounded]}>{children}</View>
      </SurfaceInkProvider>
    </View>
  );
}

const styles = StyleSheet.create({
  host: { position: "absolute", alignItems: "stretch" },
  origin: { transformOrigin: "50% 100%" },
  press: { borderCurve: "continuous" },
  plate: {
    borderCurve: "continuous",
    borderWidth: stroke.hairline,
    shadowOpacity: 1,
    shadowRadius: toastLayout.shadowRadius,
    shadowOffset: { width: 0, height: toastLayout.shadowY },
  },
  cardPlate: { elevation: toastGesture.materialElevation },
  materialPlate: { elevation: toastGesture.materialElevation },
  clip: {
    flexDirection: "row",
    alignItems: "center",
    gap: toastLayout.gap,
    minHeight: toastLayout.minHeight,
    paddingLeft: toastLayout.leadingPadding,
    paddingRight: toastLayout.trailingPadding,
    paddingVertical: toastLayout.verticalPadding,
    borderCurve: "continuous",
    overflow: "hidden",
  },
  tile: { width: toastLayout.tile, height: toastLayout.tile, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  lines: { flex: 1, minWidth: 0, gap: toastLayout.textGap },
  title: { fontWeight: "600" },
  detail: { fontWeight: "400" },
  button: { minHeight: toastLayout.buttonHeight, paddingVertical: toastLayout.buttonVerticalPadding, paddingHorizontal: toastLayout.buttonPadding, borderCurve: "continuous", alignItems: "center", justifyContent: "center" },
  buttonText: { fontWeight: "600" },
});
