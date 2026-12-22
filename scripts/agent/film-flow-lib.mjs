import { execFile, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import net from "node:net";
import { homedir } from "node:os";
import { basename, dirname, extname, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { deflateSync } from "node:zlib";
import { INJECTION_ENTITLEMENTS, markAppCopyForgotten, prepareApp } from "../lib/app-copy.mjs";
import { installedCopy } from "../lib/launchservices.mjs";
import { appStatus, resolveSha } from "./warm-main-lib.mjs";

import { isLinuxPackage, linuxDeps } from "./film-flow-linux.mjs";
import { isWindowsPackage, windowsDeps } from "./film-flow-windows.mjs";

export const DEFAULT_FPS = 60;
export const HIGH_FPS = 120;
export const CONTROL_PROTOCOL = 4;
export const SOCKET_NAME = "ArdiaControl.sock";
export const MAX_DATA_DIR_BYTES = 82;
export const DEFAULT_FRAME = [80, 80, 1280, 800];
export const MODES = ["dark", "light", "both"];
export const LAUNCHSERVICES_HELPER = fileURLToPath(new URL("../lib/launchservices.sh", import.meta.url));

const filmPlatform = () => process.env.ARDIA_FILM_PLATFORM || process.platform;
const PLATFORMS = Object.freeze({
  darwin: { takes: "a .app bundle path", isPackage: (path) => path.endsWith(".app"), deps: () => ({}) },
  linux: { takes: "a Linux package, as .tar.xz or its extracted folder", isPackage: isLinuxPackage, deps: linuxDeps },
  win32: { takes: "a Windows package, as its -setup.exe or the installed folder's copy", isPackage: isWindowsPackage, deps: windowsDeps },
});
const platformOf = (name) => PLATFORMS[name] ?? PLATFORMS.darwin;
const DECIDED_TELEMETRY = Object.freeze({ sharing: false, installId: null, decidedAt: 1, askDoneAt: 1 });
const UNDECIDED_TELEMETRY = Object.freeze({ sharing: false, installId: null });

const INSTALLED_ROOTS = [/^\/applications(\/|$)/i, /^\/system(\/|$)/i, /^\/(opt|usr)\/(lib|share)?\/?ardia/i, /\\appdata\\local\\programs\\ardia(\\|$)/i];

const swipeAt = { x: 700, y: 420 };
const swipeStep = (phase, dx) => ({ type: "scroll", native: true, ...swipeAt, dx, phase });
const holdSwipeBack = (label) => [
  {
    type: "rpc",
    method: "input",
    params: { actions: [swipeStep("mayBegin", 0), swipeStep("began", 6), ...Array.from({ length: 4 }, () => swipeStep("changed", 8))] },
    label: `${label}-touch`,
  },
  { type: "wait", ms: 120, label: `${label}-track` },
  {
    type: "rpc",
    method: "input",
    params: { actions: Array.from({ length: 10 }, () => swipeStep("changed", 8)) },
    label: `${label}-pull`,
  },
];

const MEDIA_PAGE = new URL("./film-flow-media.html", import.meta.url).href;
const PEEK_PAGE = new URL("./film-flow-peek.html", import.meta.url).href;
const FORK_PAGE = new URL("./film-flow-fork.html", import.meta.url).href;
const tabListAt = { x: 130, y: 360 };
const listStep = (phase, dy) => ({ type: "scroll", native: true, ...tabListAt, dx: 0, dy, phase });
const scrollTabList = (label) => [
  { type: "rpc", method: "input", params: { actions: [listStep("mayBegin", 0), listStep("began", -4)] }, label: `${label}-touch` },
  ...Array.from({ length: 20 }, (_, n) => [
    { type: "wait", ms: 100, label: `${label}-hold-${n}` },
    { type: "rpc", method: "input", params: { actions: [listStep("changed", n < 10 ? -10 : 10)] }, label: `${label}-move-${n}` },
  ]).flat(),
  { type: "rpc", method: "input", params: { actions: [listStep("ended", 0)] }, label: `${label}-lift` },
];

const inSettings = (actions) => ({ window: "settings", actions });
const lastRowAt = { x: 100, y: 133 };
const lastRowCloseAt = { x: 168, y: 133 };
const pressLastRowClose = (label) => [
  { type: "rpc", method: "input", params: { actions: [{ type: "move", ...lastRowAt }, { type: "move", ...lastRowCloseAt }] }, label: `${label}-hover`, windowMayClose: true },
  { type: "wait", ms: 350, label: `${label}-hovered` },
  { type: "rpc", method: "input", params: { actions: [{ type: "click", ...lastRowCloseAt }] }, label, windowMayClose: true },
  { type: "wait", ms: 1500, label: `${label}-settle`, capture: label },
];
const alongPath = (path, t) => {
  const legs = path.length - 1;
  const at = Math.min(legs - 1, Math.floor(t * legs));
  const local = t * legs - at;
  const [from, to] = [path[at], path[at + 1]];
  return { x: Math.round(from.x + (to.x - from.x) * local), y: Math.round(from.y + (to.y - from.y) * local) };
};
const stroke = (label, after, before, { moves = 16, ms = 35 } = {}) => [
  {
    type: "rpc",
    method: "input",
    params: inSettings([{ type: "move", ...after[0] }, { type: "down", ...after[0] }]),
    beforeParams: inSettings([{ type: "move", ...before[0] }, { type: "down", ...before[0] }]),
    label: `${label}-press`,
  },
  ...Array.from({ length: moves }, (_, n) => [
    { type: "wait", ms, label: `${label}-hold-${n}` },
    {
      type: "rpc",
      method: "input",
      params: inSettings([{ type: "drag", ...alongPath(after, (n + 1) / moves) }]),
      beforeParams: inSettings([{ type: "drag", ...alongPath(before, (n + 1) / moves) }]),
      label: `${label}-move-${n}`,
    },
  ]).flat(),
  { type: "wait", ms: 80, label: `${label}-rest` },
  {
    type: "rpc",
    method: "input",
    params: inSettings([{ type: "up", ...after.at(-1) }]),
    beforeParams: inSettings([{ type: "up", ...before.at(-1) }]),
    label: `${label}-release`,
  },
];
const press = (label, after, before) => ({
  type: "rpc",
  method: "input",
  params: inSettings([{ type: "click", ...after }]),
  beforeParams: inSettings(before ? [{ type: "click", ...before }] : [{ type: "move", x: 600, y: 600 }]),
  label,
});
const ruleFrom = { x: 520, y: 205 };
const ruleTo = { x: 520, y: 300 };
const addRule = (text) => ({
  type: "rpc",
  method: "airTraffic.addRule",
  params: { when: { kind: "contains", text }, open: "tab" },
  label: `add-rule-${text}`,
});
const dragRule = (label, path, { moves = 20, ms = 30, holdAt = 12, holdMs = 1200 } = {}) => [
  { type: "rpc", method: "input", params: inSettings([{ type: "move", ...path[0] }, { type: "down", ...path[0] }]), label: `${label}-press` },
  ...Array.from({ length: moves }, (_, n) => [
    { type: "wait", ms: n === holdAt ? holdMs : ms, label: `${label}-hold-${n}`, ...(n === holdAt ? { capture: "dragging" } : {}) },
    { type: "rpc", method: "input", params: inSettings([{ type: "drag", ...alongPath(path, (n + 1) / moves) }]), label: `${label}-move-${n}` },
  ]).flat(),
  { type: "wait", ms: 120, label: `${label}-rest` },
  { type: "rpc", method: "input", params: inSettings([{ type: "up", ...path.at(-1) }]), label: `${label}-release` },
  { type: "wait", ms: 200, label: `${label}-released` },
  { type: "rpc", method: "input", params: inSettings([{ type: "move", x: path.at(-1).x + 2, y: path.at(-1).y + 2 }]), label: `${label}-repaint` },
  { type: "wait", ms: 200, label: `${label}-repainted` },
  { type: "rpc", method: "input", params: inSettings([{ type: "move", x: path.at(-1).x, y: path.at(-1).y }]), label: `${label}-repaint-again` },
];
const grainDial = { x: 659, y: 448, radius: 19 };
const grainArc = Array.from({ length: 11 }, (_, n) => {
  const turn = (n * 20 * Math.PI) / 180;
  return { x: grainDial.x + grainDial.radius * Math.sin(turn), y: grainDial.y - grainDial.radius * Math.cos(turn) };
});

export const SCENARIOS = Object.freeze({
  omnibox: {
    name: "omnibox",
    description: "Open command bar (Cmd+L), type a query, then dismiss with Escape",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 350, label: "settle-initial" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-l" }] }, label: "open-omnibox" },
      { type: "wait", ms: 300, label: "settle-open" },
      { type: "rpc", method: "input", params: { actions: [{ type: "text", text: "ardia://settings" }] }, label: "type-query" },
      { type: "wait", ms: 400, label: "settle-suggestions" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "escape" }] }, label: "dismiss-omnibox" },
      { type: "wait", ms: 350, label: "settle-dismissed" },
    ],
    keyframes: [
      { label: "initial", atSec: 0.2 },
      { label: "open", atSec: 0.9 },
      { label: "dismissed", atSec: 1.5 },
    ],
  },
  sidebar: {
    name: "sidebar",
    description: "Collapse and re-expand the sidebar with Cmd+S",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", autoHideTabs: false },
      env: {},
    },
    actions: [
      { type: "wait", ms: 350, label: "settle-open" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-s" }] }, label: "collapse-sidebar", motionMs: 150 },
      { type: "wait", ms: 500, label: "settle-collapsed" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-s" }] }, label: "expand-sidebar", motionMs: 150 },
      { type: "wait", ms: 500, label: "settle-expanded" },
    ],
    keyframes: [
      { label: "open", atSec: 0.2 },
      { label: "collapsed", atSec: 0.75 },
      { label: "expanded", atSec: 1.3 },
    ],
  },
  "sidebar-peek": {
    name: "sidebar-peek",
    description: "Reveal the hidden sidebar by hovering the left edge, then hide it by moving away, twice",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: false,
      settings: { tabLayout: "sidebar", addressBar: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "rest-pointer" },
      { type: "wait", ms: 400, label: "settle-hidden" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 1, y: 320 }] }, label: "reveal" },
      { type: "wait", ms: 700, label: "settle-revealed" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "hide" },
      { type: "wait", ms: 800, label: "settle-hidden-again" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 1, y: 320 }] }, label: "reveal-again" },
      { type: "wait", ms: 700, label: "settle-revealed-again" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "hide-again" },
      { type: "wait", ms: 800, label: "settle-final" },
    ],
    keyframes: [
      { label: "hidden", atSec: 0.3 },
      { label: "revealed", atSec: 1.0 },
      { label: "hidden-again", atSec: 1.9 },
    ],
  },
  "sidebar-peek-corners": {
    name: "sidebar-peek-corners",
    description: "Peek the hidden sidebar over a white page at a 5 pt page frame with Liquid Glass on, holding it so its corners can be compared with the page's",
    route: "https://example.com/",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: false,
      settings: { tabLayout: "sidebar", addressBar: "sidebar", pageFrame: 5, interfaceStyle: "glass" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "rest-pointer" },
      { type: "wait", ms: 600, label: "settle-hidden" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 1, y: 320 }] }, label: "reveal" },
      { type: "wait", ms: 1600, label: "hold-revealed" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "hide" },
      { type: "wait", ms: 900, label: "settle-hidden-again" },
    ],
    keyframes: [
      { label: "hidden", atSec: 0.4 },
      { label: "revealed", atSec: 1.9 },
    ],
  },
  "sidebar-peek-corners-classic": {
    name: "sidebar-peek-corners-classic",
    description: "Peek the hidden sidebar over a white page at a 5 pt page frame with Liquid Glass off (classic), holding it so its corners can be compared with the page's",
    route: "https://example.com/",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: false,
      settings: { tabLayout: "sidebar", addressBar: "sidebar", pageFrame: 5, interfaceStyle: "classic" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "rest-pointer" },
      { type: "wait", ms: 600, label: "settle-hidden" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 1, y: 320 }] }, label: "reveal" },
      { type: "wait", ms: 1600, label: "hold-revealed" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "hide" },
      { type: "wait", ms: 900, label: "settle-hidden-again" },
    ],
    keyframes: [
      { label: "hidden", atSec: 0.4 },
      { label: "revealed", atSec: 1.9 },
    ],
  },
  "sidebar-outer-edge": {
    name: "sidebar-outer-edge",
    description: "Reveal the hidden sidebar, let the pointer leave past its outer window edge, come back, then leave and enter the page (both builds need the input method's leave action, so a before build predating it must be this branch with the sidebar change reverted)",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: false,
      settings: { tabLayout: "sidebar", addressBar: "sidebar", interfaceStyle: "classic" },
      profileTheme: {
        stops: [
          { color: { r: 0.55, g: 0.72, b: 1.0 }, x: 0.2, y: 0.2 },
          { color: { r: 1.0, g: 0.72, b: 0.85 }, x: 0.8, y: 0.8 },
        ],
        intensity: 1,
        translucency: 0,
      },
      env: {},
    },
    actions: [
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "rest-pointer" },
      { type: "wait", ms: 400, label: "settle-hidden" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 1, y: 320 }] }, label: "reveal" },
      { type: "wait", ms: 600, label: "settle-revealed" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 14, y: 320 }] }, label: "rest-on-sidebar" },
      { type: "wait", ms: 300, label: "settle-on-sidebar" },
      { type: "rpc", method: "input", params: { actions: [{ type: "leave", x: -6, y: 320 }] }, label: "leave-past-edge" },
      { type: "wait", ms: 900, label: "dwell" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "rest-again" },
      { type: "wait", ms: 300, label: "settle-hidden-again" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 1, y: 320 }] }, label: "reveal-again" },
      { type: "wait", ms: 600, label: "settle-revealed-again" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 14, y: 320 }] }, label: "rest-on-sidebar-again" },
      { type: "wait", ms: 300, label: "settle-on-sidebar-again" },
      { type: "rpc", method: "input", params: { actions: [{ type: "leave", x: -6, y: 320 }] }, label: "leave-before-return" },
      { type: "wait", ms: 150, label: "outside" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 14, y: 320 }] }, label: "return-to-sidebar" },
      { type: "wait", ms: 1000, label: "settle-returned" },
      { type: "rpc", method: "input", params: { actions: [{ type: "leave", x: -6, y: 320 }] }, label: "leave-before-page" },
      { type: "wait", ms: 100, label: "outside-again" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 600, y: 320 }] }, label: "enter-page" },
      { type: "wait", ms: 1500, label: "settle-final" },
    ],
    keyframes: [
      { label: "revealed", atSec: 1.2 },
      { label: "just-left", atSec: 1.45 },
      { label: "dwell-over", atSec: 1.9 },
      { label: "returned", atSec: 4.2 },
      { label: "entered-page", atSec: 4.75 },
    ],
  },
  "ntp-whats-sent": {
    name: "ntp-whats-sent",
    description: "Click What's Sent in the New Tab sharing ask and watch Settings open to the What's sent row",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      telemetry: UNDECIDED_TELEMETRY,
      releaseNotesSeen: true,
      env: {},
    },
    actions: [
      { type: "wait", ms: 1500, label: "settle-new-tab" },
      { type: "rpc", method: "input", params: { actions: [{ type: "move", x: 279, y: 723 }, { type: "down", x: 279, y: 723 }] }, label: "press-whats-sent" },
      { type: "wait", ms: 90, label: "hold-whats-sent" },
      { type: "rpc", method: "input", params: { actions: [{ type: "up", x: 279, y: 723 }] }, label: "release-whats-sent" },
      { type: "wait", ms: 4000, label: "settle-settings" },
    ],
    keyframes: [
      { label: "opened", atSec: 1.6 },
      { label: "lit", atSec: 2.1 },
      { label: "settled", atSec: 4.0 },
    ],
  },
  "settings-updates": {
    name: "settings-updates",
    description: "Open Settings General pane and scroll to the Updates section",
    route: "ardia://settings/general",
    fps: DEFAULT_FPS,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "open_url", params: { url: "ardia://settings/general" }, label: "open-settings-general" },
      { type: "wait", ms: 500, label: "settle-settings" },
      {
        type: "rpc",
        method: "input",
        params: {
          window: "settings",
          actions: [
            { type: "scroll", x: 520, y: 360, dx: 0, dy: -420, phase: "began" },
            { type: "scroll", x: 520, y: 360, dx: 0, dy: -420, phase: "changed" },
            { type: "scroll", x: 520, y: 360, dx: 0, dy: 0, phase: "ended" },
          ],
        },
        label: "scroll-to-updates",
      },
      { type: "wait", ms: 600, label: "settle-updates" },
    ],
    keyframes: [
      { label: "opened", atSec: 0.3 },
      { label: "updates", atSec: 0.95 },
    ],
  },
  "settings-general": {
    name: "settings-general",
    description: "Open Settings General pane and inspect top and scrolled layout",
    route: "ardia://settings/general",
    fps: DEFAULT_FPS,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "open_url", params: { url: "ardia://settings/general" }, label: "open-settings-general" },
      { type: "wait", ms: 500, label: "settle-general" },
      {
        type: "rpc",
        method: "input",
        params: {
          window: "settings",
          actions: [{ type: "scroll", x: 520, y: 360, dx: 0, dy: -180, phase: "changed" }],
        },
        label: "scroll-general",
      },
      { type: "wait", ms: 450, label: "settle-scrolled" },
    ],
    keyframes: [
      { label: "top", atSec: 0.3 },
      { label: "scrolled", atSec: 0.85 },
    ],
  },
  "settings-profile-theme": {
    name: "settings-profile-theme",
    description: "Edit the profile theme in Settings > Profiles: move the main color, add a color, raise intensity, turn up grain, remove the color, pick a preset and open the precise editor",
    route: "ardia://settings/profiles",
    fps: DEFAULT_FPS,
    holdSec: 2,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "open_url", params: { url: "ardia://settings/profiles" }, label: "open-settings-profiles" },
      { type: "wait", ms: 1200, label: "settle-profiles" },
      {
        type: "rpc",
        method: "input",
        params: inSettings([{ type: "scroll", x: 520, y: 360, dx: 0, dy: -400, phase: "changed" }]),
        label: "scroll-to-theme",
      },
      { type: "wait", ms: 900, label: "settle-theme" },
      ...stroke("move-main-color", [{ x: 580, y: 226 }, { x: 540, y: 190 }, { x: 485, y: 172 }], [{ x: 364, y: 212 }, { x: 330, y: 200 }, { x: 292, y: 206 }]),
      { type: "wait", ms: 700, label: "settle-color" },
      press("add-color", { x: 571, y: 352 }, { x: 406, y: 416 }),
      { type: "wait", ms: 1100, label: "settle-added" },
      ...stroke("raise-intensity", [{ x: 541, y: 448 }, { x: 612, y: 448 }], [{ x: 739, y: 245 }, { x: 830, y: 245 }]),
      { type: "wait", ms: 700, label: "settle-intensity" },
      ...stroke("turn-grain", grainArc, [{ x: 563, y: 313 }, { x: 690, y: 313 }], { moves: 20 }),
      { type: "wait", ms: 700, label: "settle-grain" },
      press("remove-color", { x: 538, y: 352 }, { x: 378, y: 416 }),
      { type: "wait", ms: 1100, label: "settle-removed" },
      press("pick-blue", { x: 603, y: 402 }, { x: 657, y: 128 }),
      { type: "wait", ms: 1200, label: "settle-preset" },
      press("open-precise-editor", { x: 516, y: 221, clicks: 2 }),
      { type: "wait", ms: 1800, label: "hold-precise-editor" },
    ],
    keyframes: [
      { label: "start", atSec: 2.0 },
      { label: "moved", atSec: 3.3 },
      { label: "added", atSec: 4.5 },
      { label: "intensity", atSec: 5.9 },
      { label: "grain", atSec: 7.5 },
      { label: "removed", atSec: 8.8 },
      { label: "preset", atSec: 9.9 },
      { label: "precise", atSec: 11.2 },
    ],
  },
  "settings-filter-lists": {
    name: "settings-filter-lists",
    description: "Open Settings Filter lists at launch and hold it past the 20 s blocker call while uBlock Origin's start stalls",
    route: "ardia://settings/filterlists",
    fps: DEFAULT_FPS,
    holdSec: 27,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "open_url", params: { url: "ardia://settings/filterlists" }, label: "open-filter-lists" },
      { type: "wait", ms: 26000, label: "outlast-the-blocker-call" },
    ],
    keyframes: [
      { label: "opened", atSec: 1 },
      { label: "stalled", atSec: 25 },
    ],
  },
  "settings-strip-modes": {
    name: "settings-strip-modes",
    description: "Open Settings Tabs with top tabs and watch the Simple and Genius strip previews loop",
    route: "ardia://settings/tabs",
    fps: DEFAULT_FPS,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "top" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "open_url", params: { url: "ardia://settings/tabs" }, label: "open-settings-tabs" },
      { type: "wait", ms: 4200, label: "watch-previews" },
    ],
    keyframes: [
      { label: "opened", atSec: 0.4 },
      { label: "genius-folding", atSec: 1.6 },
      { label: "genius-playing", atSec: 3.2 },
    ],
  },
  "group-merge": {
    name: "group-merge",
    description: "Group two tabs in a second window, then Merge All Windows into the filmed one and watch whether the group arrives whole",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "new_tab", params: { url: "ardia://history" }, saveAs: "home", label: "open-home-tab" },
      { type: "wait", ms: 500, label: "settle-home" },
      { type: "rpc", method: "windows.create", params: { url: "ardia://bookmarks" }, saveAs: "other", label: "open-other-window" },
      { type: "rpc", method: "new_tab", params: { window: "$other.id", url: "ardia://downloads", background: true }, saveAs: "second", label: "open-second-tab" },
      { type: "rpc", method: "new_tab", params: { window: "$other.id", url: "ardia://newtab", background: true }, saveAs: "third", label: "open-third-tab" },
      {
        type: "rpc",
        method: "apply",
        params: { ops: [{ op: "group.create", tabs: ["$second.tab", "$third.tab"], name: "Reading", color: "blue", pinned: false }] },
        label: "group-in-other-window",
      },
      { type: "wait", ms: 900, label: "settle-before-merge" },
      { type: "rpc", method: "windows.merge", params: { window: "$home.window" }, label: "merge-all-windows" },
      { type: "wait", ms: 700, label: "settle-merge" },
      { type: "rpc", method: "activate_tab", params: { tab: "$home.tab" }, label: "show-home-tab" },
      { type: "wait", ms: 1400, label: "settle-merged" },
    ],
    keyframes: [
      { label: "alone", atSec: 0.4 },
      { label: "merged", atSec: 4.0 },
    ],
  },
  peek: {
    name: "peek",
    description: "Shift-click a link near the top left to Peek it, close it, then Peek and close a link near the bottom right, so the card grows out of and folds back into each link",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", peekModifier: "shift" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "new_tab", params: { url: PEEK_PAGE }, saveAs: "source", label: "open-source" },
      { type: "wait", ms: 1500, label: "settle-source" },
      { type: "rpc", method: "tabs.click", params: { tab: "$source.tab", x: 120, y: 70, modifiers: 8, force: true }, label: "peek-top-left", motionMs: 300 },
      { type: "wait", ms: 1600, label: "settle-top-left" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "escape" }] }, label: "close-top-left", motionMs: 200 },
      { type: "wait", ms: 1000, label: "settle-closed" },
      { type: "rpc", method: "tabs.click", params: { tab: "$source.tab", x: 900, y: 640, modifiers: 8, force: true }, label: "peek-bottom-right", motionMs: 300 },
      { type: "wait", ms: 1600, label: "settle-bottom-right" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "escape" }] }, label: "close-bottom-right", motionMs: 200 },
      { type: "wait", ms: 1000, label: "settle-final" },
    ],
    keyframes: [
      { label: "source", atSec: 1.2 },
      { label: "top-left-open", atSec: 3.2 },
      { label: "bottom-right-open", atSec: 6.0 },
    ],
  },
  "split-view": {
    name: "split-view",
    description: "Open two tabs, join them in a horizontal split view, and resize panes",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "rpc", method: "new_tab", params: { url: "ardia://history" }, saveAs: "leftTab", label: "open-left-tab" },
      { type: "rpc", method: "new_tab", params: { url: "ardia://bookmarks" }, saveAs: "rightTab", label: "open-right-tab" },
      { type: "wait", ms: 350, label: "settle-tabs" },
      {
        type: "rpc",
        method: "splits.create",
        params: { tabs: ["$leftTab.tab", "$rightTab.tab"], orientation: "horizontal" },
        saveAs: "split",
        label: "create-split",
      },
      { type: "wait", ms: 450, label: "settle-split" },
      {
        type: "rpc",
        method: "splits.resize",
        params: { split: "$split.id", sizes: [0.65, 0.35] },
        label: "resize-split",
      },
      { type: "wait", ms: 450, label: "settle-resized" },
    ],
    keyframes: [
      { label: "single", atSec: 0.2 },
      { label: "split", atSec: 0.75 },
      { label: "resized", atSec: 1.2 },
    ],
  },
  "swipe-history": {
    name: "swipe-history",
    description: "Hold a two-finger swipe back until the history list opens and never lift, as when macOS drops the gesture's end, then press Escape; hold it open again and switch tabs",
    route: "https://example.com/",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 1500, label: "settle-start" },
      { type: "rpc", method: "new_tab", params: { url: "https://example.com/", background: true }, saveAs: "other", label: "open-other-tab" },
      { type: "rpc", method: "new_tab", params: { url: "https://example.com/" }, saveAs: "swiped", label: "open-swiped-tab" },
      { type: "wait", ms: 1200, label: "settle-first-page" },
      { type: "rpc", method: "navigate", params: { tab: "$swiped.tab", url: "https://example.org/" }, label: "visit-second-page" },
      { type: "wait", ms: 1500, label: "settle-second-page" },
      { type: "rpc", method: "navigate", params: { tab: "$swiped.tab", url: "https://example.net/" }, label: "visit-third-page" },
      { type: "wait", ms: 2000, label: "settle-history", capture: "page" },
      ...holdSwipeBack("first-swipe"),
      { type: "wait", ms: 1200, label: "settle-list", capture: "list-held" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "escape" }] }, label: "press-escape" },
      { type: "wait", ms: 1200, label: "settle-escape", capture: "after-escape" },
      ...holdSwipeBack("second-swipe"),
      { type: "wait", ms: 1200, label: "settle-list-again", capture: "list-held-again" },
      { type: "rpc", method: "activate_tab", params: { tab: "$other.tab" }, label: "switch-tab" },
      { type: "wait", ms: 1200, label: "settle-switch", capture: "after-tab-switch" },
    ],
    keyframes: [
      { label: "page", atSec: 6.0 },
      { label: "list-held", atSec: 7.4 },
      { label: "after-escape", atSec: 8.6 },
      { label: "list-held-again", atSec: 9.95 },
      { label: "after-tab-switch", atSec: 11.15 },
    ],
  },
  "page-overlays": {
    name: "page-overlays",
    description: "Open Find (Cmd+F) and zoom in (Cmd+=) on a page with the sidebar open and the address in the toolbar, then open a background tab so its toast arrives",
    route: "https://example.com/",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 1500, label: "settle-page" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-f" }] }, label: "open-find" },
      { type: "wait", ms: 300, label: "settle-find" },
      { type: "rpc", method: "input", params: { actions: [{ type: "text", text: "example" }] }, label: "type-query" },
      { type: "wait", ms: 500, label: "settle-query", capture: "find" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-=" }] }, label: "zoom-in" },
      { type: "wait", ms: 700, label: "settle-zoom", capture: "zoom" },
      { type: "rpc", method: "new_tab", params: { url: "https://example.org/", background: true }, label: "open-background-tab" },
      { type: "wait", ms: 900, label: "settle-toast", capture: "toast" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "escape" }] }, label: "close-find" },
      { type: "wait", ms: 1200, label: "settle-final", capture: "find-closed" },
    ],
    keyframes: [
      { label: "page", atSec: 0.2 },
      { label: "find", atSec: 2.175 },
      { label: "zoom", atSec: 2.825 },
      { label: "toast", atSec: 3.675 },
      { label: "find-closed", atSec: 4.8 },
    ],
  },
  "update-button": {
    name: "update-button",
    description: "Show pending Update button via ARDIA_TEST_PENDING_UPDATE and toggle address bar placement",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "sidebar" },
      env: { ARDIA_TEST_PENDING_UPDATE: "99.0.0" },
    },
    actions: [
      { type: "wait", ms: 450, label: "settle-sidebar-update-button" },
      { type: "rpc", method: "settings.set", params: { values: { addressBar: "toolbar" } }, label: "switch-to-toolbar" },
      { type: "wait", ms: 500, label: "settle-toolbar-update-button" },
      { type: "rpc", method: "settings.set", params: { values: { addressBar: "sidebar" } }, label: "restore-sidebar" },
      { type: "wait", ms: 400, label: "settle-restored" },
    ],
    keyframes: [
      { label: "sidebar", atSec: 0.3 },
      { label: "toolbar", atSec: 0.85 },
      { label: "restored", atSec: 1.3 },
    ],
  },
  "minimalism-top-tabs": {
    name: "minimalism-top-tabs",
    description: "With top tabs, turn Minimalism on so the toolbar leaves and only the tabs and the page remain, open the command bar with Cmd+L, then turn Minimalism off again",
    route: "ardia://history",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "top", autoHideTabs: false, minimalismMode: false, addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 600, label: "settle-toolbar" },
      { type: "rpc", method: "settings.set", params: { values: { minimalismMode: true } }, label: "minimalism-on" },
      { type: "wait", ms: 700, label: "settle-minimal" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-l" }] }, label: "open-command-bar" },
      { type: "wait", ms: 700, label: "settle-command-bar" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "escape" }] }, label: "dismiss-command-bar" },
      { type: "wait", ms: 500, label: "settle-dismissed" },
      { type: "rpc", method: "settings.set", params: { values: { minimalismMode: false } }, label: "minimalism-off" },
      { type: "wait", ms: 700, label: "settle-restored" },
    ],
    keyframes: [
      { label: "toolbar", atSec: 0.4 },
      { label: "minimal", atSec: 1.1 },
      { label: "command-bar", atSec: 1.8 },
      { label: "dismissed", atSec: 2.4 },
      { label: "restored", atSec: 3.1 },
    ],
  },
  "media-marquee": {
    name: "media-marquee",
    description: "Play a silent clip with a long title in a background tab so the sidebar player's title scrolls, then scroll the tab list: an ambient loop holds still through the gesture and resumes where it stopped",
    route: "ardia://newtab",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "sidebar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 1200, label: "settle-start" },
      ...Array.from({ length: 16 }, (_, n) => ({
        type: "rpc",
        method: "new_tab",
        params: { url: "ardia://newtab", background: true },
        label: `open-filler-${n}`,
      })),
      { type: "rpc", method: "new_tab", params: { url: MEDIA_PAGE }, saveAs: "media", label: "open-media" },
      { type: "wait", ms: 1500, label: "settle-media" },
      { type: "rpc", method: "tabs.click", params: { tab: "$media.tab", x: 320, y: 240, force: true }, label: "play" },
      { type: "wait", ms: 600, label: "settle-play" },
      { type: "rpc", method: "activate_tab", params: { tab: "tab-ff-1" }, label: "background-media" },
      { type: "wait", ms: 3500, label: "marquee-scrolling", capture: "scrolling" },
      ...scrollTabList("tab-list"),
      { type: "wait", ms: 2500, label: "settle-resumed", capture: "resumed" },
    ],
    keyframes: [
      { label: "scrolling", atSec: 6.3 },
      { label: "held", atSec: 8.0 },
      { label: "resumed", atSec: 10.5 },
    ],
  },
  "page-loading": {
    name: "page-loading",
    description: "Open a page whose headers arrive after 1.5 s and whose body then streams for 6 s, so the address-field load fill, the toolbar Stop button and the page loading glow show for the whole load and clear once it ends",
    route: "ardia://newtab",
    fixture: "slow-page",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 1500, label: "settle-start" },
      { type: "rpc", method: "new_tab", params: { url: "$fixture.url", background: false }, label: "open-slow-page" },
      { type: "wait", ms: 1000, label: "waiting-for-headers", capture: "waiting" },
      { type: "wait", ms: 4000, label: "streaming-body", capture: "streaming" },
      { type: "wait", ms: 4500, label: "settle-loaded", capture: "loaded" },
    ],
    keyframes: [
      { label: "waiting", atSec: 2.5 },
      { label: "streaming", atSec: 6.5 },
      { label: "loaded", atSec: 11.0 },
    ],
  },
  "tab-clone": {
    name: "tab-clone",
    description: "An agent forks the person's scrolled tab and clicks in its copy: tabs.clone keeps the person's tab active and untouched while the copy carries the same session storage and scroll; before, tabs.duplicate took over the person's view",
    route: "ardia://newtab",
    fps: HIGH_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 1200, label: "settle-start" },
      { type: "rpc", method: "new_tab", params: { url: FORK_PAGE }, saveAs: "page", label: "open-page" },
      { type: "wait", ms: 1500, label: "settle-page" },
      { type: "rpc", method: "tabs.input", params: { tab: "$page.tab", action: "wheel", x: 540, y: 400, deltaX: 0, deltaY: 900 }, label: "person-scrolls" },
      { type: "wait", ms: 1000, label: "settle-scrolled", capture: "scrolled" },
      {
        type: "rpc",
        method: "tabs.clone",
        params: { tab: "$page.tab" },
        fallback: { method: "tabs.duplicate", params: { tab: "$page.tab" }, alias: { tabId: "id" } },
        saveAs: "fork",
        label: "agent-forks",
      },
      { type: "wait", ms: 1500, label: "settle-forked", capture: "forked" },
      { type: "rpc", method: "tabs.hold", params: { session: "film", tabs: ["$fork.tabId"], live: true }, label: "agent-holds-copy" },
      { type: "rpc", method: "tabs.input", params: { tab: "$fork.tabId", action: "click", x: 939, y: 677 }, label: "agent-clicks-copy" },
      { type: "wait", ms: 1500, label: "settle-acted", capture: "acted" },
      { type: "rpc", method: "activate_tab", params: { tab: "$fork.tabId" }, label: "reveal-copy" },
      { type: "wait", ms: 1500, label: "settle-revealed", capture: "revealed" },
    ],
    keyframes: [
      { label: "scrolled", atSec: 4.2 },
      { label: "forked", atSec: 5.8 },
      { label: "acted", atSec: 7.3 },
      { label: "revealed", atSec: 8.8 },
    ],
  },
  "close-last-tab-home": {
    name: "close-last-tab-home",
    description: "With a custom New Tab address and a sleeping Top App, press the last tab's close button again and again: the first press lands on the New Tab home, the next closes the window the way Cmd-W does instead of reopening the same home forever",
    route: "https://example.com/",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    holdSec: 9,
    actions: [
      { type: "wait", ms: 1200, label: "settle-start" },
      {
        type: "rpc",
        method: "settings.set",
        params: { values: { newTabOpens: "page", newTabUrl: "https://example.org/", warnBeforeClosingLastTab: false, warnBeforeClosingWindow: false } },
        label: "custom-new-tab-address",
      },
      { type: "rpc", method: "new_tab", params: { url: "https://example.net/", background: true }, saveAs: "app", label: "open-top-app" },
      { type: "wait", ms: 600, label: "settle-top-app" },
      { type: "rpc", method: "apply", params: { ops: [{ op: "tab.pin", tabs: ["$app.tab"], as: "tile" }] }, label: "pin-top-app" },
      { type: "rpc", method: "apply", params: { ops: [{ op: "tab.sleep", tabs: ["$app.tab"] }] }, label: "sleep-top-app" },
      { type: "wait", ms: 1200, label: "settle-sleeping", capture: "start" },
      ...pressLastRowClose("press-1"),
      ...pressLastRowClose("press-2"),
      ...pressLastRowClose("press-3"),
      ...pressLastRowClose("press-4"),
    ],
    keyframes: [
      { label: "start", atSec: 4.0 },
      { label: "press-1", atSec: 6.2 },
      { label: "press-2", atSec: 8.1 },
      { label: "press-4", atSec: 12.0 },
    ],
  },
  "cmd-t-pinned": {
    name: "cmd-t-pinned",
    description: "On a pinned tab with New tabs opening a page, press Cmd+T, type the pinned tab's own address and press Return: the address opens in the new tab instead of Switch to Tab landing back on the pinned one",
    route: "https://example.com/",
    fps: DEFAULT_FPS,
    window: "main",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar", addressBar: "toolbar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 1500, label: "settle-start" },
      { type: "rpc", method: "settings.set", params: { values: { newTabOpens: "page", commandBarSwitchToTab: true } }, label: "new-tabs-open-a-page" },
      { type: "rpc", method: "status", saveAs: "st", label: "read-active-tab" },
      { type: "rpc", method: "apply", params: { ops: [{ op: "tab.pin", tabs: ["$st.activeTab"], as: "row" }] }, label: "pin-the-tab" },
      { type: "wait", ms: 1200, label: "settle-pinned", capture: "pinned" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "cmd-t" }] }, label: "command-t" },
      { type: "wait", ms: 900, label: "settle-new-tab" },
      { type: "rpc", method: "input", params: { actions: [{ type: "text", text: "https://example.com/" }] }, label: "type-pinned-address" },
      { type: "wait", ms: 1200, label: "settle-typed", capture: "typed" },
      { type: "rpc", method: "input", params: { actions: [{ type: "key", key: "enter" }] }, label: "press-return" },
      { type: "wait", ms: 2000, label: "settle-return", capture: "after-return" },
    ],
    keyframes: [
      { label: "pinned", atSec: 2.5 },
      { label: "typed", atSec: 4.6 },
      { label: "after-return", atSec: 6.8 },
    ],
  },
  "settings-rule-drag": {
    name: "settings-rule-drag",
    description: "Seed three link-routing rules, open Settings > Automations and drag the first rule below the others, holding mid-drag so the dragged rule's chip and its shadow show",
    route: "ardia://settings/automations",
    fps: DEFAULT_FPS,
    window: "settings",
    seed: {
      sidebarOpen: true,
      settings: { tabLayout: "sidebar" },
      env: {},
    },
    actions: [
      { type: "wait", ms: 800, label: "settle-start" },
      addRule("alpha"),
      addRule("bravo"),
      addRule("charlie"),
      { type: "rpc", method: "open_url", params: { url: "ardia://settings/automations" }, label: "open-automations" },
      { type: "wait", ms: 1500, label: "settle-automations" },
      {
        type: "rpc",
        method: "input",
        params: inSettings([
          { type: "scroll", x: 520, y: 360, dx: 0, dy: -600, phase: "began" },
          { type: "scroll", x: 520, y: 360, dx: 0, dy: -600, phase: "changed" },
          { type: "scroll", x: 520, y: 360, dx: 0, dy: 0, phase: "ended" },
        ]),
        label: "scroll-to-link-routing",
      },
      { type: "wait", ms: 1200, label: "settle-scrolled", capture: "rules" },
      ...dragRule("drag-rule", [ruleFrom, { x: ruleFrom.x + 30, y: ruleFrom.y + 20 }, ruleTo]),
      { type: "wait", ms: 1500, label: "settle-dropped", capture: "dropped" },
    ],
    keyframes: [
      { label: "rules", atSec: 3.0 },
      { label: "dragging", atSec: 5.0 },
      { label: "dropped", atSec: 7.0 },
    ],
  },
});

export const SLOW_PAGE = Object.freeze({ headerDelayMs: 1500, chunks: 30, chunkMs: 200 });

export function serveSlowPage({ headerDelayMs, chunks, chunkMs } = SLOW_PAGE) {
  const timers = new Set();
  const later = (ms, run) => {
    const timer = setTimeout(() => {
      timers.delete(timer);
      run();
    }, ms);
    timers.add(timer);
  };
  const server = createServer((_request, response) => {
    later(headerDelayMs, () => {
      response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store" });
      response.write("<!doctype html><title>Slow page</title><body style=\"font:16px system-ui;margin:32px\"><h1>Slow page</h1>");
      const stream = (left) => {
        if (left === 0) return response.end("<p>Loaded.</p></body>");
        response.write(`<p>Chunk ${chunks - left + 1} of ${chunks}</p>${" ".repeat(2048)}`);
        later(chunkMs, () => stream(left - 1));
      };
      stream(chunks);
    });
  });
  return new Promise((done, fail) => {
    server.once("error", fail);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      done({
        url: `http://127.0.0.1:${port}/`,
        close: () => {
          for (const timer of timers) clearTimeout(timer);
          timers.clear();
          server.closeAllConnections();
          server.close();
        },
      });
    });
  });
}

const FIXTURES = Object.freeze({ "slow-page": serveSlowPage });

export class UsageError extends Error {
  constructor(message) {
    super(message);
    this.exitCode = 64;
  }
}

export function listScenarios() {
  return Object.values(SCENARIOS).map((scenario) => ({
    name: scenario.name,
    description: scenario.description,
    route: scenario.route,
    fps: scenario.fps,
    window: scenario.window,
    steps: scenario.actions.map((action) => action.label),
    keyframes: scenario.keyframes.map((kf) => ({ ...kf })),
  }));
}

export function formatScenarioList() {
  const rows = listScenarios();
  const width = Math.max(...rows.map((row) => row.name.length));
  return rows
    .map((row) => [
      `${row.name.padEnd(width)}  ${row.route}  (${row.fps}fps, ${row.window})`,
      `${"".padEnd(width)}  ${row.description}`,
      `${"".padEnd(width)}  steps: ${row.steps.join(" -> ")}`,
      `${"".padEnd(width)}  keyframes: ${row.keyframes.map((kf) => `${kf.label}@${kf.atSec}s`).join(", ")}`,
    ].join("\n"))
    .join("\n\n");
}

export function getScenario(name) {
  if (typeof name !== "string" || !Object.hasOwn(SCENARIOS, name)) {
    throw new UsageError(`unknown scenario "${name}"; choose one of: ${Object.keys(SCENARIOS).join(", ")}`);
  }
  return SCENARIOS[name];
}

export function realizePath(targetPath) {
  const absolute = resolve(targetPath);
  const missing = [];
  let current = absolute;
  while (!existsSync(current)) {
    const parent = dirname(current);
    if (parent === current) return absolute;
    missing.push(basename(current));
    current = parent;
  }
  let base;
  try {
    base = realpathSync(current);
  } catch {
    base = current;
  }
  return missing.length ? join(base, ...missing.reverse()) : base;
}

export function isPathInsideOrEqual(candidatePath, containerDir) {
  const rel = relative(realizePath(containerDir), realizePath(candidatePath));
  return rel === "" || (!rel.startsWith("..") && !isAbsolute(rel));
}

export function checkAppPath(appPath, { real = realizePath, home = homedir(), requireExists = false, platform = filmPlatform() } = {}) {
  if (!appPath) throw new UsageError("app path must not be empty");
  const resolved = real(resolve(appPath));
  for (const candidate of [resolve(appPath), resolved]) {
    if (INSTALLED_ROOTS.some((pattern) => pattern.test(candidate)) || installedCopy(candidate, undefined, home)) {
      throw new UsageError(`refusing installed app bundle: ${appPath}`);
    }
  }
  if (!platformOf(platform).isPackage(resolved)) {
    throw new UsageError(`expected ${platformOf(platform).takes}, got ${appPath}`);
  }
  if (requireExists && !existsSync(resolved)) {
    throw new Error(`app bundle does not exist: ${resolved}`);
  }
  return resolved;
}

export function checkDataDir(dataDir, home = homedir()) {
  const realHome = realizePath(home);
  const resolved = realizePath(dataDir);
  if (!isPathInsideOrEqual(resolved, realHome) || resolved === realHome) {
    throw new Error(`scratch ARDIA_DATA_DIR must sit under ${realHome}: ${resolved}`);
  }
  if (Buffer.byteLength(resolved) > MAX_DATA_DIR_BYTES) {
    throw new Error(`scratch ARDIA_DATA_DIR is ${Buffer.byteLength(resolved)} bytes; ${SOCKET_NAME} requires <= ${MAX_DATA_DIR_BYTES}: ${resolved}`);
  }
  return resolved;
}

export function parseArgs(argv) {
  const options = {
    list: false,
    scenario: null,
    before: null,
    base: "origin/main",
    after: null,
    out: null,
    mode: "dark",
    dryRun: false,
    json: false,
    timeoutSeconds: 60,
    scratchRoot: null,
    help: false,
  };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const nextValue = () => {
      const value = argv[i + 1];
      if (value === undefined || value.startsWith("-")) throw new UsageError(`${flag} requires a value`);
      i += 1;
      return value;
    };
    if (flag === "-h" || flag === "--help") options.help = true;
    else if (flag === "--list") options.list = true;
    else if (flag === "--scenario") options.scenario = nextValue();
    else if (flag === "--before") options.before = nextValue();
    else if (flag === "--base") options.base = nextValue();
    else if (flag === "--after") options.after = nextValue();
    else if (flag === "--out") options.out = nextValue();
    else if (flag === "--mode") options.mode = nextValue();
    else if (flag === "--dry-run") options.dryRun = true;
    else if (flag === "--json") options.json = true;
    else if (flag === "--scratch-root") options.scratchRoot = nextValue();
    else if (flag === "--timeout-seconds") {
      const parsed = Number(nextValue());
      if (!Number.isFinite(parsed) || parsed <= 0) throw new UsageError("--timeout-seconds must be a positive number");
      options.timeoutSeconds = parsed;
    } else {
      throw new UsageError(`unknown argument: ${flag}`);
    }
  }
  if (options.help || options.list) return options;
  if (!options.scenario) throw new UsageError("--scenario is required (use --list to inspect available scenarios)");
  getScenario(options.scenario);
  if (!options.before || !options.after || !options.out) {
    throw new UsageError("--scenario, --before, --after, and --out are required");
  }
  if (!MODES.includes(options.mode)) {
    throw new UsageError(`--mode must be one of ${MODES.join("|")}, got "${options.mode}"`);
  }
  if (options.before === WARM_MAIN_BEFORE) options.before = resolveWarmBefore(options.base);
  options.before = checkAppPath(options.before, { requireExists: !options.dryRun });
  options.after = checkAppPath(options.after, { requireExists: !options.dryRun });
  options.out = resolve(options.out);
  return options;
}

export const WARM_MAIN_BEFORE = "main";

export function resolveWarmBefore(base = "origin/main", { env = process.env, home = homedir(), cwd = process.cwd() } = {}) {
  const sha = resolveSha(base, { cwd });
  if (!sha) throw new UsageError(`--base ${base} isn't a commit here; fetch it or pass --before <app-path>`);
  const status = appStatus({ env, home, sha });
  if (!status.matches) {
    const found = status.present ? `is stamped ${status.sha ?? "with nothing"}` : "doesn't exist";
    throw new UsageError(`--before main needs the prebuilt ${status.path} built from ${sha}, but it ${found}; run scripts/agent/warm-main --sync --app or pass --before <app-path>`);
  }
  return status.path;
}

export function clampKeyframeSec(atSec, lastFrameSec) {
  const rounded = Math.round(Math.max(0, atSec) * 1000) / 1000;
  if (typeof lastFrameSec !== "number" || !Number.isFinite(lastFrameSec) || lastFrameSec < 0) return rounded;
  return Math.min(rounded, Math.floor(lastFrameSec * 1000) / 1000);
}

export function resolveModes(mode) {
  return mode === "both" ? ["dark", "light"] : [mode];
}

export function pickScratchSpec({ scratchRoot, home = homedir(), runId }) {
  const realHome = realizePath(home);
  const candidates = scratchRoot
    ? [{ parent: realizePath(scratchRoot), prefix: "ff-" }]
    : [
        { parent: join(realHome, "ardia-scratch"), prefix: "ff-" },
        { parent: realHome, prefix: ".ff-" },
      ];
  const suffixLen = Math.max(6, String(runId ?? "").length);
  const probeSuffix = "x".repeat(suffixLen);
  for (const candidate of candidates) {
    const sample = join(candidate.parent, `${candidate.prefix}${probeSuffix}`, "d-a");
    if (Buffer.byteLength(sample) <= MAX_DATA_DIR_BYTES && isPathInsideOrEqual(candidate.parent, realHome)) {
      return {
        scratchParent: candidate.parent,
        scratchPrefix: candidate.prefix,
        runScratch: join(candidate.parent, `${candidate.prefix}${runId}`),
      };
    }
  }
  throw new Error(`cannot allocate a private scratch directory <= ${MAX_DATA_DIR_BYTES} bytes under ${realHome}`);
}

export function pickScratchBase({ scratchRoot, home = homedir(), runId }) {
  return pickScratchSpec({ scratchRoot, home, runId }).runScratch;
}

export function assertOutputsOutsideDir(outputPaths, containerDir, label = "scratch run directory") {
  for (const outputPath of outputPaths) {
    if (isPathInsideOrEqual(outputPath, containerDir)) {
      throw new UsageError(`output path ${outputPath} must not be inside ${label} ${containerDir}`);
    }
  }
}

export function findSyncAnchor(actions) {
  for (let i = 1; i < actions.length; i += 1) {
    if (actions[i].type === "rpc" && actions[i - 1].type === "wait") {
      return {
        index: i,
        label: actions[i].label,
        leadInSec: Math.round((Number(actions[i - 1].ms) / 1000) * 1000) / 1000,
      };
    }
  }
  const firstRpc = actions.findIndex((action) => action.type === "rpc");
  if (firstRpc >= 0) {
    return { index: firstRpc, label: actions[firstRpc].label, leadInSec: 0 };
  }
  return { index: 0, label: actions[0]?.label ?? "start", leadInSec: 0 };
}

export function parseLastFrameTimestampMs(framesText) {
  const lines = String(framesText ?? "").split("\n");
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const match = /^(\d+(?:\.\d+)?)\s+slot\s+\d+/.exec(lines[i].trim());
    if (match) return Number(match[1]);
  }
  return null;
}

function probeFrameTimes(videoPath) {
  const result = spawnSync("ffprobe", [
    "-v", "error", "-threads", "1", "-select_streams", "v:0",
    "-show_entries", "frame=best_effort_timestamp_time", "-of", "json", videoPath,
  ], { encoding: "utf8", timeout: 120_000, maxBuffer: 16 * 1024 * 1024 });
  if (result.status !== 0) throw new Error(`ffprobe failed for ${videoPath}: ${result.error?.message ?? result.stderr?.trim() ?? result.signal}`);
  const { frames = [] } = JSON.parse(result.stdout);
  const timestamps = frames.map((frame) => Number(frame.best_effort_timestamp_time)).filter(Number.isFinite);
  return timestamps.map((time) => time - timestamps[0]);
}

function minimumMotionFrames(durationSec, fps) {
  return Math.max(2, Math.floor(durationSec * fps / 2 + 1e-6));
}

export function assertMotionCoverage(videoPath, intervals, { fps = DEFAULT_FPS, probe = probeFrameTimes } = {}) {
  if (!Array.isArray(intervals)) throw new Error("expected motion intervals");
  if (!intervals.length) return [];
  if (!Number.isFinite(fps) || fps <= 0) throw new Error("expected positive motion fps");
  function check(source, times) {
    const distinct = [...new Set(times)].sort((a, b) => a - b);
    return intervals.map(({ startSec, endSec, label = "motion" }) => {
      if (!Number.isFinite(startSec) || !Number.isFinite(endSec) || startSec < 0 || endSec <= startSec) {
        throw new Error(`invalid motion interval for ${label}: ${startSec}–${endSec}s`);
      }
      const frames = distinct.filter((time) => time >= startSec && time < endSec);
      const minimum = minimumMotionFrames(endSec - startSec, fps);
      let previous = startSec;
      let maxGapSec = 0;
      for (const time of [...frames, endSec]) {
        maxGapSec = Math.max(maxGapSec, time - previous);
        previous = time;
      }
      if (frames.length < minimum || maxGapSec > Math.max(0.1, 3 / fps) + 1e-6) {
        throw new Error(
          `Sparse motion in ${source} during ${label} (${startSec.toFixed(3)}–${endSec.toFixed(3)}s): ` +
          `${frames.length} frames (minimum ${minimum}), longest gap ${Math.round(maxGapSec * 1000)}ms. Recapture before combining.`,
        );
      }
      return { label, frames: frames.length, maxGapSec };
    });
  }
  const coverage = check(videoPath, probe(videoPath));
  const log = videoPath.replace(/\.mp4$/i, ".frames.txt");
  if (log === videoPath || !existsSync(log)) return coverage;
  const slots = readFileSync(log, "utf8").matchAll(/^\d+(?:\.\d+)?\s+slot\s+(\d+)/gm);
  return check(log, Array.from(slots, (match) => Number(match[1]) / DEFAULT_FPS));
}

export const FOOTAGE_SAMPLE = Object.freeze({ width: 160, height: 100 });
const FLAT_RANGE = 6;
const MOVED_BY = 12;
const MOVED_PIXELS = 8;
const BLACK = 3;
const BLACK_SHARE = 0.05;

function sampleFootage(videoPath) {
  const { width, height } = FOOTAGE_SAMPLE;
  const result = spawnSync("ffmpeg", [
    "-v", "error", "-i", videoPath, "-vf", `fps=${DEFAULT_FPS},scale=${width}:${height}:flags=area,format=gray`, "-f", "rawvideo", "-",
  ], { timeout: 120_000, maxBuffer: 1 << 29 });
  if (result.status !== 0) throw new Error(`ffmpeg couldn't read ${videoPath}: ${result.error?.message ?? result.stderr?.toString().trim()}`);
  const size = width * height;
  return Array.from({ length: Math.floor(result.stdout.length / size) }, (_, at) => result.stdout.subarray(at * size, (at + 1) * size));
}

function movedBetween(before, after) {
  let moved = 0;
  for (let at = 0; at < before.length; at += 1) if (Math.abs(before[at] - after[at]) > MOVED_BY) moved += 1;
  return moved >= MOVED_PIXELS;
}

export function inspectFootage(videoPath, { anchorSec = 0, mode, side, fps = DEFAULT_FPS, sample = sampleFootage }) {
  const frames = sample(videoPath);
  if (!frames.length) throw new Error(`The ${side} capture has no frames: ${videoPath}`);
  const shown = frames.slice(Math.min(frames.length - 1, Math.max(0, Math.floor(anchorSec * fps))));
  if (shown.every((frame) => Math.max(...frame) - Math.min(...frame) < FLAT_RANGE)) {
    throw new Error(`The ${side} capture is blank: every frame from the first action on is one flat colour`);
  }
  const last = shown.at(-1);
  const black = last.reduce((count, value) => count + (value <= BLACK), 0) / last.length;
  if (mode === "light" && black > BLACK_SHARE) {
    throw new Error(
      `The ${side} capture shows ${Math.round(black * 100)}% solid black in light mode: this build films see-through areas as black, ` +
      "which hides the sidebar and its text. Use a newer build, or film --mode dark",
    );
  }
  return { frames: shown.length, moves: shown.some((frame) => movedBetween(shown[0], frame)) };
}

export function assertSomethingMoves(before, after) {
  if (!before.moves && !after.moves) {
    throw new Error("Neither side changes after the first action, so this video proves nothing: check that the scenario's clicks land, and that the window kept drawing");
  }
}

export function computeSyncOffsets({ beforeAnchorSec = 0, afterAnchorSec = 0, leadInSec = 0 } = {}) {
  const bAnchor = Math.max(0, Number(beforeAnchorSec) || 0);
  const aAnchor = Math.max(0, Number(afterAnchorSec) || 0);
  const lead = Math.max(0, Number(leadInSec) || 0);
  const sharedLead = Math.min(lead, bAnchor, aAnchor);
  const roundMs = (sec) => Math.round(Math.max(0, sec) * 1000) / 1000;
  return {
    beforeTrimSec: roundMs(bAnchor - sharedLead),
    afterTrimSec: roundMs(aAnchor - sharedLead),
    anchorOutputSec: roundMs(sharedLead),
  };
}

export function buildLaunchEnv({ dataDir, frameTapDir, extraEnv = {} }) {
  return {
    ARDIA_BACKGROUND: "1",
    ARDIA_DATA_DIR: dataDir,
    ARDIA_TEST_INPUT: "1",
    ARDIA_FRAME_TAP: frameTapDir,
    ...extraEnv,
  };
}

export function buildOpenArgs({ appCopy, env, logPath }) {
  const restEnv = Object.entries(env)
    .filter(([key, value]) => key !== "ARDIA_BACKGROUND" && value !== undefined && value !== null)
    .flatMap(([key, value]) => ["--env", `${key}=${value}`]);
  return ["-g", "-n", "--env", "ARDIA_BACKGROUND=1", ...restEnv, "--stdout", logPath, "--stderr", logPath, appCopy];
}

export function buildSessionSeed({ scenario, mode }) {
  const now = 1;
  const tabId = "tab-ff-1";
  const windowId = "w1";
  return {
    version: 2,
    profiles: {
      default: {
        id: "default",
        name: "Personal",
        color: "plum",
        icon: null,
        createdAt: now,
        ...(scenario.seed?.profileTheme ? { theme: scenario.seed.profileTheme } : {}),
      },
    },
    profileOrder: ["default"],
    windows: [
      {
        id: windowId,
        profileId: "default",
        incognito: false,
        sidebarOpen: scenario.seed?.sidebarOpen ?? true,
        frame: [...DEFAULT_FRAME],
        createdAt: now,
        tabIds: [tabId],
        activeTabIds: { default: tabId },
      },
    ],
    windowOrder: [windowId],
    focusedWindowId: windowId,
    tabs: [
      {
        id: tabId,
        windowId,
        profileId: "default",
        url: scenario.route.startsWith("ardia://settings") ? "" : scenario.route,
        title: "New Tab",
        favicon: null,
        pinned: false,
        muted: false,
        zoom: 1,
        customTitle: null,
        customIcon: null,
        pinnedUrl: null,
        openerId: null,
        createdAt: now,
        lastActiveAt: now,
      },
    ],
    groups: [],
    splits: [],
    closedTabs: [],
    closedWindows: [],
    closedGroups: [],
    cleanedTabs: [],
    settings: {
      appearance: mode,
      cliControl: true,
      restoreSession: true,
      warnBeforeQuitting: false,
      warnBeforeClosingWindow: false,
      warnBeforeClosingLastTab: false,
      ...(scenario.seed?.settings ?? {}),
    },
  };
}

export function buildSideBySideFilterGraph({ fps = DEFAULT_FPS, dividerWidth = 4, beforeTrimSec = 0, afterTrimSec = 0, holdSec = 0 } = {}) {
  const trimExpr = (sec) => (sec > 0 ? `trim=start=${sec},setpts=PTS-STARTPTS,` : "setpts=PTS-STARTPTS,");
  const holdExpr = holdSec > 0 ? `tpad=stop_mode=clone:stop_duration=${holdSec},` : "";
  return [
    `[0:v]${trimExpr(beforeTrimSec)}fps=${fps},${holdExpr}setsar=1[left_t]`,
    `[1:v]${trimExpr(afterTrimSec)}fps=${fps},${holdExpr}setsar=1[right_t]`,
    "[right_t][left_t]scale2ref=w=trunc(oh*mdar/2)*2:h=ih[right][left_s]",
    `[left_s]pad=iw+${dividerWidth}:ih:0:0:color=0x2a2a2e[left]`,
    "[left][right]hstack=inputs=2:shortest=1[stacked]",
    "[stacked][2:v]overlay=16:16[labeled]",
    `[labeled][3:v]overlay=W/2+${16 + dividerWidth}:16,format=yuv420p[out]`,
  ].join(";");
}

export function buildSideBySideArgs({
  beforeVideo,
  afterVideo,
  beforeBadge,
  afterBadge,
  outPath,
  fps = DEFAULT_FPS,
  beforeTrimSec = 0,
  afterTrimSec = 0,
  holdSec = 0,
}) {
  const filterGraph = buildSideBySideFilterGraph({ fps, beforeTrimSec, afterTrimSec, holdSec });
  return {
    filterGraph,
    args: [
      "-y",
      "-loglevel",
      "error",
      "-i",
      beforeVideo,
      "-i",
      afterVideo,
      "-i",
      beforeBadge,
      "-i",
      afterBadge,
      "-filter_complex",
      filterGraph,
      "-map",
      "[out]",
      "-c:v",
      "libx264",
      "-pix_fmt",
      "yuv420p",
      "-crf",
      "18",
      "-preset",
      "fast",
      "-movflags",
      "+faststart",
      outPath,
    ],
  };
}

export function buildKeyframeArgs({ videoPath, atSec, outPath }) {
  return ["-y", "-loglevel", "error", "-ss", String(atSec), "-i", videoPath, "-frames:v", "1", outPath];
}

export function buildConcatArgs({ listFile, outPath }) {
  return ["-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", listFile, "-c", "copy", "-movflags", "+faststart", outPath];
}

export function buildLaunchServicesCleanup(paths, helperPath = LAUNCHSERVICES_HELPER) {
  return {
    command: "bash",
    args: [helperPath, "forget", "--strict", ...paths],
    helperPath,
    targets: [...paths],
  };
}

function outStem(outPath) {
  const ext = extname(outPath);
  return {
    dir: dirname(outPath),
    stem: ext ? basename(outPath, ext) : basename(outPath),
    ext: ext || ".mp4",
  };
}

function buildSidePlan({ runScratch, mode, sideKey, sourceApp, scenario, home }) {
  const modeTag = mode[0];
  const sideTag = sideKey[0];
  const dataDir = checkDataDir(join(runScratch, `${modeTag}-${sideTag}`), home);
  const frameTapDir = join(dataDir, "tap");
  const appCopyDir = join(dataDir, "app");
  const appCopy = join(appCopyDir, "Ardia.app");
  const logPath = join(dataDir, "app.log");
  const env = buildLaunchEnv({ dataDir, frameTapDir, extraEnv: scenario.seed?.env ?? {} });
  const openArgs = buildOpenArgs({ appCopy, env, logPath });
  return {
    side: sideKey,
    sourceApp,
    dataDir,
    frameTapDir,
    appCopyDir,
    appCopy,
    logPath,
    socketPath: join(dataDir, SOCKET_NAME),
    env,
    openCommand: ["open", ...openArgs],
    openArgs,
    sessionSeed: buildSessionSeed({ scenario, mode }),
    telemetrySeed: scenario.seed?.telemetry ?? DECIDED_TELEMETRY,
    seesReleaseNotes: scenario.seed?.releaseNotesSeen === true,
  };
}

function collectPlanOutputPaths(plan) {
  const paths = [plan.out];
  for (const pass of plan.passes) {
    paths.push(pass.sideBySide.outPath);
    for (const kf of pass.keyframes) paths.push(kf.outPath);
  }
  return [...new Set(paths)];
}

export function buildPlan(options, { runId = randomBytes(3).toString("hex"), home = homedir(), helperPath = LAUNCHSERVICES_HELPER } = {}) {
  const scenario = getScenario(options.scenario);
  const modes = resolveModes(options.mode);
  const realHome = realizePath(home);
  const { scratchParent, scratchPrefix, runScratch } = pickScratchSpec({ scratchRoot: options.scratchRoot, home: realHome, runId });
  const { dir: outDir, stem, ext } = outStem(options.out);
  const allAppCopies = [];
  const syncAnchor = findSyncAnchor(scenario.actions);

  const passes = modes.map((mode) => {
    const passOut = modes.length === 1 ? options.out : join(outDir, `${stem}-${mode}${ext}`);
    const before = buildSidePlan({ runScratch, mode, sideKey: "before", sourceApp: options.before, scenario, home: realHome });
    const after = buildSidePlan({ runScratch, mode, sideKey: "after", sourceApp: options.after, scenario, home: realHome });
    allAppCopies.push(before.appCopy, after.appCopy);
    const beforeBadge = join(runScratch, `badge-${mode}-before.png`);
    const afterBadge = join(runScratch, `badge-${mode}-after.png`);
    const beforeVideoPlaceholder = join(before.frameTapDir, scenario.window === "settings" ? "window-1-0.mp4" : "window-0-0.mp4");
    const afterVideoPlaceholder = join(after.frameTapDir, scenario.window === "settings" ? "window-1-0.mp4" : "window-0-0.mp4");
    const sideBySideSpec = buildSideBySideArgs({
      beforeVideo: beforeVideoPlaceholder,
      afterVideo: afterVideoPlaceholder,
      beforeBadge,
      afterBadge,
      outPath: passOut,
      fps: scenario.fps,
      holdSec: scenario.holdSec ?? 0,
    });
    const keyframes = scenario.keyframes.map((kf) => {
      const kfPath = join(outDir, `${stem}-${mode}-${kf.label}.png`);
      const args = buildKeyframeArgs({ videoPath: passOut, atSec: kf.atSec, outPath: kfPath });
      return {
        label: kf.label,
        atSec: kf.atSec,
        outPath: kfPath,
        args,
        command: ["ffmpeg", ...args],
      };
    });

    return {
      mode,
      before,
      after,
      actions: scenario.actions,
      syncAnchor,
      sideBySide: {
        outPath: passOut,
        fps: scenario.fps,
        holdSec: scenario.holdSec ?? 0,
        badges: {
          before: { path: beforeBadge, text: `BEFORE ${mode.toUpperCase()}` },
          after: { path: afterBadge, text: `AFTER ${mode.toUpperCase()}` },
        },
        filterGraph: sideBySideSpec.filterGraph,
        args: sideBySideSpec.args,
        command: ["ffmpeg", ...sideBySideSpec.args],
      },
      keyframes,
    };
  });

  const concatListFile = join(runScratch, "concat.txt");
  const concat = modes.length > 1
    ? {
        outPath: options.out,
        listFile: concatListFile,
        inputs: passes.map((pass) => pass.sideBySide.outPath),
        args: buildConcatArgs({ listFile: concatListFile, outPath: options.out }),
        command: ["ffmpeg", ...buildConcatArgs({ listFile: concatListFile, outPath: options.out })],
      }
    : null;

  const plan = {
    scenario: {
      name: scenario.name,
      description: scenario.description,
      route: scenario.route,
      fps: scenario.fps,
      window: scenario.window,
    },
    modes,
    out: options.out,
    timeoutSeconds: options.timeoutSeconds,
    home: realHome,
    scratchParent,
    scratchPrefix,
    scratchRoot: runScratch,
    passes,
    concat,
    cleanup: {
      launchServices: buildLaunchServicesCleanup(allAppCopies, helperPath),
      removeDirs: [runScratch],
    },
  };

  const plannedOutputs = collectPlanOutputPaths(plan);
  assertOutputsOutsideDir(plannedOutputs, runScratch, "scratch run directory");
  for (const outputPath of plannedOutputs) {
    if (realizePath(outputPath) === realizePath(scratchParent)) {
      throw new UsageError(`output path ${outputPath} must not collide with scratch parent ${scratchParent}`);
    }
  }
  return plan;
}

export function formatDryRun(plan) {
  const lines = [
    `Scenario: ${plan.scenario.name} (${plan.scenario.route}, ${plan.scenario.fps}fps, window=${plan.scenario.window})`,
    `Modes: ${plan.modes.join(", ")}`,
    `Output: ${plan.out}`,
    `Scratch root: ${plan.scratchRoot}`,
  ];
  for (const pass of plan.passes) {
    lines.push("", `[mode=${pass.mode}]`);
    for (const side of [pass.before, pass.after]) {
      lines.push(`  ${side.side} launch: ${side.openCommand.join(" ")}`);
      lines.push(`  ${side.side} env: ${JSON.stringify(side.env)}`);
    }
    lines.push("  actions:");
    for (const action of pass.actions) {
      const detail = action.type === "wait" ? `wait ${action.ms}ms` : `${action.method} ${JSON.stringify(action.params)}`;
      lines.push(`    - ${action.label}: ${detail}`);
    }
    lines.push(`  ffmpeg filter_complex: ${pass.sideBySide.filterGraph}`);
    lines.push(`  ffmpeg side-by-side: ${pass.sideBySide.command.join(" ")}`);
    for (const kf of pass.keyframes) {
      lines.push(`  keyframe ${kf.label} (${kf.atSec}s): ${kf.command.join(" ")}`);
    }
  }
  if (plan.concat) {
    lines.push("", `concat: ${plan.concat.command.join(" ")}`);
  }
  lines.push("", `cleanup launchservices: ${[plan.cleanup.launchServices.command, ...plan.cleanup.launchServices.args].join(" ")}`);
  lines.push(`cleanup scratch: rm -rf ${plan.cleanup.removeDirs.join(" ")}`);
  return lines.join("\n");
}

const FONT_5X7 = {
  " ": [0, 0, 0, 0, 0, 0, 0],
  "-": [0, 0, 0, 31, 0, 0, 0],
  ":": [0, 4, 4, 0, 4, 4, 0],
  "|": [4, 4, 4, 4, 4, 4, 4],
  A: [14, 17, 17, 31, 17, 17, 17],
  B: [30, 17, 17, 30, 17, 17, 30],
  C: [14, 17, 16, 16, 16, 17, 14],
  D: [28, 18, 17, 17, 17, 18, 28],
  E: [31, 16, 16, 30, 16, 16, 31],
  F: [31, 16, 16, 30, 16, 16, 16],
  G: [14, 17, 16, 23, 17, 17, 14],
  H: [17, 17, 17, 31, 17, 17, 17],
  I: [14, 4, 4, 4, 4, 4, 14],
  K: [17, 18, 20, 24, 20, 18, 17],
  L: [16, 16, 16, 16, 16, 16, 31],
  M: [17, 27, 21, 21, 17, 17, 17],
  N: [17, 25, 21, 19, 17, 17, 17],
  O: [14, 17, 17, 17, 17, 17, 14],
  P: [30, 17, 17, 30, 16, 16, 16],
  R: [30, 17, 17, 30, 20, 18, 17],
  S: [15, 16, 16, 14, 1, 1, 30],
  T: [31, 4, 4, 4, 4, 4, 4],
  U: [17, 17, 17, 17, 17, 17, 14],
  V: [17, 17, 17, 17, 17, 10, 4],
  W: [17, 17, 17, 21, 21, 27, 17],
  X: [17, 17, 10, 4, 10, 17, 17],
  Y: [17, 17, 10, 4, 4, 4, 4],
  0: [14, 17, 19, 21, 25, 17, 14],
  1: [4, 12, 4, 4, 4, 4, 14],
  2: [14, 17, 1, 6, 8, 16, 31],
  3: [30, 1, 1, 14, 1, 1, 30],
  4: [2, 6, 10, 18, 31, 2, 2],
  5: [31, 16, 30, 1, 1, 17, 14],
  6: [14, 16, 30, 17, 17, 17, 14],
  7: [31, 1, 2, 4, 8, 8, 8],
  8: [14, 17, 17, 14, 17, 17, 14],
  9: [14, 17, 17, 15, 1, 1, 14],
};

const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

function crc32(bytes) {
  let c = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) c = CRC_TABLE[(c ^ bytes[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const typeBytes = Buffer.from(type, "ascii");
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBytes, data])), 0);
  return Buffer.concat([len, typeBytes, data, crcBuf]);
}

export function makeBadgePng(text, { bg = [20, 20, 24, 224], fg = [255, 255, 255, 255], scale = 2 } = {}) {
  const upper = String(text).toUpperCase();
  const padX = 12;
  const padY = 8;
  const charW = 6 * scale;
  const charH = 7 * scale;
  const width = Math.max(2, padX * 2 + upper.length * charW - scale);
  const height = padY * 2 + charH;
  const stride = 1 + width * 4;
  const raw = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y += 1) {
    const row = y * stride;
    raw[row] = 0;
    for (let x = 0; x < width; x += 1) {
      const at = row + 1 + x * 4;
      raw[at] = bg[0];
      raw[at + 1] = bg[1];
      raw[at + 2] = bg[2];
      raw[at + 3] = bg[3];
    }
  }
  for (let index = 0; index < upper.length; index += 1) {
    const glyph = FONT_5X7[upper[index]] ?? FONT_5X7[" "];
    const ox = padX + index * charW;
    for (let gy = 0; gy < 7; gy += 1) {
      const bits = glyph[gy];
      for (let gx = 0; gx < 5; gx += 1) {
        if (!((bits >> (4 - gx)) & 1)) continue;
        for (let sy = 0; sy < scale; sy += 1) {
          for (let sx = 0; sx < scale; sx += 1) {
            const px = ox + gx * scale + sx;
            const py = padY + gy * scale + sy;
            if (px < 0 || px >= width || py < 0 || py >= height) continue;
            const at = py * stride + 1 + px * 4;
            raw[at] = fg[0];
            raw[at + 1] = fg[1];
            raw[at + 2] = fg[2];
            raw[at + 3] = fg[3];
          }
        }
      }
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8;
  ihdr[9] = 6;
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  return Buffer.concat([
    signature,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", deflateSync(raw)),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
}

export function paramsForSide(action, side) {
  return (side === "before" && action.beforeParams) || action.params || {};
}

export function actionForSide(action, side) {
  if (side !== "after" || !action.fallback) return action;
  const { fallback: _dropped, ...strict } = action;
  return strict;
}

export async function requestWithFallback(client, nextId, action, params, saved) {
  try {
    return await client.request(nextId(), action.method, params);
  } catch (error) {
    if (!action.fallback || !/^unknown_method\b/.test(String(error?.message ?? ""))) throw error;
    const answer = await client.request(nextId(), action.fallback.method, resolveActionParams(action.fallback.params ?? {}, saved));
    const aliased = Object.entries(action.fallback.alias ?? {}).map(([to, from]) => [to, answer?.[from]]);
    return { ...answer, ...Object.fromEntries(aliased), fellBackTo: action.fallback.method };
  }
}

export async function requestOrSkipClosedWindow(client, nextId, action, params, saved) {
  try {
    return await requestWithFallback(client, nextId, action, params, saved);
  } catch (error) {
    if (!action.windowMayClose || !/^no_window\b/.test(String(error?.message ?? ""))) throw error;
    return { skipped: "no_window" };
  }
}

export function resolveActionParams(value, saved) {
  if (typeof value === "string" && value.startsWith("$")) {
    const [key, ...path] = value.slice(1).split(".");
    let current = saved[key];
    for (const part of path) {
      if (current == null || typeof current !== "object") {
        throw new Error(`cannot resolve action reference "${value}"`);
      }
      current = current[part];
    }
    if (current === undefined) throw new Error(`action reference "${value}" resolved to undefined`);
    return current;
  }
  if (Array.isArray(value)) return value.map((item) => resolveActionParams(item, saved));
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, resolveActionParams(v, saved)]));
  }
  return value;
}

export function pickTapVideo(tapDir, windowKind = "main") {
  if (!existsSync(tapDir)) throw new Error(`frame tap directory does not exist: ${tapDir}`);
  const entries = readdirSync(tapDir)
    .filter((name) => /^window-\d+-\d+\.mp4$/.test(name))
    .map((name) => {
      const match = /^window-(\d+)-(\d+)\.mp4$/.exec(name);
      const full = join(tapDir, name);
      const size = statSync(full).size;
      return { name, full, windowIndex: Number(match[1]), segment: Number(match[2]), size };
    })
    .filter((entry) => entry.size > 0);
  if (!entries.length) {
    throw new Error(`no non-empty window-*-*.mp4 captured in ${tapDir}`);
  }
  const preferred = windowKind === "settings"
    ? entries.filter((entry) => entry.windowIndex >= 1)
    : entries.filter((entry) => entry.windowIndex === 0);
  const pool = preferred.length ? preferred : entries;
  pool.sort((a, b) => (b.windowIndex - a.windowIndex) || (b.segment - a.segment) || (b.size - a.size));
  return pool[0].full;
}

export function connectControlSocket(socketPath) {
  return new Promise((resolveSocket, rejectSocket) => {
    const socket = net.createConnection(socketPath);
    let buffer = "";
    const pending = new Map();
    const failAll = (error) => {
      for (const [, waiter] of pending) waiter.reject(error);
      pending.clear();
    };
    socket.once("error", (error) => {
      failAll(error);
      rejectSocket(error);
    });
    socket.once("close", () => failAll(new Error(`control socket closed: ${socketPath}`)));
    socket.on("data", (chunk) => {
      buffer += chunk.toString("utf8");
      for (let nl = buffer.indexOf("\n"); nl >= 0; nl = buffer.indexOf("\n")) {
        const line = buffer.slice(0, nl).trim();
        buffer = buffer.slice(nl + 1);
        if (!line) continue;
        const msg = JSON.parse(line);
        const waiter = pending.get(msg.id);
        if (!waiter) continue;
        pending.delete(msg.id);
        if (msg.error) waiter.reject(new Error(`${msg.error.code ?? "rpc_error"}: ${msg.error.message ?? JSON.stringify(msg.error)}`));
        else waiter.resolve(msg.result);
      }
    });
    socket.once("connect", () => {
      resolveSocket({
        request(id, method, params = {}, timeoutMs = 15_000) {
          return new Promise((resolveReq, rejectReq) => {
            const timer = setTimeout(() => {
              pending.delete(id);
              rejectReq(new Error(`control RPC ${method} timed out after ${timeoutMs} ms`));
            }, timeoutMs);
            pending.set(id, {
              resolve: (result) => {
                clearTimeout(timer);
                resolveReq(result);
              },
              reject: (error) => {
                clearTimeout(timer);
                rejectReq(error);
              },
            });
            socket.write(`${JSON.stringify({ id, method, params })}\n`);
          });
        },
        close() {
          socket.destroy();
        },
      });
    });
  });
}

function appPids(executable) {
  const result = spawnSync("pgrep", ["-f", "-x", `${executable}( .*)?`], { encoding: "utf8", timeout: 10_000 });
  return (result.stdout ?? "").split(/\s+/).filter(Boolean).map(Number);
}

function executableOf(appPath) {
  const plist = join(appPath, "Contents/Info.plist");
  const extracted = spawnSync("plutil", ["-extract", "CFBundleExecutable", "raw", plist], { encoding: "utf8", timeout: 10_000 });
  const name = extracted.status === 0 && extracted.stdout.trim() ? extracted.stdout.trim() : "ardia";
  return join(appPath, "Contents/MacOS", name);
}

export function defaultDeps() {
  return {
    now: () => Date.now(),
    waitMs: (ms) => new Promise((done) => setTimeout(done, ms)),
    startFixture: (name) => {
      const start = FIXTURES[name];
      if (!start) throw new Error(`unknown film-flow fixture "${name}"`);
      return start();
    },
    prepareAppCopy: (sourceApp, copyDir) => prepareApp(sourceApp, copyDir, { adhoc: true, entitlements: INJECTION_ENTITLEMENTS }),
    launchApp: ({ appCopy, env, logPath }) => {
      const restEnv = Object.entries(env)
        .filter(([key, value]) => key !== "ARDIA_BACKGROUND" && value !== undefined && value !== null)
        .flatMap(([key, value]) => ["--env", `${key}=${value}`]);
      return new Promise((done, fail) => {
        execFile(
          "open",
          ["-g", "-n", "--env", "ARDIA_BACKGROUND=1", ...restEnv, "--stdout", logPath, "--stderr", logPath, appCopy],
          { timeout: 30_000 },
          (error) => (error ? fail(error) : done()),
        );
      });
    },
    connectSocket: connectControlSocket,
    listPids: (appCopy) => appPids(executableOf(appCopy)),
    killPid: (pid, signal) => {
      try {
        process.kill(pid, signal);
      } catch {}
    },
    isAlive: (pid) => {
      try {
        process.kill(pid, 0);
        return true;
      } catch {
        return false;
      }
    },
    runFfmpeg: (args) => {
      const result = spawnSync("ffmpeg", args, { encoding: "utf8", timeout: 120_000 });
      if (result.error) throw new Error(`ffmpeg failed to start: ${result.error.message}`);
      if (result.status !== 0) throw new Error(`ffmpeg exited ${result.status}: ${(result.stderr || "").trim()}`);
      return result;
    },
    forgetLaunchServices: (paths, helperPath = LAUNCHSERVICES_HELPER) => {
      if (!paths.length) return { status: 0 };
      return spawnSync("bash", [helperPath, "forget", "--strict", ...paths], { encoding: "utf8", timeout: 30_000 });
    },
    markAppCopyForgotten,
    reportCleanupError: (error) => {
      console.error(`film-flow: ${error?.message ?? error}`);
    },
    writeFile: (path, content) => {
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, content);
    },
    readFile: (path) => readFileSync(path, "utf8"),
    statMtimeMs: (path) => statSync(path).mtimeMs,
    mkdir: (path, opts) => mkdirSync(path, opts),
    mkdtemp: (prefix) => realpathSync(mkdtempSync(prefix)),
    removeDir: (path) => rmSync(path, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }),
    pathExists: (path) => {
      try {
        lstatSync(path);
        return true;
      } catch {
        return false;
      }
    },
    pickTapVideo,
    lastFrameSec: (videoPath) => {
      try {
        return probeFrameTimes(videoPath).at(-1) ?? null;
      } catch {
        return null;
      }
    },
    checkFrameProbe: () => {
      const result = spawnSync("ffprobe", ["-version"], { encoding: "utf8", timeout: 5000 });
      if (result.status !== 0) throw new Error(`Motion checks require ffprobe before recording: ${result.error?.message ?? result.stderr?.trim() ?? result.signal}`);
    },
    prefersReducedMotion: () => {
      if (process.platform !== "darwin") return false;
      const script = 'ObjC.import("AppKit"); $.NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion';
      const result = spawnSync("osascript", ["-l", "JavaScript", "-e", script], { encoding: "utf8", timeout: 5000 });
      return result.status === 0 && result.stdout.trim() === "true";
    },
    assertMotionCoverage,
    inspectFootage,
    asPressed: (params) => params,
    waitUntilDrawn: async () => {},
    stopFilming: async () => {},
    finishRecording: async () => {},
    keepRejected: (videoPath, keptPath) => copyFileSync(videoPath, keptPath),
    ...platformOf(filmPlatform()).deps(),
  };
}

function describeLaunchServicesFailure(result) {
  if (!result || typeof result !== "object") return "helper returned no status";
  if (result.error) return result.error.message || String(result.error);
  if (result.signal) return `terminated by ${result.signal}`;
  if (result.status !== 0) {
    const stderr = String(result.stderr ?? "").trim();
    return stderr ? `exited ${result.status}: ${stderr}` : `exited ${result.status}`;
  }
  return null;
}

function measureAnchorOffsetSec({ videoPath, launchMs, anchorWallMs, deps }) {
  const framesLogPath = videoPath.replace(/\.mp4$/, ".frames.txt");
  if (deps.pathExists(framesLogPath)) {
    try {
      const frames = deps.readFile(framesLogPath);
      const firstCaptureMs = Number(/^0(?:\.0+)? slot 0 dropped \d+ capture_unix_ms (\d+)\b/.exec(frames)?.[1]);
      if (Number.isSafeInteger(firstCaptureMs) && firstCaptureMs > 0) {
        return Math.max(0, anchorWallMs - firstCaptureMs) / 1000;
      }
      const lastSinceStartMs = parseLastFrameTimestampMs(frames);
      const mtimeMs = deps.statMtimeMs(framesLogPath);
      if (lastSinceStartMs !== null && Number.isFinite(mtimeMs)) {
        const videoStartWallMs = mtimeMs - lastSinceStartMs;
        const clampedMs = Math.min(lastSinceStartMs, Math.max(0, anchorWallMs - videoStartWallMs));
        return Math.round(clampedMs) / 1000;
      }
    } catch {}
  }
  return Math.round(Math.max(0, anchorWallMs - launchMs)) / 1000;
}

function bindPassToRunDir(pass, runDir, scenario, home) {
  const before = buildSidePlan({ runScratch: runDir, mode: pass.mode, sideKey: "before", sourceApp: pass.before.sourceApp, scenario, home });
  const after = buildSidePlan({ runScratch: runDir, mode: pass.mode, sideKey: "after", sourceApp: pass.after.sourceApp, scenario, home });
  return {
    ...pass,
    before,
    after,
    sideBySide: {
      ...pass.sideBySide,
      badges: {
        before: { ...pass.sideBySide.badges.before, path: join(runDir, `badge-${pass.mode}-before.png`) },
        after: { ...pass.sideBySide.badges.after, path: join(runDir, `badge-${pass.mode}-after.png`) },
      },
    },
  };
}

function seedDataDir(side, deps) {
  deps.mkdir(side.dataDir, { recursive: true, mode: 0o700 });
  deps.mkdir(side.frameTapDir, { recursive: true, mode: 0o700 });
  deps.writeFile(join(side.dataDir, "session.json"), JSON.stringify(side.sessionSeed, null, 2));
  deps.writeFile(join(side.dataDir, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
  deps.writeFile(join(side.dataDir, "telemetry.json"), JSON.stringify(side.telemetrySeed ?? DECIDED_TELEMETRY));
}

export function bundleShortVersion(infoPlist) {
  const match = /<key>CFBundleShortVersionString<\/key>\s*<string>([^<]+)<\/string>/.exec(String(infoPlist ?? ""));
  return match ? match[1].trim() : null;
}

function seedSeenReleaseNotes(side, copy, deps) {
  if (platformOf(filmPlatform()) !== PLATFORMS.darwin) throw new Error("this scenario marks release notes as seen, which needs a Mac build");
  const version = bundleShortVersion(deps.readFile(join(copy, "Contents", "Info.plist")));
  if (!version) throw new Error(`${copy} has no CFBundleShortVersionString to mark its release notes seen`);
  deps.writeFile(join(side.dataDir, "release-notes.json"), JSON.stringify({ version: 1, lastVersion: version, versionSource: "app" }));
}

async function waitForSocket(socketPath, deadlineMs, deps) {
  let lastError = "socket did not appear";
  while (deps.now() < deadlineMs) {
    const found = deps.findSocket ? deps.findSocket(socketPath) : deps.pathExists(socketPath) && socketPath;
    if (found) {
      try {
        return await deps.connectSocket(found);
      } catch (error) {
        lastError = error.message;
      }
    }
    await deps.waitMs(150);
  }
  throw new Error(`control socket never became ready at ${socketPath}: ${lastError}`);
}

async function waitForExit(pids, timeoutMs, deps) {
  const deadline = deps.now() + timeoutMs;
  while (pids.some((pid) => deps.isAlive(pid)) && deps.now() < deadline) {
    await deps.waitMs(150);
  }
  for (const pid of pids.filter((item) => deps.isAlive(item))) deps.killPid(pid, "SIGTERM");
  const killDeadline = deps.now() + 3_000;
  while (pids.some((pid) => deps.isAlive(pid)) && deps.now() < killDeadline) {
    await deps.waitMs(100);
  }
  for (const pid of pids.filter((item) => deps.isAlive(item))) deps.killPid(pid, "SIGKILL");
}

export function motionIntervals(frames, motions, leadInSec, finishedMs) {
  const rows = Array.from(frames.matchAll(/^\d+(?:\.\d+)? slot (\d+) dropped \d+(?: capture_unix_ms (\d+))?$/gm),
    ([, slot, stamp]) => ({ sec: Number(slot) / DEFAULT_FPS, at: Number(stamp) }));
  const inferred = rows.every(({ at }) => !Number.isFinite(at));
  let starts;
  if (inferred) {
    const slots = [...new Set(rows.map(({ sec }) => sec))];
    starts = slots.filter((sec, i) => sec >= leadInSec && sec - slots[i - 1] > 0.1 && slots[i + 1] - sec <= 0.1);
    if (motions.length && starts.length !== motions.length) {
      const minimum = motions.reduce((sum, motion) => sum + minimumMotionFrames(motion.durationMs / 1000, DEFAULT_FPS), 0);
      if (slots.length < minimum) throw new Error("Ambiguous legacy motion with too few source frames. Recapture before combining.");
      const elapsed = Number.isFinite(finishedMs) ? (finishedMs - motions[0].startMs) / 1000 : slots.at(-1);
      const anchor = Math.max(leadInSec, slots.at(-1) - elapsed);
      return motions.map(({ label, startMs }) => ({
        label, startSec: null, endSec: null, firstCaptureAfterRequestMs: null, inferred,
        estimatedStartSec: anchor + (startMs - motions[0].startMs) / 1000,
      }));
    }
  }
  return motions.map(({ label, startMs, durationMs }, index) => {
    const first = rows.find(({ at }) => at >= startMs);
    const firstCaptureAfterRequestMs = inferred ? null : first?.at - startMs;
    if (!inferred && (!first || firstCaptureAfterRequestMs > durationMs)) {
      throw new Error(`No captured frame within ${durationMs}ms of ${label}. Recapture before combining.`);
    }
    const startSec = inferred ? starts[index] : first.sec;
    return { label, startSec, endSec: startSec + durationMs / 1000, firstCaptureAfterRequestMs, inferred };
  });
}

async function runSide({ side, actions, syncAnchor, windowKind, timeoutSeconds, createdCopies, checkMotion, fixture, deps }) {
  seedDataDir(side, deps);
  const copy = deps.prepareAppCopy(side.sourceApp, side.appCopyDir);
  createdCopies.add(copy);
  if (side.seesReleaseNotes) seedSeenReleaseNotes(side, copy, deps);
  const beforePids = new Set(deps.listPids(copy));
  let client = null;
  let launchedPids = [];
  let seq = 1;
  let served = null;
  try {
    if (fixture) served = await deps.startFixture(fixture);
    const launchMs = deps.now();
    await deps.launchApp({ appCopy: copy, env: side.env, logPath: side.logPath, side, actions, windowKind });
    const deadline = deps.now() + timeoutSeconds * 1000;
    client = await waitForSocket(side.socketPath, deadline, deps);
    const hello = await client.request(seq++, "hello", { protocol: CONTROL_PROTOCOL });
    if (hello?.app && hello.app !== "Ardia") throw new Error(`unexpected app "${hello.app}" on ${side.socketPath}`);
    let started = false;
    while (deps.now() < deadline) {
      const status = await client.request(seq++, "status", {});
      if (status?.started && Number(status.windows) >= 1) {
        started = true;
        break;
      }
      await deps.waitMs(150);
    }
    if (!started) throw new Error(`Ardia did not report a started window on ${side.socketPath}`);
    launchedPids = deps.listPids(copy).filter((pid) => !beforePids.has(pid));
    await deps.waitUntilDrawn(side.frameTapDir, deadline);
    const saved = served ? { fixture: { url: served.url } } : {};
    const captures = new Map();
    const motions = [];
    let anchorWallMs = deps.now();
    for (let index = 0; index < actions.length; index += 1) {
      const action = actions[index];
      if (index === syncAnchor.index) anchorWallMs = deps.now();
      if (action.type === "wait") {
        const start = action.capture && deps.now() - anchorWallMs;
        await deps.waitMs(action.ms);
        if (action.capture) captures.set(action.capture, { start, end: deps.now() - anchorWallMs });
      } else if (action.type === "rpc") {
        const params = deps.asPressed(resolveActionParams(paramsForSide(action, side.side), saved));
        if (checkMotion && action.motionMs) {
          motions.push({ label: action.label, startMs: deps.now(), durationMs: action.motionMs });
        }
        const result = await requestOrSkipClosedWindow(client, () => seq++, actionForSide(action, side.side), params, saved);
        if (action.saveAs) saved[action.saveAs] = result;
      }
    }
    const finishedMs = deps.now();
    await deps.stopFilming(side.frameTapDir);
    await client.request(seq++, "quit", {});
    client.close();
    client = null;
    await waitForExit(launchedPids, 15_000, deps);
    launchedPids = [];
    const videoPath = await deps.pickTapVideo(side.frameTapDir, windowKind);
    const intervals = motions.length
      ? motionIntervals(deps.readFile(videoPath.replace(/\.mp4$/, ".frames.txt")), motions, syncAnchor.leadInSec, finishedMs)
      : [];
    const coverage = intervals[0]?.startSec === null ? "unverified" : intervals[0]?.inferred ? "inferred" : "verified";
    if (intervals.length && coverage !== "unverified") deps.assertMotionCoverage(videoPath, intervals);
    if (intervals[0]?.inferred) {
      console.warn(`The ${side.side} capture lacks timestamps. Motion coverage is ${coverage}. Check alignment and motion manually.`);
    }
    const anchor = intervals.find((interval) => interval.label === syncAnchor.label);
    const anchorSec = anchor?.startSec ?? anchor?.estimatedStartSec
      ?? measureAnchorOffsetSec({ videoPath, launchMs, anchorWallMs, deps });
    return { videoPath, anchorSec, captures, intervals: intervals.map((interval) => ({ ...interval, coverage })) };
  } finally {
    if (client) {
      try {
        await client.request(seq++, "quit", {}, 3_000);
      } catch {}
      try {
        client.close();
      } catch {}
    }
    const lingering = [...new Set([...launchedPids, ...deps.listPids(copy).filter((pid) => !beforePids.has(pid))])];
    if (lingering.length) await waitForExit(lingering, 4_000, deps);
    await deps.finishRecording(side.frameTapDir);
    served?.close();
  }
}

export async function executePlan(plan, customDeps = {}) {
  const deps = { ...defaultDeps(), ...customDeps };
  const scenario = getScenario(plan.scenario.name);
  const home = plan.home ?? realizePath(homedir());
  const scratchParent = plan.scratchParent ?? dirname(plan.scratchRoot);
  const scratchPrefix = plan.scratchPrefix ?? "ff-";
  const helperPath = plan.cleanup?.launchServices?.helperPath ?? plan.cleanup?.launchServices?.args?.[0] ?? LAUNCHSERVICES_HELPER;
  const plannedOutputs = collectPlanOutputPaths(plan);
  assertOutputsOutsideDir(plannedOutputs, plan.scratchRoot, "scratch run directory");
  const checkMotion = plan.passes.some((pass) => pass.actions.some((action) => action.motionMs)) && !deps.prefersReducedMotion();
  if (checkMotion) deps.checkFrameProbe();

  const createdCopies = new Set();
  const runtimeAppCopies = [];
  let ownedRunDir = null;
  let captureError = null;
  let cleanupError = null;
  const outputs = {
    scenario: plan.scenario.name,
    modes: plan.modes,
    out: plan.out,
    videos: [],
    keyframes: [],
  };

  try {
    deps.mkdir(scratchParent, { recursive: true, mode: 0o700 });
    ownedRunDir = deps.mkdtemp(join(scratchParent, scratchPrefix));
    assertOutputsOutsideDir(plannedOutputs, ownedRunDir, "scratch run directory");
    deps.mkdir(dirname(plan.out), { recursive: true });

    const runtimePasses = plan.passes.map((pass) => bindPassToRunDir(pass, ownedRunDir, scenario, home));
    for (const pass of runtimePasses) {
      runtimeAppCopies.push(pass.before.appCopy, pass.after.appCopy);
    }

    for (const pass of runtimePasses) {
      const syncAnchor = pass.syncAnchor ?? findSyncAnchor(pass.actions);
      const beforeRun = await runSide({
        side: pass.before,
        checkMotion,
        fixture: scenario.fixture,
        actions: pass.actions,
        syncAnchor,
        windowKind: plan.scenario.window,
        timeoutSeconds: plan.timeoutSeconds,
        createdCopies,
        deps,
      });
      const afterRun = await runSide({
        side: pass.after,
        checkMotion,
        fixture: scenario.fixture,
        actions: pass.actions,
        syncAnchor,
        windowKind: plan.scenario.window,
        timeoutSeconds: plan.timeoutSeconds,
        createdCopies,
        deps,
      });
      const runs = [["before", beforeRun], ["after", afterRun]];
      let footage;
      try {
        footage = Object.fromEntries(runs.map(([side, run]) =>
          [side, deps.inspectFootage(run.videoPath, { anchorSec: run.anchorSec, mode: pass.mode, side })]));
        assertSomethingMoves(footage.before, footage.after);
      } catch (error) {
        const { dir, stem } = outStem(plan.out);
        const kept = runs.map(([side, run]) => [run.videoPath, join(dir, `${stem}-${pass.mode}-rejected-${side}.mp4`)]);
        for (const [videoPath, keptPath] of kept) deps.keepRejected(videoPath, keptPath);
        error.message += `. Kept the recordings: ${kept.map(([, keptPath]) => keptPath).join(", ")}`;
        throw error;
      }
      const sync = computeSyncOffsets({
        beforeAnchorSec: beforeRun.anchorSec,
        afterAnchorSec: afterRun.anchorSec,
        leadInSec: syncAnchor.leadInSec,
      });
      deps.writeFile(pass.sideBySide.badges.before.path, makeBadgePng(pass.sideBySide.badges.before.text));
      deps.writeFile(pass.sideBySide.badges.after.path, makeBadgePng(pass.sideBySide.badges.after.text));
      const { args } = buildSideBySideArgs({
        beforeVideo: beforeRun.videoPath,
        afterVideo: afterRun.videoPath,
        beforeBadge: pass.sideBySide.badges.before.path,
        afterBadge: pass.sideBySide.badges.after.path,
        outPath: pass.sideBySide.outPath,
        fps: pass.sideBySide.fps,
        beforeTrimSec: sync.beforeTrimSec,
        afterTrimSec: sync.afterTrimSec,
        holdSec: pass.sideBySide.holdSec ?? 0,
      });
      deps.runFfmpeg(args);
      outputs.videos.push({
        mode: pass.mode,
        path: pass.sideBySide.outPath,
        sync: { anchorAction: syncAnchor.label, ...sync },
        footage,
        ...(checkMotion ? { motion: { before: beforeRun.intervals, after: afterRun.intervals } } : {}),
      });
      const leadShiftSec = Math.max(0, syncAnchor.leadInSec - sync.anchorOutputSec);
      const lastFrameSec = deps.lastFrameSec(pass.sideBySide.outPath);
      for (const kf of pass.keyframes) {
        const before = beforeRun.captures.get(kf.label);
        const after = afterRun.captures.get(kf.label);
        let time = kf.atSec - leadShiftSec;
        if (before && after) {
          const start = Math.max(before.start, after.start);
          const end = Math.min(before.end, after.end);
          if (end <= start) throw new Error(`No shared capture interval for ${kf.label}`);
          time = sync.anchorOutputSec + (start + (end - start) * 0.75) / 1000;
        }
        const atSec = clampKeyframeSec(time, lastFrameSec);
        deps.runFfmpeg(buildKeyframeArgs({ videoPath: pass.sideBySide.outPath, atSec, outPath: kf.outPath }));
        if (!deps.pathExists(kf.outPath)) throw new Error(`ffmpeg wrote no ${kf.label} keyframe at ${atSec}s of ${pass.sideBySide.outPath}`);
        outputs.keyframes.push({ mode: pass.mode, label: kf.label, atSec, path: kf.outPath });
      }
    }
    if (plan.concat) {
      const concatListFile = join(ownedRunDir, "concat.txt");
      const listContent = plan.concat.inputs.map((file) => `file '${file.replace(/'/g, "'\\''")}'`).join("\n") + "\n";
      deps.writeFile(concatListFile, listContent);
      deps.runFfmpeg(buildConcatArgs({ listFile: concatListFile, outPath: plan.concat.outPath }));
    }
  } catch (error) {
    captureError = error;
  } finally {
    const forgetTargets = [...new Set([...createdCopies, ...runtimeAppCopies.filter((p) => deps.pathExists(p))])];
    let lsOk = true;
    if (forgetTargets.length) {
      try {
        const lsResult = deps.forgetLaunchServices(forgetTargets, helperPath);
        const failure = describeLaunchServicesFailure(lsResult);
        if (failure) {
          lsOk = false;
          cleanupError = new Error(
            ownedRunDir
              ? `LaunchServices cleanup failed (${failure}); retained ${ownedRunDir} so bundles stay on disk for unregister`
              : `LaunchServices cleanup failed (${failure})`,
          );
        } else {
          for (const copy of forgetTargets) deps.markAppCopyForgotten?.(copy);
        }
      } catch (error) {
        lsOk = false;
        cleanupError = new Error(
          ownedRunDir
            ? `LaunchServices cleanup failed (${error?.message ?? error}); retained ${ownedRunDir} so bundles stay on disk for unregister`
            : `LaunchServices cleanup failed (${error?.message ?? error})`,
        );
      }
    }
    if (ownedRunDir && lsOk) {
      try {
        deps.removeDir(ownedRunDir);
      } catch (error) {
        if (!cleanupError) cleanupError = new Error(`scratch cleanup failed for ${ownedRunDir}: ${error?.message ?? error}`);
      }
    }
  }

  if (captureError && cleanupError) {
    deps.reportCleanupError?.(cleanupError);
    captureError.cleanupError = cleanupError;
    throw captureError;
  }
  if (captureError) throw captureError;
  if (cleanupError) throw cleanupError;
  return outputs;
}
