import { runOnJS } from "react-native-reanimated";
import { FRAME_BUDGET_MS, interactionLine, lookTotalsBetween, slowFrameOffsets, summarizeFrames, type LookTotals } from "../../lib/framePerf";
import { isLabBuild, labLog, lookActivity, lookTotals } from "../../platform/lab";

export type UiFrameRecorder = { start: () => void; stop: () => number[] };

export const INTERACTION_WINDOW_MS = { deckScroll: 1200, deckOpen: 900, cardOpen: 900, trayOpen: 800, launch: 1500, sheetDrag: 1200, deckPull: 4000, deckPullLanding: 900, tabSwitch: 900, gestureLongest: 8000, gestureAfterRelease: 1000, resume: 1500 } as const;

export const GESTURE_PERF = "gesture";
export const RESUME_PERF = "resume";

type Session = { name: string; windowMs: number; startedAt: number; lookAtStart: LookTotals | null; js: number[]; lastFrame: number | null; renders: Map<string, number>; frame: number | null; timer: ReturnType<typeof setTimeout> | null; releasedAt: number | null };

let enabled = isLabBuild;
let session: Session | null = null;
let uiRecorder: UiFrameRecorder | null = null;
let report: (line: string) => void = labLog;

export const interactionPerfEnabled = () => enabled;

export function enableInteractionPerf(on: boolean, reporter: (line: string) => void = labLog) {
  enabled = on;
  report = reporter;
  if (!on) finishInteraction();
}

export function markTiming(label: string, at: number = Date.now()) {
  if (enabled) report(`PAGELAB time ${label} ${at}`);
}

export function markNextUiFrame(label: string) {
  "worklet";
  requestAnimationFrame(() => {
    runOnJS(markTiming)(label, Date.now());
  });
}

export function setUiFrameRecorder(recorder: UiFrameRecorder | null) {
  uiRecorder = recorder;
}

export function countRender(component: string) {
  if (!session) return;
  session.renders.set(component, (session.renders.get(component) ?? 0) + 1);
}

function nextFrame(now: number) {
  if (!session) return;
  if (session.lastFrame !== null) session.js.push(now - session.lastFrame);
  session.lastFrame = now;
  session.frame = requestAnimationFrame(nextFrame);
}

export function beginInteraction(name: string, windowMs: number) {
  if (!enabled) return;
  if (session) finishInteraction(Date.now() - session.startedAt);
  session = { name, windowMs, startedAt: Date.now(), lookAtStart: lookTotals(), js: [], lastFrame: null, renders: new Map(), frame: null, timer: null, releasedAt: null };
  uiRecorder?.start();
  session.frame = requestAnimationFrame(nextFrame);
  session.timer = setTimeout(finishInteraction, windowMs);
}

export function touchStarted() {
  if (!enabled) return;
  if (session && !(session.name === GESTURE_PERF && session.releasedAt !== null)) return;
  beginInteraction(GESTURE_PERF, INTERACTION_WINDOW_MS.gestureLongest);
}

export function touchesEnded(stillDown: number) {
  const open = session;
  if (!open || open.name !== GESTURE_PERF || stillDown > 0) return;
  open.releasedAt = Date.now();
  open.windowMs = Math.max(open.windowMs, open.releasedAt - open.startedAt + INTERACTION_WINDOW_MS.gestureAfterRelease);
  if (open.timer) clearTimeout(open.timer);
  open.timer = setTimeout(() => {
    if (session === open) finishInteraction(Date.now() - open.startedAt);
  }, INTERACTION_WINDOW_MS.gestureAfterRelease);
}

export function appResumed() {
  if (enabled) beginInteraction(RESUME_PERF, INTERACTION_WINDOW_MS.resume);
}

export function cutInteraction(name: string) {
  if (session?.name === name) finishInteraction(Date.now() - session.startedAt);
}

export function finishInteraction(elapsedMs?: number) {
  const done = session;
  if (!done) return;
  session = null;
  if (done.frame !== null) cancelAnimationFrame(done.frame);
  if (done.timer) clearTimeout(done.timer);
  const ui = uiRecorder ? uiRecorder.stop() : null;
  const look = lookActivity();
  report(interactionLine(done.name, typeof elapsedMs === "number" ? Math.min(elapsedMs, done.windowMs) : done.windowMs, summarizeFrames(done.js, FRAME_BUDGET_MS.at120), ui ? summarizeFrames(ui, FRAME_BUDGET_MS.at120) : null, done.renders, look ? { ...look, during: lookTotalsBetween(done.lookAtStart, lookTotals()) } : null));
  if (ui) report(`PAGELAB perf ${done.name} ui slow at ${slowFrameOffsets(ui, FRAME_BUDGET_MS.at120).join(" ") || "none"}`);
  if (done.releasedAt !== null) report(`PAGELAB perf ${done.name} released ${Math.round(done.releasedAt - done.startedAt)}`);
}
