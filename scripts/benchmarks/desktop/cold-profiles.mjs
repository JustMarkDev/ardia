import { profileSeed } from "./profile-seed.mjs";

export const COLD_PROFILES_PHASE = "coldprofiles";
export const COLD_PROFILE_TABS = 5;
export const COLD_PROFILE_COUNT = 5;
export const SWIPE_FORWARD_DX = -300;
export const SWIPE_SETTLE_MS = 300;
export const SWIPE_PAINT_TIMEOUT_MS = 15_000;

export const coldTabMarker = (profile, tab) => `id=cold-${profile}-${tab}`;
export const coldActiveMarker = (profile) => coldTabMarker(profile, 0);
export const coldProfileId = (profile) => (profile ? `profile-${profile}` : "default");

export function coldProfilesSeed(origin, count, tabsPerProfile, settings = {}) {
  if (!Number.isSafeInteger(tabsPerProfile) || tabsPerProfile < 1) throw new Error("the coldprofiles phase needs at least 1 tab per profile");
  const session = profileSeed(origin, count, settings);
  const windowId = session.windows[0].id;
  const tabs = [];
  for (let p = 0; p < count; p++)
    for (let k = 0; k < tabsPerProfile; k++)
      tabs.push({
        id: `t-cold-${p}-${k}`, windowId, profileId: coldProfileId(p), url: `${origin}/static?${coldTabMarker(p, k)}`,
        title: `Profile ${p + 1} tab ${k + 1}`, favicon: null, pinned: false, muted: false, zoom: 1, customTitle: null, customIcon: null, pinnedUrl: null,
        openerId: null, createdAt: k, lastActiveAt: k ? 0 : 1,
      });
  session.tabs = tabs;
  session.windows[0].tabIds = tabs.map((t) => t.id);
  session.windows[0].activeTabIds = Object.fromEntries(Array.from({ length: count }, (_, p) => [coldProfileId(p), `t-cold-${p}-0`]));
  return session;
}

export function coldProfileIndex(id, count) {
  if (id === "default") return 0;
  const k = /^profile-([1-9][0-9]*)$/.exec(id ?? "")?.[1];
  return k && +k < count ? +k : NaN;
}

export async function runLaps(count, swipe) {
  if (!Number.isSafeInteger(count) || count < 2) throw new Error("a profile swipe lap needs at least 2 profiles");
  const laps = { cold: [], warm: [] };
  let on = 0;
  const step = async (lap, to) => {
    const from = on;
    const forward = to > from;
    const s = await swipe({ from, to, forward }, lap);
    const reported = Number.isInteger(s.on) && s.on >= 0 && s.on < count ? s.on : null;
    const landed = !!s.landed && (reported === null || reported === to);
    on = reported ?? (landed ? to : from);
    laps[lap].push({ ...s, from, to, forward, landed, ...(landed ? {} : { ms: NaN }) });
    return landed;
  };
  while (on < count - 1 && (await step("cold", on + 1)));
  while (on > 0 && (await step("warm", on - 1)));
  return { ...laps, endedOn: on };
}

export function percentiles(xs) {
  const v = xs.filter(Number.isFinite).sort((a, b) => a - b);
  if (!v.length) return { n: 0, p50: NaN, p90: NaN, p99: NaN, min: NaN, max: NaN };
  const at = (q) => v[Math.min(v.length - 1, Math.max(0, Math.ceil(v.length * q) - 1))];
  return { n: v.length, p50: at(0.5), p90: at(0.9), p99: at(0.99), min: v[0], max: v.at(-1) };
}

export const NEXT_FRAMES_EXPRESSION = "new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(Date.now()))))";

export function swipeLatency(page, at, framed = NaN) {
  if (!page) return { ms: NaN, loaded: null, via: null };
  if (Number.isFinite(page.fcp) && page.fcp > at) return { ms: page.fcp - at, loaded: true, via: "fcp" };
  if (Number.isFinite(page.frame) && page.frame > at) return { ms: page.frame - at, loaded: true, via: "frame" };
  const shown = (page.shown ?? []).map(([, t]) => t).filter((t) => t > at);
  if (shown.length) return { ms: Math.min(...shown) - at, loaded: false, via: "shown" };
  return page && Number.isFinite(framed) && framed > at ? { ms: framed - at, loaded: false, via: "frames" } : { ms: NaN, loaded: null, via: null };
}

export const pagePainted = (page) => !!page && (Number.isFinite(page.fcp) || Number.isFinite(page.frame));

export const coldProfileCount = (argv, given) => (argv.some((a) => a === "--profile-count" || a.startsWith("--profile-count=")) ? given : String(COLD_PROFILE_COUNT));

export function coldProfilesProblems({ only, seed, profileCount, profileTabs }) {
  if (!only.has(COLD_PROFILES_PHASE)) return [];
  const problems = [];
  if (only.size !== 1 || seed) problems.push("--only coldprofiles runs alone, with its own seed");
  if (!Number.isSafeInteger(+profileCount) || +profileCount < 2) problems.push(`--profile-count wants a whole number of at least 2, got "${profileCount}"`);
  if (!Number.isSafeInteger(+profileTabs) || +profileTabs < 1) problems.push(`--profile-tabs wants a whole number of at least 1, got "${profileTabs}"`);
  return problems;
}

export const COLD_PROFILE_ROW_NAMES = {
  coldP50: "coldprofiles: swipe to an unopened profile → its page shown, p50",
  coldP90: "coldprofiles: swipe to an unopened profile → its page shown, p90",
  coldMax: "coldprofiles: swipe to an unopened profile → its page shown, slowest",
  warmP50: "coldprofiles: swipe back to an opened profile → its page shown, p50",
  warmP90: "coldprofiles: swipe back to an opened profile → its page shown, p90",
  warmMax: "coldprofiles: swipe back to an opened profile → its page shown, slowest",
  missed: "coldprofiles: swipes that didn't land on the next profile",
};

export function coldProfileRows(runs, add) {
  if (!runs?.length) return;
  const pool = (lap) => runs.flatMap((r) => r[lap].map((s) => s.ms));
  const cold = percentiles(pool("cold"));
  const warm = percentiles(pool("warm"));
  add(COLD_PROFILE_ROW_NAMES.coldP50, [cold.p50], "ms");
  add(COLD_PROFILE_ROW_NAMES.coldP90, [cold.p90], "ms");
  add(COLD_PROFILE_ROW_NAMES.coldMax, [cold.max], "ms");
  add(COLD_PROFILE_ROW_NAMES.warmP50, [warm.p50], "ms");
  add(COLD_PROFILE_ROW_NAMES.warmP90, [warm.p90], "ms");
  add(COLD_PROFILE_ROW_NAMES.warmMax, [warm.max], "ms");
  add(COLD_PROFILE_ROW_NAMES.missed, [runs.reduce((n, r) => n + [...r.cold, ...r.warm].filter((s) => !s.landed).length, 0)], "");
}
