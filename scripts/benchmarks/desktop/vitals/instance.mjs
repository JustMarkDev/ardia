import { execFile, execFileSync, spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { promisify } from "node:util";
import { forgetApps } from "../../../lib/launchservices.mjs";
import { appEnv, freePort, isAlive, listenerPids } from "../../../lib/instance.mjs";
import { GpuiControl, gpuiSeedSession } from "../gpui-driver.mjs";
import { bundleVersion, connect, isArdia, json, mainPid } from "../speedometer.mjs";
import { launchOptions } from "./browsers.mjs";
import { countWindows } from "./invariants.mjs";

const mac = process.platform === "darwin";
const execute = promisify(execFile);

export async function until(read, label, timeout = 15000, interval = 20) {
  const end = performance.now() + timeout;
  do {
    const result = await read();
    if (result) return result;
    await sleep(interval);
  } while (performance.now() < end);
  throw new Error(`timeout waiting for ${label}`);
}

export function seedArdia(home, url) {
  const dir = join(home, "data");
  mkdirSync(dir, { recursive: true });
  const session = gpuiSeedSession(url, { restoreSession: true, warnBeforeQuitting: false });
  session.launchTab = { id: "t-seed", url, profile: "" };
  session.windows[0].frame = [40, 40, 1280, 900];
  writeFileSync(join(dir, "session.json"), JSON.stringify(session));
  writeFileSync(join(dir, "onboarding.json"), JSON.stringify({ version: 1, completedAt: 1 }));
}

export function launchBreakdown(home) {
  const dir = join(home, "data/Telemetry/local");
  if (!existsSync(dir)) return null;
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort().reverse()) {
    for (const line of readFileSync(join(dir, file), "utf8").split("\n").reverse()) {
      if (!line.includes('"perf_launch"')) continue;
      let record;
      try {
        record = JSON.parse(line);
      } catch {
        continue;
      }
      if (record.event !== "perf_launch" || !record.properties) continue;
      const p = record.properties;
      const span = (a, b) => Number.isFinite(a) && Number.isFinite(b) && b >= a ? b - a : null;
      return { preMainMs: p.premain_ms ?? null, engineMs: span(p.chromium_ms, p.engine_ms), gpuiToContentMs: span(p.engine_ms, p.content_ms) };
    }
  }
  return null;
}

function xWindows(pid) {
  const r = spawnSync("xdotool", ["search", "--onlyvisible", "--pid", String(pid)], { encoding: "utf8", timeout: 1000 });
  return r.error ? null : r.stdout.trim().split("\n").filter(Boolean).length;
}

async function firstWindow(pid, acperfBin) {
  if (mac) return Number((await execute(acperfBin, ["waitwindow", String(pid), "20"])).stdout);
  if (!process.env.DISPLAY || xWindows(pid) == null) return null;
  return until(() => xWindows(pid) > 0 && Date.now(), "X11 window");
}

const exited = (pid, ms) => until(() => !isAlive(pid), "browser exit", ms, 50).catch(() => false);

export async function stopInstance(instance, { pid, root, signal, waitForExit = exited }) {
  let stopped = false;
  if (root) {
    await root.send("Browser.close", {}, 3000).catch(() => {});
    root.close();
    stopped = await waitForExit(pid, 8000);
  }
  for (const sig of ["SIGTERM", "SIGKILL"]) {
    if (stopped) break;
    try {
      signal(sig);
    } catch (error) {
      if (error.code !== "ESRCH") console.error(`${sig} to ${pid} failed · ${error.message}`);
    }
    stopped = await waitForExit(pid, 3000);
  }
  if (!stopped) throw new Error(`Cannot confirm exit of ${instance.name} pid ${pid}, profile retained at ${instance.activeHome}`);
  delete instance.activeHome;
}

export function removeProfiles(dir, instances) {
  if (!instances.some((i) => i.activeHome)) rmSync(dir, { recursive: true, force: true });
}

export async function withInstance(instance, run, { home = instance.home, link } = {}) {
  const { name, app, acperfBin } = instance;
  if (instance.activeHome) throw new Error(`${name} is unavailable, profile retained at ${instance.activeHome}`);
  const port = await freePort();
  mkdirSync(home, { recursive: true });
  const { env, args } = launchOptions(name, home, port, { link });
  const executable = mac ? realpathSync(bundleVersion(app).executable) : app;
  if (mac && mainPid(executable).length) throw new Error(`${app} already running`);
  const environment = mac && isArdia(name) ? appEnv(app, env) : env;
  const argv = ["-g", "-n", ...Object.entries(environment).flatMap(([k, v]) => ["--env", `${k}=${v}`]), "-a", app, ...(link ? [link] : []), "--args", ...args];
  const t0 = Date.now();
  let pid, child, root, ctl, stopping;
  const signal = (sig) => {
    if (child) child.kill(sig);
    else if (mainPid(executable).includes(pid)) process.kill(pid, sig);
  };
  const stop = () => stopping ??= stopInstance(instance, { pid, root, signal });
  const interrupt = async () => {
    await stop().catch((error) => console.error(error.message));
    if (mac) forgetApps([app]);
    process.exit(130);
  };
  try {
    if (mac) {
      instance.activeHome = home;
      execFileSync("open", argv, { timeout: 15000 });
      pid = await until(() => mainPid(executable)[0], name, 15000, 5);
    } else {
      child = spawn(app, args, { env: { ...process.env, ...env }, stdio: "ignore" });
      await once(child, "spawn");
      pid = child.pid;
      instance.activeHome = home;
    }
    for (const sig of ["SIGINT", "SIGTERM"]) process.once(sig, interrupt);
    const windowAt = firstWindow(pid, acperfBin).catch(() => null);
    const version = await until(() => {
      if (!isAlive(pid)) throw new Error(`${name} exited before DevTools opened`);
      return json(port, "/json/version");
    }, "DevTools", 30000);
    if (mac && !listenerPids(port).includes(pid)) throw new Error("DevTools belongs to another instance");
    root = await connect(version.webSocketDebuggerUrl);
    const pages = async () => {
      const list = await json(port, "/json/list");
      if (!Array.isArray(list)) throw new Error("page list unavailable");
      return list.filter((t) => t.type === "page");
    };
    const windowId = async (targetId) => (await root.send("Browser.getWindowForTarget", { targetId }).catch(() => null))?.windowId;
    const windowCount = async (targets) => {
      if (mac) return countWindows(JSON.parse(execFileSync(acperfBin, ["windows", String(pid)], { encoding: "utf8" })));
      const native = process.env.DISPLAY && xWindows(pid);
      if (native > 0) return native;
      const ids = await Promise.all(targets.map((p) => windowId(p.id)));
      return ids.every(Number.isFinite) ? new Set(ids).size : null;
    };
    const control = async () => ctl ??= await GpuiControl.open(join(home, "data"), { timeoutMs: 4000 });
    return await run({ name, pid, app, acperfBin, root, pages, windowId, windowCount, control, t0, version, windowAt });
  } finally {
    try {
      if (pid) await stop();
    } finally {
      for (const sig of ["SIGINT", "SIGTERM"]) process.removeListener(sig, interrupt);
      if (instance.activeHome) child?.unref();
      ctl?.close();
    }
  }
}
