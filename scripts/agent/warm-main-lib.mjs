import { spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describePrune, pruneStaleObjects, usablePython } from "./build-folders-lib.mjs";
import { LOW_DISK_STATUS } from "./disk-guard.mjs";
import { idleHoursFrom } from "./reclaim-lib.mjs";
import { freeBytesOn, nearestExisting } from "./free-space.mjs";

export { freeBytesOn };

export const PROFILES = ["test", "release", "kani"];
export const META = ".warm-main.json";
export const SOURCES = ".warm-main-sources.json";
export const RELOCATED = ".warm-main-relocated.json";
export const RELOCATED_UNITS = ".warm-main-relocated-units.json";
export const LAUNCHD_LABEL = "com.ardia.warm-main";
export const DEFAULT_INTERVAL_SECONDS = 1800;
export const DEFAULT_MIN_FREE_GIB = 35;
export const DEFAULT_FLOOR_GIB = 20;
const GIB = 1024 ** 3;
const META_VERSION = 1;

const here = path.dirname(fileURLToPath(import.meta.url));
export const WARM_MAIN_SCRIPT = path.join(here, "warm-main");
const DISK_GUARD = path.join(here, "disk-guard.mjs");
const CARGO_PATH_LIB = path.join(here, "..", "lib", "cargo-path.sh");
const RUNTIME_SHADERS_LIB = path.join(here, "..", "lib", "runtime-shaders.sh");
const SYSTEM_PATH = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];

export class UsageError extends Error {
  constructor(message) {
    super(message);
    this.exitCode = 64;
  }
}

export function warmPaths(env = process.env, home = os.homedir()) {
  const root = path.resolve(env.ARDIA_WARM_ROOT || path.join(home, "ardia", "target", "warm-main"));
  const app = path.resolve(env.ARDIA_WARM_MAIN_APP || path.join(home, "ardia-warm", "main.app"));
  const worktree = path.resolve(env.ARDIA_WARM_WORKTREE || path.join(home, "ardia-warm", "worktree"));
  return { root, app, appSha: `${app}.sha`, worktree, log: path.join(path.dirname(app), "warm-main.log") };
}

export function profileCommands(profile, { appOut, runtimeShaders = false, shaderFlags = [] } = {}) {
  const slot = ["scripts/agent/locked", "cargo", "--wait", "3600", "--"];
  if (profile === "test") {
    return [
      [...slot, "cargo", "test", "--locked", "--workspace", ...shaderFlags, "--no-run"],
      [...slot, "cargo", "clippy", "--locked", "--workspace", ...shaderFlags, "--all-targets", "--no-deps"],
    ];
  }
  if (profile === "release") return [["scripts/build-gpui-macos.sh", "--release", ...(runtimeShaders ? ["--runtime-shaders"] : []), "--out", appOut]];
  if (profile === "kani") return [[...slot, "cargo", "kani", "--workspace", ...shaderFlags, "--only-codegen"]];
  throw new UsageError(`unknown profile ${profile}; use ${PROFILES.join(", ")}`);
}

export function cargoDirs(env = process.env) {
  const result = spawnSync("/bin/bash", ["-c", '. "$1" && cargo_dirs', "bash", CARGO_PATH_LIB], { env, encoding: "utf8" });
  return result.status === 0 ? result.stdout.split("\n").filter(Boolean) : [];
}

export function withCargoPath(env = process.env) {
  const result = spawnSync("/bin/bash", ["-c", '. "$1" && ardia_cargo_on_path && printf %s "$PATH"', "bash", CARGO_PATH_LIB], { env, encoding: "utf8" });
  return result.status === 0 && result.stdout && result.stdout !== env.PATH ? { ...env, PATH: result.stdout } : env;
}

export function runtimeShadersNeeded({ env = process.env } = {}) {
  const result = spawnSync("/bin/bash", ["-c", '. "$1" && runtime_shaders_needed', "bash", RUNTIME_SHADERS_LIB], { env, encoding: "utf8" });
  return result.status === 0;
}

export function runtimeShaderFlags({ cwd, env = process.env }) {
  const result = spawnSync("/bin/bash", ["-c", '. "$1" && runtime_shader_features --workspace', "bash", RUNTIME_SHADERS_LIB], { cwd, env, encoding: "utf8" });
  if (result.status !== 0) throw new Error(`cargo metadata failed in ${cwd}, so the workspace's runtime_shaders features are unknown: ${(result.stderr || "").trim()}`);
  return result.stdout.trim().split(/\s+/).filter(Boolean);
}

function lstatOrNull(file) {
  try {
    return fs.lstatSync(file);
  } catch {
    return null;
  }
}

export function readMeta(dir) {
  try {
    const meta = JSON.parse(fs.readFileSync(path.join(dir, META), "utf8"));
    if (meta?.version !== META_VERSION || typeof meta.sha !== "string" || !/^[0-9a-f]{40}$/.test(meta.sha)) return null;
    return meta;
  } catch {
    return null;
  }
}

export function isEmptyOrMissing(dir) {
  const stat = lstatOrNull(dir);
  if (!stat) return true;
  if (!stat.isDirectory()) return false;
  return fs.readdirSync(dir).length === 0;
}

export function deviceOf(file) {
  return fs.statSync(nearestExisting(file)).dev;
}

const CLONEFILE_PY = [
  "import ctypes, os, sys",
  "libc = ctypes.CDLL(None, use_errno=True)",
  "if libc.clonefile(os.fsencode(sys.argv[1]), os.fsencode(sys.argv[2]), 0) != 0:",
  "    sys.exit(os.strerror(ctypes.get_errno()))",
].join("\n");

export function cloneTree(source, destination, { python = usablePython() } = {}) {
  if (python) {
    const kernel = spawnSync(python, ["-I", "-c", CLONEFILE_PY, source, destination], { encoding: "utf8" });
    if (kernel.status === 0) return { ok: true, via: "clonefile" };
    fs.rmSync(destination, { recursive: true, force: true });
  }
  const result = spawnSync("cp", ["-cR", source, destination], { encoding: "utf8" });
  if (result.error) return { ok: false, reason: result.error.message };
  if (result.status !== 0) return { ok: false, reason: (result.stderr || `cp exited ${result.status}`).trim() };
  return { ok: true, via: "cp -c" };
}

function inside(parent, child) {
  const relative = path.relative(parent, child);
  return relative === "" || (!relative.startsWith("..") && !path.isAbsolute(relative));
}

function git(dir, args, options = {}) {
  return spawnSync("git", ["-C", dir, ...args], { encoding: "utf8", maxBuffer: 256 * 1024 * 1024, ...options });
}

function gitList(dir, args) {
  const result = git(dir, [...args, "-z"]);
  if (result.status !== 0) return null;
  return result.stdout.split("\0").filter(Boolean);
}

export function topLevelOf(dir) {
  const result = git(dir, ["rev-parse", "--show-toplevel"]);
  return result.status === 0 ? fs.realpathSync(result.stdout.replace(/\n$/, "")) : null;
}

export function recordSources(worktree) {
  const files = gitList(worktree, ["ls-files", "--cached"]) ?? [];
  const sources = {};
  for (const name of files) {
    let stat;
    try {
      stat = fs.lstatSync(path.join(worktree, name), { bigint: true });
    } catch {
      continue;
    }
    if (stat.isFile()) sources[name] = String(stat.mtimeNs);
  }
  return sources;
}

function hasCargoBuild(dir) {
  return Boolean(lstatOrNull(path.join(dir, "CACHEDIR.TAG")) || lstatOrNull(path.join(dir, ".rustc_info.json")));
}

function newestFingerprintMs(target) {
  let newest = 0;
  let profiles = [];
  try {
    profiles = fs.readdirSync(target, { withFileTypes: true }).filter((entry) => entry.isDirectory());
  } catch {
    return newest;
  }
  for (const profile of profiles) {
    const fingerprints = path.join(target, profile.name, ".fingerprint");
    let units = [];
    try {
      units = fs.readdirSync(fingerprints);
    } catch {
      continue;
    }
    for (const unit of units) {
      let files = [];
      try {
        files = fs.readdirSync(path.join(fingerprints, unit));
      } catch {
        continue;
      }
      for (const file of files) {
        const stat = lstatOrNull(path.join(fingerprints, unit, file));
        if (stat && stat.mtimeMs > newest) newest = stat.mtimeMs;
      }
    }
  }
  return newest;
}

export function otherBuilds({ worktree, exclude = [] }) {
  const targetRoot = path.join(worktree, "target");
  const skipped = exclude.map((dir) => path.resolve(dir));
  const candidates = [targetRoot];
  try {
    for (const entry of fs.readdirSync(targetRoot, { withFileTypes: true })) {
      if (entry.isDirectory()) candidates.push(path.join(targetRoot, entry.name));
    }
  } catch {
    return [];
  }
  const busy = [];
  for (const dir of candidates) {
    if (skipped.some((skip) => inside(skip, dir))) continue;
    if (!hasCargoBuild(dir)) continue;
    const meta = readMeta(dir);
    if (meta?.seededAtMs && newestFingerprintMs(dir) <= meta.seededAtMs) continue;
    busy.push(dir);
  }
  return busy;
}

function secondsFromNs(ns) {
  const micros = BigInt(ns) / 1000n;
  return Number(micros) / 1e6;
}

const SKIPPED_BUILD_DIRS = new Set(["incremental", ".fingerprint"]);

function buildPackageKey(file, target) {
  const parts = path.relative(target, file).split(path.sep);
  const index = parts.lastIndexOf("build");
  if (index < 0 || index + 1 >= parts.length) return null;
  const name = parts[index + 1];
  return name.replace(/-[0-9a-f]{16}$/, "");
}

function dependencySources(text, root) {
  const sources = [];
  for (const line of text.split("\n")) {
    if (!line.endsWith(":") || line.startsWith("#") || /[^\\]: /.test(line)) continue;
    const source = line.slice(0, -1).replace(/\\ /g, " ");
    if (!path.isAbsolute(source)) sources.push(source);
    else if (source.startsWith(`${root}/`)) sources.push(source.slice(root.length + 1));
  }
  return sources;
}

const GENERATED_TEXT = /\.(rs|h|hpp|inc|in|txt|json|toml)$/;

function generatedText(file, name) {
  if (!GENERATED_TEXT.test(name) || !file.split(path.sep).includes("out")) return false;
  return (lstatOrNull(file)?.size ?? Infinity) <= 1024 * 1024;
}

const HASHED = /(?:^|-)[0-9a-f]{16}$/;

function fingerprintOf(file, target) {
  const parts = path.relative(target, file).split(path.sep);
  const build = parts.lastIndexOf("build");
  if (build >= 0 && /^[0-9a-f]{16}$/.test(parts[build + 2] ?? "")) return path.join(...parts.slice(0, build + 3), "fingerprint");
  if (build >= 0 && HASHED.test(parts[build + 1] ?? "")) return path.join(...parts.slice(0, build), ".fingerprint", parts[build + 1]);
  const hash = /-([0-9a-f]{16})\.d$/.exec(file)?.[1];
  const folder = path.join(...parts.slice(0, -2), ".fingerprint");
  let units = [];
  try {
    units = fs.readdirSync(path.join(target, folder));
  } catch {}
  const unit = hash && units.find((name) => name.endsWith(`-${hash}`));
  return unit ? path.join(folder, unit) : null;
}

const scriptUnit = (file) => /.*\/build\/([^/]+(?:\/[0-9a-f]{16}(?=\/))?)/.exec(file)?.[1] ?? null;

const CLIPPY_READS = new Set(["clippy.toml", ".clippy.toml", "Cargo.toml"]);

export function relocatedBuilds({ target, worktree }) {
  const roots = [...new Set([worktree, fs.realpathSync(worktree)])];
  const mentions = (text) => roots.some((root) => text.includes(`${root}/`) || text.includes(`=${root}\n`) || text.endsWith(`=${root}`));
  const relocated = new Set();
  const buildScripts = new Map();
  const rerun = new Set();
  const units = new Set();
  const unplaced = new Set();
  const generated = new Set();
  const includers = [];
  const relocate = (file, sources) => {
    const unit = fingerprintOf(file, target);
    if (unit) units.add(unit);
    else for (const source of sources) unplaced.add(source);
  };
  const visit = (dir) => {
    let entries = [];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (!SKIPPED_BUILD_DIRS.has(entry.name)) visit(file);
        continue;
      }
      if (!entry.isFile()) continue;
      if (entry.name.endsWith(".d")) {
        const text = fs.readFileSync(file, "utf8");
        const root = roots.find((candidate) => text.includes(candidate)) ?? roots[0];
        const sources = dependencySources(text, root).filter((source) => !CLIPPY_READS.has(source));
        if (entry.name.startsWith("build_script_build")) {
          const key = buildPackageKey(file, target);
          if (key) buildScripts.set(key, [...(buildScripts.get(key) ?? []), ...sources]);
        }
        const envHit = text.split("\n").some((line) => line.startsWith("# env-dep:") && mentions(`${line}\n`));
        const sourceHit = text.split("\n").some((line) => line.endsWith(":") && roots.some((candidate) => line.startsWith(`${candidate}/`) && !CLIPPY_READS.has(line.slice(candidate.length + 1, -1))));
        const outDir = /^# env-dep:OUT_DIR=(.+)$/m.exec(text)?.[1];
        if (outDir) includers.push({ file, sources, script: scriptUnit(outDir) });
        if (envHit || sourceHit) {
          for (const source of sources) relocated.add(source);
          relocate(file, sources);
        }
      } else if (entry.name === "stdout" || entry.name === "output" || generatedText(file, entry.name)) {
        if (mentions(fs.readFileSync(file, "utf8"))) {
          const key = buildPackageKey(file, target);
          if (key) rerun.add(key);
          relocate(file, []);
          generated.add(scriptUnit(file));
        }
      }
    }
  };
  visit(target);
  for (const { file, sources, script } of includers) if (generated.has(script)) relocate(file, sources);
  for (const key of rerun) for (const source of buildScripts.get(key) ?? []) relocated.add(source);
  return { sources: [...relocated].sort(), units: [...units].sort(), unplaced: [...unplaced].sort() };
}

export function readRelocatedUnits(dir) {
  try {
    const { build, units, unplaced } = JSON.parse(fs.readFileSync(path.join(dir, RELOCATED_UNITS), "utf8"));
    const meta = readMeta(dir);
    if (!meta || build.sha !== meta.sha || build.builtAtMs !== meta.builtAtMs) return null;
    return units.every((unit) => !path.isAbsolute(unit) && !unit.split(/[\\/]/).includes("..")) ? { units, unplaced } : null;
  } catch {
    return null;
  }
}

export function forgetRelocatedUnits(dir) {
  const units = readRelocatedUnits(dir)?.units ?? [];
  for (const unit of units) fs.rmSync(path.join(dir, unit), { recursive: true, force: true });
  return units.length;
}

function parentsOf(names) {
  const parents = new Set();
  for (const name of names) for (let dir = path.posix.dirname(name); dir !== "." && !parents.has(dir); dir = path.posix.dirname(dir)) parents.add(dir);
  return parents;
}

export function alignSources({ worktree, target, snapshot, meta, now = Date.now() }) {
  const sourcesFile = path.join(target, SOURCES);
  let sources;
  try {
    sources = JSON.parse(fs.readFileSync(sourcesFile, "utf8"));
  } catch {
    return { aligned: false, reason: `the snapshot has no ${SOURCES}` };
  }
  const busy = otherBuilds({ worktree, exclude: [target, snapshot].filter(Boolean) });
  if (busy.length) return { aligned: false, reason: `other cargo builds live in ${busy.join(", ")}` };
  if (git(worktree, ["cat-file", "-e", `${meta.sha}^{commit}`]).status !== 0) {
    return { aligned: false, reason: `${meta.sha.slice(0, 12)} isn't in this repository` };
  }
  let relocated;
  try {
    relocated = new Set(readRelocatedUnits(target)?.unplaced ?? JSON.parse(fs.readFileSync(path.join(target, RELOCATED), "utf8")));
  } catch {
    return { aligned: false, reason: `the snapshot has no ${RELOCATED}, so crates that embed its worktree path can't be told apart` };
  }
  const tracked = gitList(worktree, ["ls-files", "--cached"]);
  const changed = gitList(worktree, ["diff", "--name-only", "--no-renames", meta.sha]);
  const untracked = gitList(worktree, ["ls-files", "--others", "--exclude-standard"]);
  if (!tracked || !changed || !untracked) return { aligned: false, reason: "git couldn't list the worktree's files" };
  const differs = new Set(changed);
  let backdated = 0;
  let touched = 0;
  const nowSeconds = now / 1000;
  for (const name of tracked) {
    const file = path.join(worktree, name);
    const stat = lstatOrNull(file);
    if (!stat?.isFile()) continue;
    if (differs.has(name) || relocated.has(name) || sources[name] === undefined) {
      if (stat.mtimeMs <= meta.builtAtMs) {
        fs.utimesSync(file, nowSeconds, nowSeconds);
        touched++;
      }
      continue;
    }
    const seconds = secondsFromNs(sources[name]);
    if (Math.abs(stat.mtimeMs / 1000 - seconds) < 1e-6) continue;
    fs.utimesSync(file, seconds, seconds);
    backdated++;
  }
  for (const name of untracked) {
    const file = path.join(worktree, name);
    const stat = lstatOrNull(file);
    if (stat?.isFile() && stat.mtimeMs <= meta.builtAtMs) {
      fs.utimesSync(file, nowSeconds, nowSeconds);
      touched++;
    }
  }
  const oldest = secondsFromNs(Object.values(sources).reduce((least, ns) => (BigInt(ns) < least ? BigInt(ns) : least), BigInt(Math.trunc(meta.builtAtMs)) * 1_000_000n));
  const changedFolders = parentsOf([...changed, ...untracked]);
  for (const dir of parentsOf(tracked)) {
    const folder = path.join(worktree, dir);
    if (!changedFolders.has(dir) && lstatOrNull(folder)?.isDirectory()) fs.utimesSync(folder, oldest, oldest);
  }
  return { aligned: true, backdated, touched, relocated: relocated.size };
}

function sameSnapshot(a, b) {
  return Boolean(a && b && a.sha === b.sha && a.profile === b.profile && a.builtAtMs === b.builtAtMs && a.startedAtMs === b.startedAtMs);
}

export function copyTree(source, destination) {
  for (const command of [["ditto", source, destination], ["cp", "-pR", source, destination]]) {
    const result = spawnSync(command[0], command.slice(1), { encoding: "utf8" });
    if (!result.error && result.status === 0) return;
    fs.rmSync(destination, { recursive: true, force: true });
  }
  throw new Error(`couldn't copy ${source} to ${destination}`);
}

export function moveTree(source, destination, { rename = fs.renameSync, copy = copyTree } = {}) {
  try {
    rename(source, destination);
  } catch (error) {
    if (error.code !== "EXDEV") throw error;
    copy(source, destination);
    fs.rmSync(source, { recursive: true, force: true });
  }
}

export function seedTarget({
  dest,
  profile = "test",
  worktree = null,
  align = true,
  env = process.env,
  home = os.homedir(),
  platform = process.platform,
  clone = cloneTree,
  device = deviceOf,
  now = () => Date.now(),
}) {
  if (!PROFILES.includes(profile)) throw new UsageError(`unknown profile ${profile}; use ${PROFILES.join(", ")}`);
  if (!dest) throw new UsageError("--seed needs a target folder");
  const target = path.resolve(dest);
  const paths = warmPaths(env, home);
  const snapshot = path.join(paths.root, profile);
  const skip = (reason) => ({ seeded: false, target, snapshot, profile, reason });
  if (platform !== "darwin") return skip("APFS clones need macOS");
  const meta = readMeta(snapshot);
  if (!meta) return skip(`no warm ${profile} snapshot in ${snapshot} (scripts/agent/warm-main --sync builds one)`);
  if (inside(paths.root, target) || inside(target, paths.root)) return skip(`${target} overlaps the warm snapshots`);
  if (!isEmptyOrMissing(target)) return skip(`${target} already holds files`);
  if (device(snapshot) !== device(path.dirname(target))) return skip(`${target} is on another volume than ${snapshot}`);
  const started = now();
  fs.mkdirSync(path.dirname(target), { recursive: true });
  const staging = `${target}.warm-seed-${process.pid}-${randomBytes(4).toString("hex")}`;
  const cloned = clone(snapshot, staging);
  if (!cloned.ok) {
    fs.rmSync(staging, { recursive: true, force: true });
    return skip(`cp -c failed: ${cloned.reason}`);
  }
  const clonedMeta = readMeta(staging);
  if (!sameSnapshot(meta, clonedMeta) || !sameSnapshot(clonedMeta, readMeta(snapshot))) {
    fs.rmSync(staging, { recursive: true, force: true });
    return skip(`${snapshot} changed while it was being cloned; seed again`);
  }
  const rebuilt = forgetRelocatedUnits(staging);
  const seededMeta = { ...clonedMeta, seededFrom: snapshot, seededAtMs: now() };
  fs.writeFileSync(path.join(staging, META), `${JSON.stringify(seededMeta, null, 2)}\n`);
  try {
    if (lstatOrNull(target)) fs.rmdirSync(target);
    fs.renameSync(staging, target);
  } catch (error) {
    fs.rmSync(staging, { recursive: true, force: true });
    return skip(`${target} filled up while seeding (${error.code ?? error.message})`);
  }
  const ms = now() - started;
  const root = worktree ? topLevelOf(worktree) : null;
  const alignment = !align
    ? { aligned: false, reason: "--no-align" }
    : root && lstatOrNull(path.join(root, "Cargo.toml"))
      ? alignSources({ worktree: root, target, snapshot, meta: seededMeta, now: now() })
      : { aligned: false, reason: "no Cargo workspace to align" };
  return { seeded: true, target, snapshot, profile, sha: clonedMeta.sha, ms, via: cloned.via ?? "clone", rebuilt, alignment };
}

export function appStatus({ env = process.env, home = os.homedir(), sha = null } = {}) {
  const paths = warmPaths(env, home);
  let stamped = null;
  try {
    stamped = fs.readFileSync(paths.appSha, "utf8").trim();
  } catch {}
  const present = Boolean(lstatOrNull(path.join(paths.app, "Contents", "Info.plist")));
  const matches = present && stamped !== null && sha !== null && stamped === sha;
  return { path: paths.app, present, sha: stamped, wanted: sha, matches };
}

export function resolveSha(ref, { cwd = process.cwd() } = {}) {
  if (/^[0-9a-f]{40}$/.test(ref)) return ref;
  const result = git(cwd, ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`]);
  return result.status === 0 ? result.stdout.trim() : null;
}

export function mainCheckoutOf(dir) {
  const result = git(dir, ["rev-parse", "--path-format=absolute", "--git-common-dir"]);
  if (result.status !== 0) return null;
  const common = result.stdout.replace(/\n$/, "");
  return path.basename(common) === ".git" ? path.dirname(common) : null;
}

function writeMetaFiles(dir, meta, sources, relocated) {
  fs.writeFileSync(path.join(dir, SOURCES), `${JSON.stringify(sources)}\n`);
  fs.writeFileSync(path.join(dir, RELOCATED), `${JSON.stringify(relocated.sources)}\n`);
  fs.writeFileSync(path.join(dir, RELOCATED_UNITS), `${JSON.stringify({ build: { sha: meta.sha, builtAtMs: meta.builtAtMs }, units: relocated.units, unplaced: relocated.unplaced })}\n`);
  fs.writeFileSync(path.join(dir, META), `${JSON.stringify(meta, null, 2)}\n`);
}

function swapInto(staging, final, { rename = fs.renameSync, swapped = () => {}, record = false } = {}) {
  const old = `${final}.old-${process.pid}-${randomBytes(4).toString("hex")}`;
  const replacing = Boolean(lstatOrNull(final));
  if (replacing && record) recordTemporary(old, { moving: final });
  if (replacing) rename(final, old);
  try {
    rename(staging, final);
  } catch (error) {
    if (replacing) rename(old, final);
    if (record) forgetTemporary(old);
    throw error;
  }
  swapped();
  fs.rmSync(old, { recursive: true, force: true });
  if (record) forgetTemporary(old);
}

export function parseMinFreeGiB(value, source) {
  const text = String(value).trim();
  const number = Number(text);
  if (text === "" || !Number.isFinite(number) || number < 0) throw new UsageError(`${source} takes a number of GiB, 0 or more (0 turns the disk check off), not ${JSON.stringify(String(value))}`);
  return number;
}

export function minFreeGiBFrom(env = process.env, override = null) {
  if (override !== null && override !== undefined) return parseMinFreeGiB(override, "--min-free-gb");
  if (env.ARDIA_WARM_MIN_FREE_GB !== undefined && env.ARDIA_WARM_MIN_FREE_GB !== "") return parseMinFreeGiB(env.ARDIA_WARM_MIN_FREE_GB, "ARDIA_WARM_MIN_FREE_GB");
  return DEFAULT_MIN_FREE_GIB;
}

export function floorGiBFrom(env = process.env, override = null) {
  if (override !== null && override !== undefined) return parseMinFreeGiB(override, "--floor-gb");
  if (env.ARDIA_WARM_FLOOR_GB) return parseMinFreeGiB(env.ARDIA_WARM_FLOOR_GB, "ARDIA_WARM_FLOOR_GB");
  return DEFAULT_FLOOR_GIB;
}

export function processAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error.code === "EPERM";
  }
}

const ORPHAN_PATTERNS = [/^\.(?:test|release|kani)\.building-(\d+)$/, /^\.app-(\d+)$/, /^(?:test|release|kani)\.old-(\d+)-[0-9a-f]+$/];

const TEMPORARY = ".temporary";

function temporaryRecord(dir) {
  const records = path.join(path.dirname(dir), TEMPORARY);
  const stat = lstatOrNull(records);
  if (stat && !stat.isDirectory()) throw new Error(`${records} isn't a folder of its own, so its records can't be trusted; move it away`);
  return path.join(records, `${path.basename(dir)}.json`);
}

export function recordTemporary(dir, { moving = dir } = {}) {
  const { dev, ino } = fs.lstatSync(moving);
  const record = temporaryRecord(dir);
  fs.mkdirSync(path.dirname(record), { recursive: true });
  fs.rmSync(record, { force: true });
  fs.writeFileSync(record, JSON.stringify({ path: dir, dev, ino }), { flag: "wx" });
}

export function madeBySync(dir) {
  try {
    const record = JSON.parse(fs.readFileSync(temporaryRecord(dir), "utf8"));
    const { dev, ino } = fs.lstatSync(dir);
    return record.path === dir && record.dev === dev && record.ino === ino;
  } catch {
    return false;
  }
}

function forgetTemporary(dir) {
  const record = temporaryRecord(dir);
  fs.rmSync(record, { force: true });
  if (lstatOrNull(path.dirname(record)) && fs.readdirSync(path.dirname(record)).length === 0) fs.rmdirSync(path.dirname(record));
}

function removeTemporary(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  forgetTemporary(dir);
}

function claimTemporary(dir) {
  if (!lstatOrNull(dir)) return;
  if (!madeBySync(dir)) throw new Error(`${dir} exists and no sync made it; move it away`);
  removeTemporary(dir);
}

function createTemporary(dir, make = () => fs.mkdirSync(dir)) {
  make();
  try {
    recordTemporary(dir);
  } catch (error) {
    fs.rmSync(dir, { recursive: true, force: true });
    throw error;
  }
}

function cloneInto(staging, snapshot, clone) {
  if (fs.readdirSync(snapshot).every((name) => clone(path.join(snapshot, name), path.join(staging, name)).ok)) return;
  for (const name of fs.readdirSync(staging)) fs.rmSync(path.join(staging, name), { recursive: true, force: true });
}

function dropTemporary(dir) {
  if (madeBySync(dir)) removeTemporary(dir);
  else if (!lstatOrNull(dir)) forgetTemporary(dir);
}

export function reapOrphans({ root, alive = processAlive, self = process.pid, log = console.log }) {
  let names = [];
  try {
    names = fs.readdirSync(root);
  } catch {
    return [];
  }
  const reaped = [];
  for (const name of names) {
    const pid = ORPHAN_PATTERNS.map((pattern) => name.match(pattern)).find(Boolean)?.slice(1).find(Boolean);
    if (!pid || Number(pid) === self || alive(Number(pid))) continue;
    const dir = path.join(root, name);
    if (!madeBySync(dir)) {
      log(`warm-main: kept ${dir}: no record shows that a sync made it`);
      continue;
    }
    const profile = /^(\w+)\.old-/.exec(name)?.[1];
    if (profile && !lstatOrNull(path.join(root, profile)) && readMeta(path.join(root, name))) {
      fs.renameSync(dir, path.join(root, profile));
      forgetTemporary(dir);
      log(`warm-main: put the ${profile} snapshot back that a sync stopped halfway through swapping`);
      continue;
    }
    removeTemporary(dir);
    reaped.push(name);
  }
  if (reaped.length) log(`warm-main: removed ${reaped.length} leftover build folder(s) of dead syncs from ${root}: ${reaped.join(", ")}`);
  return reaped;
}

function formatGiB(bytes) {
  return (bytes / GIB).toFixed(1);
}

export class LowDiskError extends Error {}

export function defaultRun(command, { cwd, env, guard = null }) {
  const argv = guard ? [process.execPath, DISK_GUARD, JSON.stringify({ command, owner: process.pid, ...guard })] : command;
  const result = spawnSync(argv[0], argv.slice(1), { cwd, env, stdio: "inherit" });
  if (guard && result.status === LOW_DISK_STATUS) throw new LowDiskError(`${command.join(" ")} was stopped`);
  if (result.error) throw new Error(`${command.join(" ")} didn't start: ${result.error.message}`);
  if (result.status !== 0) throw new Error(`${command.join(" ")} exited ${result.status ?? result.signal}`);
}

function defaultAvailable(profile, { cwd, env }) {
  if (profile !== "kani") return true;
  return spawnSync("cargo", ["kani", "--version"], { cwd, env, stdio: "ignore" }).status === 0;
}

export function dedicatedWorktree({ repo, worktree }) {
  const dotGit = lstatOrNull(path.join(worktree, ".git"));
  if (!dotGit?.isFile()) return false;
  const common = (dir) => {
    const result = git(dir, ["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    return result.status === 0 ? fs.realpathSync(result.stdout.replace(/\n$/, "")) : null;
  };
  const top = topLevelOf(worktree);
  return top === fs.realpathSync(worktree) && top !== fs.realpathSync(repo) && common(worktree) !== null && common(worktree) === common(repo);
}

export function prepareWorktree({ repo, worktree, sha, run }) {
  if (lstatOrNull(worktree) && !dedicatedWorktree({ repo, worktree })) {
    if (lstatOrNull(path.join(worktree, ".git")) || !isEmptyOrMissing(worktree)) {
      throw new Error(`${worktree} isn't a dedicated warm worktree of ${repo} (ARDIA_WARM_WORKTREE); refusing to check out over it`);
    }
  }
  if (!lstatOrNull(path.join(worktree, ".git"))) {
    fs.mkdirSync(path.dirname(worktree), { recursive: true });
    run(["git", "-C", repo, "-c", "core.hooksPath=/dev/null", "worktree", "add", "--detach", worktree, sha], { cwd: repo, env: process.env });
    return;
  }
  run(["git", "-C", worktree, "-c", "core.hooksPath=/dev/null", "checkout", "--detach", "--force", sha], { cwd: worktree, env: process.env });
}

export function checkOutLatestCopy({ repo, env = process.env, home = os.homedir(), run = defaultRun }) {
  if (!repo) throw new Error("couldn't find the main checkout to sync from");
  run(["git", "-C", repo, "fetch", "--quiet", "origin", "main"], { cwd: repo, env });
  const sha = resolveSha("origin/main", { cwd: repo });
  if (!sha) throw new Error(`${repo} has no origin/main`);
  const { worktree } = warmPaths(env, home);
  prepareWorktree({ repo, worktree, sha, run });
  return path.join(worktree, "scripts", "agent", "warm-main");
}

export function syncWarm({
  repo,
  profiles = ["test"],
  app = false,
  fetch = true,
  env = process.env,
  home = os.homedir(),
  commandsFor = profileCommands,
  run = defaultRun,
  available = defaultAvailable,
  shadersNeeded = runtimeShadersNeeded,
  shaderFlagsFor = runtimeShaderFlags,
  clone = cloneTree,
  rename = fs.renameSync,
  now = () => Date.now(),
  log = console.log,
  minFreeGiB = null,
  floorGiB = null,
  freeBytes = freeBytesOn,
  alive = processAlive,
  prune = pruneStaleObjects,
  reclaim = () => {},
}) {
  const paths = warmPaths(env, home);
  if (!repo) throw new Error("couldn't find the main checkout to sync from");
  const headroomGiB = minFreeGiBFrom(env, minFreeGiB);
  const floor = floorGiBFrom(env, floorGiB);
  reapOrphans({ root: paths.root, alive, log });
  try {
    reclaim();
  } catch (error) {
    log(`warm-main: idle build folders weren't checked: ${error.message}`);
  }
  const cargoEnv = withCargoPath(env);
  if (fetch) run(["git", "-C", repo, "fetch", "--quiet", "origin", "main"], { cwd: repo, env: cargoEnv });
  const sha = resolveSha("origin/main", { cwd: repo });
  if (!sha) throw new Error(`${repo} has no origin/main`);
  const runtimeShaders = shadersNeeded({ env: cargoEnv });
  const wanted = app && !profiles.includes("release") ? [...profiles, "release"] : profiles;
  const done = [];
  const fresh = wanted.filter((profile) => {
    const current = readMeta(path.join(paths.root, profile));
    const appFresh = !(app && profile === "release") || appStatus({ env, home, sha }).matches;
    return current?.sha !== sha || Boolean(current.runtimeShaders) !== runtimeShaders || !appFresh;
  });
  if (!fresh.length) {
    log(`warm-main: ${wanted.join(", ")} already match origin/main ${sha.slice(0, 12)}`);
    return { sha, built: done, upToDate: true };
  }
  fs.mkdirSync(paths.root, { recursive: true });
  const lowDisk = (profile) => {
    if (headroomGiB <= 0) return null;
    const free = freeBytes(paths.root);
    if (free >= headroomGiB * GIB) return null;
    log(`warm-main: skipping ${profile}${profile === fresh.at(-1) ? "" : " and the rest"}: ${formatGiB(free)} GiB free on the volume of ${paths.root}, below the ${headroomGiB} GiB headroom a snapshot build needs; free disk space, or set ARDIA_WARM_MIN_FREE_GB or --min-free-gb (0 turns the check off)`);
    return { profile, freeBytes: free, minFreeGiB: headroomGiB };
  };
  const tooLow = lowDisk(fresh[0]);
  if (tooLow) return { sha, built: done, upToDate: false, lowDisk: tooLow };
  prepareWorktree({ repo, worktree: paths.worktree, sha, run });
  const buildEnv = { ...cargoEnv, ARDIA_WARM_SEED: "0", RUSTC_WRAPPER: "", GPUI_CHECKS_HERE: "1", GPUI_CHECKS_RUNTIME_SHADERS: runtimeShaders ? "1" : "0" };
  const shaderFlags = runtimeShaders ? shaderFlagsFor({ cwd: paths.worktree, env: buildEnv }) : [];
  if (runtimeShaders) log(`warm-main: this Mac has no Metal compiler, so the snapshots build GPUI's shaders at run time (${shaderFlags.join(" ") || "no runtime_shaders feature"})`);
  for (const profile of fresh) {
    if (!available(profile, { cwd: paths.worktree, env: buildEnv })) {
      log(`warm-main: skipping ${profile}: its toolchain isn't installed`);
      continue;
    }
    const short = lowDisk(profile);
    if (short) return { sha, built: done, upToDate: false, lowDisk: short };
    const final = path.join(paths.root, profile);
    const staging = path.join(paths.root, `.${profile}.building-${process.pid}`);
    const appOut = path.join(paths.root, `.app-${process.pid}`);
    const appStaging = app && profile === "release" ? `${paths.app}.partial-${process.pid}` : null;
    const temporaries = [staging, appOut, appStaging].filter(Boolean);
    for (const dir of temporaries) claimTemporary(dir);
    const startedMs = now();
    const changed = [];
    let publishing = false;
    try {
      createTemporary(staging);
      if (lstatOrNull(final)) cloneInto(staging, final, clone);
      createTemporary(appOut);
      fs.rmSync(path.join(staging, META), { force: true });
      for (const command of commandsFor(profile, { appOut, runtimeShaders, shaderFlags })) {
        log(`warm-main: ${profile}: ${command.join(" ")}`);
        try {
          run(command, { cwd: paths.worktree, env: { ...buildEnv, CARGO_TARGET_DIR: staging }, guard: { volume: paths.root, floorBytes: floor * GIB, cleanup: [staging, appOut] } });
        } catch (error) {
          const free = floor > 0 ? freeBytes(paths.root) : Infinity;
          if (!(error instanceof LowDiskError) && free >= floor * GIB) throw error;
          log(`warm-main: stopped building ${profile}: ${formatGiB(free)} GiB free on the volume of ${paths.root}, and a build must leave ${floor} GiB; removed its staging folder and kept the current snapshot (ARDIA_WARM_FLOOR_GB or --floor-gb moves the floor, 0 turns it off)`);
          return { sha, built: done, upToDate: false, lowDisk: { profile, freeBytes: free, floorGiB: floor, duringBuild: true } };
        }
      }
      const pruned = prune(staging);
      if (pruned.files) log(`warm-main: ${profile}: ${describePrune(pruned, "the snapshot")}`);
      const builtAtMs = now();
      writeMetaFiles(
        staging,
        { version: META_VERSION, profile, sha, runtimeShaders, startedAtMs: startedMs, builtAtMs },
        recordSources(paths.worktree),
        relocatedBuilds({ target: staging, worktree: paths.worktree }),
      );
      publishing = true;
      swapInto(staging, final, { rename, record: true, swapped: () => changed.push(`the ${profile} snapshot is now ${sha.slice(0, 12)}`) });
      if (app && profile === "release") {
        const built = path.join(appOut, "Ardia.app");
        if (!lstatOrNull(built)) throw new Error(`the release build left no ${built}`);
        fs.mkdirSync(path.dirname(paths.app), { recursive: true });
        createTemporary(appStaging, () => moveTree(built, appStaging, { rename }));
        fs.rmSync(paths.appSha, { force: true });
        changed.push(`${paths.app} has no stamp`);
        swapInto(appStaging, paths.app, { swapped: () => changed.push(`${paths.app} is the new app`) });
        fs.writeFileSync(paths.appSha, `${sha}\n`);
      }
      done.push(profile);
      log(`warm-main: ${profile} snapshot now matches ${sha.slice(0, 12)} (${Math.round((now() - startedMs) / 1000)} s)`);
    } catch (error) {
      if (!publishing) throw error;
      throw new Error(`couldn't publish ${profile}: ${error.message}; ${changed.length ? `already changed: ${changed.join(", ")}` : "nothing published changed"}`, { cause: error });
    } finally {
      for (const dir of temporaries) dropTemporary(dir);
    }
  }
  return { sha, built: done, upToDate: false };
}

export function statusReport({ env = process.env, home = os.homedir(), sha = null } = {}) {
  const paths = warmPaths(env, home);
  const profiles = PROFILES.map((profile) => {
    const meta = readMeta(path.join(paths.root, profile));
    return { profile, path: path.join(paths.root, profile), sha: meta?.sha ?? null, builtAtMs: meta?.builtAtMs ?? null, current: Boolean(meta && sha && meta.sha === sha) };
  });
  return { root: paths.root, worktree: paths.worktree, originMain: sha, profiles, app: appStatus({ env, home, sha }) };
}

export function formatStatus(report) {
  const lines = [`warm-main snapshots in ${report.root} (origin/main ${report.originMain?.slice(0, 12) ?? "unknown"})`];
  for (const row of report.profiles) {
    const state = row.sha ? `${row.sha.slice(0, 12)}${row.current ? " current" : " behind"}` : "none";
    lines.push(`  ${row.profile.padEnd(8)} ${state}`);
  }
  const app = report.app;
  lines.push(`  main.app ${app.present ? `${app.sha?.slice(0, 12) ?? "unstamped"}${app.matches ? " current" : " behind"}` : "none"} (${app.path})`);
  return lines.join("\n");
}

export function launchdScript(script = WARM_MAIN_SCRIPT) {
  const repo = mainCheckoutOf(path.dirname(script));
  const own = repo ? path.join(repo, "scripts", "agent", "warm-main") : null;
  const chosen = own && lstatOrNull(own) ? own : script;
  return { script: chosen, workingDirectory: repo ?? path.dirname(chosen) };
}

export function launchdPlist({ script = WARM_MAIN_SCRIPT, workingDirectory = path.dirname(script), node = process.execPath, interval = DEFAULT_INTERVAL_SECONDS, log, profiles = ["test"], app = true, path: searchPath, environment = {} }) {
  const escape = (text) => String(text).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const args = [node, script, "--sync", "--profiles", profiles.join(","), ...(app ? ["--app"] : []), "--latest"];
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">',
    '<plist version="1.0">',
    "<dict>",
    `  <key>Label</key><string>${LAUNCHD_LABEL}</string>`,
    "  <key>ProgramArguments</key>",
    "  <array>",
    ...args.map((arg) => `    <string>${escape(arg)}</string>`),
    "  </array>",
    `  <key>WorkingDirectory</key><string>${escape(workingDirectory)}</string>`,
    `  <key>StartInterval</key><integer>${interval}</integer>`,
    "  <key>RunAtLoad</key><true/>",
    "  <key>LowPriorityIO</key><true/>",
    "  <key>ProcessType</key><string>Background</string>",
    "  <key>EnvironmentVariables</key>",
    "  <dict>",
    `    <key>PATH</key><string>${escape(searchPath)}</string>`,
    ...Object.entries(environment).map(([key, value]) => `    <key>${escape(key)}</key><string>${escape(value)}</string>`),
    "  </dict>",
    `  <key>StandardOutPath</key><string>${escape(log)}</string>`,
    `  <key>StandardErrorPath</key><string>${escape(log)}</string>`,
    "</dict>",
    "</plist>",
    "",
  ].join("\n");
}

export function installLaunchd({
  env = process.env,
  home = os.homedir(),
  interval = DEFAULT_INTERVAL_SECONDS,
  profiles = ["test"],
  app = true,
  uninstall = false,
  dryRun = false,
  agentsDir = path.join(home, "Library", "LaunchAgents"),
  script = WARM_MAIN_SCRIPT,
  launchctl = (args) => spawnSync("launchctl", args, { encoding: "utf8" }),
  uid = process.getuid?.() ?? 0,
  log = console.log,
}) {
  const paths = warmPaths(env, home);
  const plistPath = path.join(agentsDir, `${LAUNCHD_LABEL}.plist`);
  const domain = `gui/${uid}`;
  if (uninstall) {
    if (dryRun) return { plistPath, removed: false, dryRun: true };
    launchctl(["bootout", `${domain}/${LAUNCHD_LABEL}`]);
    fs.rmSync(plistPath, { force: true });
    log(`warm-main: removed ${plistPath}`);
    return { plistPath, removed: true };
  }
  const searchPath = [...new Set([...cargoDirs({ ...env, HOME: env.HOME ?? home }), path.join(home, ".cargo", "bin"), ...SYSTEM_PATH])].join(":");
  const environment = { ARDIA_WARM_ROOT: paths.root, ARDIA_WARM_MAIN_APP: paths.app, ARDIA_WARM_WORKTREE: paths.worktree, ...(env.ARDIA_BUILD_FOLDER_IDLE_HOURS && { ARDIA_BUILD_FOLDER_IDLE_HOURS: String(idleHoursFrom(env)) }) };
  const plist = launchdPlist({ ...launchdScript(script), interval, log: paths.log, profiles, app, path: searchPath, environment });
  if (dryRun) return { plistPath, plist, dryRun: true };
  fs.mkdirSync(agentsDir, { recursive: true });
  fs.mkdirSync(path.dirname(paths.log), { recursive: true });
  fs.writeFileSync(plistPath, plist);
  launchctl(["bootout", `${domain}/${LAUNCHD_LABEL}`]);
  const loaded = launchctl(["bootstrap", domain, plistPath]);
  if (loaded.status !== 0) throw new Error(`launchctl bootstrap failed: ${(loaded.stderr || "").trim()}`);
  log(`warm-main: installed ${plistPath}; it syncs every ${interval} s and logs to ${paths.log}`);
  return { plistPath, plist, installed: true };
}

export function parseArgs(argv) {
  const options = { command: null, profile: "test", profiles: ["test"], app: false, json: false, quiet: false, align: true, dryRun: false, interval: DEFAULT_INTERVAL_SECONDS, fetch: true, latest: false, minFreeGiB: null, floorGiB: null };
  const setCommand = (command) => {
    if (options.command && options.command !== command) throw new UsageError(`--${options.command} and --${command} don't go together`);
    options.command = command;
  };
  for (let i = 0; i < argv.length; i++) {
    const flag = argv[i];
    const value = () => {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith("--")) throw new UsageError(`${flag} needs a value`);
      i++;
      return next;
    };
    if (flag === "-h" || flag === "--help") setCommand("help");
    else if (flag === "--sync") setCommand("sync");
    else if (flag === "--status") setCommand("status");
    else if (flag === "--app-path") setCommand("app-path");
    else if (flag === "--install-launchd") setCommand("install-launchd");
    else if (flag === "--uninstall-launchd") setCommand("uninstall-launchd");
    else if (flag === "--seed") {
      setCommand("seed");
      options.dest = value();
    } else if (flag === "--profile") options.profile = value();
    else if (flag === "--profiles") options.profiles = value().split(",").filter(Boolean);
    else if (flag === "--worktree") options.worktree = value();
    else if (flag === "--sha") options.sha = value();
    else if (flag === "--interval") options.interval = Number(value());
    else if (flag === "--min-free-gb") options.minFreeGiB = parseMinFreeGiB(value(), "--min-free-gb");
    else if (flag === "--floor-gb") options.floorGiB = parseMinFreeGiB(value(), "--floor-gb");
    else if (flag === "--app") options.app = true;
    else if (flag === "--no-fetch") options.fetch = false;
    else if (flag === "--latest") options.latest = true;
    else if (flag === "--no-align") options.align = false;
    else if (flag === "--json") options.json = true;
    else if (flag === "--quiet") options.quiet = true;
    else if (flag === "--dry-run") options.dryRun = true;
    else throw new UsageError(`unknown argument ${flag}`);
  }
  if (options.latest && (options.command !== "sync" || !options.fetch)) throw new UsageError("--latest goes with --sync, and not with --no-fetch");
  if (!options.command) throw new UsageError("pick one of --seed, --sync, --status, --app-path, --install-launchd, --uninstall-launchd");
  for (const profile of [options.profile, ...options.profiles]) {
    if (!PROFILES.includes(profile)) throw new UsageError(`unknown profile ${profile}; use ${PROFILES.join(", ")}`);
  }
  if (!Number.isInteger(options.interval) || options.interval < 60) throw new UsageError("--interval takes whole seconds, at least 60");
  return options;
}
