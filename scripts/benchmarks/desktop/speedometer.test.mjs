import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { quitOnSignal, QUIT_SIGNALS, appFingerprint, bundlePids, bundleVersion, plistStrings, readPlist, cpuDelta, RunAborted, suiteFingerprint, waitUnlessFailed, positiveInteger, RUN_TO_END, runIdentity, serve, staleRuns, suiteFile, cpuSeconds, launchArgs, launchEnv, markdown, pairs, processKind, report, rotation, scoreFromMetrics, summarize, openArgs, seedTabs, MIN_SEED_TABS, savedTabCount, scratchDataDir, seedsOnlyFreshProfiles } from "./speedometer.mjs";
import { writeSeed } from "./seed.mjs";

test("every app leads one round in turn", () => {
  assert.deepEqual(rotation(["a", "b", "c"], 0), ["a", "b", "c"]);
  assert.deepEqual(rotation(["a", "b", "c"], 1), ["b", "c", "a"]);
  assert.deepEqual(rotation(["a", "b", "c"], 5), ["c", "a", "b"]);
});

test("name=value options group by name and keep the rest of the value", () => {
  const map = pairs(["ardia=ARDIA_INSTANCE=a=b", "chrome=--x", "ardia=K=V"]);
  assert.deepEqual(map.get("ardia"), ["ARDIA_INSTANCE=a=b", "K=V"]);
  assert.deepEqual(map.get("chrome"), ["--x"]);
  assert.throws(() => pairs(["novalue"]));
});

test("Ardia launches in its own background mode, every other app as plain Chromium", () => {
  const ardia = launchEnv("ardia-pgo", { home: "/h", port: 9 });
  assert.equal(ardia.ARDIA_BACKGROUND, "1");
  assert.equal(ardia.ARDIA_DATA_DIR, "/h/data");
  assert.equal(ardia.ARDIA_REMOTE_DEBUGGING_PORT, "9");
  assert.equal(launchEnv("chrome", { home: "/h", port: 9 }).ARDIA_BACKGROUND, undefined);
  assert.ok(launchArgs("ardia", { home: "/h", port: 9 }).includes("--no-onboarding"));
  const chrome = launchArgs("chrome", { home: "/h", port: 9, extra: ["--x"] });
  assert.ok(chrome.includes("--user-data-dir=/h/udd") && chrome.includes("--remote-debugging-port=9") && chrome.includes("--x"));
  assert.ok(!chrome.some((a) => a.startsWith("--remote-allow-origins")), "no web origin may drive the instance");
  for (const name of ["ardia", "helium"]) assert.ok(launchArgs(name, { home: "/h", port: 9 }).includes("--disable-backgrounding-occluded-windows"));
});

test("Speedometer's metrics become a score and per-suite means", () => {
  const metrics = {
    "TodoMVC-React": { name: "TodoMVC-React", mean: 20, delta: 1, values: [19, 21] },
    "TodoMVC-React/Adding100Items": { mean: 5 },
    "Iteration-0-Total": { mean: 300 },
    Geomean: { mean: 12 },
    Score: { mean: 80, delta: 2, values: [79, 81] },
  };
  const r = scoreFromMetrics(metrics);
  assert.equal(r.score, 80);
  assert.deepEqual(Object.keys(r.suites), ["TodoMVC-React"]);
  assert.throws(() => scoreFromMetrics({ Score: { mean: 0 } }));
});

test("a front instance is activated and Ardia leaves its background mode for it", () => {
  assert.deepEqual(openArgs(), ["-g", "-n"]);
  assert.deepEqual(openArgs({ front: true }), ["-n"]);
  assert.equal(launchEnv("ardia", { home: "/h", port: 9, front: true }).ARDIA_BACKGROUND, "0");
  assert.equal(launchEnv("ardia", { home: "/h", port: 9 }).ARDIA_BACKGROUND, "1");
  assert.equal(launchEnv("helium", { home: "/h", port: 9, front: true }).ARDIA_BACKGROUND, undefined);
});

test("only an Ardia profile is seeded, with enough tabs for both seeded profiles", () => {
  assert.equal(seedTabs("ardia-tabs", "200"), 200);
  assert.equal(seedTabs("ardia", String(MIN_SEED_TABS)), MIN_SEED_TABS);
  assert.throws(() => seedTabs("helium", "200"), /Ardia profile only/);
  assert.throws(() => seedTabs("ardia", String(MIN_SEED_TABS - 1)), /at least 72/);
  assert.throws(() => seedTabs("ardia", "lots"));
  const dir = mkdtempSync(join(tmpdir(), "sp-seed-"));
  try {
    writeSeed(dir, "http://127.0.0.1:9472", "0.2.52", { tabs: 200 });
    assert.equal(savedTabCount(join(dir, "session.json")), 200);
    const { tabs } = JSON.parse(readFileSync(join(dir, "session.json"), "utf8"));
    assert.ok(tabs.every((t) => t.url.startsWith("http://127.0.0.1:9472/")), "seeded tabs stay on the suite's own server");
    assert.equal(savedTabCount(join(dir, "missing.json")), null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("seeding never writes into a data dir other than the run's own fresh one", () => {
  const home = "/out/runs/00-ardia-tabs/home";
  assert.equal(scratchDataDir(launchEnv("ardia-tabs", { home, port: 9 }), home), join(home, "data"));
  const elsewhere = launchEnv("ardia-tabs", { home, port: 9, extra: ["ARDIA_DATA_DIR=/Users/me/Library/Application Support/Ardia"] });
  assert.throws(() => scratchDataDir(elsewhere, home), /only seeds the run's own fresh profile/);
  assert.throws(() => seedsOnlyFreshProfiles("ardia-tabs", ["ARDIA_DATA_DIR=/Users/me/live"]), /can't be combined/);
  assert.doesNotThrow(() => seedsOnlyFreshProfiles("ardia-tabs", ["ARDIA_INSTANCE=allowOcclusion"]));
  assert.doesNotThrow(() => seedsOnlyFreshProfiles("ardia-tabs"));
});

test("each suite's steps split into sync and async time, summed per suite and per run", () => {
  const metrics = {
    "TodoMVC-React": { mean: 20 },
    "TodoMVC-React/Adding100Items": { mean: 9 },
    "TodoMVC-React/Adding100Items/Sync": { mean: 6 },
    "TodoMVC-React/Adding100Items/Async": { mean: 3 },
    "TodoMVC-React/Deleting/Sync": { mean: 8 },
    "TodoMVC-React/Deleting/Async": { mean: 3 },
    "Editor-TipTap": { mean: 30 },
    "Editor-TipTap/Long/Sync": { mean: 25 },
    "Editor-TipTap/Long/Async": { mean: 5 },
    "Iteration-0-Total": { mean: 300 },
    Score: { mean: 80 },
  };
  const r = scoreFromMetrics(metrics);
  assert.deepEqual([r.suites["TodoMVC-React"].sync, r.suites["TodoMVC-React"].async], [14, 6]);
  assert.deepEqual([r.sync, r.async], [39, 11]);
  const runs = [{ name: "a", ok: true, round: 0, version: "1", ...r, seconds: 1 }, { name: "b", ok: true, round: 0, version: "1", score: 70, seconds: 1, suites: { "TodoMVC-React": { mean: 20 } } }];
  const table = markdown(report(runs));
  assert.match(table, /\| All suites, sync \(ms, median\) \| 39\.00 \| – \|/);
  assert.match(table, /\| TodoMVC-React sync \/ async \(ms, median\) \| 14\.00 \/ 6\.00 \| – \/ – \|/);
});

test("CPU time parses ps's formats and splits by process kind", () => {
  assert.equal(cpuSeconds("0:01.50"), 1.5);
  assert.equal(cpuSeconds("1:02:03.00"), 3723);
  assert.equal(cpuSeconds("1-00:00:00.00"), 86400);
  assert.equal(processKind("/A/Ardia"), "browser");
  assert.equal(processKind("/A/Helper (GPU) --type=gpu-process"), "gpu-process");
  assert.equal(processKind("/A/Helper --type=renderer --extension-process"), "extension");
  assert.equal(processKind("/A/Helper --type=utility --utility-sub-type=network.mojom.NetworkService"), "utility:NetworkService");
  const before = { 1: { kind: "browser", cpu: 1 }, 2: { kind: "renderer", cpu: 5 } };
  const after = { 1: { kind: "browser", cpu: 3 }, 2: { kind: "renderer", cpu: 9 }, 3: { kind: "renderer", cpu: 1 } };
  assert.deepEqual(cpuDelta(before, after), { browser: 2, renderer: 5 });
});

test("the report keeps failed runs out of the numbers and counts them", () => {
  const runs = [
    { name: "a", ok: true, round: 0, version: "1", score: 70, seconds: 20, cpu: { renderer: 10 }, suites: { S: { mean: 10 } } },
    { name: "a", ok: true, round: 1, version: "1", score: 72, seconds: 22, cpu: { renderer: 12 }, suites: { S: { mean: 12 } } },
    { name: "a", ok: false, round: 2, error: "x" },
    { name: "a", ok: false, round: 0, error: "retried and passed" },
    { name: "b", ok: true, version: "2", score: 75, seconds: 19, cpu: { renderer: 9 }, suites: { S: { mean: 9 } } },
  ];
  const r = report(runs);
  assert.equal(r.browsers.a.score.median, 71);
  assert.equal(r.browsers.a.best, 72);
  assert.equal(r.browsers.a.failed, 1);
  assert.equal(r.browsers.a.suites.S.median, 11);
  assert.equal(r.browsers.a.cpu.renderer, 11);
  assert.match(markdown(r), /\| Score, median \(n\) \| 71\.00 \(2\) \| 75\.00 \(1\) \|/);
});

test("summaries use the sample standard deviation", () => {
  const s = summarize([1, 2, 3, 4]);
  assert.equal(s.median, 2.5);
  assert.equal(s.mean, 2.5);
  assert.ok(Math.abs(s.sd - 1.2909944) < 1e-6);
  assert.deepEqual(summarize([]), { n: 0 });
});

test("leftover processes are found by the copy's bundle path, never a neighbour's", () => {
  const rows = [
    { pid: 1, command: "/s/apps/chrome/Google Chrome.app/Contents/MacOS/Google Chrome --x" },
    { pid: 2, command: "/s/apps/chrome/Google Chrome.app/Contents/Frameworks/F/Helpers/Google Chrome Helper --type=renderer" },
    { pid: 3, command: "/s/apps/chrome/Google Chrome.app2/Contents/MacOS/Other" },
    { pid: 4, command: "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" },
  ];
  assert.deepEqual(bundlePids(rows, "/s/apps/chrome/Google Chrome.app"), [1, 2]);
});

test("counts are positive integers", () => {
  assert.equal(positiveInteger("rounds", "5"), 5);
  for (const bad of ["0", "-1", "1.5", "five", ""]) assert.throws(() => positiveInteger("rounds", bad), /--rounds must be a whole number/);
  assert.equal(positiveInteger("port", "65535", 65535), 65535);
  assert.throws(() => positiveInteger("port", "70000", 65535), /from 1 to 65535/);
});

test("the run is awaited through Speedometer's own completion callbacks, with no polling in the page", async () => {
  const calls = [];
  const client = {
    didFinishLastIteration: (m) => calls.push(["finish", m]),
    handleError: (e) => calls.push(["error", e]),
    start() { this.didFinishLastIteration({ Score: { mean: 80 } }); },
    _isRunning: true,
  };
  const page = new Function("globalThis", "performance", `return ${RUN_TO_END};`);
  const done = await page({ benchmarkClient: client }, { now: () => 0 });
  assert.equal(done.ok, true);
  assert.deepEqual(done.metrics, { Score: { mean: 80 } });
  assert.deepEqual(calls, [["finish", { Score: { mean: 80 } }]]);
  const failing = { ...client, start() { this.handleError(new Error("boom")); }, _isRunning: true };
  const failed = await page({ benchmarkClient: failing }, { now: () => 0 });
  assert.deepEqual([failed.ok, failed.error], [false, "boom"]);
});

test("a run that never starts fails at once instead of waiting out the timeout", async () => {
  const page = new Function("globalThis", "performance", `return ${RUN_TO_END};`);
  const alerting = { didFinishLastIteration() {}, handleError() {}, _isRunning: false };
  const scope = { benchmarkClient: alerting };
  alerting.start = () => scope.alert('No suites selected - "Nope" does not exist.');
  assert.deepEqual(await page(scope, { now: () => 0 }), { ok: false, ms: 0, error: 'No suites selected - "Nope" does not exist.' });
  const idle = { didFinishLastIteration() {}, handleError() {}, start() {}, _isRunning: false };
  assert.equal((await page({ benchmarkClient: idle }, { now: () => 0 })).error, "Speedometer didn't start");
});

test("the suite server serves files inside the checkout and nothing outside it", async () => {
  const root = mkdtempSync(join(tmpdir(), "speedometer-suite-"));
  mkdirSync(join(root, "resources"));
  writeFileSync(join(root, "index.html"), "<p>home</p>");
  writeFileSync(join(root, "resources", "main.mjs"), "export {};");
  writeFileSync(join(tmpdir(), "speedometer-outside.txt"), "secret");
  assert.equal(suiteFile(root, "/").file, join(realpathSync(root), "index.html"));
  assert.equal(suiteFile(root, "/resources/main.mjs?x=1").type, "text/javascript");
  assert.equal(suiteFile(root, "/resources").status, 404);
  assert.equal(suiteFile(root, "/missing.js").status, 404);
  assert.equal(suiteFile(root, "/%E0%A4%A").status, 400);
  assert.equal(suiteFile(root, "/..%2Fspeedometer-outside.txt").status, 403);
  symlinkSync(join(tmpdir(), "speedometer-outside.txt"), join(root, "leak.txt"));
  assert.equal(suiteFile(root, "/leak.txt").status, 403);
  const server = await serve(root, 0);
  try {
    const base = `http://127.0.0.1:${server.address().port}`;
    const page = await fetch(`${base}/index.html`);
    assert.equal(page.status, 200);
    assert.equal(page.headers.get("cache-control"), null);
    assert.equal(await page.text(), "<p>home</p>");
    assert.equal((await fetch(`${base}/%E0%A4%A`)).status, 400);
    assert.equal((await fetch(`${base}/index.html`)).status, 200);
  } finally {
    server.close();
  }
});

test("a resumed out dir refuses runs measured with another app, build or setting", () => {
  const base = { app: "/s/A.app", version: "1", iterations: 10, suites: "", settle: 20, env: [], args: [], preload: [] };
  const id = runIdentity(base);
  assert.equal(runIdentity({ ...base }), id);
  for (const change of [{ app: "/s/B.app" }, { version: "2" }, { iterations: 5 }, { suites: "TodoMVC-React" }, { args: ["--x"] }, { preload: ["abc"] }])
    assert.notEqual(runIdentity({ ...base, ...change }), id, JSON.stringify(change));
  const identities = new Map([["ardia", id]]);
  const done = [
    { name: "ardia", round: 0, identity: id },
    { name: "ardia", round: 1, identity: "old" },
    { name: "ardia", round: 2 },
    { name: "chrome", round: 0, identity: "anything" },
  ];
  assert.deepEqual(staleRuns(done, identities), ["ardia round 2", "ardia round 3"]);
});

test("a failure seen during the settle ends the wait at once, even with an empty dialog message", async () => {
  const state = { failure: null };
  const started = Date.now();
  setTimeout(() => (state.failure ??= new RunAborted(`Speedometer showed a dialog: ${JSON.stringify("")}`)), 30);
  await assert.rejects(waitUnlessFailed(5000, state, 10), (e) => e instanceof RunAborted && e.message === 'Speedometer showed a dialog: ""');
  assert.ok(Date.now() - started < 1000);
  await waitUnlessFailed(20, { failure: null }, 5);
});

test("resume checks every saved run, failed ones too", () => {
  const identities = new Map([["chrome", "B"]]);
  const saved = [
    { name: "chrome", round: 0, ok: true, identity: "B" },
    { name: "chrome", round: 1, ok: false, identity: "A" },
  ];
  assert.deepEqual(staleRuns(saved, identities), ["chrome round 2"]);
});

test("a rebuild at the same path and version is a different build", () => {
  const app = join(mkdtempSync(join(tmpdir(), "speedometer-app-")), "Fake.app");
  const engine = join(app, "Contents/Frameworks/Fake Framework.framework/Versions/A");
  mkdirSync(join(app, "Contents/MacOS"), { recursive: true });
  mkdirSync(engine, { recursive: true });
  symlinkSync("A", join(app, "Contents/Frameworks/Fake Framework.framework/Versions/Current"));
  writeFileSync(join(app, "Contents/Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
    <key>CFBundleExecutable</key><string>Fake</string><key>CFBundleShortVersionString</key><string>1.0</string></dict></plist>`);
  writeFileSync(join(app, "Contents/MacOS/Fake"), "host 1");
  writeFileSync(join(engine, "Fake Framework"), "engine 1");
  const first = appFingerprint(app);
  assert.equal(appFingerprint(app), first);
  writeFileSync(join(engine, "Fake Framework"), "engine 2");
  const rebuiltEngine = appFingerprint(app);
  assert.notEqual(rebuiltEngine, first);
  writeFileSync(join(app, "Contents/MacOS/Fake"), "host 2");
  assert.notEqual(appFingerprint(app), rebuiltEngine);
  const withoutBlocker = appFingerprint(app);
  const blocker = join(app, "Contents/Resources/Extensions/ublock");
  mkdirSync(join(blocker, "js"), { recursive: true });
  writeFileSync(join(blocker, "manifest.json"), "{}");
  const script = join(blocker, "js/contentscript.js");
  writeFileSync(script, "a");
  const enabled = appFingerprint(app);
  assert.notEqual(enabled, withoutBlocker);
  writeFileSync(script, "b");
  assert.notEqual(appFingerprint(app), enabled);
});

test("the suite's identity follows its files, not its git metadata", () => {
  const root = mkdtempSync(join(tmpdir(), "speedometer-checkout-"));
  mkdirSync(join(root, "resources"));
  mkdirSync(join(root, ".git"));
  writeFileSync(join(root, "index.html"), "a");
  writeFileSync(join(root, "resources", "tests.mjs"), "suites v1");
  const first = suiteFingerprint(root);
  writeFileSync(join(root, ".git", "HEAD"), "ref: refs/heads/other");
  assert.equal(suiteFingerprint(root), first);
  writeFileSync(join(root, "resources", "tests.mjs"), "suites v2");
  assert.notEqual(suiteFingerprint(root), first);
});

test("Info.plist strings are read in plain JS, so Linux CI needs no PlistBuddy", () => {
  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key>
  <string>Google Chrome</string>
  <key>CFBundleShortVersionString</key>	<string> 159.0.8154.59 </string>
  <key>CFBundleName</key><string>A &amp; B &lt;&#x41;&#66;&gt;</string>
  <key>LSMinimumSystemVersion</key><integer>12</integer>
</dict></plist>`;
  assert.deepEqual(plistStrings(xml), { CFBundleExecutable: "Google Chrome", CFBundleShortVersionString: "159.0.8154.59", CFBundleName: "A & B <AB>" });
  const app = join(mkdtempSync(join(tmpdir(), "speedometer-plist-")), "X.app");
  mkdirSync(join(app, "Contents"), { recursive: true });
  writeFileSync(join(app, "Contents/Info.plist"), xml);
  assert.deepEqual(bundleVersion(app), { version: "159.0.8154.59", executable: join(app, "Contents/MacOS/Google Chrome") });
  writeFileSync(join(app, "Contents/Info.plist"), "<plist><dict><key>CFBundleExecutable</key><string>Y</string><key>CFBundleVersion</key><string>7</string></dict></plist>");
  assert.equal(bundleVersion(app).version, "7");
  writeFileSync(join(app, "Contents/Info.plist"), "<plist><dict></dict></plist>");
  assert.throws(() => bundleVersion(app), /names no CFBundleExecutable/);
  const binary = join(app, "binary.plist");
  writeFileSync(binary, Buffer.concat([Buffer.from("bplist00"), Buffer.alloc(32)]));
  assert.throws(() => readPlist(binary, "linux"), /binary plist, which only macOS can read/);
});

test("a binary Info.plist is converted with plutil on macOS", { skip: process.platform !== "darwin" && "binary plists are only read on macOS" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "speedometer-bplist-"));
  const file = join(dir, "Info.plist");
  writeFileSync(file, "<plist><dict><key>CFBundleExecutable</key><string>Ardia</string><key>CFBundleShortVersionString</key><string>0.3.0</string></dict></plist>");
  execFileSync("/usr/bin/plutil", ["-convert", "binary1", file]);
  assert.equal(readFileSync(file).subarray(0, 6).toString("latin1"), "bplist");
  assert.deepEqual(readPlist(file), { CFBundleExecutable: "Ardia", CFBundleShortVersionString: "0.3.0" });
});

test("results written under the suite's own folder don't change its fingerprint", () => {
  const root = mkdtempSync(join(tmpdir(), "speedometer-outin-"));
  mkdirSync(join(root, "resources"));
  writeFileSync(join(root, "index.html"), "a");
  writeFileSync(join(root, "resources", "tests.mjs"), "suites v1");
  const out = join(root, "results");
  mkdirSync(out);
  const first = suiteFingerprint(root, out);
  writeFileSync(join(out, "runs.jsonl"), '{"name":"chrome","round":0,"ok":true}\n');
  mkdirSync(join(out, "runs", "00-chrome"), { recursive: true });
  writeFileSync(join(out, "runs", "00-chrome", "Preferences"), "{}");
  assert.equal(suiteFingerprint(root, out), first);
  writeFileSync(join(root, "results-notes.txt"), "outside the out dir");
  assert.notEqual(suiteFingerprint(root, out), first);
  assert.equal(suiteFingerprint(root, join(tmpdir(), "elsewhere")), suiteFingerprint(root));
});

test("the harness cleans up and exits 130 on every quit signal, hangup included", { skip: process.platform === "win32" && "no POSIX signals" }, async () => {
  const harness = new URL("./speedometer.mjs", import.meta.url).href;
  for (const signal of QUIT_SIGNALS) {
    const child = spawn(process.execPath, ["--input-type=module", "-e",
      `const { quitOnSignal } = await import(${JSON.stringify(harness)}); quitOnSignal(${JSON.stringify(signal)}); console.log("armed"); setInterval(() => {}, 1000);`],
    { stdio: ["ignore", "pipe", "pipe"] });
    await new Promise((armed) => child.stdout.once("data", armed));
    const exited = new Promise((done) => child.once("exit", (code, killedBy) => done({ code, killedBy })));
    child.kill(signal);
    assert.deepEqual(await exited, { code: 130, killedBy: null }, signal);
  }
});
