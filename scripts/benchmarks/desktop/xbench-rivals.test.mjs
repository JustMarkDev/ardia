import assert from "node:assert/strict";
import test from "node:test";
import { scoreRow, mergeRivals, rivalWarnings, RivalsRefused } from "./xbench-rivals.mjs";

const MACHINE = { model: "MacBook Pro (Mac17,9)", chip: "Apple M5 Pro", cores: 15, ram: "48 GB", macOS: "27.2 (26B5112a)" };
const entry = (name, version, median, extra = {}) => ({ name, version, chromium: "155", median, min: median, max: median, n: 3, ...extra });

const stored = () => ({
  date: "2026-10-19",
  machine: MACHINE,
  harness: 1,
  browsers: {
    ardia: { name: "Ardia", version: "0.2.38-nightly.8", chromium: "155", measured: "2026-10-19" },
    dia: { name: "Dia", version: "1.53.0", chromium: "155", measured: "2026-10-16" },
    helium: { name: "Helium", version: "0.19.3.1", chromium: "155" },
  },
  rows: [
    { id: "newtab", label: "New tab → first paint", unit: "ms", lowerIsBetter: true, best: "ardia",
      browsers: { ardia: entry("Ardia", "0.2.38-nightly.8", 55), dia: entry("Dia", "1.53.0", 89), helium: entry("Helium", "0.19.3.1", 71) } },
    { id: "launch-restore", label: "Cold launch → restored tab painted", unit: "ms", lowerIsBetter: true, best: "helium",
      browsers: { ardia: entry("Ardia", "0.2.38-nightly.8", 360), dia: entry("Dia", "1.53.0", null, { n: 0, note: "start view" }), helium: entry("Helium", "0.19.3.1", 355) } },
    { id: "speedometer", label: "Speedometer 3", unit: "score", lowerIsBetter: false, best: "ardia",
      browsers: { ardia: entry("Ardia", "0.2.38-nightly.7", 59.1, { measured: "2026-10-18" }), helium: entry("Helium", "0.19.3.1", 58.5), dia: entry("Dia", "1.53.0", 58.2) } },
  ],
  method: "scripts/benchmarks/perf/vs-browsers.md",
  notes: ["stored note"],
});

const fresh = (over = {}) => ({
  date: "2026-11-09",
  machine: { ...MACHINE, macOS: "27.3 (26C10)" },
  harness: 1,
  browsers: { ardia: { name: "Ardia", version: "0.2.46", chromium: "155" } },
  rows: [
    { id: "newtab", label: "New tab → first paint", unit: "ms", lowerIsBetter: true, best: "ardia", browsers: { ardia: entry("Ardia", "0.2.46", 80) } },
    { id: "launch-restore", label: "Cold launch → restored tab painted", unit: "ms", lowerIsBetter: true, best: "ardia", browsers: { ardia: entry("Ardia", "0.2.46", 340) } },
    { id: "memory-1", label: "Memory, 1 tab", unit: "MB", lowerIsBetter: true, best: "ardia", browsers: { ardia: entry("Ardia", "0.2.46", 290) } },
  ],
  method: "scripts/benchmarks/perf/vs-browsers.md",
  notes: ["fresh note"],
  ...over,
});

test("rivals keep their figures, version and own measured date; Ardia is replaced and dated today", () => {
  const m = mergeRivals(fresh(), stored());
  assert.equal(m.date, "2026-11-09");
  assert.deepEqual(Object.fromEntries(Object.entries(m.browsers).map(([k, b]) => [k, [b.version, b.measured]])), {
    ardia: ["0.2.46", "2026-11-09"],
    dia: ["1.53.0", "2026-10-16"],
    helium: ["0.19.3.1", "2026-10-19"],
  });
  const newtab = m.rows.find((r) => r.id === "newtab");
  assert.deepEqual(newtab.browsers.ardia, { ...entry("Ardia", "0.2.46", 80), measured: "2026-11-09" });
  assert.deepEqual(newtab.browsers.dia, { ...entry("Dia", "1.53.0", 89), measured: "2026-10-16" });
  assert.deepEqual(newtab.browsers.helium, { ...entry("Helium", "0.19.3.1", 71), measured: "2026-10-19" });
  assert.equal(newtab.best, "helium");
  assert.equal(m.machine.macOS, "27.3 (26C10)");
  assert.deepEqual(m.notes, ["stored note"]);
  assert.equal(m.forced, undefined);
});

test("a rival's note and null median survive; best is taken again over the merged row", () => {
  const restore = mergeRivals(fresh(), stored()).rows.find((r) => r.id === "launch-restore");
  assert.equal(restore.browsers.dia.median, null);
  assert.equal(restore.browsers.dia.note, "start view");
  assert.equal(restore.best, "ardia");
});

test("a row the Ardia run didn't measure keeps every entry, Ardia's included, at its own date", () => {
  const speedometer = mergeRivals(fresh(), stored()).rows.find((r) => r.id === "speedometer");
  assert.equal(speedometer.browsers.ardia.version, "0.2.38-nightly.7");
  assert.equal(speedometer.browsers.ardia.measured, "2026-10-18");
  assert.equal(speedometer.browsers.dia.measured, "2026-10-16");
  assert.equal(speedometer.browsers.helium.measured, "2026-10-19");
});

test("a row only the new run has is added with Ardia alone; stored row order is kept", () => {
  const m = mergeRivals(fresh(), stored());
  assert.deepEqual(m.rows.map((r) => r.id), ["newtab", "launch-restore", "speedometer", "memory-1"]);
  assert.deepEqual(Object.keys(m.rows.at(-1).browsers), ["ardia"]);
});

test("another Mac model or chip is refused unless forced, and a forced merge says why", () => {
  for (const machine of [{ ...MACHINE, chip: "Apple M6" }, { ...MACHINE, model: "MacBook Air (Mac16,12)" }])
    assert.throws(() => mergeRivals(fresh({ machine }), stored()), RivalsRefused);
  const forced = mergeRivals(fresh({ machine: { ...MACHINE, chip: "Apple M6" } }), stored(), { force: true });
  assert.match(forced.forced.join(), /chip: stored "Apple M5 Pro", this Mac "Apple M6"/);
});

test("a machine stored as plain text can't be compared, so it's refused", () => {
  assert.throws(() => mergeRivals(fresh(), { ...stored(), machine: "MacBook Pro, M5 Pro" }), RivalsRefused);
});

test("another harness revision, or none recorded, is refused", () => {
  assert.throws(() => mergeRivals(fresh({ harness: 2 }), stored()), /different harness \(stored 1, this one 2\)/);
  const { harness: _, ...unrecorded } = stored();
  assert.throws(() => mergeRivals(fresh(), unrecorded), /stored unrecorded/);
});

test("rivals over 60 days old or with a new major or minor version flag a full rerun", () => {
  const merged = mergeRivals(fresh({ date: "2026-12-20" }), stored());
  const warnings = rivalWarnings(merged, { installed: { dia: "1.54.0", helium: "0.19.4.2" } });
  assert.equal(warnings.length, 3);
  assert.match(warnings[0], /^Dia was measured 65 days ago/);
  assert.match(warnings[1], /^Dia is now 1\.54\.0, measured on 1\.53\.0: a new minor version/);
  assert.match(warnings[2], /^Helium was measured 62 days ago/);
  assert.deepEqual(rivalWarnings(mergeRivals(fresh(), stored()), { installed: { helium: "0.19.4.2" } }), []);
  assert.match(rivalWarnings(mergeRivals(fresh(), stored()), { installed: { helium: "1.0.0" } })[0], /a new major version/);
});

test("the four-page close is diagnosed, retained raw and never included in medians or paired wins", () => {
  const row = { id: "memory-closed", kind: "session", lowerIsBetter: true, get: (s) => s.memory.closed.totalMB };
  const sample = (browser, round, pagesClosed, mb) => ({
    kind: "session", browser, round, key: `r${round}/session/${browser}`, pagesClosed,
    memory: { closed: { totalMB: mb, processes: pagesClosed === 1 ? 7 : 10, kinds: { renderer: mb - 200, "utility:network": 10, browser: 190 } } },
  });
  const names = ["a", "b"], browsers = { a: {}, b: {} };
  const bad = sample("b", 1, 4, 437);
  const allBad = scoreRow(row, names, browsers, [bad]).browsers.b;
  assert.equal(allBad.n, 0);
  assert.equal(allBad.median, null);
  assert.equal(allBad.groups, null);
  assert.equal(allBad.warning, "INVALID (3 pages leaked)");
  assert.equal(allBad.invalid[0].processes, 10);
  assert.equal(allBad.invalid[0].totalMB, 437);
  assert.equal(allBad.invalid[0].invalidReason, "close_leaked_pages");
  const mixed = scoreRow(row, names, browsers, [bad, sample("a", 0, 1, 400), sample("a", 1, 1, 500), sample("b", 0, 1, 304)]);
  assert.equal(mixed.browsers.b.groups.renderers, 104);
  assert.equal(mixed.browsers.b.groups.N, 7);
  assert.equal(mixed.browsers.b.median, 304);
  assert.equal(mixed.comparisons.b.verdict, "NOISE");
});

test("a fast profile cannot silently reuse full idle windows", () => {
  assert.throws(() => mergeRivals(fresh({ profile: "fast" }), stored()), /different idle profiles/);
});

test("a stored rival's failed close stays invalid in a partial rerun", () => {
  const prior = stored();
  prior.rows.push({ id: "memory-closed", lowerIsBetter: true, browsers: { dia: { median: 100, warning: "INVALID (3 pages leaked)" } } });
  const result = mergeRivals(fresh(), prior);
  assert.equal(result.valid, false);
  assert.equal(result.rows.find((r) => r.id === "memory-closed").best, null);
  assert.match(result.warnings.join(), /dia memory-closed · INVALID/);
});

test("repeated launches are paired by complete round before bootstrapping", () => {
  const row = { id: "launch-link", kind: "link", lowerIsBetter: true, get: (s) => s.firstPaint };
  const names = ["a", "b"], browsers = { a: {}, b: {} };
  const samples = [0, 1, 2].flatMap((round) => names.flatMap((browser) => [0, 1].map((i) => ({
    kind: "link", round, browser, key: `r${round}/link${i}/${browser}`, firstPaint: (browser === "a" ? 100 : 90) + i * 50,
  }))));
  const full = scoreRow(row, names, browsers, samples);
  assert.equal(full.browsers.b.n, 6);
  assert.equal(full.comparisons.b.n, 3);
  assert.equal(full.comparisons.b.delta, -10);
  const partial = scoreRow(row, names, browsers, samples.slice(0, -1));
  assert.equal(partial.comparisons.b.n, 2);
  assert.equal(partial.comparisons.b.outcome, "NOISE");
});

test("a stored failed session follows the retained measurements until that browser and phase are replaced", () => {
  const failure = { browser: "dia", kind: "session", key: "r2/session/dia", failed: "lost DevTools" };
  const prior = { ...stored(), valid: false, failures: [failure] };
  const first = mergeRivals(fresh(), prior);
  assert.equal(first.valid, false);
  assert.deepEqual(first.failures, [failure]);
  assert.ok(first.warnings.includes("INVALID r2/session/dia · lost DevTools"));
  const dia = { dia: prior.browsers.dia };
  const restore = { ...prior.rows[1], browsers: { dia: entry("Dia", "1.53.0", 400) } };
  const launchOnly = mergeRivals(fresh({ browsers: dia, rows: [restore] }), first);
  assert.equal(launchOnly.valid, false);
  assert.deepEqual(launchOnly.failures, [failure]);
  const newtab = { ...prior.rows[0], browsers: { dia: entry("Dia", "1.53.0", 81) } };
  const rerun = mergeRivals(fresh({ browsers: dia, rows: [newtab] }), launchOnly);
  assert.equal(rerun.valid, true);
  assert.deepEqual(rerun.failures, []);
  assert.doesNotMatch(rerun.warnings.join(), /lost DevTools/);
});

test("fresh and retained rival failures both survive without duplicate warnings", () => {
  const earlier = { browser: "dia", key: "r2/session/dia", aborted: "input" };
  const current = { browser: "ardia", key: "r0/session/ardia", failed: "timeout" };
  const m = mergeRivals(fresh({ failures: [current], warnings: ["INVALID r0/session/ardia · timeout"] }), { ...stored(), failures: [earlier] });
  assert.equal(m.valid, false);
  assert.deepEqual(m.failures, [current, earlier]);
  assert.deepEqual(m.warnings.filter((w) => w.startsWith("INVALID")), ["INVALID r0/session/ardia · timeout", "INVALID r2/session/dia · input"]);
});
