#!/usr/bin/env node
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { accessSync, chmodSync, closeSync, constants, cpSync, existsSync, fstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, readSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { constants as osConstants, tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";

import { failed as failedFeatures, freePort, markdown as featuresMarkdown, runFeatureChecks } from "../verify-packaged-features.mjs";
import { blockerSeedProblems } from "../ubo/seed.mjs";
import { checkLaunchWork, skipReason } from "./launch-work.mjs";

const USAGE = `usage: node scripts/linux/smoke-gpui.mjs (--app DIR | --package FILE) --out DIR [options]

Verifies a packaged Linux GPUI Ardia build end to end under Xvfb, or natively on a headless sway with --wayland:
  1. Checks the layout (the ardia browser binary, chrome in a raw build, libardia_app.so, optional Resources/Extensions/ublock, no retired ardia-ui,
     and for an .rpm its dnf and zypper repository files).
  2. Launches Ardia with ARDIA_BACKGROUND=1 and a scratch ARDIA_DATA_DIR under xvfb-run.
  3. Connects to <data_dir>/ArdiaControl.sock and verifies:
     - hello (protocol 4, app Ardia, optional --expected-version)
     - status (started=true, windows>=1)
     - new_tab + list_tabs against a loopback HTTP server (title "Ardia GPUI Smoke", loading=false)
     - the page painted: at least 40000 pixels of its rgb(255,0,255) background on the X screen (without --wayland)
       (scripts/linux/screen_color.py reads the root window Ardia runs on)
     - on X11, a right-click on the sidebar opens its context menu over the page and a click on the page closes it
       again (x11-menu.png, x11-menu-page-click.png; scripts/linux/x11_click.py clicks through XTEST), then with
       New Tab set to the command bar Ctrl+T over the page shows the bar over it and a click on the page closes it
       (x11-command-bar.png, x11-command-bar-page-click.png; x11_click.py --keys types the chord)
     - with --wayland, keep a virtual keyboard attached, wait for sway focus and GPUI's initial modifiers,
       then type Ctrl+T once and check the tab count grows before opening the smoke page
     - with --wayland, the page on screen: grim finds the smoke page's colour pattern filling its viewport
       (wayland-page.png beside smoke-gpui.md), swaymsg clicks its field through the seat's cursor and the
       page counts exactly one click, wtype types into it through a virtual keyboard and the page sees the
       text exactly once, Enter in that field asks for full screen and the page fills the output until Escape brings
       it back at its size and grim shows it back where it was (wayland-fullscreen-left.png), a right-click on the
       sidebar opens its context menu over the page and Escape shows
       the page through that area again (wayland-menu.png, wayland-menu-closed.png), with New Tab set to the
       command bar Ctrl+T over the page shows the bar over it and Escape shows the whole page again
       (wayland-command-bar.png, wayland-command-bar-closed.png), a flat theme set through
       profiles.setLook textures the sidebar at grain 1 and leaves it smooth at grain 0 (wayland-sidebar-flat.png,
       wayland-sidebar-grain.png), and the browser process maps only the packaged lib/ardia/libwayland-client.so.0
     - the packaged features (scripts/verify-packaged-features.mjs, in this same launch): content blocking answers
       Settings, uBlock Origin blocks an ad request, Settings › Updates is set up, Settings copy names no other
       platform, extensions are listed and chrome://extensions renders (features/features.md beside smoke-gpui.md)
     - on X11 (unless --no-menu) and on Wayland, a probe extension loaded with --load-extension: a click on Site Controls
       lists it, a click on it opens its popup over the page once loaded, a click inside reaches the popup and a second
       one closes it with window.close(), and Ardia keeps running (x11-extension-*.png, wayland-extension-*.png)
     - with --wayland, Ctrl+W on a page with a leave handler closes it, and then the page open before it and one opened
       afterwards each take a click, a key and a wheel event
     - quit (quitting=true, clean exit code 0)
  4. Checks scratch-data/logs/launch.log for app start failures.
  5. Launches once more on the same data folder and compares the main thread's work before the first window with
     scripts/linux/launch-work.json (scripts/linux/launch-work.mjs).
  When Ardia dies from a signal before opening its socket, it runs once more under gdb
  and writes the backtrace to crash-backtrace.log beside smoke-gpui.md.

Options:
  --app DIR              an extracted package root or runtime directory
  --package FILE         a .tar.xz, .deb, .rpm, or .AppImage package to extract and verify
  --out DIR              directory for smoke-gpui.md, results.json, logs, and scratch-data
  --expected-version V   require hello.version to equal V
  --timeout-seconds N    control socket startup deadline in seconds (default 90)
  --require-ubo          require Resources/Extensions/ublock/manifest.json in the runtime
  --layout-only          verify package extraction and layout only without launching Chromium
  --no-xvfb              run directly on the current DISPLAY instead of wrapping in xvfb-run; the paint check reads
                         its root window, so it needs a rootful X server (Xorg), not rootless XWayland
  --wayland              run on a headless sway (WLR_BACKENDS=headless, pixman) with no X display, letting
                         ardia-launch choose native Wayland; needs sway, swaymsg, grim and wtype
  --no-sandbox           pass --no-sandbox to Ardia
  --allow-unpainted      report a page that loaded but never reached the screen as WARN instead of FAIL, for an
                         engine that isn't this commit's own (Linux CI's nearest engine); a screen that can't be
                         read still fails
  --allow-chrome-input-gap
                         with --wayland, report Ardia ignoring input while no web page is open as WARN instead of
                         FAIL, for an engine that isn't this commit's own (Linux CI's nearest engine)
  --no-leave-page        with --wayland, skip closing a page with a leave handler and checking that other pages still take
                         clicks, keys and wheel events, for an engine that isn't this commit's own
  --record               film the run to an MP4 beside smoke-gpui.md, 30 fps 4:2:0 H.264: wayland-smoke.mp4 from
                         wf-recorder on sway's output with --wayland (-D, since a damage-driven wf-recorder hangs on
                         SIGINT while the screen is still), x11-smoke.mp4 from ffmpeg x11grab on the X display
                         otherwise; it drives Ardia only once the recorder has opened the MP4 (failing if it hasn't
                         within 10 s), stops the recorder with SIGINT before quit so the MP4 is finalized, and fails
                         unless the file holds its ftyp, mdat and moov atoms; recorder.log keeps what it printed
  --compositor           run on a compositing display (composited-start): reuse the compositing manager that owns
                         _NET_WM_CM_S<default screen> or start xcompmgr and wait for it, so Chromium sees a
                         compositing desktop as on GNOME, KDE and XWayland and hosted pages take the frame-hint path;
                         the launch fails if no compositor comes up or the one it started goes away
  --no-features          skip the packaged feature checks (scripts/verify-packaged-features.mjs)
  --no-menu              skip the X11 sidebar menu, command bar and extension popup checks
  --features-known ID    report feature check ID as a known gap on top of its KNOWN_GAPS (repeatable)
  -h, --help             show this help`;

export const SOCKET_NAME = "ArdiaControl.sock";
export const CONTROL_PROTOCOL = 4;
export const SMOKE_TITLE = "Ardia GPUI Smoke";
export const PAINT_MIN_PIXELS = 40_000;
export const SCREEN_COLOR = fileURLToPath(new URL("./screen_color.py", import.meta.url));
export const X11_CLICK = fileURLToPath(new URL("./x11_click.py", import.meta.url));

export function parseArgs(argv) {
  const options = {
    app: null,
    pkg: null,
    out: null,
    expectedVersion: "",
    timeoutSeconds: 90,
    requireUbo: false,
    layoutOnly: false,
    xvfb: true,
    wayland: false,
    noSandbox: false,
    compositor: false,
    allowUnpainted: false,
    allowChromeInputGap: false,
    leavePage: true,
    features: true,
    menu: true,
    featuresKnown: [],
    record: false,
    help: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = () => {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith("--")) throw new Error(`${flag} needs a value`);
      i += 1;
      return next;
    };
    if (flag === "--app") options.app = resolve(value());
    else if (flag === "--package") options.pkg = resolve(value());
    else if (flag === "--out") options.out = resolve(value());
    else if (flag === "--expected-version") options.expectedVersion = value();
    else if (flag === "--timeout-seconds") {
      const parsed = Number(value());
      if (!Number.isFinite(parsed) || parsed <= 0) throw new Error("--timeout-seconds must be a positive number");
      options.timeoutSeconds = parsed;
    } else if (flag === "--require-ubo") options.requireUbo = true;
    else if (flag === "--layout-only") options.layoutOnly = true;
    else if (flag === "--no-xvfb") options.xvfb = false;
    else if (flag === "--wayland") options.wayland = true;
    else if (flag === "--no-sandbox") options.noSandbox = true;
    else if (flag === "--compositor") options.compositor = true;
    else if (flag === "--allow-unpainted") options.allowUnpainted = true;
    else if (flag === "--allow-chrome-input-gap") options.allowChromeInputGap = true;
    else if (flag === "--no-leave-page") options.leavePage = false;
    else if (flag === "--record") options.record = true;
    else if (flag === "--no-features") options.features = false;
    else if (flag === "--no-menu") options.menu = false;
    else if (flag === "--features-known") options.featuresKnown.push(value());
    else if (flag === "-h" || flag === "--help") options.help = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.help) return options;
  if (Boolean(options.app) === Boolean(options.pkg)) throw new Error("pass exactly one of --app and --package");
  if (!options.out) throw new Error("--out is required");
  return options;
}

export function seedSession(dataDir) {
  const session = {
    version: 2,
    profiles: {
      default: { id: "default", name: "Personal", color: "#007AFF", icon: null, createdAt: 1 },
    },
    profileOrder: ["default"],
    windows: [
      {
        id: "smoke-w1",
        profileId: "default",
        incognito: false,
        sidebarOpen: true,
        frame: [80, 80, 1080, 720],
        createdAt: 1,
        tabIds: [],
        activeTabIds: {},
      },
    ],
    windowOrder: ["smoke-w1"],
    focusedWindowId: "smoke-w1",
    tabs: [],
    groups: [],
    splits: [],
    closedTabs: [],
    closedWindows: [],
    closedGroups: [],
    cleanedTabs: [],
    settings: {
      defaultProfileId: "default",
      onboardingCompleted: true,
      cliControl: true,
      restoreSession: true,
      warnBeforeQuitting: false,
      warnBeforeClosingWindow: false,
      warnBeforeClosingLastTab: false,
    },
  };
  writeFileSync(join(dataDir, "session.json"), JSON.stringify(session, null, 2) + "\n", "utf8");
}

function runChecked(command, args, options = {}) {
  const res = spawnSync(command, args, { encoding: "utf8", ...options });
  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`${command} ${args.join(" ")} exited ${res.status}: ${(res.stderr || res.stdout || "").trim()}`);
  }
  return res;
}

function extractPackage(command, args, scratch, cache, pkgPath) {
  if (!cache) return runChecked(command, [...args, scratch]);
  const { dev, ino, size, ctimeNs } = statSync(pkgPath, { bigint: true });
  const snapshot = join(cache, `${dev}-${ino}-${size}-${ctimeNs}`);
  runChecked("flock", [snapshot + ".lock", "bash", "-ec", `
    snapshot=$1
    shift
    if [[ ! -d "$snapshot" ]]; then
      work=$(mktemp -d "$snapshot.XXXXXX")
      "$@" "$work"
      mv "$work" "$snapshot"
    fi
  `, "extract", snapshot, command, ...args]);
  runChecked("cp", ["-a", "--reflink=auto", snapshot + "/.", scratch]);
}

export function unpackPackage(pkgPath, scratch, cache = process.env.ARDIA_SMOKE_EXTRACT_CACHE) {
  if (!existsSync(pkgPath) || !statSync(pkgPath).isFile()) throw new Error(`no package at ${pkgPath}`);
  const name = basename(pkgPath);
  if (name.endsWith(".tar.xz")) {
    extractPackage("tar", ["-xJf", pkgPath, "-C"], scratch, cache, pkgPath);
    const root = join(scratch, "ardia");
    return { format: "tar.xz", root, runtime: join(root, "lib/ardia"), launcher: join(root, "bin/ardia") };
  }
  if (name.endsWith(".deb")) {
    const root = join(scratch, "deb");
    mkdirSync(root, { recursive: true });
    extractPackage("dpkg-deb", ["-x", pkgPath], root, cache, pkgPath);
    return { format: "deb", root, runtime: join(root, "usr/lib/ardia"), launcher: join(root, "usr/lib/ardia/ardia-launch") };
  }
  if (name.endsWith(".rpm")) {
    const root = join(scratch, "rpm");
    mkdirSync(root, { recursive: true });
    runChecked("bash", ["-euo", "pipefail", "-c", 'rpm2cpio "$1" | cpio -idmu --quiet', "bash", pkgPath], { cwd: root });
    return { format: "rpm", root, runtime: join(root, "usr/lib/ardia"), launcher: join(root, "usr/lib/ardia/ardia-launch") };
  }
  if (name.endsWith(".AppImage")) {
    const copy = join(scratch, name);
    writeFileSync(copy, readFileSync(pkgPath));
    chmodSync(copy, 0o755);
    runChecked(copy, ["--appimage-extract"], { cwd: scratch });
    const root = join(scratch, "squashfs-root");
    return { format: "AppImage", root, runtime: join(root, "lib/ardia"), launcher: join(root, "AppRun") };
  }
  throw new Error(`unsupported Linux package format: ${name}`);
}

export const PACKAGED_BROWSER = "ardia";
export const BUILT_BROWSER = "chrome";
export const HAND_OFF_MARKER = "Ardia hand-off: ";
export const PROFILE_IN_USE_EXIT = 21;
export const PROFILE_IN_USE_LINE = /Ardia hand-off: Another Ardia (\(pid \d+\) )?is using the profile in /;

function fileStartsWith(path, text) {
  const wanted = Buffer.from(text, "latin1");
  const head = Buffer.alloc(wanted.length);
  const fd = openSync(path, "r");
  try {
    return readSync(fd, head, 0, head.length, 0) === head.length && head.equals(wanted);
  } finally {
    closeSync(fd);
  }
}

export function engineHandsOff(binary) {
  return spawnSync("grep", ["-aqsF", HAND_OFF_MARKER, binary]).status === 0;
}

function browserIn(runtime) {
  for (const name of [PACKAGED_BROWSER, BUILT_BROWSER]) {
    const path = join(runtime, name);
    if (existsSync(path) && statSync(path).isFile()) return path;
  }
  return null;
}

export function resolveAppLayout(appDir) {
  if (!existsSync(appDir) || !statSync(appDir).isDirectory()) throw new Error(`no app directory at ${appDir}`);
  const systemRuntime = join(appDir, "usr/lib/ardia");
  const systemBrowser = browserIn(systemRuntime);
  if (systemBrowser) {
    const launcher = existsSync(join(systemRuntime, "ardia-launch")) ? join(systemRuntime, "ardia-launch") : systemBrowser;
    return { format: "dir", root: appDir, runtime: systemRuntime, launcher };
  }
  const nestedRuntime = join(appDir, "lib/ardia");
  const nestedBrowser = browserIn(nestedRuntime);
  if (nestedBrowser) {
    const launcher = existsSync(join(appDir, "bin/ardia"))
      ? join(appDir, "bin/ardia")
      : existsSync(join(nestedRuntime, "ardia-launch"))
        ? join(nestedRuntime, "ardia-launch")
        : nestedBrowser;
    return { format: "dir", root: appDir, runtime: nestedRuntime, launcher };
  }
  if (existsSync(join(appDir, BUILT_BROWSER))) {
    const launcher = existsSync(join(appDir, "ardia-launch")) ? join(appDir, "ardia-launch") : join(appDir, BUILT_BROWSER);
    return { format: "dir", root: appDir, runtime: appDir, launcher };
  }
  throw new Error(`'${appDir}' has no chrome, lib/ardia/ardia or usr/lib/ardia/ardia`);
}

export const RPM_REPOSITORY_FILES = ["etc/yum.repos.d/ardia.repo", "etc/zypp/repos.d/ardia.repo"];

export function checkLayout(layout, { requireUbo = false } = {}) {
  const found = layout.format === "dir" ? browserIn(layout.runtime) : null;
  const browserName = found ? basename(found) : PACKAGED_BROWSER;
  const chrome = join(layout.runtime, browserName);
  const appLib = join(layout.runtime, "libardia_app.so");
  const legacyUi = join(layout.runtime, "ardia-ui");
  for (const [path, name] of [[chrome, browserName], [appLib, "libardia_app.so"]]) {
    if (!existsSync(path)) throw new Error(`'${layout.runtime}' has no ${name}`);
    if (!statSync(path).isFile()) throw new Error(`'${layout.runtime}' has ${name}, but it is not a file`);
  }
  if (existsSync(legacyUi)) throw new Error(`'${layout.runtime}' still contains retired ardia-ui`);
  if (layout.format === "tar.xz" && !existsSync(join(layout.root, "install.sh"))) {
    throw new Error(`'${layout.root}' has no install.sh`);
  }
  if (layout.format === "rpm") {
    for (const repository of RPM_REPOSITORY_FILES) {
      const path = join(layout.root, repository);
      if (!existsSync(path) || !statSync(path).isFile()) throw new Error(`the rpm package has no /${repository}, which subscribes it to Ardia's repository`);
    }
  }
  if (layout.format !== "dir") {
    if (!existsSync(layout.launcher) || !statSync(layout.launcher).isFile()) {
      throw new Error(`the ${layout.format} package has no launcher at ${layout.launcher}`);
    }
    try {
      accessSync(layout.launcher, constants.X_OK);
    } catch {
      throw new Error(`the ${layout.format} package's launcher ${layout.launcher} is not executable`);
    }
    const relaunch = join(layout.runtime, BUILT_BROWSER);
    if (!existsSync(relaunch) || !statSync(relaunch).isFile()) {
      throw new Error(`the ${layout.format} package has no ${relaunch}, the path a browser from before the rename relaunches through`);
    }
    try {
      accessSync(relaunch, constants.X_OK);
    } catch {
      throw new Error(`the ${layout.format} package's ${relaunch} is not executable`);
    }
    if (!fileStartsWith(relaunch, `#!/bin/sh\nexec `)) {
      throw new Error(`the ${layout.format} package's ${relaunch} is not the script that runs ${PACKAGED_BROWSER}`);
    }
  }
  const handsOff = engineHandsOff(chrome);
  if (layout.format !== "dir" && !handsOff) {
    throw new Error(`the ${layout.format} package's engine has no second-launch hand-off ('${HAND_OFF_MARKER.trim()}'), which a browser named ${PACKAGED_BROWSER} needs: Chromium's singleton only recognises a running browser named chrome`);
  }
  const uboManifest = join(layout.runtime, "Resources/Extensions/ublock/manifest.json");
  if (requireUbo && !existsSync(uboManifest)) {
    throw new Error(`'${layout.runtime}' has no Resources/Extensions/ublock/manifest.json`);
  }
  return {
    chrome,
    appLib,
    hasUbo: existsSync(uboManifest),
    handsOff,
  };
}

const controlError = (message, code) => Object.assign(new Error(message), { code });

class ControlReplyTimeout extends Error {
  code = "timeout";
}

class UnixControlClient {
  constructor(socket) {
    this.socket = socket;
    this.buffer = "";
    this.waiters = new Map();
    this.closed = false;
    socket.setEncoding("utf8");
    socket.on("data", (chunk) => {
      this.buffer += chunk;
      let newline = this.buffer.indexOf("\n");
      while (newline >= 0) {
        const line = this.buffer.slice(0, newline).trim();
        this.buffer = this.buffer.slice(newline + 1);
        if (line) this.onLine(line);
        newline = this.buffer.indexOf("\n");
      }
    });
    this.finishAll = (error) => {
      this.closed = true;
      for (const [, waiter] of this.waiters) waiter.reject(error);
      this.waiters.clear();
    };
    socket.on("error", (error) => this.finishAll(error));
    socket.on("close", () => this.finishAll(controlError("control socket closed before replying", "closed")));
  }

  onLine(line) {
    let reply;
    try {
      reply = JSON.parse(line);
    } catch {
      return;
    }
    if (!reply || typeof reply !== "object" || Array.isArray(reply)) {
      this.finishAll(new Error(`control socket sent a reply that is not an object: ${line.slice(0, 200)}`));
      this.socket.destroy();
      return;
    }
    const waiter = this.waiters.get(reply.id);
    if (!waiter) return;
    this.waiters.delete(reply.id);
    if (reply.error) {
      waiter.reject(controlError(`control method ${waiter.method} failed: ${reply.error.code} - ${reply.error.message}`, reply.error.code));
    } else {
      waiter.resolve(reply.result);
    }
  }

  request(id, method, params, timeoutMs = 20_000) {
    if (this.closed) return Promise.reject(controlError(`control socket already closed before ${method}`, "closed"));
    return new Promise((resolvePromise, rejectPromise) => {
      const timer = setTimeout(() => {
        this.waiters.delete(id);
        rejectPromise(new ControlReplyTimeout(`control socket timed out waiting for reply to ${method}`));
      }, timeoutMs);
      this.waiters.set(id, {
        method,
        resolve: (value) => {
          clearTimeout(timer);
          resolvePromise(value);
        },
        reject: (error) => {
          clearTimeout(timer);
          rejectPromise(error);
        },
      });
      this.socket.write(JSON.stringify({ id, method, params }) + "\n");
    });
  }

  close() {
    this.closed = true;
    this.socket.destroy();
  }
}

export function tryConnectUnix(socketPath) {
  return new Promise((resolvePromise, rejectPromise) => {
    const socket = net.createConnection(socketPath);
    const onError = (error) => {
      socket.destroy();
      rejectPromise(error);
    };
    socket.once("error", onError);
    socket.once("connect", () => {
      socket.off("error", onError);
      resolvePromise(new UnixControlClient(socket));
    });
  });
}

export const PAGE_COLOR = [255, 0, 255];
export const FIELD_COLOR = [255, 255, 0];
export const FIELD_BOX = { x: 40, y: 40, width: 400, height: 80 };
export const TYPED_TEXT = "ardiawayland42";

const css = ([r, g, b]) => `rgb(${r}, ${g}, ${b})`;

export const SMOKE_PAGE = `<!doctype html><html><head><title>${SMOKE_TITLE}</title><style>
html, body { margin: 0; width: 100%; height: 100%; overflow: hidden; background: ${css(PAGE_COLOR)}; }
#field { position: fixed; left: ${FIELD_BOX.x}px; top: ${FIELD_BOX.y}px; width: ${FIELD_BOX.width}px; height: ${FIELD_BOX.height}px; box-sizing: border-box; margin: 0; padding: 0; border: 0; outline: none; background: ${css(FIELD_COLOR)}; color: ${css(FIELD_COLOR)}; caret-color: transparent; font-size: 32px; }
</style></head><body><input id="field" autocomplete="off" spellcheck="false"><script>
let seq = 0;
let clicks = 0;
const field = document.getElementById("field");
const report = (params) => fetch("/event?" + new URLSearchParams({ ...params, seq: String(seq++), t: String(Math.round(performance.now())) }), { cache: "no-store" }).catch(() => {});
document.addEventListener("click", () => report({ type: "click", count: String(++clicks) }));
document.addEventListener("wheel", () => report({ type: "wheel" }), { passive: true });
field.addEventListener("focus", () => report({ type: "focus" }));
field.addEventListener("input", () => report({ type: "input", value: field.value }));
field.addEventListener("keydown", (event) => {
  if (event.key !== "Enter") return;
  const active = navigator.userActivation.isActive;
  const focused = document.hasFocus();
  document.documentElement.requestFullscreen().catch((error) => report({ type: "fullscreen", on: "refused", reason: error.name, active, focused }));
});
document.addEventListener("fullscreenchange", () => report({ type: "fullscreen", on: String(Boolean(document.fullscreenElement)) }));
let loaded = false;
const reportLayout = () => report({ type: "ready", width: String(innerWidth), height: String(innerHeight), scale: String(devicePixelRatio) });
addEventListener("load", () => requestAnimationFrame(() => requestAnimationFrame(() => {
  loaded = true;
  reportLayout();
})));
addEventListener("resize", () => requestAnimationFrame(() => {
  if (loaded) reportLayout();
}));
</script></body></html>`;

export const LEAVE_PAGE = SMOKE_PAGE.replace("</script>", `field.addEventListener("input", () => {
  onbeforeunload = (event) => {
    event.preventDefault();
    event.returnValue = true;
  };
  report({ type: "leaveArmed" });
});
</script>`);

function startSmokeServer() {
  let smokeHits = 0;
  const events = [];
  const server = http.createServer((req, res) => {
    const url = new URL(req.url || "/", "http://127.0.0.1");
    if (url.pathname === "/event") {
      const event = Object.fromEntries(url.searchParams);
      event.seq = Number(event.seq ?? events.length);
      event.page = new URL(req.headers.referer ?? "http://127.0.0.1/").searchParams.get("page") ?? "";
      events.push(event);
      res.writeHead(204, { "Cache-Control": "no-store" });
      res.end();
      return;
    }
    if (url.pathname === "/smoke") smokeHits += 1;
    const body = Buffer.from(url.pathname === "/leave" ? LEAVE_PAGE : SMOKE_PAGE, "utf8");
    res.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Content-Length": body.length });
    res.end(body);
  });
  return new Promise((resolvePromise, rejectPromise) => {
    server.once("error", rejectPromise);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      resolvePromise({
        url: `http://127.0.0.1:${address.port}/smoke`,
        leaveUrl: `http://127.0.0.1:${address.port}/leave`,
        hits: () => smokeHits,
        events: (type, page) => events.filter((event) => event.type === type && (page === undefined || event.page === page)).sort((a, b) => a.seq - b.seq),
        close: () =>
          new Promise((done) => {
            server.close(() => done());
            server.closeAllConnections();
          }),
      });
    });
  });
}

export const COMPOSITED_START = fileURLToPath(new URL("./composited-start", import.meta.url));

export function launchCommand({ launcher, args, xvfb, compositor }) {
  const target = compositor ? [COMPOSITED_START, launcher, ...args] : [launcher, ...args];
  return xvfb ? ["xvfb-run", [...XVFB_ARGS, ...target]] : [target[0], target.slice(1)];
}

export function backtraceCommand({ debuggerPath, launcher, args, xvfb, compositor }) {
  const script = readFileSync(launcher).subarray(0, 2).toString("latin1") === "#!";
  const target = script ? ["bash", launcher] : [launcher];
  const gdbArgs = [
    "-q", "-batch", "-nx",
    "-ex", "set pagination off",
    "-ex", "set confirm off",
    "-ex", "handle SIGPIPE SIGUSR1 SIGUSR2 nostop noprint pass",
    "-ex", "run",
    "-ex", "bt 60",
    "-ex", "x/3i $pc",
    "-ex", "info registers",
    "-ex", "x/64gx $sp",
    "--args", ...target, ...args,
  ];
  return launchCommand({ launcher: debuggerPath, args: gdbArgs, xvfb, compositor });
}

export const XVFB_SCREEN = { width: 1280, height: 1024 };
export const XVFB_ARGS = ["-a", "-s", `-screen 0 ${XVFB_SCREEN.width}x${XVFB_SCREEN.height}x24`];
export const SHARED_WAYLAND_LIBRARY = "libwayland-client.so.0";

export function displayLaunch({ xvfb = true, wayland = null, noSandbox = false, compositor = false, remoteDebuggingPort = null, extensionDir = null }, launcher, baseEnv) {
  const env = { ...baseEnv };
  const ardiaArgs = ["--no-onboarding"];
  delete env.WAYLAND_SOCKET;
  if (wayland) {
    env.WAYLAND_DISPLAY = wayland.name;
    env.XDG_RUNTIME_DIR = wayland.runtimeDir;
    env.XDG_SESSION_TYPE = "wayland";
    delete env.DISPLAY;
    delete env.ARDIA_OZONE_PLATFORM;
  } else {
    env.XDG_SESSION_TYPE = "x11";
    delete env.WAYLAND_DISPLAY;
    ardiaArgs.push("--ozone-platform=x11");
  }
  if (noSandbox) ardiaArgs.push("--no-sandbox");
  const underXvfb = xvfb && !wayland;
  const composited = compositor && !wayland;
  const firstArgs = [...ardiaArgs, ...(remoteDebuggingPort ? [`--remote-debugging-port=${remoteDebuggingPort}`] : []), ...(extensionDir ? [`--load-extension=${extensionDir}`, LOAD_EXTENSION_SWITCH] : [])];
  const [command, args] = wayland ? [launcher, firstArgs] : launchCommand({ launcher, args: firstArgs, xvfb: underXvfb, compositor: composited });
  return { command, args, ardiaArgs, env, xvfb: underXvfb, compositor: composited };
}

export const SWAY_OUTPUT = { width: 1280, height: 1024 };
const COMPOSITOR_VARIABLES = ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET", "SWAYSOCK", "I3SOCK"];

export function swayConfig({ width, height } = SWAY_OUTPUT) {
  return [`output * mode ${width}x${height} position 0 0 scale 1`, "xwayland disable", "default_border none", "default_floating_border none", "focus_follows_mouse no", ""].join("\n");
}

export function swayEnv(runtimeDir, base = process.env) {
  const env = { ...base, XDG_RUNTIME_DIR: runtimeDir, WLR_BACKENDS: "headless", WLR_HEADLESS_OUTPUTS: "1", WLR_LIBINPUT_NO_DEVICES: "1", WLR_RENDERER: "pixman" };
  for (const name of COMPOSITOR_VARIABLES) delete env[name];
  return env;
}

export function clientEnv(sway, base = process.env) {
  const env = { ...base, XDG_RUNTIME_DIR: sway.runtimeDir, WAYLAND_DISPLAY: sway.name, SWAYSOCK: sway.ipc };
  delete env.DISPLAY;
  delete env.WAYLAND_SOCKET;
  return env;
}

function runTool(command, args, env, what, timeout = 30_000, holdUntil) {
  return new Promise((resolvePromise, rejectPromise) => {
    let stdout = "";
    let stderr = "";
    const child = spawn(command, args, { env, stdio: [holdUntil ? "pipe" : "ignore", "pipe", "pipe"] });
    const timer = setTimeout(() => child.kill("SIGKILL"), timeout);
    let holdError;
    if (holdUntil) {
      holdUntil(() => child.exitCode !== null || child.signalCode !== null).catch((error) => {
        holdError = error;
      }).finally(() => child.stdin.end());
    }
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      stdout += chunk;
    });
    child.stderr.on("data", (chunk) => {
      stderr += chunk;
    });
    child.on("error", (error) => {
      clearTimeout(timer);
      rejectPromise(new Error(`${what}: ${command} could not run (${error.code ?? error.message})`));
    });
    child.on("close", (code, signal) => {
      clearTimeout(timer);
      if (holdError) return rejectPromise(holdError);
      if (code === 0) return resolvePromise(stdout);
      const said = stderr.trim() ? `: ${stderr.trim().split(/\r?\n/).slice(-3).join(" | ")}` : "";
      rejectPromise(new Error(`${what}: ${command} ${args.join(" ")} ${signal ? `was stopped by ${signal} after ${timeout} ms` : `exited ${code}`}${said}`));
    });
  });
}

export function swayOutput(text) {
  let outputs;
  try {
    outputs = JSON.parse(text);
  } catch {
    return null;
  }
  const active = Array.isArray(outputs) ? outputs.filter((output) => output && output.active !== false && output.rect) : [];
  if (active.length !== 1) return null;
  const { x, y, width, height } = active[0].rect;
  return [x, y, width, height].every(Number.isInteger) ? { name: active[0].name, x, y, width, height, scale: active[0].scale ?? 1 } : null;
}

export async function startSway(runtimeDir, { command = "sway", swaymsg = "swaymsg", timeoutMs = 15_000, output = SWAY_OUTPUT, onSpawn = null } = {}) {
  mkdirSync(runtimeDir, { recursive: true, mode: 0o700 });
  chmodSync(runtimeDir, 0o700);
  const config = join(runtimeDir, "sway.config");
  writeFileSync(config, swayConfig(output), "utf8");
  let log = "";
  let exitInfo = null;
  const proc = spawn(command, ["-c", config], { env: swayEnv(runtimeDir), detached: true, stdio: ["ignore", "pipe", "pipe"] });
  const exited = once(proc, "exit").catch(() => {});
  proc.stdout.setEncoding("utf8");
  proc.stderr.setEncoding("utf8");
  proc.stdout.on("data", (chunk) => {
    log += chunk;
  });
  proc.stderr.on("data", (chunk) => {
    log += chunk;
  });
  proc.on("exit", (code, signal) => {
    exitInfo = { code, signal };
  });
  proc.on("error", (error) => {
    exitInfo = exitInfo ?? { code: null, signal: null, error };
  });
  const stop = async () => {
    if (exitInfo || !proc.pid) return;
    for (const signal of ["SIGTERM", "SIGKILL"]) {
      try {
        process.kill(-proc.pid, signal);
      } catch {
        return;
      }
      await Promise.race([exited, new Promise((settle) => setTimeout(settle, 5_000).unref())]);
      if (exitInfo) return;
    }
  };
  onSpawn?.({ stop, log: () => log });
  const tail = () => log.trim().split(/\r?\n/).slice(-5).join(" | ");
  const said = () => (tail() ? `: ${tail()}` : "");
  const deadline = Date.now() + timeoutMs;
  let lastOutput = "no output yet";
  while (Date.now() < deadline) {
    if (exitInfo) {
      const why = exitInfo.error ? exitInfo.error.message : `code=${exitInfo.code}, signal=${exitInfo.signal}`;
      throw new Error(`sway exited before serving a Wayland display (${why})${said()}`);
    }
    let entries = [];
    try {
      entries = readdirSync(runtimeDir);
    } catch {}
    const name = entries.find((entry) => /^wayland-\d+$/.test(entry));
    const ipc = entries.find((entry) => /^sway-ipc\..+\.sock$/.test(entry));
    if (name && ipc) {
      const sway = { name, runtimeDir, ipc: join(runtimeDir, ipc), stop, log: () => log };
      let found = null;
      try {
        const listed = await runTool(swaymsg, ["-s", sway.ipc, "-t", "get_outputs", "-r"], clientEnv(sway), "swaymsg", 5_000);
        found = swayOutput(listed);
        lastOutput = found ? `${found.width}x${found.height}` : `swaymsg listed no single active output: ${listed.trim().slice(0, 200)}`;
      } catch (error) {
        lastOutput = error.message.slice(0, 300);
      }
      if (found && found.width === output.width && found.height === output.height) return { ...sway, output: found };
    }
    await waitTick(100);
  }
  await stop();
  throw new Error(`sway did not serve a ${output.width}x${output.height} Wayland output within ${timeoutMs} ms (${lastOutput})${said()}`);
}

function encodeWaylandArgs(args) {
  return Buffer.concat(
    args.map((arg) => {
      if (typeof arg === "string") {
        const bytes = Buffer.from(`${arg}\0`, "utf8");
        const padded = Buffer.alloc(4 + Math.ceil(bytes.length / 4) * 4);
        padded.writeUInt32LE(bytes.length, 0);
        bytes.copy(padded, 4);
        return padded;
      }
      const word = Buffer.alloc(4);
      word.writeUInt32LE(arg >>> 0, 0);
      return word;
    }),
  );
}

function readWaylandString(body, at) {
  const length = body.readUInt32LE(at);
  return { text: length ? body.toString("utf8", at + 4, at + 4 + length - 1) : null, next: at + 4 + Math.ceil(length / 4) * 4 };
}

class WaylandWire {
  constructor(socket) {
    this.socket = socket;
    this.nextId = 2;
    this.handlers = new Map();
    this.pending = Buffer.alloc(0);
    this.failure = null;
    this.wake = null;
    this.globals = new Map();
    this.handlers.set(1, (opcode, body) => {
      if (opcode === 0) this.fail(new Error(`the compositor sent error ${body.readUInt32LE(4)} on object ${body.readUInt32LE(0)}: ${readWaylandString(body, 8).text}`));
    });
    socket.on("data", (data) => this.receive(data));
    socket.on("error", (error) => this.fail(error));
    socket.on("close", () => this.fail(new Error("the compositor closed the Wayland connection")));
  }

  fail(error) {
    this.failure ??= error;
    this.wake?.();
  }

  newId(handler = () => {}) {
    const id = this.nextId++;
    this.handlers.set(id, handler);
    return id;
  }

  send(objectId, opcode, args = []) {
    const body = encodeWaylandArgs(args);
    const header = Buffer.alloc(8);
    header.writeUInt32LE(objectId, 0);
    header.writeUInt32LE((((8 + body.length) << 16) | opcode) >>> 0, 4);
    this.socket.write(Buffer.concat([header, body]));
  }

  receive(data) {
    this.pending = Buffer.concat([this.pending, data]);
    while (this.pending.length >= 8) {
      const size = this.pending.readUInt32LE(4) >>> 16;
      if (size < 8) {
        this.fail(new Error(`the compositor sent a ${size}-byte Wayland message`));
        this.pending = Buffer.alloc(0);
        break;
      }
      if (this.pending.length < size) break;
      const objectId = this.pending.readUInt32LE(0);
      const opcode = this.pending.readUInt32LE(4) & 0xffff;
      const body = this.pending.subarray(8, size);
      this.pending = this.pending.subarray(size);
      try {
        this.handlers.get(objectId)?.(opcode, body);
      } catch (error) {
        this.fail(new Error(`a malformed Wayland message for object ${objectId}: ${error.message}`));
      }
    }
    this.wake?.();
  }

  async until(test, timeoutMs, what) {
    const deadline = Date.now() + timeoutMs;
    for (;;) {
      if (this.failure) throw this.failure;
      if (test()) return;
      const left = deadline - Date.now();
      if (left <= 0) throw new Error(`timed out waiting for ${what}`);
      await new Promise((done) => {
        const timer = setTimeout(done, Math.min(left, 250));
        this.wake = () => {
          clearTimeout(timer);
          done();
        };
      });
      this.wake = null;
    }
  }

  async roundtrip(timeoutMs) {
    let done = false;
    const callback = this.newId(() => {
      done = true;
    });
    this.send(1, 0, [callback]);
    await this.until(() => done, timeoutMs, "a Wayland roundtrip");
    this.handlers.delete(callback);
  }

  bind(registry, name, version) {
    const global = this.globals.get(name);
    if (!global) throw new Error(`the compositor offers no ${name}`);
    const id = this.newId();
    this.send(registry, 0, [global.name, name, Math.min(version, global.version), id]);
    return id;
  }
}

export const VIRTUAL_POINTER_MANAGER = "zwlr_virtual_pointer_manager_v1";

export async function holdVirtualPointer(sway, { timeoutMs = 10_000 } = {}) {
  const socket = await new Promise((done, fail) => {
    const connection = net.createConnection(join(sway.runtimeDir, sway.name));
    const timer = setTimeout(() => {
      connection.destroy();
      fail(new Error(`could not give the seat a pointer: no connection to ${sway.name} within ${timeoutMs} ms`));
    }, timeoutMs);
    timer.unref();
    connection.once("connect", () => {
      clearTimeout(timer);
      connection.removeListener("error", fail);
      done(connection);
    });
    connection.once("error", (error) => {
      clearTimeout(timer);
      fail(error);
    });
  });
  const wire = new WaylandWire(socket);
  try {
    const registry = wire.newId((opcode, body) => {
      if (opcode !== 0) return;
      const { text, next } = readWaylandString(body, 4);
      if (!wire.globals.has(text)) wire.globals.set(text, { name: body.readUInt32LE(0), version: body.readUInt32LE(next) });
    });
    wire.send(1, 1, [registry]);
    await wire.roundtrip(timeoutMs);
    const seat = wire.bind(registry, "wl_seat", 1);
    const manager = wire.bind(registry, VIRTUAL_POINTER_MANAGER, 1);
    const pointer = wire.newId();
    wire.send(manager, 0, [seat, pointer]);
    await wire.roundtrip(timeoutMs);
    return {
      close() {
        if (!socket.destroyed && !wire.failure) wire.send(pointer, 8);
        socket.end();
        socket.destroy();
      },
    };
  } catch (error) {
    socket.destroy();
    throw new Error(`could not give the seat a pointer: ${error.message}`);
  }
}

export function parsePpm(data) {
  const fields = [];
  let at = 0;
  while (fields.length < 4) {
    while (at < data.length && /\s/.test(String.fromCharCode(data[at]))) at += 1;
    if (data[at] === 0x23) {
      while (at < data.length && data[at] !== 0x0a) at += 1;
      continue;
    }
    const start = at;
    while (at < data.length && !/\s/.test(String.fromCharCode(data[at]))) at += 1;
    if (start === at) throw new Error("the PPM header ends early");
    fields.push(data.toString("latin1", start, at));
  }
  const [magic, width, height, max] = [fields[0], Number(fields[1]), Number(fields[2]), Number(fields[3])];
  if (magic !== "P6" || !Number.isInteger(width) || !Number.isInteger(height) || width <= 0 || height <= 0 || max !== 255) {
    throw new Error(`not an 8-bit binary PPM (${fields.join(" ")})`);
  }
  const pixels = data.subarray(at + 1, at + 1 + width * height * 3);
  if (pixels.length !== width * height * 3) throw new Error(`the PPM holds ${pixels.length} bytes of pixels, not ${width * height * 3}`);
  return { width, height, pixels };
}

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(buffer) {
  let c = 0xffffffff;
  for (const byte of buffer) c = CRC_TABLE[(c ^ byte) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length, 0);
  const body = Buffer.concat([Buffer.from(type, "latin1"), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body), 0);
  return Buffer.concat([length, body, crc]);
}

export function encodePng({ width, height, pixels }) {
  const stride = width * 3;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let row = 0; row < height; row += 1) pixels.copy(raw, row * (stride + 1) + 1, row * stride, (row + 1) * stride);
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), pngChunk("IHDR", header), pngChunk("IDAT", deflateSync(raw)), pngChunk("IEND", Buffer.alloc(0))]);
}

function colourBox({ width, height, pixels }, [r, g, b], tolerance = 8) {
  let count = 0;
  let left = width;
  let top = height;
  let right = -1;
  let bottom = -1;
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      const at = (y * width + x) * 3;
      if (Math.abs(pixels[at] - r) > tolerance || Math.abs(pixels[at + 1] - g) > tolerance || Math.abs(pixels[at + 2] - b) > tolerance) continue;
      count += 1;
      if (x < left) left = x;
      if (x > right) right = x;
      if (y < top) top = y;
      if (y > bottom) bottom = y;
    }
  }
  return count ? { count, x: left, y: top, width: right - left + 1, height: bottom - top + 1 } : { count: 0 };
}

export function findPage(image, viewport) {
  const scale = viewport.scale > 0 ? viewport.scale : 1;
  const want = { width: Math.round(viewport.width * scale), height: Math.round(viewport.height * scale) };
  const page = colourBox(image, PAGE_COLOR);
  const field = colourBox(image, FIELD_COLOR);
  const fail = (why) => ({ ok: false, why, page, field });
  if (!page.count) return fail(`the ${image.width}x${image.height} output shows none of the page's colour, so the page frame is blank`);
  const close = (a, b) => Math.abs(a - b) <= 2;
  if (!close(page.width, want.width) || !close(page.height, want.height)) {
    return fail(`the page's colour spans ${page.width}x${page.height} at (${page.x},${page.y}), not the ${want.width}x${want.height} viewport the page reported`);
  }
  const solid = (page.count + field.count) / (page.width * page.height);
  if (solid < 0.98) return fail(`the page's colour covers only ${(solid * 100).toFixed(1)}% of its ${page.width}x${page.height} viewport at (${page.x},${page.y})`);
  const expected = { x: page.x + Math.round(FIELD_BOX.x * scale), y: page.y + Math.round(FIELD_BOX.y * scale), width: Math.round(FIELD_BOX.width * scale), height: Math.round(FIELD_BOX.height * scale) };
  if (!field.count || !["x", "y", "width", "height"].every((key) => close(field[key], expected[key]))) {
    const seen = field.count ? `${field.width}x${field.height} at (${field.x},${field.y})` : "nowhere";
    return fail(`the page's field is ${seen}, not ${expected.width}x${expected.height} at (${expected.x},${expected.y})`);
  }
  return { ok: true, page, field, solid };
}

export function pageBackAt(image, viewport, page) {
  const frame = findPage(image, viewport);
  if (!frame.ok) return frame;
  const shown = frame.page;
  if (Math.abs(shown.x - page.x) <= 2 && Math.abs(shown.y - page.y) <= 2) return frame;
  return { ...frame, ok: false, why: `the page shows at (${shown.x},${shown.y}), not back at (${page.x},${page.y})` };
}

export function pageShare({ width, pixels }, box, [r, g, b] = PAGE_COLOR, tolerance = 8) {
  let page = 0;
  let total = 0;
  for (let y = box.y; y < box.y + box.height; y += 1) {
    for (let x = box.x; x < box.x + box.width; x += 1) {
      const at = (y * width + x) * 3;
      total += 1;
      if (Math.abs(pixels[at] - r) <= tolerance && Math.abs(pixels[at + 1] - g) <= tolerance && Math.abs(pixels[at + 2] - b) <= tolerance) page += 1;
    }
  }
  return total ? page / total : 0;
}

export function menuBoxOverPage(page, scale) {
  const unit = (points) => Math.round(points * scale);
  const cursor = { x: page.x - unit(24), y: page.y + unit(160) };
  return { cursor, box: { x: page.x + unit(8), y: cursor.y + unit(16), width: unit(60), height: unit(100) } };
}

export function coveredPagePixels({ width, pixels }, page, colours = [PAGE_COLOR, FIELD_COLOR], tolerance = 8) {
  let covered = 0;
  for (let y = page.y; y < page.y + page.height; y += 1) {
    for (let x = page.x; x < page.x + page.width; x += 1) {
      const at = (y * width + x) * 3;
      const shown = colours.some(([r, g, b]) => Math.abs(pixels[at] - r) <= tolerance && Math.abs(pixels[at + 1] - g) <= tolerance && Math.abs(pixels[at + 2] - b) <= tolerance);
      if (!shown) covered += 1;
    }
  }
  return covered;
}

export const COMMAND_BAR_MIN_POINTS = 20_000;

export const GRAIN_MIN_TEXTURE = 2;

export function grainLook(grain) {
  const color = { a: 1, r: 0.62, g: 0.66, b: 0.74 };
  return {
    angle: 90, grain, intensity: 1, mode: "light", texture: "grain", translucency: 0,
    stops: [{ color, x: 0.1, y: 0.5 }, { color, x: 0.9, y: 0.5 }],
  };
}

export function sidebarGrainBox(page, scale) {
  const unit = (points) => Math.round(points * scale);
  const x = unit(12);
  return { x, y: page.y + Math.round(page.height * 0.5), width: Math.max(1, page.x - unit(12) - x), height: Math.round(page.height * 0.3) };
}

export function texture({ width, pixels }, box) {
  let change = 0;
  let pairs = 0;
  for (let y = box.y; y < box.y + box.height; y += 1) {
    for (let x = box.x; x + 1 < box.x + box.width; x += 1) {
      const at = (y * width + x) * 3;
      for (let channel = 0; channel < 3; channel += 1) change += Math.abs(pixels[at + channel] - pixels[at + 3 + channel]);
      pairs += 3;
    }
  }
  return pairs ? change / pairs : 0;
}

export const ESCAPE_KEYS = ["-k", "Escape"];
export const FULL_SCREEN_KEYS = ["-k", "Return", "-"];

export function fillsOutput(viewport, output) {
  if (!viewport || !output) return false;
  return Math.round(viewport.width * viewport.scale) === output.width && Math.round(viewport.height * viewport.scale) === output.height;
}

export function sameViewport(a, b) {
  return Boolean(a && b) && a.width === b.width && a.height === b.height;
}

export function libwaylandPaths(maps) {
  const paths = new Set();
  for (const line of maps.split("\n")) {
    const match = /^\S+\s+\S+\s+\S+\s+\S+\s+\d+\s+(\/.*)$/.exec(line);
    if (!match) continue;
    const path = match[1].replace(/ \(deleted\)$/, "");
    if (/^libwayland-client\.so(\.|$)/.test(basename(path))) paths.add(path);
  }
  return [...paths];
}

function readProc(procRoot, pid, name, resolveLink = false) {
  try {
    return resolveLink ? realpathSync(join(procRoot, String(pid), name)) : readFileSync(join(procRoot, String(pid), name), "utf8");
  } catch {
    return null;
  }
}

export function checkWaylandMappings({ pids, procRoot = "/proc", chrome, library }) {
  const chromePath = realpathSync(chrome);
  const libraryPath = realpathSync(library);
  const rows = [];
  for (const pid of [...new Set(pids)].sort((a, b) => a - b)) {
    const maps = readProc(procRoot, pid, "maps");
    if (maps === null) continue;
    const exe = readProc(procRoot, pid, "exe", true);
    const cmdline = readProc(procRoot, pid, "cmdline") ?? "";
    rows.push({ pid, chrome: exe === chromePath, browser: exe === chromePath && !/(^|[\s\0])--type=/.test(cmdline), mapped: libwaylandPaths(maps) });
  }
  const browsers = rows.filter((row) => row.browser);
  if (browsers.length !== 1) throw new Error(`/proc shows ${browsers.length} browser processes running ${chromePath} among ${rows.length} readable Ardia processes, not 1`);
  const [browser] = browsers;
  if (browser.mapped.length !== 1 || browser.mapped[0] !== libraryPath) {
    throw new Error(`the browser process ${browser.pid} maps ${browser.mapped.length ? browser.mapped.join(", ") : "no libwayland-client"}, not only the packaged ${libraryPath}`);
  }
  const strays = rows.filter((row) => row.chrome && row.mapped.some((path) => path !== libraryPath));
  if (strays.length) throw new Error(`chrome process ${strays[0].pid} maps ${strays[0].mapped.join(", ")}, not only the packaged ${libraryPath}`);
  return { browser, mapping: rows.filter((row) => row.mapped.length) };
}

async function waitUntil(test, timeoutMs, what, exited, now = Date.now) {
  const deadline = now() + timeoutMs;
  for (;;) {
    const found = test();
    if (found) return found;
    const exit = exited();
    if (exit) throw new Error(`Ardia exited early (code=${exit.code}, signal=${exit.signal}) while waiting for ${what}`);
    if (now() >= deadline) throw new Error(`timed out after ${timeoutMs} ms waiting for ${what}`);
    await waitTick(100);
  }
}

export const NEW_TAB_KEYS = ["-M", "ctrl", "-k", "t", "-m", "ctrl"];

export function typingProblem(values, text) {
  let before = "";
  for (const [index, value] of values.entries()) {
    const at = `input event ${index + 1} of ${values.length}`;
    if (!text.startsWith(value)) return `wtype typed '${text}', but ${at} held '${value}'`;
    if (value.length <= before.length) return `wtype typed '${text}', but ${at} held '${value}' after '${before}', with no new character`;
    before = value;
  }
  return before === text ? null : `wtype typed '${text}', but the last input event held '${before}'`;
}

export const PAGE_TYPING_KEYS = ["-k", "Shift_L", "-s", "200", "-d", "30", TYPED_TEXT, "-"];

const SWAY_VIEW_TYPES = new Set(["con", "floating_con"]);

export function focusedSwayView(tree) {
  const pending = tree && typeof tree === "object" ? [tree] : [];
  while (pending.length) {
    const node = pending.pop();
    if (node.focused === true && SWAY_VIEW_TYPES.has(node.type) && Number.isInteger(node.pid) && node.pid > 0) {
      return { pid: node.pid, appId: node.app_id ?? node.window_properties?.class ?? null, name: node.name ?? null };
    }
    for (const child of [...(node.nodes ?? []), ...(node.floating_nodes ?? [])]) if (child && typeof child === "object") pending.push(child);
  }
  return null;
}

export function swayViewState(tree, appId = "ardia") {
  const pending = tree && typeof tree === "object" ? [tree] : [];
  while (pending.length) {
    const node = pending.pop();
    if (SWAY_VIEW_TYPES.has(node.type) && (node.app_id ?? node.window_properties?.class) === appId) {
      return { fullscreen: node.fullscreen_mode ?? null, focused: node.focused === true, width: node.rect?.width ?? null, height: node.rect?.height ?? null };
    }
    for (const child of [...(node.nodes ?? []), ...(node.floating_nodes ?? [])]) if (child && typeof child === "object") pending.push(child);
  }
  return null;
}

export function fullScreenTrail(fullscreen, ready) {
  const at = (event) => (Number.isFinite(Number(event.t)) && event.t !== undefined ? `@${event.t}ms` : "");
  const steps = [
    ...fullscreen.map((event) => ({ seq: event.seq, text: `fullscreen ${event.on}${event.reason ? ` (${event.reason})` : ""}${at(event)}` })),
    ...ready.map((event) => ({ seq: event.seq, text: `viewport ${event.width}x${event.height}${at(event)}` })),
  ].sort((a, b) => a.seq - b.seq);
  return steps.length ? steps.map((step) => step.text).join(" -> ") : "no page events";
}

function describeSwayFocus(tree) {
  const pending = tree && typeof tree === "object" ? [tree] : [];
  while (pending.length) {
    const node = pending.pop();
    if (node.focused === true) return `focus is on the ${node.type ?? "unknown"} '${node.name ?? ""}', not on a window`;
    for (const child of [...(node.nodes ?? []), ...(node.floating_nodes ?? [])]) if (child && typeof child === "object") pending.push(child);
  }
  return "nothing is focused";
}

const monotonicClock = () => performance.now();

export async function waitForSwayFocusedView({ sway, exited, timeoutMs, swaymsg = "swaymsg", clock = monotonicClock }) {
  const env = clientEnv(sway);
  const deadline = clock() + timeoutMs;
  let last = "swaymsg listed no tree yet";
  for (;;) {
    const exit = exited();
    if (exit) throw new Error(`Ardia exited early (code=${exit.code}, signal=${exit.signal}) while waiting for sway to focus its window`);
    try {
      const listed = await runTool(swaymsg, ["-s", sway.ipc, "-t", "get_tree", "-r"], env, "swaymsg", 5_000);
      let tree = null;
      try {
        tree = JSON.parse(listed);
      } catch {
        last = `swaymsg listed a tree that is not JSON: ${listed.trim().slice(0, 200)}`;
      }
      if (tree) {
        const view = focusedSwayView(tree);
        if (view?.appId === "ardia") return view;
        last = view ? `focus is on pid ${view.pid}, app_id ${view.appId}` : describeSwayFocus(tree);
      }
    } catch (error) {
      last = error.message.slice(0, 300);
    }
    if (clock() >= deadline) return { missing: `sway focused no Ardia window within ${timeoutMs} ms (${last})` };
    await waitTick(150);
  }
}

function holdVirtualKeyboard(sway, wtype = "wtype") {
  const child = spawn(wtype, ["-"], { env: clientEnv(sway), stdio: ["pipe", "ignore", "pipe"] });
  let failure;
  let stderr = "";
  child.stderr.setEncoding("utf8");
  child.stderr.on("data", (chunk) => { stderr += chunk; });
  child.on("error", (error) => { failure = error; });
  const stopped = new Promise((resolve) => child.once("close", resolve));
  return {
    check() {
      if (failure) throw failure;
      if (child.exitCode !== null || child.signalCode !== null) throw new Error(`wtype released the idle keyboard early (${child.signalCode ?? child.exitCode}) ${stderr.trim()}`);
    },
    async close() {
      child.stdin.end();
      const timer = setTimeout(() => child.kill("SIGKILL"), 2_000);
      await stopped;
      clearTimeout(timer);
    },
  };
}

export async function verifyWaylandChromeInput({ sway, keyboardReady, listTabs, exited, results, allowGap = false, tools = {} }) {
  const gap = (reason) => {
    if (!allowGap) throw new Error(`chrome input: ${reason}`);
    results.push(`WARN  chrome input: ${reason} (allowed by --allow-chrome-input-gap)`);
  };
  const timeoutMs = tools.stageTimeoutMs ?? 30_000;
  const now = tools.clock ?? monotonicClock;
  const view = await waitForSwayFocusedView({ sway, exited, timeoutMs, swaymsg: tools.swaymsg, clock: now });
  if (view.missing) return gap(`${view.missing}, so wtype has no window to type Ctrl+T into`);
  results.push(`PASS  chrome input: sway focused Ardia's window (pid ${view.pid}, app_id ${view.appId}) before any key was typed`);
  const readyDeadline = now() + timeoutMs;
  while (!keyboardReady()) {
    const exit = exited();
    if (exit) throw new Error(`Ardia exited (code=${exit.code}) while waiting for GPUI keyboard focus`);
    if (now() >= readyDeadline) return gap(`GPUI did not receive modifiers on a focused keyboard within ${timeoutMs} ms, so Ctrl+T was not sent`);
    await waitTick(100);
  }
  results.push("PASS  chrome input: GPUI received modifiers on the focused Wayland keyboard");
  const before = (await listTabs()).length;
  await runTool(tools.wtype ?? "wtype", NEW_TAB_KEYS, clientEnv(sway), "wtype");
  const deadline = now() + (tools.stageTimeoutMs ?? 15_000);
  let count = before;
  for (;;) {
    const exit = exited();
    if (exit) throw new Error(`Ardia exited (code=${exit.code}) while waiting for Ctrl+T to open a tab`);
    const remaining = deadline - now();
    if (remaining <= 0) break;
    try {
      count = (await listTabs(Math.ceil(remaining))).length;
    } catch (error) {
      if (error instanceof ControlReplyTimeout) break;
      throw error;
    }
    if (count > before) break;
    await waitTick(Math.min(150, Math.max(0, deadline - now())));
  }
  if (count <= before) return gap(`wtype typed Ctrl+T into Ardia while no web page was open, but it still has ${count} tab(s) (started with ${before})`);
  results.push(`PASS  chrome input: with no web page open, wtype typed Ctrl+T into Ardia and it opened a tab (${before} -> ${count})`);
}

const positive = (value) => Number.isFinite(value) && value > 0;

export function latestViewport(reports) {
  for (let index = reports.length - 1; index >= 0; index -= 1) {
    const width = Number(reports[index].width);
    const height = Number(reports[index].height);
    const scale = Number(reports[index].scale);
    if (positive(width) && positive(height)) return { width, height, scale: positive(scale) ? scale : 1 };
  }
  return null;
}

const settledKeys = (...keys) => ["-k", "Shift_L", "-s", "200", ...keys, "-s", "200"];
export const CLOSE_TAB_KEYS = settledKeys("-M", "ctrl", "-k", "w", "-m", "ctrl");
export const TYPE_KEYS = settledKeys("-k", "a");

export async function verifyPagesAfterLeavePage({ server, control, locate, click, keys, wheel, exited, results, stageTimeoutMs = 10_000, clock = monotonicClock }) {
  const count = (type, page) => server.events(type, page).length;
  const grows = async (page, type, act, what) => {
    const before = count(type, page);
    await act();
    await waitUntil(() => count(type, page) > before, stageTimeoutMs, `leave page: ${what}`, exited, clock);
  };
  const tabs = async () => control("list_tabs", {});
  const open = async (url, page, what) => {
    let opened;
    await grows(page, "ready", async () => {
      opened = await control("new_tab", { url: `${url}?page=${page}` });
    }, `${what} to load`);
    return opened.tab;
  };
  const kept = (await tabs()).find((tab) => tab.url === server.url)?.id;
  if (!kept) throw new Error("leave page: the smoke page's tab is gone, so there is no other page to check");
  const point = await locate();
  const leaving = await open(server.leaveUrl, "leaving", "the page with a leave handler");
  await grows("leaving", "click", () => click(point), "a click on the page with a leave handler");
  await grows("leaving", "leaveArmed", () => keys(TYPE_KEYS), "typing to install its leave handler");
  await keys(CLOSE_TAB_KEYS);
  const deadline = clock() + stageTimeoutMs;
  while ((await tabs()).some((tab) => tab.id === leaving)) {
    if (clock() >= deadline) throw new Error("leave page: Ctrl+W left the tab with a leave handler open");
    await waitTick(100);
  }
  const takesInput = async (page, what) => {
    await grows(page, "click", () => click(point), `${what} to take a click after a page with a leave handler closed`);
    await grows(page, "input", () => keys(TYPE_KEYS), `${what} to take a key after a page with a leave handler closed`);
    await grows(page, "wheel", () => wheel(point), `${what} to take a wheel event after a page with a leave handler closed`);
  };
  await control("activate_tab", { tab: kept });
  await waitTick(500);
  await takesInput("", "the page open before it");
  await open(server.url, "after", "a new page");
  await takesInput("after", "a page opened afterwards");
  results.push("PASS  leave page: after Ctrl+W closed the tab of a page with a leave handler, the page open before it and one opened afterwards both took a click, a key and a wheel event");
}

export async function verifyWaylandPage({ sway, server, outRoot, runtime, pids, exited, results, setSettings = async () => {}, setLook = async () => {}, tools = {} }) {
  const env = clientEnv(sway);
  const clock = tools.clock ?? monotonicClock;
  const swaymsg = (...args) => runTool(tools.swaymsg ?? "swaymsg", ["-s", sway.ipc, ...args], env, "swaymsg");
  await waitUntil(() => latestViewport(server.events("ready")), 20_000, "the smoke page to report a valid layout", exited, clock);
  const capture = join(sway.runtimeDir, "frame.ppm");
  let image = null;
  let frame = { ok: false, why: "grim took no frame" };
  const frameDeadline = clock() + (tools.frameTimeoutMs ?? 20_000);
  while (clock() < frameDeadline) {
    rmSync(capture, { force: true });
    await runTool(tools.grim ?? "grim", ["-t", "ppm", capture], env, "grim");
    image = parsePpm(readFileSync(capture));
    frame = findPage(image, latestViewport(server.events("ready")));
    if (frame.ok) break;
    await waitTick(250);
  }
  if (image) writeFileSync(join(outRoot, "wayland-page.png"), encodePng(image));
  if (!frame.ok) throw new Error(`grim: ${frame.why} (wayland-page.png)`);
  const { page, field } = frame;
  const viewport = latestViewport(server.events("ready"));
  results.push(`PASS  grim: the page's colour pattern fills its ${page.width}x${page.height} viewport at (${page.x},${page.y}) on the ${image.width}x${image.height} output, ${(frame.solid * 100).toFixed(1)}% solid (wayland-page.png)`);

  const pointer = await holdVirtualPointer(sway);
  try {
    const x = field.x + Math.floor(field.width / 2);
    const y = field.y + Math.floor(field.height / 2);
    await swaymsg("seat", "-", "cursor", "set", String(x), String(y));
    await waitTick(150);
    await swaymsg("seat", "-", "cursor", "press", "button1");
    await waitTick(50);
    await swaymsg("seat", "-", "cursor", "release", "button1");
    await waitUntil(() => server.events("click").length > 0, tools.stageTimeoutMs ?? 10_000, "the page to count a click", exited, clock);
    await waitTick(500);
    const clicks = server.events("click").length;
    if (clicks !== 1) throw new Error(`pointer: one swaymsg click at (${x},${y}) reached the page ${clicks} times`);
    results.push(`PASS  pointer: swaymsg clicked the page's field at (${x},${y}) through the seat's cursor and the page counted exactly 1 click`);

    const typed = () => server.events("input").at(-1)?.value;
    const received = (finished) => waitUntil(() => finished() || typed() === TYPED_TEXT || (typed() ?? "").length > TYPED_TEXT.length, tools.stageTimeoutMs ?? 15_000, `the page to see '${TYPED_TEXT}' typed`, exited, clock).catch((error) => {
      throw new Error(`keyboard: ${error.message} (it holds '${typed() ?? ""}')`);
    });
    await runTool(tools.wtype ?? "wtype", PAGE_TYPING_KEYS, env, "wtype", 60_000, received);
    await waitTick(500);
    const inputs = server.events("input");
    if (typed() !== TYPED_TEXT) throw new Error(`keyboard: wtype typed '${TYPED_TEXT}' once, but the field holds '${typed()}'`);
    const typing = typingProblem(inputs.map((event) => event.value ?? ""), TYPED_TEXT);
    if (typing) throw new Error(`keyboard: ${typing}`);
    results.push(`PASS  keyboard: wtype typed '${TYPED_TEXT}' through a virtual keyboard and the focused field holds it exactly once (${inputs.length} input events)`);
    await waitTick(500);
    const settledClicks = server.events("click").length;
    if (settledClicks !== 1) throw new Error(`pointer: one swaymsg click at (${x},${y}) reached the page ${settledClicks} times by the end of the keyboard stage`);
    results.push(`PASS  pointer: the page still counts exactly 1 click after the keyboard stage settled`);

    const windowed = latestViewport(server.events("ready"));
    const fullScreen = () => server.events("fullscreen").at(-1);
    const fullScreenEvidence = async () => {
      let window = "sway listed no Ardia window";
      try {
        const view = swayViewState(JSON.parse(await swaymsg("-t", "get_tree", "-r")));
        if (view) window = `sway holds Ardia's window ${view.fullscreen ? "in" : "out of"} full screen (fullscreen_mode ${view.fullscreen}) at ${view.width}x${view.height}${view.focused ? ", focused" : ", unfocused"}`;
      } catch (error) {
        window = `swaymsg get_tree failed: ${error.message.slice(0, 200)}`;
      }
      return `${window}; page events: ${fullScreenTrail(server.events("fullscreen"), server.events("ready"))}`;
    };
    const settled = (finished) => waitUntil(() => finished() || fullScreen(), tools.stageTimeoutMs ?? 10_000, "the page's requestFullscreen() after Enter in its field to settle", exited, clock).catch(async (error) => {
      throw new Error(`full screen: ${error.message}: no fullscreenchange and no refusal, so the hosted page never took Chromium's full screen (${await fullScreenEvidence()})`);
    });
    await runTool(tools.wtype ?? "wtype", FULL_SCREEN_KEYS, env, "wtype", 30_000, settled);
    const result = fullScreen();
    if (!result) throw new Error("full screen: wtype exited before the page acknowledged Enter");
    if (result.on === "false") throw new Error(`full screen: Enter in the page's field called requestFullscreen(), and the page left full screen at once (${await fullScreenEvidence()})`);
    if (result.on !== "true") throw new Error(`full screen: Enter in the page's field called requestFullscreen(), which was refused (${result.reason ?? result.on}, user activation=${result.active}, focus=${result.focused}) (${await fullScreenEvidence()})`);
    const output = sway.output;
    await waitUntil(() => fullScreen().on === "true" && fillsOutput(latestViewport(server.events("ready")), output), tools.stageTimeoutMs ?? 10_000, `the full-screen page to fill the ${output.width}x${output.height} output`, exited, clock).catch(async (error) => {
      const now = latestViewport(server.events("ready"));
      throw new Error(`full screen: ${error.message}: the page is ${fullScreen().on === "true" ? "in" : "out of"} full screen and its viewport is ${now ? `${now.width}x${now.height}` : "unknown"} (${await fullScreenEvidence()})`);
    });
    if (fullScreen().on !== "true") throw new Error(`full screen: the page left full screen before Escape`);
    results.push(`PASS  full screen: Enter in the page's field called requestFullscreen(), the page went full screen and fills the ${output.width}x${output.height} output`);
    await runTool(tools.wtype ?? "wtype", ESCAPE_KEYS, env, "wtype");
    await waitUntil(() => fullScreen().on === "false" && sameViewport(latestViewport(server.events("ready")), windowed), tools.stageTimeoutMs ?? 10_000, `Escape to leave full screen with the page back at its ${windowed.width}x${windowed.height} viewport`, exited, clock).catch(async (error) => {
      const now = latestViewport(server.events("ready"));
      throw new Error(`full screen: ${error.message}: the page is ${fullScreen().on === "false" ? "out of" : "still in"} full screen at ${now ? `${now.width}x${now.height}` : "an unknown size"} (${await fullScreenEvidence()})`);
    });
    const shoot = async () => {
      rmSync(capture.path, { force: true });
      await runTool(tools.grim ?? "grim", ["-t", "ppm", capture.path], env, "grim");
      return parsePpm(readFileSync(capture.path));
    };
    const capture = async (name) => {
      const shot = await shoot();
      writeFileSync(join(outRoot, name), encodePng(shot));
      return shot;
    };
    capture.path = join(sway.runtimeDir, "menu.ppm");
    let left = null;
    let back = { ok: false, why: "grim took no frame" };
    const backDeadline = clock() + (tools.stageTimeoutMs ?? 10_000);
    while (clock() < backDeadline) {
      left = await shoot();
      back = pageBackAt(left, windowed, page);
      if (back.ok) break;
      const exit = exited();
      if (exit) throw new Error(`Ardia exited early (code=${exit.code}, signal=${exit.signal}) while waiting for the page to show back in place after full screen`);
      await waitTick(100);
    }
    if (left) writeFileSync(join(outRoot, "wayland-fullscreen-left.png"), encodePng(left));
    if (!back.ok) throw new Error(`full screen: the page reported its ${windowed.width}x${windowed.height} viewport after Escape, but the compositor never showed it back at (${page.x},${page.y}): ${back.why} (wayland-fullscreen-left.png)`);
    results.push(`PASS  full screen: Escape left full screen and the page is back at its ${windowed.width}x${windowed.height} viewport, shown again at (${back.page.x},${back.page.y}) (wayland-fullscreen-left.png)`);

    const { cursor, box } = menuBoxOverPage(page, viewport.scale);
    await swaymsg("seat", "-", "cursor", "set", String(cursor.x), String(cursor.y));
    await waitTick(150);
    await swaymsg("seat", "-", "cursor", "press", "button3");
    await waitTick(50);
    await swaymsg("seat", "-", "cursor", "release", "button3");
    let covered = 0;
    const menuDeadline = clock() + (tools.stageTimeoutMs ?? 5_000);
    while (clock() < menuDeadline) {
      covered = 1 - pageShare(await capture("wayland-menu.png"), box);
      if (covered >= 0.9) break;
      await waitTick(200);
    }
    if (covered < 0.9) throw new Error(`menu: a right-click on the sidebar at (${cursor.x},${cursor.y}) opened no menu over the page: only ${(covered * 100).toFixed(1)}% of the ${box.width}x${box.height} box at (${box.x},${box.y}) isn't the page (wayland-menu.png)`);
    results.push(`PASS  menu: the sidebar's context menu draws over the page, covering ${(covered * 100).toFixed(1)}% of the ${box.width}x${box.height} box at (${box.x},${box.y}) (wayland-menu.png)`);
    await runTool(tools.wtype ?? "wtype", ESCAPE_KEYS, env, "wtype");
    let shown = 0;
    const closeDeadline = clock() + (tools.stageTimeoutMs ?? 5_000);
    while (clock() < closeDeadline) {
      shown = pageShare(await capture("wayland-menu-closed.png"), box);
      if (shown >= 0.98) break;
      await waitTick(200);
    }
    if (shown < 0.98) throw new Error(`menu: after Escape only ${(shown * 100).toFixed(1)}% of the box at (${box.x},${box.y}) shows the page again (wayland-menu-closed.png)`);
    results.push(`PASS  menu: Escape closed it and the page shows through the whole box again (wayland-menu-closed.png)`);
    const clicksAfterMenu = server.events("click").length;
    if (clicksAfterMenu !== 1) throw new Error(`menu: opening and closing the sidebar menu reached the page: it now counts ${clicksAfterMenu} clicks`);

    await setSettings({ newTabOpens: "commandBar" });
    const inputsBeforeBar = server.events("input").length;
    await runTool(tools.wtype ?? "wtype", NEW_TAB_KEYS, env, "wtype");
    const barMinimum = Math.round(COMMAND_BAR_MIN_POINTS * viewport.scale * viewport.scale);
    let barPixels = 0;
    const barDeadline = clock() + (tools.stageTimeoutMs ?? 5_000);
    while (clock() < barDeadline) {
      barPixels = coveredPagePixels(await capture("wayland-command-bar.png"), page);
      if (barPixels >= barMinimum) break;
      await waitTick(200);
    }
    if (barPixels < barMinimum) throw new Error(`command bar: Ctrl+T over the page with New Tab set to the command bar left only ${barPixels} of the page's pixels covered, under the ${barMinimum} the bar draws (wayland-command-bar.png)`);
    results.push(`PASS  command bar: Ctrl+T over the page opened the command bar over it, covering ${barPixels} of the page's pixels (wayland-command-bar.png)`);
    await runTool(tools.wtype ?? "wtype", ESCAPE_KEYS, env, "wtype");
    let leftCovered = barPixels;
    const barCloseDeadline = clock() + (tools.stageTimeoutMs ?? 5_000);
    while (clock() < barCloseDeadline) {
      leftCovered = coveredPagePixels(await capture("wayland-command-bar-closed.png"), page);
      if (leftCovered <= page.width * page.height * 0.02) break;
      await waitTick(200);
    }
    if (leftCovered > page.width * page.height * 0.02) throw new Error(`command bar: after Escape ${leftCovered} of the page's pixels are still covered (wayland-command-bar-closed.png)`);
    results.push(`PASS  command bar: Escape closed it and the page shows whole again (wayland-command-bar-closed.png)`);
    if (server.events("input").length !== inputsBeforeBar) throw new Error(`command bar: Ctrl+T and Escape reached the page's field`);

    const grainBox = sidebarGrainBox(page, viewport.scale);
    const settle = async (name, done) => {
      const deadline = clock() + (tools.grainTimeoutMs ?? tools.stageTimeoutMs ?? 5_000);
      for (;;) {
        const measured = texture(await capture(name), grainBox);
        if (done(measured) || clock() >= deadline) return measured;
        await waitTick(200);
      }
    };
    await setLook(grainLook(1));
    const grainy = await settle("wayland-sidebar-grain.png", (measured) => measured >= GRAIN_MIN_TEXTURE);
    await setLook(grainLook(0));
    const flat = await settle("wayland-sidebar-flat.png", (measured) => measured < GRAIN_MIN_TEXTURE);
    const where = `the ${grainBox.width}x${grainBox.height} sidebar box at (${grainBox.x},${grainBox.y})`;
    if (flat >= GRAIN_MIN_TEXTURE) throw new Error(`grain: a theme with grain 0 left ${where} at ${flat.toFixed(2)} levels between neighbouring pixels, not under the ${GRAIN_MIN_TEXTURE} of a smooth fill (wayland-sidebar-flat.png)`);
    if (grainy - flat < GRAIN_MIN_TEXTURE) throw new Error(`grain: a theme with grain 1 left ${where} at ${grainy.toFixed(2)} levels between neighbouring pixels, against ${flat.toFixed(2)} at grain 0, under the ${GRAIN_MIN_TEXTURE} more the grain draws (wayland-sidebar-flat.png, wayland-sidebar-grain.png)`);
    results.push(`PASS  grain: a theme with grain 1 textures ${where} at ${grainy.toFixed(2)} levels between neighbouring pixels, against ${flat.toFixed(2)} at grain 0 (wayland-sidebar-flat.png, wayland-sidebar-grain.png)`);
  } finally {
    pointer.close();
  }

  const library = join(runtime, SHARED_WAYLAND_LIBRARY);
  const { browser, mapping } = checkWaylandMappings({ pids: pids(), procRoot: tools.procRoot ?? "/proc", chrome: browserIn(runtime) ?? join(runtime, BUILT_BROWSER), library });
  results.push(`PASS  /proc maps: the browser process ${browser.pid} maps only the packaged ${SHARED_WAYLAND_LIBRARY} (${mapping.length} Ardia processes map a libwayland-client, all chrome ones this copy)`);
}

export const RECORDINGS = { wayland: "wayland-smoke.mp4", x11: "x11-smoke.mp4" };
export const RECORDER_LOG = "recorder.log";
export const RECORDER_START_MS = 10_000;
const RECORDER_POLL_MS = 20;
export const RECORDER_STOP_MS = 15_000;

export function onPath(command, path = process.env.PATH ?? "") {
  const candidates = command.includes("/") ? [command] : path.split(":").filter(Boolean).map((dir) => join(dir, command));
  return (
    candidates.find((candidate) => {
      try {
        accessSync(candidate, constants.X_OK);
        return statSync(candidate).isFile();
      } catch {
        return false;
      }
    }) ?? null
  );
}

export function recorderCommand({ wayland = null, display = null, size = null, file, wfRecorder = "wf-recorder", ffmpeg = "ffmpeg" }) {
  if (wayland) return { tool: wfRecorder, args: ["-D", "-r", "30", "-x", "yuv420p", "-c", "libx264", "-p", "preset=ultrafast", "-o", wayland.output, "-f", file] };
  if (!display) throw new Error("recording: no X display to record");
  const videoSize = size ? ["-video_size", `${size.width}x${size.height}`] : [];
  return {
    tool: ffmpeg,
    args: ["-nostdin", "-hide_banner", "-loglevel", "warning", "-y", "-f", "x11grab", "-framerate", "30", ...videoSize, "-i", display, "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", file],
  };
}

export function mp4Atoms(path) {
  const fd = openSync(path, "r");
  try {
    const size = fstatSync(fd).size;
    const atoms = [];
    const head = Buffer.alloc(16);
    let at = 0;
    while (at + 8 <= size) {
      const read = readSync(fd, head, 0, head.length, at);
      const type = head.toString("latin1", 4, 8);
      let length = head.readUInt32BE(0);
      let header = 8;
      if (length === 1) {
        if (read < 16) return { size, atoms, broken: `the ${type} atom at byte ${at} ends inside its header` };
        length = Number(head.readBigUInt64BE(8));
        header = 16;
      } else if (length === 0) {
        length = size - at;
      }
      if (length < header || at + length > size) return { size, atoms, broken: `the ${type} atom at byte ${at} claims ${length} bytes, past the file's ${size}` };
      atoms.push({ type, size: length, body: length - header });
      at += length;
    }
    return { size, atoms, broken: at === size ? null : `${size - at} stray bytes follow the last atom` };
  } finally {
    closeSync(fd);
  }
}

export function mp4Verdict(path) {
  const name = basename(path);
  let found;
  try {
    found = mp4Atoms(path);
  } catch (error) {
    return { ok: false, why: error.code === "ENOENT" ? `${name} was never written` : `${name} could not be read: ${error.message}` };
  }
  const { size, atoms, broken } = found;
  if (!size) return { ok: false, size, why: `${name} is empty` };
  if (broken) return { ok: false, size, why: `${name} is cut short: ${broken}` };
  const types = atoms.map((atom) => atom.type);
  if (types[0] !== "ftyp") return { ok: false, size, why: `${name} does not start with an ftyp atom (${types.join(", ") || "no atoms"})` };
  if (!atoms.some((atom) => atom.type === "mdat" && atom.body > 0)) return { ok: false, size, why: `${name} holds no video data (${types.join(", ")})` };
  if (!types.includes("moov")) return { ok: false, size, why: `${name} has no moov atom, so the recorder never finalized it (${types.join(", ")})` };
  return { ok: true, size, atoms: types };
}

export function within(promise, ms) {
  let timer;
  const expired = new Promise((settle) => {
    timer = setTimeout(settle, ms);
  });
  return Promise.race([promise, expired]).finally(() => clearTimeout(timer));
}

function logTail(path) {
  try {
    const tail = readFileSync(path, "utf8").trim().split(/\r?\n/).filter(Boolean).slice(-3).join(" | ");
    return tail ? `: ${tail}` : "";
  } catch {
    return "";
  }
}

export async function startRecorder({ tool, args, env, file, log, startMs = RECORDER_START_MS, stopMs = RECORDER_STOP_MS, onSpawn = () => {} }) {
  rmSync(file, { force: true });
  const name = basename(tool);
  const fd = openSync(log, "w");
  let proc;
  try {
    proc = spawn(tool, args, { env, stdio: ["ignore", fd, fd] });
  } finally {
    closeSync(fd);
  }
  let exitInfo = null;
  const ended = new Promise((settle) => {
    proc.on("exit", (code, signal) => {
      exitInfo ??= { code, signal };
      settle();
    });
    proc.on("error", (error) => {
      exitInfo ??= { code: null, signal: null, error };
      settle();
    });
  });
  const describe = () => (exitInfo.error ? exitInfo.error.message : `code=${exitInfo.code}, signal=${exitInfo.signal}`);
  let stopping = null;
  const stop = (graceMs = RECORDER_STOP_MS) =>
    (stopping ??= (async () => {
      if (exitInfo) return { early: true, why: describe() };
      proc.kill("SIGINT");
      await within(ended, graceMs);
      if (exitInfo) return { early: false, killed: false };
      proc.kill("SIGKILL");
      await within(ended, 5_000);
      return { early: false, killed: true };
    })());
  const recording = { name, file, log, stop };
  onSpawn(recording);
  const deadline = Date.now() + startMs;
  while (!exitInfo && !stopping && !existsSync(file) && Date.now() < deadline) await within(ended, RECORDER_POLL_MS);
  if (stopping) return recording;
  if (exitInfo) throw new Error(`recording: ${name} stopped before it started recording (${describe()})${logTail(log)}`);
  if (existsSync(file)) return recording;
  await stop(stopMs);
  throw new Error(`recording: ${name} did not open ${basename(file)} within ${startMs / 1000} s of starting (${RECORDER_LOG}${logTail(log)})`);
}

export async function finishRecording(recording, { strict, graceMs = RECORDER_STOP_MS } = {}) {
  const stopped = await recording.stop(graceMs);
  const file = basename(recording.file);
  const verdict = mp4Verdict(recording.file);
  const problem = stopped.early
    ? `${recording.name} stopped on its own before the smoke finished (${stopped.why})`
    : stopped.killed
      ? `${recording.name} did not finish ${file} within ${graceMs / 1000} s of SIGINT and was killed`
      : verdict.ok
        ? null
        : verdict.why;
  if (!problem) return `${strict ? "PASS" : "INFO"}  recording: ${recording.name} saved ${file} (${Math.ceil(verdict.size / 1024)} KB: ${verdict.atoms.join(", ")})`;
  const message = `recording: ${problem} (${RECORDER_LOG}${logTail(recording.log)})`;
  if (strict) throw new Error(message);
  return `INFO  ${message}${verdict.ok ? `; ${file} still holds ${Math.ceil(verdict.size / 1024)} KB` : ""}`;
}

export function recordingSlot(results, graceMs = RECORDER_STOP_MS) {
  let held = null;
  let settling = null;
  return {
    hold(handle) {
      held = handle;
    },
    release(handle) {
      if (held === handle) held = null;
    },
    async settle(strict) {
      if (!held) {
        if (settling) await settling;
        return;
      }
      const finished = held;
      held = null;
      settling = finishRecording(finished, { strict, graceMs }).then(
        (line) => ({ line }),
        (error) => ({ error }),
      );
      const { line, error } = await settling;
      if (error && strict) throw error;
      results.push(line ?? `INFO  ${error.message}`);
    },
  };
}

export function crashedBeforeSocket(exitInfo) {
  return Boolean(exitInfo && (exitInfo.signal || (exitInfo.code ?? 0) > 128));
}

export function parseProcStat(pid, text) {
  const close = text.lastIndexOf(")");
  if (close < 0) return null;
  const fields = text.slice(close + 2).trim().split(/\s+/);
  if (fields.length < 20) return null;
  const [ppid, pgid] = [Number(fields[1]), Number(fields[2])];
  if (![ppid, pgid].every(Number.isInteger)) return null;
  return { pid, ppid, pgid, zombie: fields[0] === "Z" || fields[0] === "X", started: fields[19] };
}

function procTable() {
  const rows = [];
  for (const name of readdirSync("/proc")) {
    if (!/^\d+$/.test(name)) continue;
    try {
      const row = parseProcStat(Number(name), readFileSync(`/proc/${name}/stat`, "latin1"));
      if (row) rows.push(row);
    } catch {}
  }
  return rows;
}

function psTable() {
  const listed = spawnSync("ps", ["-A", "-o", "pid=", "-o", "ppid=", "-o", "pgid=", "-o", "stat=", "-o", "lstart="], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  if (listed.status !== 0) return [];
  const rows = [];
  for (const line of listed.stdout.split("\n")) {
    const parts = line.trim().split(/\s+/);
    if (parts.length < 5) continue;
    const [pid, ppid, pgid] = parts.slice(0, 3).map(Number);
    if (![pid, ppid, pgid].every(Number.isInteger)) continue;
    rows.push({ pid, ppid, pgid, zombie: parts[3].startsWith("Z"), started: parts.slice(4).join(" ") });
  }
  return rows;
}

const HAS_PROC = process.platform === "linux" && existsSync("/proc/self/stat");

export function processTable() {
  return HAS_PROC ? procTable() : psTable();
}

export const RUN_MARKER = "ARDIA_SMOKE_RUN_ID";

export function environMarks(marker) {
  const marks = { marked: new Set(), unmarked: new Set() };
  if (!marker) return marks;
  const needle = `${RUN_MARKER}=${marker}`;
  if (HAS_PROC) {
    for (const name of readdirSync("/proc")) {
      if (!/^\d+$/.test(name) || Number(name) === process.pid) continue;
      let environ;
      try {
        environ = readFileSync(`/proc/${name}/environ`, "latin1");
      } catch {
        continue;
      }
      if (!environ) continue;
      (environ.split("\0").includes(needle) ? marks.marked : marks.unmarked).add(Number(name));
    }
    return marks;
  }
  const listed = spawnSync("ps", ["-E", "-ww", "-A", "-o", "pid=", "-o", "command="], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (listed.status !== 0) return marks;
  for (const line of listed.stdout.split("\n")) {
    const match = /^\s*(\d+)\s(.*)$/.exec(line);
    if (!match || Number(match[1]) === process.pid) continue;
    if (match[2].split(/\s+/).includes(needle)) marks.marked.add(Number(match[1]));
  }
  return marks;
}

export function markedPids(marker) {
  return [...environMarks(marker).marked];
}

export function watchProcessFamily(rootPid, { marker = null, everyMs = 500, table = processTable, marks = environMarks } = {}) {
  const members = new Map();
  const groups = new Set();
  let rows = [];
  let mine;
  let rootSeen = false;
  const note = () => {
    rows = table();
    const byPid = new Map(rows.map((row) => [row.pid, row]));
    mine = byPid.get(process.pid)?.pgid;
    for (const [pid, started] of members) {
      if (byPid.get(pid)?.started !== started) members.delete(pid);
    }
    for (const group of groups) {
      if (!rows.some((row) => row.pgid === group && members.get(row.pid) === row.started)) groups.delete(group);
    }
    const seen = marks(marker);
    const adopt = (row, vouched = false) => {
      if (!row || row.pid === process.pid || members.has(row.pid)) return false;
      if (!vouched && seen.unmarked.has(row.pid)) return false;
      members.set(row.pid, row.started);
      if (row.pgid !== mine && row.pgid > 1) groups.add(row.pgid);
      return true;
    };
    if (!rootSeen && byPid.has(rootPid)) {
      rootSeen = true;
      adopt(byPid.get(rootPid), true);
    }
    for (const pid of seen.marked) adopt(byPid.get(pid), true);
    for (const row of rows) {
      if (groups.has(row.pgid)) adopt(row);
    }
    const children = new Map();
    for (const row of rows) {
      if (!children.has(row.ppid)) children.set(row.ppid, []);
      children.get(row.ppid).push(row);
    }
    const queue = [...members.keys()];
    while (queue.length) {
      for (const row of children.get(queue.shift()) ?? []) {
        if (adopt(row)) queue.push(row.pid);
      }
    }
  };
  note();
  const timer = setInterval(note, everyMs);
  timer.unref();
  const signalled = new Set();
  const livingMembers = () => rows.filter((row) => !row.zombie && members.get(row.pid) === row.started);
  const signal = (name, onlyNew) => {
    const living = livingMembers();
    const reachable = new Set(living.map((row) => row.pgid).filter((group) => groups.has(group)));
    const targets = [
      ...[...reachable].map((group) => [-group, `g${group}`]),
      ...living.map((row) => [row.pid, `p${row.pid}@${row.started}`]),
    ];
    for (const [target, key] of targets) {
      if (onlyNew && signalled.has(key)) continue;
      signalled.add(key);
      try {
        process.kill(target, name);
      } catch {}
    }
  };
  const anyAlive = () => livingMembers().length > 0;
  return {
    note,
    pids() {
      note();
      return livingMembers().map((row) => row.pid);
    },
    async stop(graceMs = 5_000) {
      clearInterval(timer);
      const soft = Date.now() + graceMs;
      const hard = soft + 2_000;
      for (;;) {
        note();
        if (Date.now() > hard) return;
        if (!anyAlive()) {
          note();
          if (!anyAlive()) return;
          continue;
        }
        if (Date.now() < soft) signal("SIGTERM", true);
        else signal("SIGKILL", false);
        await waitTick(Date.now() < soft ? 100 : 50);
      }
    },
  };
}

export async function quitOnceReady(dataDir, { signal = null, until = Date.now() + 150_000 } = {}) {
  const socketPath = join(dataDir, SOCKET_NAME);
  const live = () => !signal?.aborted && Date.now() < until;
  while (live()) {
    if (existsSync(socketPath)) {
      let client = null;
      const abandon = () => client?.close();
      signal?.addEventListener("abort", abandon, { once: true });
      try {
        client = await tryConnectUnix(socketPath);
        if (!live()) return false;
        await client.request(1, "hello", { protocol: CONTROL_PROTOCOL });
        let status = null;
        while (live() && !statusReady(status)) {
          status = await client.request(2, "status", {});
          if (!statusReady(status)) await waitTick(250);
        }
        if (!live() || !statusReady(status)) return false;
        await client.request(3, "quit", {});
        return true;
      } catch {
      } finally {
        signal?.removeEventListener("abort", abandon);
        client?.close();
      }
    }
    await waitTick(250);
  }
  return false;
}

export function captureBacktrace(launch, debuggerPath, outRoot, deadline = 180_000, drive = null, onFamily = null) {
  const [command, args] = backtraceCommand({ debuggerPath, launcher: launch.launcher, args: launch.args, xvfb: launch.xvfb, compositor: launch.compositor });
  return new Promise((resolvePromise) => {
    let text = "";
    let settled = false;
    let stopping = null;
    const driver = new AbortController();
    let driving = Promise.resolve();
    const child = spawn(command, args, { cwd: launch.cwd, env: launch.env, detached: true, stdio: ["ignore", "pipe", "pipe"] });
    const family = child.pid ? watchProcessFamily(child.pid, { marker: launch.env?.[RUN_MARKER] }) : null;
    if (family) onFamily?.(family);
    const drained = Promise.all([once(child.stdout, "close"), once(child.stderr, "close")]).catch(() => {});
    const finish = (lines) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolvePromise(lines);
    };
    const report = () => {
      const lines = [];
      try {
        writeFileSync(join(outRoot, "crash-backtrace.log"), text, "utf8");
      } catch (error) {
        lines.push(`INFO  could not write crash-backtrace.log: ${error.message}`);
      }
      const frames = text.split(/\r?\n/).filter((line) => /^#\d+\s/.test(line)).slice(0, 15);
      if (!frames.length) return [...lines, `INFO  ${debuggerPath} caught no frames of the early exit; its output is in crash-backtrace.log`];
      return [...lines, "INFO  backtrace of the early exit (crash-backtrace.log):", ...frames.map((frame) => `INFO    ${frame.trim()}`)];
    };
    const wrapUp = () => {
      driver.abort();
      stopping ??= Promise.all([driving, family ? family.stop() : null])
        .catch(() => {})
        .then(() => Promise.race([drained, waitTick(500)]))
        .then(() => {
          child.stdout.destroy();
          child.stderr.destroy();
          finish(report());
        });
      return stopping;
    };
    const overdue = () => {
      if (settled) return;
      text += `\n${debuggerPath} ran past its deadline and was stopped\n`;
      wrapUp();
    };
    const timer = typeof deadline === "number" ? setTimeout(overdue, deadline) : null;
    if (timer === null) deadline.then(overdue);
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      text += chunk;
    });
    child.stderr.on("data", (chunk) => {
      text += chunk;
    });
    child.on("error", (error) => {
      driver.abort();
      const lines = [error.code === "ENOENT" ? `INFO  no backtrace: ${error.path ?? command} is not installed` : `INFO  no backtrace: ${error.message}`];
      Promise.all([driving, family ? family.stop() : null])
        .catch(() => {})
        .then(() => finish(lines));
    });
    child.on("exit", () => {
      wrapUp();
    });
    if (drive && child.pid) driving = Promise.resolve().then(() => drive(driver.signal)).catch(() => {});
  });
}

export function isTransientStartupTimeout(error) {
  return Boolean(error && error.code === "failed" && /Ardia didn't answer in time/.test(String(error.message ?? "")));
}

export function statusReady(status) {
  return Boolean(status && status.started === true && typeof status.windows === "number" && status.windows >= 1);
}

export function tabLoaded(tab, url, hits) {
  return Boolean(tab && hits >= 1 && tab.url === url && tab.title === SMOKE_TITLE && tab.loading === false);
}

function runLaunch(command, args, cwd, env, timeoutMs) {
  return new Promise((resolveLaunch) => {
    const child = spawn(command, args, { cwd, env, stdio: ["ignore", "pipe", "pipe"] });
    let output = "";
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => { output += chunk; });
    child.stderr.on("data", (chunk) => { output += chunk; });
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      output += `\n(killed after ${timeoutMs / 1000} s)`;
    }, timeoutMs);
    child.on("error", (error) => {
      clearTimeout(timer);
      resolveLaunch({ code: null, signal: null, output: `${output}${error.message}` });
    });
    child.on("close", (code, signal) => {
      clearTimeout(timer);
      resolveLaunch({ code, signal, output });
    });
  });
}

function waitTick(ms) {
  return new Promise((resolvePromise) => setTimeout(resolvePromise, ms));
}

export function xDisplayOf(environs, inherited = {}) {
  const candidates = [];
  for (const environ of environs) {
    const vars = new Map();
    for (const entry of environ.split("\0")) {
      const at = entry.indexOf("=");
      if (at > 0) vars.set(entry.slice(0, at), entry.slice(at + 1));
    }
    const display = vars.get("DISPLAY");
    if (display) candidates.push({ DISPLAY: display, XAUTHORITY: vars.get("XAUTHORITY") ?? "" });
  }
  const movedDisplay = candidates.find((found) => found.DISPLAY !== inherited.DISPLAY);
  const movedAuthorityOnly = candidates.find((found) => found.XAUTHORITY !== (inherited.XAUTHORITY ?? ""));
  return movedDisplay ?? movedAuthorityOnly ?? null;
}

export function markedEnvirons(marker) {
  const environs = [];
  for (const pid of markedPids(marker)) {
    try {
      environs.push(readFileSync(`/proc/${pid}/environ`, "latin1"));
    } catch {}
  }
  return environs;
}

export function sampleScreenWithX11(display) {
  return JSON.parse(runX11Helper(SCREEN_COLOR, ["--rgb", PAGE_COLOR.join(",")], display));
}

function x11Env(display) {
  if (!display?.DISPLAY) throw new Error("no X display found for Ardia");
  const env = { ...process.env, DISPLAY: display.DISPLAY };
  if (display.XAUTHORITY) env.XAUTHORITY = display.XAUTHORITY;
  return env;
}

function runX11Helper(script, args, display) {
  const env = x11Env(display);
  const res = spawnSync("python3", ["-I", script, "--display", env.DISPLAY, ...args], { encoding: "utf8", env, timeout: 20_000 });
  if (res.error) throw res.error;
  if (res.status !== 0) throw new Error((res.stderr || `${basename(script)} exited ${res.status}`).trim());
  return res.stdout;
}

export function captureX11Frame(display, path) {
  runX11Helper(SCREEN_COLOR, ["--rgb", PAGE_COLOR.join(","), "--ppm", path], display);
  return parsePpm(readFileSync(path));
}

export function clickX11(display, { x, y }, button) {
  runX11Helper(X11_CLICK, ["--at", `${x},${y}`, "--button", String(button)], display);
}

export function pagePressAway(page) {
  return { x: page.x + Math.floor((page.width * 3) / 4), y: page.y + Math.floor((page.height * 3) / 4) };
}

export function keysX11(display, chord) {
  runX11Helper(X11_CLICK, ["--keys", chord], display);
}

export const X11_MENU_SHOTS = { page: "x11-menu-page.png", open: "x11-menu.png", pageClick: "x11-menu-page-click.png" };

export async function verifyX11Menu({ display, server, outRoot, exited, results, tools = {} }) {
  const shoot = tools.capture ?? ((path) => captureX11Frame(display, path));
  const click = tools.click ?? ((point, button) => clickX11(display, point, button));
  const stageMs = tools.stageTimeoutMs ?? 15_000;
  const framePath = join(outRoot, "x11-frame.ppm");
  const capture = async (name) => {
    const shot = await shoot(framePath);
    if (name) writeFileSync(join(outRoot, name), encodePng(shot));
    return shot;
  };
  try {
    const viewport = await waitUntil(() => latestViewport(server.events("ready")), 20_000, "the smoke page to report a valid layout", exited);
    let image = null;
    let frame = { ok: false, why: "screen_color.py took no frame" };
    const frameDeadline = Date.now() + (tools.frameTimeoutMs ?? 20_000);
    while (Date.now() < frameDeadline) {
      image = await capture();
      frame = findPage(image, latestViewport(server.events("ready")));
      if (frame.ok) break;
      await waitTick(250);
    }
    if (!frame.ok) {
      if (image) writeFileSync(join(outRoot, X11_MENU_SHOTS.page), encodePng(image));
      throw new Error(`menu: ${frame.why} (${X11_MENU_SHOTS.page})`);
    }
    const { page } = frame;
    const { cursor, box } = menuBoxOverPage(page, viewport.scale);
    await click(cursor, 3);
    let covered = 0;
    const menuDeadline = Date.now() + stageMs;
    while (Date.now() < menuDeadline) {
      covered = 1 - pageShare(await capture(X11_MENU_SHOTS.open), box);
      if (covered >= 0.9) break;
      await waitTick(200);
    }
    if (covered < 0.9) throw new Error(`menu: a right-click on the sidebar at (${cursor.x},${cursor.y}) opened no menu over the page: only ${(covered * 100).toFixed(1)}% of the ${box.width}x${box.height} box at (${box.x},${box.y}) isn't the page (${X11_MENU_SHOTS.open})`);
    results.push(`PASS  menu: the sidebar's context menu draws over the page on X11, covering ${(covered * 100).toFixed(1)}% of the ${box.width}x${box.height} box at (${box.x},${box.y}) (${X11_MENU_SHOTS.open})`);
    const clicksBefore = server.events("click").length;
    const press = pagePressAway(page);
    await click(press, 1);
    let shown = 0;
    const closeDeadline = Date.now() + stageMs;
    while (Date.now() < closeDeadline) {
      shown = pageShare(await capture(X11_MENU_SHOTS.pageClick), box);
      if (shown >= 0.98) break;
      await waitTick(200);
    }
    if (shown < 0.98) throw new Error(`menu: a click on the page at (${press.x},${press.y}) left the sidebar's menu open: only ${(shown * 100).toFixed(1)}% of the box at (${box.x},${box.y}) shows the page (${X11_MENU_SHOTS.pageClick}, #7595)`);
    await waitTick(300);
    const reached = server.events("click").length - clicksBefore;
    if (reached !== 0) throw new Error(`menu: a click on the page at (${press.x},${press.y}) closed the sidebar's menu, but the page took it too (${reached} more page clicks), so it would press whatever lay under the menu (${X11_MENU_SHOTS.pageClick})`);
    results.push(`PASS  menu: a click on the page at (${press.x},${press.y}) closed it and the page shows through the whole box again, without the page taking that click (${X11_MENU_SHOTS.pageClick})`);
    return { page, scale: viewport.scale };
  } finally {
    rmSync(framePath, { force: true });
  }
}

export const X11_COMMAND_BAR_SHOTS = { open: "x11-command-bar.png", pageClick: "x11-command-bar-page-click.png" };

export async function verifyX11CommandBar({ display, server, outRoot, page, scale, results, setSettings, tools = {} }) {
  const shoot = tools.capture ?? ((path) => captureX11Frame(display, path));
  const click = tools.click ?? ((point, button) => clickX11(display, point, button));
  const keys = tools.keys ?? ((chord) => keysX11(display, chord));
  const stageMs = tools.stageTimeoutMs ?? 15_000;
  const framePath = join(outRoot, "x11-frame.ppm");
  const covered = async (name) => {
    const shot = await shoot(framePath);
    writeFileSync(join(outRoot, name), encodePng(shot));
    return coveredPagePixels(shot, page);
  };
  try {
    await setSettings({ newTabOpens: "commandBar" });
    const inputsBefore = server.events("input").length;
    await keys("ctrl+t");
    const barMinimum = Math.round(COMMAND_BAR_MIN_POINTS * scale * scale);
    let barPixels = 0;
    const openDeadline = Date.now() + stageMs;
    while (Date.now() < openDeadline) {
      barPixels = await covered(X11_COMMAND_BAR_SHOTS.open);
      if (barPixels >= barMinimum) break;
      await waitTick(200);
    }
    if (barPixels < barMinimum) throw new Error(`command bar: Ctrl+T over the page with New Tab set to the command bar left only ${barPixels} of the page's pixels covered on X11, under the ${barMinimum} the bar draws (${X11_COMMAND_BAR_SHOTS.open})`);
    results.push(`PASS  command bar: Ctrl+T over the page opened the command bar over it on X11, covering ${barPixels} of the page's pixels (${X11_COMMAND_BAR_SHOTS.open})`);
    const clicksBefore = server.events("click").length;
    const press = pagePressAway(page);
    await click(press, 1);
    const whole = page.width * page.height * 0.02;
    let left = barPixels;
    const closeDeadline = Date.now() + stageMs;
    while (Date.now() < closeDeadline) {
      left = await covered(X11_COMMAND_BAR_SHOTS.pageClick);
      if (left <= whole) break;
      await waitTick(200);
    }
    if (left > whole) throw new Error(`command bar: a click on the page at (${press.x},${press.y}) left the command bar open: ${left} of the page's pixels are still covered (${X11_COMMAND_BAR_SHOTS.pageClick}, #8942)`);
    const reachedPage = () => server.events("click").length - clicksBefore;
    const receiptDeadline = Date.now() + stageMs;
    while (reachedPage() < 1 && Date.now() < receiptDeadline) await waitTick(100);
    await waitTick(300);
    const reached = reachedPage();
    if (reached !== 1) throw new Error(`command bar: a click on the page at (${press.x},${press.y}) closed the command bar but reached the page ${reached} times, not once`);
    if (server.events("input").length !== inputsBefore) throw new Error(`command bar: Ctrl+T and the click reached the page's field`);
    results.push(`PASS  command bar: a click on the page at (${press.x},${press.y}) closed it and the page shows whole again, and the page took that click once (${X11_COMMAND_BAR_SHOTS.pageClick})`);
  } finally {
    rmSync(framePath, { force: true });
  }
}

export const PROBE_NAME = "Ardia Smoke Probe";
export const PROBE_ICON_COLOR = [0, 255, 0];
export const PROBE_POPUP_COLOR = [0, 255, 255];
export const PROBE_CLICKED_COLOR = [255, 128, 0];
export const PROBE_POPUP_SIZE = { width: 320, height: 240 };
export const PROBE_LOAD_MS = 500;
export const LOAD_EXTENSION_SWITCH = "--disable-features=DisableLoadExtensionCommandLineSwitch";
export const EXTENSION_SETTINGS = { windowButtons: "hidden", addressBarButtons: "always" };

export function writeProbeExtension(dir) {
  const icon = Buffer.alloc(48 * 48 * 3);
  for (let at = 0; at < icon.length; at += 3) icon.set(PROBE_ICON_COLOR, at);
  const files = {
    "manifest.json": JSON.stringify({ manifest_version: 3, name: PROBE_NAME, version: "1.0", action: { default_popup: "popup.html", default_icon: { 32: "icon.png" } }, icons: { 48: "icon.png", 128: "icon.png" } }),
    "icon.png": encodePng({ width: 48, height: 48, pixels: icon }),
    "popup.html": `<!doctype html><html><head><meta charset="utf-8"><style>
html, body { margin: 0; overflow: hidden; }
body { width: 160px; height: 120px; background: rgb(64, 64, 64); }
.loaded body { width: ${PROBE_POPUP_SIZE.width}px; height: ${PROBE_POPUP_SIZE.height}px; background: ${css(PROBE_POPUP_COLOR)}; }
.loaded.clicked body { background: ${css(PROBE_CLICKED_COLOR)}; }
</style></head><body><script src="popup.js"></script></body></html>`,
    "popup.js": `const root = document.documentElement;
setTimeout(() => root.classList.add("loaded"), ${PROBE_LOAD_MS});
document.addEventListener("click", () => (root.classList.contains("clicked") ? window.close() : root.classList.add("clicked")));`,
  };
  for (const [name, body] of Object.entries(files)) writeFileSync(join(dir, name), body);
  return dir;
}

export function siteControlsPoint(page, scale) {
  return { x: page.x + page.width - Math.round(23 * scale), y: page.y - Math.round(21 * scale) };
}

const centre = (box) => ({ x: box.x + Math.floor(box.width / 2), y: box.y + Math.floor(box.height / 2) });
const at = (box) => `${box.width}x${box.height} at (${box.x},${box.y})`;

export function probePopup(image, page, scale, colour = PROBE_POPUP_COLOR) {
  const box = colourBox(image, colour);
  const want = { width: Math.round(PROBE_POPUP_SIZE.width * scale), height: Math.round(PROBE_POPUP_SIZE.height * scale) };
  const near = (a, b) => Math.abs(a - b) <= Math.max(2, Math.round(2 * scale));
  if (!box.count) return { ok: false, why: `none of the popup's ${css(colour)} is on screen` };
  if (!near(box.width, want.width) || !near(box.height, want.height)) return { ok: false, why: `the popup's ${css(colour)} spans ${at(box)}, not the ${want.width}x${want.height} it draws once loaded` };
  const inside = box.x >= page.x && box.y >= page.y && box.x + box.width <= page.x + page.width && box.y + box.height <= page.y + page.height;
  if (!inside) return { ok: false, why: `the popup's ${at(box)} lies outside the page's ${at(page)}, not in a popover over it` };
  return { ok: true, box };
}

export async function verifyExtensionPopup({ viewport, capture, click, control, setSettings, pageClicks, exited, results, where, prefix, tools = {} }) {
  const clock = tools.clock ?? (() => performance.now());
  const wait = tools.wait ?? waitTick;
  const shot = (name) => `${prefix}-extension-${name}.png`;
  const until = async (name, judge, what) => {
    const deadline = clock() + (tools.stageTimeoutMs ?? 15_000);
    for (;;) {
      const exit = exited();
      if (exit) throw new Error(`extension: Ardia exited (code=${exit.code}, signal=${exit.signal}) while waiting for ${what} (${shot(name)})`);
      const verdict = judge(await capture(shot(name)));
      if (verdict.ok || clock() >= deadline) return verdict;
      await wait(200);
    }
  };
  const listed = await control("extensions.list", {});
  const names = Array.isArray(listed) ? listed.map((extension) => extension?.name) : [];
  if (!names.includes(PROBE_NAME)) throw new Error(`extension: the probe loaded with --load-extension is not among the extensions Ardia lists (${names.join(", ") || "none"})`);
  await setSettings(EXTENSION_SETTINGS);
  const shown = await until("page", (image) => findPage(image, viewport()), "the page to show");
  if (!shown.ok) throw new Error(`extension: ${shown.why} (${shot("page")})`);
  const { page } = shown;
  const { scale } = viewport();
  const clicksBefore = pageClicks();
  const site = siteControlsPoint(page, scale);
  await click(site);
  const menu = await until("menu", (image) => {
    const box = colourBox(image, PROBE_ICON_COLOR);
    return box.count >= 100 * scale * scale ? { ok: true, box } : { ok: false, why: `${box.count} pixels of the probe's ${css(PROBE_ICON_COLOR)} icon are on screen` };
  }, "the page menu to list the probe");
  if (!menu.ok) throw new Error(`extension: a click on Site Controls at (${site.x},${site.y}) showed no page menu listing the probe: ${menu.why} (${shot("menu")})`);
  results.push(`PASS  extension: a click on Site Controls at (${site.x},${site.y}) opened the page menu ${where}, listing the probe at (${menu.box.x},${menu.box.y}) (${shot("menu")})`);
  const row = centre(menu.box);
  await click(row);
  const popup = await until("popup", (image) => probePopup(image, page, scale), "the probe's popup");
  if (!popup.ok) throw new Error(`extension: clicking the probe at (${row.x},${row.y}) in the page menu opened no popup ${where}: ${popup.why} (${shot("popup")}, #8400)`);
  results.push(`PASS  extension: clicking it opened its popup ${where}, the ${at(popup.box)} it draws once loaded, over the page (${shot("popup")})`);
  const inside = centre(popup.box);
  await click(inside);
  const clicked = await until("popup-click", (image) => probePopup(image, page, scale, PROBE_CLICKED_COLOR), "the popup to take a click");
  if (!clicked.ok) throw new Error(`extension: a click inside the popup at (${inside.x},${inside.y}) never reached it: ${clicked.why} (${shot("popup-click")})`);
  await click(inside);
  const closed = await until("popup-closed", (image) => {
    const left = colourBox(image, PROBE_POPUP_COLOR).count + colourBox(image, PROBE_CLICKED_COLOR).count;
    const share = pageShare(image, popup.box);
    return { ok: !left && share >= 0.98, why: `${left} pixels of the popup are on screen and ${(share * 100).toFixed(1)}% of its box shows the page` };
  }, "the popup to close itself");
  if (!closed.ok) throw new Error(`extension: a second click in the popup asked it to window.close(), but ${closed.why} (${shot("popup-closed")})`);
  await wait(tools.settleMs ?? 500);
  const exit = exited();
  if (exit) throw new Error(`extension: Ardia exited (code=${exit.code}, signal=${exit.signal}) after the popup closed itself`);
  const status = await control("status", {});
  if (!statusReady(status)) throw new Error(`extension: after the popup closed itself, status reported no started window: ${JSON.stringify(status)}`);
  const reached = pageClicks() - clicksBefore;
  if (reached !== 0) throw new Error(`extension: clicks on Site Controls, the probe and its popup reached the page (${reached} more page clicks)`);
  results.push(`PASS  extension: a click inside the popup reached it, a second one closed it with window.close(), no click reached the page and Ardia keeps running (${shot("popup-click")}, ${shot("popup-closed")})`);
}

export async function waitForPaint(display, sample, deadline) {
  let last = null;
  let lastError = null;
  for (;;) {
    try {
      last = await sample(display);
      lastError = null;
      if (last.matched >= PAINT_MIN_PIXELS) return { painted: true, sample: last, error: null };
    } catch (error) {
      lastError = error;
    }
    if (Date.now() >= deadline) return { painted: false, sample: last, error: last ? null : lastError };
    await waitTick(500);
  }
}

export function paintVerdict(paint, allowUnpainted) {
  if (paint.error) {
    throw new Error(`could not read the X screen to check the page painted: ${paint.error.message} (screen_color.py reads the root window of a rootful X server such as Xvfb or Xorg, not rootless XWayland)`);
  }
  const seen = `${paint.sample.matched} px of rgb(${PAGE_COLOR.join(",")}) on the ${paint.sample.width}x${paint.sample.height} screen`;
  if (paint.painted) return `PASS  page painted -> ${seen}`;
  const missing = `the loaded page never reached the screen: ${seen}, need ${PAINT_MIN_PIXELS}`;
  if (allowUnpainted) return `WARN  ${missing} (allowed by --allow-unpainted)`;
  throw new Error(missing);
}

export async function runSmoke(options) {
  mkdirSync(options.out, { recursive: true });
  const outRoot = resolve(options.out);
  const keptData = join(outRoot, "scratch-data");
  mkdirSync(keptData, { recursive: true });
  const dataDir = mkdtempSync(join(tmpdir(), "ardia-smoke-"));
  const results = [];
  let scratch = null;
  let server = null;
  let proc = null;
  let client = null;
  let stdoutText = "";
  let stderrText = "";
  let exitInfo = null;
  let launch = null;
  let family = null;
  let connected = false;
  let quitSent = false;
  let exited = null;
  let sway = null;
  let keyboard = null;
  let swayStarting = null;
  let swayRuntime = null;
  let probeDir = null;
  const recording = recordingSlot(results, options.recorderStopMs);
  const settleRecording = (strict) => recording.settle(strict);
  const record = async (spec, env) => {
    const file = join(outRoot, spec.wayland ? RECORDINGS.wayland : RECORDINGS.x11);
    const { tool, args } = recorderCommand({ ...spec, file, wfRecorder: options.wfRecorder, ffmpeg: options.ffmpeg });
    let spawned = null;
    try {
      await startRecorder({ tool, args, env, file, log: join(outRoot, RECORDER_LOG), startMs: options.recorderStartMs, stopMs: options.recorderStopMs, onSpawn: (handle) => {
        spawned = handle;
        recording.hold(handle);
      } });
    } catch (error) {
      recording.release(spawned);
      throw error;
    }
  };
  const stdoutPath = join(outRoot, "stdout.log");
  const stderrPath = join(outRoot, "stderr.log");
  const summaryPath = join(outRoot, "smoke-gpui.md");
  const resultsPath = join(outRoot, "results.json");
  let interrupted = false;
  let tornDown = null;
  const teardown = () =>
    (tornDown ??= (async () => {
      try {
        await settleRecording(false);
        if (keyboard) await keyboard.close();
        if (client) client.close();
        if (family) await family.stop();
        if (server) await server.close().catch(() => {});
        try {
          const swayHandle = sway ?? swayStarting;
          if (swayHandle) {
            try {
              writeFileSync(join(outRoot, "sway.log"), swayHandle.log(), "utf8");
            } catch (error) {
              results.push(`INFO  could not write sway.log: ${error.message}`);
            }
            await swayHandle.stop();
          }
        } finally {
          if (swayRuntime) rmSync(swayRuntime, { recursive: true, force: true });
          if (probeDir) rmSync(probeDir, { recursive: true, force: true });
        }
        if (scratch) {
          try {
            rmSync(scratch, { recursive: true, force: true });
          } catch (error) {
            results.push(`INFO  could not remove the unpacked package: ${error.message}`);
          }
        }
        for (const kept of ["logs", "session.json"]) {
          if (!existsSync(join(dataDir, kept))) continue;
          try {
            cpSync(join(dataDir, kept), join(keptData, kept), { recursive: true });
          } catch (error) {
            results.push(`INFO  could not keep ${kept} from the scratch profile: ${error.message}`);
          }
        }
        writeFileSync(stdoutPath, stdoutText, "utf8");
        writeFileSync(stderrPath, stderrText, "utf8");
        const markdown = ["### Linux GPUI smoke", "```", ...results, "```", ""].join("\n");
        writeFileSync(summaryPath, markdown, "utf8");
        writeFileSync(resultsPath, JSON.stringify({ ok: !results.some((line) => line.startsWith("FAIL")), results }, null, 2) + "\n", "utf8");
        for (const line of results) console.log(line);
        const launchLog = join(dataDir, "logs/launch.log");
        if (existsSync(launchLog)) {
          const tail = readFileSync(launchLog, "utf8").split(/\r?\n/).slice(-60);
          if (tail.some(Boolean)) {
            console.log("--- launch.log ---");
            for (const line of tail) console.log(line);
          }
        }
        if (stderrText.trim()) {
          const tail = stderrText.split(/\r?\n/).slice(-60);
          console.log("--- stderr (tail) ---");
          for (const line of tail) console.log(line);
        }
      } finally {
        rmSync(dataDir, { recursive: true, force: true });
      }
    })());
  const stopOn = (signal) => () => {
    if (interrupted) return;
    interrupted = true;
    results.push(`FAIL  interrupted by ${signal}`);
    teardown().finally(() => process.exit(128 + osConstants.signals[signal]));
  };
  const trackFamily = (watched) => {
    family = watched;
    if (interrupted) watched.stop().catch(() => {});
  };
  const onTerminate = stopOn("SIGTERM");
  const onInterrupt = stopOn("SIGINT");
  process.on("SIGTERM", onTerminate);
  process.on("SIGINT", onInterrupt);

  try {
    let layout;
    if (options.pkg) {
      scratch = mkdtempSync(join(tmpdir(), "ardia-gpui-smoke-"));
      layout = unpackPackage(options.pkg, scratch);
    } else {
      layout = resolveAppLayout(options.app);
    }
    const info = checkLayout(layout, { requireUbo: options.requireUbo });
    results.push(`PASS  layout verified (${layout.format}, libardia_app.so present, ubo=${info.hasUbo})`);
    if (options.requireUbo) {
      const unseeded = await blockerSeedProblems(join(layout.runtime, "Resources/Extensions/ublock"));
      if (unseeded.length) throw new Error(`the packaged uBlock Origin is not precompiled, so a new profile's first page waits for it to compile every list: ${unseeded.join("; ")}`);
      results.push("PASS  uBlock Origin ships its precompiled default filters (ardia-seed/storage.json)");
    }

    if (options.layoutOnly) {
      if (options.record) results.push("SKIP  recording -> --layout-only launches nothing to film");
      return { ok: true, results };
    }

    if (options.record) {
      const tool = options.wayland ? (options.wfRecorder ?? "wf-recorder") : (options.ffmpeg ?? "ffmpeg");
      if (!onPath(tool)) throw new Error(`--record needs ${tool}, which is not on PATH (install the ${basename(tool)} package)`);
    }

    if (options.wayland) {
      if (!existsSync(join(layout.runtime, SHARED_WAYLAND_LIBRARY))) {
        throw new Error(`'${layout.runtime}' has no ${SHARED_WAYLAND_LIBRARY}, so this engine can't run pages natively on Wayland`);
      }
      swayRuntime = mkdtempSync(join(tmpdir(), "ardia-sway-"));
      sway = await startSway(swayRuntime, {
        command: options.sway ?? "sway",
        swaymsg: options.swaymsg ?? "swaymsg",
        onSpawn: (handle) => {
          swayStarting = handle;
        },
      });
      results.push(`PASS  headless sway serving ${sway.name} on a ${sway.output.width}x${sway.output.height} output (${sway.output.name ?? "headless"}), with no X display`);
      if (options.record) {
        if (!sway.output.name) throw new Error("recording: sway named no output for wf-recorder to record");
        await record({ wayland: { output: sway.output.name } }, clientEnv(sway));
      }
    }

    seedSession(dataDir);
    server = await startSmokeServer();
    if (sway || options.menu) probeDir = writeProbeExtension(mkdtempSync(join(tmpdir(), "ardia-smoke-probe-")));

    const cdpPort = options.features ? await freePort() : null;
    const baseEnv = { ...process.env, ARDIA_BACKGROUND: "1", ARDIA_DATA_DIR: dataDir, RUST_LOG: "info", [RUN_MARKER]: randomUUID() };
    if (sway) baseEnv.ARDIA_LOG = "info,gpui_wayland_keyboard=debug";
    const { command, args, ardiaArgs, env, xvfb, compositor } = displayLaunch(
      { xvfb: options.xvfb, wayland: sway, noSandbox: options.noSandbox, compositor: options.compositor, remoteDebuggingPort: cdpPort, extensionDir: probeDir },
      layout.launcher,
      baseEnv,
    );

    launch = { launcher: layout.launcher, args: ardiaArgs, env, cwd: layout.runtime, xvfb, compositor };
    proc = spawn(command, args, {
      cwd: layout.runtime,
      env,
      detached: true,
      stdio: ["ignore", "pipe", "pipe"],
    });
    family = proc.pid ? watchProcessFamily(proc.pid, { marker: env[RUN_MARKER] }) : null;
    exited = once(proc, "exit").catch(() => {});
    proc.stdout.setEncoding("utf8");
    proc.stderr.setEncoding("utf8");
    proc.stdout.on("data", (chunk) => {
      stdoutText += chunk;
    });
    proc.stderr.on("data", (chunk) => {
      stderrText += chunk;
    });
    proc.on("exit", (code, signal) => {
      exitInfo = { code, signal };
    });
    proc.on("error", (error) => {
      exitInfo = exitInfo ?? { code: null, signal: null, error };
    });

    const socketPath = join(dataDir, SOCKET_NAME);
    const socketDeadline = Date.now() + options.timeoutSeconds * 1000;
    let lastConnectError = "socket not created";
    while (Date.now() < socketDeadline) {
      if (exitInfo?.error) throw new Error(`Ardia could not be started with ${command}: ${exitInfo.error.message}`);
      if (exitInfo) {
        throw new Error(`Ardia exited early (code=${exitInfo.code}, signal=${exitInfo.signal}) before opening ${SOCKET_NAME}`);
      }
      if (existsSync(socketPath)) {
        try {
          client = await tryConnectUnix(socketPath);
          connected = true;
          break;
        } catch (error) {
          lastConnectError = error.message;
        }
      }
      await waitTick(200);
    }
    if (!client) {
      throw new Error(`Ardia did not expose a GPUI control socket within ${options.timeoutSeconds} s (${lastConnectError})`);
    }
    results.push(`PASS  GPUI libardia_app.so loaded and bound control socket (${SOCKET_NAME})`);

    const xDisplay = () =>
      options.xvfb
        ? xDisplayOf(markedEnvirons(env[RUN_MARKER]), process.env)
        : { DISPLAY: process.env.DISPLAY ?? "", XAUTHORITY: process.env.XAUTHORITY ?? "" };
    if (options.record && !sway) {
      const display = await waitUntil(() => {
        const found = xDisplay();
        return found?.DISPLAY ? found : null;
      }, 10_000, "the X display Ardia runs on, to record it", () => exitInfo).catch((error) => {
        throw exitInfo ? error : new Error(`recording: ${error.message}`);
      });
      const recorderEnv = { ...process.env, DISPLAY: display.DISPLAY };
      if (display.XAUTHORITY) recorderEnv.XAUTHORITY = display.XAUTHORITY;
      await record({ display: display.DISPLAY, size: options.xvfb ? XVFB_SCREEN : null }, recorderEnv);
    }

    let startupId = 1;
    let hello = null;
    const helloDeadline = Date.now() + 30_000;
    while (Date.now() < helloDeadline) {
      if (exitInfo) throw new Error(`Ardia exited early (code=${exitInfo.code}) while waiting for hello`);
      try {
        hello = await client.request(startupId, "hello", { protocol: CONTROL_PROTOCOL });
        startupId += 1;
        break;
      } catch (error) {
        startupId += 1;
        if (!isTransientStartupTimeout(error) || Date.now() >= helloDeadline) throw error;
        await waitTick(250);
      }
    }
    if (!hello) throw new Error("hello did not answer within 30 s");
    if (hello.app !== "Ardia") throw new Error(`hello returned app='${hello.app}', expected Ardia`);
    if (hello.protocol !== CONTROL_PROTOCOL) throw new Error(`hello returned protocol=${hello.protocol}, expected ${CONTROL_PROTOCOL}`);
    if (options.expectedVersion && hello.version !== options.expectedVersion) {
      throw new Error(`hello returned version='${hello.version}', expected '${options.expectedVersion}'`);
    }
    results.push(`PASS  hello -> Ardia ${hello.version} (protocol ${hello.protocol})`);

    let status = null;
    const statusDeadline = Date.now() + 30_000;
    while (Date.now() < statusDeadline) {
      if (exitInfo) throw new Error(`Ardia exited early (code=${exitInfo.code}) while waiting for status`);
      try {
        status = await client.request(startupId, "status", {});
        startupId += 1;
      } catch (error) {
        startupId += 1;
        if (!isTransientStartupTimeout(error) || Date.now() >= statusDeadline) throw error;
        await waitTick(250);
        continue;
      }
      if (statusReady(status)) break;
      await waitTick(250);
    }
    if (!statusReady(status)) {
      throw new Error(`status did not report a started window: ${JSON.stringify(status)}`);
    }
    results.push(`PASS  status -> started=${status.started}, windows=${status.windows}, engine=${status.engine}`);

    let chromeId = 1000;
    if (sway) {
      const keyboardStart = stderrText.length;
      keyboard = holdVirtualKeyboard(sway, options.wtype);
      const keyboardReady = () => {
        keyboard.check();
        return stderrText.includes("focused keyboard received modifiers", keyboardStart);
      };
      const listTabs = async (budget) => {
        chromeId += 1;
        const listed = await client.request(chromeId, "list_tabs", {}, budget);
        if (!Array.isArray(listed)) throw new Error("chrome input: list_tabs did not return a tab list");
        return listed;
      };
      await verifyWaylandChromeInput({ sway, keyboardReady, listTabs, exited: () => exitInfo, results, allowGap: options.allowChromeInputGap, tools: { swaymsg: options.swaymsg, wtype: options.wtype, stageTimeoutMs: options.stageTimeoutMs, clock: options.stageClock } });
    }

    let reqId = Math.max(startupId, 3);
    const opened = await client.request(reqId, "new_tab", { url: server.url });
    reqId += 1;
    if (!opened || !opened.tab) throw new Error("new_tab returned no tab id");

    let loadedTab = null;
    let tabs = [];
    const loadDeadline = Date.now() + 30_000;
    while (Date.now() < loadDeadline) {
      if (exitInfo) throw new Error(`Ardia exited early (code=${exitInfo.code}) while waiting for ${server.url} to load`);
      tabs = await client.request(reqId, "list_tabs", {});
      reqId += 1;
      const tab = Array.isArray(tabs) ? tabs.find((item) => item.id === opened.tab) : null;
      if (tabLoaded(tab, server.url, server.hits())) {
        loadedTab = tab;
        break;
      }
      await waitTick(150);
    }
    if (!loadedTab) {
      const lastTab = Array.isArray(tabs) ? tabs.find((item) => item.id === opened.tab) : null;
      throw new Error(`tab ${opened.tab} did not finish loading ${server.url} (hits=${server.hits()}, tab=${JSON.stringify(lastTab)})`);
    }
    const keepShot = (name, image) => {
      writeFileSync(join(outRoot, name), encodePng(image));
      return image;
    };
    const extensionStage = {
      viewport: () => latestViewport(server.events("ready")),
      control: async (method, params) => client.request(reqId++, method, params),
      pageClicks: () => server.events("click").length,
      exited: () => exitInfo,
      results,
    };
    results.push(`PASS  new_tab + list_tabs -> loaded ${loadedTab.id} (${loadedTab.url}, title='${loadedTab.title}', hits=${server.hits()}, total tabs=${tabs.length})`);

    if (sway) {
      const tools = { swaymsg: options.swaymsg, grim: options.grim, wtype: options.wtype, procRoot: options.procRoot, frameTimeoutMs: options.frameTimeoutMs, stageTimeoutMs: options.stageTimeoutMs, grainTimeoutMs: options.grainTimeoutMs, clock: options.stageClock };
      const setSettings = async (values) => {
        const set = await client.request(reqId, "settings.set", { values });
        reqId += 1;
        return set;
      };
      const setLook = async (theme) => {
        const set = await client.request(reqId, "profiles.setLook", { profile: "default", theme });
        reqId += 1;
        return set;
      };
      keyboard.check();
      await verifyWaylandPage({ sway, server, outRoot, runtime: layout.runtime, pids: () => (family ? family.pids() : []), exited: () => exitInfo, results, setSettings, setLook, tools });
      keyboard.check();
      if (probeDir) {
        const env = clientEnv(sway);
        const seat = (...args) => runTool(options.swaymsg ?? "swaymsg", ["-s", sway.ipc, "seat", "-", "cursor", ...args], env, "swaymsg");
        const frame = join(sway.runtimeDir, "extension.ppm");
        const pointer = await holdVirtualPointer(sway);
        try {
          await verifyExtensionPopup({ ...extensionStage, setSettings, where: "on Wayland", prefix: "wayland", tools,
            capture: async (name) => {
              rmSync(frame, { force: true });
              await runTool(options.grim ?? "grim", ["-t", "ppm", frame], env, "grim");
              return keepShot(name, parsePpm(readFileSync(frame)));
            },
            click: async ({ x, y }) => {
              for (const [args, pause] of [[["set", String(x), String(y)], 150], [["press", "button1"], 50], [["release", "button1"], 0]]) await seat(...args).then(() => waitTick(pause));
            } });
        } finally {
          pointer.close();
        }
        keyboard.check();
      }
      if (options.leavePage === false) results.push("SKIP  leave page: --no-leave-page");
      else if (options.leavePage) {
        const env = clientEnv(sway);
        const cursor = (...args) => runTool(options.swaymsg ?? "swaymsg", ["-s", sway.ipc, "seat", "-", "cursor", ...args], env, "swaymsg");
        const press = async ({ x, y }, button) => {
          for (const args of [["set", String(x), String(y)], ["press", button], ["release", button]]) await cursor(...args).then(() => waitTick(100));
        };
        const frame = join(sway.runtimeDir, "leave.ppm");
        const pointer = await holdVirtualPointer(sway);
        try {
          await verifyPagesAfterLeavePage({ server, control: extensionStage.control, exited: () => exitInfo, results, stageTimeoutMs: options.stageTimeoutMs, clock: options.stageClock,
            locate: async () => {
              rmSync(frame, { force: true });
              await runTool(options.grim ?? "grim", ["-t", "ppm", frame], env, "grim");
              const found = findPage(parsePpm(readFileSync(frame)), latestViewport(server.events("ready")));
              if (!found.ok) throw new Error(`leave page: ${found.why}`);
              return { x: found.field.x + Math.floor(found.field.width / 2), y: found.field.y + Math.floor(found.field.height / 2) };
            },
            click: (point) => press(point, "button1"),
            wheel: (point) => press(point, "button5"),
            keys: (args) => runTool(options.wtype ?? "wtype", args, env, "wtype") });
        } finally {
          pointer.close();
        }
        keyboard.check();
      }
    } else {
      const display = xDisplay();
      const paint = await waitForPaint(display, options.sampleScreen ?? sampleScreenWithX11, Date.now() + (options.paintSeconds ?? 30) * 1000);
      if (exitInfo) throw new Error(`Ardia exited early (code=${exitInfo.code}, signal=${exitInfo.signal}) while the smoke checked its page painted`);
      results.push(paintVerdict(paint, options.allowUnpainted));
      if (options.menu && !paint.painted) results.push("SKIP  menu: the page never reached the screen, so there is no page to open the sidebar's menu over");
      else if (options.menu) {
        const tools = { capture: options.captureX11, click: options.clickX11, keys: options.keysX11, stageTimeoutMs: options.stageTimeoutMs, frameTimeoutMs: options.frameTimeoutMs };
        const shown = await verifyX11Menu({ display, server, outRoot, exited: () => exitInfo, results, tools });
        const setSettings = async (values) => {
          const set = await client.request(reqId, "settings.set", { values });
          reqId += 1;
          return set;
        };
        await verifyX11CommandBar({ display, server, outRoot, page: shown.page, scale: shown.scale, results, setSettings, tools });
        if (probeDir) {
          const frame = join(outRoot, "x11-frame.ppm");
          const shoot = options.captureX11 ?? ((path) => captureX11Frame(display, path));
          const press = options.clickX11 ?? ((point, button) => clickX11(display, point, button));
          try {
            await verifyExtensionPopup({ ...extensionStage, setSettings, where: "on X11", prefix: "x11", tools, capture: async (name) => keepShot(name, await shoot(frame)), click: (point) => press(point, 1) });
          } finally {
            rmSync(frame, { force: true });
          }
        }
      }
    }

    if (options.features) {
      let featureId = 10_000;
      const control = {
        call: (method, params = {}, timeoutMs = 20_000) => {
          featureId += 1;
          return client.request(featureId, method, params, timeoutMs);
        },
      };
      const report = await runFeatureChecks({
        control,
        cdpPort,
        platform: "linux",
        out: join(outRoot, "features"),
        app: layout.runtime,
        expectedVersion: options.expectedVersion,
        known: options.featuresKnown,
      });
      for (const result of report.results) results.push(`${result.status.padEnd(5)} feature ${result.id}: ${result.detail}`);
      if (exitInfo || !report.ok) process.stderr.write(featuresMarkdown(report));
      if (exitInfo) throw new Error(`Ardia exited early (code=${exitInfo.code}, signal=${exitInfo.signal}) during the packaged feature checks`);
      if (!report.ok) throw new Error(`packaged feature checks failed: ${failedFeatures(report.results).map((result) => result.id).join(", ")} (features/features.md)`);
    }

    if (info.handsOff && basename(info.chrome) === PACKAGED_BROWSER) {
      rmSync(join(dataDir, "Chromium", "SingletonSocket"), { force: true });
      const handOff = async (label, url) => {
        const launch = await runLaunch(layout.launcher, [...ardiaArgs, url], layout.runtime, env, 45_000);
        if (launch.code !== 0) throw new Error(`a ${label} exited ${launch.code ?? launch.signal}: ${launch.output.trim().slice(-600)}`);
        if (!launch.output.includes(HAND_OFF_MARKER)) throw new Error(`a ${label} never handed off: ${launch.output.trim().slice(-600)}`);
        const handDeadline = Date.now() + 30_000;
        while (Date.now() < handDeadline) {
          if (exitInfo) throw new Error(`Ardia exited (code=${exitInfo.code}) after a ${label} handed it ${url}`);
          tabs = await client.request(reqId, "list_tabs", {});
          reqId += 1;
          const handed = Array.isArray(tabs) ? tabs.find((item) => item.url === url) : null;
          if (handed) return handed;
          await waitTick(150);
        }
        throw new Error(`a ${label} handed off but ${url} never opened in the running Ardia`);
      };
      const secondUrl = `${server.url}?second-launch`;
      const second = await handOff("second launch with the singleton socket gone", secondUrl);
      results.push(`PASS  second launch with the singleton socket gone -> handed ${secondUrl} to the running Ardia (${second.id}), exit 0`);
      const thirdUrl = `${server.url}?third-launch`;
      const third = await handOff("third launch after the hand-off released the singleton", thirdUrl);
      results.push(`PASS  third launch after the hand-off released the singleton -> handed ${thirdUrl} to the running Ardia (${third.id}), exit 0`);
      const bare = await runLaunch(layout.launcher, ardiaArgs, layout.runtime, env, 45_000);
      if (bare.code !== 0 || !bare.output.includes(HAND_OFF_MARKER)) {
        throw new Error(`a launch without a link after the hand-off released the singleton exited ${bare.code ?? bare.signal}: ${bare.output.trim().slice(-600)}`);
      }
      if (exitInfo) throw new Error(`Ardia exited (code=${exitInfo.code}) after a launch without a link`);
      results.push("PASS  launch without a link after the hand-off released the singleton -> reported the running Ardia, exit 0");
      const headlessArgs = ["--headless=new", `--user-data-dir=${join(dataDir, "Chromium")}`, ...(options.noSandbox ? ["--no-sandbox"] : []), "about:blank"];
      const headless = await runLaunch(info.chrome, headlessArgs, layout.runtime, env, 45_000);
      if (headless.code !== PROFILE_IN_USE_EXIT || !PROFILE_IN_USE_LINE.test(headless.output)) {
        throw new Error(`a headless launch on the running Ardia's profile exited ${headless.code ?? headless.signal} instead of refusing it: ${headless.output.trim().slice(-600)}`);
      }
      if (exitInfo) throw new Error(`Ardia exited (code=${exitInfo.code}) after a headless launch on its profile`);
      results.push(`PASS  headless launch on the running Ardia's profile -> refused with exit ${PROFILE_IN_USE_EXIT}, the running Ardia kept it`);
    } else {
      const why = info.handsOff ? `the browser is named ${basename(info.chrome)}, and Chromium kills a running chrome whose singleton socket is gone` : "the engine has no second-launch hand-off";
      results.push(`SKIP  hand-off launches (second, third, without a link, headless) -> ${why}`);
    }

    await settleRecording(true);

    quitSent = true;
    const quit = await client.request(reqId, "quit", {});
    if (quit?.quitting !== true) throw new Error(`quit did not return quitting=true: ${JSON.stringify(quit)}`);
    client.close();
    client = null;
    const exitDeadline = Date.now() + 30_000;
    while (!exitInfo && Date.now() < exitDeadline) {
      await waitTick(200);
    }
    if (!exitInfo) throw new Error("Ardia did not exit within 30 s after quit");
    if (exitInfo.code !== 0) throw new Error(`Ardia exited with code ${exitInfo.code} (signal=${exitInfo.signal}) after quit`);
    results.push("PASS  quit -> exited cleanly with code 0");

    const launchLog = join(dataDir, "logs/launch.log");
    if (existsSync(launchLog)) {
      const text = readFileSync(launchLog, "utf8");
      if (/app start failed/i.test(text)) throw new Error("launch.log recorded an app start failure");
    }
    results.push("PASS  no app start failure in launch.log");
    if (sway) {
      if (/starting again on X11/.test(stderrText)) throw new Error("the app host fell back to X11 instead of running on Wayland");
      results.push(`PASS  pages ran natively on Wayland (${sway.name})`);
    }
    if (options.launchWork) {
      const skipped = skipReason({ ...options, browser: info.chrome });
      if (skipped) results.push(`SKIP  launch work: ${skipped}`);
      else {
        if (family) await family.stop();
        const lines = await checkLaunchWork({ layout, dataDir, env: process.env, out: outRoot, noSandbox: options.noSandbox, onFamily: trackFamily });
        results.push(...lines);
        if (lines.some((line) => line.startsWith("FAIL"))) throw new Error("this launch does more work before its first window than scripts/linux/launch-work.json allows");
      }
    }
    return { ok: true, results };
  } catch (error) {
    results.push(`FAIL  ${error.message}`);
    await settleRecording(false);
    if (quitSent && exited && !exitInfo) {
      await Promise.race([exited, new Promise((settle) => setTimeout(settle, 10_000).unref())]);
    }
    const afterQuit = launch && connected && quitSent && crashedBeforeSocket(exitInfo);
    const beforeSocket = launch && !connected && crashedBeforeSocket(exitInfo);
    if (!interrupted && (afterQuit || beforeSocket)) {
      if (client) client.close();
      client = null;
      if (family) await family.stop();
      family = null;
      if (interrupted) throw error;
      rmSync(join(dataDir, SOCKET_NAME), { force: true });
      const retry = { ...launch, env: { ...launch.env, [RUN_MARKER]: randomUUID() } };
      if (afterQuit) {
        results.push("INFO  rerunning Ardia under the debugger to catch the crash after quit");
        const until = Date.now() + 240_000;
        results.push(...(await captureBacktrace(retry, options.debugger ?? "gdb", outRoot, 240_000, (signal) => quitOnceReady(dataDir, { signal, until }), trackFamily)));
      } else {
        results.push(...(await captureBacktrace(retry, options.debugger ?? "gdb", outRoot, 180_000, null, trackFamily)));
      }
    }
    throw error;
  } finally {
    await teardown();
    process.off("SIGTERM", onTerminate);
    process.off("SIGINT", onInterrupt);
  }
}

async function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`smoke-gpui.mjs: ${error.message}\n\n${USAGE}`);
    process.exit(64);
  }
  if (options.help) {
    console.log(USAGE);
    return;
  }
  try {
    await runSmoke({ ...options, launchWork: true });
  } catch (error) {
    console.error(`smoke-gpui.mjs: ${error.message}`);
    process.exit(1);
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  await main();
}
