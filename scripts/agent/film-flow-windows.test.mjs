import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { SCENARIOS, UsageError, buildSessionSeed, checkAppPath } from "./film-flow-lib.mjs";
import { FILMING, checkPublishedSum, onHostedRunner, recorderSteps, windowOnDesktop, windowsDeps } from "./film-flow-windows.mjs";

const recorder = readFileSync(new URL("../windows/film-gpui.ps1", import.meta.url), "utf8");
const adapter = readFileSync(new URL("./film-flow-windows.mjs", import.meta.url), "utf8");
const DECIDED = { sharing: false, installId: null, decidedAt: 1 };
const sideOf = (name, extra = {}) => ({ sessionSeed: buildSessionSeed({ scenario: SCENARIOS[name], mode: "light" }), telemetrySeed: DECIDED, ...extra });

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "film-windows-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test("a scenario's settings, page and hidden sidebar reach the recorder before it says it is filming", () => {
  const steps = recorderSteps(sideOf("sidebar-peek-corners"), []);
  const filming = steps.indexOf(`note ${FILMING}`);
  for (const step of ['setting appearance "light"', "setting cliControl true", "setting pageFrame 5", "open https://example.com/", 'control input {"actions":[{"type":"key","key":"ctrl-s"}]}']) {
    assert.ok(steps.indexOf(step) >= 0 && steps.indexOf(step) < filming, step);
  }
  assert.deepEqual(steps.slice(filming), [`note ${FILMING}`]);
  assert.ok(!recorderSteps(sideOf("peek"), []).some((step) => /^(open|control) /.test(step)));
});

test("the recorder knows every step it is sent and still prints what film-flow reads", () => {
  for (const step of recorderSteps(sideOf("sidebar-peek-corners"), [])) assert.match(recorder, new RegExp(`^ +"${step.split(" ")[0]}" \\{`, "m"));
  assert.match(recorder, /Say "window \$\(\$rect\.Left\),\$\(\$rect\.Top\) to \$\(\$rect\.Right\),\$\(\$rect\.Bottom\) on a \$\(\$screen\.Width\)x\$\(\$screen\.Height\) desktop/);
  assert.match(recorder, /Say "\$method \$json  ->  \$\(if \(\$reply\.error\)/);
  assert.match(recorder, /"ardia-film-\$/);
  assert.match(recorder, /GetTempPath\(\)/);
});

test("a scenario whose starting state the recorder can't set is refused", () => {
  assert.throws(() => recorderSteps(sideOf("sidebar-outer-edge"), []), /seeds a theme/);
  assert.throws(() => recorderSteps(sideOf("peek", { telemetrySeed: { sharing: false } }), []), /telemetry/);
  assert.throws(() => recorderSteps(sideOf("peek", { seesReleaseNotes: true }), []), /release notes/);
});

test("a scenario that needs a real pointer is refused instead of filmed doing nothing", () => {
  const refused = Object.values(SCENARIOS).filter(({ name, actions }) => {
    try {
      recorderSteps(sideOf("sidebar"), actions);
      return false;
    } catch (error) {
      assert.match(error.message, /film-windows/, name);
      return true;
    }
  });
  assert.deepEqual(refused.map(({ name }) => name).sort(), ["media-marquee", "peek", "swipe-history"]);
});

test("the recording is cropped to the part of Ardia's window that is on the desktop", () => {
  assert.deepEqual(windowOnDesktop("[before] window 8,8 to 1433,829 on a 1440x900 desktop, in front: True"), { x: 16, y: 10, width: 1408, height: 810 });
  assert.deepEqual(windowOnDesktop("window -7,0 to 1447,907 on a 1440x900 desktop"), { x: 1, y: 2, width: 1438, height: 896 });
  assert.throws(() => windowOnDesktop("starting"), /never said where/);
  const ready = "window 8,8 to 1433,829 on a 1440x900 desktop\n";
  assert.ok(windowOnDesktop(`${ready}[after] input {"a":1}  ->  {"queued":2}\n`));
  assert.throws(() => windowOnDesktop(`${ready}[after] input {"a":1}  ->  refused: not here\n`), /refused a step/);
});

test("the recorder films until it is told to stop, however slow a step is", () => {
  for (const { actions, window } of Object.values(SCENARIOS).filter((scenario) => scenario.window !== "settings" && !["media-marquee", "peek", "swipe-history"].includes(scenario.name))) {
    assert.equal(recorderSteps(sideOf("sidebar"), actions, window).at(-1), `note ${FILMING}`);
  }
  assert.match(recorder, /\[switch\]\$Live/);
  assert.match(recorder, /if \(\$null -eq \$line\.Result -or \$line\.Result\.Trim\(\) -eq "stop"\) \{ return \}/);
  assert.match(adapter, /"-Live"\]/);
  assert.match(adapter, /stdin\.end\("stop\\n"\)/);
});

test("a scenario that films the Settings window is refused, since the recorder crops to the main one", () => {
  const settings = Object.values(SCENARIOS).filter(({ window }) => window !== "main");
  assert.ok(settings.some(({ name }) => name === "settings-general"));
  for (const { actions, window } of settings) assert.throws(() => recorderSteps(sideOf("sidebar"), actions, window), /films the settings window/);
});

test("the film's start is the time ffmpeg wrote down, not the time its file was finished", () => {
  assert.match(recorder, /"FFREPORT"\] = "file=\$Side-ffmpeg\.log:level=32"/);
  assert.match(adapter, /recordingStartMs\(readFileSync\(report, "utf8"\)\)/);
  assert.doesNotMatch(adapter, /mtimeMs/);
});

test("an installer runs only when it matches its published checksum", (t) => {
  const setup = join(scratch(t), "Ardia-1.2.3-windows-x64-setup.exe");
  writeFileSync(setup, "installer");
  assert.throws(() => checkPublishedSum(setup), /needs its published/);
  writeFileSync(`${setup}.sha256`, `${"0".repeat(64)}  Ardia.exe\n`);
  assert.throws(() => checkPublishedSum(setup), /doesn't match/);
  writeFileSync(`${setup}.sha256`, `${createHash("sha256").update("installer").digest("hex")}  Ardia.exe\n`);
  checkPublishedSum(setup);
});

test("Windows takes an installer or a copied folder, never an installed Ardia", (t) => {
  const app = join(scratch(t), "Ardia");
  mkdirSync(app);
  assert.throws(() => checkAppPath(app, { platform: "win32" }), UsageError);
  writeFileSync(join(app, "Ardia.exe"), "");
  assert.ok(checkAppPath(app, { platform: "win32" }));
  assert.ok(checkAppPath("/x/Ardia-1.2.3-windows-x64-setup.exe", { platform: "win32" }));
  const installed = "C:\\Users\\me\\AppData\\Local\\Programs\\Ardia";
  assert.throws(() => checkAppPath(installed, { platform: "win32", real: () => installed }), /installed/);
});

test("nobody's own Windows desktop is taken over", (t) => {
  assert.equal(onHostedRunner({ GITHUB_ACTIONS: "true", RUNNER_ENVIRONMENT: "self-hosted" }), false);
  assert.equal(onHostedRunner({}), false);
  if (!onHostedRunner()) assert.throws(() => windowsDeps().prepareAppCopy(scratch(t), scratch(t)), /only runs on a GitHub-hosted runner/);
});
