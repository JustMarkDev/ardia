import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { COLD_PROFILE_COUNT, COLD_PROFILE_ROW_NAMES, COLD_PROFILES_PHASE, coldProfileCount, coldActiveMarker, coldProfileId, coldProfileRows, coldProfileIndex, coldProfilesProblems, coldProfilesSeed, NEXT_FRAMES_EXPRESSION, pagePainted, percentiles, runLaps, swipeLatency } from "./cold-profiles.mjs";
import { GPUI_PHASES, gpuiPhaseProblems } from "./gpui-driver.mjs";
import { summary } from "./native-summary.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const ORIGIN = "http://127.0.0.1:9476";

function fakeApp(dir, gpui) {
  const app = join(dir, gpui ? "Gpui.app" : "Legacy.app");
  mkdirSync(join(app, "Contents/Resources"), { recursive: true });
  if (!gpui) writeFileSync(join(app, "Contents/Resources/main.jsbundle"), "");
  writeFileSync(join(app, "Contents/Info.plist"), `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>${gpui ? "<key>ArdiaMacApp</key><string>gpui</string>" : ""}<key>CFBundleShortVersionString</key><string>9.9.9</string></dict></plist>`);
  return app;
}

function bench(args, gpui = true) {
  const dir = mkdtempSync(join(process.platform === "win32" ? tmpdir() : "/tmp", "cp-"));
  try {
    const out = join(dir, "out");
    const r = spawnSync(process.execPath, [join(here, "native-bench.mjs"), "--app", fakeApp(dir, gpui), "--out", out, "--label", "cp", ...args], { encoding: "utf8", timeout: 30_000 });
    let tools = true;
    try {
      statSync(join(out, ".tools"));
    } catch {
      tools = false;
    }
    return { ...r, tools };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("the seed gives every profile its own tabs, with the first one active and none shared", () => {
  const session = coldProfilesSeed(ORIGIN, 3, 4);
  assert.deepEqual(session.profileOrder, ["default", "profile-1", "profile-2"]);
  assert.equal(session.tabs.length, 12);
  assert.equal(new Set(session.tabs.map((t) => t.url)).size, 12);
  assert.deepEqual(session.windows[0].tabIds, session.tabs.map((t) => t.id));
  for (let p = 0; p < 3; p++) {
    const own = session.tabs.filter((t) => t.profileId === coldProfileId(p));
    assert.equal(own.length, 4);
    const active = session.tabs.find((t) => t.id === session.windows[0].activeTabIds[coldProfileId(p)]);
    assert.ok(active.url.endsWith(coldActiveMarker(p)), active.url);
    assert.equal(active.profileId, coldProfileId(p));
  }
  assert.ok(session.tabs.every((t) => t.windowId === session.windows[0].id));
  assert.equal(session.settings.searchSuggestions, false);
  assert.equal(coldProfilesSeed(ORIGIN, 2, 1, { unloadProfilesAfter: "5m" }).settings.unloadProfilesAfter, "5m");
  assert.throws(() => coldProfilesSeed(ORIGIN, 3, 0), /at least 1 tab/);
  assert.throws(() => coldProfilesSeed(ORIGIN, 1, 3), /at least 2 profiles/);
});

function sidebar(count, outcomes) {
  let on = 0;
  let n = 0;
  const seen = [];
  const swipe = async (step) => {
    seen.push({ ...step, actual: on });
    const outcome = outcomes[n++] ?? "hit";
    if (outcome === "hit") on = step.to;
    if (outcome === "backward") on = Math.max(0, Math.min(count - 1, on - (step.to - step.from)));
    return { ms: outcome === "hit" ? 100 + n : NaN, landed: outcome === "hit", on };
  };
  return { swipe, seen, on: () => on };
}

test("the cold lap lands on every unopened profile once and the warm lap walks back to Personal", async () => {
  const s = sidebar(4, []);
  const laps = await runLaps(4, s.swipe);
  assert.deepEqual(laps.cold.map((x) => [x.from, x.to, x.forward, x.landed]), [[0, 1, true, true], [1, 2, true, true], [2, 3, true, true]]);
  assert.deepEqual(laps.warm.map((x) => [x.from, x.to, x.forward, x.landed]), [[3, 2, false, true], [2, 1, false, true], [1, 0, false, true]]);
  assert.equal(laps.endedOn, 0);
  await assert.rejects(runLaps(1, s.swipe), /at least 2 profiles/);
});

test("a missed second cold swipe of five ends the cold lap and the warm lap walks back from where it really is", async () => {
  const s = sidebar(5, ["hit", "miss"]);
  const laps = await runLaps(5, s.swipe);
  assert.deepEqual(laps.cold.map((x) => [x.from, x.to, x.landed]), [[0, 1, true], [1, 2, false]]);
  assert.deepEqual(laps.warm.map((x) => [x.from, x.to, x.landed]), [[1, 0, true]]);
  assert.ok(Number.isNaN(laps.cold[1].ms));
  assert.ok(![...laps.cold, ...laps.warm].some((x) => x.from === x.to));
  assert.equal(laps.endedOn, 0);
});

test("a swipe reported as landed on the wrong profile is a miss and the next lap starts from the real profile", async () => {
  const laps = await runLaps(5, async (step) => ({ ms: 50, landed: true, on: step.to === 3 ? 1 : step.to }));
  assert.deepEqual(laps.cold.map((x) => [x.from, x.to, x.landed]), [[0, 1, true], [1, 2, true], [2, 3, false]]);
  assert.ok(Number.isNaN(laps.cold[2].ms));
  assert.deepEqual(laps.warm.map((x) => [x.from, x.to, x.landed]), [[1, 0, true]]);
});

test("whatever swipes miss or go the wrong way, no lap ever times a no-op or a swipe from a profile it isn't on", async () => {
  const kinds = ["hit", "miss", "backward"];
  for (let count = 2; count <= 6; count++) {
    const attempts = 2 * (count - 1);
    for (let code = 0; code < kinds.length ** attempts; code++) {
      const outcomes = Array.from({ length: attempts }, (_, k) => kinds[Math.floor(code / kinds.length ** k) % kinds.length]);
      const s = sidebar(count, outcomes);
      const laps = await runLaps(count, s.swipe);
      const steps = [...laps.cold, ...laps.warm];
      assert.equal(steps.length, s.seen.length);
      for (const [k, x] of steps.entries()) {
        assert.equal(x.from, s.seen[k].actual, `${count} ${outcomes}: swipe ${k} planned from ${x.from}, the sidebar was on ${s.seen[k].actual}`);
        assert.equal(Math.abs(x.to - x.from), 1);
        assert.ok(x.to >= 0 && x.to < count);
        if (!x.landed) assert.ok(Number.isNaN(x.ms));
      }
      for (const lap of [laps.cold, laps.warm]) assert.ok(lap.slice(0, -1).every((x) => x.landed), `${count} ${outcomes}: a lap went on after a miss`);
      assert.ok(laps.cold.every((x) => x.forward) && laps.warm.every((x) => !x.forward));
      assert.equal(laps.endedOn, s.on());
      if (laps.warm.at(-1)?.landed !== false) assert.equal(laps.endedOn, 0);
    }
  }
});

test("profile ids map back to their place in the lap and nothing else does", () => {
  assert.equal(coldProfileIndex("default", 5), 0);
  assert.equal(coldProfileIndex("profile-4", 5), 4);
  for (const id of ["profile-5", "profile-0", "profile-01", "work", null, undefined]) assert.ok(Number.isNaN(coldProfileIndex(id, 5)), String(id));
});

test("native-bench drives its laps through runLaps, never a fixed plan", () => {
  const source = readFileSync(join(here, "native-bench.mjs"), "utf8");
  assert.match(source, /await runLaps\(r\.profiles, /);
  assert.doesNotMatch(source, /lapPlan/);
});

test("percentiles pick nearest-rank values and skip swipes that never painted", () => {
  assert.deepEqual(percentiles([NaN, 40, 10, 30, 20]), { n: 4, p50: 20, p90: 40, p99: 40, min: 10, max: 40 });
  const hundred = Array.from({ length: 100 }, (_, k) => k + 1);
  assert.deepEqual(percentiles(hundred), { n: 100, p50: 50, p90: 90, p99: 99, min: 1, max: 100 });
  assert.equal(percentiles([]).n, 0);
  assert.ok(Number.isNaN(percentiles([NaN]).p50));
});

test("a cold landing is timed to its first paint and a warm one to being shown again", () => {
  assert.deepEqual(swipeLatency({ fcp: 1250, frame: 1200, shown: [] }, 1000), { ms: 250, loaded: true, via: "fcp" });
  assert.deepEqual(swipeLatency({ fcp: null, frame: 1180, shown: [] }, 1000), { ms: 180, loaded: true, via: "frame" });
  assert.deepEqual(swipeLatency({ fcp: 500, frame: 490, shown: [[900, 990], [1010, 1080], [1100, 1140]] }, 1000), { ms: 80, loaded: false, via: "shown" });
  assert.deepEqual(swipeLatency({ fcp: 500, frame: 490, shown: [[900, 990]] }, 1000), { ms: NaN, loaded: null, via: null });
  assert.deepEqual(swipeLatency(null, 1000), { ms: NaN, loaded: null, via: null });
  assert.deepEqual(swipeLatency({ fcp: 500, frame: 490, shown: [], vis: [[400, "visible"]] }, 1000, 1060), { ms: 60, loaded: false, via: "frames" });
  assert.deepEqual(swipeLatency({ fcp: 500, frame: 490, shown: [[1010, 1040]] }, 1000, 1060), { ms: 40, loaded: false, via: "shown" });
  assert.deepEqual(swipeLatency({ fcp: 500, frame: 490, shown: [] }, 1000, 900), { ms: NaN, loaded: null, via: null });
  assert.deepEqual(swipeLatency(null, 1000, 1060), { ms: NaN, loaded: null, via: null });
  assert.match(NEXT_FRAMES_EXPRESSION, /requestAnimationFrame\(\(\) => requestAnimationFrame/);
  assert.equal(pagePainted({ fcp: null, frame: 1 }), true);
  assert.equal(pagePainted({ fcp: 1, frame: null }), true);
  assert.equal(pagePainted({ fcp: null, frame: null }), false);
  assert.equal(pagePainted(null), false);
});

test("coldprofiles runs alone with at least two profiles and one tab each", () => {
  const ok = { only: new Set([COLD_PROFILES_PHASE]), seed: undefined, profileCount: "4", profileTabs: "5" };
  assert.deepEqual(coldProfilesProblems(ok), []);
  assert.deepEqual(coldProfilesProblems({ ...ok, only: new Set(["launch"]), profileTabs: "0" }), []);
  assert.match(coldProfilesProblems({ ...ok, only: new Set([COLD_PROFILES_PHASE, "launch"]) })[0], /runs alone/);
  assert.match(coldProfilesProblems({ ...ok, seed: "big" })[0], /runs alone/);
  assert.match(coldProfilesProblems({ ...ok, profileCount: "1" })[0], /--profile-count/);
  assert.match(coldProfilesProblems({ ...ok, profileTabs: "0" })[0], /--profile-tabs/);
  assert.match(coldProfilesProblems({ ...ok, profileTabs: "two" })[0], /--profile-tabs/);
  assert.ok(GPUI_PHASES.includes(COLD_PROFILES_PHASE));
  assert.deepEqual(gpuiPhaseProblems([COLD_PROFILES_PHASE]), []);
});

test("coldprofiles laps five profiles unless --profile-count names another count", () => {
  assert.equal(COLD_PROFILE_COUNT, 5);
  assert.equal(coldProfileCount(["node", "native-bench.mjs", "--only", "coldprofiles"], "4"), "5");
  assert.equal(coldProfileCount(["node", "native-bench.mjs", "--profile-count", "3"], "3"), "3");
  assert.equal(coldProfileCount(["node", "native-bench.mjs", "--profile-count=8"], "8"), "8");
});

test("the summary pools every run's cold and warm swipes into p50, p90 and the slowest", () => {
  const swipe = (ms, landed = true) => ({ ms, landed });
  const runs = [
    { cold: [swipe(300), swipe(500), swipe(NaN, false)], warm: [swipe(40), swipe(60), swipe(50)] },
    { cold: [swipe(400), swipe(700), swipe(350)], warm: [swipe(45), swipe(55), swipe(70)] },
  ];
  const rows = Object.fromEntries(summary({ launch: [], session: [], coldprofiles: runs }).map((r) => [r.name, r.median]));
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.coldP50], 400);
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.coldP90], 700);
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.coldMax], 700);
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.warmP50], 50);
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.warmP90], 70);
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.warmMax], 70);
  assert.equal(rows[COLD_PROFILE_ROW_NAMES.missed], 1);
  const none = [];
  coldProfileRows([], (...a) => none.push(a));
  assert.deepEqual(none, []);
  assert.ok(!summary({ launch: [], session: [] }).some((r) => r.name.startsWith("coldprofiles")));
});

test("native-bench documents coldprofiles and --profile-tabs in its help", () => {
  const r = spawnSync(process.execPath, [join(here, "native-bench.mjs"), "--help"], { encoding: "utf8", timeout: 30_000 });
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /coldprofiles/);
  assert.match(r.stdout, /--profile-tabs <n>/);
});

test("native-bench refuses a bad coldprofiles run before it prepares or launches anything", () => {
  for (const [args, message] of [
    [["--only", "coldprofiles,launch"], /--only coldprofiles runs alone/],
    [["--only", "coldprofiles", "--seed", "big"], /--seed big works with/],
    [["--only", "coldprofiles", "--profile-count", "1"], /--profile-count wants a whole number of at least 2/],
    [["--only", "coldprofiles", "--profile-tabs", "0"], /--profile-tabs wants a whole number of at least 1/],
  ]) {
    const r = bench(args);
    assert.equal(r.status, 64, `${args.join(" ")}: ${r.stderr}`);
    assert.match(r.stderr, message);
    assert.equal(r.tools, false);
  }
  const legacy = bench(["--only", "coldprofiles"], false);
  assert.equal(legacy.status, 64, legacy.stderr);
  assert.match(legacy.stderr, /the coldprofiles phase drives the GPUI app's control socket/);
});

test("native-bench takes --only coldprofiles with settings on the GPUI app", () => {
  const r = bench(["--only", "coldprofiles", "--profile-count", "3", "--profile-tabs", "2", "--setting", "unloadProfilesAfter=5m", "--runs", "0"]);
  assert.notEqual(r.status, 64, r.stderr);
  assert.doesNotMatch(r.stderr, /no phase "coldprofiles"|can't run coldprofiles|--setting and --control-setting work with|ERR_PARSE_ARGS|Unknown option/);
});
