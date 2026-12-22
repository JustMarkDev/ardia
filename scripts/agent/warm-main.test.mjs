import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import { homedir, tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { withKernelLock } from "../lib/worktree-deps.mjs";
import {
  LAUNCHD_LABEL,
  META,
  RELOCATED,
  RELOCATED_UNITS,
  SOURCES,
  UsageError,
  DEFAULT_FLOOR_GIB,
  DEFAULT_MIN_FREE_GIB,
  appStatus,
  cargoDirs,
  defaultRun,
  floorGiBFrom,
  freeBytesOn,
  minFreeGiBFrom,
  installLaunchd,
  parseArgs,
  prepareWorktree,
  profileCommands,
  cloneTree,
  moveTree,
  readMeta,
  reapOrphans,
  recordTemporary,
  runtimeShadersNeeded,
  seedTarget,
  syncWarm,
  warmPaths,
  withCargoPath,
} from "./warm-main-lib.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const cli = path.join(here, "warm-main");
const locked = path.join(here, "locked");
const seedHelper = path.join(here, "..", "lib", "warm-seed.sh");
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "warm-main-")));
process.env.CARGO_HOME ??= path.join(homedir(), ".cargo");
process.env.RUSTUP_HOME ??= path.join(homedir(), ".rustup");
process.env.HOME = path.join(root, "home");
test.after(() => fs.rmSync(root, { recursive: true, force: true }));

const onMac = process.platform === "darwin";
const hasCargo = spawnSync("cargo", ["--version"], { stdio: "ignore" }).status === 0;
const hasClippy = hasCargo && spawnSync("cargo", ["clippy", "--version"], { stdio: "ignore" }).status === 0;
const canLock = process.platform !== "win32" && spawnSync("bash", ["-c", "command -v lockf || command -v flock"]).status === 0;
const SHA = "c".repeat(40);
let serial = 0;
const fresh = (name) => path.join(root, `${name}-${serial++}`);
const quiet = () => {};

const write = (file, text = "") => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
};

function makeSnapshot(warmRoot, profile = "test", meta = {}) {
  const dir = path.join(warmRoot, profile);
  write(path.join(dir, "CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55\n");
  write(path.join(dir, "debug", "deps", "libgpui.rlib"), "x".repeat(4096));
  write(path.join(dir, "debug", ".fingerprint", "gpui-1", "lib-gpui"), "fp");
  write(path.join(dir, SOURCES), "{}\n");
  write(path.join(dir, RELOCATED), "[]\n");
  write(path.join(dir, META), JSON.stringify({ version: 1, profile, sha: SHA, startedAtMs: 1, builtAtMs: 2, ...meta }));
  return dir;
}

function envFor(base) {
  return {
    ...process.env,
    HOME: base,
    ARDIA_WARM_ROOT: path.join(base, "warm"),
    ARDIA_WARM_MAIN_APP: path.join(base, "warm-app", "main.app"),
    ARDIA_WARM_WORKTREE: path.join(base, "warm-worktree"),
    GPUI_CHECKS_RUNTIME_SHADERS: "0",
    ARDIA_WARM_MIN_FREE_GB: "0",
    ARDIA_WARM_FLOOR_GB: "0",
  };
}

function fakeTool(dir, name, body) {
  write(path.join(dir, name), `#!/bin/bash\n${body}\n`);
  fs.chmodSync(path.join(dir, name), 0o755);
  return dir;
}

const listing = (dir) =>
  fs
    .readdirSync(dir, { recursive: true })
    .map(String)
    .sort();

const leftovers = (dir) => fs.readdirSync(dir).filter((name) => name.includes(".warm-seed-"));

test("--seed clones the snapshot into an empty target atomically, stamps when, and leaves no staging behind", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("seed");
  const env = envFor(base);
  const snapshot = makeSnapshot(env.ARDIA_WARM_ROOT);
  const dest = path.join(base, "wt", "target", "agent-a");
  fs.mkdirSync(dest, { recursive: true });
  const before = Date.now();
  const result = seedTarget({ dest, env, home: base });
  assert.equal(result.seeded, true, result.reason);
  assert.equal(result.sha, SHA);
  assert.ok(result.ms < 5000, `seeding took ${result.ms} ms`);
  assert.ok(["clonefile", "cp -c"].includes(result.via), result.via);
  assert.deepEqual(listing(dest), listing(snapshot));
  assert.equal(fs.readFileSync(path.join(dest, "debug", "deps", "libgpui.rlib"), "utf8"), "x".repeat(4096));
  const meta = readMeta(dest);
  assert.equal(meta.seededFrom, snapshot);
  assert.ok(meta.seededAtMs >= before);
  assert.equal(readMeta(snapshot).seededAtMs, undefined, "the snapshot itself is never written");
  assert.deepEqual(leftovers(path.dirname(dest)), []);
  assert.equal(result.alignment.aligned, false);
});

test("cloneTree clones a whole folder with clonefile(2), keeps mtimes, and falls back to cp -c without python3", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("clone");
  const source = path.join(base, "src");
  write(path.join(source, "debug", "deps", "liba.rlib"), "a");
  write(path.join(source, "debug", ".fingerprint", "a-1", "lib-a"), "fp");
  fs.utimesSync(path.join(source, "debug", "deps", "liba.rlib"), 1_000_000, 1_000_000);
  for (const [name, options] of [["kernel", {}], ["fallback", { python: null }]]) {
    const destination = path.join(base, name);
    const result = cloneTree(source, destination, options);
    assert.equal(result.ok, true, result.reason);
    if (name === "fallback") assert.equal(result.via, "cp -c");
    assert.deepEqual(listing(destination), listing(source));
    assert.equal(fs.statSync(path.join(destination, "debug", "deps", "liba.rlib")).mtimeMs, 1_000_000_000);
  }
  const refused = cloneTree(path.join(base, "missing"), path.join(base, "nowhere"));
  assert.equal(refused.ok, false);
  assert.equal(fs.existsSync(path.join(base, "nowhere")), false);
});

test("--seed is a no-op when the target already holds files, no snapshot exists, off macOS, or across volumes", () => {
  const base = fresh("noop");
  const env = envFor(base);
  const dest = path.join(base, "wt", "target");
  const none = seedTarget({ dest, env, home: base, platform: "darwin" });
  assert.equal(none.seeded, false);
  assert.match(none.reason, /no warm test snapshot/);
  assert.equal(fs.existsSync(dest), false);

  makeSnapshot(env.ARDIA_WARM_ROOT);
  const linux = seedTarget({ dest, env, home: base, platform: "linux" });
  assert.equal(linux.seeded, false);
  assert.match(linux.reason, /need macOS/);

  let devices = 0;
  const otherVolume = seedTarget({ dest, env, home: base, platform: "darwin", device: () => ++devices });
  assert.equal(otherVolume.seeded, false);
  assert.match(otherVolume.reason, /another volume/);

  write(path.join(dest, "debug", "own-build"), "mine");
  let cloned = false;
  const busy = seedTarget({ dest, env, home: base, platform: "darwin", clone: () => (cloned = true) && { ok: true } });
  assert.equal(busy.seeded, false);
  assert.match(busy.reason, /already holds files/);
  assert.equal(cloned, false);
  assert.equal(fs.readFileSync(path.join(dest, "debug", "own-build"), "utf8"), "mine");

  const inside = seedTarget({ dest: path.join(env.ARDIA_WARM_ROOT, "test", "nested"), env, home: base, platform: "darwin" });
  assert.equal(inside.seeded, false);
  assert.match(inside.reason, /overlaps the warm snapshots/);
});

test("a failed or interrupted clone never leaves a partial target behind", () => {
  const base = fresh("partial");
  const env = envFor(base);
  makeSnapshot(env.ARDIA_WARM_ROOT);
  const dest = path.join(base, "wt", "target");
  const result = seedTarget({
    dest,
    env,
    home: base,
    platform: "darwin",
    clone: (_source, staging) => {
      write(path.join(staging, "debug", "half"), "half");
      return { ok: false, reason: "clonefile failed: Operation not supported" };
    },
  });
  assert.equal(result.seeded, false);
  assert.match(result.reason, /cp -c failed: clonefile failed/);
  assert.equal(fs.existsSync(dest), false);
  assert.deepEqual(leftovers(path.dirname(dest)), []);
});

test("a target another process fills while the clone runs keeps that process's files", () => {
  const base = fresh("race");
  const env = envFor(base);
  makeSnapshot(env.ARDIA_WARM_ROOT);
  const dest = path.join(base, "wt", "target");
  const result = seedTarget({
    dest,
    env,
    home: base,
    platform: "darwin",
    clone: (_source, staging) => {
      write(path.join(dest, "debug", "theirs"), "theirs");
      write(path.join(staging, "debug", "ours"), "ours");
      fs.copyFileSync(path.join(_source, META), path.join(staging, META));
      return { ok: true };
    },
  });
  assert.equal(result.seeded, false);
  assert.match(result.reason, /filled up while seeding/);
  assert.deepEqual(listing(dest), ["debug", "debug/theirs"]);
  assert.deepEqual(leftovers(path.dirname(dest)), []);
});

function git(cwd, ...args) {
  const result = spawnSync("git", ["-C", cwd, "-c", "user.email=warm@example.com", "-c", "user.name=warm", "-c", "core.hooksPath=/dev/null", ...args], { encoding: "utf8" });
  assert.equal(result.status, 0, `git ${args.join(" ")}: ${result.stderr}`);
  return result.stdout.trim();
}

const APP_MAIN = (answer) => `fn main() {\n    println!("{} {} {}", ${answer}, paths::manifest_dir(), stamp::DIR);\n}\n`;

function makeCargoRepo(base) {
  const seedRepo = path.join(base, "seed-repo");
  write(path.join(seedRepo, "Cargo.toml"), '[workspace]\nresolver = "2"\nmembers = ["crates/app", "crates/core", "crates/paths", "crates/stamp"]\n');
  write(path.join(seedRepo, "crates", "app", "Cargo.toml"), '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\ncore = { path = "../core", package = "core" }\npaths = { path = "../paths" }\nstamp = { path = "../stamp" }\n');
  write(path.join(seedRepo, "crates", "app", "src", "main.rs"), APP_MAIN("core::answer()"));
  write(path.join(seedRepo, "crates", "paths", "Cargo.toml"), '[package]\nname = "paths"\nversion = "0.1.0"\nedition = "2021"\n');
  write(path.join(seedRepo, "crates", "paths", "src", "lib.rs"), 'pub fn manifest_dir() -> &\'static str {\n    env!("CARGO_MANIFEST_DIR")\n}\n');
  write(path.join(seedRepo, "crates", "paths", "tests", "where.rs"), '#[test]\nfn manifest_dir() {\n    println!("test-manifest-dir={}", env!("CARGO_MANIFEST_DIR"));\n}\n');
  write(path.join(seedRepo, "crates", "stamp", "Cargo.toml"), '[package]\nname = "stamp"\nversion = "0.1.0"\nedition = "2021"\n');
  write(path.join(seedRepo, "crates", "stamp", "build.rs"), 'fn main() {\n    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();\n    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("dir.rs");\n    std::fs::write(out, format!("pub const DIR: &str = {:?};\\n", dir)).unwrap();\n    println!("cargo:rerun-if-changed=build.rs");\n}\n');
  write(path.join(seedRepo, "crates", "core", "build.rs"), 'fn main() {\n    println!("cargo:rerun-if-changed=assets");\n}\n');
  for (const name of ["one", "two"]) write(path.join(seedRepo, "crates", "core", "assets", "nested", name), name);
  write(path.join(seedRepo, "crates", "stamp", "src", "lib.rs"), 'include!(concat!(env!("OUT_DIR"), "/dir.rs"));\n');
  write(path.join(seedRepo, "crates", "core", "Cargo.toml"), '[package]\nname = "core"\nversion = "0.1.0"\nedition = "2021"\n');
  write(path.join(seedRepo, "crates", "core", "src", "lib.rs"), "pub fn answer() -> u32 {\n    1\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn manifest_dir() {\n        println!(\"core-manifest-dir={}\", env!(\"CARGO_MANIFEST_DIR\"));\n    }\n}\n");
  write(path.join(seedRepo, "clippy.toml"), "too-many-lines-threshold = 200\n");
  write(path.join(seedRepo, ".gitignore"), "target/\n");
  git(base, "init", "-q", "-b", "main", seedRepo);
  git(seedRepo, "add", "-A");
  git(seedRepo, "commit", "-qm", "seed");
  const origin = path.join(base, "origin.git");
  git(base, "clone", "-q", "--bare", seedRepo, origin);
  const main = path.join(base, "main");
  git(base, "clone", "-q", origin, main);
  return { origin, main };
}

function cargo(cwd, target, args) {
  const result = spawnSync("cargo", args, { cwd, encoding: "utf8", env: { ...process.env, CARGO_TARGET_DIR: target, RUSTC_WRAPPER: "", CARGO_TERM_COLOR: "never" } });
  assert.equal(result.status, 0, result.stderr);
  return result;
}

const cargoBuild = (cwd, target) => cargo(cwd, target, ["build", "-v", "--offline"]).stderr;

const status = (log, name) => (new RegExp(`Fresh ${name} v`).test(log) ? "fresh" : new RegExp(`Compiling ${name} v`).test(log) ? "compiled" : "absent");

test("sync builds a snapshot from origin/main, and a seeded worktree rebuilds only the crates it changed", { skip: (!onMac && "APFS clones need macOS") || (!hasCargo && "needs cargo") }, () => {
  const base = fresh("cargo");
  const env = { ...envFor(base), ARDIA_WARM_SEED: "0" };
  const { main } = makeCargoRepo(base);
  const commands = [];
  const sync = () =>
    syncWarm({
      repo: main,
      profiles: ["test"],
      env,
      home: base,
      commandsFor: () => [["cargo", "build", "--offline"], ["cargo", "test", "--no-run", "--offline"], ...(hasClippy ? [["cargo", "clippy", "--offline", "--all-targets"]] : [])],
      run: (command, { cwd, env: runEnv }) => {
        commands.push(command.join(" "));
        const result = spawnSync(command[0], command.slice(1), { cwd, env: runEnv, encoding: "utf8" });
        assert.equal(result.status, 0, `${command.join(" ")}: ${result.stderr}`);
      },
      log: quiet,
    });
  const first = sync();
  const sha = git(main, "rev-parse", "origin/main");
  assert.equal(first.sha, sha);
  assert.deepEqual(first.built, ["test"]);
  const snapshot = path.join(env.ARDIA_WARM_ROOT, "test");
  assert.equal(readMeta(snapshot).sha, sha);
  assert.ok(JSON.parse(fs.readFileSync(path.join(snapshot, SOURCES), "utf8"))["crates/core/src/lib.rs"]);
  assert.deepEqual(
    JSON.parse(fs.readFileSync(path.join(snapshot, RELOCATED), "utf8")),
    ["crates/core/src/lib.rs", "crates/paths/src/lib.rs", "crates/paths/tests/where.rs", "crates/stamp/build.rs"],
    "only sources whose build embeds the warm worktree's path are marked, never app, which clippy.toml alone names",
  );
  assert.equal(fs.readdirSync(env.ARDIA_WARM_ROOT).filter((name) => name.startsWith(".")).length, 0, "no staging or old snapshot is left");

  commands.length = 0;
  const second = sync();
  assert.equal(second.upToDate, true);
  assert.deepEqual(commands, ["git -C " + main + " fetch --quiet origin main"], "an unchanged origin/main builds nothing");

  const aligned = path.join(base, "wt-aligned");
  git(main, "worktree", "add", "-q", "-b", "feature", aligned, "origin/main");
  write(path.join(aligned, "crates", "app", "src", "main.rs"), APP_MAIN("core::answer() + 41"));
  fs.utimesSync(path.join(aligned, "crates", "app", "src", "main.rs"), 1_000_000, 1_000_000);
  const seeded = seedTarget({ dest: path.join(aligned, "target"), worktree: aligned, env, home: base });
  assert.equal(seeded.seeded, true, seeded.reason);
  assert.equal(seeded.alignment.aligned, true, seeded.alignment.reason);
  assert.ok(seeded.alignment.backdated >= 5);
  assert.equal(seeded.alignment.relocated, 0, "every unit that embeds the path is found, so no shared source is touched");
  assert.ok(seeded.rebuilt >= 4, `${seeded.rebuilt} units`);
  assert.equal(seeded.alignment.touched, 1, "the changed file with an old mtime is touched so cargo sees it");
  const log = cargoBuild(aligned, path.join(aligned, "target"));
  assert.equal(status(log, "core"), "fresh", "a build script that watches an unchanged folder doesn't rerun");
  assert.equal(status(log, "app"), "compiled", log);
  assert.equal(status(log, "paths"), "compiled", log);
  assert.equal(status(log, "stamp"), "compiled", log);
  const real = fs.realpathSync(aligned);
  const ran = spawnSync(path.join(aligned, "target", "debug", "app"), { encoding: "utf8" });
  assert.equal(ran.stdout.trim(), `42 ${real}/crates/paths ${real}/crates/stamp`, "seeded crates see this worktree's CARGO_MANIFEST_DIR, not the warm worktree's");
  const tested = cargo(aligned, path.join(aligned, "target"), ["test", "--offline", "-p", "paths", "--test", "where", "--", "--nocapture"]);
  const unitTest = cargo(aligned, path.join(aligned, "target"), ["test", "-v", "--offline", "-p", "core", "--", "--nocapture"]);
  assert.match(unitTest.stdout, new RegExp(`core-manifest-dir=${real.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}/crates/core\n`), "a unit test that embeds the path is rebuilt even though its library stays fresh");
  assert.match(tested.stdout, new RegExp(`test-manifest-dir=${real.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}/crates/paths\n`));
  assert.doesNotMatch(tested.stdout + ran.stdout, /warm-worktree/);

  const removed = path.join(base, "wt-removed");
  git(main, "worktree", "add", "-q", "-b", "removed", removed, "origin/main");
  fs.rmSync(path.join(removed, "crates", "core", "assets", "nested", "two"));
  assert.equal(seedTarget({ dest: path.join(removed, "target"), worktree: removed, env, home: base }).seeded, true);
  assert.equal(status(cargoBuild(removed, path.join(removed, "target")), "core"), "compiled", "a file removed from a watched folder still reruns its build script");

  const unaligned = path.join(base, "wt-unaligned");
  git(main, "worktree", "add", "-q", "-b", "control", unaligned, "origin/main");
  const control = seedTarget({ dest: path.join(unaligned, "target"), worktree: unaligned, align: false, env, home: base });
  assert.equal(control.seeded, true, control.reason);
  assert.equal(status(cargoBuild(unaligned, path.join(unaligned, "target")), "core"), "compiled", "without alignment a fresh checkout's mtimes rebuild every workspace crate");
});

test("alignment stays off while another cargo build lives under the worktree's target, but not for an untouched seed", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("other");
  const env = envFor(base);
  makeSnapshot(env.ARDIA_WARM_ROOT);
  const worktree = path.join(base, "wt");
  write(path.join(worktree, "Cargo.toml"), "[workspace]\n");
  git(base, "init", "-q", worktree);
  git(worktree, "add", "-A");
  git(worktree, "commit", "-qm", "x");

  const first = seedTarget({ dest: path.join(worktree, "target", "one"), worktree, env, home: base });
  assert.equal(first.seeded, true, first.reason);
  assert.match(first.alignment.reason, /isn't in this repository/);

  const untouched = seedTarget({ dest: path.join(worktree, "target", "two"), worktree, env, home: base });
  assert.doesNotMatch(untouched.alignment.reason, /other cargo builds/, "an untouched seed is not another build");

  write(path.join(worktree, "target", "one", "debug", ".fingerprint", "app-2", "bin-app"), "rebuilt");
  const blocked = seedTarget({ dest: path.join(worktree, "target", "three"), worktree, env, home: base });
  assert.equal(blocked.seeded, true);
  assert.match(blocked.alignment.reason, /other cargo builds live in .*target\/one/);

  write(path.join(worktree, "target", "own", "CACHEDIR.TAG"), "x");
  const own = seedTarget({ dest: path.join(worktree, "target", "four"), worktree, env, home: base });
  assert.match(own.alignment.reason, /target\/own/);
});

test("main.app reuse needs a stamp that matches the wanted SHA", () => {
  const base = fresh("app");
  const env = envFor(base);
  const app = env.ARDIA_WARM_MAIN_APP;
  assert.equal(appStatus({ env, home: base, sha: SHA }).matches, false);
  write(path.join(app, "Contents", "Info.plist"), "<plist/>");
  assert.equal(appStatus({ env, home: base, sha: SHA }).matches, false, "an unstamped app is never reused");
  write(`${app}.sha`, `${SHA}\n`);
  assert.deepEqual(appStatus({ env, home: base, sha: SHA }), { path: app, present: true, sha: SHA, wanted: SHA, matches: true });
  assert.equal(appStatus({ env, home: base, sha: "d".repeat(40) }).matches, false);

  const hit = spawnSync(process.execPath, [cli, "--app-path", "--sha", SHA], { env, encoding: "utf8" });
  assert.equal(hit.status, 0, hit.stderr);
  assert.equal(hit.stdout.trim(), app);
  const miss = spawnSync(process.execPath, [cli, "--app-path", "--sha", "d".repeat(40)], { env, encoding: "utf8" });
  assert.equal(miss.status, 1);
  assert.match(miss.stderr, /is stamped c{40}, not d{40}/);
});

test("sync with --app stamps main.app only after the release build lands it", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("sync-app");
  const env = { ...envFor(base), ARDIA_WARM_SEED: "0" };
  const { main } = makeCargoRepo(base);
  const sha = git(main, "rev-parse", "origin/main");
  const result = syncWarm({
    repo: main,
    profiles: ["test"],
    app: true,
    env,
    home: base,
    commandsFor: (profile, { appOut }) => (profile === "release" ? [["make-app", appOut]] : [["noop"]]),
    run: (command, options) => {
      if (command[0] === "make-app") write(path.join(command[1], "Ardia.app", "Contents", "Info.plist"), "<plist/>");
      else if (command[0] === "git") assert.equal(spawnSync(command[0], command.slice(1), { cwd: options.cwd, encoding: "utf8" }).status, 0);
    },
    log: quiet,
  });
  assert.deepEqual(result.built, ["test", "release"]);
  assert.deepEqual(appStatus({ env, home: base, sha }), { path: env.ARDIA_WARM_MAIN_APP, present: true, sha, wanted: sha, matches: true });

  const failing = { ...envFor(fresh("sync-fail")), ARDIA_WARM_SEED: "0" };
  assert.throws(() =>
    syncWarm({
      repo: main,
      profiles: [],
      app: true,
      fetch: false,
      env: failing,
      home: base,
      commandsFor: () => [["boom"]],
      run: (command, options) => {
        if (command[0] === "boom") throw new Error("release build failed");
        assert.equal(spawnSync(command[0], command.slice(1), { cwd: options.cwd, encoding: "utf8" }).status, 0);
      },
      log: quiet,
    }),
  /release build failed/);
  assert.equal(readMeta(path.join(failing.ARDIA_WARM_ROOT, "release")), null, "a failed build publishes no snapshot");
  assert.equal(fs.existsSync(`${failing.ARDIA_WARM_MAIN_APP}.sha`), false, "and stamps no app");
});

test("the LaunchAgent is opt-in, runs --sync --app on an interval, and uninstalls cleanly", () => {
  const base = fresh("launchd");
  const env = envFor(base);
  const agentsDir = path.join(base, "LaunchAgents");
  const calls = [];
  const launchctl = (args) => {
    calls.push(args.join(" "));
    return { status: 0, stderr: "" };
  };
  const dry = installLaunchd({ env, home: base, agentsDir, launchctl, dryRun: true, interval: 900, log: quiet });
  assert.equal(fs.existsSync(agentsDir), false);
  assert.deepEqual(calls, []);
  assert.match(dry.plist, new RegExp(`<string>${LAUNCHD_LABEL}</string>`));
  assert.match(dry.plist, /<string>--sync<\/string>\s*<string>--profiles<\/string>\s*<string>test<\/string>\s*<string>--app<\/string>\s*<string>--latest<\/string>/);
  assert.match(dry.plist, /<key>StartInterval<\/key><integer>900<\/integer>/);

  assert.match(dry.plist, /<key>WorkingDirectory<\/key><string>[^<]+<\/string>/);
  const fixture = fresh("launchd-repo");
  const mainRepo = path.join(fixture, "main");
  write(path.join(mainRepo, "scripts", "agent", "warm-main"), "");
  git(fixture, "init", "-q", mainRepo);
  git(mainRepo, "add", "-A");
  git(mainRepo, "commit", "-qm", "x");
  const linked = path.join(fixture, "linked");
  git(mainRepo, "worktree", "add", "-q", "--detach", linked);
  const fromWorktree = installLaunchd({ env, home: base, agentsDir, launchctl, dryRun: true, script: path.join(linked, "scripts", "agent", "warm-main"), log: quiet });
  const realMain = fs.realpathSync(mainRepo);
  assert.ok(fromWorktree.plist.includes(`<key>WorkingDirectory</key><string>${realMain}</string>`), "launchd runs in the main checkout");
  assert.ok(fromWorktree.plist.includes(`<string>${realMain}/scripts/agent/warm-main</string>`), "and runs its warm-main, which outlives any worktree");
  const loose = path.join(fixture, "loose", "warm-main");
  write(loose, "");
  const outsideGit = installLaunchd({ env, home: base, agentsDir, launchctl, dryRun: true, script: loose, log: quiet });
  assert.ok(outsideGit.plist.includes(`<key>WorkingDirectory</key><string>${path.dirname(loose)}</string>`));

  const installed = installLaunchd({ env, home: base, agentsDir, launchctl, uid: 501, log: quiet });
  assert.equal(fs.readFileSync(installed.plistPath, "utf8"), installed.plist);
  assert.deepEqual(calls, [`bootout gui/501/${LAUNCHD_LABEL}`, `bootstrap gui/501 ${installed.plistPath}`]);

  installLaunchd({ env, home: base, agentsDir, launchctl, uid: 501, uninstall: true, log: quiet });
  assert.equal(fs.existsSync(installed.plistPath), false);
  assert.equal(calls.at(-1), `bootout gui/501/${LAUNCHD_LABEL}`);
});

test("arguments: one command at a time, known profiles, sane intervals; --help and a no-op --seed exit 0", () => {
  assert.throws(() => parseArgs([]), UsageError);
  assert.throws(() => parseArgs(["--sync", "--status"]), /don't go together/);
  assert.throws(() => parseArgs(["--seed", "x", "--profile", "bench"]), /unknown profile bench/);
  assert.throws(() => parseArgs(["--sync", "--profiles", "test,nightly"]), /unknown profile nightly/);
  assert.throws(() => parseArgs(["--install-launchd", "--interval", "5"]), /at least 60/);
  assert.throws(() => parseArgs(["--seed"]), /needs a value/);
  assert.deepEqual(parseArgs(["--sync", "--profiles", "test,release", "--app"]).profiles, ["test", "release"]);
  assert.equal(profileCommands("release", { appOut: "/x" }).at(-1).join(" "), "scripts/build-gpui-macos.sh --release --out /x");
  assert.ok(profileCommands("test").every((command) => command.slice(0, 2).join(" ") === "scripts/agent/locked cargo"));

  const help = spawnSync(process.execPath, [cli, "--help"], { encoding: "utf8" });
  assert.equal(help.status, 0);
  assert.match(help.stdout, /--seed <target-dir>/);

  const base = fresh("cli");
  const dest = path.join(base, "target");
  write(path.join(dest, "keep"), "keep");
  const noop = spawnSync(process.execPath, [cli, "--seed", dest, "--json"], { env: envFor(base), encoding: "utf8" });
  assert.equal(noop.status, 0, noop.stderr);
  assert.equal(JSON.parse(noop.stdout).seeded, false);
  assert.equal(fs.readFileSync(path.join(dest, "keep"), "utf8"), "keep");
  assert.equal(warmPaths({}, "/Users/me").root, "/Users/me/ardia/target/warm-main");
  assert.equal(warmPaths({}, "/Users/me").appSha, "/Users/me/ardia-warm/main.app.sha");
});

function shellRepo(base) {
  const repo = path.join(base, "repo");
  write(path.join(repo, "Cargo.toml"), "[workspace]\n");
  git(base, "init", "-q", repo);
  return repo;
}

function prepare(repo, env, script = 'echo "wrapper=${RUSTC_WRAPPER-unset}"') {
  const result = spawnSync("bash", ["-c", `. "${seedHelper}" && ardia_warm_prepare && ${script}`], { cwd: repo, env, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trim();
}

test("the shell helper seeds an empty target and turns sccache off unless the caller forced RUSTC_WRAPPER", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("shell");
  const env = { ...envFor(base) };
  delete env.RUSTC_WRAPPER;
  delete env.CARGO_TARGET_DIR;
  delete env.ARDIA_WARM_SEED;
  delete env.AC_LOCKED_WRAPPER_AUTO;
  makeSnapshot(env.ARDIA_WARM_ROOT);
  const repo = shellRepo(base);
  assert.equal(prepare(repo, { ...env, ARDIA_WARM_SEED: "0" }), "wrapper=unset");
  assert.equal(fs.existsSync(path.join(repo, "target")), false, "ARDIA_WARM_SEED=0 seeds nothing");
  assert.equal(prepare(repo, env), "wrapper=");
  assert.equal(readMeta(path.join(repo, "target")).sha, SHA);
  assert.equal(prepare(repo, { ...env, RUSTC_WRAPPER: "/opt/sccache" }), "wrapper=/opt/sccache", "a caller's own wrapper wins");
  assert.equal(prepare(repo, { ...env, RUSTC_WRAPPER: "/opt/sccache", AC_LOCKED_WRAPPER_AUTO: "1" }), "wrapper=", "a wrapper locked picked itself is dropped");
  const agent = path.join(repo, "target-agent");
  assert.equal(prepare(repo, { ...env, CARGO_TARGET_DIR: agent }), "wrapper=");
  assert.equal(readMeta(agent).sha, SHA);
  fs.rmSync(path.join(env.ARDIA_WARM_ROOT, "test"), { recursive: true, force: true });
  assert.equal(prepare(repo, { ...env, CARGO_TARGET_DIR: path.join(repo, "cold") }), "wrapper=unset", "a cold target keeps the usual wrapper choice");
});

test("locked cargo seeds a fresh CARGO_TARGET_DIR before the command runs", { skip: (!onMac && "APFS clones need macOS") || (!canLock && "needs lockf or flock") }, () => {
  const base = fresh("locked");
  const env = { ...envFor(base), AC_LOCK_ROOT: path.join(base, "locks"), AC_CARGO_BUILD_SLOTS: "1", AC_CARGO_CHECK_SLOTS: "1", AC_CARGO_CAP_FILE: path.join(base, "no-cap"), AC_OWNER_MAC_MARKER: path.join(base, "no-owner") };
  for (const name of ["RUSTC_WRAPPER", "AC_LOCKED_CARGO_SLOT", "AC_LOCKED_STARTED", "AC_LOCKED_QUIET_BUSY", "AC_LOCKED_WRAPPER_AUTO", "ARDIA_WARM_SEED"]) delete env[name];
  fs.mkdirSync(env.AC_LOCK_ROOT, { recursive: true });
  makeSnapshot(env.ARDIA_WARM_ROOT);
  const repo = shellRepo(base);
  const target = path.join(repo, "target", "agent");
  const run = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", 'echo "wrapper=${RUSTC_WRAPPER-unset}"; ls "$CARGO_TARGET_DIR/debug/deps"'], { cwd: repo, env: { ...env, CARGO_TARGET_DIR: target }, encoding: "utf8", timeout: 30_000 });
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(run.stdout.trim().split("\n"), ["wrapper=", "libgpui.rlib"]);
  assert.equal(readMeta(target).sha, SHA);
});

const originMain = spawnSync("git", ["-C", here, "rev-parse", "--verify", "--quiet", "origin/main^{commit}"], { encoding: "utf8" });

test("--sync run by absolute path from a folder outside Git finds the checkout from the script's own folder", { skip: (originMain.status !== 0 && "needs origin/main") || (!canLock && "needs lockf or flock") }, () => {
  const base = fresh("outside");
  const env = envFor(base);
  const outside = fs.mkdtempSync(path.join(tmpdir(), "warm-outside-"));
  try {
    assert.notEqual(spawnSync("git", ["-C", outside, "rev-parse", "--git-dir"]).status, 0, "the folder is outside any checkout");
    const run = spawnSync(process.execPath, [cli, "--sync", "--no-fetch", "--profiles", "test", "--min-free-gb", "1000000000"], { cwd: outside, env, encoding: "utf8", timeout: 60_000 });
    assert.equal(run.status, 0, run.stderr);
    assert.match(run.stdout, /skipping test: .+ below the 1000000000 GiB headroom/, "it got as far as reading free space, so it found the checkout, and it can never start a build");
  } finally {
    fs.rmSync(outside, { recursive: true, force: true });
  }
});

test("a snapshot swapped for a newer one around the clone is never seeded under the older metadata", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("swap");
  const env = envFor(base);
  const snapshot = makeSnapshot(env.ARDIA_WARM_ROOT);
  const publishB = () => {
    write(path.join(snapshot, META), JSON.stringify({ version: 1, profile: "test", sha: "d".repeat(40), startedAtMs: 3, builtAtMs: 4 }));
    write(path.join(snapshot, "debug", "deps", "libgpui.rlib"), "built from B");
  };
  const during = path.join(base, "during", "target");
  const swappedDuring = seedTarget({ dest: during, env, home: base, clone: (source, staging) => {
    publishB();
    return cloneTree(source, staging);
  } });
  assert.equal(swappedDuring.seeded, false, "B's bytes never land under A's metadata");
  assert.match(swappedDuring.reason, /changed while it was being cloned/);
  assert.equal(fs.existsSync(during), false);
  assert.deepEqual(leftovers(path.dirname(during)), []);

  const after = path.join(base, "after", "target");
  const swappedAfter = seedTarget({ dest: after, env, home: base, clone: (source, staging) => {
    const result = cloneTree(source, staging);
    write(path.join(source, META), JSON.stringify({ version: 1, profile: "test", sha: "e".repeat(40), startedAtMs: 5, builtAtMs: 6 }));
    return result;
  } });
  assert.equal(swappedAfter.seeded, false);
  assert.equal(fs.existsSync(after), false);

  const steady = path.join(base, "steady", "target");
  const seeded = seedTarget({ dest: steady, env, home: base });
  assert.equal(seeded.seeded, true, seeded.reason);
  assert.equal(seeded.sha, "e".repeat(40));
  assert.equal(readMeta(steady).sha, "e".repeat(40), "the seeded metadata is the clone's own");
  assert.equal(fs.readFileSync(path.join(steady, "debug", "deps", "libgpui.rlib"), "utf8"), "built from B");
});

test("sync --app copies main.app when its destination is on another volume, then swaps it in atomically", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("exdev");
  const env = { ...envFor(base), ARDIA_WARM_SEED: "0" };
  const { main } = makeCargoRepo(base);
  const sha = git(main, "rev-parse", "origin/main");
  const crossings = [];
  const result = syncWarm({
    repo: main,
    profiles: [],
    app: true,
    fetch: false,
    env,
    home: base,
    commandsFor: (profile, { appOut }) => (profile === "release" ? [["make-app", appOut]] : [["noop"]]),
    run: (command, options) => {
      if (command[0] === "make-app") write(path.join(command[1], "Ardia.app", "Contents", "Info.plist"), "<plist>release</plist>");
      else if (command[0] === "git") assert.equal(spawnSync(command[0], command.slice(1), { cwd: options.cwd, encoding: "utf8" }).status, 0);
    },
    rename: (source, destination) => {
      if (path.basename(source) === "Ardia.app") {
        crossings.push(source);
        throw Object.assign(new Error("EXDEV: cross-device link not permitted"), { code: "EXDEV" });
      }
      fs.renameSync(source, destination);
    },
    log: quiet,
  });
  assert.deepEqual(result.built, ["release"]);
  assert.equal(crossings.length, 1);
  assert.equal(fs.existsSync(crossings[0]), false, "the build's copy is removed after copying");
  assert.equal(fs.readFileSync(path.join(env.ARDIA_WARM_MAIN_APP, "Contents", "Info.plist"), "utf8"), "<plist>release</plist>");
  assert.equal(appStatus({ env, home: base, sha }).matches, true);
  assert.deepEqual(fs.readdirSync(path.dirname(env.ARDIA_WARM_MAIN_APP)).filter((name) => name.includes(".partial-")), []);

  const other = path.join(base, "other");
  write(path.join(other, "a"), "a");
  assert.throws(() => moveTree(other, path.join(base, "nope"), { rename: () => { throw Object.assign(new Error("denied"), { code: "EACCES" }); } }), /denied/);
  assert.equal(fs.existsSync(other), true, "only a cross-device rename falls back to copying");
});

test("sync refuses an ARDIA_WARM_WORKTREE that is the main checkout or any folder it didn't make, and reuses its own", () => {
  const base = fresh("guard");
  const { main } = makeCargoRepo(base);
  const sha = git(main, "rev-parse", "origin/main");
  const branch = git(main, "rev-parse", "--abbrev-ref", "HEAD");
  write(path.join(main, "crates", "core", "src", "lib.rs"), "pub fn answer() -> u32 {\n    7\n}\n");
  const run = (command, { cwd }) => {
    const result = spawnSync(command[0], command.slice(1), { cwd, encoding: "utf8" });
    assert.equal(result.status, 0, `${command.join(" ")}: ${result.stderr}`);
  };
  const env = { ...envFor(base), ARDIA_WARM_WORKTREE: main, ARDIA_WARM_SEED: "0" };
  assert.throws(
    () => syncWarm({ repo: main, profiles: ["test"], fetch: false, env, home: base, commandsFor: () => [["true"]], run, log: quiet }),
    /isn't a dedicated warm worktree/,
  );
  assert.equal(git(main, "rev-parse", "--abbrev-ref", "HEAD"), branch, "the main checkout stays on its branch");
  assert.match(fs.readFileSync(path.join(main, "crates", "core", "src", "lib.rs"), "utf8"), /7/, "and keeps its edits");

  const stray = path.join(base, "stray");
  write(path.join(stray, "notes.txt"), "mine");
  assert.throws(() => prepareWorktree({ repo: main, worktree: stray, sha, run }), /isn't a dedicated warm worktree/);
  assert.equal(fs.readFileSync(path.join(stray, "notes.txt"), "utf8"), "mine");

  const own = path.join(base, "own-warm");
  prepareWorktree({ repo: main, worktree: own, sha, run });
  write(path.join(own, "crates", "core", "src", "lib.rs"), "scratch");
  prepareWorktree({ repo: main, worktree: own, sha, run });
  assert.match(fs.readFileSync(path.join(own, "crates", "core", "src", "lib.rs"), "utf8"), /1/, "its own warm worktree is reused and reset");
});

test("locked cargo still finds ~/.cargo/bin/cargo when a warm target turns sccache off", { skip: (!onMac && "APFS clones need macOS") || (!canLock && "needs lockf or flock") }, () => {
  const base = fresh("cargo-path");
  const home = path.join(base, "home");
  write(path.join(home, ".cargo", "bin", "cargo"), "#!/bin/bash\necho fake-cargo\n");
  fs.chmodSync(path.join(home, ".cargo", "bin", "cargo"), 0o755);
  const lockDir = path.dirname(spawnSync("bash", ["-c", "command -v lockf || command -v flock"], { encoding: "utf8" }).stdout.trim());
  const env = { ...envFor(base), HOME: home, PATH: `${path.dirname(process.execPath)}:${lockDir}:/usr/bin:/bin:/usr/sbin:/sbin`, AC_LOCK_ROOT: path.join(base, "locks"), AC_CARGO_BUILD_SLOTS: "1", AC_CARGO_CHECK_SLOTS: "1", AC_CARGO_CAP_FILE: path.join(base, "no-cap"), AC_OWNER_MAC_MARKER: path.join(base, "no-owner") };
  for (const name of ["RUSTC_WRAPPER", "AC_LOCKED_CARGO_SLOT", "AC_LOCKED_STARTED", "AC_LOCKED_QUIET_BUSY", "AC_LOCKED_WRAPPER_AUTO", "ARDIA_WARM_SEED", "CARGO_TARGET_DIR"]) delete env[name];
  fs.mkdirSync(env.AC_LOCK_ROOT, { recursive: true });
  makeSnapshot(env.ARDIA_WARM_ROOT);
  const repo = shellRepo(base);
  const run = spawnSync(locked, ["cargo", "--wait", "5", "--", "bash", "-c", 'echo "wrapper=${RUSTC_WRAPPER-unset}"; cargo'], { cwd: repo, env, encoding: "utf8", timeout: 30_000 });
  assert.equal(run.status, 0, run.stderr);
  assert.deepEqual(run.stdout.trim().split("\n"), ["wrapper=", "fake-cargo"]);
  assert.equal(readMeta(path.join(repo, "target")).sha, SHA);
});

test("the LaunchAgent keeps the warm paths --install-launchd resolved, XML-escaped", () => {
  const base = fresh("launchd-env");
  const env = { ...envFor(base), ARDIA_WARM_ROOT: path.join(base, "R&D <warm>"), ARDIA_WARM_MAIN_APP: path.join(base, "apps", "main.app"), ARDIA_WARM_WORKTREE: path.join(base, "wt") };
  const { plist } = installLaunchd({ env, home: base, agentsDir: path.join(base, "agents"), launchctl: () => ({ status: 0 }), dryRun: true, log: quiet });
  const xml = (text) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  for (const [key, value] of [["ARDIA_WARM_ROOT", env.ARDIA_WARM_ROOT], ["ARDIA_WARM_MAIN_APP", env.ARDIA_WARM_MAIN_APP], ["ARDIA_WARM_WORKTREE", env.ARDIA_WARM_WORKTREE]]) {
    assert.ok(plist.includes(`    <key>${key}</key><string>${xml(value)}</string>`), `${key} persists in EnvironmentVariables`);
  }
  assert.ok(plist.includes("R&amp;D &lt;warm&gt;"));
  assert.doesNotMatch(plist, /R&D <warm>/);
  const defaults = installLaunchd({ env: {}, home: base, agentsDir: path.join(base, "agents"), launchctl: () => ({ status: 0 }), dryRun: true, log: quiet }).plist;
  assert.ok(defaults.includes(`<key>ARDIA_WARM_ROOT</key><string>${path.join(base, "ardia", "target", "warm-main")}</string>`));
});

test("the LaunchAgent PATH keeps the installing shell's cargo and Homebrew's keg-only rustup", () => {
  const base = fresh("launchd-cargo");
  const home = path.join(base, "home");
  fs.mkdirSync(home, { recursive: true });
  const shellCargo = fakeTool(path.join(base, "shell-bin"), "cargo", "echo shell-cargo");
  const brew = path.join(base, "brew");
  const rustup = fakeTool(path.join(brew, "opt", "rustup", "bin"), "cargo", "echo rustup-cargo");
  const env = { ...envFor(base), HOME: home, HOMEBREW_PREFIX: brew, PATH: `${shellCargo}:/usr/bin:/bin` };
  delete env.CARGO_HOME;
  const { plist } = installLaunchd({ env, home, agentsDir: path.join(base, "agents"), launchctl: () => ({ status: 0 }), dryRun: true, log: quiet });
  const searchPath = plist.match(/<key>PATH<\/key><string>([^<]*)<\/string>/)[1].split(":");
  for (const dir of [shellCargo, rustup, path.join(home, ".cargo", "bin"), "/opt/homebrew/bin", "/usr/bin", "/bin"]) assert.ok(searchPath.includes(dir), `${dir} is on the LaunchAgent PATH ${searchPath.join(":")}`);
  assert.equal(searchPath[0], shellCargo, "the installing shell's cargo wins");
  assert.equal(new Set(searchPath).size, searchPath.length, "no folder repeats");

  const bare = { ...env, PATH: "/usr/bin:/bin" };
  assert.deepEqual(cargoDirs(bare).slice(0, 1), [rustup]);
  const repaired = withCargoPath(bare);
  assert.equal(repaired.PATH, `/usr/bin:/bin:${rustup}`);
  assert.equal(spawnSync("cargo", [], { env: repaired, encoding: "utf8" }).stdout.trim(), "rustup-cargo");
  assert.equal(withCargoPath(env), env, "a PATH that already finds cargo is left alone");
});

test("runtime shaders follow scripts/lib/runtime-shaders.sh: a failing xcrun metal turns them on, GPUI_CHECKS_RUNTIME_SHADERS forces either way", { skip: !onMac && "the Metal probe only runs on macOS" }, () => {
  const base = fresh("metal");
  const noMetal = fakeTool(path.join(base, "clt-only"), "xcrun", 'echo \'xcrun: error: unable to find utility "metal"\' >&2; exit 72');
  const withMetal = fakeTool(path.join(base, "xcode"), "xcrun", "exit 0");
  const envWith = (bin, extra = {}) => {
    const env = { ...process.env, PATH: `${bin}:/usr/bin:/bin`, ...extra };
    delete env.CI;
    delete env.GPUI_CHECKS_RUNTIME_SHADERS;
    return { ...env, ...extra };
  };
  assert.equal(runtimeShadersNeeded({ env: envWith(noMetal) }), true);
  assert.equal(runtimeShadersNeeded({ env: envWith(withMetal) }), false);
  assert.equal(runtimeShadersNeeded({ env: envWith(noMetal, { GPUI_CHECKS_RUNTIME_SHADERS: "0" }) }), false);
  assert.equal(runtimeShadersNeeded({ env: envWith(withMetal, { GPUI_CHECKS_RUNTIME_SHADERS: "1" }) }), true);
  assert.equal(runtimeShadersNeeded({ env: envWith(noMetal, { CI: "1" }) }), false, "CI always builds precompiled shaders");
});

test("on a Mac without the Metal compiler, sync builds every snapshot with runtime_shaders and records it", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("sync-shaders");
  const env = { ...envFor(base), ARDIA_WARM_SEED: "0" };
  const { main } = makeCargoRepo(base);
  const sha = git(main, "rev-parse", "origin/main");
  const sync = (needed) => {
    const commands = [];
    const result = syncWarm({
      repo: main,
      profiles: ["test", "release", "kani"],
      fetch: false,
      env,
      home: base,
      available: () => true,
      shadersNeeded: () => needed,
      shaderFlagsFor: ({ cwd, env: buildEnv }) => {
        assert.equal(cwd, env.ARDIA_WARM_WORKTREE);
        assert.equal(buildEnv.GPUI_CHECKS_RUNTIME_SHADERS, "1");
        return ["--features", "gpui/runtime_shaders"];
      },
      run: (command, options) => {
        if (command[0] === "git") assert.equal(spawnSync(command[0], command.slice(1), { cwd: options.cwd, encoding: "utf8" }).status, 0);
        else commands.push({ line: command.join(" "), shaders: options.env.GPUI_CHECKS_RUNTIME_SHADERS });
      },
      log: quiet,
    });
    return { result, commands };
  };
  const cltOnly = sync(true);
  assert.deepEqual(cltOnly.result.built, ["test", "release", "kani"]);
  const lines = cltOnly.commands.map((command) => command.line);
  assert.ok(lines.some((line) => /cargo test --locked --workspace --features gpui\/runtime_shaders --no-run$/.test(line)), lines.join("\n"));
  assert.ok(lines.some((line) => /cargo clippy --locked --workspace --features gpui\/runtime_shaders /.test(line)), lines.join("\n"));
  assert.ok(lines.some((line) => /cargo kani --workspace --features gpui\/runtime_shaders --only-codegen$/.test(line)), lines.join("\n"));
  assert.ok(lines.some((line) => /^scripts\/build-gpui-macos\.sh --release --runtime-shaders --out /.test(line)), lines.join("\n"));
  assert.ok(cltOnly.commands.every((command) => command.shaders === "1"), "gpui-checks and build-gpui-macos see the same choice");
  for (const profile of ["test", "release", "kani"]) assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, profile)).runtimeShaders, true);
  assert.equal(sync(true).result.upToDate, true);

  const xcode = sync(false);
  assert.equal(xcode.result.upToDate, false, "a snapshot built with runtime shaders is rebuilt once the Mac gets the Metal compiler");
  assert.ok(xcode.commands.every((command) => !/runtime.shaders/.test(command.line) && command.shaders === "0"), xcode.commands.map((command) => command.line).join("\n"));
  for (const profile of ["test", "release", "kani"]) assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, profile)).sha, sha);
  assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).runtimeShaders, false);
});

const GIB = 1024 ** 3;

function lowDiskSync(base, { freeBytes, minFreeGiB = null, envExtra = {}, alive = () => false, profiles = ["test"] }) {
  const env = { ...envFor(base), ARDIA_WARM_SEED: "0", ...envExtra };
  const { main } = makeCargoRepo(base);
  const sha = git(main, "rev-parse", "origin/main");
  makeSnapshot(env.ARDIA_WARM_ROOT, "test");
  const builds = [];
  const logs = [];
  const result = syncWarm({
    repo: main,
    profiles,
    fetch: false,
    env,
    home: base,
    commandsFor: (profile) => [["build", profile]],
    run: (command, options) => {
      if (command[0] === "git") assert.equal(spawnSync(command[0], command.slice(1), { cwd: options.cwd, encoding: "utf8" }).status, 0);
      else builds.push({ profile: command[1], target: options.env.CARGO_TARGET_DIR });
    },
    available: () => true,
    shadersNeeded: () => false,
    freeBytes,
    minFreeGiB,
    alive,
    log: (line) => logs.push(line),
  });
  return { env, sha, result, builds, logs };
}

const stagingIn = (dir) => fs.readdirSync(dir).filter((name) => /\.building-|^\.app-|\.old-/.test(name));

test("sync skips with exit 0 before checking out or staging anything when the snapshots' volume is below the free-space headroom", () => {
  const base = fresh("low-disk");
  const probed = [];
  const { env, result, builds, logs } = lowDiskSync(base, {
    envExtra: { ARDIA_WARM_MIN_FREE_GB: "" },
    freeBytes: (dir) => {
      probed.push(dir);
      return 10 * GIB;
    },
  });
  assert.equal(DEFAULT_MIN_FREE_GIB, 35);
  assert.deepEqual(result.built, []);
  assert.deepEqual(result.lowDisk, { profile: "test", freeBytes: 10 * GIB, minFreeGiB: 35 });
  assert.deepEqual(builds, [], "no cargo build starts");
  assert.deepEqual(probed, [env.ARDIA_WARM_ROOT]);
  assert.deepEqual(stagingIn(env.ARDIA_WARM_ROOT), [], "no staging folder is created");
  assert.equal(fs.existsSync(env.ARDIA_WARM_WORKTREE), false, "the warm worktree isn't checked out");
  assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).sha, SHA, "the existing snapshot stays intact");
  assert.equal(fs.readFileSync(path.join(env.ARDIA_WARM_ROOT, "test", "debug", "deps", "libgpui.rlib"), "utf8"), "x".repeat(4096));
  assert.equal(logs.length, 1, logs.join("\n"));
  assert.match(logs[0], /^warm-main: skipping test: 10\.0 GiB free on the volume of .+, below the 35 GiB headroom .+ARDIA_WARM_MIN_FREE_GB or --min-free-gb \(0 turns the check off\)$/);
});

test("sync checks headroom again before each profile and stops before the one that would not fit", () => {
  const base = fresh("low-disk-later");
  const free = [50 * GIB, 50 * GIB, 20 * GIB];
  const { env, sha, result, builds, logs } = lowDiskSync(base, { minFreeGiB: 35, profiles: ["test", "release", "kani"], freeBytes: () => free.shift() });
  assert.deepEqual(result.built, ["test"]);
  assert.equal(result.lowDisk.profile, "release");
  assert.deepEqual(builds.map((build) => build.profile), ["test"]);
  assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).sha, sha);
  assert.deepEqual(stagingIn(env.ARDIA_WARM_ROOT), []);
  assert.ok(logs.some((line) => /skipping release and the rest: 20\.0 GiB free/.test(line)), logs.join("\n"));
});

test("sync builds when the volume has the headroom, and ARDIA_WARM_MIN_FREE_GB=0 turns the check off", () => {
  const roomy = lowDiskSync(fresh("roomy"), { envExtra: { ARDIA_WARM_MIN_FREE_GB: "" }, freeBytes: () => 35 * GIB });
  assert.deepEqual(roomy.result.built, ["test"]);
  assert.equal(roomy.result.lowDisk, undefined);
  assert.equal(readMeta(path.join(roomy.env.ARDIA_WARM_ROOT, "test")).sha, roomy.sha);
  assert.match(path.basename(roomy.builds[0].target), /^\.test\.building-\d+$/);

  const off = lowDiskSync(fresh("check-off"), {
    envExtra: { ARDIA_WARM_MIN_FREE_GB: "0" },
    freeBytes: () => {
      throw new Error("the disk is never probed with the check off");
    },
  });
  assert.deepEqual(off.result.built, ["test"]);

  const flag = lowDiskSync(fresh("flag-wins"), { envExtra: { ARDIA_WARM_MIN_FREE_GB: "500" }, minFreeGiB: 1, freeBytes: () => 2 * GIB });
  assert.deepEqual(flag.result.built, ["test"], "--min-free-gb wins over ARDIA_WARM_MIN_FREE_GB");

  assert.equal(minFreeGiBFrom({}), 35);
  assert.equal(minFreeGiBFrom({ ARDIA_WARM_MIN_FREE_GB: "12.5" }), 12.5);
  assert.equal(minFreeGiBFrom({ ARDIA_WARM_MIN_FREE_GB: "12" }, 0), 0);
  assert.throws(() => minFreeGiBFrom({ ARDIA_WARM_MIN_FREE_GB: "lots" }), /ARDIA_WARM_MIN_FREE_GB takes a number of GiB/);
  assert.throws(() => parseArgs(["--sync", "--min-free-gb", "-3"]), /--min-free-gb takes a number of GiB, 0 or more/);
  assert.throws(() => parseArgs(["--sync", "--min-free-gb", "x"]), UsageError);
  assert.equal(parseArgs(["--sync", "--min-free-gb", "0"]).minFreeGiB, 0);
  assert.equal(parseArgs(["--sync"]).minFreeGiB, null);
  const real = freeBytesOn(path.join(root, "not", "made", "yet"));
  assert.ok(Number.isFinite(real) && real > 0, `statfs reports ${real} free bytes`);
});

test("sync removes staging folders of dead syncs before it measures free space, and keeps live ones", () => {
  const base = fresh("orphans");
  const warm = path.join(base, "warm");
  const dead = [".test.building-999991", ".release.building-999992", ".app-999993", "test.old-999994-0a1b2c3d"];
  const live = [".kani.building-4242", ".app-4242"];
  for (const name of [...dead, ...live]) write(path.join(warm, name, "debug", "deps", "big.rlib"), "x".repeat(1024));
  for (const name of [...dead, ...live]) recordTemporary(path.join(warm, name));
  write(path.join(warm, ".test.building-notapid", "keep"), "keep");
  let seenAtProbe = null;
  const { env, result, logs } = lowDiskSync(base, {
    minFreeGiB: 35,
    alive: (pid) => pid === 4242,
    freeBytes: () => {
      seenAtProbe = fs.readdirSync(warm).sort();
      return 1 * GIB;
    },
  });
  assert.equal(env.ARDIA_WARM_ROOT, warm);
  assert.ok(result.lowDisk, "still too little room after the cleanup");
  assert.deepEqual(seenAtProbe, [".app-4242", ".kani.building-4242", ".temporary", ".test.building-notapid", "test"], "dead syncs' folders are gone before free space is read");
  assert.ok(logs[0].startsWith("warm-main: removed 4 leftover build folder(s) of dead syncs"), logs.join("\n"));
  assert.deepEqual(reapOrphans({ root: path.join(base, "missing"), log: quiet }), []);
  assert.deepEqual(reapOrphans({ root: warm, alive: () => false, self: 4242, log: quiet }), [], "a sync never removes its own folders");
});

test("--sync on a volume below --min-free-gb exits 0 with one reason line and stages nothing", { skip: !canLock && "needs lockf or flock" }, () => {
  const base = fresh("cli-low-disk");
  const env = { ...envFor(base), ARDIA_WARM_MIN_FREE_GB: "0" };
  const { main } = makeCargoRepo(base);
  makeSnapshot(env.ARDIA_WARM_ROOT, "test");
  const run = spawnSync(process.execPath, [cli, "--sync", "--no-fetch", "--profiles", "test", "--min-free-gb", "1000000000"], { cwd: main, env, encoding: "utf8", timeout: 60_000 });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /warm-main: skipping test: [\d.]+ GiB free on the volume of .+, below the 1000000000 GiB headroom/);
  assert.deepEqual(stagingIn(env.ARDIA_WARM_ROOT), []);
  assert.equal(fs.existsSync(env.ARDIA_WARM_WORKTREE), false);
  assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).sha, SHA);
});

const treeOf = (selection) => {
  const result = spawnSync("cargo", ["tree", "--offline", "--locked", ...selection, "-e", "normal,build,dev", "--target", "aarch64-apple-darwin", "--prefix", "none", "-f", "{p}|{f}"], { cwd: path.join(here, "..", ".."), encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  return result.status === 0 ? new Set(result.stdout.replaceAll(" (*)", "").replaceAll(" (proc-macro)", "").split("\n").filter(Boolean)) : null;
};
const workspaceTree = onMac && hasCargo ? treeOf(["--workspace"]) : null;

test("a focused build with ardia-test-features resolves the features the workspace snapshot was built with", { skip: !workspaceTree && "needs a Mac, whose host features it compares, with cargo and a filled registry cache" }, () => {
  for (const crate of ["ardia-app", "ardia-ui", "ardia-state"]) {
    const extra = [...treeOf(["-p", crate, "-p", "ardia-test-features"])].filter((entry) => !workspaceTree.has(entry));
    assert.deepEqual(extra, [], `${crate} would compile these again on a warm target`);
  }
  assert.notDeepEqual([...treeOf(["-p", "ardia-app"])].filter((entry) => !workspaceTree.has(entry)), [], "alone it still differs, so the extra package is what matches them");
});

test("a list of relocated units that an older sync carried over from another build is ignored for that build's own list", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("carried-over");
  const env = envFor(base);
  const { main } = makeCargoRepo(base);
  const sha = git(main, "rev-parse", "origin/main");
  const snapshot = makeSnapshot(env.ARDIA_WARM_ROOT, "test", { sha, builtAtMs: Date.now() + 60_000 });
  const source = "crates/core/src/lib.rs";
  write(path.join(snapshot, SOURCES), JSON.stringify({ [source]: String(1_000_000n * 1_000_000_000n) }));
  write(path.join(snapshot, RELOCATED), JSON.stringify([source]));
  const seed = (name, build) => {
    write(path.join(snapshot, RELOCATED_UNITS), JSON.stringify({ build, units: ["debug/.fingerprint/gpui-1"], unplaced: [] }));
    const worktree = path.join(base, name);
    git(main, "worktree", "add", "-q", "--detach", worktree, "origin/main");
    const seeded = seedTarget({ dest: path.join(worktree, "target"), worktree, env, home: base });
    assert.equal(seeded.alignment.aligned, true, seeded.alignment.reason);
    return { unitKept: fs.existsSync(path.join(worktree, "target", "debug", ".fingerprint", "gpui-1")), sourceBackdated: fs.statSync(path.join(worktree, source)).mtimeMs === 1_000_000_000 };
  };
  const { builtAtMs } = readMeta(snapshot);
  assert.deepEqual(seed("same-build", { sha, builtAtMs }), { unitKept: false, sourceBackdated: true });
  assert.deepEqual(seed("older-build", { sha, builtAtMs: builtAtMs - 1 }), { unitKept: true, sourceBackdated: false });
  assert.deepEqual(seed("other-commit", { sha: SHA, builtAtMs }), { unitKept: true, sourceBackdated: false });
  assert.deepEqual(seed("unstamped", undefined), { unitKept: true, sourceBackdated: false });
});

function guardedSync(base, { command, floorGiB = 0, freeBytes = () => 500 * GIB, run = defaultRun, ...extra }) {
  const env = envFor(base);
  const { main } = makeCargoRepo(base);
  makeSnapshot(env.ARDIA_WARM_ROOT, "test");
  const logs = [];
  const sync = () => syncWarm({ repo: main, fetch: false, env, home: base, commandsFor: () => [command], run, available: () => true, shadersNeeded: () => false, floorGiB, freeBytes, log: (line) => logs.push(line), ...extra });
  return { env, main, logs, sync };
}

test("a build that takes the volume below the floor is stopped, its staging folder goes and the snapshot stays", () => {
  const base = fresh("floor");
  const started = path.join(base, "started");
  const { env, logs, sync } = guardedSync(base, { command: ["touch", started], floorGiB: 1e9, freeBytes: () => 3e9 * GIB });
  const result = sync();
  assert.equal(result.lowDisk.duringBuild, true);
  assert.deepEqual(result.built, []);
  assert.equal(fs.existsSync(started), false);
  assert.deepEqual(stagingIn(env.ARDIA_WARM_ROOT), []);
  assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).sha, SHA);
  assert.match(logs.at(-1), /^warm-main: stopped building test: .+ GiB free .+ must leave 1000000000 GiB; removed its staging folder and kept the current snapshot/);
});

test("a build that fails because the disk filled between two checks counts as low disk; any other failure still throws", () => {
  const fail = (command, options) => {
    if (command[0] === "git") return defaultRun(command, { ...options, guard: null });
    throw new Error("cargo exited 101");
  };
  const full = guardedSync(fresh("enospc"), { command: ["build"], floorGiB: 20, freeBytes: () => 1 * GIB, run: fail });
  assert.equal(full.sync().lowDisk.duringBuild, true);
  assert.deepEqual(stagingIn(full.env.ARDIA_WARM_ROOT), []);
  const broken = guardedSync(fresh("broken"), { command: ["build"], floorGiB: 20, run: fail });
  assert.throws(broken.sync, /cargo exited 101/);
  assert.equal(floorGiBFrom({}), DEFAULT_FLOOR_GIB);
  assert.equal(DEFAULT_FLOOR_GIB, 20);
  assert.equal(floorGiBFrom({ ARDIA_WARM_FLOOR_GB: "12" }), 12);
  assert.equal(parseArgs(["--sync", "--floor-gb", "0"]).floorGiB, 0);
});

const gone = (pid) => {
  try {
    process.kill(pid, 0);
    return false;
  } catch {
    return true;
  }
};
const until = async (check, what) => {
  for (let tries = 0; tries < 400; tries++) {
    if (check()) return;
    await new Promise((done) => setTimeout(done, 50));
  }
  assert.fail(`timed out waiting until ${what}`);
};

test("killing a sync outright stops its build and removes its temporary folders, and the snapshot stays", { skip: process.platform === "win32" && "needs process groups" }, async (t) => {
  const base = fresh("killed");
  const env = envFor(base);
  const { main } = makeCargoRepo(base);
  makeSnapshot(env.ARDIA_WARM_ROOT, "test");
  const pidFile = path.join(base, "builder.pid");
  const build = ["bash", "-c", 'echo $$ >"$0.part"; mv "$0.part" "$0"; while [ $SECONDS -lt 60 ]; do echo x >>"$CARGO_TARGET_DIR/grow"; sleep 0.05; done', pidFile];
  const script = `import { syncWarm } from ${JSON.stringify(path.join(here, "warm-main-lib.mjs"))}; syncWarm({ repo: ${JSON.stringify(main)}, fetch: false, commandsFor: () => [${JSON.stringify(build)}], available: () => true, shadersNeeded: () => false });`;
  const sync = spawn(process.execPath, ["--input-type=module", "-e", script], { env: { ...env, HOME: base }, stdio: "ignore" });
  t.after(() => {
    sync.kill("SIGKILL");
    if (!fs.existsSync(pidFile)) return;
    try {
      process.kill(-Number(fs.readFileSync(pidFile, "utf8")), "SIGKILL");
    } catch (error) {
      if (error.code !== "ESRCH") throw error;
    }
  });
  await until(() => fs.existsSync(pidFile), "the build starts");
  const builder = Number(fs.readFileSync(pidFile, "utf8"));
  assert.deepEqual(stagingIn(env.ARDIA_WARM_ROOT).sort(), [`.app-${sync.pid}`, `.test.building-${sync.pid}`]);
  sync.kill("SIGKILL");
  await until(() => gone(builder) && stagingIn(env.ARDIA_WARM_ROOT).length === 0, "the build and its staging folder are gone");
  assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).sha, SHA);
});

test("a sync killed while it clones the snapshot leaves a staging folder the next one removes", { skip: process.platform === "win32" && "needs process groups" }, () => {
  for (const entries of [1, 2]) {
    const base = fresh("killed-cloning");
    const env = envFor(base);
    const { main } = makeCargoRepo(base);
    makeSnapshot(env.ARDIA_WARM_ROOT, "test");
    const script = `import fs from "node:fs"; import { syncWarm } from ${JSON.stringify(path.join(here, "warm-main-lib.mjs"))}; let left = ${entries}; const clone = (source, to) => { fs.cpSync(source, to, { recursive: true }); if (--left === 0) process.kill(process.pid, "SIGKILL"); return { ok: true }; }; syncWarm({ repo: ${JSON.stringify(main)}, fetch: false, clone, available: () => true, shadersNeeded: () => false });`;
    const sync = spawnSync(process.execPath, ["--input-type=module", "-e", script], { env, encoding: "utf8", timeout: 30_000 });
    assert.equal(sync.signal, "SIGKILL", sync.stderr);
    const left = stagingIn(env.ARDIA_WARM_ROOT);
    assert.equal(left.length, 1);
    assert.equal(fs.readdirSync(path.join(env.ARDIA_WARM_ROOT, left[0])).length, entries, "it was cut off partway through the clone");
    assert.deepEqual(reapOrphans({ root: env.ARDIA_WARM_ROOT, alive: () => false, log: quiet }), left);
    assert.deepEqual(stagingIn(env.ARDIA_WARM_ROOT), []);
    assert.equal(readMeta(path.join(env.ARDIA_WARM_ROOT, "test")).sha, SHA);
  }
});

test("a second --sync exits 0 and touches nothing while one holds the lock", { skip: !canLock && "needs lockf or flock" }, () => {
  const base = fresh("two-syncs");
  const env = envFor(base);
  const { main } = makeCargoRepo(base);
  makeSnapshot(env.ARDIA_WARM_ROOT, "test");
  write(path.join(env.ARDIA_WARM_ROOT, ".test.building-999991", "theirs"), "x");
  const second = withKernelLock(path.join(env.ARDIA_WARM_ROOT, ".sync.lock"), () => spawnSync(process.execPath, [cli, "--sync", "--no-fetch"], { cwd: main, env, encoding: "utf8", timeout: 60_000 }));
  assert.equal(second.status, 0, second.stderr);
  assert.match(second.stdout, /another sync of .+ is running; leaving it to finish/);
  assert.equal(fs.existsSync(path.join(env.ARDIA_WARM_ROOT, ".test.building-999991", "theirs")), true);
});

test("a snapshot whose swap a killed sync left halfway is put back, not deleted", () => {
  const warm = path.join(fresh("half-swap"), "warm");
  const old = path.join(warm, "test.old-999991-0a1b2c3d");
  recordTemporary(old, { moving: makeSnapshot(warm, "test") });
  fs.renameSync(path.join(warm, "test"), old);
  write(path.join(warm, ".test.building-999991", "half"), "x");
  recordTemporary(path.join(warm, ".test.building-999991"));
  assert.deepEqual(reapOrphans({ root: warm, alive: () => false, log: quiet }), [".test.building-999991"]);
  assert.equal(readMeta(path.join(warm, "test")).sha, SHA);
});

test("sync publishes a snapshot without the debug objects earlier builds left", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("pruned");
  const out = (dir) => path.join(dir, "debug", "build", "ui", "abc", "out");
  const unit = "ui-0123456789abcdef";
  const { env, sync } = guardedSync(base, { command: ["true"] });
  const snapshot = path.join(env.ARDIA_WARM_ROOT, "test");
  for (const generation of ["old1", "new1"]) write(path.join(out(snapshot), `${unit}.cgu.${generation}.rcgu.o`), generation);
  write(path.join(out(snapshot), unit), `/x/${unit}.cgu.new1.rcgu.o\0`);
  assert.deepEqual(sync().built, ["test"]);
  assert.deepEqual(listing(out(snapshot)), [unit, `${unit}.cgu.new1.rcgu.o`]);
});

test("the guard is told which sync owns it", () => {
  const seen = path.join(fresh("owner"), "args");
  fs.mkdirSync(path.dirname(seen));
  const node = fakeTool(path.dirname(seen), "node", `printf '%s' "$2" >"${seen}"`);
  const real = process.execPath;
  process.execPath = path.join(node, "node");
  try {
    defaultRun(["build"], { cwd: root, env: process.env, guard: { volume: root, floorBytes: 0, cleanup: [] } });
  } finally {
    process.execPath = real;
  }
  assert.equal(JSON.parse(fs.readFileSync(seen, "utf8")).owner, process.pid);
});

test("a failed publish is an error even on a full disk, says what changed, and leaves a snapshot in place", { skip: !onMac && "APFS clones need macOS" }, () => {
  const full = () => 1 * GIB;
  const failing = (matches) => (from, to) => {
    if (matches(to)) throw Object.assign(new Error("ENOSPC: no space left on device"), { code: "ENOSPC" });
    fs.renameSync(from, to);
  };
  const swap = guardedSync(fresh("swap-fails"), { command: ["true"], floorGiB: 20, freeBytes: full, minFreeGiB: 0, run: (command, options) => defaultRun(command, { ...options, guard: null }), rename: failing((to) => path.basename(to) === "test") });
  const snapshot = path.join(swap.env.ARDIA_WARM_ROOT, "test");
  let restores = 0;
  const once = guardedSync(fresh("swap-fails-once"), { command: ["true"], floorGiB: 20, freeBytes: full, minFreeGiB: 0, run: (command, options) => defaultRun(command, { ...options, guard: null }), rename: failing((to) => path.basename(to) === "test" && restores++ === 0) });
  assert.throws(once.sync, /couldn't publish test: ENOSPC.*; nothing published changed/);
  assert.equal(readMeta(path.join(once.env.ARDIA_WARM_ROOT, "test")).sha, SHA, "the snapshot that was there is put back");
  assert.throws(swap.sync, /couldn't publish test/);
  assert.equal(fs.existsSync(snapshot), false, "it couldn't be put back either");
  reapOrphans({ root: swap.env.ARDIA_WARM_ROOT, alive: () => false, self: 1, log: quiet });
  assert.equal(readMeta(snapshot).sha, SHA, "the next sync puts it back");
});

test("a stamp that can't be written fails the sync and names the snapshot and app that did change", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("stamp-fails");
  const env = envFor(base);
  const { main } = makeCargoRepo(base);
  const stamp = `${env.ARDIA_WARM_MAIN_APP}.sha`;
  const run = (command, options) => {
    if (command[0] === "git") return defaultRun(command, { ...options, guard: null });
    write(path.join(options.guard.cleanup[1], "Ardia.app", "Contents", "Info.plist"), "new");
  };
  const rename = (from, to) => {
    fs.renameSync(from, to);
    if (to.includes("main.app.partial")) write(path.join(stamp, "in", "the", "way"));
  };
  const remove = fs.rmSync;
  const sync = () => syncWarm({ repo: main, profiles: ["release"], app: true, fetch: false, env, home: base, commandsFor: () => [["build"]], run, rename, available: () => true, shadersNeeded: () => false, floorGiB: 20, minFreeGiB: 0, freeBytes: () => 1 * GIB, log: quiet });
  fs.rmSync = (target, options) => (target === stamp ? undefined : remove(target, options));
  try {
    assert.throws(sync, (error) => /couldn't publish release: EISDIR/.test(error.message) && /already changed: the release snapshot is now .+main\.app has no stamp, .+main\.app is the new app/.test(error.message));
  } finally {
    fs.rmSync = remove;
  }
});

test("a folder that only looks like a dead sync's leftover is kept and named", () => {
  const warm = path.join(fresh("lookalike"), "warm");
  const names = [".test.building-999991", ".app-999992", "test.old-999993-0a1b2c3d"];
  for (const name of names) write(path.join(warm, name, "thesis.md"), "mine");
  recordTemporary(path.join(warm, names[2]), { moving: path.join(warm, names[0]) });
  const lines = [];
  assert.deepEqual(reapOrphans({ root: warm, alive: () => false, log: (line) => lines.push(line) }), []);
  for (const name of names) {
    assert.equal(fs.readFileSync(path.join(warm, name, "thesis.md"), "utf8"), "mine");
    assert.ok(lines.some((line) => line.includes(`kept ${path.join(warm, name)}: no record`)), name);
  }
  recordTemporary(path.join(warm, names[0]));
  assert.deepEqual(reapOrphans({ root: warm, alive: () => false, log: quiet }), [names[0]]);
  assert.deepEqual(fs.readdirSync(path.join(warm, ".temporary")), [`${names[2]}.json`]);
});

test("a record proves only the folder it was written for, not a later one at the same path", () => {
  const warm = path.join(fresh("same-path"), "warm");
  const dir = path.join(warm, ".test.building-999991");
  write(path.join(dir, "debug", "x"), "x");
  recordTemporary(dir);
  fs.renameSync(dir, `${dir}-moved`);
  write(path.join(dir, "thesis.md"), "mine");
  assert.deepEqual(reapOrphans({ root: warm, alive: () => false, log: quiet }), []);
  assert.equal(fs.readFileSync(path.join(dir, "thesis.md"), "utf8"), "mine");
});

test("a .temporary that links elsewhere is refused before anything is written or removed there", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("linked-records");
  const { env, sync } = guardedSync(base, { command: ["true"] });
  const elsewhere = path.join(base, "elsewhere");
  write(path.join(elsewhere, `.test.building-${process.pid}.json`), "mine");
  fs.symlinkSync(elsewhere, path.join(env.ARDIA_WARM_ROOT, ".temporary"));
  assert.throws(sync, /isn't a folder of its own/);
  assert.equal(fs.readFileSync(path.join(elsewhere, `.test.building-${process.pid}.json`), "utf8"), "mine");
  assert.deepEqual(fs.readdirSync(env.ARDIA_WARM_ROOT).sort(), [".temporary", "test"]);
});

test("a release sync removes the app copy it made when the swap fails, and stops for one it didn't make", { skip: !onMac && "APFS clones need macOS" }, () => {
  const base = fresh("partial-app");
  const env = envFor(base);
  const { main } = makeCargoRepo(base);
  const partial = `${env.ARDIA_WARM_MAIN_APP}.partial-${process.pid}`;
  const run = (command, options) => {
    if (command[0] === "git") return defaultRun(command, { ...options, guard: null });
    write(path.join(options.guard.cleanup[1], "Ardia.app", "Contents", "Info.plist"), "new");
  };
  let copied = 0;
  const rename = (from, to) => {
    fs.renameSync(from, to);
    if (to !== partial) return;
    copied++;
  };
  const swapFails = fs.renameSync;
  const sync = () => syncWarm({ repo: main, profiles: ["release"], app: true, fetch: false, env, home: base, commandsFor: () => [["build"]], run, rename, available: () => true, shadersNeeded: () => false, log: quiet });
  fs.renameSync = (from, to) => {
    if (from === partial) throw new Error("swap failed");
    return swapFails(from, to);
  };
  try {
    assert.throws(sync, /couldn't publish release: swap failed/);
  } finally {
    fs.renameSync = swapFails;
  }
  assert.deepEqual([copied, fs.existsSync(partial)], [1, false]);
  write(path.join(partial, "thesis.md"), "mine");
  fs.rmSync(path.join(env.ARDIA_WARM_ROOT, "release"), { recursive: true, force: true });
  assert.throws(sync, /partial-\d+ exists and no sync made it/);
  assert.equal(fs.readFileSync(path.join(partial, "thesis.md"), "utf8"), "mine");
});

test("an app folder a sync didn't make stops it before anything is cloned", { skip: !onMac && "APFS clones need macOS" }, () => {
  let clones = 0;
  const { env, sync } = guardedSync(fresh("app-not-ours"), { command: ["true"], clone: (...args) => ++clones && cloneTree(...args) });
  const app = path.join(env.ARDIA_WARM_ROOT, `.app-${process.pid}`);
  write(path.join(app, "thesis.md"), "mine");
  assert.throws(sync, /\.app-\d+ exists and no sync made it/);
  assert.deepEqual([clones, fs.readdirSync(env.ARDIA_WARM_ROOT).sort()], [0, [path.basename(app), "test"]]);
  assert.equal(fs.readFileSync(path.join(app, "thesis.md"), "utf8"), "mine");
});

test("--install-launchd carries the idle limit, 0 included, and refuses a bad one", () => {
  const base = fresh("launchd-idle");
  const plist = (hours) => installLaunchd({ env: { ...envFor(base), ARDIA_BUILD_FOLDER_IDLE_HOURS: hours }, home: base, dryRun: true, log: quiet }).plist;
  for (const hours of ["0", "12"]) assert.match(plist(hours), new RegExp(`<key>ARDIA_BUILD_FOLDER_IDLE_HOURS</key><string>${hours}</string>`));
  assert.doesNotMatch(plist(""), /IDLE_HOURS/);
  assert.throws(() => plist("1"), RangeError);
});

test("a sync won't build over a folder it didn't make, and leaves no record behind when it ends", { skip: !onMac && "APFS clones need macOS" }, () => {
  const { env, sync } = guardedSync(fresh("not-ours"), { command: ["true"] });
  const staging = path.join(env.ARDIA_WARM_ROOT, `.test.building-${process.pid}`);
  write(path.join(staging, "thesis.md"), "mine");
  assert.throws(sync, /exists and no sync made it/);
  assert.equal(fs.readFileSync(path.join(staging, "thesis.md"), "utf8"), "mine");
  fs.rmSync(staging, { recursive: true });
  assert.deepEqual(sync().built, ["test"]);
  assert.deepEqual(fs.readdirSync(env.ARDIA_WARM_ROOT).sort(), ["test"]);
});

test("--sync --latest runs origin/main's copy from the warm worktree, not the stale one it was started from", { skip: !canLock && "needs lockf or flock" }, () => {
  const base = fresh("latest");
  const env = envFor(base);
  const { origin, main } = makeCargoRepo(base);
  const stale = git(main, "rev-parse", "HEAD");
  const newer = path.join(base, "newer");
  git(base, "clone", "-q", origin, newer);
  write(path.join(newer, "scripts", "agent", "warm-main"), "console.log(`NEWEST ${process.argv.slice(2).join(' ')}`);\nprocess.exit(7);\n");
  git(newer, "add", "-A");
  git(newer, "commit", "-qm", "newer");
  git(newer, "push", "-q", "origin", "main");
  const latest = () => spawnSync(process.execPath, [cli, "--sync", "--profiles", "test", "--app", "--latest"], { cwd: main, env, encoding: "utf8", timeout: 60_000 });

  const busy = withKernelLock(path.join(env.ARDIA_WARM_ROOT, ".sync.lock"), latest);
  assert.equal(busy.status, 0, busy.stderr);
  assert.match(busy.stdout, /another sync of .+ is running/);
  assert.equal(fs.existsSync(env.ARDIA_WARM_WORKTREE), false, "a running sync keeps its worktree");

  const run = latest();
  assert.equal(run.status, 7, run.stderr);
  assert.match(run.stdout, /NEWEST --sync --profiles test --app --no-fetch\n/);
  assert.equal(git(main, "rev-parse", "HEAD"), stale, "the main checkout itself isn't moved");
  assert.equal(git(env.ARDIA_WARM_WORKTREE, "rev-parse", "HEAD"), git(newer, "rev-parse", "HEAD"));
  for (const args of [["--sync", "--latest", "--no-fetch"], ["--status", "--latest"]]) assert.throws(() => parseArgs(args), UsageError);
});

test("--sync --latest refuses a warm worktree it didn't make, and fails when it can't fetch", { skip: !canLock && "needs lockf or flock" }, () => {
  const base = fresh("latest-refuses");
  const env = envFor(base);
  const { origin, main } = makeCargoRepo(base);
  const latest = () => spawnSync(process.execPath, [cli, "--sync", "--latest"], { cwd: main, env, encoding: "utf8", timeout: 60_000 });
  write(path.join(env.ARDIA_WARM_WORKTREE, "thesis.md"), "mine");
  const refused = latest();
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /refusing to check out over it/);
  assert.equal(fs.readFileSync(path.join(env.ARDIA_WARM_WORKTREE, "thesis.md"), "utf8"), "mine");
  fs.renameSync(origin, `${origin}.away`);
  assert.equal(latest().status, 1, "a sync that can't fetch says so instead of running old code");
});

test("every process these tests start sees a home inside their temporary folder, never the real build folders", () => {
  const home = (options) => spawnSync(process.execPath, ["-p", "os.homedir()"], { ...options, encoding: "utf8" }).stdout.trim();
  const base = fresh("home");
  assert.equal(home({ env: envFor(base) }), base);
  assert.equal(home({}), path.join(root, "home"), "even one started without an environment of its own");
  assert.equal(homedir(), path.join(root, "home"), "and the code called in this process");
});
