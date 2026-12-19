#!/usr/bin/env node
// The release perf gate's verdict over interleaved native-bench rounds, read pooled (scripts/benchmarks/perf/README.md › Gating a
// release). Each round is one `native-bench --control` run; its out dir holds <label>/results.json for both sides.
//
//   node scripts/benchmarks/desktop/gate-verdict.mjs --control <label> --candidate <label> <round dir> [<round dir> …]
//     --launch-runs <n>  launches each side must have per round (default 6)
//     --runs <n>         session runs and windows runs each side must have per round (default 2)
//     --json <file>      also write the verdict as JSON
//
// A row fails when the pooled ranges separate (the candidate's best run is worse than the control's worst), or when the
// candidate is worse in every round (two rounds at least) and its pooled median is worse by more than the control's own
// round-to-round spread of medians. One round can only fail on separated ranges, so a stable gate runs two. The judged
// rows are the ones those gates' pooled tables judged; memory is printed beside them, not judged, as it was then.
// A round is invalid, and nothing is scored, when it isn't complete: each side needs the launch, session and windows
// phases, --launch-runs launches and --runs session and windows runs, every one with all its samples (16 switches,
// 5 new tabs, 3 + 8 new windows, both idle windows), none left out, and every round the same two apps.
// --quick reads native-bench --quick rounds (launch x4 and one quick session per side) and judges five rows instead:
// launch → with content, tab switch, idle wakeups at 1 tab (browser process), profile swipe main-thread turn p99, new
// window on screen, plus the optional energy rows and launch → before main() (acmark's pre-main mark: a library pulled
// into dyld's pre-main loading fails it). It's the nightly gate, against the previous nightly. With one session a side a round, ranges
// separate by chance, so a quick row fails only when it's worse in both rounds and its pooled median moved by more
// than its limit (QUICK_GATE_ROWS: the larger of a share of the control's median and an absolute floor).
// The GPUI app runs no JavaScript, so against it "launch → JS running" is reported as n/a and not judged.
// Exit 0: every gate row passes; 1: a row fails; 2: a round is invalid; 64: usage.
import { existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { checkedClose } from "./vitals/invariants.mjs";
import { median } from "./median.mjs";
import { ENERGY_ROW_NAMES, QUICK_ROW_NAMES, summary } from "./native-summary.mjs";
import { PREMAIN_ROW_NAMES } from "./premain.mjs";

export const GATE_ROWS = [
  ["launch → window shown", "launch → window shown"],
  ["launch → with content", "launch → window shown with its content"],
  ["launch → JS running", "launch → JS running"],
  ["launch → first page painted", "launch → first page painted"],
  ["launch → first frame", "launch → first page's first frame"],
  ["new tab → first paint", "new tab → first paint (median of 5 per run)"],
  ["new tab → first frame", "new tab → its page's first frame (median of 5 per run)"],
  ["tab switch → shown", "tab switch → shown (median of 16 per run)"],
  ["new window → on screen", "new window → on screen (median per run)"],
  ["new window → first paint", "new window → first paint (median per run)"],
  ["new window → first frame", "new window → its page's first frame (median per run)"],
  ...[1, 20].flatMap((n) => [
    [`idle CPU ${n} tab, all`, `idle CPU, ${n} tab(s) (all processes)`],
    [`idle CPU ${n} tab, browser`, `idle CPU, ${n} tab(s) (browser process)`],
    [`idle wakeups ${n} tab, all`, `idle wakeups/s, ${n} tab(s) (all processes)`],
    [`idle wakeups ${n} tab, browser`, `idle wakeups/s, ${n} tab(s) (browser process)`],
  ]),
];

export const QUICK_GATE_ROWS = [
  ["launch → with content", "launch → window shown with its content", { relative: 0.1, absolute: 25 }],
  ["tab switch → shown", QUICK_ROW_NAMES.tabSwitch, { relative: 0.25, absolute: 10 }],
  ["idle wakeups 1 tab, browser", QUICK_ROW_NAMES.idleWakeups, { relative: 0.25, absolute: 1.5 }],
  ["profile swipe → turn p99", QUICK_ROW_NAMES.swipeTurnP99, { relative: 0.25, absolute: 4 }],
  ["new window → on screen", QUICK_ROW_NAMES.newWindow, { relative: 0.25, absolute: 10 }],
  ["idle power, visible window", ENERGY_ROW_NAMES.idlePower, { relative: 0.25, absolute: 30, optional: true }],
  ["video power", ENERGY_ROW_NAMES.videoPower, { relative: 0.2, absolute: 50, optional: true }],
  ["launch → before main()", PREMAIN_ROW_NAMES.premain, { relative: 0.5, absolute: 40, optional: true, unmeasured: "not measured (no acmark pre-main mark)" }],
];

export function limitVerdict(rounds, { relative, absolute }) {
  const control = rounds.flatMap((r) => r.control.values);
  const candidate = rounds.flatMap((r) => r.candidate.values);
  const deltas = rounds.map((r) => median(r.candidate.values) - median(r.control.values));
  const delta = median(candidate) - median(control);
  const limit = Math.max(relative * median(control), absolute);
  const worseEveryRound = rounds.length >= 2 && deltas.every((d) => d > 0);
  const fail = worseEveryRound && delta > limit;
  const why = worseEveryRound ? (fail ? `worse ×${rounds.length}, Δ > ${fmt(limit)}` : `worse ×${rounds.length} but Δ ≤ ${fmt(limit)}`) : "";
  const stat = (xs) => ({ min: Math.min(...xs), median: median(xs), max: Math.max(...xs), n: xs.length });
  return { control: stat(control), candidate: stat(candidate), delta, deltas, spread: limit, limit, worseEveryRound, fail, why };
}

export const QUICK_COUNTS = { switches: 8, windows: 4, swipes: 6 };

export function quickRoundProblems(results, { launchRuns = 4, runs = 1 } = {}) {
  const problems = [];
  if (!results || typeof results !== "object") return ["its results aren't an object"];
  if (!results.meta?.quick) problems.push("it isn't a --quick round");
  const launch = Array.isArray(results.launch) ? results.launch : [];
  const quick = Array.isArray(results.quick) ? results.quick : [];
  if (launch.length !== launchRuns) problems.push(`${launch.length} launches, wanted ${launchRuns}`);
  launch.forEach((l, i) => !finite(l?.window, l?.withContent) && problems.push(`launch ${i} is missing a time`));
  if (quick.length !== runs) problems.push(`${quick.length} quick runs, wanted ${runs}`);
  quick.forEach((r, i) => {
    const good = (xs, ok = Number.isFinite) => (Array.isArray(xs) ? xs.filter(ok).length : 0);
    if (good(r?.tabSwitch) !== QUICK_COUNTS.switches) problems.push(`quick ${i}: ${good(r?.tabSwitch)} of ${QUICK_COUNTS.switches} tab switches`);
    if (good(r?.newWindow, (w) => Number.isFinite(w?.window)) !== QUICK_COUNTS.windows) problems.push(`quick ${i}: ${good(r?.newWindow, (w) => Number.isFinite(w?.window))} of ${QUICK_COUNTS.windows} new windows`);
    if (!IDLE_FIELDS(r?.idle?.tabs1)) problems.push(`quick ${i}: no idle window`);
    if (!Number.isFinite(r?.swipe?.p99) || !(r?.swipe?.turns > 0) || r?.swipe?.switched !== QUICK_COUNTS.swipes) problems.push(`quick ${i}: ${r?.swipe?.switched ?? 0} of ${QUICK_COUNTS.swipes} profile swipes switched the profile, ${r?.swipe?.turns ?? 0} turns measured`);
  });
  const source = results.meta?.source;
  if (!["version", "build", "cdhash"].every((k) => typeof source?.[k] === "string" && source[k])) problems.push("its build identity is incomplete");
  return problems;
}

const REPORTED_ROWS = [
  "memory (phys_footprint), 1 tab(s)", "memory (phys_footprint), 10 tab(s)", "memory (phys_footprint), 20 tab(s)",
  "memory (phys_footprint), after closing back to 1 tab", "memory, browser process, 20 tabs", "memory, browser process, after closing",
];

function reportedRows(rounds) {
  const pooled = (side, name) => rounds.flatMap((r) => byName(r[side]).get(name)?.values ?? []);
  return REPORTED_ROWS.map((name) => ({ name, control: median(pooled("control", name)), candidate: median(pooled("candidate", name)) }));
}

const finite = (...xs) => xs.every(Number.isFinite);
const WINDOW_FIELDS = (w) => finite(w?.window, w?.firstPaint, w?.firstFrame);
const IDLE_FIELDS = (i) => finite(i?.total?.cpu, i?.total?.wakeups, i?.kinds?.browser?.cpu, i?.kinds?.browser?.wakeups);

export const SESSION_PARTS = ["idle", "memory", "switch", "newtab", "newwindow"];

export const GPUI_NOT_APPLICABLE = ["launch → JS running"];
const isGpui = (results) => results?.meta?.kind === "gpui";

export function roundProblems(results, { launchRuns = 6, runs = 2 } = {}) {
  const problems = [];
  if (!results || typeof results !== "object" || Array.isArray(results)) return ["its results aren't an object"];
  const list = (name) => {
    const xs = results[name];
    if (xs === undefined) return [];
    if (!Array.isArray(xs)) {
      problems.push(`its ${name} isn't a list`);
      return [];
    }
    const bad = xs.filter((x) => !x || typeof x !== "object" || Array.isArray(x)).length;
    if (bad) problems.push(`${bad} of its ${name} entries aren't runs`);
    return xs.map((x) => (x && typeof x === "object" && !Array.isArray(x) ? x : {}));
  };
  const only = Array.isArray(results.meta?.only) ? results.meta.only : [];
  for (const phase of ["launch", "windows"]) if (!only.includes(phase)) problems.push(`it didn't run the ${phase} phase`);
  if (!only.includes("session") && !SESSION_PARTS.every((p) => only.includes(p))) problems.push("it didn't run the session phase (or all five of its parts)");
  const launch = list("launch"), session = list("session"), windows = list("windows");
  if (session.some((r) => r.parts)) problems.push("its session runs measured only some parts");
  const source = results?.meta?.source;
  const missing = ["version", "build", "cdhash"].filter((k) => typeof source?.[k] !== "string" || !source[k]);
  if (missing.length) problems.push(`its build identity has no ${missing.join(", ")} to compare rounds by`);
  if (typeof results.meta?.bundleSha !== "string" || !results.meta.bundleSha) problems.push("it has no bench bundle hash to compare rounds by");
  const count = (what, have, want) => have !== want && problems.push(`${have} ${what}, wanted ${want}`);
  count("launches", launch.length, launchRuns);
  const js = (l) => (isGpui(results) ? [] : [l?.js]);
  launch.forEach((l, i) => !finite(l?.window, l?.withContent, ...js(l), l?.firstPaint, l?.firstFrame) && problems.push(`launch ${i} is missing a time`));
  count("session runs", session.length, runs);
  session.forEach((r, i) => {
    const short = (name, xs, want, ok = Number.isFinite) => {
      const good = Array.isArray(xs) ? xs.filter(ok).length : 0;
      if (good !== want) problems.push(`session ${i}: ${good} of ${want} ${name}`);
    };
    short("tab switches", r.tabSwitch, 16);
    short("new tabs painted", r.newTab, 5);
    short("new tabs' first frames", r.newTabFrame, 5);
    short("new windows", r.newWindow, 3, WINDOW_FIELDS);
    for (const t of ["tabs1", "tabs20"]) if (!IDLE_FIELDS(r?.idle?.[t])) problems.push(`session ${i}: no ${t} idle window`);
    for (const m of ["tabs1", "tabs10", "tabs20", "closed"]) if (!finite(r?.memory?.[m]?.totalMB, r?.memory?.[m]?.kinds?.browser)) problems.push(`session ${i}: no ${m} memory reading`);
    const close = checkedClose(r);
    if (close?.valid === false) problems.push(`session ${i}: ${close.invalidReason ?? "invalid close"} ${close.warning ?? ""}`);
    const left = (r?.throttled?.tabSwitch ?? 0) + (r?.throttled?.newTab ?? 0);
    if (left) problems.push(`session ${i}: ${left} samples left out because a page couldn't paint (screen locked or display asleep)`);
  });
  count("windows runs", windows.length, runs);
  windows.forEach((r, i) => {
    const good = Array.isArray(r?.newWindow) ? r.newWindow.filter(WINDOW_FIELDS).length : 0;
    if (good !== 8) problems.push(`windows ${i}: ${good} of 8 new windows`);
  });
  return problems;
}

export function roundsProblems(rounds, expected, perRound = roundProblems) {
  const problems = [];
  const rates = new Set(rounds.flatMap((r) => [r.control, r.candidate].flatMap((s) =>
    Array.isArray(s?.quick) ? s.quick.map((q) => q?.swipe?.displayHz) : [])));
  if (rates.size > 1 || [...rates].some((hz) => hz !== undefined && !(Number.isFinite(hz) && hz > 0))) problems.push("inconsistent or unknown display refresh rates across quick runs");
  rounds.forEach((round, i) => {
    for (const side of ["control", "candidate"]) for (const p of perRound(round[side], expected)) problems.push(`round ${i + 1}, ${side}: ${p}`);
  });
  for (const side of ["control", "candidate"]) {
    const apps = new Set(rounds.map((r) => r[side]?.meta?.preparedFrom?.app ?? r[side]?.meta?.app));
    if (apps.size > 1) problems.push(`the ${side}'s app differs between rounds (${[...apps].join(", ")})`);
    const builds = new Set(rounds.map((r) => { const s = r[side]?.meta?.source; return s ? `${s.version} (${s.build}) ${s.cdhash}` : "unknown"; }));
    if (builds.size > 1) problems.push(`the ${side}'s build differs between rounds (${[...builds].join(", ")})`);
    const bundles = new Set(rounds.map((r) => r[side]?.meta?.bundleSha ?? "unknown"));
    if (bundles.size > 1) problems.push(`the ${side}'s bench bundle differs between rounds (${[...bundles].map((b) => b.slice(0, 12)).join(", ")})`);
  }
  return problems;
}

const VALIDITY_ROWS = ["samples left out: page couldn't paint (switch + new tab, per run)"];

const byName = (rows) => new Map(rows.map((r) => [r.name, r]));

export function rowVerdict(rounds) {
  const control = rounds.flatMap((r) => r.control.values);
  const candidate = rounds.flatMap((r) => r.candidate.values);
  const deltas = rounds.map((r) => median(r.candidate.values) - median(r.control.values));
  const controlMedians = rounds.map((r) => median(r.control.values));
  const spread = Math.max(...controlMedians) - Math.min(...controlMedians);
  const delta = median(candidate) - median(control);
  const separate = Math.min(...candidate) > Math.max(...control);
  const worseEveryRound = rounds.length >= 2 && deltas.every((d) => d > 0);
  const fail = separate || (worseEveryRound && delta > spread);
  const why = separate ? "ranges separate" : worseEveryRound ? (delta > spread ? `worse ×${rounds.length}, Δ > spread` : `worse ×${rounds.length} but Δ ≤ spread`) : "";
  const stat = (xs) => ({ min: Math.min(...xs), median: median(xs), max: Math.max(...xs), n: xs.length });
  return { control: stat(control), candidate: stat(candidate), delta, deltas, spread, separate, worseEveryRound, fail, why };
}

export function gateVerdict(rounds, { notApplicable = [], rows: judged = GATE_ROWS, reported = true } = {}) {
  const problems = [];
  if (judged.some(([, , limit]) => limit) && rounds.length < 2) problems.push(`a quick gate needs at least 2 rounds, got ${rounds.length}`);
  const rows = judged.map(([label, name, limit]) => {
    if (notApplicable.includes(name)) return { label, name, notApplicable: true, fail: false };
    const perRound = rounds.map((round, i) => {
      const c = byName(round.control).get(name), k = byName(round.candidate).get(name);
      if ((!c?.values?.length || !k?.values?.length) && !limit?.optional) problems.push(`round ${i + 1}: no samples for "${name}"`);
      return { control: c ?? { values: [] }, candidate: k ?? { values: [] } };
    });
    if (perRound.some((r) => !r.control.values.length || !r.candidate.values.length)) return { label, name, missing: true, optional: !!limit?.optional, unmeasured: limit?.unmeasured, fail: false };
    return { label, name, ...(limit ? limitVerdict(perRound, limit) : rowVerdict(perRound)) };
  });
  rounds.forEach((round, i) => {
    for (const side of ["control", "candidate"])
      for (const name of VALIDITY_ROWS) {
        const left = (byName(round[side]).get(name)?.values ?? []).reduce((a, b) => a + b, 0);
        if (left > 0) problems.push(`round ${i + 1}, ${side}: ${left} samples left out because a page couldn't paint (screen locked or display asleep): rerun that round`);
      }
  });
  return { rounds: rounds.length, rows, reported: reported ? reportedRows(rounds) : [], problems, fails: rows.filter((r) => r.fail).map((r) => r.label) };
}

const SIGNIFICANT_DIGITS = 3;
const MAX_DECIMALS = 6;

export const fmt = (x) => {
  const size = Math.abs(x);
  if (size >= 10) return x.toFixed(0);
  if (size >= 0.1 || size === 0 || !Number.isFinite(size)) return x.toFixed(2);
  const decimals = Math.min(MAX_DECIMALS, SIGNIFICANT_DIGITS - 1 - Math.floor(Math.log10(size)));
  return x.toFixed(decimals);
};
export const signed = (x) => `${x > 0 ? "+" : x < 0 ? "−" : ""}${fmt(Math.abs(x))}`;

export function verdictTable(v, names, bound = `${names[0]} round spread`) {
  const lines = [`| row | ${names[0]} pooled min / med / max (n) | ${names[1]} pooled min / med / max (n) | Δ med | per-round Δ med | ${bound} | verdict |`, "|---|---|---|---|---|---|---|"];
  for (const r of v.rows) {
    if (r.missing || r.notApplicable) {
      lines.push(`| ${r.label} | — | — | — | — | — | ${r.optional ? (r.unmeasured ?? "not measured (screen asleep or locked)") : r.missing ? "missing" : "n/a (GPUI runs no JS)"} |`);
      continue;
    }
    const s = (x) => `${fmt(x.min)} / ${fmt(x.median)} / ${fmt(x.max)} (${x.n})`;
    lines.push(`| ${r.label} | ${s(r.control)} | ${s(r.candidate)} | ${signed(r.delta)} | ${r.deltas.map(signed).join(" ")} | ${fmt(r.spread)} | ${r.fail ? "FAIL" : "pass"}${r.why ? ` (${r.why})` : ""} |`);
  }
  if (v.reported?.length) {
    lines.push("", `Reported, not judged (the 0.2.47 and 0.2.48 gates judged the rows above only): pooled medians, ${names[0]} → ${names[1]}`, "");
    for (const r of v.reported) lines.push(`- ${r.name}: ${fmt(r.control)} → ${fmt(r.candidate)} MB`);
  }
  return lines.join("\n");
}

function main() {
  const { values: opt, positionals } = parseArgs({ allowPositionals: true, options: { control: { type: "string" }, candidate: { type: "string" }, json: { type: "string" },
    "launch-runs": { type: "string" }, runs: { type: "string" }, quick: { type: "boolean" }, help: { type: "boolean", short: "h" } } });
  opt["launch-runs"] ??= opt.quick ? "4" : "6";
  opt.runs ??= opt.quick ? "1" : "2";
  if (opt.help || !opt.control || !opt.candidate || !positionals.length) {
    const lines = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
    console.log(lines.slice(0, lines.findIndex((l) => !l.startsWith("//"))).map((l) => l.replace(/^\/\/ ?/, "")).join("\n"));
    process.exit(opt.help ? 0 : 64);
  }
  const read = (dir, label) => {
    try {
      return JSON.parse(readFileSync(join(dir, label, "results.json"), "utf8"));
    } catch (error) {
      return { error: `${join(dir, label, "results.json")}: ${error.code ?? error.message}` };
    }
  };
  const raw = positionals.map((dir) => ({ control: read(dir, opt.control), candidate: read(dir, opt.candidate) }));
  const unreadable = raw.flatMap((r) => [r.control?.error, r.candidate?.error].filter(Boolean));
  if (unreadable.length) {
    for (const e of unreadable) console.log(`invalid: ${e}`);
    console.log("gate: INVALID");
    process.exit(2);
  }
  let incomplete;
  try {
    incomplete = roundsProblems(raw, { launchRuns: +opt["launch-runs"], runs: +opt.runs }, opt.quick ? quickRoundProblems : roundProblems);
  } catch (error) {
    incomplete = [`a round's results can't be checked (${error.message})`];
  }
  if (incomplete.length) {
    for (const p of incomplete) console.log(`invalid: ${p}`);
    console.log("gate: INVALID");
    process.exit(2);
  }
  let summarised;
  try {
    summarised = raw.map((r) => ({ control: summary(r.control), candidate: summary(r.candidate) }));
  } catch (error) {
    console.log(`invalid: a round's results can't be read as native-bench results (${error.message})`);
    console.log("gate: INVALID");
    process.exit(2);
  }
  const gpui = raw.some((r) => isGpui(r.control) || isGpui(r.candidate));
  const v = gateVerdict(summarised, opt.quick ? { rows: QUICK_GATE_ROWS, reported: false } : { notApplicable: gpui ? GPUI_NOT_APPLICABLE : [] });
  console.log(verdictTable(v, [opt.control, opt.candidate], opt.quick ? "limit" : `${opt.control} round spread`));
  for (const p of v.problems) console.log(`invalid: ${p}`);
  console.log(v.problems.length ? "gate: INVALID" : v.fails.length ? `gate: FAIL (${v.fails.join(", ")})` : `gate: pass (${v.rounds} round${v.rounds > 1 ? "s" : ""})`);
  if (opt.json) writeFileSync(opt.json, JSON.stringify(v, null, 1));
  process.exit(v.problems.length ? 2 : v.fails.length ? 1 : 0);
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) main();
