import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { EventEmitter } from "node:events";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { PassThrough } from "node:stream";
import test from "node:test";
import vm from "node:vm";

import {
  APPROVALS_NAME,
  CHECK_CLIENT_METHODS,
  CONTROL_PROTOCOL,
  buildCheckClient,
  clientControl,
  controlApprovalKey,
  inspectExecutable,
  seedControlApproval,
  waitForSocket,
  waitForBlockerStatus,
  CHECKS,
  KNOWN_GAPS,
  NOT_SET_UP,
  EXTENSIONS_PROBE,
  UBO_ID,
  spawnPlan,
  checkBlocking,
  FIXTURE_TITLE,
  checkExtensionsPage,
  checkSettingsPage,
  classify,
  gapOf,
  connectControl,
  connectFirst,
  controlEndpoints,
  failed,
  hostPlatform,
  judgeBlockerSettings,
  judgeCopy,
  judgeExtensionsList,
  judgeExtensionsPage,
  judgeSettingsPage,
  judgeUboMissing,
  judgeUpdates,
  knownGaps,
  launchArgs,
  launchEnv,
  launcherOf,
  linuxFamily,
  markdown,
  packagedResourcesHash,
  parseArgs,
  permanentControlError,
  pollUntil,
  runFeatureChecks,
  SETTINGS_PROBE,
  stillLoading,
  seedSession,
  startFixture,
  WINDOWS_FAMILY_SCRIPT,
  familyPids,
  parsePidLines,
  psFamily,
  stopFamily,
  updatesExpectation,
  windowsPipes,
  wrongPlatformCopy,
} from "./verify-packaged-features.mjs";
import { devtools as cdpSession, uboReady } from "./lib/instance.mjs";

const MAC_SYNC_COPY = [
  "iCloud Drive is off on this Mac",
  "Turn on iCloud Drive in System Settings, or pick any folder that syncs, like Dropbox.",
  "Open iCloud Settings",
  "Syncing will stop on this device. Everything on this Mac stays as it is.",
  "End-to-end encrypted through iCloud Drive › Ardia Sync.",
];
const PORTABLE_SYNC_COPY = [
  "Your sync folder is unavailable",
  "Choose a folder that syncs, like one in OneDrive or Dropbox.",
  "Choose Folder…",
  "Syncing will stop on this device. Everything on this PC stays as it is.",
];
const READY_BLOCKER = { loaded: true, ready: true, enabled: true, settingsAvailable: true, lists: 6, enabledLists: 4, networkFilters: 90_000, cosmeticFilters: 40_000, error: null };
const SET_UP = { started: true, configured: false, buildConfigured: true, backendAvailable: true, notSetUp: NOT_SET_UP, buildNotSetUp: null, channel: "nightly", canCheck: true, version: "0.3.0" };
const NOT_CONFIGURED = { ...SET_UP, buildConfigured: false, buildNotSetUp: NOT_SET_UP };
const UBO_TARGET = { type: "background_page", url: `chrome-extension://${UBO_ID}/background.html` };

test("parseArgs reads the launch and attach forms and refuses what can't run", () => {
  const launched = parseArgs(["--app", "/tmp/Ardia.app", "--platform", "macos", "--out", "/tmp/out"]);
  assert.equal(launched.platform, "macos");
  assert.equal(launched.expectUpdates, "auto");
  assert.equal(launched.timeoutSeconds, 90);
  const attached = parseArgs(["--attach-data", "/tmp/data", "--cdp-port", "9333", "--platform", "windows", "--out", "/tmp/out", "--known", "copy.platform", "--only", "copy.platform,updates.configured", "--enforce-all"]);
  assert.equal(attached.attachData, "/tmp/data");
  assert.equal(attached.cdpPort, 9333);
  assert.deepEqual(attached.known, ["copy.platform"]);
  assert.deepEqual(attached.only, ["copy.platform", "updates.configured"]);
  assert.equal(attached.enforceAll, true);
  assert.equal(parseArgs(["-h"]).help, true);
  assert.throws(() => parseArgs(["--app", "/tmp/a"]), /--out is required/);
  assert.throws(() => parseArgs(["--out", "/tmp/out"]), /--app is required unless attaching/);
  assert.throws(() => parseArgs(["--attach-socket", "/tmp/s", "--out", "/tmp/out"]), /--cdp-port is required/);
  assert.throws(() => parseArgs(["--attach-socket", "/tmp/s", "--attach-data", "/tmp/d", "--cdp-port", "1", "--out", "/tmp/out"]), /at most one/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--platform", "beos"]), /--platform must be one of/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--only", "nope"]), /no check nope/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--cdp-port", "70000"]), /1\.\.65535/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--expect-updates", "maybe"]), /auto, configured or off/);
  assert.throws(() => parseArgs(["--app"]), /--app needs a value/);
  assert.throws(() => parseArgs(["--bogus"]), /unknown argument --bogus/);
});

test("hostPlatform maps Node's platform names", () => {
  assert.equal(hostPlatform("darwin"), "macos");
  assert.equal(hostPlatform("win32"), "windows");
  assert.equal(hostPlatform("linux"), "linux");
});

test("every known gap names a real check and an issue", () => {
  const ids = CHECKS.map((check) => check.id);
  for (const [platform, gaps] of Object.entries(KNOWN_GAPS)) {
    for (const [id, entry] of Object.entries(gaps)) {
      assert.ok(ids.includes(id), `${platform} lists unknown check ${id}`);
      assert.match(gapOf(entry).issue, /^#\d+$/, `${platform} ${id} names no issue`);
    }
  }
  assert.deepEqual(KNOWN_GAPS.macos, {}, "macOS ships every feature, so it enforces every check");
});

test("Settings copy naming the Mac fails on Windows and Linux but not on macOS", () => {
  assert.deepEqual(wrongPlatformCopy(MAC_SYNC_COPY, "macos"), []);
  const hits = wrongPlatformCopy(MAC_SYNC_COPY, "windows");
  assert.deepEqual([...new Set(hits.map((hit) => hit.needle))].sort(), ["Open iCloud Settings", "iCloud Drive", "this Mac"]);
  assert.equal(judgeCopy(MAC_SYNC_COPY, "linux").ok, false);
  assert.match(judgeCopy(MAC_SYNC_COPY, "windows").detail, /"iCloud Drive", "this Mac", "Open iCloud Settings"|"iCloud Drive"/);
  assert.equal(judgeCopy(MAC_SYNC_COPY, "macos").ok, true);
  assert.equal(judgeCopy(PORTABLE_SYNC_COPY, "windows").ok, true);
  assert.equal(judgeCopy(["Everything on THIS MAC stays"], "linux").ok, false, "matching ignores case");
  assert.equal(judgeCopy([], "windows").ok, false, "no copy is a failure, never a pass");
});

test("updates are expected where the build ships update config", () => {
  assert.equal(updatesExpectation({ platform: "macos" }).expect, "configured");
  assert.equal(updatesExpectation({ platform: "linux" }).expect, "configured");
  const installed = updatesExpectation({ platform: "windows", app: "C:/Users/a/AppData/Local/Programs/Ardia", exists: (path) => path.endsWith("unins000.exe") });
  assert.equal(installed.expect, "configured");
  const fromExe = updatesExpectation({ platform: "windows", app: "C:/Ardia/Ardia.exe", exists: (path) => path.replace(/\\/g, "/") === "C:/Ardia/unins000.exe" });
  assert.equal(fromExe.expect, "configured");
  const portable = updatesExpectation({ platform: "windows", app: "C:/temp/ArdiaGPUI", exists: () => false });
  assert.equal(portable.expect, "off");
  assert.equal(updatesExpectation({ platform: "windows", expect: "configured" }).expect, "configured");
});

test("judgeUpdates fails a build that would say updates aren't set up", () => {
  const configured = { expect: "configured", why: "test" };
  assert.equal(judgeUpdates(SET_UP, configured).ok, true, "a scratch instance isn't set up, but the build is");
  const missing = judgeUpdates(NOT_CONFIGURED, configured);
  assert.equal(missing.ok, false);
  assert.match(missing.detail, /Updates aren't set up for this build/);
  assert.equal(judgeUpdates(NOT_CONFIGURED, { expect: "off", why: "portable" }).ok, true);
  assert.equal(judgeUpdates(SET_UP, { expect: "off", why: "portable" }).ok, false);
  assert.equal(judgeUpdates(SET_UP, configured, "0.3.0").ok, true);
  assert.match(judgeUpdates(SET_UP, configured, "0.4.0").detail, /expected 0\.4\.0/);
  assert.match(judgeUpdates({ ...SET_UP, version: "" }, configured).detail, /no version/);
  assert.match(judgeUpdates({ ...SET_UP, channel: "beta" }, configured).detail, /channel "beta"/);
  assert.equal(judgeUpdates(undefined, configured).symptom, null);
  const brokenBackend = judgeUpdates({ ...SET_UP, backendAvailable: false, buildNotSetUp: NOT_SET_UP }, configured);
  assert.equal(brokenBackend.ok, false, "a build with a feed whose Sparkle or Windows backend can't load fails");
  assert.match(brokenBackend.detail, /backend doesn't load/);
  const neverStarted = judgeUpdates({ started: false, buildConfigured: true, backendAvailable: true }, configured);
  assert.deepEqual([neverStarted.ok, neverStarted.symptom], [false, null]);
  assert.equal(judgeUpdates(NOT_CONFIGURED, configured).symptom, "not-set-up");
  const versionOnly = judgeUpdates(SET_UP, configured, "9.9.9");
  assert.deepEqual([versionOnly.ok, versionOnly.symptom], [false, null], "a version mismatch on a working updater is never the known gap");
  const failedStart = judgeUpdates({ ...SET_UP, backendStart: "failed" }, configured);
  assert.deepEqual([failedStart.ok, failedStart.symptom], [false, "not-set-up"]);
  assert.match(failedStart.detail, /failed to start/);
});

test("a platform that never starts its updater is judged from the build, as Settings shows it", () => {
  const configured = { expect: "configured", why: "Linux packages" };
  const linux = { started: false, startsOnLaunch: false, buildConfigured: false, backendAvailable: false, backendStart: null, buildNotSetUp: NOT_SET_UP };
  const gap = judgeUpdates(linux, configured);
  assert.deepEqual([gap.ok, gap.symptom], [false, "not-set-up"], "Linux's not-set-up Updates is the observed #7143 symptom");
  assert.match(gap.detail, /never starts an updater/);
  const fixed = judgeUpdates({ ...linux, buildConfigured: true, backendAvailable: true, buildNotSetUp: null }, configured);
  assert.equal(fixed.ok, true, "once Linux carries a working updater the check passes, and its known gap turns XPASS");
  const starting = judgeUpdates({ ...linux, startsOnLaunch: true, buildNotSetUp: undefined }, configured);
  assert.deepEqual([starting.ok, starting.symptom], [false, null], "an updater that should have started but didn't is a FAIL");
});

test("judgeBlockerSettings fails whenever Settings would grey out Content Blocking", () => {
  assert.equal(judgeBlockerSettings(READY_BLOCKER).ok, true);
  for (const broken of [
    { loaded: false },
    { ready: false },
    { enabled: false },
    { settingsAvailable: false },
    { enabledLists: 0 },
    { error: "uBlock Origin didn't answer" },
  ]) {
    const verdict = judgeBlockerSettings({ ...READY_BLOCKER, ...broken });
    assert.equal(verdict.ok, false, JSON.stringify(broken));
    assert.match(verdict.detail, /greyed out or off/);
  }
  assert.equal(judgeBlockerSettings(null).ok, false);
});

test("the extensions checks need uBlock Origin loaded and a finished, rendered extensions manager", () => {
  assert.equal(judgeExtensionsList([{ id: UBO_ID, name: "uBlock Origin", enabled: true }]).ok, true);
  assert.equal(judgeExtensionsList([], [UBO_TARGET]).ok, true, "the component uBlock Origin runs though extensions.list leaves it out");
  assert.match(judgeExtensionsList([], [UBO_TARGET]).detail, /built-in component extension/);
  const empty = judgeExtensionsList([], []);
  assert.deepEqual([empty.ok, empty.symptom], [false, "ubo-missing"], "an empty list with no uBlock Origin never passes");
  assert.equal(judgeExtensionsList([{ id: "a", name: "Dark Reader", enabled: true }], []).ok, false);
  assert.equal(judgeExtensionsList({ error: "x" }).symptom, null);
  const rendered = { url: "chrome://extensions/", title: "Extensions", readyState: "complete", manager: true, toolbar: true, list: true, listText: 19, items: 0, textLength: 120, errorPage: false };
  assert.equal(judgeExtensionsPage(rendered).ok, true);
  assert.equal(judgeExtensionsPage({ ...rendered, manager: false }).ok, false);
  assert.equal(judgeExtensionsPage({ ...rendered, toolbar: false }).ok, false, "a manager without its toolbar never rendered");
  assert.equal(judgeExtensionsPage({ ...rendered, list: false }).ok, false, "a hidden extension list never rendered");
  assert.equal(judgeExtensionsPage({ ...rendered, listText: 0, items: 0 }).ok, false, "an empty extension list never rendered");
  assert.equal(judgeExtensionsPage({ ...rendered, listText: 0 }).ok, false);
  assert.equal(judgeExtensionsPage({ ...rendered, url: "chrome-error://chromewebdata/", errorPage: true }).ok, false);
  assert.equal(judgeExtensionsPage({ ...rendered, url: "about:blank" }).ok, false);
  const loading = judgeExtensionsPage({ ...rendered, readyState: "loading" });
  assert.deepEqual([loading.ok, loading.symptom], [false, null], "a page still loading never passes and is never the known gap");
  assert.equal(judgeExtensionsPage({ ...rendered, manager: false }).symptom, "not-rendered");
  assert.equal(judgeExtensionsPage(null).symptom, null);
});

test("Settings needs the localized bundle to render its main view", () => {
  const rendered = { url: "chrome://settings/", readyState: "complete", main: true };
  assert.equal(judgeSettingsPage(rendered).ok, true);
  assert.equal(judgeSettingsPage({ ...rendered, main: false }).ok, false);
  assert.equal(judgeSettingsPage({ ...rendered, readyState: "loading" }).ok, false);
  assert.equal(judgeSettingsPage({ ...rendered, url: "about:blank" }).ok, false);
  const errored = judgeSettingsPage({ ...rendered, errorPage: true });
  assert.deepEqual([errored.ok, errored.detail], [false, "url chrome://settings/, readyState complete, settings-main rendered, an error page"]);
});

test("Linux package roots, runtimes and launchers identify the same resource pack", () => {
  const tmp = mkdtempSync(join(tmpdir(), "features-packs-"));
  try {
    for (const prefix of ["", "usr"]) {
      const root = join(tmp, prefix || "tar");
      const runtime = join(root, prefix, "lib", "ardia");
      const bin = join(root, prefix, "bin");
      mkdirSync(runtime, { recursive: true });
      mkdirSync(bin, { recursive: true });
      const launcher = join(runtime, "ardia-launch");
      const wrapper = join(bin, "ardia");
      writeFileSync(launcher, "");
      if (prefix && process.platform !== "win32") symlinkSync("../lib/ardia/ardia-launch", wrapper);
      else writeFileSync(wrapper, "");
      writeFileSync(join(runtime, "resources.pak"), "fixture");
      const paths = [root, runtime, launcher, wrapper];
      if (!prefix) {
        writeFileSync(join(root, "AppRun"), "");
        paths.push(join(root, "AppRun"));
      }
      const digest = createHash("sha256").update("fixture").digest("hex");
      for (const path of paths) assert.equal(packagedResourcesHash("linux", path), digest, path);
    }
    assert.equal(packagedResourcesHash("linux", tmp), null);
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
});

test("only the published packs with the orphaned pin toggle expect the Settings crash", () => {
  const crash = { id: "settings.page", status: "FAIL", symptom: "renderer-crashed", detail: "renderer crashed" };
  for (const [platform, resourcesHash] of [
    ["linux", "f058718fd682121bbe3883800e8d944d58dd655da4cbd1220198642135a4c955"],
    ["windows", "69e7481eb97a3112d845c1255a78ecf6f34313b0b8a7c35f6c1ccfc92950fd72"],
  ]) {
    const gaps = knownGaps(platform, { resourcesHash });
    assert.equal(classify([crash], gaps)[0].status, "XFAIL");
    assert.equal(classify([{ ...crash, symptom: null }], gaps)[0].status, "FAIL");
    assert.equal(classify([{ ...crash, status: "PASS" }], gaps)[0].status, "XPASS");
    assert.equal(classify([crash], knownGaps(platform, { resourcesHash, enforceAll: true }))[0].status, "FAIL");
    assert.equal(classify([crash], knownGaps(platform, { resourcesHash: "0".repeat(64) }))[0].status, "FAIL");
  }
});

test("known gaps turn a failure showing the known symptom into XFAIL, never an unanswered probe, and a pass into an XPASS", () => {
  const results = [
    { id: "copy.platform", status: "FAIL", symptom: "wrong-platform", detail: "iCloud" },
    { id: "extensions.page", status: "PASS", symptom: null, detail: "rendered" },
    { id: "adblock.blocks", status: "FAIL", symptom: "not-blocked", detail: "not blocked" },
    { id: "updates.configured", status: "FAIL", symptom: null, detail: "features.status got no answer within 20 s" },
  ];
  const classified = classify(results, { "copy.platform": "#7450", "extensions.page": "#7451", "updates.configured": "#7143" });
  assert.deepEqual(classified.map((result) => result.status), ["XFAIL", "XPASS", "FAIL", "FAIL"]);
  assert.match(classified[1].detail, /take extensions.page out of KNOWN_GAPS \(#7451\)/);
  assert.match(classified[3].detail, /not the known gap #7143's symptom, so it fails/);
  assert.deepEqual(failed(classified).map((result) => result.id), ["extensions.page", "adblock.blocks", "updates.configured"]);
  assert.deepEqual(knownGaps("windows", { enforceAll: true }), {});
  assert.deepEqual(knownGaps("macos", { extra: ["extensions.page"] }), { "extensions.page": "--known" });
  assert.deepEqual(knownGaps("windows"), {}, "Windows enforces every check: #7450 is fixed and chrome://extensions renders");
  assert.equal(knownGaps("linux")["copy.platform"], undefined, "#7450 is fixed, so Sync copy is enforced on Linux");
  assert.equal(knownGaps("linux")["adblock.settings"], undefined, "#7842 is fixed, so Content Blocking settings are enforced on Linux");
});

test("a known gap that names its symptom excuses only that symptom", () => {
  const gaps = { "adblock.blocks": { issue: "#7376", symptom: "ubo-missing" }, "adblock.settings": { issue: "#7376", symptom: "blocker-unavailable" } };
  const missing = classify([{ id: "adblock.blocks", status: "FAIL", symptom: "ubo-missing", detail: "no uBO" }], gaps);
  assert.equal(missing[0].status, "XFAIL");
  const notBlocked = classify([{ id: "adblock.blocks", status: "FAIL", symptom: "not-blocked", detail: "ready but the ad loaded" }], gaps);
  assert.equal(notBlocked[0].status, "FAIL", "an ad that loads after uBlock Origin reported ready isn't #7376");
  assert.match(notBlocked[0].detail, /not the known gap #7376's symptom \(ubo-missing\)/);
  const off = classify([{ id: "adblock.settings", status: "FAIL", symptom: "blocker-off", detail: "off" }], gaps);
  assert.equal(off[0].status, "FAIL");
  assert.equal(judgeBlockerSettings({ ...READY_BLOCKER, ready: false, error: "unavailable" }).symptom, "blocker-unavailable");
  assert.equal(judgeBlockerSettings({ ...READY_BLOCKER, enabled: false }).symptom, "blocker-off");
  assert.deepEqual(gapOf("#7450"), { issue: "#7450", symptom: null });
  assert.deepEqual(gapOf(gaps["adblock.settings"]), { issue: "#7376", symptom: "blocker-unavailable" });
});

test("markdown lists every check and says what is enforced", () => {
  const text = markdown({
    platform: "windows",
    ok: true,
    elapsedMs: 4200,
    knownGaps: { "copy.platform": "#7450" },
    results: [
      { id: "adblock.blocks", status: "PASS", detail: "blocked | ERR_BLOCKED_BY_CLIENT" },
      { id: "copy.platform", status: "XFAIL", issue: "#7450", detail: "iCloud" },
    ],
  });
  assert.match(text, /### Packaged features \(windows\)/);
  assert.match(text, /\| adblock.blocks \| PASS \| blocked \\\| ERR_BLOCKED_BY_CLIENT \|/);
  assert.match(text, /\| copy.platform \| XFAIL \(#7450\) \| iCloud \|/);
  assert.match(text, /Enforced on windows: adblock.blocks\. Known gaps: copy.platform \(#7450\)\./);
  assert.match(text, /All enforced checks passed in 4\.2 s/);
});

test("launcherOf finds the packaged launcher on each platform", () => {
  const files = new Set(["/opt/ardia/bin/ardia", "C:/Ardia/Ardia.exe", "/squash/AppRun"]);
  const exists = (path) => files.has(path.replace(/\\/g, "/"));
  const isFile = () => false;
  assert.equal(launcherOf("/opt/ardia", "linux", exists, isFile).replace(/\\/g, "/"), "/opt/ardia/bin/ardia");
  assert.equal(launcherOf("/squash", "linux", exists, isFile).replace(/\\/g, "/"), "/squash/AppRun");
  assert.equal(launcherOf("C:/Ardia", "windows", exists, isFile).replace(/\\/g, "/"), "C:/Ardia/Ardia.exe");
  assert.equal(launcherOf("/Applications/Ardia.app", "macos", exists, isFile), "/Applications/Ardia.app");
  assert.equal(launcherOf("/usr/bin/ardia", "linux", () => true, () => true), "/usr/bin/ardia");
  assert.throws(() => launcherOf("/nowhere", "linux", exists, isFile), /has none of bin\/ardia/);
});

test("windowsPipes lists every free-able slot named in ardia.pipes, then the primary pipe", () => {
  const dir = mkdtempSync(join(tmpdir(), "features-pipes-"));
  try {
    assert.deepEqual(windowsPipes(dir, []), []);
    const first = "0123456789abcdef0123456789ABCDEF";
    const second = "fedcba9876543210fedcba9876543210";
    writeFileSync(join(dir, "ardia.pipes"), `\r\n${first}\r\n${second}\r\n`);
    const primary = "ardia-control-S-1-5-21-1-key";
    const names = ["other-pipe", `${primary}-${second}`, `${primary}-${first.toLowerCase()}`, primary, `${primary}-ffffffffffffffffffffffffffffffff`];
    assert.deepEqual(windowsPipes(dir, names), [
      `\\\\.\\pipe\\${primary}-${first.toLowerCase()}`,
      `\\\\.\\pipe\\${primary}-${second}`,
      `\\\\.\\pipe\\${primary}`,
    ]);
    assert.deepEqual(controlEndpoints({ platform: "windows", attachData: dir }, () => names).length, 3);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  assert.deepEqual(controlEndpoints({ platform: "linux", attachData: "/tmp/data" }), [join("/tmp/data", "ArdiaControl.sock")]);
  assert.deepEqual(controlEndpoints({ platform: "macos", attachSocket: "/tmp/s.sock" }), ["/tmp/s.sock"]);
});

test("launches open the debugging port the way each engine reads it and keep Linux off the real home", () => {
  assert.deepEqual(launchArgs({ platform: "linux", cdpPort: 9333 }), ["--no-onboarding", "--remote-debugging-port=9333"]);
  assert.deepEqual(launchArgs({ platform: "windows", cdpPort: 9333 }), ["--no-onboarding"], "the Windows engine drops the switch");
  assert.deepEqual(launchArgs({ platform: "linux", cdpPort: 9333, noSandbox: true }).at(-1), "--no-sandbox");
  const linux = launchEnv({ platform: "linux", dataDir: "/scratch/d", marker: "m1", base: { HOME: "/home/me", PATH: "/bin" }, realHome: "/home/me", exists: () => true });
  assert.equal(linux.HOME, join("/scratch/d", "home"));
  for (const key of ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME"]) assert.ok(linux[key].startsWith(join("/scratch/d", "home")), key);
  assert.equal(linux.XAUTHORITY, join("/home/me", ".Xauthority"), "the X display stays reachable");
  assert.equal(linux.ARDIA_DATA_DIR, "/scratch/d");
  assert.equal(linux.ARDIA_FEATURES_RUN_ID, "m1");
  assert.equal(linux.ARDIA_REMOTE_DEBUGGING_PORT, undefined);
  const windows = launchEnv({ platform: "windows", dataDir: "C:/s", marker: "m2", cdpPort: 9333, base: { USERPROFILE: "C:/Users/me", ARDIA_REMOTE_DEBUGGING_PORT: "1" } });
  assert.equal(windows.USERPROFILE, "C:/Users/me");
  assert.equal(windows.ARDIA_BACKGROUND, "1");
  assert.equal(windows.ARDIA_REMOTE_DEBUGGING_PORT, "9333", "the Windows engine opens the port only from this variable");
});

test("linuxFamily finds every process of the run by its marker or data folder", () => {
  const proc = {
    "/proc/10/environ": "PATH=/bin\0ARDIA_FEATURES_RUN_ID=run-1\0",
    "/proc/10/cmdline": "/opt/ardia/bin/ardia\0",
    "/proc/11/environ": "",
    "/proc/11/cmdline": "/opt/ardia/lib/ardia/ardia\0--type=renderer\0--user-data-dir=/scratch/d/Chromium\0",
    "/proc/12/environ": "ARDIA_FEATURES_RUN_ID=run-2\0",
    "/proc/12/cmdline": "/usr/bin/other\0",
  };
  const pids = linuxFamily("run-1", "/scratch/d", {
    list: () => ["10", "11", "12", "self"],
    read: (path) => {
      const key = path.replace(/\\/g, "/");
      if (!(key in proc)) throw new Error("gone");
      return proc[key];
    },
  });
  assert.deepEqual(pids, [10, 11]);
});

test("the Windows process query takes the folder from its environment and never lists itself", () => {
  assert.match(WINDOWS_FAMILY_SCRIPT, /\$_.ProcessId -ne \$PID/);
  assert.match(WINDOWS_FAMILY_SCRIPT, /\$env:ARDIA_FEATURES_FAMILY_DIR/);
  const calls = [];
  const run = (command, args, options) => {
    calls.push({ command, args, options });
    return { status: 0, stdout: `\r\n4242\r\n${process.pid}\r\n77\r\n` };
  };
  assert.deepEqual(familyPids("windows", "m", "C:\\Temp\\ardia-features-x", run), [4242, 77]);
  assert.equal(calls[0].options.env.ARDIA_FEATURES_FAMILY_DIR, "C:\\Temp\\ardia-features-x");
  assert.ok(!calls[0].args.join(" ").includes("ardia-features-x"), "the folder never appears in the query's own command line");
  assert.equal(familyPids("windows", "m", "C:\\d", () => ({ status: 1, stdout: "" })), null, "a failed listing is unknown, never empty");
  assert.equal(familyPids("macos", "m", "/d", () => ({ status: null, error: new Error("timeout"), stdout: "" })), null);
});

test("the macOS process scan finds a child by its run marker even when its arguments don't name the folder", () => {
  const listing = [
    "  10 /tmp/Ardia.app/Contents/MacOS/Ardia ARDIA_DATA_DIR=/scratch/d ARDIA_FEATURES_RUN_ID=run-1",
    "  11 /tmp/Ardia.app/Contents/Frameworks/Helper --type=gpu-process ARDIA_FEATURES_RUN_ID=run-1",
    "  12 /usr/bin/other ARDIA_FEATURES_RUN_ID=run-2",
    `  ${process.pid} node verify /scratch/d`,
  ].join("\n");
  assert.deepEqual(psFamily(listing, "run-1", "/scratch/d"), [10, 11]);
  assert.deepEqual(parsePidLines("1 2 x 3", 2), [1, 3]);
});

test("stopFamily keeps the scratch folder when the process list can't be read", async () => {
  const stopped = await stopFamily({ platform: "linux", marker: "m", dataDir: "/d", family: () => null, kill: () => assert.fail("nothing known to kill"), timeoutMs: 50, afterKillMs: 50 });
  assert.deepEqual(stopped, { clean: false, killed: [], unlisted: true });
  assert.equal(linuxFamily("m", "/d", { list: () => { throw new Error("no /proc"); } }), null);
});

test("stopFamily waits for the whole family and kills only what outlives the wait", async () => {
  let alive = [10, 11];
  const quick = await stopFamily({ platform: "linux", marker: "m", dataDir: "/d", family: () => alive, kill: () => {}, timeoutMs: 50, afterKillMs: 50 });
  assert.deepEqual(quick, { clean: false, killed: [10, 11] });
  const killed = [];
  const stopped = await stopFamily({
    platform: "linux",
    marker: "m",
    dataDir: "/d",
    family: () => alive,
    kill: (_, pids) => {
      killed.push(...pids);
      alive = [];
    },
    timeoutMs: 50,
  });
  assert.deepEqual(stopped, { clean: true, killed: [10, 11] });
  assert.deepEqual(await stopFamily({ platform: "linux", marker: "m", dataDir: "/d", family: () => [], kill: () => assert.fail("nothing to kill"), timeoutMs: 50 }), { clean: true, killed: [] });
});

test("seedSession turns control on and onboarding off for the scratch profile", () => {
  const dir = mkdtempSync(join(tmpdir(), "features-seed-"));
  try {
    seedSession(dir);
    const session = JSON.parse(readFileSync(join(dir, "session.json"), "utf8"));
    assert.equal(session.settings.cliControl, true);
    assert.equal(session.settings.onboardingCompleted, true);
    assert.deepEqual(session.windowOrder, ["features-w1"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pollUntil returns the settled value or the last one at the deadline", async () => {
  let reads = 0;
  const settled = await pollUntil(async () => ++reads, { timeoutMs: 2000, everyMs: 5, settled: (value) => value >= 3 });
  assert.deepEqual(settled, { value: 3, settled: true });
  const timedOut = await pollUntil(async () => {
    throw new Error("not yet");
  }, { timeoutMs: 30, everyMs: 10 });
  assert.equal(timedOut.settled, false);
  assert.match(timedOut.error.message, /not yet/);
});

const fakeClock = ({ step }) => {
  let at = 0;
  const waits = [];
  return {
    waits,
    now: () => at,
    wait: async (ms) => {
      waits.push(ms);
      at += step(ms);
    },
  };
};

const coded = (message, code) => Object.assign(new Error(message), { code });

test("pollUntil stops at the first permanent error instead of retrying it until the deadline", async () => {
  const clock = fakeClock({ step: (ms) => ms });
  let reads = 0;
  const result = await pollUntil(async () => {
    reads += 1;
    throw coded("features.status: unknown_method - features.status", "unknown_method");
  }, { timeoutMs: 1000, everyMs: 500, fatal: permanentControlError, now: clock.now, wait: clock.wait });
  assert.equal(reads, 1, "a permanent error is read once");
  assert.deepEqual(clock.waits, [], "nothing waits on an answer that can't change");
  assert.equal(result.settled, false);
  assert.match(result.error.message, /unknown_method/);
});

test("a timeout squeezed into the deadline's tail never hides the error the poll actually got", async () => {
  const clock = fakeClock({ step: (ms) => ms - 0.5 });
  let reads = 0;
  const result = await pollUntil(async () => {
    reads += 1;
    if (reads === 1) throw coded("features.status: failed - not ready", "failed");
    throw coded("features.status got no answer within 0.001 s", "timeout");
  }, { timeoutMs: 1000, everyMs: 500, now: clock.now, wait: clock.wait });
  assert.match(result.error.message, /failed - not ready/);
  assert.equal(result.settled, false);
  assert.equal(reads, 3, "an early-firing timer leaves room for a tail read");
});

test("pollUntil still reports a timeout when that is the only thing it got", async () => {
  const clock = fakeClock({ step: (ms) => ms });
  const result = await pollUntil(async () => {
    throw coded("status got no answer within 0.25 s", "timeout");
  }, { timeoutMs: 1000, everyMs: 500, now: clock.now, wait: clock.wait });
  assert.match(result.error.message, /no answer within 0.25 s/);
});

test("permanentControlError tells protocol refusals from errors worth retrying", () => {
  for (const code of ["unknown_method", "bad_request", "refused", "closed"]) assert.equal(permanentControlError(coded(code, code)), true, code);
  for (const code of ["timeout", "failed", "no_window", "ECONNRESET", undefined]) assert.equal(permanentControlError(coded("x", code)), false, String(code));
  assert.equal(permanentControlError(undefined), false);
});

test("the fixture serves a page and counts first-party requests", async () => {
  const fixture = await startFixture();
  try {
    const page = await (await fetch(fixture.url)).text();
    assert.match(page, /<title>Ardia Feature Fixture<\/title>/);
    const own = await (await fetch(new URL("/first-party.json", fixture.url))).json();
    assert.deepEqual(own, { ok: true });
    assert.equal(fixture.firstPartyHits(), 1);
  } finally {
    await fixture.close();
  }
});

function socketPath(dir) {
  return process.platform === "win32" ? `\\\\.\\pipe\\features-test-${process.pid}-${Date.now()}` : join(dir, "ArdiaControl.sock");
}

async function fakeArdia(answers) {
  const dir = mkdtempSync(join(tmpdir(), "features-control-"));
  const path = socketPath(dir);
  const calls = [];
  const server = net.createServer((socket) => {
    let buffer = "";
    socket.on("error", () => {});
    socket.setEncoding("utf8");
    socket.on("data", (chunk) => {
      buffer += chunk;
      let at;
      while ((at = buffer.indexOf("\n")) >= 0) {
        const request = JSON.parse(buffer.slice(0, at));
        buffer = buffer.slice(at + 1);
        calls.push(request.method);
        const answer = answers[request.method];
        const reply = answer === undefined
          ? { id: request.id, error: { code: "unknown_method", message: request.method } }
          : { id: request.id, result: typeof answer === "function" ? answer(request.params) : answer };
        socket.write(`${JSON.stringify(reply)}\n`);
      }
    });
  });
  await new Promise((done) => server.listen(path, done));
  return {
    path,
    calls,
    close: async () => {
      await new Promise((done) => server.close(done));
      rmSync(dir, { recursive: true, force: true });
    },
  };
}

test("connectControl answers results and turns error replies into errors", async () => {
  const ardia = await fakeArdia({ hello: { app: "Ardia", protocol: 4 } });
  const control = await connectControl(ardia.path);
  try {
    assert.deepEqual(await control.call("hello", { protocol: 4 }), { app: "Ardia", protocol: 4 });
    await assert.rejects(control.call("nope"), { message: /nope: unknown_method/, code: "unknown_method" });
  } finally {
    control.close();
    await ardia.close();
  }
});

test("a control call nobody answers fails with the timeout code, so a poll can tell it from a refusal", async () => {
  const dir = mkdtempSync(join(tmpdir(), "features-control-"));
  const path = socketPath(dir);
  const server = net.createServer((socket) => socket.on("error", () => {}).resume());
  await new Promise((done) => server.listen(path, done));
  const control = await connectControl(path);
  try {
    await assert.rejects(control.call("status", {}, 20), { message: /status got no answer within 0.02 s/, code: "timeout" });
  } finally {
    control.close();
    await new Promise((done) => server.close(done));
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a control call after the connection closed fails at once with the closed code instead of waiting out its budget", async () => {
  const ardia = await fakeArdia({ hello: { app: "Ardia" } });
  const control = await connectControl(ardia.path);
  try {
    assert.deepEqual(await control.call("hello"), { app: "Ardia" });
    control.close();
    await assert.rejects(control.call("features.status", {}, 60_000), { message: /features.status: closed/, code: "closed" });
  } finally {
    control.close();
    await ardia.close();
  }
});

test("connectFirst skips endpoints it can't open and uses the first free one", async () => {
  const ardia = await fakeArdia({ hello: { app: "Ardia" } });
  const dead = process.platform === "win32" ? `\\\\.\\pipe\\features-dead-${process.pid}` : join(tmpdir(), `features-dead-${process.pid}.sock`);
  const control = await connectFirst([dead, ardia.path], { connectTimeoutMs: 2000 });
  try {
    assert.deepEqual(await control.call("hello"), { app: "Ardia" });
  } finally {
    control.close();
    await ardia.close();
  }
  await assert.rejects(connectFirst([dead], { connectTimeoutMs: 500 }), /no free control endpoint/);
  await assert.rejects(connectFirst([]), /none found/);
});

test("runFeatureChecks writes a report from features.status and extensions.list", async () => {
  const status = {
    platform: "windows",
    updates: NOT_CONFIGURED,
    adBlocker: READY_BLOCKER,
    syncCopy: PORTABLE_SYNC_COPY,
  };
  const ardia = await fakeArdia({ "features.status": status, "extensions.list": [{ id: UBO_ID, name: "uBlock Origin", enabled: true }] });
  const control = await connectControl(ardia.path);
  const devtools = await brokenTargetList(200, []);
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const report = await runFeatureChecks({
      control,
      cdpPort: devtools.port,
      platform: "windows",
      out,
      app: join(out, "ArdiaGPUI"),
      only: ["adblock.settings", "updates.configured", "copy.platform", "extensions.listed"],
      timeoutSeconds: 2,
    });
    assert.deepEqual(
      report.results.map((result) => [result.id, result.status]),
      [
        ["adblock.settings", "PASS"],
        ["updates.configured", "PASS"],
        ["copy.platform", "PASS"],
        ["extensions.listed", "PASS"],
      ],
    );
    assert.equal(report.ok, true);
    const written = JSON.parse(readFileSync(join(out, "features.json"), "utf8"));
    assert.equal(written.results.length, 4);
    assert.ok(written.results.every((row) => row.elapsedMs >= 0 && row.elapsedMs <= written.elapsedMs));
    assert.match(readFileSync(join(out, "features.md"), "utf8"), /copy.platform \| PASS \|/);
    assert.deepEqual(JSON.parse(readFileSync(join(out, "features-status.json"), "utf8")), status);

    status.syncCopy = MAC_SYNC_COPY;
    const enforced = await runFeatureChecks({ control, cdpPort: 1, platform: "windows", out, only: ["copy.platform"], timeoutSeconds: 1 });
    assert.equal(enforced.ok, false, "#7450 is fixed, so Mac copy on Windows fails the run");
    assert.equal(enforced.results[0].status, "FAIL");

    mkdirSync(join(out, "installed"), { recursive: true });
    writeFileSync(join(out, "installed", "unins000.exe"), "");
    const installed = await runFeatureChecks({ control, cdpPort: 1, platform: "windows", out, app: join(out, "installed"), only: ["updates.configured"], timeoutSeconds: 1 });
    assert.equal(installed.results[0].status, "FAIL", "an installed copy without update config fails");
    assert.match(installed.results[0].detail, /Updates aren't set up for this build/);
  } finally {
    control.close();
    await devtools.close();
    await ardia.close();
    rmSync(out, { recursive: true, force: true });
  }
});

test("status checks wait only for selected features and catch regressions while the blocker starts", async (t) => {
  const out = mkdtempSync(join(tmpdir(), "status-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  const run = async (only) => {
    let calls = 0;
    const control = { call: async () => {
      calls++;
      return { updates: NOT_CONFIGURED, syncCopy: calls === 1 ? PORTABLE_SYNC_COPY : MAC_SYNC_COPY, adBlocker: calls === 1 ? null : READY_BLOCKER };
    } };
    const report = await runFeatureChecks({ control, cdpPort: 1, platform: "windows", out, only, timeoutSeconds: 5 });
    return [calls, report.results.map(({ status }) => status)];
  };
  assert.deepEqual(await run(["copy.platform", "updates.configured"]), [1, ["PASS", "PASS"]]);
  assert.deepEqual(await run(["adblock.settings", "copy.platform"]), [2, ["PASS", "FAIL"]]);
});

test("a missing uBlock Origin is the known symptom only when DevTools answered", () => {
  const missing = judgeUboMissing({ ok: true, browser: "Chrome/140" }, [], "uBlock Origin wasn't ready within 90 s");
  assert.deepEqual([missing.ok, missing.symptom], [false, "ubo-missing"]);
  assert.match(missing.detail, /listed 0 targets, none of them uBlock Origin/);
  const unreachable = judgeUboMissing({ ok: false, error: "ECONNREFUSED" }, [], "uBlock Origin wasn't ready within 90 s");
  assert.deepEqual([unreachable.ok, unreachable.symptom], [false, null]);
  for (const broken of [{ error: "ECONNRESET" }, null, { targets: [] }]) {
    const listFailed = judgeUboMissing({ ok: true, browser: "Chrome/140" }, broken, "uBlock Origin wasn't ready within 90 s");
    assert.deepEqual([listFailed.ok, listFailed.symptom], [false, null], `a /json/list answer of ${JSON.stringify(broken)} never proves uBlock Origin is missing`);
  }
  const notReady = judgeUboMissing({ ok: true, browser: "Chrome/140" }, [UBO_TARGET], "uBlock Origin wasn't ready within 90 s");
  assert.deepEqual([notReady.ok, notReady.symptom], [false, null], "a loaded uBlock Origin that never readies isn't #7376");
});

function frame(text) {
  const body = Buffer.from(text);
  const head = body.length < 126 ? Buffer.from([0x81, body.length]) : Buffer.from([0x81, 126, body.length >> 8, body.length & 255]);
  return Buffer.concat([head, body]);
}

function readFrames(buffer) {
  const messages = [];
  let at = 0;
  while (buffer.length - at >= 6) {
    let length = buffer[at + 1] & 127;
    let offset = at + 2;
    if (length === 126) {
      length = buffer.readUInt16BE(offset);
      offset += 2;
    }
    if (buffer.length < offset + 4 + length) break;
    const mask = buffer.subarray(offset, offset + 4);
    const payload = Buffer.from(buffer.subarray(offset + 4, offset + 4 + length).map((byte, index) => byte ^ mask[index % 4]));
    if ((buffer[at] & 15) === 1) messages.push(payload.toString());
    at = offset + 4 + length;
  }
  return { messages, rest: buffer.subarray(at) };
}

async function silentDevtools({ targets = [{ id: "t1", type: "page", url: "about:blank" }], answers = {}, crashOn = null } = {}) {
  const seen = [];
  const sockets = new Set();
  const server = http.createServer((req, res) => {
    const { port } = server.address();
    const body = req.url === "/json/version"
      ? { Browser: "Mock/1", webSocketDebuggerUrl: `ws://127.0.0.1:${port}/browser` }
      : targets.map((target) => ({ ...target, webSocketDebuggerUrl: `ws://127.0.0.1:${port}/${target.id}` }));
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify(body));
  });
  server.on("upgrade", (req, socket) => {
    sockets.add(socket);
    socket.on("error", () => {});
    const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
    socket.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
    let pending = Buffer.alloc(0);
    socket.on("data", (chunk) => {
      const { messages, rest } = readFrames(Buffer.concat([pending, chunk]));
      pending = rest;
      for (const text of messages) {
        const { id, method, params } = JSON.parse(text);
        seen.push(method);
        if (method === crashOn) {
          crashOn = null;
          socket.end(frame(JSON.stringify({ method: "Inspector.targetCrashed" })));
          continue;
        }
        const results = { "Target.createTarget": { targetId: "t1" }, "Target.closeTarget": { success: true }, "Page.enable": {}, "Inspector.enable": {}, "Page.navigate": { frameId: "f1" }, ...answers };
        if (method in results) socket.write(frame(JSON.stringify({ id, result: typeof results[method] === "function" ? results[method](seen, params) : results[method] })));
      }
    });
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return {
    port: server.address().port,
    seen,
    close: () => {
      for (const socket of sockets) socket.destroy();
      return new Promise((done) => server.close(done));
    },
  };
}

function element(localName, children = [], shadow = null, { hidden = false, id = "" } = {}) {
  const node = { nodeType: 1, localName, id, nodeName: localName.toUpperCase(), childNodes: children, shadowRoot: shadow, hidden, hasAttribute: (name) => name === "hidden" && hidden };
  for (const child of children) child.parentNode = node;
  return node;
}

function text(value) {
  return { nodeType: 3, textContent: value, childNodes: [] };
}

function fragment(children) {
  const node = { nodeType: 11, nodeName: "#document-fragment", childNodes: children };
  for (const child of children) child.parentNode = node;
  return node;
}

function runProbe(manager) {
  const document = { title: "Extensions", readyState: "complete", querySelector: (selector) => (selector === "extensions-manager" ? manager : null) };
  return vm.runInNewContext(EXTENSIONS_PROBE, { document, location: { href: "chrome://extensions/" } });
}

test("the Settings page probe reports a Chromium error page so it fails instead of being retried", () => {
  const settingsDocument = (errorNode) => ({ readyState: "complete", querySelector: (selector) => (selector === "#main-frame-error, .neterror" ? errorNode : null) });
  const errorFrame = element("div", [], null, { id: "main-frame-error" });
  const neterror = vm.runInNewContext(SETTINGS_PROBE, { document: settingsDocument(errorFrame), location: { href: "chrome://settings/" } });
  const chromeError = vm.runInNewContext(SETTINGS_PROBE, { document: settingsDocument(null), location: { href: "chrome-error://chromewebdata/" } });
  const blank = vm.runInNewContext(SETTINGS_PROBE, { document: settingsDocument(null), location: { href: "chrome://settings/" } });
  assert.deepEqual([neterror.errorPage, chromeError.errorPage, blank.errorPage], [true, true, false]);
  assert.equal(judgeSettingsPage(neterror).ok, false);
  assert.equal(stillLoading({ ...chromeError, readyState: "interactive" }), false);
});

test("the extensions page probe reads text and items through nested shadow roots", () => {
  const items = element("extensions-item-list", [], fragment([text("No extensions found"), element("extensions-item", [], fragment([text("Dark Reader")]))]));
  const toolbar = element("extensions-toolbar", [], fragment([text("Extensions"), element("style", [text(".x{}")])]));
  const manager = element("extensions-manager", [], fragment([element("style", [text(":host{display:block}")]), toolbar, items]));
  const probe = runProbe(manager);
  assert.deepEqual([probe.manager, probe.toolbar, probe.list, probe.items], [true, true, true, 1]);
  assert.equal(probe.listText, "No extensions found".length + "Dark Reader".length);
  assert.equal(probe.textLength, "No extensions found".length + "Dark Reader".length + "Extensions".length, "style text never counts");
  assert.equal(judgeExtensionsPage(probe).ok, true);
  const empty = runProbe(element("extensions-manager", [], fragment([element("extensions-toolbar", [], fragment([])), element("extensions-item-list", [], fragment([text("No extensions found")]))])));
  assert.equal(judgeExtensionsPage(empty).ok, true, "a profile with no extensions renders its empty list");
});

function emptyItemList({ hidden = false } = {}) {
  const section = (id, label) => element("div", [element("h2", [text(label)])], null, { id, hidden: true });
  const wrapper = element("div", [
    element("div", [element("span", [text("No search results found")])], null, { id: "no-search-results", hidden: true }),
    section("extensions-section", "All extensions"),
    section("chrome-apps-section", "Chrome Apps"),
  ], null, { id: "content-wrapper" });
  const container = element("div", [element("managed-footnote", [], fragment([]), { hidden: true }), wrapper], null, { id: "container" });
  return element("extensions-item-list", [], fragment([element("style", [text(":host{}")]), container]), { hidden });
}

test("a chrome://extensions page with no extensions renders its empty list and passes", () => {
  const toolbar = element("extensions-toolbar", [], fragment([text("Extensions"), text("Developer mode")]));
  const probe = runProbe(element("extensions-manager", [], fragment([toolbar, emptyItemList()])));
  assert.deepEqual([probe.list, probe.listRendered, probe.items, probe.listText], [true, true, 0, 0], "Chromium hides every section of an empty list, so it has no text");
  assert.equal(judgeExtensionsPage(probe).ok, true, JSON.stringify(probe));
  const loading = runProbe(element("extensions-manager", [], fragment([toolbar, emptyItemList({ hidden: true })])));
  assert.deepEqual([loading.list, loading.listRendered], [false, false], "until getExtensionsInfo the manager hides the list, rendered or not");
  assert.equal(judgeExtensionsPage(loading).ok, false);
  const unrendered = runProbe(element("extensions-manager", [], fragment([toolbar, element("extensions-item-list", [], fragment([]))])));
  assert.deepEqual([unrendered.list, unrendered.listRendered], [true, false]);
  assert.equal(judgeExtensionsPage(unrendered).ok, false, "a shown list whose template never rendered fails");
});

test("a standalone launch gives Windows its debugging port through the environment and Linux through a switch", () => {
  const scratch = { dataDir: "/scratch/d", marker: "m1", cdpPort: 9444 };
  const windows = spawnPlan({ app: "C:/copy", platform: "windows" }, scratch, () => "C:/copy/Ardia.exe");
  assert.equal(windows.env.ARDIA_REMOTE_DEBUGGING_PORT, "9444");
  assert.ok(!windows.args.some((arg) => arg.startsWith("--remote-debugging-port")));
  assert.equal(windows.launcher, "C:/copy/Ardia.exe");
  const linux = spawnPlan({ app: "/opt/ardia", platform: "linux" }, scratch, () => "/opt/ardia/bin/ardia");
  assert.ok(linux.args.includes("--remote-debugging-port=9444"));
  assert.equal(linux.env.ARDIA_REMOTE_DEBUGGING_PORT, undefined);
});

test("the extensions page probe fails while the list waits for getExtensionsInfo or only noscript text shows", () => {
  const loading = runProbe(element("extensions-manager", [], fragment([
    element("extensions-toolbar", [], fragment([text("Extensions")])),
    element("extensions-item-list", [], fragment([text("No extensions found")]), { hidden: true }),
  ])));
  assert.equal(loading.list, false, "a hidden list isn't shown");
  assert.deepEqual([judgeExtensionsPage(loading).ok, judgeExtensionsPage(loading).symptom], [false, "not-rendered"]);
  const noscript = runProbe(element("extensions-manager", [], fragment([
    element("extensions-toolbar", [], fragment([])),
    element("noscript", [text("Enable JavaScript to see your extensions")]),
    element("template", [text("template text")]),
    element("script", [text("var x = 1")]),
  ])));
  assert.deepEqual([noscript.textLength, noscript.list], [0, false]);
  assert.equal(judgeExtensionsPage(noscript).ok, false);
});

async function brokenTargetList(status, body) {
  const server = http.createServer((req, res) => {
    const { port } = server.address();
    if (req.url === "/json/version") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ Browser: "Mock/1", webSocketDebuggerUrl: `ws://127.0.0.1:${port}/browser` }));
      return;
    }
    if (req.url === "/json/list-elsewhere") {
      res.writeHead(200, { "content-type": "application/json" });
      res.end("[]");
      return;
    }
    if (status === 302) {
      res.writeHead(302, { location: "/json/list-elsewhere" });
      res.end();
      return;
    }
    res.writeHead(status, { "content-type": "application/json" });
    res.end(JSON.stringify(body));
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  return { port: server.address().port, close: () => new Promise((done) => server.close(done)) };
}

for (const [status, body] of [[503, []], [200, { targets: [] }], [302, null]]) {
  test(`a /json/list answering HTTP ${status} with ${JSON.stringify(body)} never proves uBlock Origin missing`, async () => {
    const devtools = await brokenTargetList(status, body);
    const out = mkdtempSync(join(tmpdir(), "features-out-"));
    try {
      const report = await runFeatureChecks({
        control: { call: async () => [] },
        cdpPort: devtools.port,
        platform: "linux",
        out,
        only: ["adblock.blocks", "extensions.listed"],
        timeoutSeconds: 1.5,
      });
      assert.deepEqual(report.results.map((result) => [result.id, result.status, result.symptom]), [
        ["adblock.blocks", "FAIL", null],
        ["extensions.listed", "FAIL", null],
      ], JSON.stringify(report.results));
      assert.equal(report.ok, false);
    } finally {
      await devtools.close();
      rmSync(out, { recursive: true, force: true });
    }
  });
}

test("a malformed /json/list fails extensions.listed even when the control socket lists uBlock Origin", async () => {
  const devtools = await brokenTargetList(200, { targets: [] });
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const report = await runFeatureChecks({
      control: { call: async () => [{ id: UBO_ID, name: "uBlock Origin", enabled: true }] },
      cdpPort: devtools.port,
      platform: "linux",
      out,
      only: ["extensions.listed"],
      timeoutSeconds: 1.5,
    });
    assert.deepEqual(report.results.map((result) => [result.id, result.status, result.symptom]), [["extensions.listed", "FAIL", null]], "never XPASS or XFAIL on a broken target list");
    assert.match(report.results[0].detail, /target list didn't answer with a list/);
  } finally {
    await devtools.close();
    rmSync(out, { recursive: true, force: true });
  }
});

const liveTimers = () => process.getActiveResourcesInfo().filter((kind) => kind === "Timeout").length;

test("readiness wakes a pending settings retry and shortens subsequent waits", async () => {
  const ready = new AbortController();
  const pending = waitForBlockerStatus(ready.signal, 500, (ms, _, { signal }) => {
    assert.equal(ms, 500);
    return new Promise((resolve, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
  });
  ready.abort();
  await pending;
  const clock = fakeClock({ step: (ms) => ms });
  await waitForBlockerStatus(ready.signal, 500, clock.wait);
  assert.deepEqual(clock.waits, [100]);
});

test("the blank target opens during uBlock startup, sends no request before readiness and closes on either outcome", async () => {
  for (const ready of [true, false]) {
    const events = [];
    let failed;
    const open = async () => {
      events.push("open");
      return {
        session: {
          on: (name, callback) => { if (name === "Network.loadingFailed") failed = callback; },
          send: async (method) => events.push(method),
          eval: async () => {
            events.push("fetch");
            failed({ errorText: "net::ERR_BLOCKED_BY_CLIENT" });
            return ["loaded", "failed"];
          },
        },
        navigate: async (url) => events.push(url),
        evaluate: async () => FIXTURE_TITLE,
        close: async () => events.push("close"),
      };
    };
    const load = async () => ({
      async uboReady() {
        events.push("ready");
        if (!ready) throw new Error("startup failed");
        return "100 ms";
      },
    });
    const verdict = await checkBlocking({ cdpPort: 1, fixture: { url: "fixture" }, deadline: Date.now() + 5000, open, load, onReady: () => events.push("wake") });
    assert.equal(verdict.ok, ready);
    assert.deepEqual(events, ["open", "Network.enable", "ready", ...(ready ? ["wake", "fixture", "fetch"] : []), "close"]);
  }
});

test("a fixture load during the first title check wakes the next check without a polling delay", async (t) => {
  let notify, failed, reads = 0;
  const waits = [];
  t.mock.method(globalThis, "setTimeout", (done, ms) => { waits.push(ms); done(); });
  const page = {
    session: {
      on(method, handler) {
        if (method === "Page.loadEventFired") notify = handler;
        if (method === "Network.loadingFailed") failed = handler;
      },
      async send() {},
      async eval() {
        failed({ errorText: "net::ERR_BLOCKED_BY_CLIENT" });
        return ["loaded", "failed"];
      },
    },
    async navigate() {},
    async evaluate() {
      if (++reads === 1) {
        notify?.();
        return false;
      }
      return FIXTURE_TITLE;
    },
    async close() {},
  };
  const verdict = await checkBlocking({
    cdpPort: 1, fixture: { url: "fixture" }, deadline: Date.now() + 5000,
    open: async () => page, load: async () => ({ uboReady: async () => "100 ms" }),
  });
  assert.equal(verdict.ok, true, verdict.detail);
  assert.equal(reads, 2);
  assert.deepEqual(waits, []);
  assert.match(verdict.detail, /ms to fixture, .* ms for requests/);
});

test("uBlock startup releases the WebUI probes before the long readiness wait and preserves the extension clock", async (t) => {
  const events = [];
  const timers = [];
  const schedule = globalThis.setTimeout;
  t.mock.method(globalThis, "setTimeout", (fn, ms, ...args) => {
    timers.push(ms);
    return schedule(fn, ms, ...args);
  });
  const devtools = await silentDevtools({
    targets: [{ id: "ubo", ...UBO_TARGET }],
    answers: {
      "Runtime.evaluate": (_, { expression }) => {
        const value = vm.runInNewContext(expression, {
          self: { µBlock: { isReadyPromise: true }, vAPI: { T0: 100 } },
          µBlock: { isReadyPromise: { then: (fn) => { events.push("resolved"); return fn(); } }, supportStats: { allReadyAfter: "55000 ms" } },
          Date: { now: () => 55101 },
        });
        return { result: { value } };
      },
    },
  });
  try {
    const ready = await uboReady(devtools.port, {
      seconds: 90, onStarted: () => events.push("started"), onTiming: (timing) => events.push(timing),
    });
    assert.equal(ready, "55000 ms");
    assert.deepEqual(events, ["started", "resolved", { origin: 100, resolved: 55101 }]);
    assert.ok(timers.filter((ms) => ms > 55_000 && ms <= 90_000).length >= 2, "both connection and evaluation allow a cold launch");
  } finally {
    await devtools.close();
  }
});

test("uboReady and DevTools sends leave no timer holding Node open until their deadline once they answer", async () => {
  const devtools = await silentDevtools({
    targets: [{ id: "ubo", ...UBO_TARGET }],
    answers: { "Runtime.evaluate": { result: { type: "object", value: { ready: "2730 ms" } } } },
  });
  const before = liveTimers();
  try {
    assert.equal(await uboReady(devtools.port, { seconds: 20 }), "2730 ms");
    const [target] = await (await fetch(`http://127.0.0.1:${devtools.port}/json/list`)).json();
    const session = await cdpSession(target, { connectTimeout: 20_000 });
    await session.send("Page.enable", {}, { timeout: 20_000 });
    session.close();
  } finally {
    await devtools.close();
  }
  assert.ok(devtools.seen.includes("Runtime.evaluate"), `uboReady asked uBlock Origin (${devtools.seen.join(", ")})`);
  assert.equal(liveTimers(), before, `uboReady and send left ${liveTimers() - before} timers running, so a smoke that awaits them lingers until their 20 s deadline`);
});

for (const crashOn of ["Inspector.enable", "Page.navigate", "Runtime.evaluate"]) {
  test(`a Settings renderer crash during ${crashOn} fails even if a retry would pass`, async () => {
    const rendered = { url: "chrome://settings/", readyState: "complete", main: true };
    const devtools = await silentDevtools({ crashOn, answers: { "Runtime.evaluate": { result: { value: rendered } } } });
    const out = mkdtempSync(join(tmpdir(), "features-out-"));
    try {
      const report = await runFeatureChecks({ cdpPort: devtools.port, platform: "macos", out, only: ["settings.page"], timeoutSeconds: 5 });
      assert.equal(report.ok, false);
      assert.equal(report.results[0].detail, "chrome://settings renderer crashed");
      assert.equal(report.results[0].symptom, crashOn === "Inspector.enable" ? null : "renderer-crashed");
      assert.equal(devtools.seen.filter((method) => method === "Target.createTarget").length, 1);
    } finally {
      await devtools.close();
      rmSync(out, { recursive: true, force: true });
    }
  });
}

test("a connected DevTools page that stops answering Runtime.evaluate can't hold a probe past the shared deadline", async () => {
  const devtools = await silentDevtools();
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  const started = Date.now();
  try {
    const verdict = await checkExtensionsPage({ cdpPort: devtools.port, out, deadline: started + 1500 });
    const took = Date.now() - started;
    assert.ok(devtools.seen.includes("Runtime.evaluate"), `the probe reached the page (${devtools.seen.join(", ")})`);
    assert.ok(took < 4000, `took ${took} ms, past the 1.5 s budget`);
    assert.deepEqual([verdict.ok, verdict.symptom], [false, null]);
  } finally {
    await devtools.close();
    rmSync(out, { recursive: true, force: true });
  }
});

const opened = (seen) => seen.filter((method) => method === "Target.createTarget").length;
const shot = { "Page.captureScreenshot": { data: "" } };

test("only a WebUI page that hasn't finished loading or shown an error page counts as still loading", () => {
  assert.equal(stillLoading({ readyState: "interactive" }), true);
  assert.equal(stillLoading({ readyState: "loading", errorPage: false }), true);
  assert.equal(stillLoading({ readyState: "complete" }), false);
  assert.equal(stillLoading({ readyState: "interactive", errorPage: true }), false);
  assert.equal(stillLoading(undefined), false);
});

test("a WebUI page still loading when its wait ends is opened again within the shared deadline", async () => {
  const rendered = { url: "chrome://settings/", readyState: "complete", main: true };
  const loading = { url: "chrome://settings/", readyState: "interactive", main: false };
  const devtools = await silentDevtools({ answers: { ...shot, "Runtime.evaluate": (seen) => ({ result: { value: opened(seen) > 1 ? rendered : loading } }) } });
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const verdict = await checkSettingsPage({ cdpPort: devtools.port, out, deadline: Date.now() + 8000, attemptMs: 400, retryMs: 50 });
    assert.equal(verdict.ok, true, verdict.detail);
    assert.equal(opened(devtools.seen), 2);
  } finally {
    await devtools.close();
    rmSync(out, { recursive: true, force: true });
  }
});

test("a WebUI page that never finishes loading fails at the shared deadline as still loading", { timeout: 10_000 }, async (t) => {
  const loading = { url: "chrome://settings/", readyState: "interactive", main: false };
  let now = Date.now();
  const elapsedPerAttempt = 10_000;
  const deadline = now + 2 * elapsedPerAttempt;
  t.mock.method(Date, "now", () => now);
  const devtools = await silentDevtools({
    answers: {
      ...shot,
      "Runtime.evaluate": { result: { value: loading } },
      "Target.closeTarget": () => {
        now += elapsedPerAttempt;
        return { success: true };
      },
    },
  });
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const verdict = await checkSettingsPage({ cdpPort: devtools.port, out, deadline, attemptMs: 200, retryMs: 0 });
    assert.deepEqual([verdict.ok, verdict.detail], [false, "url chrome://settings/, readyState interactive, settings-main missing"]);
    assert.equal(opened(devtools.seen), 2);
    assert.equal(now, deadline);
  } finally {
    await devtools.close();
    rmSync(out, { recursive: true, force: true });
  }
});

for (const [label, page, check] of [
  ["a loaded Settings page without settings-main", { url: "chrome://settings/", readyState: "complete", main: false }, checkSettingsPage],
  ["an extensions error page", { url: "chrome-error://chromewebdata/", readyState: "interactive", manager: false, errorPage: true }, checkExtensionsPage],
  ["a Settings error page", { url: "chrome-error://chromewebdata/", readyState: "interactive", main: false, errorPage: true }, checkSettingsPage],
]) {
  test(`${label} fails at once instead of being opened again`, async () => {
    const devtools = await silentDevtools({ answers: { ...shot, "Runtime.evaluate": { result: { value: page } } } });
    const out = mkdtempSync(join(tmpdir(), "features-out-"));
    try {
      const verdict = await check({ cdpPort: devtools.port, out, deadline: Date.now() + 8000, attemptMs: 300, retryMs: 50 });
      assert.deepEqual([verdict.ok, verdict.final], [false, true]);
      assert.equal(opened(devtools.seen), 1);
    } finally {
      await devtools.close();
      rmSync(out, { recursive: true, force: true });
    }
  });
}

for (const [label, page, check] of [
  ["a Settings error page", { url: "chrome-error://chromewebdata/", readyState: "interactive", main: false, errorPage: true }, checkSettingsPage],
  ["an extensions error page", { url: "chrome-error://chromewebdata/", readyState: "interactive", manager: false, errorPage: true }, checkExtensionsPage],
]) {
  test(`${label} ends its wait on the first probe instead of polling until the attempt times out`, async () => {
    const devtools = await silentDevtools({ answers: { ...shot, "Runtime.evaluate": { result: { value: page } } } });
    const out = mkdtempSync(join(tmpdir(), "features-out-"));
    const started = Date.now();
    try {
      const verdict = await check({ cdpPort: devtools.port, out, deadline: started + 30_000, attemptMs: 20_000, retryMs: 50 });
      assert.deepEqual([verdict.ok, verdict.final], [false, true]);
      assert.equal(devtools.seen.filter((method) => method === "Runtime.evaluate").length, 1);
      assert.ok(Date.now() - started < 5000, `took ${Date.now() - started} ms`);
    } finally {
      await devtools.close();
      rmSync(out, { recursive: true, force: true });
    }
  });
}

test("the extensions page probe ends at the shared deadline with no extra floor", async () => {
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  const started = Date.now();
  try {
    const report = await runFeatureChecks({ control: { call: async () => [] }, cdpPort: 1, platform: "macos", out, only: ["extensions.page"], timeoutSeconds: 0.08 });
    assert.equal(report.results[0].status, "FAIL");
    assert.equal(report.results[0].symptom, null, "no DevTools is never the known symptom");
    assert.ok(Date.now() - started < 5000, `took ${Date.now() - started} ms`);
  } finally {
    rmSync(out, { recursive: true, force: true });
  }
});

test("extensions.listed asks once when Ardia answers unknown_method, not until the deadline", async () => {
  const ardia = await fakeArdia({});
  const control = await connectControl(ardia.path);
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const report = await runFeatureChecks({ control, cdpPort: 1, platform: "macos", out, only: ["extensions.listed"], timeoutSeconds: 30 });
    assert.deepEqual(report.results.map((result) => [result.id, result.status]), [["extensions.listed", "FAIL"]]);
    assert.match(report.results[0].detail, /extensions.list didn't answer: .*unknown_method/);
    assert.deepEqual(ardia.calls, ["extensions.list"]);
  } finally {
    control.close();
    await ardia.close();
    rmSync(out, { recursive: true, force: true });
  }
});

test("runFeatureChecks reports a status it never got as a failure, not a pass", async () => {
  const ardia = await fakeArdia({});
  const control = await connectControl(ardia.path);
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const report = await runFeatureChecks({ control, cdpPort: 1, platform: "macos", out, only: ["adblock.settings", "updates.configured"], timeoutSeconds: 30 });
    assert.deepEqual(report.results.map((result) => result.status), ["FAIL", "FAIL"]);
    assert.match(report.results[0].detail, /features.status didn't answer: .*unknown_method/);
    assert.deepEqual(ardia.calls, ["features.status"], "unknown_method is asked once, not retried until the deadline");
    assert.equal(report.ok, false);
  } finally {
    control.close();
    await ardia.close();
    rmSync(out, { recursive: true, force: true });
  }
});

test("controlApprovalKey names a program the way the Mac control socket keys its approvals", () => {
  const peer = { identifier: "node", team: "HX7739G8FX", cdhash: "8A6A5F", path: "/opt/node/bin/node", teamAnchored: true, appleAnchored: false };
  assert.equal(controlApprovalKey(peer), "team:HX7739G8FX:node");
  assert.equal(controlApprovalKey({ ...peer, team: null, teamAnchored: false, appleAnchored: true }), "apple:node");
  assert.equal(controlApprovalKey({ ...peer, teamAnchored: false }), "code:8a6a5f:/opt/node/bin/node");
  assert.equal(controlApprovalKey({ ...peer, team: null, teamAnchored: false, cdhash: null }), null);
});

test("inspectExecutable reads codesign's identity and checks the anchors the app checks", () => {
  const calls = [];
  const run = (command, args) => {
    calls.push(args.join(" "));
    if (args[0] === "-dvvv") return { status: 0, stdout: "", stderr: "Executable=/x/node\nIdentifier=node-1a2b\nCDHash=ABCDEF\nTeamIdentifier=not set\n" };
    return { status: 1 };
  };
  const peer = inspectExecutable("/x/node", run);
  assert.deepEqual(peer, { identifier: "node-1a2b", team: null, cdhash: "ABCDEF", path: "/x/node", teamAnchored: false, appleAnchored: false });
  assert.equal(controlApprovalKey(peer), "code:abcdef:/x/node");
  assert.deepEqual(calls, ["-dvvv /x/node", "--verify -R=anchor apple /x/node"]);
});

test("seedControlApproval writes a private approvals file the app accepts", () => {
  const dir = mkdtempSync(join(tmpdir(), "ac-approve-"));
  try {
    const inspect = () => ({ identifier: "ardia-feature-check", team: null, cdhash: "C0FFEE", path: "/x/ardia-feature-check", teamAnchored: false, appleAnchored: false });
    const approval = seedControlApproval(dir, "/x/ardia-feature-check", { inspect, now: () => 1_700_000_000_000 });
    const file = join(dir, APPROVALS_NAME);
    assert.equal(statSync(file).mode & 0o777, 0o600);
    assert.deepEqual(JSON.parse(readFileSync(file, "utf8")), [approval]);
    assert.deepEqual(approval, { key: "code:c0ffee:/x/ardia-feature-check", name: "ardia-feature-check", signedBy: "not signed by a developer", path: "/x/ardia-feature-check", added: 1_700_000_000 });
    assert.throws(() => seedControlApproval(dir, "/x/ardia-feature-check", { inspect: () => ({ path: "/x/ardia-feature-check" }) }), /can't name/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("--check-client is refused unless attached on macOS", () => {
  assert.throws(() => parseArgs(["--out", "/tmp/o", "--app", "/x/Ardia.app", "--platform", "macos", "--check-client"]), /--check-client needs/);
  assert.throws(() => parseArgs(["--out", "/tmp/o", "--attach-socket", "/tmp/s", "--cdp-port", "9222", "--platform", "linux", "--check-client"]), /--check-client needs/);
  assert.equal(parseArgs(["--out", "/tmp/o", "--attach-socket", "/tmp/s", "--cdp-port", "9222", "--platform", "macos", "--check-client"]).checkClient, true);
  assert.throws(() => parseArgs(["--out", "/tmp/o", "--attach-socket", "/tmp/s", "--cdp-port", "9222", "--platform", "macos", "--approve-self"]), /unknown argument --approve-self/);
});

test("buildCheckClient bakes the one socket into an ad hoc signed client and refuses a socket it can't spell", () => {
  const calls = [];
  const run = (command, args) => {
    calls.push([command, ...args]);
    return { status: 0 };
  };
  assert.equal(buildCheckClient("/tmp/ac-release.x/ArdiaControl.sock", "/c", run), "/c/ardia-feature-check");
  assert.deepEqual(calls[0].slice(0, 6), ["cc", "-O2", "-Wall", "-Werror", '-DCONTROL_SOCKET="/tmp/ac-release.x/ArdiaControl.sock"', `-DCONTROL_PROTOCOL=${CONTROL_PROTOCOL}`]);
  assert.deepEqual(calls[1], ["codesign", "--force", "--sign", "-", "/c/ardia-feature-check"]);
  assert.throws(() => buildCheckClient("/tmp/a\nb.sock", "/c", run), /can't be built/);
  assert.throws(() => buildCheckClient("/s", "/c", () => ({ status: 1, stderr: "no cc" })), /cc couldn't make the check client: no cc/);
});

function fakeClient(lines, { exit = 0 } = {}) {
  const started = [];
  const start = (method) => {
    const child = new EventEmitter();
    child.stdout = new PassThrough();
    child.killed = false;
    child.kill = () => { child.killed = true; };
    started.push({ method, child });
    setImmediate(() => {
      for (const line of lines(method)) child.stdout.write(`${line}\n`);
      child.stdout.end();
      child.stdout.once("end", () => setImmediate(() => child.emit("close", exit)));
    });
    return child;
  };
  return { start, started };
}

test("clientControl answers the allowed reads, refuses anything else unasked, and maps a refusal to closed", async () => {
  const replies = (method) => [
    JSON.stringify({ id: 1, result: { protocol: CONTROL_PROTOCOL } }),
    ...(method === "hello" ? [] : [JSON.stringify({ id: 2, result: { method } })]),
  ];
  const { start, started } = fakeClient(replies);
  const control = clientControl("/c/ardia-feature-check", { start });
  assert.deepEqual(await control.call("hello", { protocol: CONTROL_PROTOCOL }), { protocol: CONTROL_PROTOCOL });
  assert.deepEqual(await control.call("features.status", {}), { method: "features.status" });
  assert.deepEqual(started.map((s) => s.method), ["hello", "features.status"]);
  assert.ok(started.every((s) => s.child.killed));
  for (const [method, params] of [["quit", {}], ["tabs.open", { url: "https://example.com" }], ["status", { all: true }], ["hello", { protocol: 1 }]]) {
    await assert.rejects(control.call(method, params), (error) => error.code === "bad_request");
  }
  assert.equal(started.length, 2, "a refused request never starts the client");
  assert.deepEqual(CHECK_CLIENT_METHODS, ["hello", "status", "features.status", "extensions.list"]);
  const refused = clientControl("/c/ardia-feature-check", { start: fakeClient(() => []).start });
  await assert.rejects(refused.call("hello", { protocol: CONTROL_PROTOCOL }), (error) => error.code === "closed" && /hello: closed - the control connection closed/.test(error.message));
  const failing = clientControl("/c/ardia-feature-check", { start: fakeClient(() => [JSON.stringify({ id: 1, error: { code: "protocol", message: "too old" } })]).start });
  await assert.rejects(failing.call("status", {}), (error) => error.code === "protocol");
  const hung = Object.assign(new EventEmitter(), { stdout: new PassThrough(), killed: false, kill() { this.killed = true; } });
  const quiet = clientControl("/c/ardia-feature-check", { start: () => hung });
  await assert.rejects(quiet.call("status", {}, 20), (error) => error.code === "timeout" && /status got no answer within 0.02 s/.test(error.message));
  assert.ok(hung.killed, "a client that never answers is killed at the deadline");
  control.close();
  await assert.rejects(control.call("status", {}), (error) => error.code === "closed");
});

test("the built check client sends only hello and the one read it was asked, to the socket it was built for", { skip: process.platform !== "darwin" && "macOS only" }, async () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "ac-client-")));
  const socket = join(dir, "s.sock");
  const received = [];
  const server = net.createServer((connection) => {
    let buffer = "";
    connection.setEncoding("utf8");
    connection.on("data", (chunk) => {
      buffer += chunk;
      let at;
      while ((at = buffer.indexOf("\n")) >= 0) {
        const request = JSON.parse(buffer.slice(0, at));
        buffer = buffer.slice(at + 1);
        received.push(request);
        connection.write(`${JSON.stringify({ event: "noise" })}\n${JSON.stringify({ id: request.id, result: { echoed: request.method } })}\n`);
      }
    });
  });
  await new Promise((done) => server.listen(socket, done));
  try {
    const client = buildCheckClient(socket, dir);
    const control = clientControl(client);
    assert.deepEqual(await control.call("extensions.list", {}), { echoed: "extensions.list" });
    assert.deepEqual(received, [
      { id: 1, method: "hello", params: { protocol: CONTROL_PROTOCOL } },
      { id: 2, method: "extensions.list", params: {} },
    ]);
    const unknown = spawnSync(client, ["tabs.open"]);
    assert.equal(unknown.status, 64);
    assert.equal(spawnSync(client, ["status", "extra"]).status, 64);
    assert.equal(received.length, 2, "an unknown method never reaches the socket");
    assert.match(spawnSync("codesign", ["-dvvv", client], { encoding: "utf8" }).stderr, /CDHash=/);
    control.close();
  } finally {
    await new Promise((done) => server.close(done));
    rmSync(dir, { recursive: true, force: true });
  }
});

test("waitForSocket waits for a socket that appears late and gives up on one that never does", async () => {
  let clock = 0;
  const now = () => clock;
  const wait = async (ms) => { clock += ms; };
  await waitForSocket("/s", { timeoutMs: 5000, exists: () => clock >= 3000, wait, now });
  clock = 0;
  await assert.rejects(waitForSocket("/s", { timeoutMs: 1000, exists: () => false, wait, now }), /no control socket at \/s within 1 s/);
});
