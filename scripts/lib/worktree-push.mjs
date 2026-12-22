import { spawnSync } from "node:child_process";
import fs from "node:fs";

const MAIN_REF = "refs/heads/main";
const WORKTREE_CONFIG_SINCE = [2, 20];
export const WORKTREE_PUSH_CONFIG = [
  ["branch.autoSetupMerge", "false"],
  ["push.default", "current"],
];

function gitIn(worktree, args) {
  const result = spawnSync("git", ["-C", worktree, ...args], { encoding: "utf8" });
  return { ok: result.status === 0, out: (result.stdout ?? "").trim(), err: (result.stderr ?? "").trim() };
}

function realOrSelf(file) {
  try {
    return fs.realpathSync(file);
  } catch {
    return file;
  }
}

export function gitVersionAtLeast(versionText, [major, minor]) {
  const found = /(\d+)\.(\d+)/.exec(versionText);
  if (!found) return false;
  const [have, haveMinor] = [Number(found[1]), Number(found[2])];
  return have > major || (have === major && haveMinor >= minor);
}

function worktreeConfigOn(worktree) {
  return gitIn(worktree, ["config", "--local", "--bool", "--get", "extensions.worktreeConfig"]).out === "true";
}

function worktreeConfigReady(worktree) {
  if (worktreeConfigOn(worktree)) return { ready: true };
  const version = gitIn(worktree, ["--version"]).out;
  if (!gitVersionAtLeast(version, WORKTREE_CONFIG_SINCE)) return { ready: false, reason: `${version || "this git"} predates per-worktree config (git 2.20)` };
  if (gitIn(worktree, ["config", "--local", "--get", "core.worktree"]).ok) return { ready: false, reason: "the repository sets core.worktree, which per-worktree config would hide from the main checkout" };
  if (gitIn(worktree, ["config", "--local", "--bool", "--get", "core.bare"]).out === "true") return { ready: false, reason: "the repository sets core.bare=true, which per-worktree config would hide from the main checkout" };
  const enabled = gitIn(worktree, ["config", "--local", "extensions.worktreeConfig", "true"]);
  if (enabled.ok) return { ready: true, enabled: true };
  if (worktreeConfigOn(worktree)) return { ready: true };
  return { ready: false, reason: `git config extensions.worktreeConfig failed: ${enabled.err}` };
}

const DETACHED_MAINTENANCE_LOCKS_SINCE = [2, 55];

function keepMaintenanceLocked(worktree) {
  if (gitVersionAtLeast(gitIn(worktree, ["--version"]).out, DETACHED_MAINTENANCE_LOCKS_SINCE)) return false;
  if (["maintenance.autoDetach", "gc.autoDetach"].some((key) => gitIn(worktree, ["config", "--get", key]).ok)) return false;
  return gitIn(worktree, ["config", "--local", "maintenance.autoDetach", "false"]).ok;
}

function configureWorktree(worktree) {
  const readiness = worktreeConfigReady(worktree);
  if (!readiness.ready) return { configured: false, reason: readiness.reason };
  for (const [key, value] of WORKTREE_PUSH_CONFIG) {
    const set = gitIn(worktree, ["config", "--worktree", key, value]);
    if (!set.ok) return { configured: false, reason: `git config --worktree ${key} failed: ${set.err}` };
  }
  for (const [key, value] of WORKTREE_PUSH_CONFIG) {
    const seen = gitIn(worktree, ["config", "--get", key]).out;
    if (seen !== value) return { configured: false, reason: `git reads ${key}=${seen || "(unset)"} here, not the worktree's ${value}; this git ignores per-worktree config in this repository` };
  }
  return { configured: true, enabledExtension: readiness.enabled === true };
}

function clearMainUpstream(worktree) {
  const branch = gitIn(worktree, ["symbolic-ref", "--short", "-q", "HEAD"]);
  if (!branch.ok || !branch.out || branch.out === "main") return null;
  const merge = gitIn(worktree, ["config", "--get", `branch.${branch.out}.merge`]).out;
  if (merge !== MAIN_REF && merge !== "main") return null;
  const remote = gitIn(worktree, ["config", "--get", `branch.${branch.out}.remote`]).out || "origin";
  const unset = gitIn(worktree, ["branch", "--unset-upstream"]);
  return unset.ok ? { branch: branch.out, remote } : { branch: branch.out, remote, failed: unset.err };
}

export function guardPushes(worktreeArg, { log = console.log } = {}) {
  const worktree = realOrSelf(worktreeArg);
  const dirs = gitIn(worktree, ["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"]);
  if (!dirs.ok) return { git: false };
  const [gitDir, commonDir] = dirs.out.split("\n");
  const linked = realOrSelf(gitDir) !== realOrSelf(commonDir);
  const config = linked ? configureWorktree(worktree) : { configured: false, reason: "the main checkout keeps its own push config" };
  const upstream = linked ? clearMainUpstream(worktree) : null;
  const cleared = upstream && !upstream.failed ? upstream : null;
  const settings = WORKTREE_PUSH_CONFIG.map(([key, value]) => `${key}=${value}`).join(", ");
  if (linked && keepMaintenanceLocked(worktree)) log("worktree-setup: set maintenance.autoDetach=false for this clone; before git 2.55 a background maintenance run loses its lock, and every fetch can start another repack");
  if (config.configured) log(`worktree-setup: pushes from this worktree go to a same-named branch (${settings} in its own config${config.enabledExtension ? "; turned on extensions.worktreeConfig" : ""})`);
  else if (linked) log(`worktree-setup: left push config alone: ${config.reason}`);
  if (upstream?.failed) log(`worktree-setup: warning: ${upstream.branch} tracks ${upstream.remote}/main, so a bare git push would land on main, and git branch --unset-upstream failed (${upstream.failed}). Run it yourself, then push with git push -u ${upstream.remote} HEAD:${upstream.branch}`);
  if (cleared) log(`worktree-setup: ${cleared.branch} tracked ${cleared.remote}/main, so a bare git push would land on main; unset its upstream. Push it with git push -u ${cleared.remote} HEAD:${cleared.branch}`);
  return { git: true, linked, ...config, cleared, upstreamFailure: upstream?.failed ?? null };
}
