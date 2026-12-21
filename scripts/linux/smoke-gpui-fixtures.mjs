import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import diagnostics from "node:diagnostics_channel";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { FIELD_BOX, PAGE_COLOR, FIELD_COLOR, PAINT_MIN_PIXELS, runSmoke } from "./smoke-gpui.mjs";
import { PROBE_CLICKED_COLOR, PROBE_ICON_COLOR, PROBE_POPUP_COLOR, siteControlsPoint } from "./smoke-gpui.mjs";

const paintedScreen = () => ({ width: 1280, height: 1024, matched: PAINT_MIN_PIXELS + 1 });
const blankScreen = () => ({ width: 1280, height: 1024, matched: 0 });

function makeTempDir(t, beforeRemoving = () => {}) {
  const dir = mkdtempSync(join(tmpdir(), "smoke-gpui-test-"));
  t.after(async () => {
    try {
      await beforeRemoving(dir);
    } finally {
      rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });
    }
  });
  return dir;
}

function killRecorded(pidFile) {
  let pid;
  try {
    pid = Number(readFileSync(pidFile, "utf8").trim());
  } catch {
    return;
  }
  if (!Number.isInteger(pid) || pid <= 0) return;
  try {
    process.kill(pid, "SIGKILL");
  } catch {}
}

function fakeApp(quitExit = 0, { replyToQuit = true, quitting = "true", handOff = null, headlessExit = 21, headlessLine = "Another Ardia (pid 7) is using the profile in ", timeoutHello = 0, timeoutStatus = 0 } = {}) {
  return `#!/usr/bin/env node
import { appendFileSync, existsSync, readFileSync } from "node:fs";
import http from "node:http";
import net from "node:net";
import { join } from "node:path";

const dataDir = process.env.ARDIA_DATA_DIR;
${handOff === null ? "" : `if (process.argv.includes("--headless=new") && existsSync(join(dataDir, "ArdiaControl.sock"))) {
  console.error("Ardia hand-off: " + ${JSON.stringify(headlessLine)} + process.argv.find((arg) => arg.startsWith("--user-data-dir=")));
  process.exit(${headlessExit});
}
if (existsSync(join(dataDir, "ArdiaControl.sock"))) {
  const url = process.argv.slice(2).find((arg) => arg.startsWith("http"));
  if (!url) {
    console.log("Ardia hand-off: Another Ardia is already running");
    process.exit(${handOff});
  }
  const reply = await new Promise((done) => {
    const peer = net.connect(join(dataDir, "ArdiaControl.sock"), () => peer.write(JSON.stringify({ id: 1, method: "open_url", params: { url } }) + "\\n"));
    let text = "";
    peer.setEncoding("utf8");
    peer.on("data", (chunk) => { text += chunk; if (text.includes("\\n")) { peer.end(); done(text); } });
    peer.on("error", () => done(""));
  });
  console.log("Ardia hand-off: " + reply.trim());
  process.exit(${handOff});
}`}
const session = JSON.parse(readFileSync(join(dataDir, "session.json"), "utf8"));
if (!session.settings.cliControl) process.exit(2);
const tabs = [];
let helloTimeouts = ${timeoutHello};
let statusTimeouts = ${timeoutStatus};
const server = net.createServer((socket) => {
  let buf = "";
  socket.setEncoding("utf8");
  socket.on("data", (chunk) => {
    buf += chunk;
    let nl = buf.indexOf("\\n");
    while (nl >= 0) {
      const req = JSON.parse(buf.slice(0, nl));
      buf = buf.slice(nl + 1);
      appendFileSync(process.argv[1] + ".trace", req.method + "\\n");
      if (req.method === "hello") {
        if (helloTimeouts > 0) {
          helloTimeouts -= 1;
          socket.write(JSON.stringify({ id: req.id, error: { code: "failed", message: "Ardia didn't answer in time; the request may still run." } }) + "\\n");
        } else {
          socket.write(JSON.stringify({ id: req.id, result: { app: "Ardia", version: "0.2.50-nightly.9", protocol: 4 } }) + "\\n");
        }
      } else if (req.method === "status") {
        if (statusTimeouts > 0) {
          statusTimeouts -= 1;
          socket.write(JSON.stringify({ id: req.id, error: { code: "failed", message: "Ardia didn't answer in time; the request may still run." } }) + "\\n");
        } else {
          socket.write(JSON.stringify({ id: req.id, result: { started: true, windows: 1, engine: "chromium" } }) + "\\n");
        }
      } else if (req.method === "new_tab") {
        const tab = { id: "tab-1", url: req.params.url, title: "", loading: true };
        tabs.push(tab);
        http.get(req.params.url, (res) => {
          let html = "";
          res.setEncoding("utf8");
          res.on("data", (c) => { html += c; });
          res.on("end", () => {
            const match = html.match(/<title>([^<]+)<\\/title>/);
            tab.title = match ? match[1] : "";
            tab.loading = false;
          });
        });
        socket.write(JSON.stringify({ id: req.id, result: { tab: tab.id } }) + "\\n");
      } else if (req.method === "open_url") {
        tabs.push({ id: "tab-" + (tabs.length + 1), url: req.params.url, title: "", loading: false });
        socket.write(JSON.stringify({ id: req.id, result: { opened: true } }) + "\\n");
      } else if (req.method === "list_tabs") {
        socket.write(JSON.stringify({ id: req.id, result: tabs }) + "\\n");
      } else if (req.method === "quit") {
        if (!${replyToQuit}) process.exit(${quitExit});
        socket.end(JSON.stringify({ id: req.id, result: { quitting: ${quitting} } }) + "\\n");
        server.close(() => process.exit(${quitExit}));
      }
      nl = buf.indexOf("\\n");
    }
  });
});
server.listen(join(dataDir, "ArdiaControl.sock"));
`;
}

function alive(pid) {
  const listed = spawnSync("ps", ["-o", "stat=", "-p", String(pid)], { encoding: "utf8" });
  const state = listed.status === 0 ? listed.stdout.trim() : "";
  return state !== "" && !state.startsWith("Z");
}

const OUTPUT = { width: 1280, height: 1024 };
const PAGE_RECT = { x: 240, y: 100, width: 1000, height: 900 };
const FIELD_RECT = { x: PAGE_RECT.x + FIELD_BOX.x, y: PAGE_RECT.y + FIELD_BOX.y, width: FIELD_BOX.width, height: FIELD_BOX.height };

const FAKE_TOOLS = new Set(["swaymsg", "wtype", "grim"]);
const toolRuns = new Map();

diagnostics.subscribe("child_process", ({ process: child }) => {
  const run = { child, start: Date.now(), end: null, idle: null, settled: false };
  const ended = () => {
    run.end ??= Date.now();
  };
  child.once("exit", ended);
  child.once("error", ended);
  queueMicrotask(() => {
    const file = child.spawnfile;
    if (typeof file === "string" && FAKE_TOOLS.has(basename(file))) toolRuns.get(dirname(file))?.push(run);
  });
});

function toolIdleMark(dir) {
  return `const markIdle = () => {
  mkdirSync(${JSON.stringify(join(dir, "tool-idle"))}, { recursive: true });
  writeFileSync(${JSON.stringify(join(dir, "tool-idle"))} + "/" + process.pid, String(Date.now()));
};`;
}

function slowStart(slowStartMs, when) {
  return slowStartMs > 0 ? `if (${when}) await new Promise((resolve) => setTimeout(resolve, ${slowStartMs}));` : "";
}

function toolClock(dir, { budgetMs = 15_000, stepMs = 250 } = {}) {
  if (!toolRuns.has(dir)) toolRuns.set(dir, []);
  const runs = toolRuns.get(dir);
  const idleAt = (run) => {
    if (!run.settled && run.child.pid !== undefined) {
      run.settled = run.end !== null;
      try {
        const at = Number(readFileSync(join(dir, "tool-idle", String(run.child.pid)), "utf8"));
        if (at >= run.start) run.idle = at;
      } catch {}
    }
    return run.idle;
  };
  const busyUntil = (now) => {
    const spans = runs.map((run) => [run.start, Math.min(now, run.end ?? now, idleAt(run) ?? now, run.start + budgetMs)]).sort((a, b) => a[0] - b[0]);
    let busy = 0;
    let reach = -Infinity;
    for (const [from, to] of spans) {
      const begin = Math.max(from, reach);
      if (to > begin) {
        busy += to - begin;
        reach = to;
      }
    }
    return busy;
  };
  let lastRead = Date.now();
  let lastBusy = busyUntil(lastRead);
  let elapsed = 0;
  return () => {
    const now = Date.now();
    const busy = busyUntil(now);
    elapsed += Math.min(stepMs, Math.max(0, now - lastRead - (busy - lastBusy)));
    lastRead = now;
    lastBusy = busy;
    return elapsed;
  };
}

function script(path, body) {
  writeFileSync(path, `#!/usr/bin/env node\n${body}`, "utf8");
  chmodSync(path, 0o755);
  return path;
}

function fakeSway(dir, { globals = ["wl_seat", "zwlr_virtual_pointer_manager_v1"] } = {}) {
  return script(join(dir, "sway"), `import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import net from "node:net";
import { join } from "node:path";
const log = ${JSON.stringify(join(dir, "wayland.log"))};
const config = process.argv[process.argv.indexOf("-c") + 1];
const pick = (names) => Object.fromEntries(names.map((name) => [name, process.env[name] ?? null]));
writeFileSync(${JSON.stringify(join(dir, "sway.json"))}, JSON.stringify({ pid: process.pid, args: process.argv.slice(2), config: readFileSync(config, "utf8"), env: pick(["WLR_BACKENDS", "WLR_HEADLESS_OUTPUTS", "WLR_LIBINPUT_NO_DEVICES", "WLR_RENDERER", "XDG_RUNTIME_DIR", "DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"]) }));
const globals = ${JSON.stringify(globals)};
const string = (text) => {
  const bytes = Buffer.from(text + "\\0");
  const out = Buffer.alloc(4 + Math.ceil(bytes.length / 4) * 4);
  out.writeUInt32LE(bytes.length, 0);
  bytes.copy(out, 4);
  return out;
};
const word = (value) => {
  const out = Buffer.alloc(4);
  out.writeUInt32LE(value, 0);
  return out;
};
const message = (object, opcode, parts) => {
  const body = Buffer.concat(parts);
  return Buffer.concat([word(object), word(((8 + body.length) << 16) | opcode), body]);
};
const server = net.createServer((socket) => {
  let pending = Buffer.alloc(0);
  const kinds = new Map([[1, "wl_display"]]);
  socket.on("data", (data) => {
    pending = Buffer.concat([pending, data]);
    while (pending.length >= 8) {
      const size = pending.readUInt32LE(4) >>> 16;
      if (pending.length < size) break;
      const object = pending.readUInt32LE(0);
      const opcode = pending.readUInt32LE(4) & 0xffff;
      const body = pending.subarray(8, size);
      pending = pending.subarray(size);
      const kind = kinds.get(object);
      if (kind === "wl_display" && opcode === 1) {
        kinds.set(body.readUInt32LE(0), "wl_registry");
        globals.forEach((name, index) => socket.write(message(body.readUInt32LE(0), 0, [word(index + 1), string(name), word(3)])));
      } else if (kind === "wl_display" && opcode === 0) {
        socket.write(message(body.readUInt32LE(0), 0, [word(1)]));
      } else if (kind === "wl_registry" && opcode === 0) {
        const length = body.readUInt32LE(4);
        const name = body.toString("utf8", 8, 8 + length - 1);
        const at = 8 + Math.ceil(length / 4) * 4;
        kinds.set(body.readUInt32LE(at + 4), name);
        appendFileSync(log, "bind " + name + " v" + body.readUInt32LE(at) + "\\n");
      } else if (kind === "zwlr_virtual_pointer_manager_v1" && opcode === 0) {
        kinds.set(body.readUInt32LE(4), "zwlr_virtual_pointer_v1");
        appendFileSync(log, "create_virtual_pointer seat=" + kinds.get(body.readUInt32LE(0)) + "\\n");
      } else if (kind === "zwlr_virtual_pointer_v1" && opcode === 8) {
        appendFileSync(log, "destroy virtual pointer\\n");
      }
    }
  });
  socket.on("error", () => {});
});
const runtime = process.env.XDG_RUNTIME_DIR;
server.listen(join(runtime, "wayland-1"), () => writeFileSync(join(runtime, "sway-ipc." + process.getuid() + "." + process.pid + ".sock"), ""));
process.on("SIGTERM", () => process.exit(0));
setInterval(() => {}, 60000);
`);
}

function fullScreenOnScreen(dir) {
  return `(() => {
  if (existsSync(${JSON.stringify(join(dir, "full-screen"))})) return true;
  const left = ${JSON.stringify(join(dir, "full-screen-left"))};
  return existsSync(left) && Number(readFileSync(left, "utf8")) > 0;
})()`;
}

function swayTree({ mapped, pid = 4242, appId = "ardia", rect = OUTPUT }) {
  const view = { id: 7, type: "con", name: "Ardia", focused: true, pid, app_id: appId, visible: true, rect, nodes: [], floating_nodes: [] };
  const workspace = { id: 4, type: "workspace", name: "1", focused: !mapped, rect, nodes: mapped ? [view] : [], floating_nodes: [] };
  const scratch = { id: 2, type: "output", name: "__i3", focused: false, nodes: [{ id: 3, type: "workspace", name: "__i3_scratch", focused: false, nodes: [], floating_nodes: [] }], floating_nodes: [] };
  const output = { id: 5, type: "output", name: "HEADLESS-1", focused: false, rect, nodes: [workspace], floating_nodes: [] };
  return { id: 1, type: "root", name: "root", focused: false, rect, nodes: [scratch, output], floating_nodes: [] };
}

function fakeSwaymsg(dir, { output = OUTPUT, clicks = 1, mapAfter = 0, appId, slowStartMs = 0 } = {}) {
  return script(join(dir, "swaymsg"), `import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
const args = process.argv.slice(2);
${slowStart(slowStartMs, 'args.includes("get_tree")')}
if (args.includes("get_outputs")) {
  console.log(JSON.stringify([{ name: "HEADLESS-1", active: true, scale: 1, rect: { x: 0, y: 0, width: ${output.width}, height: ${output.height} } }]));
  process.exit(0);
}
if (args.includes("get_tree")) {
  const polls = ${JSON.stringify(join(dir, "swaymsg-tree.log"))};
  const seen = existsSync(polls) ? readFileSync(polls, "utf8").trim().split("\\n").length : 0;
  appendFileSync(polls, JSON.stringify({ args, swaysock: process.env.SWAYSOCK, wayland: process.env.WAYLAND_DISPLAY }) + "\\n");
  const mapped = seen >= ${mapAfter};
  if (mapped) writeFileSync(${JSON.stringify(join(dir, "window-mapped"))}, "mapped");
  const tree = mapped ? ${JSON.stringify(swayTree({ mapped: true, appId }))} : ${JSON.stringify(swayTree({ mapped: false }))};
  for (const view of tree.nodes[1].nodes[0].nodes) view.fullscreen_mode = existsSync(${JSON.stringify(join(dir, "full-screen"))}) ? 1 : 0;
  console.log(JSON.stringify(tree));
  process.exit(0);
}
const fullScreen = ${fullScreenOnScreen(dir)};
appendFileSync(${JSON.stringify(join(dir, "swaymsg.log"))}, JSON.stringify({ args, swaysock: process.env.SWAYSOCK, wayland: process.env.WAYLAND_DISPLAY, fullScreen }) + "\\n");
if (args.includes("set")) {
  writeFileSync(${JSON.stringify(join(dir, "cursor"))}, JSON.stringify(args.slice(-2).map(Number)));
  writeFileSync(${JSON.stringify(join(dir, "pointer-focus"))}, fullScreen ? "page" : "app");
}
if (args.includes("button3")) {
  const focus = ${JSON.stringify(join(dir, "pointer-focus"))};
  if (args.includes("release") && (!existsSync(focus) || readFileSync(focus, "utf8") === "app")) writeFileSync(${JSON.stringify(join(dir, "menu-open"))}, readFileSync(${JSON.stringify(join(dir, "cursor"))}, "utf8"));
} else if (args.includes("press")) {
  ${extensionUiScript(dir)}
  const [x, y] = JSON.parse(readFileSync(${JSON.stringify(join(dir, "cursor"))}, "utf8"));
  const pressed = extensionPress(extensionRead("ui", {}), { x, y }, Date.now(), extensionUi, extensionRead("behaviour", {}));
  writeFileSync(extensionFile("ui"), JSON.stringify(pressed.state));
  const origin = readFileSync(${JSON.stringify(join(dir, "page-origin"))}, "utf8");
  if (pressed.page) for (let count = 1; count <= ${clicks}; count += 1) await fetch(origin + "/event?type=click&count=" + count + "&seq=" + (10 + count));
}
`);
}

const EXTENSION_UI = {
  site: siteControlsPoint(PAGE_RECT, 1),
  menu: { x: 980, y: 110, width: 250, height: 380 },
  icon: { x: 1000, y: 300, width: 16, height: 16 },
  popup: { x: 900, y: 110, width: 320, height: 240 },
  outside: { x: 20, y: 110, width: 320, height: 240 },
  colours: { icon: PROBE_ICON_COLOR, popup: PROBE_POPUP_COLOR, clicked: PROBE_CLICKED_COLOR, loading: [64, 64, 64], menu: [40, 40, 40] },
};

function extensionPress(state, point, now, ui, behaviour) {
  const inside = (box) => point.x >= box.x && point.x < box.x + box.width && point.y >= box.y && point.y < box.y + box.height;
  if (state.popup && inside(ui.popup)) {
    const clicks = state.popup.clicks + (behaviour.takesClicks === false ? 0 : 1);
    const closes = clicks >= 2 && behaviour.closesItself !== false;
    return { state: { ...state, popup: closes ? null : { ...state.popup, clicks }, closedAt: closes ? now : null }, page: behaviour.clicksReachPage === true };
  }
  if (state.menu && inside(ui.icon)) return { state: { menu: false, popup: behaviour.opensPopup === false ? null : { opened: now, clicks: 0 } }, page: false };
  if (Math.abs(point.x - ui.site.x) <= 4 && Math.abs(point.y - ui.site.y) <= 4) return { state: { ...state, menu: behaviour.menuOpens !== false }, page: false };
  return { state, page: true };
}

function extensionDraw(state, fill, now, ui, behaviour) {
  if (state.menu) [[ui.menu, ui.colours.menu], [ui.icon, ui.colours.icon]].forEach(([box, colour]) => fill(box, colour));
  if (!state.popup) return;
  const loaded = now - state.popup.opened >= (behaviour.loadMs ?? 0);
  fill(!loaded ? { ...ui.popup, width: 160, height: 120 } : behaviour.outsidePage ? ui.outside : { ...ui.popup, ...behaviour.cardSize }, !loaded ? ui.colours.loading : state.popup.clicks ? ui.colours.clicked : ui.colours.popup);
}

function extensionUiScript(dir) {
  return `const extensionUi = ${JSON.stringify(EXTENSION_UI)};
const extensionFile = (name) => ${JSON.stringify(dir)} + "/extension-" + name + ".json";
const extensionRead = (name, empty) => (existsSync(extensionFile(name)) ? JSON.parse(readFileSync(extensionFile(name), "utf8")) : empty);
${extensionPress.toString()}
${extensionDraw.toString()}`;
}

export { EXTENSION_UI, extensionPress, extensionDraw };

const WTYPE_MODIFIER_KEYS = ["Shift_L", "Shift_R", "Control_L", "Control_R", "Alt_L", "Alt_R", "Super_L", "Super_R"];

function wtypeKeycodes(args) {
  const codes = new Map();
  const pressed = [];
  const press = (id, name) => {
    if (!codes.has(id)) codes.set(id, codes.size + 1);
    pressed.push({ name, code: codes.get(id) });
  };
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (["-s", "-d", "-M", "-m", "-p"].includes(arg)) index += 1;
    else if (["-k", "-P"].includes(arg)) {
      index += 1;
      press(`key:${args[index]}`, args[index]);
    } else if (arg !== "-") for (const char of arg) press(`char:${char}`, char);
  }
  return pressed;
}

function fakeWtype(dir, { times = 1, dropTail = 0, coalesce = 1, echoAt = -1, lateClick = false, deafChrome = false, fullScreen = "fills", stuckFullScreen = false, screenLagFrames = 0, slowStartMs = 0, stallTyping = false } = {}) {
  return script(join(dir, "wtype"), `import { spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
${toolIdleMark(dir)}
const args = process.argv.slice(2);
${slowStart(slowStartMs, 'args.at(-1) === "-"')}
const wtypeKeycodes = ${wtypeKeycodes.toString()};
const modifierKeys = new Set(${JSON.stringify(WTYPE_MODIFIER_KEYS)});
const claimsFile = ${JSON.stringify(join(dir, "claimed-keycodes"))};
const keyboard = ${JSON.stringify(join(dir, "idle-keyboard"))};
if (args.length === 1 && args[0] === "-") {
  writeFileSync(keyboard, String(process.pid));
  markIdle();
  await new Promise((resolve) => process.stdin.on("end", resolve).resume());
  rmSync(keyboard);
  process.exit(0);
}
appendFileSync(${JSON.stringify(join(dir, "wtype.log"))}, JSON.stringify({ args, wayland: process.env.WAYLAND_DISPLAY, runtime: process.env.XDG_RUNTIME_DIR }) + "\\n");
if (!existsSync(keyboard)) throw new Error("the seat lost its keyboard before input");
const fullScreenMark = ${JSON.stringify(join(dir, "full-screen"))};
const pageEvent = (query) => fetch(readFileSync(${JSON.stringify(join(dir, "page-origin"))}, "utf8") + "/event?" + query);
if (args.includes("Return")) {
  if (args.at(-1) !== "-") throw new Error("missing fullscreen keyboard hold");
  const released = new Promise((resolve) => process.stdin.on("end", resolve).resume());
  const mode = ${JSON.stringify(fullScreen)};
  if (mode === "refused") await pageEvent("type=fullscreen&on=refused&reason=TypeError&active=false&focused=true&seq=500");
  if (mode === "dropped") {
    await pageEvent("type=fullscreen&on=true&seq=500");
    await pageEvent("type=fullscreen&on=false&seq=502");
  }
  if (mode === "bounced") {
    writeFileSync(fullScreenMark, "on");
    await pageEvent("type=fullscreen&on=true&seq=500&t=1200");
    const origin = readFileSync(${JSON.stringify(join(dir, "page-origin"))}, "utf8");
    const mark = JSON.stringify(fullScreenMark);
    spawn(process.execPath, ["-e", "setTimeout(async () => { require('node:fs').rmSync(" + mark + ", { force: true }); await fetch(" + JSON.stringify(origin) + " + '/event?type=fullscreen&on=false&seq=502&t=1450'); }, 300)"], { detached: true, stdio: "ignore" }).unref();
  }
  if (mode === "fills" || mode === "windowed") {
    rmSync(${JSON.stringify(join(dir, "full-screen-left"))}, { force: true });
    writeFileSync(fullScreenMark, "on");
    await pageEvent("type=fullscreen&on=true&seq=500");
    const [width, height] = mode === "fills" ? [${OUTPUT.width}, ${OUTPUT.height}] : [${PAGE_RECT.width}, ${PAGE_RECT.height}];
    await pageEvent("type=ready&width=" + width + "&height=" + height + "&scale=1&seq=501");
  }
  markIdle();
  await released;
  process.exit(0);
}
if (args.includes("Escape")) {
  rmSync(${JSON.stringify(join(dir, "menu-open"))}, { force: true });
  rmSync(${JSON.stringify(join(dir, "bar-open"))}, { force: true });
  if (existsSync(fullScreenMark) && !${stuckFullScreen}) {
    writeFileSync(${JSON.stringify(join(dir, "full-screen-left"))}, String(${screenLagFrames}));
    rmSync(fullScreenMark);
    await pageEvent("type=fullscreen&on=false&seq=600");
    await pageEvent("type=ready&width=${PAGE_RECT.width}&height=${PAGE_RECT.height}&scale=1&seq=601");
  }
  process.exit(0);
}
if (args.includes("-M") && existsSync(${JSON.stringify(join(dir, "settings.json"))})) {
  writeFileSync(${JSON.stringify(join(dir, "bar-open"))}, "open");
  process.exit(0);
}
if (args.includes("-M")) {
  if (!${deafChrome} && existsSync(${JSON.stringify(join(dir, "window-mapped"))})) {
    writeFileSync(${JSON.stringify(join(dir, "chrome-keys"))}, args.join(" "));
    const held = existsSync(claimsFile) ? JSON.parse(readFileSync(claimsFile, "utf8")) : [];
    writeFileSync(claimsFile, JSON.stringify([...held, ...wtypeKeycodes(args).filter((key) => !modifierKeys.has(key.name)).map((key) => key.code)]));
  }
  process.exit(0);
}
if (args.at(-1) !== "-") throw new Error("missing keyboard hold");
const released = new Promise((resolve) => process.stdin.on("end", resolve).resume());
if (${stallTyping}) {
  await released;
  process.exit(0);
}
const requested = args.at(-2);
const claimed = existsSync(claimsFile) ? JSON.parse(readFileSync(claimsFile, "utf8")) : [];
const reached = wtypeKeycodes(args).filter((key) => {
  const claim = claimed.indexOf(key.code);
  if (claim < 0) return true;
  claimed.splice(claim, 1);
  return false;
});
writeFileSync(claimsFile, JSON.stringify(claimed));
const first = reached.filter((key) => !modifierKeys.has(key.name)).map((key) => key.name).join("");
const text = first + requested.repeat(${times} - 1);
const origin = readFileSync(${JSON.stringify(join(dir, "page-origin"))}, "utf8");
const typedEnd = text.length - ${dropTail};
let inputSeq = 100;
const reportInput = (value) => fetch(origin + "/event?type=input&value=" + encodeURIComponent(value) + "&seq=" + inputSeq++);
for (let index = 0; index < typedEnd; index += 1) {
  if (index === first.length) {
    markIdle();
    await released;
  }
  if (index < first.length && process.stdin.readableEnded) throw new Error("keyboard released before input acknowledgement");
  if ((index + 1) % ${coalesce} !== 0 && index + 1 !== typedEnd) continue;
  await reportInput(text.slice(0, index + 1));
  if (index === ${echoAt}) await reportInput(text.slice(0, index + 1));
}
markIdle();
await released;
if (${lateClick}) setTimeout(() => fetch(origin + "/event?type=click&count=2&seq=900"), 200);
`);
}

function fakeGrim(dir, { blank = false, resizesPage = false, menuUnderPage = false, menuStays = false, barUnderPage = false, dropsGrain = false, keepsGrain = false, slowStartMs = 0 } = {}) {
  return script(join(dir, "grim"), `import { appendFileSync, existsSync, readFileSync, writeFileSync } from "node:fs";
const args = process.argv.slice(2);
${slowStart(slowStartMs, 'args.at(-1).endsWith("frame.ppm")')}
const secondCapture = existsSync(${JSON.stringify(join(dir, "grim.log"))}) && readFileSync(${JSON.stringify(join(dir, "grim.log"))}, "utf8").trim().split("\\n").length === 1;
appendFileSync(${JSON.stringify(join(dir, "grim.log"))}, JSON.stringify(args) + "\\n");
if (${resizesPage} && secondCapture) {
  const origin = readFileSync(${JSON.stringify(join(dir, "page-origin"))}, "utf8");
  await fetch(origin + "/event?type=ready&width=${PAGE_RECT.width}&height=${PAGE_RECT.height}&scale=1&seq=1");
}
const [width, height] = [${OUTPUT.width}, ${OUTPUT.height}];
const pixels = Buffer.alloc(width * height * 3, 30);
const fill = (rect, colour) => {
  for (let y = rect.y; y < rect.y + rect.height; y += 1) for (let x = rect.x; x < rect.x + rect.width; x += 1) pixels.set(colour, (y * width + x) * 3);
};
const lagging = ${JSON.stringify(join(dir, "full-screen-left"))};
if (${fullScreenOnScreen(dir)}) {
  fill({ x: 0, y: 0, width, height }, ${JSON.stringify(PAGE_COLOR)});
  fill(${JSON.stringify({ ...FIELD_BOX })}, ${JSON.stringify(FIELD_COLOR)});
  if (existsSync(lagging)) writeFileSync(lagging, String(Number(readFileSync(lagging, "utf8")) - 1));
} else if (!${blank}) {
  fill(${JSON.stringify(PAGE_RECT)}, ${JSON.stringify(PAGE_COLOR)});
  fill(${JSON.stringify(FIELD_RECT)}, ${JSON.stringify(FIELD_COLOR)});
}
const menu = ${JSON.stringify(join(dir, "menu-open"))};
if (existsSync(menu) || (${menuStays} && existsSync(menu + ".seen"))) {
  const [x, y] = JSON.parse(readFileSync(existsSync(menu) ? menu : menu + ".seen", "utf8"));
  writeFileSync(menu + ".seen", JSON.stringify([x, y]));
  const width = ${menuUnderPage} ? ${PAGE_RECT.x} - x : 220;
  fill({ x, y, width, height: 300 }, [250, 250, 250]);
}
if (!${barUnderPage} && existsSync(${JSON.stringify(join(dir, "bar-open"))})) fill({ x: ${PAGE_RECT.x + 150}, y: ${PAGE_RECT.y + 180}, width: 600, height: 110 }, [252, 252, 252]);
const look = ${JSON.stringify(join(dir, "look.json"))};
if (!${dropsGrain} && existsSync(look) && (${keepsGrain} || JSON.parse(readFileSync(look, "utf8")).grain > 0)) {
  for (let y = 0; y < height; y += 1) for (let x = 0; x < ${PAGE_RECT.x}; x += 1) if ((x * 7 + y * 13) % 5 === 0) pixels.set([12, 12, 12], (y * width + x) * 3);
}
${extensionUiScript(dir)}
extensionDraw(extensionRead("ui", {}), fill, Date.now(), extensionUi, extensionRead("behaviour", {}));
writeFileSync(args.at(-1), Buffer.concat([Buffer.from("P6\\n" + width + " " + height + "\\n255\\n"), pixels]));
`);
}

function waylandApp(dir, procRoot, { strayLibrary = false, loadsAt = PAGE_RECT } = {}) {
  const runtime = join(dir, "app/lib/ardia");
  mkdirSync(runtime, { recursive: true });
  writeFileSync(join(runtime, "libardia_app.so"), "so");
  const app = fakeApp()
    .replace(
      "const tabs = [];",
      `import { mkdirSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
appendFileSync(process.argv[1] + ".env", JSON.stringify({ wayland: process.env.WAYLAND_DISPLAY ?? null, socket: process.env.WAYLAND_SOCKET ?? null, display: process.env.DISPLAY ?? null, session: process.env.XDG_SESSION_TYPE, runtime: process.env.XDG_RUNTIME_DIR, args: process.argv.slice(2) }));
const keyboard = ${JSON.stringify(join(dir, "idle-keyboard"))};
const mapped = ${JSON.stringify(join(dir, "window-mapped"))};
const seat = setInterval(() => {
  if (!existsSync(keyboard) || !existsSync(mapped)) return;
  clearInterval(seat);
  if (process.env.ARDIA_LOG?.includes("gpui_wayland_keyboard=debug")) console.error("focused keyboard received modifiers");
}, 10);
const proc = join(${JSON.stringify(procRoot)}, String(process.pid));
const library = realpathSync(join(dirname(process.argv[1]), "libwayland-client.so.0"));
mkdirSync(proc, { recursive: true });
symlinkSync(process.argv[1], join(proc, "exe"));
writeFileSync(join(proc, "cmdline"), process.argv[1] + "\\0--no-onboarding\\0");
writeFileSync(join(proc, "maps"), ["7f0000000000-7f0000020000 r-xp 00000000 08:01 1234 " + library, "7f0000020000-7f0000021000 r--p 00020000 08:01 1234 " + library${strayLibrary ? ', "7f2000000000-7f2000020000 r-xp 00000000 08:01 77 /usr/lib/x86_64-linux-gnu/libwayland-client.so.0.22.0"' : ""}, "7f1000000000-7f1000001000 r-xp 00000000 08:01 99 /usr/lib/x86_64-linux-gnu/libc.so.6", ""].join("\\n"));
const tabs = [];`,
    )
    .replace(
      '} else if (req.method === "list_tabs") {',
      `} else if (req.method === "list_tabs") {
        if (existsSync(${JSON.stringify(join(dir, "wtype.log"))})) writeFileSync(${JSON.stringify(join(dir, "chrome-polled"))}, "polled");
        if (existsSync(${JSON.stringify(join(dir, "chrome-keys"))}) && !tabs.some((tab) => tab.id === "chrome-tab")) tabs.push({ id: "chrome-tab", url: "", title: "New Tab", loading: false });`,
    )
    .replace(
      '} else if (req.method === "quit") {',
      `} else if (req.method === "settings.set") {
        writeFileSync(${JSON.stringify(join(dir, "settings.json"))}, JSON.stringify(req.params.values));
        appendFileSync(${JSON.stringify(join(dir, "settings.log"))}, JSON.stringify(req.params.values) + "\\n");
        socket.write(JSON.stringify({ id: req.id, result: { changed: Object.keys(req.params.values), values: req.params.values } }) + "\\n");
      } else if (req.method === "extensions.list") {
        const folder = process.argv.find((arg) => arg.startsWith("--load-extension="))?.slice(17);
        const loads = folder && process.argv.includes("--disable-features=DisableLoadExtensionCommandLineSwitch") && existsSync(join(folder, "manifest.json"));
        socket.write(JSON.stringify({ id: req.id, result: loads ? [JSON.parse(readFileSync(join(folder, "manifest.json"), "utf8"))] : [] }) + "\\n");
      } else if (req.method === "profiles.setLook") {
        writeFileSync(${JSON.stringify(join(dir, "look.json"))}, JSON.stringify(req.params.theme));
        socket.write(JSON.stringify({ id: req.id, result: { profile: req.params.profile } }) + "\\n");
      } else if (req.method === "quit") {`,
    )
    .replace(
      "tab.loading = false;",
      `tab.loading = false;
            const origin = new URL(req.params.url).origin;
            writeFileSync(${JSON.stringify(join(dir, "page-origin"))}, origin);
            http.get(origin + "/event?type=ready&width=${loadsAt.width}&height=${loadsAt.height}&scale=1&seq=0");`,
    );
  writeFileSync(join(runtime, "chrome"), app, "utf8");
  chmodSync(join(runtime, "chrome"), 0o755);
  return runtime;
}

function deafChromeOptions(dir) {
  return { wtype: fakeWtype(dir, { deafChrome: true }) };
}

function waylandOptions(dir, out, procRoot, { sway = fakeSway(dir), swaymsg = fakeSwaymsg(dir), grim = fakeGrim(dir), wtype = fakeWtype(dir), frameTimeoutMs = 2_000, stageTimeoutMs = 2_000, grainTimeoutMs = null, toolBudgetMs = undefined } = {}) {
  return { stageClock: toolClock(dir, { budgetMs: toolBudgetMs }), app: join(dir, "app"), pkg: null, out, expectedVersion: null, timeoutSeconds: 15, requireUbo: false, layoutOnly: false, xvfb: true, wayland: true, noSandbox: false, sway, swaymsg, grim, wtype, procRoot, frameTimeoutMs, ...(stageTimeoutMs === null ? {} : { stageTimeoutMs }), ...(grainTimeoutMs === null ? {} : { grainTimeoutMs }) };
}

function withEnv(t, values) {
  const previous = Object.fromEntries(Object.keys(values).map((name) => [name, process.env[name]]));
  Object.assign(process.env, values);
  t.after(() => {
    for (const [name, value] of Object.entries(previous)) {
      if (value === undefined) delete process.env[name];
      else process.env[name] = value;
    }
  });
}

async function failingWaylandSmoke(t, tools, pattern, { strayLibrary = false } = {}) {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot, { strayLibrary });
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  await assert.rejects(runSmoke(waylandOptions(dir, out, procRoot, tools(dir))), pattern);
  const results = JSON.parse(readFileSync(join(out, "results.json"), "utf8"));
  assert.equal(results.ok, false);
  assert.ok(results.results.some((line) => line.startsWith("FAIL  ") && pattern.test(line)), results.results.join("\n"));
  assert.ok(existsSync(join(out, "sway.log")));
  return { dir, out, results };
}

export { wtypeKeycodes, WTYPE_MODIFIER_KEYS, swayTree, paintedScreen, blankScreen, makeTempDir, killRecorded, fakeApp, alive, OUTPUT, PAGE_RECT, FIELD_RECT, script, fakeSway, fakeSwaymsg, fakeWtype, fakeGrim, waylandApp, waylandOptions, withEnv, failingWaylandSmoke, deafChromeOptions, toolClock };
