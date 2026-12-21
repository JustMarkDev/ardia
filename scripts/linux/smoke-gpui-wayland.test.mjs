import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, readFileSync, realpathSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { join } from "node:path";
import vm from "node:vm";
import { inflateSync } from "node:zlib";
import { EXTENSION_SETTINGS, LOAD_EXTENSION_SWITCH, siteControlsPoint, FIELD_BOX, FULL_SCREEN_KEYS, GRAIN_MIN_TEXTURE, NEW_TAB_KEYS, PAGE_COLOR, FIELD_COLOR, SMOKE_PAGE, TYPED_TEXT, VIRTUAL_POINTER_MANAGER, captureBacktrace, checkWaylandMappings, displayLaunch, encodePng, findPage, grainLook, pageBackAt, holdVirtualPointer, menuBoxOverPage, pageShare, ESCAPE_KEYS, latestViewport, fillsOutput, libwaylandPaths, parseArgs, sameViewport, parsePpm, runSmoke, sidebarGrainBox, startSway, swayConfig, swayEnv, swayViewState, fullScreenTrail, texture } from "./smoke-gpui.mjs";
import { describe, test } from "node:test";
import { EXTENSION_UI, makeTempDir, alive, OUTPUT, PAGE_RECT, FIELD_RECT, script, fakeSway, fakeSwaymsg, fakeWtype, fakeGrim, waylandApp, waylandOptions, withEnv, failingWaylandSmoke, deafChromeOptions } from "./smoke-gpui-fixtures.mjs";

test("parseArgs takes --wayland", () => {
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out"]).wayland, false);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--wayland"]).wayland, true);
});

test("on X11 the launch pins the X11 platform and hides any Wayland session, including an inherited WAYLAND_SOCKET", () => {
  const launch = displayLaunch({ xvfb: true, noSandbox: true }, "/opt/ardia/bin/ardia", { WAYLAND_DISPLAY: "wayland-0", WAYLAND_SOCKET: "5", DISPLAY: ":5", KEEP: "1" });
  assert.equal(launch.command, "xvfb-run");
  assert.deepEqual(launch.args, ["-a", "-s", "-screen 0 1280x1024x24", "/opt/ardia/bin/ardia", "--no-onboarding", "--ozone-platform=x11", "--no-sandbox"]);
  assert.equal(launch.env.WAYLAND_DISPLAY, undefined);
  assert.equal("WAYLAND_SOCKET" in launch.env, false);
  assert.equal(launch.env.XDG_SESSION_TYPE, "x11");
  assert.equal(launch.env.DISPLAY, ":5");
  assert.equal(launch.env.KEEP, "1");
  assert.equal(launch.xvfb, true);
});

test("on Wayland the launch has no X display or inherited WAYLAND_SOCKET and leaves the platform to the launcher", () => {
  const launch = displayLaunch({ xvfb: true, wayland: { name: "wayland-1", runtimeDir: "/run/w" } }, "/opt/ardia/bin/ardia", { DISPLAY: ":5", WAYLAND_SOCKET: "3", ARDIA_OZONE_PLATFORM: "x11" });
  assert.equal(launch.command, "/opt/ardia/bin/ardia");
  assert.deepEqual(launch.args, ["--no-onboarding"]);
  assert.equal(launch.env.WAYLAND_DISPLAY, "wayland-1");
  assert.equal(launch.env.XDG_RUNTIME_DIR, "/run/w");
  assert.equal(launch.env.XDG_SESSION_TYPE, "wayland");
  assert.equal("DISPLAY" in launch.env, false);
  assert.equal("WAYLAND_SOCKET" in launch.env, false);
  assert.equal("ARDIA_OZONE_PLATFORM" in launch.env, false);
  assert.equal(launch.xvfb, false);
});

test("sway runs headless on pixman with a 1280x1024 output, no Xwayland and no inherited display", () => {
  assert.match(swayConfig(), /^output \* mode 1280x1024 position 0 0 scale 1$/m);
  assert.match(swayConfig(), /^xwayland disable$/m);
  const env = swayEnv("/run/s", { DISPLAY: ":1", WAYLAND_DISPLAY: "wayland-0", WAYLAND_SOCKET: "4", SWAYSOCK: "/x", WLR_HEADLESS_OUTPUTS: "2", KEEP: "1" });
  assert.deepEqual([env.WLR_BACKENDS, env.WLR_HEADLESS_OUTPUTS, env.WLR_LIBINPUT_NO_DEVICES, env.WLR_RENDERER, env.XDG_RUNTIME_DIR, env.KEEP], ["headless", "1", "1", "pixman", "/run/s", "1"]);
  for (const name of ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SWAYSOCK"]) assert.equal(name in env, false, name);
});

test("sway starts in a private runtime folder, proves its output size over IPC and stops with its process group", async (t) => {
  const stops = [];
  const dir = makeTempDir(t, () => Promise.allSettled(stops.map((stop) => stop())));
  const runtime = join(dir, "run");
  const sway = await startSway(runtime, { command: fakeSway(dir), swaymsg: fakeSwaymsg(dir) });
  stops.push(sway.stop);
  assert.equal(sway.name, "wayland-1");
  assert.match(sway.ipc, /sway-ipc\.\d+\.\d+\.sock$/);
  assert.deepEqual(sway.output, { name: "HEADLESS-1", x: 0, y: 0, width: 1280, height: 1024, scale: 1 });
  assert.equal(statSync(runtime).mode & 0o777, 0o700);
  const seen = JSON.parse(readFileSync(join(dir, "sway.json"), "utf8"));
  assert.deepEqual(seen.args, ["-c", join(runtime, "sway.config")]);
  assert.equal(seen.env.WLR_BACKENDS, "headless");
  assert.equal(seen.env.WLR_HEADLESS_OUTPUTS, "1");
  assert.equal(seen.env.XDG_RUNTIME_DIR, runtime);
  const pid = Number(/sway-ipc\.\d+\.(\d+)\.sock$/.exec(sway.ipc)[1]);
  assert.equal(alive(pid), true);
  await sway.stop();
  await sway.stop();
  assert.equal(alive(pid), false);
});

test("a sway that exits, never serves its display, or shows the wrong output size fails with what it said", async (t) => {
  const dir = makeTempDir(t);
  const swaymsg = fakeSwaymsg(dir);
  const exits = script(join(dir, "sway-exits"), 'console.error("[backend/backend.c] Failed to create backend");\nprocess.exit(4);\n');
  await assert.rejects(startSway(join(dir, "a"), { command: exits, swaymsg }), /sway exited before serving a Wayland display \(code=4, signal=null\): \[backend\/backend\.c\] Failed to create backend/);
  const silent = script(join(dir, "sway-silent"), "setInterval(() => {}, 60000);\n");
  await assert.rejects(startSway(join(dir, "b"), { command: silent, swaymsg, timeoutMs: 300 }), /sway did not serve a 1280x1024 Wayland output within 300 ms \(no output yet\)/);
  await assert.rejects(startSway(join(dir, "c"), { command: join(dir, "missing-sway"), swaymsg }), /sway exited before serving a Wayland display \(spawn .*ENOENT/);
  const wide = join(dir, "wide");
  mkdirSync(wide);
  await assert.rejects(startSway(join(dir, "d"), { command: fakeSway(dir), swaymsg: fakeSwaymsg(wide, { output: { width: 1920, height: 1080 } }), timeoutMs: 1_000 }), /sway did not serve a 1280x1024 Wayland output within 1000 ms \(1920x1080\)/);
});

test("startSway hands over its stop handle as soon as sway starts, before it serves a display", async (t) => {
  let handle = null;
  const dir = makeTempDir(t, () => handle?.stop());
  const silent = script(join(dir, "sway-silent"), 'console.log("sway starting");\nsetInterval(() => {}, 60000);\n');
  const starting = startSway(join(dir, "run"), { command: silent, swaymsg: fakeSwaymsg(dir), timeoutMs: 30_000, onSpawn: (spawned) => { handle = spawned; } });
  const settled = starting.catch((error) => error);
  assert.ok(handle, "startSway did not hand over its stop handle when it spawned sway");
  const until = Date.now() + 10_000;
  while (!handle.log().includes("sway starting") && Date.now() < until) await new Promise((settle) => setTimeout(settle, 50));
  assert.match(handle.log(), /sway starting/);
  await handle.stop();
  assert.match((await settled).message, /sway exited before serving a Wayland display \(code=null, signal=SIGTERM\)/);
});

test("captureBacktrace hands over the process family it watches so an interrupted smoke can stop the debugger", async (t) => {
  const dir = makeTempDir(t);
  const launcher = join(dir, "chrome");
  writeFileSync(launcher, "#!/bin/sh\n");
  const quickGdb = join(dir, "gdb");
  writeFileSync(quickGdb, "#!/bin/sh\necho '#0  0x1 in crash ()'\n", "utf8");
  chmodSync(quickGdb, 0o755);
  let watched = null;
  await captureBacktrace({ launcher, args: [], env: process.env, cwd: dir, xvfb: false }, quickGdb, dir, 60_000, null, (family) => { watched = family; });
  assert.equal(typeof watched?.stop, "function");
});

test("the seat gets a virtual pointer from zwlr_virtual_pointer_manager_v1 for as long as it is held", async (t) => {
  const stops = [];
  const dir = makeTempDir(t, () => Promise.allSettled(stops.map((stop) => stop())));
  const sway = await startSway(join(dir, "run"), { command: fakeSway(dir), swaymsg: fakeSwaymsg(dir) });
  stops.push(sway.stop);
  const pointer = await holdVirtualPointer(sway);
  assert.deepEqual(readFileSync(join(dir, "wayland.log"), "utf8").trim().split("\n"), ["bind wl_seat v1", `bind ${VIRTUAL_POINTER_MANAGER} v1`, "create_virtual_pointer seat=wl_seat"]);
  pointer.close();
  const destroyed = Date.now() + 5_000;
  while (!readFileSync(join(dir, "wayland.log"), "utf8").includes("destroy") && Date.now() < destroyed) await new Promise((done) => setTimeout(done, 20));
  assert.match(readFileSync(join(dir, "wayland.log"), "utf8"), /destroy virtual pointer/);

  const bare = join(dir, "bare");
  mkdirSync(bare);
  const plain = await startSway(join(dir, "run2"), { command: fakeSway(bare, { globals: ["wl_seat"] }), swaymsg: fakeSwaymsg(bare) });
  stops.push(plain.stop);
  await assert.rejects(holdVirtualPointer(plain), /could not give the seat a pointer: the compositor offers no zwlr_virtual_pointer_manager_v1/);
});

function frame(paint) {
  const pixels = Buffer.alloc(OUTPUT.width * OUTPUT.height * 3, 30);
  const fill = (rect, colour) => {
    for (let y = rect.y; y < rect.y + rect.height; y += 1) for (let x = rect.x; x < rect.x + rect.width; x += 1) pixels.set(colour, (y * OUTPUT.width + x) * 3);
  };
  paint(fill);
  return { ...OUTPUT, pixels };
}

test("the frame check finds the page's colour filling its viewport and its field where the page put it", () => {
  const viewport = { width: PAGE_RECT.width, height: PAGE_RECT.height, scale: 1 };
  const good = findPage(frame((fill) => {
    fill(PAGE_RECT, PAGE_COLOR);
    fill(FIELD_RECT, FIELD_COLOR);
  }), viewport);
  assert.equal(good.ok, true, good.why);
  assert.deepEqual([good.page.x, good.page.y, good.page.width, good.page.height], [PAGE_RECT.x, PAGE_RECT.y, PAGE_RECT.width, PAGE_RECT.height]);
  assert.deepEqual([good.field.x, good.field.y], [FIELD_RECT.x, FIELD_RECT.y]);
  assert.match(findPage(frame(() => {}), viewport).why, /shows none of the page's colour, so the page frame is blank/);
  assert.match(findPage(frame((fill) => fill({ ...PAGE_RECT, width: 500 }, PAGE_COLOR)), viewport).why, /spans 500x900 at \(240,100\), not the 1000x900 viewport/);
  const holed = findPage(frame((fill) => {
    fill(PAGE_RECT, PAGE_COLOR);
    fill(FIELD_RECT, FIELD_COLOR);
    fill({ x: 600, y: 400, width: 300, height: 300 }, [0, 0, 0]);
  }), viewport);
  assert.match(holed.why, /covers only 90\.0% of its 1000x900 viewport/);
  const moved = findPage(frame((fill) => {
    fill(PAGE_RECT, PAGE_COLOR);
    fill({ ...FIELD_RECT, x: FIELD_RECT.x + 20 }, FIELD_COLOR);
  }), viewport);
  assert.match(moved.why, /the page's field is 400x80 at \(300,140\), not 400x80 at \(280,140\)/);
  const scaled = findPage(frame((fill) => {
    fill({ x: 0, y: 0, width: 1200, height: 1000 }, PAGE_COLOR);
    fill({ x: 80, y: 80, width: 800, height: 160 }, FIELD_COLOR);
  }), { width: 600, height: 500, scale: 2 });
  assert.equal(scaled.ok, true, scaled.why);
});

test("the menu stage aims beside the page and measures how much of a box over the page a menu hides", () => {
  const { cursor, box } = menuBoxOverPage(PAGE_RECT, 1);
  assert.ok(cursor.x < PAGE_RECT.x, "the right-click lands on the sidebar, not the page");
  assert.ok(box.x >= PAGE_RECT.x && box.x + box.width <= PAGE_RECT.x + PAGE_RECT.width && box.y >= PAGE_RECT.y);
  const scaled = menuBoxOverPage(PAGE_RECT, 1.5);
  assert.deepEqual([scaled.box.width, scaled.box.height], [90, 150]);
  const page = frame((fill) => fill(PAGE_RECT, PAGE_COLOR));
  assert.equal(pageShare(page, box), 1);
  const menu = frame((fill) => {
    fill(PAGE_RECT, PAGE_COLOR);
    fill({ x: cursor.x, y: cursor.y, width: 220, height: 300 }, [250, 250, 250]);
  });
  assert.equal(pageShare(menu, box), 0);
  const clipped = frame((fill) => {
    fill(PAGE_RECT, PAGE_COLOR);
    fill({ x: cursor.x, y: cursor.y, width: PAGE_RECT.x - cursor.x, height: 300 }, [250, 250, 250]);
  });
  assert.equal(pageShare(clipped, box), 1, "a menu cut off at the page's edge hides none of it");
});

test("the smoke page paints the colours and field the frame check looks for", () => {
  assert.match(SMOKE_PAGE, /<title>Ardia GPUI Smoke<\/title>/);
  assert.match(SMOKE_PAGE, /background: rgb\(255, 0, 255\)/);
  assert.match(SMOKE_PAGE, new RegExp(`left: ${FIELD_BOX.x}px; top: ${FIELD_BOX.y}px; width: ${FIELD_BOX.width}px; height: ${FIELD_BOX.height}px`));
  for (const type of ["click", "input", "ready", "fullscreen"]) assert.ok(SMOKE_PAGE.includes(`type: "${type}"`), type);
});

function runSmokePageScript() {
  const script = SMOKE_PAGE.slice(SMOKE_PAGE.indexOf("<script>") + "<script>".length, SMOKE_PAGE.indexOf("</script>"));
  const listeners = {};
  const frames = [];
  const reports = [];
  const window = {
    innerWidth: 1280,
    innerHeight: 799,
    devicePixelRatio: 1,
    URLSearchParams,
    performance: { now: () => 1234.4 },
    document: { getElementById: () => ({ addEventListener() {} }), addEventListener() {} },
    addEventListener: (type, listener) => (listeners[type] ??= []).push(listener),
    requestAnimationFrame: (callback) => frames.push(callback),
    fetch: (url) => {
      reports.push(Object.fromEntries(new URL(url, "http://127.0.0.1").searchParams));
      return Promise.resolve();
    },
  };
  vm.runInNewContext(script, window);
  const dispatch = (type) => (listeners[type] ?? []).forEach((listener) => listener());
  const paint = () => frames.splice(0).forEach((callback) => callback());
  return { window, dispatch, paint, layouts: () => reports.filter((report) => report.type === "ready") };
}

function runSmokePageFullScreen(answer) {
  const script = SMOKE_PAGE.slice(SMOKE_PAGE.indexOf("<script>") + "<script>".length, SMOKE_PAGE.indexOf("</script>"));
  const fieldListeners = {};
  const documentListeners = {};
  const reports = [];
  const asked = [];
  const document = {
    fullscreenElement: null,
    hasFocus: () => true,
    documentElement: { requestFullscreen: () => (asked.push("html"), answer(document)) },
    getElementById: () => ({ addEventListener: (type, listener) => (fieldListeners[type] ??= []).push(listener) }),
    addEventListener: (type, listener) => (documentListeners[type] ??= []).push(listener),
  };
  vm.runInNewContext(script, {
    innerWidth: 1280,
    innerHeight: 799,
    devicePixelRatio: 1,
    URLSearchParams,
    performance: { now: () => 1234.4 },
    document,
    navigator: { userActivation: { isActive: false } },
    addEventListener() {},
    requestAnimationFrame() {},
    fetch: (url) => {
      reports.push(Object.fromEntries(new URL(url, "http://127.0.0.1").searchParams));
      return Promise.resolve();
    },
  });
  const key = (name) => (fieldListeners.keydown ?? []).forEach((listener) => listener({ key: name }));
  const change = () => (documentListeners.fullscreenchange ?? []).forEach((listener) => listener());
  return { key, change, document, asked, fullScreens: () => reports.filter((report) => report.type === "fullscreen") };
}

test("Enter in the smoke page's field asks for full screen and the page reports each change", () => {
  const page = runSmokePageFullScreen(() => Promise.resolve());
  page.key("a");
  assert.deepEqual(page.asked, []);
  page.key("Enter");
  assert.deepEqual(page.asked, ["html"]);
  page.document.fullscreenElement = {};
  page.change();
  page.document.fullscreenElement = null;
  page.change();
  assert.deepEqual(page.fullScreens().map(({ on, t }) => [on, t]), [["true", "1234"], ["false", "1234"]]);
  assert.deepEqual(FULL_SCREEN_KEYS, ["-k", "Return", "-"]);
});

test("a refused full screen reaches the smoke as a refusal with its reason", async () => {
  const page = runSmokePageFullScreen(() => Promise.reject(Object.assign(new Error("not granted"), { name: "TypeError" })));
  page.key("Enter");
  await new Promise((done) => setImmediate(done));
  assert.deepEqual(page.fullScreens().map(({ on, reason, active, focused }) => [on, reason, active, focused]), [["refused", "TypeError", "false", "true"]]);
});

test("a full-screen page fills the output only at the output's size", () => {
  const output = { width: 1280, height: 1024 };
  assert.equal(fillsOutput({ width: 1280, height: 1024, scale: 1 }, output), true);
  assert.equal(fillsOutput({ width: 1081, height: 965, scale: 1 }, output), false);
  assert.equal(fillsOutput({ width: 1280, height: 965, scale: 1 }, output), false);
  assert.equal(fillsOutput(null, output), false);
  assert.equal(fillsOutput({ width: 1280, height: 1024, scale: 1 }, undefined), false);
  assert.equal(sameViewport({ width: 1081, height: 965, scale: 1 }, { width: 1081, height: 965, scale: 1 }), true);
  assert.equal(sameViewport({ width: 1280, height: 1024, scale: 1 }, { width: 1081, height: 965, scale: 1 }), false);
  assert.equal(sameViewport(null, { width: 1081, height: 965, scale: 1 }), false);
});

test("the smoke page reports its viewport again after the compositor resizes it, never before it loads", () => {
  const page = runSmokePageScript();
  page.dispatch("resize");
  page.paint();
  assert.deepEqual(page.layouts(), []);

  page.dispatch("load");
  page.paint();
  assert.deepEqual(page.layouts(), []);
  page.paint();
  assert.deepEqual(page.layouts().map(({ width, height, scale }) => [width, height, scale]), [["1280", "799", "1"]]);

  Object.assign(page.window, { innerWidth: 1081, innerHeight: 964 });
  page.dispatch("resize");
  page.paint();
  const layouts = page.layouts();
  assert.deepEqual(layouts.map(({ width, height }) => [width, height]), [["1280", "799"], ["1081", "964"]]);
  assert.ok(Number(layouts[1].seq) > Number(layouts[0].seq));
  assert.deepEqual(latestViewport(layouts), { width: 1081, height: 964, scale: 1 });
});

test("the frame check measures against the page's latest reported viewport", () => {
  assert.deepEqual(latestViewport([{ width: "1280", height: "799", scale: "1" }]), { width: 1280, height: 799, scale: 1 });
  assert.deepEqual(latestViewport([{ width: "1280", height: "799", scale: "1" }, { width: "1081", height: "964", scale: "2" }]), { width: 1081, height: 964, scale: 2 });
  assert.deepEqual(latestViewport([{ width: "800", height: "600", scale: "" }]), { width: 800, height: 600, scale: 1 });
});

test("the frame check ignores reports with missing, non-numeric or non-positive sizes and keeps the last valid viewport", () => {
  assert.equal(latestViewport([]), null);
  const broken = [{}, { width: "abc", height: "600", scale: "1" }, { width: "0", height: "600", scale: "1" }, { width: "800", height: "-1", scale: "1" }, { width: "Infinity", height: "600", scale: "1" }, { width: "800", height: "", scale: "1" }];
  assert.equal(latestViewport(broken), null);
  const valid = { width: "1081", height: "964", scale: "2" };
  assert.deepEqual(latestViewport([valid, ...broken]), { width: 1081, height: 964, scale: 2 });
  assert.deepEqual(latestViewport([...broken, valid]), { width: 1081, height: 964, scale: 2 });
  for (const scale of [undefined, "", "abc", "0", "-2", "Infinity"]) assert.deepEqual(latestViewport([{ width: "800", height: "600", scale }]), { width: 800, height: 600, scale: 1 }, String(scale));
});

test("grim's PPM is read and the saved PNG holds the same pixels", () => {
  const pixels = Buffer.from([255, 0, 255, 0, 0, 0, 1, 2, 3, 255, 255, 0]);
  const image = parsePpm(Buffer.concat([Buffer.from("P6\n# grim\n2 2\n255\n"), pixels]));
  assert.deepEqual([image.width, image.height], [2, 2]);
  assert.deepEqual([...image.pixels], [...pixels]);
  assert.throws(() => parsePpm(Buffer.from("P3\n2 2\n255\n")), /not an 8-bit binary PPM/);
  assert.throws(() => parsePpm(Buffer.concat([Buffer.from("P6\n2 2\n255\n"), pixels.subarray(0, 6)])), /holds 6 bytes of pixels, not 12/);
  const png = encodePng(image);
  assert.deepEqual([...png.subarray(0, 8)], [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const idatAt = png.indexOf("IDAT");
  const raw = inflateSync(png.subarray(idatAt + 4, idatAt + 4 + png.readUInt32BE(idatAt - 4)));
  assert.deepEqual([...raw], [0, ...pixels.subarray(0, 6), 0, ...pixels.subarray(6)]);
  assert.equal(png.readUInt32BE(png.length - 4), 0xae426082);
});

function procEntry(root, pid, { exe, args, maps }) {
  mkdirSync(join(root, String(pid)), { recursive: true });
  if (exe) symlinkSync(exe, join(root, String(pid), "exe"));
  writeFileSync(join(root, String(pid), "cmdline"), args.join("\0") + "\0");
  writeFileSync(join(root, String(pid), "maps"), maps.map((path, index) => `7f${index}000000000-7f${index}000001000 r-xp 00000000 08:01 ${100 + index} ${path}`).join("\n") + "\n");
}

test("/proc maps prove the browser process loaded only the packaged libwayland-client", (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "chrome"), "bin");
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const chrome = realpathSync(join(runtime, "chrome"));
  const packaged = realpathSync(join(runtime, "libwayland-client.so.0"));
  const system = "/usr/lib/x86_64-linux-gnu/libwayland-client.so.0.22.0";
  assert.deepEqual(libwaylandPaths(`1-2 r-xp 0 08:01 3 ${packaged}\n1-2 r--p 0 08:01 3 ${packaged}\n1-2 r-xp 0 08:01 4 ${system} (deleted)\n1-2 rw-p 0 00:00 0 [heap]\n`), [packaged, system]);
  const proc = (name, entries) => {
    const root = join(dir, name);
    for (const [pid, entry] of Object.entries(entries)) procEntry(root, pid, entry);
    return root;
  };
  const healthy = proc("healthy", {
    10: { exe: chrome, args: [chrome, "--no-onboarding"], maps: [packaged, "/usr/lib/libc.so.6"] },
    11: { exe: chrome, args: [`${chrome} --type=renderer --lang=en-US`], maps: [packaged] },
    12: { exe: "/usr/bin/true", args: ["xdg-open"], maps: [system] },
    13: { exe: chrome, args: [chrome, "--type=zygote"], maps: [] },
  });
  const { browser, mapping } = checkWaylandMappings({ pids: [10, 11, 12, 13, 99], procRoot: healthy, chrome: join(runtime, "chrome"), library: join(runtime, "libwayland-client.so.0") });
  assert.equal(browser.pid, 10);
  assert.deepEqual(mapping.map((row) => row.pid), [10, 11, 12]);
  const check = (root, pids = [10, 11]) => () => checkWaylandMappings({ pids, procRoot: root, chrome: join(runtime, "chrome"), library: join(runtime, "libwayland-client.so.0") });
  const saying = (text) => (error) => error instanceof Error && error.message.includes(text);
  assert.throws(check(proc("two", { 10: { exe: chrome, args: [chrome], maps: [packaged, system] } }), [10]), saying(`browser process 10 maps ${packaged}, ${system}, not only the packaged`));
  assert.throws(check(proc("system", { 10: { exe: chrome, args: [chrome], maps: [system] } }), [10]), /browser process 10 maps .*libwayland-client\.so\.0\.22\.0, not only the packaged/);
  assert.throws(check(proc("none", { 10: { exe: chrome, args: [chrome], maps: [] } }), [10]), /browser process 10 maps no libwayland-client/);
  assert.throws(check(proc("renderers", { 11: { exe: chrome, args: [chrome, "--type=renderer"], maps: [packaged] } }), [11]), /shows 0 browser processes/);
  assert.throws(check(proc("stray", { 10: { exe: chrome, args: [chrome], maps: [packaged] }, 11: { exe: chrome, args: [chrome, "--type=gpu-process"], maps: [system] } })), /chrome process 11 maps .*0\.22\.0, not only the packaged/);
});

test("/proc maps match a packaged path with non-ASCII characters", (t) => {
  const dir = makeTempDir(t);
  const runtime = join(dir, "Ardia Bücher [ß]/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "chrome"), "bin");
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const chrome = realpathSync(join(runtime, "chrome"));
  const packaged = realpathSync(join(runtime, "libwayland-client.so.0"));
  const root = join(dir, "proc");
  procEntry(root, 10, { exe: chrome, args: [chrome], maps: [packaged] });
  const { browser } = checkWaylandMappings({ pids: [10], procRoot: root, chrome: join(runtime, "chrome"), library: join(runtime, "libwayland-client.so.0") });
  assert.deepEqual(browser.mapped, [packaged]);
});

test("the Wayland smoke runs Ardia on sway with no X display, sees its page drawn, clicks and types into it, and checks which libwayland it loaded", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot);
  const options = waylandOptions(dir, out, procRoot, { stageTimeoutMs: null });
  assert.equal("stageTimeoutMs" in options, false, "this run keeps the smoke's own stage deadlines");

  await assert.rejects(runSmoke(options), /has no libwayland-client\.so\.0, so this engine can't run pages natively on Wayland/);

  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  withEnv(t, { DISPLAY: ":99", WAYLAND_DISPLAY: "wayland-9", WAYLAND_SOCKET: "7" });
  const res = await runSmoke(options);
  assert.equal(res.ok, true, res.results.join("\n"));
  const seen = JSON.parse(readFileSync(join(runtime, "chrome.env"), "utf8"));
  assert.equal(seen.wayland, "wayland-1");
  assert.equal(seen.socket, null);
  assert.equal(seen.display, null);
  assert.equal(seen.session, "wayland");
  const probe = seen.args.find((arg) => arg.startsWith("--load-extension="))?.slice("--load-extension=".length);
  assert.match(probe ?? "", /ardia-smoke-probe-/);
  assert.deepEqual(seen.args, ["--no-onboarding", `--load-extension=${probe}`, LOAD_EXTENSION_SWITCH]);
  assert.equal(existsSync(probe), false, "the probe extension's folder is removed after the smoke");
  const sway = JSON.parse(readFileSync(join(dir, "sway.json"), "utf8"));
  assert.deepEqual([sway.env.DISPLAY, sway.env.WAYLAND_DISPLAY, sway.env.WAYLAND_SOCKET], [null, null, null]);
  assert.equal(sway.env.XDG_RUNTIME_DIR, seen.runtime);
  assert.match(sway.config, /output \* mode 1280x1024/);
  const centre = [FIELD_RECT.x + FIELD_RECT.width / 2, FIELD_RECT.y + FIELD_RECT.height / 2].map(String);
  const swaymsg = readFileSync(join(dir, "swaymsg.log"), "utf8").trim().split("\n").map((line) => JSON.parse(line));
  const menuAt = [PAGE_RECT.x - 24, PAGE_RECT.y + 160].map(String);
  const click = ({ x, y }) => [["seat", "-", "cursor", "set", String(x), String(y)], ["seat", "-", "cursor", "press", "button1"], ["seat", "-", "cursor", "release", "button1"]];
  const middle = (box) => ({ x: box.x + box.width / 2, y: box.y + box.height / 2 });
  assert.deepEqual(swaymsg.map((call) => call.args.slice(2)), [
    ["seat", "-", "cursor", "set", ...centre], ["seat", "-", "cursor", "press", "button1"], ["seat", "-", "cursor", "release", "button1"],
    ["seat", "-", "cursor", "set", ...menuAt], ["seat", "-", "cursor", "press", "button3"], ["seat", "-", "cursor", "release", "button3"],
    ...click(siteControlsPoint(PAGE_RECT, 1)), ...click(middle(EXTENSION_UI.icon)), ...click(middle(EXTENSION_UI.popup)), ...click(middle(EXTENSION_UI.popup)),
  ]);
  assert.ok(swaymsg.every((call) => call.args[0] === "-s" && call.args[1] === call.swaysock && call.wayland === "wayland-1"));
  const [chromeKeys, wtype, fullScreenKeys, fullScreenEscape, escape, barKeys, barEscape] = readFileSync(join(dir, "wtype.log"), "utf8").trim().split("\n").map((line) => JSON.parse(line));
  assert.deepEqual(fullScreenKeys.args, FULL_SCREEN_KEYS);
  assert.deepEqual(fullScreenEscape.args, ESCAPE_KEYS);
  assert.deepEqual(escape.args, ESCAPE_KEYS);
  assert.deepEqual(barKeys.args, NEW_TAB_KEYS);
  assert.deepEqual(barEscape.args, ESCAPE_KEYS);
  assert.deepEqual(readFileSync(join(dir, "settings.log"), "utf8").trim().split("\n").map((line) => JSON.parse(line)), [{ newTabOpens: "commandBar" }, EXTENSION_SETTINGS]);
  assert.deepEqual(chromeKeys.args, NEW_TAB_KEYS);
  assert.equal(chromeKeys.wayland, "wayland-1");
  assert.deepEqual(wtype.args, ["-k", "Shift_L", "-s", "200", "-d", "30", TYPED_TEXT, "-"]);
  assert.equal(wtype.wayland, "wayland-1");
  const pointerLife = ["bind wl_seat v1", `bind ${VIRTUAL_POINTER_MANAGER} v1`, "create_virtual_pointer seat=wl_seat", "destroy virtual pointer"];
  assert.deepEqual(readFileSync(join(dir, "wayland.log"), "utf8").trim().split("\n"), [...pointerLife, ...pointerLife], "the page stages and the extension stage each hold the seat's pointer and let it go");
  const summary = readFileSync(join(out, "smoke-gpui.md"), "utf8");
  assert.match(summary, /PASS  headless sway serving wayland-1 on a 1280x1024 output \(HEADLESS-1\), with no X display/);
  assert.match(summary, /PASS  chrome input: with no web page open, wtype typed Ctrl\+T into Ardia and it opened a tab \(0 -> 1\)/);
  assert.match(summary, /PASS  grim: the page's colour pattern fills its 1000x900 viewport at \(240,100\) on the 1280x1024 output, 100\.0% solid \(wayland-page\.png\)/);
  assert.match(summary, /PASS  pointer: swaymsg clicked the page's field at \(480,180\) through the seat's cursor and the page counted exactly 1 click/);
  assert.match(summary, /PASS  pointer: the page still counts exactly 1 click after the keyboard stage settled/);
  assert.match(summary, new RegExp(`PASS  keyboard: wtype typed '${TYPED_TEXT}' through a virtual keyboard and the focused field holds it exactly once \\(${TYPED_TEXT.length} input events\\)`));
  assert.match(summary, /PASS  full screen: Enter in the page's field called requestFullscreen\(\), the page went full screen and fills the 1280x1024 output/);
  assert.match(summary, /PASS  full screen: Escape left full screen and the page is back at its 1000x900 viewport, shown again at \(240,100\) \(wayland-fullscreen-left\.png\)/);
  assert.ok(existsSync(join(out, "wayland-fullscreen-left.png")));
  assert.match(summary, /PASS  menu: the sidebar's context menu draws over the page, covering 100\.0% of the 60x100 box at \(248,276\) \(wayland-menu\.png\)/);
  assert.match(summary, /PASS  menu: Escape closed it and the page shows through the whole box again \(wayland-menu-closed\.png\)/);
  assert.match(summary, /PASS  command bar: Ctrl\+T over the page opened the command bar over it, covering 66000 of the page's pixels \(wayland-command-bar\.png\)/);
  assert.match(summary, /PASS  command bar: Escape closed it and the page shows whole again \(wayland-command-bar-closed\.png\)/);
  assert.ok(existsSync(join(out, "wayland-menu.png")) && existsSync(join(out, "wayland-menu-closed.png")));
  assert.deepEqual(JSON.parse(readFileSync(join(dir, "look.json"), "utf8")), grainLook(0));
  assert.match(summary, /PASS  grain: a theme with grain 1 textures the 216x270 sidebar box at \(12,550\) at \d+\.\d\d levels between neighbouring pixels, against 0\.00 at grain 0 \(wayland-sidebar-flat\.png, wayland-sidebar-grain\.png\)/);
  assert.ok(existsSync(join(out, "wayland-sidebar-flat.png")) && existsSync(join(out, "wayland-sidebar-grain.png")));
  assert.match(summary, /PASS  extension: a click on Site Controls at \(1217,79\) opened the page menu on Wayland, listing the probe at \(1000,300\)/);
  assert.match(summary, /PASS  extension: clicking it opened its popup on Wayland, the 320x240 at \(900,110\) it draws once loaded, over the page/);
  assert.match(summary, /PASS  extension: a click inside the popup reached it, a second one closed it with window\.close\(\), no click reached the page and Ardia keeps running/);
  assert.ok(["menu", "popup", "popup-click", "popup-closed"].every((shot) => existsSync(join(out, `wayland-extension-${shot}.png`))));
  assert.match(summary, /PASS  \/proc maps: the browser process \d+ maps only the packaged libwayland-client\.so\.0/);
  assert.match(summary, /PASS  pages ran natively on Wayland \(wayland-1\)/);
  assert.match(summary, /PASS  quit -> exited cleanly with code 0/);
  const png = readFileSync(join(out, "wayland-page.png"));
  assert.equal(png.toString("latin1", 1, 4), "PNG");
  assert.equal(png.readUInt32BE(16), 1280);
  assert.ok(existsSync(join(out, "sway.log")));
});

describe("isolated wayland smoke scenarios", { concurrency: Math.min(4, availableParallelism()) }, () => {
test("a Wayland click on an extension in the page menu that opens no popup fails the smoke (#8400)", async (t) => {
  const { dir } = await failingWaylandSmoke(t, (dir) => {
    writeFileSync(join(dir, "extension-behaviour.json"), JSON.stringify({ opensPopup: false }));
    return {};
  }, /extension: clicking the probe at \(1008,308\) in the page menu opened no popup on Wayland: none of the popup's rgb\(0, 255, 255\) is on screen \(wayland-extension-popup\.png, #8400\)/);
  assert.equal(readFileSync(join(dir, "wayland.log"), "utf8").trim().split("\n").filter((line) => line === "destroy virtual pointer").length, 2, "the extension stage lets the seat's pointer go even when it fails");
});

test("a page the compositor resizes after it reported ready is checked at its new size, not the frozen first one", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot, { loadsAt: { width: 1280, height: 799 } });
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const res = await runSmoke(waylandOptions(dir, out, procRoot, { grim: fakeGrim(dir, { resizesPage: true }) }));
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.equal(readFileSync(join(dir, "grim.log"), "utf8").trim().split("\n").filter((line) => line.includes("frame.ppm")).length, 2);
  assert.ok(res.results.includes("PASS  grim: the page's colour pattern fills its 1000x900 viewport at (240,100) on the 1280x1024 output, 100.0% solid (wayland-page.png)"), res.results.join("\n"));
});

test("fake tools that take longer to start than a stage's whole deadline still pass the stages that wait on them", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  writeFileSync(join(waylandApp(dir, procRoot, { loadsAt: { width: 1280, height: 799 } }), "libwayland-client.so.0"), "so");
  const slow = { slowStartMs: 550 };
  const res = await runSmoke(waylandOptions(dir, out, procRoot, { stageTimeoutMs: 500, frameTimeoutMs: 500, swaymsg: fakeSwaymsg(dir, { ...slow, mapAfter: 2 }), wtype: fakeWtype(dir, slow), grim: fakeGrim(dir, { ...slow, resizesPage: true }) }));
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.equal(readFileSync(join(dir, "swaymsg-tree.log"), "utf8").trim().split("\n").length, 3);
  assert.equal(readFileSync(join(dir, "grim.log"), "utf8").trim().split("\n").filter((line) => line.includes("frame.ppm")).length, 2);
});

test("a page that never draws fails the Wayland smoke and keeps the blank frame", async (t) => {
  const { out } = await failingWaylandSmoke(t, (dir) => ({ grim: fakeGrim(dir, { blank: true }), frameTimeoutMs: 250 }), /grim: the 1280x1024 output shows none of the page's colour, so the page frame is blank/);
  assert.ok(existsSync(join(out, "wayland-page.png")));
});

test("a menu drawn under the page fails the Wayland smoke and keeps its frame", async (t) => {
  const { out } = await failingWaylandSmoke(t, (dir) => ({ grim: fakeGrim(dir, { menuUnderPage: true }) }), /menu: a right-click on the sidebar at \(216,260\) opened no menu over the page: only 0\.0% of the 60x100 box at \(248,276\) isn't the page/);
  assert.ok(existsSync(join(out, "wayland-menu.png")));
});

test("a command bar drawn under the page fails the Wayland smoke and keeps its frame", async (t) => {
  const { out } = await failingWaylandSmoke(t, (dir) => ({ grim: fakeGrim(dir, { barUnderPage: true }) }), /command bar: Ctrl\+T over the page with New Tab set to the command bar left only 0 of the page's pixels covered, under the 20000 the bar draws/);
  assert.ok(existsSync(join(out, "wayland-command-bar.png")));
});

test("a page whose requestFullscreen() never settles fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { fullScreen: "silent" }) }), /full screen: timed out after 2000 ms waiting for the page's requestFullscreen\(\) after Enter in its field to settle: no fullscreenchange and no refusal, so the hosted page never took Chromium's full screen/);
});

test("a refused full screen fails the Wayland smoke with the page's reason", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { fullScreen: "refused" }) }), /full screen: Enter in the page's field called requestFullscreen\(\), which was refused \(TypeError, user activation=false, focus=true\)/);
});

test("a page that leaves full screen as soon as it enters fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { fullScreen: "dropped" }) }), /full screen: Enter in the page's field called requestFullscreen\(\), and the page left full screen at once \(sway holds Ardia's window out of full screen \(fullscreen_mode 0\) at 1280x1024, focused; page events: viewport 1000x900 -> fullscreen true -> fullscreen false\)/);
});

test("a full-screen page that stays at its windowed size fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { fullScreen: "windowed" }) }), /full screen: timed out after 2000 ms waiting for the full-screen page to fill the 1280x1024 output: the page is in full screen and its viewport is 1000x900/);
});

test("a page that enters full screen and drops out before filling the output fails with the compositor's state and the page's event trail", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { fullScreen: "bounced" }) }), /full screen: timed out after 2000 ms waiting for the full-screen page to fill the 1280x1024 output: the page is out of full screen and its viewport is 1000x900 \(sway holds Ardia's window out of full screen \(fullscreen_mode 0\) at 1280x1024, focused; page events: viewport 1000x900 -> fullscreen true@1200ms -> fullscreen false@1450ms\)/);
});

test("fullScreenTrail orders full-screen changes and viewports by the page's sequence", () => {
  assert.equal(fullScreenTrail([], []), "no page events");
  assert.equal(
    fullScreenTrail([{ on: "true", seq: 4, t: "900" }, { on: "refused", reason: "TypeError", seq: 7 }], [{ width: "1081", height: "965", seq: 1, t: "120" }, { width: "1280", height: "1024", seq: 5, t: "950" }]),
    "viewport 1081x965@120ms -> fullscreen true@900ms -> viewport 1280x1024@950ms -> fullscreen refused (TypeError)",
  );
});

test("swayViewState reports Ardia's full-screen mode, size and focus from a sway tree", () => {
  const tree = { type: "root", nodes: [{ type: "output", nodes: [{ type: "workspace", nodes: [
    { type: "con", app_id: "foot", pid: 9, fullscreen_mode: 1, focused: false, rect: { width: 10, height: 10 }, nodes: [] },
    { type: "con", app_id: "ardia", pid: 42, fullscreen_mode: 0, focused: true, rect: { width: 1081, height: 965 }, nodes: [] },
  ] }] }] };
  assert.deepEqual(swayViewState(tree), { fullscreen: 0, focused: true, width: 1081, height: 965 });
  assert.equal(swayViewState({ type: "root", nodes: [] }), null);
});

test("a page that Escape leaves in full screen fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { stuckFullScreen: true }) }), /full screen: timed out after 2000 ms waiting for Escape to leave full screen with the page back at its 1000x900 viewport: the page is still in full screen at 1280x1024/);
});

test("the full-screen exit waits for the page back where it was on screen, not just for its windowed viewport", () => {
  const viewport = { width: PAGE_RECT.width, height: PAGE_RECT.height, scale: 1 };
  const windowed = frame((fill) => {
    fill(PAGE_RECT, PAGE_COLOR);
    fill(FIELD_RECT, FIELD_COLOR);
  });
  assert.equal(pageBackAt(windowed, viewport, PAGE_RECT).ok, true);
  const fullScreen = frame((fill) => {
    fill({ x: 0, y: 0, width: OUTPUT.width, height: OUTPUT.height }, PAGE_COLOR);
    fill(FIELD_BOX, FIELD_COLOR);
  });
  assert.match(pageBackAt(fullScreen, viewport, PAGE_RECT).why, /spans 1280x1024 at \(0,0\), not the 1000x900 viewport/);
  const elsewhere = frame((fill) => {
    fill({ ...PAGE_RECT, x: 0, y: 0 }, PAGE_COLOR);
    fill({ ...FIELD_RECT, x: FIELD_BOX.x, y: FIELD_BOX.y }, FIELD_COLOR);
  });
  assert.match(pageBackAt(elsewhere, viewport, PAGE_RECT).why, /the page shows at \(0,0\), not back at \(240,100\)/);
  assert.equal(pageBackAt(windowed, viewport, { ...PAGE_RECT, width: 1100, height: 950 }).ok, true, "the size is checked against the viewport the page reported, the place against where it was");
});

test("a page that reports its windowed viewport before the compositor shows it there gets the sidebar click only once it is back", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  writeFileSync(join(waylandApp(dir, procRoot), "libwayland-client.so.0"), "so");
  const res = await runSmoke(waylandOptions(dir, out, procRoot, { wtype: fakeWtype(dir, { screenLagFrames: 1 }) }));
  assert.equal(res.ok, true, res.results.join("\n"));
  const calls = readFileSync(join(dir, "swaymsg.log"), "utf8").trim().split("\n").map((line) => JSON.parse(line));
  const menuAt = calls.find((call) => call.args.includes("set") && Number(call.args.at(-2)) === PAGE_RECT.x - 24);
  assert.equal(menuAt.fullScreen, false, "the cursor moved to the sidebar only once the compositor showed the windowed layout");
  assert.ok(res.results.includes("PASS  full screen: Escape left full screen and the page is back at its 1000x900 viewport, shown again at (240,100) (wayland-fullscreen-left.png)"), res.results.join("\n"));
});

test("a page the compositor never shows back in place after full screen fails the Wayland smoke and keeps its frame", async (t) => {
  const { out } = await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { screenLagFrames: Infinity }) }), /full screen: the page reported its 1000x900 viewport after Escape, but the compositor never showed it back at \(240,100\): the page's colour spans 1280x1024 at \(0,0\), not the 1000x900 viewport the page reported \(wayland-fullscreen-left\.png\)/);
  assert.ok(existsSync(join(out, "wayland-fullscreen-left.png")));
});

test("a menu that still covers the page after Escape fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ grim: fakeGrim(dir, { menuStays: true }) }), /menu: after Escape only 0\.0% of the box at \(248,276\) shows the page again/);
});

test("a sidebar that drops the theme's grain fails the Wayland smoke and keeps both frames", async (t) => {
  const { out } = await failingWaylandSmoke(t, (dir) => ({ grim: fakeGrim(dir, { dropsGrain: true }), grainTimeoutMs: 300 }), /grain: a theme with grain 1 left the 216x270 sidebar box at \(12,550\) at 0\.00 levels between neighbouring pixels, against 0\.00 at grain 0, under the 2 more the grain draws/);
  assert.ok(existsSync(join(out, "wayland-sidebar-flat.png")) && existsSync(join(out, "wayland-sidebar-grain.png")));
});

test("a sidebar that keeps its grain at grain 0 fails the Wayland smoke", async (t) => {
  const { out } = await failingWaylandSmoke(t, (dir) => ({ grim: fakeGrim(dir, { keepsGrain: true }), grainTimeoutMs: 300 }), /grain: a theme with grain 0 left the 216x270 sidebar box at \(12,550\) at \d+\.\d\d levels between neighbouring pixels, not under the 2 of a smooth fill/);
  assert.ok(existsSync(join(out, "wayland-sidebar-flat.png")));
});

test("the grain stage measures a box inside the sidebar and tells grain from a flat fill", () => {
  const box = sidebarGrainBox(PAGE_RECT, 1);
  assert.ok(box.x > 0 && box.x + box.width < PAGE_RECT.x, "the box stays inside the sidebar, clear of the page");
  assert.ok(box.y >= PAGE_RECT.y + PAGE_RECT.height / 2 && box.y + box.height < PAGE_RECT.y + PAGE_RECT.height, "the box sits below the tab rows");
  assert.deepEqual(sidebarGrainBox(PAGE_RECT, 2), { x: 24, y: 550, width: 192, height: 270 });
  const flat = frame((fill) => fill({ x: 0, y: 0, width: PAGE_RECT.x, height: 1024 }, [160, 170, 190]));
  assert.equal(texture(flat, box), 0);
  const gradient = frame((fill) => {
    for (let x = 0; x < PAGE_RECT.x; x += 1) fill({ x, y: 0, width: 1, height: 1024 }, [100 + Math.floor(x / 4), 120, 140]);
  });
  assert.ok(texture(gradient, box) < GRAIN_MIN_TEXTURE, "a smooth gradient is not grain");
  const grainy = frame((fill) => {
    fill({ x: 0, y: 0, width: PAGE_RECT.x, height: 1024 }, [160, 170, 190]);
    for (let y = 0; y < 1024; y += 1) for (let x = (y * 3) % 4; x < PAGE_RECT.x; x += 4) fill({ x, y, width: 1, height: 1 }, [150, 160, 180]);
  });
  assert.ok(Math.abs(texture(grainy, box) - 5) < 0.01, "a pixel in four darker by 10 levels changes neighbours by 5 on average");
  assert.deepEqual(grainLook(0.5).stops[0].color, grainLook(0.5).stops[1].color, "the grain theme is one flat colour");
  assert.equal(grainLook(0.5).grain, 0.5);
});

test("an app that hears no input while no web page is open fails the Wayland smoke before any page opens", async (t) => {
  const { dir } = await failingWaylandSmoke(t, deafChromeOptions, /chrome input: wtype typed Ctrl\+T into Ardia while no web page was open, but it still has 0 tab\(s\)/);
  assert.equal(existsSync(join(dir, "page-origin")), false);
  assert.equal(existsSync(join(dir, "chrome-polled")), true);
  assert.equal(existsSync(join(dir, "idle-keyboard")), false);
});
});
