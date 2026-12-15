import { spawnSync } from "node:child_process";
import { existsSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const SYSTEM_LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

export const lsregisterTool = () => process.env.ARDIA_LSREGISTER || SYSTEM_LSREGISTER;
export const installedApp = () => process.env.ARDIA_INSTALLED_APP || "/Applications/Ardia.app";

const realOrResolved = (path) => {
  try {
    return realpathSync(path);
  } catch {
    return resolve(path);
  }
};

const inside = (path, folder) => path.toLowerCase().startsWith(`${folder.toLowerCase().replace(/\/+$/, "")}/`);

export function installedCopy(app, installed = installedApp(), home = process.env.ARDIA_LS_HOME || homedir()) {
  const real = realOrResolved(app);
  if (real === realOrResolved(installed)) return true;
  const folders = ["/Applications", join(home, "Applications")].flatMap((folder) => [folder, realOrResolved(folder)]);
  return folders.some((folder) => inside(real, folder));
}

function spawnFailure(result) {
  if (!result || typeof result !== "object") return null;
  if (result.error) return result.error.message || String(result.error);
  if (result.signal) return `terminated by ${result.signal}`;
  if (typeof result.status === "number" && result.status !== 0) return `exited ${result.status}`;
  return null;
}

export function forgetAppsChecked(apps, { tool = lsregisterTool(), installed = installedApp(), home, run = spawnSync, timeout = 15_000 } = {}) {
  if (!existsSync(tool)) return { ok: true, forgotten: [], failures: [] };
  const forgotten = [];
  const failures = [];
  for (const app of apps) {
    if (!app || installedCopy(app, installed, home)) continue;
    try {
      const failure = spawnFailure(run(tool, ["-u", app], { stdio: "ignore", timeout }));
      if (failure) failures.push({ action: "unregister", path: app, reason: failure });
      else forgotten.push(app);
    } catch (error) {
      failures.push({ action: "unregister", path: app, reason: error?.message ?? String(error) });
    }
  }
  if (existsSync(installed)) {
    try {
      const failure = spawnFailure(run(tool, ["-f", installed], { stdio: "ignore", timeout }));
      if (failure) failures.push({ action: "reclaim", path: installed, reason: failure });
    } catch (error) {
      failures.push({ action: "reclaim", path: installed, reason: error?.message ?? String(error) });
    }
  }
  return { ok: failures.length === 0, forgotten, failures };
}

export function forgetApps(apps, options = {}) {
  return forgetAppsChecked(apps, options).forgotten;
}
