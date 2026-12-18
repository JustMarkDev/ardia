import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { existsSync, lstatSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { createConnection } from "node:net";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { forgetApps } from "./lib/launchservices.mjs";
import { binaryOf, binaryPids, launch, session, sleep } from "./lib/instance.mjs";

const probeSource = fileURLToPath(new URL("./lib/gpui-ux-probe.swift", import.meta.url));
const sidebarWidths = [190, 160];
const idleSettleMs = 45_000;
const idleMs = 12_000;
const windowId = "fixture-window";
const profileId = "fixture-work";
const pageId = "fixture-page";

const exec = (file, args, timeout = 30_000) => execFileSync(file, args, { encoding: "utf8", timeout }).trim();
const point = (node) => ({ x: node.x + node.w / 2, y: node.y + node.h / 2 });
const named = (node, text) => [node.title, node.label, node.value].some((value) => value === text);
const tabsOf = (windows, id) => windows.find((w) => w.id === id)?.tabs ?? [];
const orderedIds = (tabs) => tabs.map((tab) => tab.id).sort();

export function blankFrame(frame) {
  return frame.blank || ["white", "black", "transparent"].find((kind) => frame[kind] >= frame.total * 0.97);
}

function isSettingsWindow(window) {
  return window.title === "Settings" || window.nodes?.some((node) => node.role === "AXWindow" && named(node, "Settings"));
}

export function visibleNamed(nodes, text) {
  return nodes?.find((node) => node.role !== "AXWindow" && named(node, text) && node.w > 0 && node.h > 0);
}

export function sidebarHeaderButtons(nodes, width, tileY) {
  return nodes.filter((node) => node.role === "AXButton" && node.x >= 0 && node.x < width && node.y < tileY && node.w > 0);
}

const sidebarSiteControl = /^(Connection|Site Controls)/;
const sidebarTrailingAction = /^(Copy URL|Bookmark This Page|Edit Bookmark|Remove Bookmark|Share…|Find on Page)(?: \(|$)/;

export function sidebarAddressControls(sidebarButtons) {
  return {
    site: sidebarButtons.find((node) => sidebarSiteControl.test(node.title ?? "")),
    trailing: sidebarButtons.find((node) => sidebarTrailingAction.test(node.title ?? "")),
  };
}

export function mainWindow(windows, expectedFrame = null) {
  const candidates = windows.filter((window) =>
    window.role !== "AXApplication" &&
    window.width > 0 &&
    window.height > 0 &&
    !isSettingsWindow(window),
  );
  if (!candidates.length) return undefined;
  if (expectedFrame) {
    const [, , expectedWidth, expectedHeight] = expectedFrame;
    const matched = candidates.find((window) =>
      Math.abs(window.width - expectedWidth) <= 4 &&
      Math.abs(window.height - expectedHeight) <= 4,
    );
    if (matched) return matched;
  }
  const sized = candidates.filter((window) => window.width >= 400 && window.height >= 300);
  const pool = sized.length ? sized : candidates;
  return pool.reduce((best, candidate) =>
    candidate.width * candidate.height > best.width * best.height ? candidate : best,
  );
}

function colorIn(frame, color) {
  return frame[color] >= frame.total * 0.62;
}

async function until(description, read, timeout = 10_000) {
  const end = performance.now() + timeout;
  do {
    const value = await read();
    if (value) return value;
    await sleep(80);
  } while (performance.now() < end);
  throw new Error(`timed out waiting for ${description}`);
}

const boundsOf = (snapshot) => {
  const nodes = Array.isArray(snapshot) ? snapshot : [snapshot];
  return nodes.length && nodes.every(Boolean) ? nodes.map((node) => [node.x, node.y, node.w, node.h]) : null;
};

const within = (anchor, bounds, tolerance) =>
  anchor.length === bounds.length && anchor.every((box, i) => box.every((edge, j) => Math.abs(edge - bounds[i][j]) <= tolerance));

export async function steady(description, read, { quietMs = 250, timeout = 10_000, tolerance = 1.5, interval = 80, now = () => performance.now(), pause = sleep } = {}) {
  const deadline = now() + timeout;
  let anchor = null;
  while (now() < deadline) {
    const snapshot = await read();
    const at = now();
    if (at > deadline) break;
    const bounds = boundsOf(snapshot);
    if (!bounds) anchor = null;
    else if (!anchor || !within(anchor.bounds, bounds, tolerance)) anchor = { bounds, since: at };
    else if (at - anchor.since >= quietMs) return snapshot;
    const left = deadline - now();
    if (left <= 0) break;
    await pause(Math.min(interval, left));
  }
  throw new Error(`timed out waiting for ${description} to hold still`);
}

async function recordCheck(failures, name, run) {
  try {
    await run();
    console.log(`PASS  ${name}`);
  } catch (error) {
    failures.push(new Error(name, { cause: error }));
    console.error(`FAIL  ${name}: ${error.message}`);
  }
}

function privateRun(parent) {
  const physical = realpathSync(parent);
  const home = realpathSync(homedir());
  assert.ok(physical === home || physical.startsWith(`${home}/`), "use a private scratch folder under your home");
  const socketPath = join(physical, "ux-XXXXXX", "ArdiaControl.sock");
  assert.ok(Buffer.byteLength(socketPath) <= 100, `the control socket path is too long: ${socketPath}`);
  return mkdtempSync(join(physical, "ux-"));
}

export function isGpuiBundle(plist) {
  const executable = exec("plutil", ["-extract", "CFBundleExecutable", "raw", plist]);
  if (executable === "ardia") return true;
  if (executable !== "Ardia") return false;
  try {
    return exec("plutil", ["-extract", "ArdiaMacApp", "raw", plist]) === "gpui";
  } catch {
    return false;
  }
}

function copyBundle(source, dir) {
  assert.ok(!realpathSync(source).startsWith("/Applications/"), "pass a local build or extracted release candidate");
  const app = join(dir, "Ardia.app");
  exec("cp", ["-cR", source, app], 120_000);
  const plist = join(app, "Contents/Info.plist");
  assert.ok(isGpuiBundle(plist), "expected a GPUI app bundle");
  exec("plutil", ["-replace", "CFBundleIdentifier", "-string", `com.ardia.browser.ux.${randomUUID()}`, plist]);
  exec("codesign", ["--force", "--sign", "-", "--timestamp=none", app], 90_000);
  return app;
}

function call(data, method, params = {}) {
  return new Promise((done, fail) => {
    const socket = createConnection(join(data, "ArdiaControl.sock"));
    let response = "";
    socket.setEncoding("utf8");
    socket.setTimeout(6_000, () => socket.destroy(new Error(`${method}: control request timed out`)));
    socket.on("error", fail);
    socket.on("connect", () => socket.write(`${JSON.stringify({ id: 1, method, params })}\n`));
    socket.on("close", () => fail(new Error(`${method}: control socket closed`)));
    socket.on("data", (chunk) => {
      response += chunk;
      if (!response.includes("\n")) return;
      socket.destroy();
      try {
        const reply = JSON.parse(response.split("\n", 1)[0]);
        if (reply.error) throw new Error(`${method}: ${JSON.stringify(reply.error)}`);
        done(reply.result);
      } catch (error) {
        fail(error);
      }
    });
  });
}

async function fixtureServer() {
  const app = createServer((request, response) => {
    const key = request.url.split("?")[0].slice(1);
    const colors = { page: "#305c9a", opened: "#398a57", work: "#b66d35", pin: "#305c9a", tile: "#305c9a", drag: "#305c9a", float: "#305c9a" };
    const background = colors[key];
    if (!background) return response.writeHead(404).end();
    response.writeHead(200, { "Content-Type": "text/html", "Cache-Control": "no-store" });
    response.end(`<!doctype html><title>Fixture ${key}</title><style>html{background:${background};color:white;color-scheme:dark}body{margin:32px}${key === "float" ? "input{position:fixed;left:20%;top:25%;width:60%;height:50%}" : ""}</style><h1>Fixture ${key}</h1><input id="fixture-input" value="focus stays with this page">`);
  });
  await new Promise((done, fail) => {
    app.once("error", fail);
    app.listen(0, "127.0.0.1", done);
  });
  return { app, url: (page) => `http://127.0.0.1:${app.address().port}/${page}` };
}

function seed(width, url) {
  const now = Date.now();
  const pin = (kind) => ({ pinned: true, pinnedAsRow: kind === "row" });
  const tab = (id, page, extras = {}) => ({ id, url: url(page), title: `Fixture ${page}`, createdAt: now, lastActiveAt: now, ...extras });
  return session({
    profiles: [
      { id: "default", name: "Fixture Personal", shareTopApps: true },
      { id: profileId, name: "Fixture Work", shareTopApps: true, dataId: "default" },
    ],
    windows: [{
      id: windowId, frame: [40, 60, 980, 680], sidebarOpen: true,
      activeTabIds: { default: pageId, [profileId]: "fixture-work-tab" },
    }],
    tabs: [
      tab("fixture-tile", "tile", pin("tile")),
      tab("fixture-tile-two", "tile", { ...pin("tile"), title: "Fixture second tile", customTitle: "Fixture second tile" }),
      tab("fixture-folder-drag", "drag", { customTitle: "Fixture folder drag" }),
      tab("fixture-tile-drag", "drag", { customTitle: "Fixture Top App drag" }),
      tab("fixture-pin", "pin", pin("row")),
      tab(pageId, "page"),
      tab("fixture-drag", "drag"),
      tab("fixture-work-tab", "work", { profileId }),
    ],
    settings: {
      defaultProfileId: "default", onboardingCompleted: true, cliControl: true, restoreSession: true, appearance: "dark",
      tabLayout: "sidebar", sidebarWidth: width, addressBar: "sidebar", addressBarButtons: "always",
      showFullUrl: true, reduceMotion: true, autoHideTabs: false, showBookmarks: true,
      warnBeforeQuitting: false, warnBeforeClosingWindow: false, warnBeforeClosingLastTab: false,
    },
  });
}

async function recorder(probe, pid, refresh) {
  const child = spawn(probe, ["record", String(pid)], { stdio: ["pipe", "pipe", "pipe"] });
  child.stdin.on("error", () => {});
  const rows = [];
  let error = "";
  let finished;
  const exit = new Promise((done) => {
    child.once("error", (problem) => { error += problem.message; });
    child.once("close", (code) => { finished = code; done(code); });
  });
  child.stderr.on("data", (chunk) => { error += chunk; });
  createInterface({ input: child.stdout }).on("line", (line) => rows.push(JSON.parse(line)));
  const stop = async () => {
    child.stdin.end("\n");
    const killer = setTimeout(() => child.kill("SIGKILL"), 4_000);
    try {
      assert.equal(await exit, 0, `window recorder exited: ${error}`);
    } finally {
      clearTimeout(killer);
    }
  };
  try {
    const ready = () => {
      if (finished !== undefined) throw new Error(error || `window recorder exited ${finished}`);
      return rows.some((row) => row.ready);
    };
    await until("window recorder", ready);
    try {
      await until("window recorder's painted fixture", async () => {
        ready();
        if (rows.some((row) => colorIn(row, "blue"))) return true;
        await refresh();
        return false;
      });
    } catch (problem) {
      const frames = rows.filter((row) => row.total);
      const blue = Math.max(0, ...frames.map((row) => Math.round(100 * row.blue / row.total)));
      throw new Error(`${problem.message} (${frames.length} frames, peak fixture color ${blue}%)`);
    }
    return { rows, stop };
  } catch (problem) {
    await stop().catch(() => {});
    throw problem;
  }
}

export async function checkNativeForwarding(rpc) {
  const before = await rpc("status");
  assert.equal(before.activeTab, pageId);
  assert.ok(Number.isInteger(before.cursorUpdates), "native cursor delivery accounting is unavailable");
  await rpc("input", { window: windowId, type: "cursorUpdate" });
  await until("AppKit cursor and mouse forwarding on the promoted fixture page", async () => {
    const status = await rpc("status");
    assert.equal(status.activeTab, pageId);
    return status.cursorUpdates === before.cursorUpdates + 1;
  });
}

export async function transition(capture, name, action, ready) {
  const start = capture.rows.length;
  await action();
  try {
    await until(name, () => ready(capture.rows.slice(start)));
  } catch (error) {
    const colors = capture.rows.slice(start).filter((frame) => frame.total).map((frame) => ["blue", "green", "ochre"].find((tone) => colorIn(frame, tone)) ?? "other");
    throw new Error(`${error.message} (dominant frame colors: ${[...new Set(colors)].join(", ") || "none"})`);
  }
  const frames = capture.rows.slice(start).filter((frame) => frame.total || frame.blank);
  assert.ok(frames.length, `${name}: must observe rendered frames`);
  const anomalies = frames.map(blankFrame).filter(Boolean);
  assert.deepEqual(anomalies, [], `${name}: a blank frame was visible`);
  console.log(`INFO  ${name}: ${frames.length} captured frames`);
}

function snapshotInventory(path) {
  const result = {};
  function visit(dir) {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const target = join(dir, entry.name);
      if (entry.isDirectory() && entry.name !== "Chromium") visit(target);
      if (entry.isFile() && entry.name === "snapshot.nns") {
        const { size, mtimeMs } = lstatSync(target);
        result[target] = { size, mtimeMs };
      }
    }
  }
  visit(path);
  return result;
}

async function idleBudget(probe, instance) {
  const sample = () => JSON.parse(exec(probe, ["usage", String(instance.pid)]));
  const snapshots = snapshotInventory(instance.data);
  assert.ok(Object.keys(snapshots).length, "expected the scratch sync store to have a snapshot");
  const start = sample();
  const t0 = performance.now();
  await sleep(idleMs);
  const end = sample();
  const seconds = (performance.now() - t0) / 1_000;
  const wakeups = end.wakeups - start.wakeups;
  const bytes = end.bytesWritten - start.bytesWritten;
  assert.ok(wakeups >= 0 && wakeups / seconds <= 12, `${wakeups} interrupt wakeups in ${seconds.toFixed(1)} s (12/s limit)`);
  assert.ok(bytes >= 0 && bytes <= 128 * 1024, `${bytes} bytes written while idle (128 KiB limit)`);
  assert.deepEqual(snapshotInventory(instance.data), snapshots, "idle sync snapshots changed");
  console.log(`PASS  idle budget (${wakeups} wakeups, ${bytes} bytes, ${Object.keys(snapshots).length} sync snapshots)`);
}

async function checkWidth(instance, probe, width, fixture, data, runFull, failures, launched) {
  const rpc = (method, params) => call(data, method, params);
  const describeWindows = () => rpc("windows");
  const get = (tab) => rpc("tabs.get", { tab });
  const input = (actions, window = windowId) => rpc("input", { window, actions });
  await until("real engine and scratch session", async () => {
    const status = await rpc("status").catch((error) => {
      if (["ENOENT", "ECONNREFUSED"].includes(error.code)) return null;
      throw error;
    });
    if (!status?.started) return false;
    assert.notEqual(status.engine, "mock", "the UX gate requires the real Chromium engine");
    return (await describeWindows()).some((window) => window.id === windowId);
  }, 20_000);
  const pageReady = async (page) => {
    const target = await instance.pageTarget(fixture.url(page));
    return target?.title === `Fixture ${page}`;
  };
  await until("loaded local fixture", () => pageReady("page"), 25_000);
  const geometry = await rpc("windows.geometry", { window: windowId }).catch(() => null);
  const expectedFrame = geometry?.frame?.[2] > 0 && geometry?.frame?.[3] > 0 ? geometry.frame : null;
  const ax = () => JSON.parse(exec(probe, ["ax", String(instance.pid)], 8_000)).windows;
  const main = () => mainWindow(ax(), expectedFrame);
  const mainNode = (text) => visibleNamed(main()?.nodes, text);
  const mainNodes = (...texts) => {
    const nodes = main()?.nodes;
    const found = texts.map((text) => visibleNamed(nodes, text));
    return found.every(Boolean) ? found : null;
  };
  const settled = (label) => steady(label, () => mainNode(label));
  const tile = await until("Top App accessibility bounds", () => mainNode("Fixture tile"));
  const row = await until("pinned row accessibility bounds", () => mainNode("Fixture pin"));
  assert.ok(tile.x >= 0 && tile.x + tile.w <= width + 2, `Top App exceeds the ${width}pt sidebar: ${JSON.stringify(tile)}`);
  assert.ok(row.x >= 0 && row.x + row.w <= width + 2, `pinned row exceeds the ${width}pt sidebar: ${JSON.stringify(row)}`);
  const sidebarButtons = sidebarHeaderButtons(main().nodes, width, tile.y);
  assert.ok(sidebarButtons.length >= 3, "the accessibility tree must expose the sidebar header buttons");
  for (const button of sidebarButtons) assert.ok(button.x + button.w <= width + 2, `sidebar header exceeds ${width}pt: ${JSON.stringify(button)}`);
  const { site, trailing } = sidebarAddressControls(sidebarButtons);
  assert.ok(site && trailing && site.y === trailing.y, "expected both address controls in the sidebar field");
  assert.ok(trailing.x - (site.x + site.w) >= 76, "the address retains at least 76pt between its controls");
  console.log(`PASS  sidebar bounds and usable address width at ${width}pt`);
  await recordCheck(failures, `toolbar bounds at ${width}pt`, async () => {
    await rpc("settings.set", { values: { addressBar: "toolbar" } });
    try {
      const toolbar = await until("normal toolbar address field", () => main()?.nodes.find((node) =>
        node.role === "AXButton" && named(node, "Edit Address") && node.x >= width));
      const { width: windowWidth } = main();
      assert.ok(toolbar.w >= 160, `toolbar address field is only ${toolbar.w}pt wide`);
      assert.ok(toolbar.x + toolbar.w <= windowWidth, "toolbar address field exceeds the window");
    } finally {
      await rpc("settings.set", { values: { addressBar: "sidebar" } });
    }
  });
  if (!runFull) {
    await sleep(Math.max(0, idleSettleMs - (performance.now() - launched)));
    await recordCheck(failures, "idle resource budget", () => idleBudget(probe, instance));
    return;
  }

  let captureWidth = width;
  const setSidebarWidth = (sidebarWidth) => rpc("settings.set", { values: { sidebarWidth } });
  const capture = await recorder(probe, instance.pid, async () => {
    captureWidth = captureWidth === width ? width + 1 : width;
    await setSidebarWidth(captureWidth);
  });
  try {
    if (captureWidth !== width) {
      const frames = capture.rows.length;
      await setSidebarWidth(width);
      await until("capture after restoring the fixture sidebar width", () =>
        capture.rows.slice(frames).some((frame) => colorIn(frame, "blue")));
    }
    await checkNativeForwarding(rpc);
    console.log("PASS  cursorUpdate and unhandled mouse forwarding on a promoted Chromium page");
    let newTab;
    await recordCheck(failures, "open New Tab without flashing", () =>
      transition(capture, "open New Tab", async () => { newTab = await rpc("new_tab", { window: windowId }); },
        (frames) => frames.some((frame) => frame.total && !blankFrame(frame) && !colorIn(frame, "blue"))));
    const switchSpace = (profile) => rpc("windows.switchProfile", { window: windowId, profile });
    const navigate = () => rpc("tabs.navigate", { tab: newTab.tab, url: fixture.url("opened") });
    await recordCheck(failures, "open a local site without flashing", () =>
      transition(capture, "open a local site", navigate, (frames) => frames.some((frame) => colorIn(frame, "green"))));
    await recordCheck(failures, "switch to a Space with a cold page without flashing", () =>
      transition(capture, "switch to Work", () => switchSpace(profileId), (frames) => frames.some((frame) => colorIn(frame, "ochre"))));
    await recordCheck(failures, "switch back without flashing", () =>
      transition(capture, "switch back", () => switchSpace("default"), (frames) => frames.some((frame) => colorIn(frame, "green"))));
  } finally {
    await capture.stop();
  }

  const click = async (label, expected) => {
    const node = await settled(label);
    await input([{ type: "click", ...point(node) }]);
    await until(`${label} activates its tab`, async () => (await get(expected)).active);
  };
  await click("Fixture tile", "fixture-tile");
  await click("Fixture pin", "fixture-pin");
  console.log("PASS  Top Apps and pinned rows respond after Space switches");

  const personalTabs = async () => tabsOf(await describeWindows(), windowId).filter((tab) => tab.profile === "default");
  const before = orderedIds(await personalTabs());
  const drag = async (label, onto, aim, check, hold = 0) => {
    const [source, landing] = await steady(`${label} and ${onto}`, () => mainNodes(label, onto));
    const from = point(source);
    const target = aim(landing);
    await input([{ type: "move", ...from }, { type: "down", ...from }, { type: "drag", x: from.x, y: from.y - 12 }]);
    for (let event = 0; event < 3; event++) {
      await input([{ type: "drag", ...target }]);
      await sleep(35);
    }
    if (hold) await sleep(hold);
    await input([{ type: "drag", ...target }, { type: "up", ...target }]);
    await until(`drop ${label}`, check);
    assert.deepEqual(orderedIds(await personalTabs()), before, "dragging must conserve this Space’s tab identities");
  };
  await recordCheck(failures, "dragging into pinned rows preserves every tab", () =>
    drag("Fixture drag", "Fixture pin", (pin) => ({ x: point(pin).x, y: pin.y + 4 }),
      async () => (await get("fixture-drag")).pinned === "row"));
  await recordCheck(failures, "dragging into Top Apps preserves every tab", () =>
    drag("Fixture Top App drag", "Fixture second tile", (second) => ({ x: second.x + second.w - 1, y: point(second).y }),
      async () => (await get("fixture-tile-drag")).pinned === "tile"));
  await recordCheck(failures, "dragging onto a Top App makes a folder and preserves every tab", async () => {
    await drag("Fixture folder drag", "Fixture tile", point, async () => {
      const firstFolder = (await get("fixture-tile")).tileFolder;
      return firstFolder && (await get("fixture-folder-drag")).tileFolder === firstFolder;
    }, 800);
  });

  await recordCheck(failures, "Esc closes Little Ardia with a loaded page", async () => {
    const little = await rpc("littleArdia.open", { url: fixture.url("float"), profile: "default" });
    await until("Little Ardia has a loaded page", () => pageReady("float"));
    assert.ok((await describeWindows()).some((window) => window.id === little.id), "Little Ardia is open before Esc");
    const { frame } = await until("native Little Ardia geometry", async () => {
      const geometry = await rpc("windows.geometry", { window: little.id });
      return geometry.visible && geometry.frame?.[2] > 0 ? geometry : null;
    });
    const page = await instance.page(fixture.url("float"));
    try {
      await input([{ type: "click", x: frame[2] / 2, y: frame[3] / 2, native: true }], little.id);
      await until("native click focuses the fixture input", () =>
        page.eval('document.activeElement.id === "fixture-input"', { timeout: 2_000 }));
      await recordCheck(failures, "Copy URL preempts a focused editor's keydown handler", async () => {
        await page.eval(`window.editorKeys = [];
          document.activeElement.addEventListener("keydown", event => {
            if (event.code !== "KeyC" && event.code !== "KeyX") return;
            event.preventDefault();
            window.editorKeys.push(event.code);
          })`);
        await input(["cmd-shift-c", "x"].map(key => ({ type: "key", key, native: true })), little.id);
        const keys = await until("the next key reaches the editor", () =>
          page.eval('window.editorKeys.includes("KeyX") && window.editorKeys', { timeout: 2_000 }));
        assert.deepEqual(keys, ["KeyX"]);
      });
      await input([{ type: "key", key: "escape", native: true }], little.id);
    } finally {
      page.close();
    }
    await until("Esc closes loaded Little Ardia", async () => !(await describeWindows()).some((window) => window.id === little.id));
  });

  await recordCheck(failures, "core internal routes open their views", async () => {
    for (const route of ["history", "bookmarks", "downloads", "newtab"]) {
      const url = `ardia://${route}`;
      await rpc("open_url", { url });
      await until(url, async () => {
        const active = tabsOf(await describeWindows(), windowId).find((tab) => tab.active);
        return route === "newtab" ? active && (active.url === "" || active.url === url) : active?.url === url;
      });
      if (route !== "newtab") await until(`${route} view`, () =>
        main()?.nodes.some((node) => node.role === "AXTextField" && node.placeholder === `Search ${route}`));
    }
    await rpc("open_url", { url: "ardia://settings/tabs" });
    await until("Settings Tabs destination", () => ax().some((window) =>
      window.nodes.some((node) => node.role === "AXWindow" && named(node, "Settings")) &&
      window.nodes.some((node) => named(node, "Reopen closed pinned tabs at their pinned URL"))));
  });
}

export async function runScenario(signal, launchScenario, checkScenario) {
  if (signal.aborted) return;
  const instance = await launchScenario();
  if (!signal.aborted) await checkScenario(instance);
}

export async function main(args) {
  if (args.includes("--help") || args.includes("-h")) {
    console.log("Usage: node scripts/gpui-ux-invariants.mjs <GPUI .app> [private data parent]");
    console.log("Requires macOS Accessibility and Screen Recording access. A blank transition frame fails the check.");
    return;
  }
  const [source, base = process.env.ARDIA_DATA_DIR ?? homedir(), extra] = args.filter((arg) => arg !== "--strict-flashes");
  assert.ok(!extra, "unexpected arguments; see --help");
  assert.ok(process.platform === "darwin" && source, "pass a macOS GPUI build; see --help");
  const dir = privateRun(resolve(base));
  const failures = [];
  let fixture;
  let app;
  let instance;
  const cancellation = new AbortController();
  const { signal } = cancellation;
  const stopOnSignal = (name) => {
    cancellation.abort();
    process.exitCode = name === "SIGINT" ? 130 : 143;
    instance?.kill("SIGTERM");
  };
  process.once("SIGINT", stopOnSignal);
  process.once("SIGTERM", stopOnSignal);
  try {
    const probe = join(dir, "probe");
    exec("swiftc", ["-O", "-parse-as-library", probeSource, "-o", probe], 90_000);
    app = copyBundle(resolve(source), dir);
    fixture = await fixtureServer();
    for (const width of sidebarWidths) {
      if (signal.aborted) return;
      const data = width === sidebarWidths[0] ? dir : privateRun(resolve(base));
      const launched = performance.now();
      try {
        await runScenario(signal, async () => {
          instance = await launch(app, {
            data, session: seed(width, fixture.url), js: "none", ready: false, onboarded: true,
            env: { ARDIA_TEST_INPUT: "1", ...(width === sidebarWidths[0] ? { ARDIA_FRAME_TAP: join(dir, "frames") } : {}) }, startTimeout: 25_000,
          });
          return instance;
        }, (acquired) => checkWidth(acquired, probe, width, fixture, data, width === sidebarWidths[0], failures, launched));
      } catch (error) {
        if (signal.aborted) return;
        const tail = instance?.output().split("\n").slice(-18).join("\n");
        if (tail?.trim()) console.error(tail);
        failures.push(error);
        console.error(`FAIL  ${width}pt scenario: ${error.message}`);
      } finally {
        await instance?.quit({ timeout: 4_000 });
        instance = null;
        if (data !== dir) rmSync(data, { recursive: true, force: true });
      }
    }
    if (!signal.aborted) assert.equal(failures.length, 0, `${failures.length} GPUI UX checks failed`);
  } finally {
    fixture?.app.closeAllConnections();
    fixture?.app.close();
    process.off("SIGINT", stopOnSignal);
    process.off("SIGTERM", stopOnSignal);
    if (app) {
      for (const pid of binaryPids(binaryOf(app))) {
        try { process.kill(pid, "SIGTERM"); } catch (error) { if (error.code !== "ESRCH") throw error; }
      }
      try { forgetApps([app], { timeout: 5_000 }); } catch {}
    }
    rmSync(dir, { recursive: true, force: true });
  }
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main(process.argv.slice(2)).catch((error) => {
    console.error(`FAIL  GPUI UX invariants: ${error.stack}`);
    process.exitCode = 1;
  });
}
