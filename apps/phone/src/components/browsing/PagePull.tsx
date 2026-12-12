import { useMemo, type ReactNode } from "react";
import { Platform, StyleSheet, type StyleProp, type ViewStyle } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, { runOnJS, useAnimatedReaction, useAnimatedStyle, useDerivedValue, type SharedValue } from "react-native-reanimated";
import { foldDropShift } from "../../lib/barCollapse";
import { DECK, DECK_REDESIGN } from "../../lib/deckGeometry";
import { pullBarGhosts, pullBarGlyphs, pullBarShift, pullClearsBar, pullPagePose, pullRise } from "../../lib/deckPull";
import { deckLivePreview, deckLivePreviewShrink, deckPull, growingPageIsLive, hurryDeckPull, landGrowingPage, liveDeckPreview, PULL_STAGE, pullFades, reportDeckOwnsBar } from "../../state/browse/deckPull";
import { useDeckOpeningPage } from "../../state/browse/hooks";
import { deckLive } from "../../state/browse/deckTurn";
import { deckPullSettled, noteDeckTapWhileLanding } from "../../state/browse/store";
import { tabsInk, usesGlass, useTheme } from "../ui";
import { markTiming } from "../../state/app/interactionPerf";
import { notePageTouched } from "./PageCover";

const PULL_OFFSTAGE = 100_000;
const OTHER_PAGE_POSE = { dx: 0, dy: 0, scale: 1, corner: 0, shadow: 0, seen: 0 };
const SHADOW_FULL_AT = 0.3;
const FADE_RISE = 100_000;
const PRIMED = 0.99;

export function PagePull({ tabId, barTop, children }: { tabId: string; barTop: number; children: ReactNode }) {
  const theme = useTheme();
  const barHanded = deckPull.barCleared;
  const barStays = barStaysOnPage();
  useAnimatedReaction(
    () => {
      const target = deckPull.target.value;
      const stage = deckPull.stage.value;
      if (stage !== PULL_STAGE.idle && deckPull.id.value !== tabId) return null;
      if (stage === PULL_STAGE.idle || target === null) return -1;
      if (stage === PULL_STAGE.growing) return deckPull.pageLive.value ? -1 : FADE_RISE;
      if (barStays) return -1;
      if (stage === PULL_STAGE.fading) return 0;
      return pullFades(stage) ? FADE_RISE : pullRise(target, deckPull.shrink.value);
    },
    (rise) => {
      if (rise === null) return;
      const clears = rise >= 0 && pullClearsBar(rise, barTop, barHanded.value);
      if (clears === barHanded.value) return;
      barHanded.value = clears;
      runOnJS(reportDeckOwnsBar)(clears, deckPull.barTurn.value);
    },
  );
  const pose = useDerivedValue(() => {
    const preview = liveDeckPreview(deckLivePreview.value, deckLive.value);
    if (preview?.id === tabId) {
      const page = pullPagePose(preview, deckLivePreviewShrink.value);
      return { dx: page.x - preview.screenWidth / 2, dy: page.y - preview.screenHeight / 2, scale: page.scale, corner: page.corner / page.scale, shadow: 1, seen: 1 };
    }
    const target = deckPull.target.value;
    const stage = deckPull.stage.value;
    if (deckPull.awayId.value === tabId) return OTHER_PAGE_POSE;
    if (stage !== PULL_STAGE.idle && deckPull.id.value !== tabId) return OTHER_PAGE_POSE;
    if (stage === PULL_STAGE.idle || !target) return null;
    if (pullFades(stage)) return { dx: 0, dy: 0, scale: 1, corner: 0, shadow: 0, seen: 1 - deckPull.fade.value };
    const shrink = deckPull.shrink.value;
    const page = pullPagePose(target, shrink);
    return { dx: page.x - target.screenWidth / 2, dy: page.y - target.screenHeight / 2, scale: page.scale, corner: page.corner / page.scale, shadow: Math.min(Math.max(shrink / SHADOW_FULL_AT, 0), 1), seen: stage === PULL_STAGE.handed || (stage === PULL_STAGE.growing && !deckPull.pageLive.value) ? 0 : stage === PULL_STAGE.growing && deckPull.steady.value ? deckPull.fade.value : 1 };
  });
  const page = useAnimatedStyle(() => {
    const p = pose.value;
    if (!p) return { opacity: deckPull.primed.value ? PRIMED : 1, transform: [{ translateX: 0 }, { translateY: 0 }, { scale: 1 }] };
    return { opacity: p.seen, transform: [{ translateX: p.dx }, { translateY: p.dy }, { scale: p.scale }] };
  });
  const pageCorner = useAnimatedStyle(() => ({ borderRadius: pose.value?.corner ?? 0 }));
  const shadow = useAnimatedStyle(() => {
    const p = pose.value;
    if (!p) return { opacity: 0, transform: [{ translateX: 0 }, { translateY: 0 }, { scale: 1 }] };
    return { opacity: p.seen * p.shadow, transform: [{ translateX: p.dx }, { translateY: p.dy }, { scale: p.scale }] };
  });
  return (
    <>
      <Animated.View testID="pagePullShadow" pointerEvents="none" style={[StyleSheet.absoluteFill, styles.shadow, { backgroundColor: theme.canvas }, shadow]} />
      <Animated.View testID="pagePull" collapsable={false} style={[StyleSheet.absoluteFill, styles.page, pageCorner, page]}>
        {children}
      </Animated.View>
    </>
  );
}

function growingPageTouched(tabId: string, at: number) {
  markTiming("page touch", at);
  notePageTouched(tabId);
}

export function usePageTouch(tabId: string) {
  const opening = useDeckOpeningPage(tabId);
  return useMemo(
    () =>
      Gesture.Manual()
        .withTestId("pageTouch")
        .onTouchesDown((_event, manager) => {
          if (opening && growingPageIsLive(tabId)) {
            if (deckPull.touchPending.value) {
              deckPull.touchPending.value = false;
              runOnJS(growingPageTouched)(tabId, Date.now());
            }
            landGrowingPage(tabId);
          }
          manager.fail();
        }),
    [opening, tabId],
  );
}

const LANDING_TAP_MS = 500;

export function PullBlocker() {
  const landingTap = useMemo(
    () =>
      Gesture.Tap()
        .maxDuration(LANDING_TAP_MS)
        .withTestId("landingTap")
        .onEnd((event, success) => {
          if (!success) return;
          if (hurryDeckPull(event.absoluteX, event.absoluteY, deckPullSettled)) runOnJS(noteDeckTapWhileLanding)(Date.now());
        }),
    [],
  );
  const style = useAnimatedStyle(() => {
    const stage = deckPull.stage.value;
    const deckOwns = deckPull.cut.value && deckLive.value !== 0;
    const open = deckOwns || stage === PULL_STAGE.idle || (stage === PULL_STAGE.growing && deckPull.pageLive.value);
    return { transform: [{ translateX: open ? PULL_OFFSTAGE : 0 }] };
  });
  return (
    <GestureDetector gesture={landingTap}>
      <Animated.View testID="pagePullBlocker" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[StyleSheet.absoluteFill, style]} />
    </GestureDetector>
  );
}

type GlyphsProps = { style?: StyleProp<ViewStyle>; children: ReactNode };

export type BarFoldDrop = { progress: SharedValue<number>; drop: number; steps: boolean };

export function usePullBarShift(barTop: number, drop: number, fold: BarFoldDrop | null = null) {
  const foldProgress = fold?.progress ?? null;
  const foldDrop = fold?.drop ?? 0;
  const foldSteps = fold?.steps ?? false;
  return useAnimatedStyle(() => {
    const folded = foldProgress ? foldDropShift(foldProgress.value, foldDrop, foldSteps) : 0;
    const target = deckPull.target.value;
    const stage = deckPull.stage.value;
    if (stage === PULL_STAGE.growing) return { transform: [{ translateY: drop * (deckPull.pageLive.value ? 1 - deckPull.barBack.value : 1) + folded }] };
    const rise = stage === PULL_STAGE.idle || !target ? 0 : pullFades(stage) ? FADE_RISE : pullRise(target, deckPull.shrink.value);
    return { transform: [{ translateY: pullBarShift(rise, barTop, drop) + folded }] };
  }, [barTop, drop, foldProgress, foldDrop, foldSteps]);
}

export function PullGlyphs({ style, children }: GlyphsProps) {
  const barStays = barStaysOnPage();
  const fade = useAnimatedStyle(() => {
    const target = deckPull.target.value;
    const stage = deckPull.stage.value;
    if (stage === PULL_STAGE.idle || !target) return { opacity: 1 };
    if (stage === PULL_STAGE.growing) return { opacity: deckPull.pageLive.value ? deckPull.barBack.value : 0 };
    if (barStays && pullLanded(stage)) return { opacity: 0 };
    return { opacity: pullFades(stage) ? 1 - deckPull.fade.value : pullBarGlyphs(pullRise(target, deckPull.shrink.value)) };
  });
  return (
    <Animated.View testID="pullGlyphs" pointerEvents="box-none" style={[style, fade]}>
      {children}
    </Animated.View>
  );
}

export function PullGhost({ style, children }: GlyphsProps) {
  const barStays = barStaysOnPage();
  const fade = useAnimatedStyle(() => {
    const target = deckPull.target.value;
    const stage = deckPull.stage.value;
    if (stage === PULL_STAGE.idle || !target || deckPull.cut.value) return { opacity: 0 };
    if (pullFades(stage)) return { opacity: deckPull.fade.value };
    if (barStays && pullLanded(stage)) return { opacity: 1 };
    if (stage === PULL_STAGE.growing) return { opacity: deckPull.pageLive.value ? 1 - deckPull.barBack.value : 1 };
    return { opacity: pullBarGhosts(pullRise(target, deckPull.shrink.value)) };
  });
  return (
    <Animated.View testID="pullGhost" pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[StyleSheet.absoluteFill, style, fade]}>
      {children}
    </Animated.View>
  );
}

const barStaysOnPage = () => Platform.OS === "android" && !usesGlass();

function pullLanded(stage: number): boolean {
  "worklet";
  return stage === PULL_STAGE.landed || stage === PULL_STAGE.handed;
}

const CARD_SCALE = DECK_REDESIGN.cardWidthRatio;

const styles = StyleSheet.create({
  page: { overflow: "hidden" },
  shadow: { borderRadius: DECK.cardRadius / CARD_SCALE, shadowColor: tabsInk.cardShadow, shadowOpacity: 1, shadowRadius: 18 / CARD_SCALE, shadowOffset: { width: -2 / CARD_SCALE, height: 4 / CARD_SCALE } },
});
