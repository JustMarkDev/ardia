import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { chmodSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, watch, writeFileSync } from "node:fs";
import net from "node:net";
import { join } from "node:path";
import { EXTENSION_SETTINGS, LOAD_EXTENSION_SWITCH, PROBE_NAME, siteControlsPoint, verifyExtensionPopup, FIELD_COLOR, PAGE_COLOR, X11_COMMAND_BAR_SHOTS, X11_MENU_SHOTS, verifyX11CommandBar, backtraceCommand, displayLaunch, isTransientStartupTimeout, menuBoxOverPage, pagePressAway, verifyX11Menu, captureBacktrace, checkLayout, crashedBeforeSocket, PAINT_MIN_PIXELS, paintVerdict, parseArgs, parseProcStat, quitOnceReady, resolveAppLayout, RPM_REPOSITORY_FILES, runSmoke, sampleScreenWithX11, statusReady, tabLoaded, tryConnectUnix, unpackPackage, waitForPaint, watchProcessFamily, xDisplayOf, COMPOSITED_START, launchCommand } from "./smoke-gpui.mjs";
import { test } from "node:test";
import { EXTENSION_UI, extensionDraw, extensionPress, paintedScreen, blankScreen, makeTempDir, killRecorded, fakeApp, alive, OUTPUT, PAGE_RECT, FIELD_RECT } from "./smoke-gpui-fixtures.mjs";
import { writeSeededBlocker } from "../ubo/fixture.mjs";

test("release smokes reuse one complete extraction in independent trees", { skip: process.platform !== "linux" }, (t) => {
  const dir = makeTempDir(t);
  const cache = join(dir, "cache");
  const source = join(dir, "ardia");
  mkdirSync(cache);
  mkdirSync(source);
  const archive = join(dir, "package.tar.xz");
  writeFileSync(join(source, "install.sh"), "original", { mode: 0o755 });
  assert.equal(spawnSync("tar", ["-cJf", archive, "-C", dir, "ardia"]).status, 0);
  const first = unpackPackage(archive, makeTempDir(t), cache);
  writeFileSync(join(first.root, "install.sh"), "changed");
  const second = unpackPackage(archive, makeTempDir(t), cache);
  assert.equal(readFileSync(join(second.root, "install.sh"), "utf8"), "original");
  assert.equal(readdirSync(cache).filter((name) => !name.endsWith(".lock")).length, 1);
  writeFileSync(archive, "broken");
  assert.throws(() => unpackPackage(archive, makeTempDir(t), cache), /exited/);
});

test("parseArgs validates required flags and options", () => {
  const parsed = parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--expected-version", "0.2.50", "--timeout-seconds", "30", "--no-xvfb", "--require-ubo", "--layout-only"]);
  assert.equal(parsed.expectedVersion, "0.2.50");
  assert.equal(parsed.timeoutSeconds, 30);
  assert.equal(parsed.xvfb, false);
  assert.equal(parsed.requireUbo, true);
  assert.equal(parsed.layoutOnly, true);
  assert.equal(parsed.compositor, false);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--compositor"]).compositor, true);
  assert.equal(parsed.allowUnpainted, false);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--allow-unpainted"]).allowUnpainted, true);
  assert.equal(parsed.menu, true);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--no-menu"]).menu, false);
  assert.throws(() => parseArgs(["--out", "/tmp/out"]), /exactly one of --app and --package/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--package", "/tmp/b.tar.xz", "--out", "/tmp/out"]), /exactly one/);
  assert.throws(() => parseArgs(["--app", "/tmp/a"]), /--out is required/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/out", "--timeout-seconds", "0"]), /positive number/);
});

test("checkLayout requires chrome and libardia_app.so and refuses retired ardia-ui", (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "chrome"), "bin");
  writeFileSync(join(runtime, "libardia_app.so"), "so");

  const layout = resolveAppLayout(dir);
  const info = checkLayout(layout);
  assert.equal(info.hasUbo, false);
  assert.throws(() => checkLayout(layout, { requireUbo: true }), /Resources\/Extensions\/ublock\/manifest\.json/);

  mkdirSync(join(runtime, "Resources/Extensions/ublock"), { recursive: true });
  writeFileSync(join(runtime, "Resources/Extensions/ublock/manifest.json"), '{"manifest_version":2,"key":"k"}');
  assert.equal(checkLayout(layout, { requireUbo: true }).hasUbo, true);

  mkdirSync(join(runtime, "ardia-ui"), { recursive: true });
  assert.throws(() => checkLayout(layout), /retired ardia-ui/);
  rmSync(join(runtime, "ardia-ui"), { recursive: true, force: true });

  rmSync(join(runtime, "libardia_app.so"));
  assert.throws(() => checkLayout(layout), /no libardia_app\.so/);
});

test("runSmoke exercises hello, status, new_tab, list_tabs and quit over ArdiaControl.sock", async (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  mkdirSync(join(runtime, "Resources/Extensions/ublock"), { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeSeededBlocker(join(runtime, "Resources/Extensions/ublock"));

  const fakeLauncher = fakeApp();
  writeFileSync(join(runtime, "chrome"), fakeLauncher, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);

  const res = await runSmoke({
    app: join(dir, "app"),
    pkg: null,
    out,
    expectedVersion: "0.2.50-nightly.9",
    timeoutSeconds: 15,
    requireUbo: true,
    layoutOnly: false,
    xvfb: false,
    noSandbox: false,
    sampleScreen: paintedScreen,
  });
  assert.equal(res.ok, true);
  assert.ok(existsSync(join(out, "smoke-gpui.md")));
  const summary = readFileSync(join(out, "smoke-gpui.md"), "utf8");
  assert.match(summary, /hello -> Ardia 0\.2\.50-nightly\.9 \(protocol 4\)/);
  assert.match(summary, /title='Ardia GPUI Smoke'/);
  assert.match(summary, /page painted -> 40001 px of rgb\(255,0,255\) on the 1280x1024 screen/);
  assert.match(summary, /quit -> exited cleanly with code 0/);
  assert.match(summary, /uBlock Origin ships its precompiled default filters/);
  assert.doesNotMatch(summary, /second launch/);
});

test("runSmoke --require-ubo fails a package whose uBlock Origin would compile every list on a new profile's first page", async (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeSeededBlocker(join(runtime, "Resources/Extensions/ublock"), { seed: null });
  writeFileSync(join(runtime, "chrome"), fakeApp(), "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  await assert.rejects(
    runSmoke({ app: join(dir, "app"), pkg: null, out: join(dir, "out"), expectedVersion: null, timeoutSeconds: 15, requireUbo: true, layoutOnly: true, xvfb: false, noSandbox: false, sampleScreen: paintedScreen }),
    /not precompiled, so a new profile's first page waits for it to compile every list: no readable ardia-seed\/storage\.json/,
  );
});

function handingOffApp(dir, secondExit, name = "ardia", headlessExit = 21, headlessLine = undefined) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, name), fakeApp(0, { handOff: secondExit, headlessExit, headlessLine }), "utf8");
  chmodSync(join(runtime, name), 0o755);
  return join(dir, "app");
}

test("an engine with the hand-off gets a second launch, with the singleton socket gone, that must hand its link to the running Ardia", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const res = await runSmoke(crashOptions(handingOffApp(dir, 0), out, join(dir, "no-gdb")));
  assert.equal(res.ok, true);
  assert.ok(res.results.some((line) => /PASS {2}second launch with the singleton socket gone -> handed http:\/\/127\.0\.0\.1:\d+\/\S*\?second-launch to the running Ardia \(tab-2\), exit 0/.test(line)), res.results.join("\n"));
  assert.ok(res.results.some((line) => /PASS {2}third launch after the hand-off released the singleton -> handed http:\/\/127\.0\.0\.1:\d+\/\S*\?third-launch to the running Ardia \(tab-3\), exit 0/.test(line)), res.results.join("\n"));
  assert.ok(res.results.some((line) => /PASS {2}launch without a link after the hand-off released the singleton -> reported the running Ardia, exit 0/.test(line)), res.results.join("\n"));
  assert.ok(res.results.some((line) => /PASS {2}headless launch on the running Ardia's profile -> refused with exit 21/.test(line)), res.results.join("\n"));
});

test("a headless launch that opens the running Ardia's profile instead of refusing it fails the smoke", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  await assert.rejects(runSmoke(crashOptions(handingOffApp(dir, 0, "ardia", 0), out, join(dir, "no-gdb"))), /a headless launch on the running Ardia's profile exited 0 instead of refusing it/);
});

test("a headless launch that exits 21 for any reason but the running Ardia's profile fails the smoke", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const failedHandOff = handingOffApp(dir, 0, "ardia", 21, "Ardia didn't start because its control socket couldn't be reached, ");
  await assert.rejects(runSmoke(crashOptions(failedHandOff, out, join(dir, "no-gdb"))), /a headless launch on the running Ardia's profile exited 21 instead of refusing it/);
});

test("a raw build still named chrome gets no second launch, since Chromium would kill a chrome that left its singleton", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const res = await runSmoke(crashOptions(handingOffApp(dir, 0, "chrome"), out, join(dir, "no-gdb")));
  assert.equal(res.ok, true);
  assert.ok(!res.results.some((line) => /PASS.*second launch/.test(line)), res.results.join("\n"));
  assert.ok(res.results.some((line) => /^SKIP {2}hand-off launches .* -> the browser is named chrome, and Chromium kills a running chrome/.test(line)), res.results.join("\n"));
});

test("a second launch that fails to hand off fails the smoke", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  await assert.rejects(runSmoke(crashOptions(handingOffApp(dir, 21), out, join(dir, "no-gdb"))), /second launch with the singleton socket gone exited 21/);
});

function smokeApp(dir) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), fakeApp(), "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  return join(dir, "app");
}

test("a page that loads but never reaches the screen fails the smoke", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  await assert.rejects(
    runSmoke({ ...crashOptions(smokeApp(dir), out, join(dir, "no-gdb")), sampleScreen: blankScreen, paintSeconds: 1 }),
    /the loaded page never reached the screen: 0 px of rgb\(255,0,255\) on the 1280x1024 screen, need 40000/,
  );
  const report = JSON.parse(readFileSync(join(out, "results.json"), "utf8"));
  assert.equal(report.ok, false);
});

test("--allow-unpainted reports an unpainted page as a warning and the smoke still passes", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const res = await runSmoke({ ...crashOptions(smokeApp(dir), out, join(dir, "no-gdb")), sampleScreen: blankScreen, paintSeconds: 1, allowUnpainted: true });
  assert.equal(res.ok, true);
  assert.ok(res.results.some((line) => /^WARN  the loaded page never reached the screen: .*\(allowed by --allow-unpainted\)$/.test(line)));
  assert.ok(res.results.includes("PASS  quit -> exited cleanly with code 0"));
});

test("the paint check keeps sampling until the page shows, and a screen it can't read fails even with --allow-unpainted", async () => {
  let calls = 0;
  const later = await waitForPaint({ DISPLAY: ":9" }, () => {
    calls += 1;
    return calls < 3 ? { width: 10, height: 10, matched: 0 } : { width: 10, height: 10, matched: PAINT_MIN_PIXELS };
  }, Date.now() + 5_000);
  assert.equal(later.painted, true);
  assert.equal(calls, 3);
  const broken = await waitForPaint({ DISPLAY: ":9" }, () => {
    throw new Error("XGetImage failed on :9");
  }, Date.now());
  assert.equal(broken.painted, false);
  for (const allowUnpainted of [false, true]) {
    assert.throws(() => paintVerdict(broken, allowUnpainted), /could not read the X screen to check the page painted: XGetImage failed on :9/);
  }
  let flaky = 0;
  const readOnce = await waitForPaint({ DISPLAY: ":9" }, () => {
    flaky += 1;
    if (flaky > 1) throw new Error("XGetImage failed on :9");
    return { width: 10, height: 10, matched: 0 };
  }, Date.now() + 700);
  assert.equal(readOnce.error, null);
  assert.match(paintVerdict(readOnce, true), /^WARN  the loaded page never reached the screen: 0 px/);
});

test("the X display is read from the processes xvfb-run started, not the one the smoke inherited", () => {
  const xvfbRun = "PATH=/usr/bin\0DISPLAY=:0\0ARDIA_SMOKE_RUN_ID=x\0";
  const chrome = "DISPLAY=:99\0XAUTHORITY=/tmp/xvfb-run.abc/Xauthority\0ARDIA_SMOKE_RUN_ID=x\0";
  assert.deepEqual(xDisplayOf([xvfbRun, chrome], { DISPLAY: ":0" }), { DISPLAY: ":99", XAUTHORITY: "/tmp/xvfb-run.abc/Xauthority" });
  assert.deepEqual(xDisplayOf(["DISPLAY=:99\0"], {}), { DISPLAY: ":99", XAUTHORITY: "" });
  assert.equal(xDisplayOf([xvfbRun], { DISPLAY: ":0" }), null);
  const staleInherited = { DISPLAY: ":99" };
  assert.deepEqual(xDisplayOf(["DISPLAY=:99\0ARDIA_SMOKE_RUN_ID=x\0", chrome], staleInherited), { DISPLAY: ":99", XAUTHORITY: "/tmp/xvfb-run.abc/Xauthority" });
  const xvfbServer = "DISPLAY=:0\0XAUTHORITY=/tmp/xvfb-run.abc/Xauthority\0ARDIA_SMOKE_RUN_ID=x\0";
  for (const environs of [[xvfbRun, xvfbServer, chrome], [chrome, xvfbServer, xvfbRun]]) {
    assert.deepEqual(xDisplayOf(environs, { DISPLAY: ":0" }), { DISPLAY: ":99", XAUTHORITY: "/tmp/xvfb-run.abc/Xauthority" });
  }
  assert.throws(() => sampleScreenWithX11(null), /no X display found for Ardia/);
});

function crashingApp(dir) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), "#!/usr/bin/env node\nprocess.exit(132);\n", "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  return join(dir, "app");
}

function crashOptions(app, out, debuggerPath) {
  return { app, pkg: null, out, expectedVersion: null, timeoutSeconds: 15, requireUbo: false, layoutOnly: false, xvfb: false, noSandbox: false, debugger: debuggerPath, sampleScreen: paintedScreen };
}

test("an early crash runs Ardia once more under the debugger and keeps its backtrace", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const fakeGdb = join(dir, "gdb");
  writeFileSync(fakeGdb, "#!/bin/sh\necho 'Program received signal SIGILL, Illegal instruction.'\necho '#0  0x00005555 in ardia::linux::LinuxAppHost::StartLibrary ()'\necho '#1  0x00005556 in ardia::StartLinuxAppHost ()'\nexit 1\n", "utf8");
  chmodSync(fakeGdb, 0o755);
  await assert.rejects(runSmoke(crashOptions(crashingApp(dir), out, fakeGdb)), /exited early \(code=132/);
  const summary = readFileSync(join(out, "smoke-gpui.md"), "utf8");
  assert.match(summary, /INFO  backtrace of the early exit \(crash-backtrace\.log\)/);
  assert.match(summary, /INFO    #0  0x00005555 in ardia::linux::LinuxAppHost::StartLibrary \(\)/);
  assert.match(readFileSync(join(out, "crash-backtrace.log"), "utf8"), /SIGILL/);
});

test("an early crash without a debugger says so instead of failing the report", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  await assert.rejects(runSmoke(crashOptions(crashingApp(dir), out, join(dir, "no-such-gdb"))), /exited early \(code=132/);
  assert.match(readFileSync(join(out, "smoke-gpui.md"), "utf8"), /INFO  no backtrace: .*no-such-gdb is not installed/);
});

test("the debugger runs a launcher script through bash and wraps in xvfb-run when asked", (t) => {
  const dir = makeTempDir(t);
  const script = join(dir, "ardia");
  writeFileSync(script, "#!/usr/bin/env bash\nexec chrome\n");
  const [command, args] = backtraceCommand({ debuggerPath: "gdb", launcher: script, args: ["--no-onboarding"], xvfb: true });
  assert.equal(command, "xvfb-run");
  assert.deepEqual(args.slice(-4), ["--args", "bash", script, "--no-onboarding"]);
  assert.ok(args.includes("gdb") && args.includes("bt 60") && args.includes("info registers") && args.includes("x/64gx $sp"));
  const binary = join(dir, "chrome");
  writeFileSync(binary, Buffer.from([0x7f, 0x45, 0x4c, 0x46]));
  const [direct, directArgs] = backtraceCommand({ debuggerPath: "gdb", launcher: binary, args: [], xvfb: false });
  assert.equal(direct, "gdb");
  assert.deepEqual(directArgs.slice(-2), ["--args", binary]);
  assert.equal(crashedBeforeSocket({ code: 132, signal: null }), true);
  assert.equal(crashedBeforeSocket({ code: null, signal: "SIGILL" }), true);
  assert.equal(crashedBeforeSocket({ code: 1, signal: null }), false);
});

test("an extracted .deb or .rpm root resolves to usr/lib/ardia and its ardia-launch", (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "usr/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "chrome"), "bin");
  writeFileSync(join(runtime, "ardia-launch"), "#!/bin/sh\n");
  const layout = resolveAppLayout(dir);
  assert.equal(layout.runtime, runtime);
  assert.equal(layout.launcher, join(runtime, "ardia-launch"));
});

test("a directory where chrome or libardia_app.so belongs is not a valid layout", (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "lib/ardia");
  mkdirSync(join(runtime, "libardia_app.so"), { recursive: true });
  writeFileSync(join(runtime, "chrome"), "bin");
  assert.throws(() => checkLayout(resolveAppLayout(dir)), /has libardia_app\.so, but it is not a file/);
});

test("status and tab readiness use one rule before and after the deadline", () => {
  assert.equal(statusReady({ started: true, windows: 1 }), true);
  assert.equal(statusReady({ started: true }), false);
  assert.equal(statusReady({ started: "yes", windows: 2 }), false);
  assert.equal(statusReady({ started: true, windows: "1" }), false);
  const url = "http://127.0.0.1:1/smoke";
  const tab = { url, title: "Ardia GPUI Smoke", loading: false };
  assert.equal(tabLoaded(tab, url, 1), true);
  assert.equal(tabLoaded({ ...tab, url: "about:blank" }, url, 1), false);
  assert.equal(tabLoaded(tab, url, 0), false);
});

test("a launcher that can't be started still writes the report", async (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), "not executable");
  chmodSync(join(runtime, "chrome"), 0o644);
  await assert.rejects(runSmoke(crashOptions(join(dir, "app"), out, join(dir, "no-gdb"))), /could not be started/);
  assert.equal(JSON.parse(readFileSync(join(out, "results.json"), "utf8")).ok, false);
});

test("a reply that isn't an object fails the request instead of crashing the smoke", async (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), `#!/usr/bin/env node
const net = require("node:net");
const path = require("node:path");
const server = net.createServer((socket) => socket.on("data", () => socket.write("null\\n")));
server.listen(path.join(process.env.ARDIA_DATA_DIR, "ArdiaControl.sock"));
setTimeout(() => process.exit(0), 10000);
`, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  await assert.rejects(runSmoke(crashOptions(join(dir, "app"), out, join(dir, "no-gdb"))), /not an object: null/);
  assert.match(readFileSync(join(out, "smoke-gpui.md"), "utf8"), /FAIL  control socket sent a reply that is not an object/);
});

test("control errors keep the code the packaged feature checks use to stop retrying", async (t) => {
  const dir = makeTempDir(t);
  const path = join(dir, "ArdiaControl.sock");
  const server = net.createServer((socket) => {
    socket.on("error", () => {});
    socket.on("data", (chunk) => {
      for (const line of String(chunk).split("\n").filter(Boolean)) {
        const { id, method } = JSON.parse(line);
        if (method !== "silent") socket.write(`${JSON.stringify({ id, error: { code: "unknown_method", message: method } })}\n`);
      }
    });
  });
  await new Promise((done) => server.listen(path, done));
  const client = await tryConnectUnix(path);
  try {
    await assert.rejects(client.request(1, "features.status", {}), { message: /features.status failed: unknown_method/, code: "unknown_method" });
    await assert.rejects(client.request(2, "silent", {}, 20), { message: /timed out waiting for reply to silent/, code: "timeout" });
    client.close();
    await assert.rejects(client.request(3, "features.status", {}), { code: "closed" });
  } finally {
    client.close();
    await new Promise((done) => server.close(done));
  }
});

test("a launcher that dies leaves no child of its process group running", async (t) => {
  const dir = makeTempDir(t, (folder) => killRecorded(join(folder, "child.pid")));
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  const pidFile = join(dir, "child.pid");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), `#!/bin/sh\n"${process.execPath}" -e "setTimeout(() => {}, 60000)" &\necho $! > "${pidFile}"\nexit 132\n`, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  await assert.rejects(runSmoke(crashOptions(join(dir, "app"), out, join(dir, "no-gdb"))), /exited early \(code=132/);
  const child = Number(readFileSync(pidFile, "utf8"));
  assert.ok(child > 0);
  assert.equal(alive(child), false, `the launcher's child ${child} outlived the smoke`);
});

test("SIGTERM stops the launched Ardia's process family and still writes the report and logs", async (t) => {
  const dir = makeTempDir(t, (folder) => killRecorded(join(folder, "child.pid")));
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  const pidFile = join(dir, "child.pid");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), `#!/bin/sh\necho "launched before the signal"\n"${process.execPath}" -e "setTimeout(() => {}, 60000)" &\necho $! > "${pidFile}"\nwait\n`, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  const smoke = spawn(process.execPath, [new URL("./smoke-gpui.mjs", import.meta.url).pathname, "--app", join(dir, "app"), "--out", out, "--no-xvfb", "--timeout-seconds", "60"], { stdio: ["ignore", "pipe", "pipe"] });
  const exited = once(smoke, "exit");
  let child;
  try {
    child = await appears(pidFile, 15_000);
    assert.equal(alive(child), true, `the launcher's child ${child} was not running before SIGTERM`);
  } finally {
    smoke.kill("SIGTERM");
    await exited;
  }
  const [code, signal] = await exited;
  assert.deepEqual([code, signal], [143, null]);
  assert.equal(alive(child), false, `the launcher's child ${child} outlived the interrupted smoke`);
  assert.match(readFileSync(join(out, "smoke-gpui.md"), "utf8"), /FAIL  interrupted by SIGTERM/);
  assert.equal(JSON.parse(readFileSync(join(out, "results.json"), "utf8")).ok, false);
  assert.match(readFileSync(join(out, "stdout.log"), "utf8"), /launched before the signal/);
});

test("a debugger run past its deadline is stopped with every process it started, even one in its own process group", async (t) => {
  const dir = makeTempDir(t);
  const pidFile = join(dir, "child.pid");
  const launcher = join(dir, "chrome");
  writeFileSync(launcher, "#!/bin/sh\n");
  const slowGdb = join(dir, "gdb");
  writeFileSync(slowGdb, `#!/bin/sh\nperl -e 'setpgrp(0, 0); exec @ARGV' sleep 60 &\necho $! > "${pidFile}"\nsleep 60\n`, "utf8");
  chmodSync(slowGdb, 0o755);
  const childStarted = new Promise((done) => {
    const watcher = watch(dir, () => {
      if (readPublishedPid(pidFile) !== null) {
        watcher.close();
        done();
      }
    });
  });
  const lines = await captureBacktrace({ launcher, args: [], env: process.env, cwd: dir, xvfb: false }, slowGdb, dir, childStarted);
  assert.match(lines.join("\n"), /caught no frames/);
  assert.match(readFileSync(join(dir, "crash-backtrace.log"), "utf8"), /ran past its deadline and was stopped/);
  assert.equal(alive(Number(readFileSync(pidFile, "utf8"))), false);
});

test("a backtrace log that can't be written is reported instead of stopping the cleanup", async (t) => {
  const dir = makeTempDir(t);
  const launcher = join(dir, "chrome");
  writeFileSync(launcher, "#!/bin/sh\n");
  const quickGdb = join(dir, "gdb");
  writeFileSync(quickGdb, "#!/bin/sh\necho '#0  0x1 in crash ()'\n", "utf8");
  chmodSync(quickGdb, 0o755);
  const notAFolder = join(dir, "out-file");
  writeFileSync(notAFolder, "");
  const lines = await captureBacktrace({ launcher, args: [], env: process.env, cwd: dir, xvfb: false }, quickGdb, notAFolder);
  assert.match(lines.join("\n"), /INFO  could not write crash-backtrace\.log: /);
  assert.match(lines.join("\n"), /#0  0x1 in crash \(\)/);
});

test("a grandchild that starts its own session and is orphaned at once is still stopped", async (t) => {
  const dir = makeTempDir(t, (folder) => killRecorded(join(folder, "grandchild.pid")));
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  const pidFile = join(dir, "grandchild.pid");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), `#!/bin/sh\nperl -e 'use POSIX; POSIX::setsid(); exec @ARGV' "${process.execPath}" -e "setTimeout(() => {}, 60000)" &\necho $! > "${pidFile}"\nexit 132\n`, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  await assert.rejects(runSmoke(crashOptions(join(dir, "app"), out, join(dir, "no-gdb"))), /exited early \(code=132/);
  const grandchild = Number(readFileSync(pidFile, "utf8"));
  assert.ok(grandchild > 0);
  assert.equal(alive(grandchild), false, `the orphaned grandchild ${grandchild} outlived the smoke`);
});

test("a backtrace written right before the debugger exits is read in full", async (t) => {
  const dir = makeTempDir(t);
  const launcher = join(dir, "chrome");
  writeFileSync(launcher, "#!/bin/sh\n");
  const chattyGdb = join(dir, "gdb");
  writeFileSync(chattyGdb, `#!/bin/sh\nperl -e 'print "x" x 1000000, "\\n"; print "#$_  0x$_ in frame$_ ()\\n" for 0..14'\n`, "utf8");
  chmodSync(chattyGdb, 0o755);
  const lines = await captureBacktrace({ launcher, args: [], env: process.env, cwd: dir, xvfb: false }, chattyGdb, dir);
  const frames = lines.filter((line) => /^INFO {4}#\d+ /.test(line));
  assert.equal(frames.length, 15, lines.slice(0, 3).join("\n"));
  assert.match(frames.at(-1), /#14  0x14 in frame14 \(\)/);
});

test("a child a process starts in a new session from its SIGTERM handler is stopped too", async (t) => {
  const dir = makeTempDir(t, (folder) => {
    killRecorded(join(folder, "term-child.pid"));
    killRecorded(join(folder, "term-spawner.pid"));
  });
  const runtime = join(dir, "app/lib/ardia");
  const out = join(dir, "out");
  const ready = join(dir, "ready");
  const childPidFile = join(dir, "term-child.pid");
  const spawnerPidFile = join(dir, "term-spawner.pid");
  const spawner = join(dir, "term-spawner.mjs");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(
    spawner,
    [
      'import { spawn } from "node:child_process";',
      'import { writeFileSync } from "node:fs";',
      "const [ready, pidFile] = process.argv.slice(2);",
      'process.on("SIGTERM", () => {',
      '  const child = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { detached: true, stdio: "ignore" });',
      "  writeFileSync(pidFile, String(child.pid));",
      "  child.unref();",
      "  process.exit(0);",
      "});",
      'writeFileSync(ready, "ready\\n");',
      "setInterval(() => {}, 60000);",
      "",
    ].join("\n"),
    "utf8",
  );
  writeFileSync(
    join(runtime, "chrome"),
    `#!/bin/sh\nmkfifo "${ready}"\n"${process.execPath}" "${spawner}" "${ready}" "${childPidFile}" &\necho $! > "${spawnerPidFile}"\nread line < "${ready}"\nexit 132\n`,
    "utf8",
  );
  chmodSync(join(runtime, "chrome"), 0o755);
  await assert.rejects(runSmoke(crashOptions(join(dir, "app"), out, join(dir, "no-gdb"))), /exited early \(code=132/);
  const child = Number(readFileSync(childPidFile, "utf8"));
  assert.ok(child > 0);
  assert.equal(alive(child), false, `the child ${child} started from a SIGTERM handler outlived the smoke`);
});

function appWithLauncher(dir, app) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "chrome"), app, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  writeFileSync(join(runtime, "ardia-launch"), `#!/usr/bin/env bash\nexec "${process.execPath}" "$(dirname "$0")/chrome" "$@"\n`, "utf8");
  chmodSync(join(runtime, "ardia-launch"), 0o755);
  return { app: join(dir, "app"), trace: join(runtime, "chrome.trace") };
}

function tracingGdb(dir, trace) {
  const gdb = join(dir, "gdb");
  writeFileSync(
    gdb,
    `#!/bin/sh\nwhile [ "$1" != "--args" ]; do shift; done\nshift\n: > "${trace}"\n"$@"\ncode=$?\nif [ "$code" -eq 139 ] && grep -qx hello "${trace}" && grep -qx quit "${trace}"; then echo "#0  0x2 in teardown_after_quit ()"; else echo "debugged run exited $code without hello and quit"; fi\n`,
    "utf8",
  );
  chmodSync(gdb, 0o755);
  return gdb;
}

test("a crash after quit reruns Ardia under the debugger, quits it over the socket, and keeps the backtrace", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const { app, trace } = appWithLauncher(dir, fakeApp(139));
  await assert.rejects(runSmoke(crashOptions(app, out, tracingGdb(dir, trace))), /exited with code 139 \(signal=null\) after quit/);
  const summary = readFileSync(join(out, "smoke-gpui.md"), "utf8");
  assert.match(summary, /PASS  hello -> Ardia/);
  assert.match(summary, /INFO  rerunning Ardia under the debugger to catch the crash after quit/);
  assert.match(summary, /INFO    #0  0x2 in teardown_after_quit \(\)/);
  assert.deepEqual(readFileSync(trace, "utf8").trim().split("\n"), ["hello", "status", "quit"]);
});

test("a crash on receiving quit, before any reply, still reruns Ardia under the debugger", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const { app, trace } = appWithLauncher(dir, fakeApp(139, { replyToQuit: false }));
  await assert.rejects(runSmoke(crashOptions(app, out, tracingGdb(dir, trace))));
  const summary = readFileSync(join(out, "smoke-gpui.md"), "utf8");
  assert.match(summary, /INFO  rerunning Ardia under the debugger to catch the crash after quit/);
  assert.match(summary, /INFO    #0  0x2 in teardown_after_quit \(\)/);
});

test("a quit reply whose quitting is not the boolean true fails the smoke even when Ardia exits 0", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const { app } = appWithLauncher(dir, fakeApp(0, { quitting: '"false"' }));
  await assert.rejects(runSmoke(crashOptions(app, out, join(dir, "no-gdb"))), /quit did not return quitting=true: \{"quitting":"false"\}/);
});

test("a tab is only loaded once list_tabs says loading is false", () => {
  const url = "http://127.0.0.1:1/smoke";
  assert.equal(tabLoaded({ url, title: "Ardia GPUI Smoke" }, url, 1), false);
  assert.equal(tabLoaded({ url, title: "Ardia GPUI Smoke", loading: 0 }, url, 1), false);
  assert.equal(tabLoaded({ url, title: "Ardia GPUI Smoke", loading: false }, url, 1), true);
});

test("an .rpm without its dnf or zypper repository file fails the layout check", (t) => {
  const root = makeTempDir(t);
  const runtime = join(root, "usr/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "ardia"), "bin Ardia hand-off: bin");
  writeFileSync(join(runtime, "chrome"), '#!/bin/sh\nexec "$(dirname -- "$(readlink -f -- "$0")")/ardia" "$@"\n');
  chmodSync(join(runtime, "chrome"), 0o755);
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(runtime, "ardia-launch"), "#!/bin/sh\n");
  chmodSync(join(runtime, "ardia-launch"), 0o755);
  const packaged = { format: "rpm", root, runtime, launcher: join(runtime, "ardia-launch") };
  for (const repository of RPM_REPOSITORY_FILES) {
    assert.throws(() => checkLayout(packaged), new RegExp(`no /${repository.replaceAll(".", "\\.")}`));
    mkdirSync(join(root, repository, ".."), { recursive: true });
    writeFileSync(join(root, repository), "[ardia]\n");
  }
  assert.equal(checkLayout(packaged).hasUbo, false);
});

test("a package without the ardia binary or its launcher fails the layout check while a raw app directory keeps the chrome fallback", (t) => {
  const dir = makeTempDir(t);
  const root = join(dir, "ardia");
  const runtime = join(root, "lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "chrome"), "bin");
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  writeFileSync(join(root, "install.sh"), "#!/bin/sh\n");
  const packaged = { format: "tar.xz", root, runtime, launcher: join(root, "bin/ardia") };
  assert.throws(() => checkLayout(packaged), /lib\/ardia' has no ardia$/);
  writeFileSync(join(runtime, "ardia"), "bin");
  assert.throws(() => checkLayout(packaged), /tar\.xz package has no launcher at .*bin\/ardia/);
  mkdirSync(join(root, "bin"));
  writeFileSync(join(root, "bin/ardia"), "#!/bin/sh\n");
  chmodSync(join(root, "bin/ardia"), 0o644);
  assert.throws(() => checkLayout(packaged), /launcher .*bin\/ardia is not executable/);
  chmodSync(join(root, "bin/ardia"), 0o755);
  assert.throws(() => checkLayout(packaged), /lib\/ardia\/chrome is not executable/);
  chmodSync(join(runtime, "chrome"), 0o755);
  assert.throws(() => checkLayout(packaged), /lib\/ardia\/chrome is not the script that runs ardia/);
  writeFileSync(join(runtime, "chrome"), '#!/bin/sh\nexec "$(dirname -- "$(readlink -f -- "$0")")/ardia" "$@"\n');
  assert.throws(() => checkLayout(packaged), /engine has no second-launch hand-off/);
  writeFileSync(join(runtime, "ardia"), "bin Ardia hand-off: bin");
  assert.equal(checkLayout(packaged).hasUbo, false);
  assert.equal(checkLayout(packaged).handsOff, true);
  rmSync(join(runtime, "chrome"));
  assert.throws(() => checkLayout(packaged), /has no .*lib\/ardia\/chrome, the path a browser from before the rename relaunches through/);
  writeFileSync(join(runtime, "chrome"), "bin");
  rmSync(join(root, "bin"), { recursive: true });
  assert.equal(resolveAppLayout(root).launcher, join(runtime, "ardia"));
  rmSync(join(runtime, "ardia"));
  assert.equal(resolveAppLayout(root).launcher, join(runtime, "chrome"));
  assert.equal(checkLayout(resolveAppLayout(root)).hasUbo, false);
});

test("the post-quit driver never sends quit once its deadline passes or it is cancelled", async (t) => {
  const dir = makeTempDir(t);
  const seen = [];
  const server = net.createServer((socket) => {
    socket.setEncoding("utf8");
    let buf = "";
    socket.on("data", (chunk) => {
      buf += chunk;
      for (let nl = buf.indexOf("\n"); nl >= 0; nl = buf.indexOf("\n")) {
        const req = JSON.parse(buf.slice(0, nl));
        buf = buf.slice(nl + 1);
        seen.push(req.method);
        const result = req.method === "hello" ? { app: "Ardia", protocol: 4 } : { started: false, windows: 0 };
        socket.write(JSON.stringify({ id: req.id, result }) + "\n");
      }
    });
  });
  t.after(() => server.close());
  server.listen(join(dir, "ArdiaControl.sock"));
  await once(server, "listening");
  assert.equal(await quitOnceReady(dir, { until: Date.now() + 700 }), false);
  assert.ok(seen.includes("status"));
  const cancel = new AbortController();
  const driving = quitOnceReady(dir, { signal: cancel.signal, until: Date.now() + 60_000 });
  cancel.abort();
  assert.equal(await driving, false);
  assert.equal(seen.includes("quit"), false);
});

test("an early debugger exit cancels the post-quit driver and waits for it", async (t) => {
  const dir = makeTempDir(t);
  const launcher = join(dir, "chrome");
  writeFileSync(launcher, "#!/bin/sh\n");
  const quickGdb = join(dir, "gdb");
  writeFileSync(quickGdb, "#!/bin/sh\nexit 0\n", "utf8");
  chmodSync(quickGdb, 0o755);
  let cancelled = false;
  const drive = (signal) => new Promise((settle) => signal.addEventListener("abort", () => {
    cancelled = true;
    settle();
  }));
  const lines = await captureBacktrace({ launcher, args: [], env: process.env, cwd: dir, xvfb: false }, quickGdb, dir, 60_000, drive);
  assert.equal(cancelled, true);
  assert.match(lines.join("\n"), /caught no frames/);
});

test("a recorded pid that now belongs to a different process is never signalled", async (t) => {
  const bystander = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { stdio: "ignore" });
  t.after(() => bystander.kill("SIGKILL"));
  const own = spawnSync("ps", ["-o", "pgid=", "-p", String(process.pid)], { encoding: "utf8" }).stdout.trim();
  let started = "first";
  const table = () => [
    { pid: process.pid, ppid: 1, pgid: Number(own), zombie: false, started: "self" },
    { pid: bystander.pid, ppid: process.pid, pgid: Number(own), zombie: false, started },
  ];
  const family = watchProcessFamily(bystander.pid, { table, everyMs: 60_000 });
  started = "reused";
  await family.stop(200);
  assert.equal(alive(bystander.pid), true);
});

test("a process group whose recorded members are all gone is never signalled, even when its number is in use", async (t) => {
  const bystander = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { stdio: "ignore", detached: true });
  t.after(() => bystander.kill("SIGKILL"));
  await once(bystander, "spawn");
  const own = Number(spawnSync("ps", ["-o", "pgid=", "-p", String(process.pid)], { encoding: "utf8" }).stdout.trim());
  let started = "first";
  const table = () => [
    { pid: process.pid, ppid: 1, pgid: own, zombie: false, started: "self" },
    { pid: bystander.pid, ppid: process.pid, pgid: bystander.pid, zombie: false, started },
  ];
  const family = watchProcessFamily(bystander.pid, { table, everyMs: 60_000 });
  started = "reused";
  await family.stop(200);
  assert.equal(alive(bystander.pid), true);
});

test("a process group is dropped once no tracked member is left in it, so a reused group number is never adopted", async (t) => {
  const bystander = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { stdio: "ignore", detached: true });
  t.after(() => bystander.kill("SIGKILL"));
  await once(bystander, "spawn");
  const own = Number(spawnSync("ps", ["-o", "pgid=", "-p", String(process.pid)], { encoding: "utf8" }).stdout.trim());
  const group = bystander.pid;
  const self = { pid: process.pid, ppid: 1, pgid: own, zombie: false, started: "self" };
  const leader = { pid: group, ppid: process.pid, pgid: group, zombie: false, started: "leader" };
  const child = { pid: 4_000_001, ppid: group, pgid: group, zombie: false, started: "child" };
  const stranger = { pid: group, ppid: 1, pgid: group, zombie: false, started: "stranger" };
  const snapshots = [[self, leader, child], [self, child], [self, stranger]];
  let poll = 0;
  const table = () => snapshots[Math.min(poll++, snapshots.length - 1)];
  const family = watchProcessFamily(group, { table, everyMs: 60_000 });
  family.note();
  await family.stop(200);
  assert.equal(alive(bystander.pid), true);
});

test("a /proc stat line gives the parent, group, zombie state and the start time in clock ticks, whatever the command name", () => {
  const tail = Array.from({ length: 17 }, (_, index) => String(index)).join(" ");
  const line = (state, started) => `4321 (odd) name (x)) ${state} 77 4321 4321 0 -1 4194560 ${tail.split(" ").slice(0, 12).join(" ")} ${started} 1000 200`;
  assert.deepEqual(parseProcStat(4321, line("S", "123456")), { pid: 4321, ppid: 77, pgid: 4321, zombie: false, started: "123456" });
  assert.equal(parseProcStat(4321, line("Z", "123456")).zombie, true);
  assert.equal(parseProcStat(4321, "4321 (cut"), null);
});

test("two processes started within the same second under one pid are told apart by their /proc start ticks", async (t) => {
  const bystander = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { stdio: "ignore", detached: true });
  t.after(() => bystander.kill("SIGKILL"));
  await once(bystander, "spawn");
  const own = Number(spawnSync("ps", ["-o", "pgid=", "-p", String(process.pid)], { encoding: "utf8" }).stdout.trim());
  let started = "880001";
  const table = () => [
    { pid: process.pid, ppid: 1, pgid: own, zombie: false, started: "1" },
    { pid: bystander.pid, ppid: process.pid, pgid: bystander.pid, zombie: false, started },
  ];
  const family = watchProcessFamily(bystander.pid, { table, everyMs: 60_000 });
  started = "880002";
  await family.stop(200);
  assert.equal(alive(bystander.pid), true);
});

test("a child whose readable environment lacks the run marker is never adopted", async (t) => {
  const bystander = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { stdio: "ignore", detached: true });
  t.after(() => bystander.kill("SIGKILL"));
  await once(bystander, "spawn");
  const own = Number(spawnSync("ps", ["-o", "pgid=", "-p", String(process.pid)], { encoding: "utf8" }).stdout.trim());
  const root = 4_000_002;
  const table = () => [
    { pid: process.pid, ppid: 1, pgid: own, zombie: false, started: "1" },
    { pid: root, ppid: process.pid, pgid: root, zombie: false, started: "2" },
    { pid: bystander.pid, ppid: root, pgid: bystander.pid, zombie: false, started: "3" },
  ];
  const marks = () => ({ marked: new Set([root]), unmarked: new Set([bystander.pid]) });
  const family = watchProcessFamily(root, { marker: "run", table, marks, everyMs: 60_000 });
  await family.stop(200);
  assert.equal(alive(bystander.pid), true);
});

test("a composited launch runs the launcher through composited-start, which keeps its arguments", (t) => {
  const [command, args] = launchCommand({ launcher: "/opt/ardia/ardia", args: ["--no-onboarding"], xvfb: true, compositor: true });
  assert.equal(command, "xvfb-run");
  assert.deepEqual(args.slice(3), [COMPOSITED_START, "/opt/ardia/ardia", "--no-onboarding"]);
  assert.deepEqual(launchCommand({ launcher: "/opt/ardia/ardia", args: ["--x"], xvfb: true, compositor: false })[1].slice(3), ["/opt/ardia/ardia", "--x"]);
  assert.deepEqual(launchCommand({ launcher: "/opt/ardia/ardia", args: ["--x"], xvfb: false, compositor: false }), ["/opt/ardia/ardia", ["--x"]]);
  const dir = makeTempDir(t);
  const chrome = join(dir, "chrome");
  writeFileSync(chrome, Buffer.from([0x7f, 0x45, 0x4c, 0x46]));
  const [gdbCommand, gdbArgs] = backtraceCommand({ debuggerPath: "gdb", launcher: chrome, args: [], xvfb: true, compositor: true });
  assert.equal(gdbCommand, "xvfb-run");
  assert.deepEqual(gdbArgs.slice(3, 5), [COMPOSITED_START, "gdb"]);
  assert.deepEqual(gdbArgs.slice(-2), ["--args", chrome]);
});

function compositedSetup(t, compositorBody, launcherBody = "printf '%s|' \"$@\"", { screen = "0", owned = false } = {}) {
  const dir = makeTempDir(t);
  const bin = join(dir, "bin");
  mkdirSync(bin);
  const display = join(dir, "display");
  mkdirSync(display);
  writeFileSync(join(display, "screen"), screen);
  const owner = join(display, "owner");
  if (owned) writeFileSync(owner, "");
  const launched = join(dir, "launched");
  const marks = (body) => body.replaceAll("OWNED", owner).replaceAll("LAUNCHED", launched);
  const compositor = join(dir, "compositor");
  writeFileSync(join(bin, "xcompmgr"), `#!/bin/sh\nprintf '%s\\n' "$*" > "${compositor}.args"\necho $$ > "${compositor}.pid"\n${marks(compositorBody)}\n`, { mode: 0o755 });
  const launcher = join(dir, "launcher");
  writeFileSync(launcher, `#!/bin/sh\n${marks(launcherBody)}\n`, { mode: 0o755 });
  const [command, args] = launchCommand({ launcher, args: ["--a b", "-n"], xvfb: false, compositor: true });
  const env = { ...process.env, PATH: `${bin}:${process.env.PATH}`, COMPOSITED_START_SECONDS: "3", COMPOSITED_START_FAKE_DISPLAY: display };
  return { command, args, env, compositor, launched, display };
}

function compositedRun(t, compositorBody, launcherBody, options) {
  const setup = compositedSetup(t, compositorBody, launcherBody, options);
  const run = spawnSync(setup.command, setup.args, { encoding: "utf8", timeout: 20000, env: setup.env });
  return { run, ...setup };
}

function readPublishedPid(path) {
  const text = existsSync(path) ? readFileSync(path, "utf8") : "";
  return /^[1-9]\d*\n$/.test(text) ? Number(text) : null;
}

async function appears(path, within = 10000) {
  const until = Date.now() + within;
  for (;;) {
    const pid = readPublishedPid(path);
    if (pid !== null) return pid;
    if (Date.now() >= until) throw new Error(`${path} never contained a complete PID`);
    await new Promise((done) => setTimeout(done, 20));
  }
}

async function compositedStart(t, compositorBody, launcherBody, options) {
  const setup = compositedSetup(t, compositorBody, launcherBody, options);
  const child = spawn(setup.command, setup.args, { env: setup.env, stdio: ["ignore", "pipe", "pipe"] });
  let stderr = "";
  child.stderr.setEncoding("utf8");
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
  });
  const ended = once(child, "exit").then(([code, signal]) => ({ code, signal, stderr }));
  t.after(() => child.kill("SIGKILL"));
  return { child, ended, ...setup };
}

async function endsWithin(ended, ms) {
  let timer;
  const late = new Promise((_, fail) => {
    timer = setTimeout(() => fail(new Error(`the wrapper didn't end within ${ms} ms`)), ms);
  });
  try {
    return await Promise.race([ended, late]);
  } finally {
    clearTimeout(timer);
  }
}

const TAKES_THE_SELECTION = ": > OWNED\nexec sleep 30";

test("a composited launch starts xcompmgr, waits for it to own the selection, then runs the launcher with its arguments", (t) => {
  const { run, compositor } = compositedRun(t, "sleep 0.3\n: > OWNED\nexec sleep 30");
  assert.equal(run.status, 0, run.stderr);
  assert.equal(run.stdout, "--a b|-n|");
  assert.equal(readFileSync(`${compositor}.args`, "utf8").trim(), "-n");
  assert.equal(alive(Number(readFileSync(`${compositor}.pid`, "utf8"))), false, "the compositor outlived the launch");
});

test("a compositing manager already on the display is used, not a second one", (t) => {
  const { run, compositor } = compositedRun(t, TAKES_THE_SELECTION, undefined, { owned: true });
  assert.equal(run.status, 0, run.stderr);
  assert.equal(run.stdout, "--a b|-n|");
  assert.equal(existsSync(`${compositor}.pid`), false, "xcompmgr started beside a running compositing manager");
});

test("a compositing manager the launch didn't start that leaves while it runs fails the launch", (t) => {
  const { run } = compositedRun(t, TAKES_THE_SELECTION, "rm -f OWNED", { owned: true });
  assert.equal(run.status, 71, run.stderr);
  assert.match(run.stderr, /went away while the command ran/);
});

test("the selection probed is the one of the display's default screen", (t) => {
  for (const screen of ["0", "1", "3"]) {
    const { run, display } = compositedRun(t, TAKES_THE_SELECTION, undefined, { screen });
    assert.equal(run.status, 0, `${screen}: ${run.stderr}`);
    assert.deepEqual([...new Set(readFileSync(join(display, "selections"), "utf8").trim().split("\n"))], [`_NET_WM_CM_S${screen}`]);
  }
});

test("a composited launch keeps the launcher's exit status, a signal's included, and still stops the compositor", (t) => {
  const failed = compositedRun(t, TAKES_THE_SELECTION, "exit 7");
  assert.equal(failed.run.status, 7, failed.run.stderr);
  assert.equal(alive(Number(readFileSync(`${failed.compositor}.pid`, "utf8"))), false);
  const trapped = compositedRun(t, TAKES_THE_SELECTION, "kill -TRAP $$");
  assert.equal(trapped.run.status, 128 + 5, trapped.run.stderr);
  assert.equal(crashedBeforeSocket({ code: trapped.run.status, signal: null }), true);
  assert.equal(alive(Number(readFileSync(`${trapped.compositor}.pid`, "utf8"))), false);
});

test("a composited launch fails instead of running uncomposited when the compositor never comes up", (t) => {
  const died = compositedRun(t, "exit 1");
  assert.equal(died.run.status, 70);
  assert.equal(died.run.stdout, "");
  assert.match(died.run.stderr, /xcompmgr exited before a compositing manager took _NET_WM_CM_S0/);
  const silent = compositedRun(t, "exec sleep 10");
  assert.equal(silent.run.status, 70);
  assert.equal(silent.run.stdout, "");
  assert.match(silent.run.stderr, /no compositing manager took _NET_WM_CM_S0 within 3 s/);
  assert.equal(alive(Number(readFileSync(`${silent.compositor}.pid`, "utf8"))), false);
});

test("a compositor that exits while the launcher runs stops the launcher and fails the launch", async (t) => {
  const waitsForTheLauncher = ": > OWNED\nfor attempt in $(seq 1 400); do [ -s LAUNCHED ] && exit 0; sleep 0.025; done\nexit 0";
  const run = await compositedStart(t, waitsForTheLauncher, "echo $$ > LAUNCHED\nexec sleep 30");
  const launcher = await appears(run.launched);
  const { code, stderr } = await endsWithin(run.ended, 8000);
  assert.equal(code, 71, stderr);
  assert.match(stderr, /xcompmgr exited while the command ran/);
  assert.equal(alive(launcher), false, "the launcher outlived its compositor");
});

test("a signal during startup ends the wrapper and stops the compositor it started", async (t) => {
  for (const [signal, number] of [["SIGTERM", 15], ["SIGINT", 2], ["SIGHUP", 1]]) {
    const run = await compositedStart(t, "exec sleep 30", "echo $$ > LAUNCHED");
    const compositor = await appears(`${run.compositor}.pid`);
    run.child.kill(signal);
    const { code, stderr } = await endsWithin(run.ended, 8000);
    assert.equal(code, 128 + number, `${signal}: ${stderr}`);
    assert.equal(alive(compositor), false, `${signal} left the compositor running`);
    assert.equal(existsSync(run.launched), false, `${signal} still started the launcher`);
  }
});

test("a signal while the launcher runs reaches it, SIGINT included, and the compositor is stopped after", async (t) => {
  for (const [signal, number] of [["SIGINT", 2], ["SIGTERM", 15], ["SIGHUP", 1]]) {
    const run = await compositedStart(t, TAKES_THE_SELECTION, "echo $$ > LAUNCHED\nexec sleep 30");
    const launcher = await appears(run.launched);
    const compositor = await appears(`${run.compositor}.pid`);
    run.child.kill(signal);
    const { code, stderr } = await endsWithin(run.ended, 8000);
    assert.equal(code, 128 + number, `${signal}: ${stderr}`);
    assert.equal(alive(launcher), false, `${signal} didn't reach the launcher`);
    assert.equal(alive(compositor), false, `${signal} left the compositor running`);
  }
});

const ON_PATH = (tool) => spawnSync("sh", ["-c", `command -v ${tool}`]).status === 0;
const REAL_X = ON_PATH("xvfb-run") && ON_PATH("xcompmgr") && ON_PATH("python3");
const NEEDS_REAL_X = { skip: !REAL_X && "needs xvfb-run, xcompmgr and python3 (the Linux workflow installs them)" };
const SELECTION_OWNED = `import ctypes, sys, time
x = ctypes.CDLL("libX11.so.6")
x.XOpenDisplay.restype = ctypes.c_void_p
x.XOpenDisplay.argtypes = [ctypes.c_char_p]
x.XDefaultScreen.argtypes = [ctypes.c_void_p]
x.XInternAtom.restype = ctypes.c_ulong
x.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
x.XGetSelectionOwner.restype = ctypes.c_ulong
x.XGetSelectionOwner.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
display = x.XOpenDisplay(None)
if not display:
    sys.stderr.write("selection-owned: can't open the X display $DISPLAY names\\n")
    sys.exit(2)
name = ("_NET_WM_CM_S%d" % x.XDefaultScreen(display)).encode()
atom = x.XInternAtom(display, name, 0)
wait = sys.argv[1] if len(sys.argv) > 1 else ""
for attempt in range(200 if wait else 1):
    if bool(x.XGetSelectionOwner(display, atom)) == (wait != "unowned"):
        sys.exit(0)
    if wait:
        time.sleep(0.05)
sys.exit(1)
`;

function onRealX(t, script, screens = "-screen 0 640x480x24") {
  const dir = makeTempDir(t);
  const probe = join(dir, "selection-owned.py");
  writeFileSync(probe, SELECTION_OWNED);
  const run = spawnSync("xvfb-run", ["-a", "-s", screens, "sh", "-c", script, COMPOSITED_START, probe], {
    encoding: "utf8",
    timeout: 90000,
    env: { ...process.env, COMPOSITED_START_SECONDS: "20" },
  });
  return { status: run.status, output: `${run.stdout ?? ""}${run.stderr ?? ""}` };
}

test("on a real X server the wrapper probes the default screen's selection, :N.1 and :N.01 alike", NEEDS_REAL_X, (t) => {
  for (const screen of ["1", "01"]) {
    const run = onRealX(t, `DISPLAY="\${DISPLAY%.*}.${screen}" exec "$0" sh -c 'python3 -I "$1" && printf "owned %s" "$DISPLAY"' sh "$1"`, "-screen 0 640x480x24 -screen 1 640x480x24");
    assert.equal(run.status, 0, `${screen}: ${run.output}`);
    assert.match(run.output, new RegExp(`owned :\\d+\\.${screen}`));
  }
});

test("on a real X server a compositor already running is reused, and one that restarts mid-run fails the launch", NEEDS_REAL_X, (t) => {
  const external = (launcher) =>
    onRealX(
      t,
      `xcompmgr -n & C=$!; export C; python3 -I "$1" owned || { status=$?; kill "$C" 2>/dev/null; exit "$status"; }; "$0" sh -c '${launcher}' sh "$1"; status=$?; kill "$C" 2>/dev/null; exit "$status"`,
    );
  const steady = external('test -z "$(pgrep -P "$PPID" -x xcompmgr)" && python3 -I "$1"');
  assert.equal(steady.status, 0, steady.output);
  const restarted = external(
    'kill "$C"; python3 -I "$1" unowned || exit; (xcompmgr -n &); python3 -I "$1" owned || exit 3',
  );
  assert.equal(restarted.status, 71, restarted.output);
  assert.match(restarted.output, /went away while the command ran \(it exited 0\)/);
});

test("the selection probe names a missing display once and stops instead of retrying it", NEEDS_REAL_X, (t) => {
  const probe = join(makeTempDir(t), "selection-owned.py");
  writeFileSync(probe, SELECTION_OWNED);
  for (const wait of ["owned", "unowned", ""]) {
    const started = Date.now();
    const run = spawnSync("python3", ["-I", probe, ...(wait ? [wait] : [])], { encoding: "utf8", timeout: 20000, env: { ...process.env, DISPLAY: ":4093" } });
    assert.equal(run.status, 2, `${wait || "probe"}: ${run.signal ?? ""} ${run.stderr}`);
    assert.equal(run.stderr.match(/can't open the X display/g)?.length, 1, run.stderr);
    assert.ok(Date.now() - started < 5000, `${wait || "probe"} retried a display that isn't there`);
  }
});

test("every X11 helper checks that XOpenDisplay opened the display before using it", () => {
  const sources = [
    ["the selection probe", SELECTION_OWNED],
    ...readdirSync(new URL(".", import.meta.url), { withFileTypes: true })
      .filter((entry) => entry.isFile() && !entry.name.endsWith(".mjs"))
      .map((entry) => entry.name)
      .map((name) => [name, readFileSync(new URL(`./${name}`, import.meta.url), "utf8")])
      .filter(([, source]) => source.includes("XOpenDisplay(")),
  ];
  assert.ok(sources.length >= 4, sources.map(([name]) => name).join(", "));
  for (const [name, source] of sources) {
    const lines = source.split("\n");
    const calls = lines.filter((line) => line.includes("XOpenDisplay(")).length;
    const opens = lines.flatMap((line, index) => {
      const opened = line.match(/^\s*([\w.]+) = \w+\.XOpenDisplay\(/);
      return opened ? [[opened[1], index]] : [];
    });
    assert.ok(opens.length > 0, `${name} no longer opens a display; drop it from this check`);
    assert.equal(opens.length, calls, `${name} calls XOpenDisplay in a form this check can't follow; assign it to a handle on its own line`);
    for (const [handle, index] of opens) {
      const guard = lines[index + 1] ?? "";
      assert.match(guard, new RegExp(`^\\s*if not ${handle.replace(".", "\\.")}:`), `${name} uses ${handle} without checking XOpenDisplay returned one`);
      const depth = guard.match(/^\s*/)[0].length;
      const rest = lines.slice(index + 2).filter((line) => line.trim());
      const end = rest.findIndex((line) => line.match(/^\s*/)[0].length <= depth);
      const branch = end === -1 ? rest : rest.slice(0, end);
      assert.ok(branch.some((line) => /^\s*(raise\b|return\b|sys\.exit\()/.test(line)), `${name} goes on using ${handle} after XOpenDisplay failed; raise, return or exit in that branch`);
    }
  }
});

test("displayLaunch passes the debugging port to the first launch only, never to hand-offs", () => {
  const launch = displayLaunch({ xvfb: false, remoteDebuggingPort: 9333 }, "/opt/ardia/bin/ardia", { DISPLAY: ":5" });
  assert.ok(launch.args.includes("--remote-debugging-port=9333"));
  assert.ok(!launch.ardiaArgs.some((arg) => arg.startsWith("--remote-debugging-port")));
  const wayland = displayLaunch({ wayland: { name: "wayland-1", runtimeDir: "/run/w" }, remoteDebuggingPort: 9444 }, "/opt/ardia/bin/ardia", {});
  assert.deepEqual(wayland.args.at(-1), "--remote-debugging-port=9444");
  assert.ok(!displayLaunch({ xvfb: false }, "/opt/ardia/bin/ardia", {}).args.some((arg) => arg.startsWith("--remote-debugging-port")));
});

function x11Screen({ menu }) {
  const pixels = Buffer.alloc(OUTPUT.width * OUTPUT.height * 3, 30);
  const fill = (rect, colour) => {
    for (let y = rect.y; y < rect.y + rect.height; y += 1) for (let x = rect.x; x < rect.x + rect.width; x += 1) pixels.set(colour, (y * OUTPUT.width + x) * 3);
  };
  fill(PAGE_RECT, PAGE_COLOR);
  fill(FIELD_RECT, FIELD_COLOR);
  if (menu) fill({ x: PAGE_RECT.x - 24, y: PAGE_RECT.y + 160, width: 220, height: 300 }, [250, 250, 250]);
  return { ...OUTPUT, pixels };
}

function x11MenuRun(t, { pageClickClosesMenu, pageTakesClick = !pageClickClosesMenu }) {
  const outRoot = makeTempDir(t);
  const presses = [];
  let menu = false;
  const events = [{ type: "ready", width: String(PAGE_RECT.width), height: String(PAGE_RECT.height), scale: "1", seq: 0 }];
  const server = { events: (type) => events.filter((event) => event.type === type) };
  const click = (point, button) => {
    presses.push({ ...point, button });
    if (button === 3) menu = true;
    else {
      if (pageClickClosesMenu) menu = false;
      if (pageTakesClick) events.push({ type: "click", seq: events.length });
    }
  };
  const results = [];
  const run = verifyX11Menu({ display: { DISPLAY: ":99" }, server, outRoot, exited: () => null, results, tools: { capture: () => x11Screen({ menu }), click, stageTimeoutMs: 600, frameTimeoutMs: 600 } });
  return { run, results, presses, outRoot };
}

test("the X11 menu check right-clicks the sidebar and passes once a click on the page closes the menu", async (t) => {
  const { run, results, presses, outRoot } = x11MenuRun(t, { pageClickClosesMenu: true });
  await run;
  const { cursor } = menuBoxOverPage(PAGE_RECT, 1);
  assert.deepEqual(presses, [{ ...cursor, button: 3 }, { ...pagePressAway(PAGE_RECT), button: 1 }]);
  assert.ok(presses[1].x > FIELD_RECT.x + FIELD_RECT.width && presses[1].y > FIELD_RECT.y + FIELD_RECT.height, "the page click lands clear of the field and the menu");
  assert.match(results[0], /^PASS {2}menu: the sidebar's context menu draws over the page on X11/);
  assert.match(results[1], /^PASS {2}menu: a click on the page at \(990,775\) closed it .* without the page taking that click/);
  assert.ok(existsSync(join(outRoot, X11_MENU_SHOTS.open)) && existsSync(join(outRoot, X11_MENU_SHOTS.pageClick)));
  assert.equal(existsSync(join(outRoot, "x11-frame.ppm")), false, "the raw frame is cleaned up");
});

test("the X11 menu check fails when a click on the page leaves the sidebar's menu open (#7595)", async (t) => {
  const { run, results } = x11MenuRun(t, { pageClickClosesMenu: false });
  await assert.rejects(run, /menu: a click on the page at \(990,775\) left the sidebar's menu open: only 0\.0% of the box at \(248,276\) shows the page \(x11-menu-page-click\.png, #7595\)/);
  assert.equal(results.length, 1);
});

test("the X11 menu check fails when the click that closes the menu also reaches the page", async (t) => {
  const { run, results } = x11MenuRun(t, { pageClickClosesMenu: true, pageTakesClick: true });
  await assert.rejects(run, /menu: a click on the page at \(990,775\) closed the sidebar's menu, but the page took it too \(1 more page clicks\), so it would press whatever lay under the menu \(x11-menu-page-click\.png\)/);
  assert.equal(results.length, 1);
});

function x11CommandBarRun(t, { pageClickClosesBar, pageClicks = 1, chordReachesField = false }) {
  const outRoot = makeTempDir(t);
  const presses = [];
  const chords = [];
  const settings = [];
  let bar = false;
  const events = [];
  const server = { events: (type) => events.filter((event) => event.type === type) };
  const click = (point, button) => {
    presses.push({ ...point, button });
    if (pageClickClosesBar) bar = false;
    for (let i = 0; i < pageClicks; i += 1) events.push({ type: "click", seq: events.length });
  };
  const keys = (chord) => {
    chords.push(chord);
    bar = settings.some((values) => values.newTabOpens === "commandBar");
    if (chordReachesField) events.push({ type: "input", seq: events.length });
  };
  const setSettings = async (values) => {
    settings.push(values);
    return { ok: true };
  };
  const capture = () => {
    const screen = x11Screen({ menu: false });
    if (bar) {
      for (let y = PAGE_RECT.y + 40; y < PAGE_RECT.y + 140; y += 1) {
        for (let x = PAGE_RECT.x + 100; x < PAGE_RECT.x + 500; x += 1) screen.pixels.set([250, 250, 250], (y * OUTPUT.width + x) * 3);
      }
    }
    return screen;
  };
  const results = [];
  const run = verifyX11CommandBar({ display: { DISPLAY: ":99" }, server, outRoot, page: PAGE_RECT, scale: 1, results, setSettings, tools: { capture, click, keys, stageTimeoutMs: 600 } });
  return { run, results, presses, chords, settings, outRoot };
}

test("the X11 command bar check opens the bar with Ctrl+T and passes once a click on the page closes it", async (t) => {
  const { run, results, presses, chords, settings, outRoot } = x11CommandBarRun(t, { pageClickClosesBar: true });
  await run;
  assert.deepEqual(settings, [{ newTabOpens: "commandBar" }]);
  assert.deepEqual(chords, ["ctrl+t"]);
  assert.deepEqual(presses, [{ ...pagePressAway(PAGE_RECT), button: 1 }]);
  assert.match(results[0], /^PASS {2}command bar: Ctrl\+T over the page opened the command bar over it on X11, covering 40000 of the page's pixels/);
  assert.match(results[1], /^PASS {2}command bar: a click on the page at \(990,775\) closed it and the page shows whole again, and the page took that click once/);
  assert.ok(existsSync(join(outRoot, X11_COMMAND_BAR_SHOTS.open)) && existsSync(join(outRoot, X11_COMMAND_BAR_SHOTS.pageClick)));
  assert.equal(existsSync(join(outRoot, "x11-frame.ppm")), false, "the raw frame is cleaned up");
});

test("the X11 command bar check fails when a click on the page leaves the command bar open (#8942)", async (t) => {
  const { run, results } = x11CommandBarRun(t, { pageClickClosesBar: false });
  await assert.rejects(run, /command bar: a click on the page at \(990,775\) left the command bar open: 40000 of the page's pixels are still covered \(x11-command-bar-page-click\.png, #8942\)/);
  assert.equal(results.length, 1);
});

test("the X11 command bar check fails when the click reaches the page other than once or the chord reaches its field", async (t) => {
  const twice = x11CommandBarRun(t, { pageClickClosesBar: true, pageClicks: 2 });
  await assert.rejects(twice.run, /command bar: a click on the page at \(990,775\) closed the command bar but reached the page 2 times, not once/);
  const never = x11CommandBarRun(t, { pageClickClosesBar: true, pageClicks: 0 });
  await assert.rejects(never.run, /command bar: a click on the page at \(990,775\) closed the command bar but reached the page 0 times, not once/);
  const typed = x11CommandBarRun(t, { pageClickClosesBar: true, chordReachesField: true });
  await assert.rejects(typed.run, /command bar: Ctrl\+T and the click reached the page's field/);
});

test("displayLaunch loads the probe extension in the first launch only, with the switch Chromium needs for --load-extension", () => {
  const launch = displayLaunch({ xvfb: false, extensionDir: "/tmp/probe" }, "/opt/ardia/bin/ardia", {});
  assert.deepEqual(launch.args.slice(-2), ["--load-extension=/tmp/probe", LOAD_EXTENSION_SWITCH]);
  assert.ok(!launch.ardiaArgs.some((arg) => arg.startsWith("--load-extension")), "hand-off launches never reload it");
});

function extensionRun(t, behaviour = {}, { names = [PROBE_NAME], status = { started: true, windows: 1 }, crashAfterMs = null, settleMs = 20, stageTimeoutMs = 1_000 } = {}) {
  const outRoot = makeTempDir(t);
  let now = 0;
  const clock = () => now;
  const wait = async (ms) => {
    now += ms;
    await new Promise((done) => setImmediate(done));
  };
  let state = {};
  const presses = [];
  const settings = [];
  let pageClicks = 0;
  const click = (point) => {
    presses.push(point);
    const pressed = extensionPress(state, point, clock(), EXTENSION_UI, behaviour);
    state = pressed.state;
    pageClicks += Number(pressed.page);
  };
  const capture = (name) => {
    const screen = x11Screen({ menu: false });
    extensionDraw(state, (box, colour) => {
      for (let y = box.y; y < box.y + box.height; y += 1) for (let x = box.x; x < box.x + box.width; x += 1) screen.pixels.set(colour, (y * OUTPUT.width + x) * 3);
    }, clock(), EXTENSION_UI, behaviour);
    writeFileSync(join(outRoot, name), "");
    return screen;
  };
  const control = async (method) => (method === "status" ? status : names.map((name) => ({ name })));
  const results = [];
  const run = verifyExtensionPopup({
    viewport: () => ({ width: PAGE_RECT.width, height: PAGE_RECT.height, scale: 1 }), capture, click, control, setSettings: async (values) => settings.push(values),
    pageClicks: () => pageClicks, exited: () => (crashAfterMs !== null && state.closedAt !== null && state.closedAt !== undefined && clock() - state.closedAt >= crashAfterMs ? { code: null, signal: "SIGSEGV" } : null), results, where: "on X11", prefix: "x11", tools: { stageTimeoutMs, settleMs, clock, wait },
  });
  return { run, results, presses, settings, outRoot };
}

const middle = (box) => ({ x: box.x + box.width / 2, y: box.y + box.height / 2 });

test("the extension check opens the probe from the page menu, waits for its popup to load, clicks inside it and lets it close itself", async (t) => {
  const { run, results, presses, settings, outRoot } = extensionRun(t, { loadMs: 600 });
  await run;
  assert.deepEqual(presses, [siteControlsPoint(PAGE_RECT, 1), middle(EXTENSION_UI.icon), middle(EXTENSION_UI.popup), middle(EXTENSION_UI.popup)]);
  assert.deepEqual(settings, [EXTENSION_SETTINGS]);
  assert.deepEqual(results, [
    "PASS  extension: a click on Site Controls at (1217,79) opened the page menu on X11, listing the probe at (1000,300) (x11-extension-menu.png)",
    "PASS  extension: clicking it opened its popup on X11, the 320x240 at (900,110) it draws once loaded, over the page (x11-extension-popup.png)",
    "PASS  extension: a click inside the popup reached it, a second one closed it with window.close(), no click reached the page and Ardia keeps running (x11-extension-popup-click.png, x11-extension-popup-closed.png)",
  ]);
  assert.ok(["page", "menu", "popup", "popup-click", "popup-closed"].every((name) => existsSync(join(outRoot, `x11-extension-${name}.png`))));
});

test("the extension check fails when clicking the extension in the page menu opens no popup (#8400)", async (t) => {
  const { run, results } = extensionRun(t, { opensPopup: false });
  await assert.rejects(run, /extension: clicking the probe at \(1008,308\) in the page menu opened no popup on X11: none of the popup's rgb\(0, 255, 255\) is on screen \(x11-extension-popup\.png, #8400\)/);
  assert.equal(results.length, 1);
});

test("the extension check names the step that goes wrong", async (t) => {
  const cases = [
    [{}, { names: ["uBlock Origin"] }, /not among the extensions Ardia lists \(uBlock Origin\)/],
    [{ menuOpens: false }, {}, /a click on Site Controls at \(1217,79\) showed no page menu listing the probe: 0 pixels of the probe's rgb\(0, 255, 0\) icon are on screen/],
    [{ loadMs: 60_000 }, {}, /opened no popup on X11: none of the popup's rgb\(0, 255, 255\) is on screen/],
    [{ cardSize: { width: 160, height: 120 } }, {}, /opened no popup on X11: the popup's rgb\(0, 255, 255\) spans 160x120 at \(900,110\), not the 320x240 it draws once loaded/],
    [{ outsidePage: true }, {}, /the popup's 320x240 at \(20,110\) lies outside the page's 1000x900 at \(240,100\), not in a popover over it/],
    [{ takesClicks: false }, {}, /a click inside the popup at \(1060,230\) never reached it: none of the popup's rgb\(255, 128, 0\) is on screen/],
    [{ closesItself: false }, {}, /a second click in the popup asked it to window\.close\(\), but 76800 pixels of the popup are on screen/],
    [{}, { crashAfterMs: 0 }, /Ardia exited \(code=null, signal=SIGSEGV\) while waiting for the popup to close itself/],
    [{}, { crashAfterMs: 150, settleMs: 400 }, /Ardia exited \(code=null, signal=SIGSEGV\) after the popup closed itself/],
    [{}, { status: { started: false, windows: 0 } }, /after the popup closed itself, status reported no started window/],
    [{ clicksReachPage: true }, {}, /clicks on Site Controls, the probe and its popup reached the page \(2 more page clicks\)/],
  ];
  await Promise.all(cases.map(([behaviour, options, pattern]) => assert.rejects(extensionRun(t, behaviour, options).run, pattern)));
});

test("runSmoke retries hello and status when Ardia transiently times out during cold startup", async (t) => {
  assert.equal(isTransientStartupTimeout({ code: "failed", message: "control method hello failed: failed - Ardia didn't answer in time; the request may still run." }), true);
  assert.equal(isTransientStartupTimeout({ code: "unsupported_protocol", message: "unsupported" }), false);
  assert.equal(isTransientStartupTimeout({ code: "failed", message: "Control is off." }), false);
  const dir = makeTempDir(t);
  const app = join(dir, "app");
  const runtime = join(app, "lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  const chrome = join(runtime, "chrome");
  writeFileSync(chrome, fakeApp(0, { timeoutHello: 1, timeoutStatus: 1 }));
  chmodSync(chrome, 0o755);
  const out = join(dir, "out");
  const report = await runSmoke({ app, out, expectedVersion: "0.2.50-nightly.9", timeoutSeconds: 10, requireUbo: false, layoutOnly: false, xvfb: false, features: false, menu: false, sampleScreen: paintedScreen });
  assert.equal(report.ok, true);
  assert.match(report.results.join("\n"), /PASS {2}hello -> Ardia 0\.2\.50-nightly\.9/);
  assert.match(report.results.join("\n"), /PASS {2}status -> started=true/);
});
