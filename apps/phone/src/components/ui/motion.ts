import { Easing, Platform } from "react-native";
import { CARD_MOVE_RESPONSE, GLASS_FADE_MS, SETTLE_RESPONSE } from "../../lib/sharedMotion";
import { TRAY_ARRIVAL, TRAY_LIFT } from "../../lib/trayMotion";
import { Easing as WorkletEasing, ReduceMotion, withSpring, withTiming, type AnimationCallback, type WithTimingConfig } from "react-native-reanimated";

const onIPhone = Platform.OS === "ios";

export const iPhoneOr = <T,>(iPhone: T, android: T): T => (onIPhone ? iPhone : android);

export const curve = { easeOut: Easing.bezier(0, 0, 0.58, 1) } as const;

export const duration = { resultsIn: 100, progressFill: 150, progressFade: 200, progressAdvance: 300, toneFade: 250, crossfade: 300 } as const;

export const delay = { progressReveal: 100 } as const;

export const spring = (response: number, dampingFraction: number) => {
  const stiffness = (2 * Math.PI / response) ** 2;
  return { stiffness, damping: 2 * dampingFraction * Math.sqrt(stiffness), mass: 1 };
};

const clampedSpring = (response: number) => ({ ...spring(response, 1), overshootClamping: true });

export function velocityTowards(from: number, to: number, velocity: number): number {
  "worklet";
  return (to - from) * velocity > 0 ? velocity : 0;
}

export const COMPOSE_PROGRESS_SETTLE = 1e-4;

export const progressSpring = (response: number, dampingFraction: number) => ({ ...spring(response, dampingFraction), energyThreshold: COMPOSE_PROGRESS_SETTLE });

type SpringConfig = ReturnType<typeof spring> & { energyThreshold?: number };

export type Motion = { spring: SpringConfig } | { timing: { duration: number; easing: NonNullable<WithTimingConfig["easing"]>; reduceMotion?: ReduceMotion } };

export function moveTo(target: number, motion: Motion, done?: AnimationCallback): number {
  "worklet";
  return "timing" in motion ? withTiming(target, motion.timing, done) : withSpring(target, motion.spring, done);
}

const rise = WorkletEasing.bezier(0.2, 0, 0, 1);

const pressEase = WorkletEasing.bezier(0.23, 1, 0.32, 1);

const swapEase = WorkletEasing.bezier(0.42, 0, 0.58, 1);

const snappy = clampedSpring(0.22);

export const pressMotion = {
  down: { duration: 90, easing: pressEase },
  up: { duration: 140, easing: pressEase },
  upSpring: snappy,
  shortestHoldMs: 90,
  cancelDistance: 10,
} as const;

export const motionTokens = {
  snap: spring(SETTLE_RESPONSE, 1),
  move: spring(0.32, 1),
  fadeMs: 150,
  quickFadeMs: 100,
} as const;

export function reducedFade(durationMs?: number) {
  "worklet";
  return { duration: durationMs ?? motionTokens.fadeMs, easing: pressEase, reduceMotion: ReduceMotion.Never };
}

export const fadeMotion = (durationMs: number, easing: NonNullable<WithTimingConfig["easing"]> = pressEase): Motion => ({ timing: { duration: durationMs, easing, reduceMotion: ReduceMotion.Never } });

export function travelOrFade(target: number, reduceMotion: boolean, travel: SpringConfig & { velocity?: number; overshootClamping?: boolean }, done?: AnimationCallback, fadeMs?: number): number {
  "worklet";
  return reduceMotion ? withTiming(target, reducedFade(fadeMs), done) : withSpring(target, travel, done);
}

export const glassFadeMs = GLASS_FADE_MS;

const settleSpring = spring(SETTLE_RESPONSE, 1);

const cardMove = progressSpring(CARD_MOVE_RESPONSE, 1);

const cardOpening: Motion = { spring: cardMove };

const trayRise: Motion = { timing: { duration: 280, easing: rise } };

export const tabsMotion = {
  openScale: cardOpening,
  openPosition: cardOpening,
  deckEnter: clampedSpring(0.28),
  expand: cardMove,
  release: settleSpring,
  settle: settleSpring,
  gapClose: settleSpring,
  pagerSettle: settleSpring,
  pagerPeek: 220,
  pagerArrive: 90,
  fade: 150,
  sideLeave: 90,
  flyAway: 160,
  cardFlyAway: 0.32,
  barTone: 200,
  menu: 160,
  longPress: 400,
  sheetIn: clampedSpring(0.34),
  sheetOut: clampedSpring(0.28),
  surfaceFade: 150,
  barCollapse: settleSpring,
  sheetRise: clampedSpring(0.36),
  sheetDismiss: clampedSpring(0.28),
  sheetReduced: 200,
  toneFade: 300,
  barCollapseReduced: 200,
  deckStandby: 500,
  deckStandbyIdle: 200,
} as const;

export const menuMotion = {
  open: clampedSpring(0.28),
  fromScale: 0.18,
  contentFade: 67,
  glassFade: 33,
  close: 180,
  heldOpen: 240,
  heldClose: 240,
  sheetOut: 240,
} as const;

export const trayMotion = {
  settle: settleSpring,
  dismiss: spring(0.14, 1),
  press: clampedSpring(0.16),
  dim: 200,
  dimEasing: WorkletEasing.bezier(0, 0, 0.58, 1),
  reduced: 200,
  resultsIn: 100,
  rise: trayRise,
  arrive: { ...spring(TRAY_ARRIVAL.response, TRAY_ARRIVAL.dampingFraction), overshootClamping: true },
  dock: clampedSpring(0.28),
  accessory: { duration: 160, easing: swapEase },
} as const;

export const barReturnMotion = { leaveMs: 100, fadeMs: glassFadeMs, shift: 12 } as const;

export const stageMotion = { dimMs: 200, heldLiftGraceMs: 650, settle: settleSpring } as const;

export const trayLandingDelayMs = TRAY_LIFT.landingDelayMs;

export const startMotion = { rise: 280, reduced: 200, trayScale: 0.96, logoScale: 0.92, pageDot: 200 } as const;

export const spaceMotion = { settle: { duration: 160, easing: WorkletEasing.out(WorkletEasing.cubic) }, dotsIn: { duration: 120 }, dotsOut: { duration: 200 } } as const;

export const deckChromeMotion = { pillScale: 0.9, keyboard: 300, archiveScale: 0.96 } as const;

export const pageMenuMotion = {
  titleFade: 150,
  rowsIn: { duration: 220, easing: pressEase, reduceMotion: ReduceMotion.Never },
  rowsOut: { duration: 180, easing: pressEase, reduceMotion: ReduceMotion.Never },
  siteSeconds: 0.28,
  siteFadeOut: 0.1,
  siteShift: 16,
  chevron: { duration: 200, easing: rise, reduceMotion: ReduceMotion.Never },
} as const;

export const scanMotion = { cameraStopMs: 120 } as const;

export const toastMotion = { snappy: clampedSpring(0.3) } as const;

export const snapSpring = { stiffness: 1500, damping: 2 * Math.sqrt(1500), mass: 1 } as const;

export const settingsMotion = { swatchPick: { duration: 150, easing: WorkletEasing.out(WorkletEasing.cubic) }, titleFade: snapSpring } as const;

export const incognitoEyeMotion = {
  closeMs: 260,
  openMs: 280,
  dropMs: 75,
  dropped: 0.62,
  lidDropBezier: [0.24, 0.15, 0.35, 1] as const,
  lidSettleBezier: [0.25, 0, 0.32, 1] as const,
} as const;

export const departBezier = [0.2, 0, 0, 1] as const;

export const tabsCurve = { easeOut: WorkletEasing.bezier(0, 0, 0.58, 1), easeInOut: WorkletEasing.bezier(0.42, 0, 0.58, 1), depart: WorkletEasing.bezier(...departBezier) } as const;

export const easeOutBezier = [0, 0, 0.58, 1] as const;

const stepBezier = [0.05, 0.7, 0.1, 1] as const;

export const motionAliases = {
  hostPillEase: tabsCurve.easeOut,
  loadingRevealEase: tabsCurve.easeOut,
  voiceTranscriptFadeMs: tabsMotion.surfaceFade,
  voiceWaveEaseMs: duration.resultsIn,
  readerTextSize: snapSpring,
  settingsTitleFade: snapSpring,
  onboardingStep: { timing: { duration: 300, easing: WorkletEasing.bezier(...stepBezier) } } as Motion,
  onboardingStepReduced: fadeMotion(150, WorkletEasing.bezier(...easeOutBezier)),
  toggleKnob: spring(0.12, 1),
  toggleKnobReducedMs: 100,
} as const;

export const reducedMotionMs = (ms: number) => ms;
