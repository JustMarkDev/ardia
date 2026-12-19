import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, existsSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { join } from "node:path";

export const SOCKET = "ArdiaControl.sock";
export const SOCKET_PATH_MAX_BYTES = { darwin: 103, linux: 107 };
const UNIX_SOCKET_PATH_MAX_BYTES = 103;

export const socketPathLimit = (platform = process.platform) => platform === "win32" ? null : SOCKET_PATH_MAX_BYTES[platform] ?? UNIX_SOCKET_PATH_MAX_BYTES;
export const PROTOCOL = 4;
export const NEW_WINDOW_MARK = "bench-window";

const XML_GPUI_MARK = /<key>ArdiaMacApp<\/key>\s*<string>gpui<\/string>/;

export function isGpuiApp(app) {
  const plist = join(app, "Contents/Info.plist");
  let bytes;
  try {
    bytes = readFileSync(plist);
  } catch {
    return false;
  }
  if (!existsSync(join(app, "Contents/Resources/main.jsbundle"))) return true;
  if (!bytes.subarray(0, 8).equals(Buffer.from("bplist00"))) return XML_GPUI_MARK.test(bytes.toString("utf8"));
  try {
    return execFileSync("/usr/libexec/PlistBuddy", ["-c", "Print :ArdiaMacApp", plist], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim() === "gpui";
  } catch {
    return false;
  }
}

export function clientFromSignature(signature, path) {
  const cdhash = signature.match(/^CDHash=(\w+)$/m)?.[1];
  const team = signature.match(/^TeamIdentifier=(\w+)$/m)?.[1];
  const identifier = signature.match(/^Identifier=(.+)$/m)?.[1];
  if (team && team !== "not" && identifier) return { key: `team:${team}:${identifier}`, path };
  if (!cdhash) throw new Error(`${path} has no code signature to approve: the GPUI app answers only a signed or ad-hoc-signed client`);
  return { key: `code:${cdhash}:${path}`, path };
}

export function benchClientKey(executable = process.execPath) {
  const path = realpathSync(executable);
  return clientFromSignature(spawnSync("codesign", ["-dvvv", path], { encoding: "utf8" }).stderr ?? "", path);
}

export function writeGpuiAccess(dataDir, client = benchClientKey()) {
  const file = join(dataDir, "ArdiaControlApprovals.json");
  writeFileSync(file, JSON.stringify([{ key: client.key, name: "native-bench", signedBy: "Not signed by an identified developer", path: client.path, added: Date.now() / 1000 }]));
  chmodSync(file, 0o600);
  const rule = { id: "bench-window", enabled: true, from: null, when: { kind: "contains", text: NEW_WINDOW_MARK }, profileId: "default", open: "window" };
  writeFileSync(join(dataDir, "air-traffic.json"), JSON.stringify({ rules: [rule], fallback: null, fallbackChosen: true }));
}

export const GPUI_PHASES = ["energy", "quick", "launch", "session", "idle", "memory", "switch", "newtab", "newwindow", "windows", "coldprofiles", "throttle", "churn", "sample", "prepare"];

export function gpuiPhaseProblems(phases) {
  const missing = [...phases].filter((p) => !GPUI_PHASES.includes(p));
  return missing.length
    ? [`the GPUI app can't run ${missing.join(", ")}: those phases still drive the React Native JS bench channel (GPUI runs ${GPUI_PHASES.join(", ")})`]
    : [];
}

export function socketPathProblem(dataDir, platform = process.platform) {
  const limit = socketPathLimit(platform);
  const path = join(dataDir, SOCKET);
  const bytes = Buffer.byteLength(path);
  return limit !== null && bytes > limit
    ? `the control socket ${path} is ${bytes} bytes, past ${platform}'s ${limit}-byte Unix socket path limit, so the bench could never connect to it: use a shorter --out`
    : "";
}

export const withGpuiControl = (session) => ({ ...session, settings: { ...(session.settings ?? {}), cliControl: true } });

export function readyForGpui(dataDir, client = benchClientKey()) {
  const file = join(dataDir, "session.json");
  writeFileSync(file, JSON.stringify(withGpuiControl(JSON.parse(readFileSync(file, "utf8")))));
  writeGpuiAccess(dataDir, client);
}

export function gpuiSeedSession(url, settings = {}, { secondProfileUrl = null } = {}) {
  const tab = { id: "t-seed", windowId: "w-bench", profileId: "default", url, title: "Bench seed", favicon: null, pinned: false, muted: false, zoom: 1,
    customTitle: null, customIcon: null, pinnedUrl: null, openerId: null, createdAt: 1, lastActiveAt: 1 };
  const work = secondProfileUrl && { ...tab, id: "t-work", profileId: "work", url: secondProfileUrl, title: "Bench work" };
  return withGpuiControl({
    version: 2,
    profiles: {
      default: { id: "default", name: "Personal", color: "plum", icon: null, createdAt: 0 },
      ...(work ? { work: { id: "work", name: "Work", color: "blue", icon: null, createdAt: 1 } } : {}),
    },
    profileOrder: work ? ["default", "work"] : ["default"],
    orphanedProfileData: [],
    settings: { searchSuggestions: false, warnBeforeClosingLastTab: false, warnBeforeClosingWindow: false, ...settings },
    windows: [{ id: "w-bench", profileId: "default", incognito: false, tabIds: work ? [tab.id, work.id] : [tab.id],
      activeTabIds: work ? { default: tab.id, work: work.id } : { default: tab.id }, sidebarOpen: true, frame: [80, 80, 1440, 900], createdAt: 1 }],
    windowOrder: ["w-bench"],
    focusedWindowId: "w-bench",
    tabs: work ? [tab, work] : [tab],
    groups: [],
    splits: [],
    closedTabs: [],
    closedWindows: [],
  });
}

export class GpuiControl {
  constructor(dataDir) {
    this.path = join(dataDir, SOCKET);
    this.seq = 0;
    this.pending = new Map();
    this.buf = "";
  }
  static async open(dataDir, { timeoutMs = 60_000, alive = () => true } = {}) {
    const tooLong = socketPathProblem(dataDir);
    if (tooLong) throw new Error(tooLong);
    const end = Date.now() + timeoutMs;
    let last;
    while (Date.now() < end) {
      if (!alive()) throw new Error("the app died before its control socket answered");
      if (existsSync(join(dataDir, SOCKET))) {
        const c = new GpuiControl(dataDir);
        try {
          await c.connect();
          const hello = await c.call("hello", { protocol: PROTOCOL, caller: { name: "native-bench" } }, 5000);
          if (hello.result) return Object.assign(c, { hello: hello.result, answeredAt: Date.now() });
          last = hello.error?.message;
        } catch (error) {
          last = error.message;
        }
        c.close();
      }
      await new Promise((r) => setTimeout(r, 25));
    }
    throw new Error(`the GPUI app's control socket didn't answer in ${timeoutMs / 1000} s (${last ?? "no socket"}): is cliControl on and the client approved?`);
  }
  connect() {
    return new Promise((ok, fail) => {
      const s = connect(this.path);
      s.once("connect", () => ((this.s = s), ok()));
      s.once("error", fail);
      s.on("data", (d) => this.onData(d));
      s.on("close", () => {
        for (const p of this.pending.values()) p({ error: { code: "closed", message: "the control socket closed" } });
        this.pending.clear();
      });
    });
  }
  onData(d) {
    this.buf += d;
    for (let i; (i = this.buf.indexOf("\n")) >= 0; ) {
      const line = this.buf.slice(0, i);
      this.buf = this.buf.slice(i + 1);
      let msg;
      try {
        msg = JSON.parse(line);
      } catch {
        continue;
      }
      const p = msg.id !== undefined && this.pending.get(String(msg.id));
      if (p) this.pending.delete(String(msg.id)), p(msg);
    }
  }
  call(method, params, timeoutMs = 30_000) {
    if (!this.s) return Promise.resolve({ error: { code: "closed", message: "the control socket is closed" } });
    const id = `b${++this.seq}`;
    return new Promise((ok) => {
      const timer = setTimeout(() => (this.pending.delete(id), ok({ error: { code: "timeout", message: `${method} timed out` } })), timeoutMs);
      this.pending.set(id, (msg) => (clearTimeout(timer), ok(msg)));
      this.s.write(JSON.stringify(params === undefined ? { id, method } : { id, method, params }) + "\n");
    });
  }
  async must(method, params, timeoutMs) {
    const r = await this.call(method, params, timeoutMs);
    if (r.error || r.result === undefined) throw new Error(`${method} failed: ${r.error?.message ?? JSON.stringify(r).slice(0, 200)}`);
    return r.result;
  }
  close() {
    this.s?.destroy();
    this.s = null;
  }
}

export const gpuiOps = {
  async focusedWindow(ctl) {
    const windows = await ctl.must("windows");
    return windows.find((w) => w.focused && w.kind === "normal") ?? windows.find((w) => w.kind === "normal");
  },
  async newTab(ctl, url) {
    const at = Date.now();
    await ctl.must("new_tab", { url });
    return at;
  },
  async tabIds(ctl) {
    return (await gpuiOps.focusedWindow(ctl)).tabs.map((t) => [t.id, t.url]);
  },
  async switchTo(ctl, id) {
    const at = Date.now();
    await ctl.must("activate_tab", { tab: id });
    return at;
  },
  async windowProfile(ctl) {
    return (await gpuiOps.focusedWindow(ctl))?.profile ?? null;
  },
  async swipeSidebar(ctl, dx) {
    const at = { type: "scroll", native: true, x: 120, y: 420 };
    const actions = [{ ...at, dx: 0, dy: 0, phase: "mayBegin" }, { ...at, dx: dx / 10, phase: "began" }];
    for (let i = 0; i < 9; i++) actions.push({ ...at, dx: dx / 10, phase: "changed" });
    actions.push({ ...at, dx: 0, phase: "ended" });
    await ctl.must("input", { actions });
  },
  async activateWhere(ctl, wanted) {
    const tab = (await gpuiOps.focusedWindow(ctl)).tabs.find((t) => wanted(t.url));
    if (!tab) throw new Error("no tab in the focused window matches");
    await ctl.must("activate_tab", { tab: tab.id });
  },
  async closeTabsWhere(ctl, keep) {
    const w = await gpuiOps.focusedWindow(ctl);
    const seed = w.tabs.find((t) => keep(t.url));
    if (seed) await ctl.must("activate_tab", { tab: seed.id });
    for (const t of w.tabs) if (!keep(t.url)) await ctl.must("close_tab", { tab: t.id });
  },
  windowUrl: (url) => `${url}&${NEW_WINDOW_MARK}`,
  async openWindow(ctl, url) {
    const at = Date.now();
    await ctl.must("open_url", { url: gpuiOps.windowUrl(url) });
    return at;
  },
  async closeWindowOf(ctl, marker) {
    const windows = await ctl.must("windows");
    const w = windows.find((x) => x.kind === "normal" && x.tabs.some((t) => t.url.includes(marker)));
    if (!w) return;
    await ctl.must("input", { window: w.id, actions: [{ type: "key", key: "cmd-shift-w" }] });
    for (let i = 0; i < 250; i++) {
      if (!(await ctl.must("windows")).some((x) => x.id === w.id)) return;
      await new Promise((r) => setTimeout(r, 20));
    }
    throw new Error(`window ${w.id} stayed open after ⌘⇧W`);
  },
};
