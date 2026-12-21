import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const engineBuild = join(here, "engine-build");
const build = join(here, "..", "..", "engine/patches/build");
const INDEXED = Buffer.from("ff6c70726f66698100000000", "hex");
const RAW = Buffer.from("8172666f72706cff00000000", "hex");

function scratch(t) {
  const dir = mkdtempSync(join(tmpdir(), "engine-build-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const env = { ...process.env, AC_TARGET_OS: "mac", AC_TARGET_CPU: "arm64", CHROMIUM_SRC: join(dir, "src"), AC_LOCK_ROOT: join(dir, "locks") };
  for (const name of ["GN_OUT_CONFIGS", "AC_PGO_PHASE", "AC_PGO_DATA", "AC_ENGINE_BUILD_LOCKED", "AC_LOCKED_HELD", "AC_LOCKED_AS", "AC_ENGINE_BUILD_MIN_FREE_GB"]) delete env[name];
  mkdirSync(env.AC_LOCK_ROOT);
  return { dir, env };
}

function run(t, args, { env: extra = {}, cwd } = {}) {
  const { dir, env } = t.scratch ?? (t.scratch = scratch(t));
  const r = spawnSync("bash", [engineBuild, ...args], { encoding: "utf8", env: { ...env, ...extra }, cwd: cwd ?? dir });
  return { ...r, args: r.stdout.split("\n").filter(Boolean), dir };
}

function file(t, name, bytes) {
  const { dir } = t.scratch ?? (t.scratch = scratch(t));
  const path = join(dir, name);
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, bytes);
  return path;
}

const values = (args, key) => args.filter((a) => a.startsWith(`${key}=`));

test("--print-args for the release out dir is gn_defines.sh's list, untouched by the PGO options", (t) => {
  const r = run(t, ["--print-args"]);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stderr, /args\.gn for out\/Release_GN_arm64 as gn_defines\.sh writes it/);
  assert.deepEqual(values(r.args, "chrome_pgo_phase"), ["chrome_pgo_phase=2"]);
  assert.deepEqual(values(r.args, "pgo_data_path"), []);
  const sourced = spawnSync("bash", ["-c", 'source "$1/env.sh" && source "$1/gn_defines.sh" && printf "%s\\n" "${_gn_args[@]}" | LC_ALL=C sort', "bash", build],
    { encoding: "utf8", env: { ...process.env, AC_TARGET_OS: "mac", AC_TARGET_CPU: "arm64", GN_OUT_CONFIGS: "", AC_PGO_PHASE: "", AC_PGO_DATA: "" } });
  assert.equal(sourced.status, 0, sourced.stderr);
  assert.equal(r.stdout, sourced.stdout);
  assert.deepEqual(readdirSync(r.dir).sort(), ["locks"]);
  assert.deepEqual(readdirSync(join(r.dir, "locks")), []);
});

test("phase 1 builds an instrumented engine in its own out dir", (t) => {
  for (const name of ["PGO_Instrument_arm64", "out/PGO_Instrument_arm64"]) {
    const r = run(t, ["--out-dir", name, "--pgo-phase", "1", "--print-args"]);
    assert.equal(r.status, 0, r.stderr);
    assert.match(r.stderr, /args\.gn for out\/PGO_Instrument_arm64 \(written there before gn gen\)/);
    assert.deepEqual(values(r.args, "chrome_pgo_phase"), ["chrome_pgo_phase=1"]);
    assert.deepEqual(values(r.args, "symbol_level"), ["symbol_level=0"]);
    assert.deepEqual(values(r.args, "enable_resource_allowlist_generation"), ["enable_resource_allowlist_generation=false"]);
    assert.deepEqual(values(r.args, "pgo_data_path"), []);
    assert.deepEqual(values(r.args, "is_official_build"), ["is_official_build=true"]);
    assert.deepEqual(r.args, [...r.args].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0)));
  }
});

test("no PGO phase ever targets a Release_GN_* out dir, named or defaulted", (t) => {
  for (const args of [["--out-dir", "Release_GN_arm64", "--pgo-phase", "1"], ["--out-dir", "out/Release_GN_arm64", "--pgo-phase", "1"],
    ["--out-dir", "Release_GN_x64", "--pgo-phase", "1"], ["--out-dir", "Release_GN_arm64", "--pgo-phase", "2", "--pgo-data", "/x.profdata"]]) {
    const r = run(t, [...args, "--print-args"]);
    assert.equal(r.status, 64, args.join(" "));
    assert.match(r.stderr, /never builds in out\/Release_GN_.*shipping engine|is another target's release out dir/);
    assert.equal(r.stdout, "");
  }
  for (const phase of ["1", "2"]) {
    const r = run(t, ["--pgo-phase", phase, "--pgo-data", "/x.profdata", "--print-args"]);
    assert.equal(r.status, 64);
    assert.match(r.stderr, /needs --out-dir: a PGO build never goes in out\/Release_GN_arm64/);
  }
});

test("gn_defines.sh itself refuses a PGO phase for the release out dir, so 02-gn-args.sh can't write one", () => {
  for (const [phase, out] of [["1", ""], ["1", "Release_GN_arm64"], ["2", "Release_GN_x64"], ["1", "release_gn_arm64"], ["1", "RELEASE_GN_ARM64"]]) {
    const r = spawnSync("bash", ["-c", 'source "$1/env.sh" && source "$1/gn_defines.sh" && echo sourced', "bash", build],
      { encoding: "utf8", env: { ...process.env, AC_TARGET_OS: "mac", AC_TARGET_CPU: "arm64", GN_OUT_CONFIGS: out, AC_PGO_PHASE: phase, AC_PGO_DATA: "" } });
    assert.equal(r.status, 64, `${phase} ${out}: ${r.stderr}`);
    assert.match(r.stderr, /needs an out dir of its own, never out\/Release_GN_/i);
    assert.doesNotMatch(r.stdout, /sourced/);
  }
  const bad = spawnSync("bash", ["-c", 'source "$1/env.sh" && source "$1/gn_defines.sh"', "bash", build],
    { encoding: "utf8", env: { ...process.env, AC_TARGET_OS: "mac", AC_TARGET_CPU: "arm64", GN_OUT_CONFIGS: "PGO", AC_PGO_PHASE: "3", AC_PGO_DATA: "" } });
  assert.equal(bad.status, 64);
  assert.match(bad.stderr, /AC_PGO_PHASE must be 1 \(instrumented\) or 2/);
});

test("--out-dir never names another target's release out dir, PGO or not", (t) => {
  for (const name of ["Release_GN_x64", "out/Release_GN_x64", "Release_GN_linux_arm64", "release_gn_x64", "RELEASE_GN_X64"]) {
    const r = run(t, ["--out-dir", name, "--print-args"]);
    assert.equal(r.status, 64, name);
    assert.match(r.stderr, /is another target's release out dir/, name);
  }
  for (const name of ["Release_GN_arm64", "release_gn_arm64"]) {
    const same = run(t, ["--out-dir", name, "--print-args"]);
    assert.equal(same.status, 0, same.stderr);
    assert.match(same.stderr, /args\.gn for out\/Release_GN_arm64 as gn_defines\.sh writes it/);
    const phased = run(t, ["--out-dir", name, "--pgo-phase", "1", "--print-args"]);
    assert.equal(phased.status, 64, name);
  }
  const x64 = run(t, ["--out-dir", "Release_GN_x64", "--print-args"], { env: { AC_TARGET_CPU: "x64" } });
  assert.equal(x64.status, 0, x64.stderr);
  assert.deepEqual(values(x64.args, "target_cpu"), ['target_cpu="x64"']);
});

test("--out-dir names one directory under out/, never a path out of it", (t) => {
  for (const name of ["..", "../evil", "out/../Release_GN_arm64", "a/b", "/abs/out", ".hidden", "PGO..x", "-dash", "sp ace", "out/"]) {
    const r = run(t, ["--out-dir", name, "--print-args"]);
    assert.equal(r.status, 64, name);
    assert.match(r.stderr, /--out-dir names one directory under out\/|--out-dir needs a value/, name);
  }
});

test("phase 2 needs an existing, non-empty, indexed profile, quoted as an absolute path", (t) => {
  const missing = run(t, ["--out-dir", "PGO_Optimized_arm64", "--pgo-phase", "2", "--print-args"]);
  assert.equal(missing.status, 64);
  assert.match(missing.stderr, /--pgo-phase 2 needs --pgo-data/);
  const nowhere = run(t, ["--out-dir", "PGO_Optimized_arm64", "--pgo-phase", "2", "--pgo-data", "/no/such/dir/ardia.profdata", "--print-args"]);
  assert.equal(nowhere.status, 64);
  assert.match(nowhere.stderr, /no such file/);
  const cases = [["absent.profdata", null, /no such file/], ["empty.profdata", "", /is empty/], ["raw.profdata", RAW, /isn't an indexed profile/],
    ["text.profdata", "not a profile at all", /isn't an indexed profile/]];
  for (const [name, bytes, message] of cases) {
    const path = bytes === null ? join(t.scratch.dir, name) : file(t, name, bytes);
    const r = run(t, ["--out-dir", "PGO_Optimized_arm64", "--pgo-phase", "2", "--pgo-data", path, "--print-args"]);
    assert.equal(r.status, 64, name);
    assert.match(r.stderr, message, name);
    assert.equal(r.stdout, "", name);
  }
  file(t, "pgo/ardia.profdata", INDEXED);
  const relative = run(t, ["--out-dir", "PGO_Optimized_arm64", "--pgo-phase", "2", "--pgo-data", "pgo/ardia.profdata", "--print-args"]);
  assert.equal(relative.status, 0, relative.stderr);
  assert.deepEqual(values(relative.args, "chrome_pgo_phase"), ["chrome_pgo_phase=2"]);
  const [path] = values(relative.args, "pgo_data_path");
  assert.match(path, /^pgo_data_path="\/.*\/pgo\/ardia\.profdata"$/);
  assert.doesNotMatch(path, /\/\.\.?\//);
  const quoted = file(t, 'we"ird.profdata', INDEXED);
  const q = run(t, ["--out-dir", "PGO_Optimized_arm64", "--pgo-phase", "2", "--pgo-data", quoted, "--print-args"]);
  assert.equal(q.status, 64);
  assert.match(q.stderr, /can't hold a quote/);
});

test("--pgo-data only goes with phase 2, and the phase is 1 or 2", (t) => {
  const data = file(t, "ardia.profdata", INDEXED);
  for (const args of [["--pgo-data", data], ["--out-dir", "PGO_Instrument_arm64", "--pgo-phase", "1", "--pgo-data", data]]) {
    const r = run(t, [...args, "--print-args"]);
    assert.equal(r.status, 64);
    assert.match(r.stderr, /--pgo-data goes with --pgo-phase 2/);
  }
  for (const phase of ["0", "3", "one"]) {
    const r = run(t, ["--out-dir", "PGO_X", "--pgo-phase", phase, "--print-args"]);
    assert.equal(r.status, 64);
    assert.match(r.stderr, /--pgo-phase is 1 \(instrumented\) or 2/);
  }
  for (const flag of ["--out-dir", "--pgo-phase", "--pgo-data"]) {
    const r = run(t, [flag]);
    assert.equal(r.status, 64);
    assert.match(r.stderr, new RegExp(`${flag} needs a value`));
  }
});

test("a second out dir that is a symlink, or a new one without room, is refused before the lock", (t) => {
  const { dir } = t.scratch ?? (t.scratch = scratch(t));
  const out = join(dir, "src/out");
  mkdirSync(join(out, "Release_GN_arm64"), { recursive: true });
  symlinkSync("Release_GN_arm64", join(out, "PGO_Instrument_arm64"));
  const linked = run(t, ["--out-dir", "PGO_Instrument_arm64", "--pgo-phase", "1", "--print-args"]);
  assert.equal(linked.status, 64);
  assert.match(linked.stderr, /is a symlink: refusing to write through it/);
  writeFileSync(join(out, "PGO_File"), "");
  const notDir = run(t, ["--out-dir", "PGO_File", "--pgo-phase", "1", "--print-args"]);
  assert.equal(notDir.status, 64);
  assert.match(notDir.stderr, /isn't a directory/);
  const full = run(t, ["--out-dir", "PGO_New_arm64", "--pgo-phase", "1", "--print-args"], { env: { AC_ENGINE_BUILD_MIN_FREE_GB: "999999" } });
  assert.equal(full.status, 64);
  assert.match(full.stderr, /GB free under .*a new out dir needs 999999/);
  const roomy = run(t, ["--out-dir", "PGO_New_arm64", "--pgo-phase", "1", "--print-args"], { env: { AC_ENGINE_BUILD_MIN_FREE_GB: "0" } });
  assert.equal(roomy.status, 0, roomy.stderr);
  mkdirSync(join(out, "PGO_Existing_arm64"));
  writeFileSync(join(out, "PGO_Existing_arm64/.ardia-engine-build"), "");
  const existing = run(t, ["--out-dir", "PGO_Existing_arm64", "--pgo-phase", "1", "--print-args"], { env: { AC_ENGINE_BUILD_MIN_FREE_GB: "999999" } });
  assert.equal(existing.status, 0, existing.stderr);
  mkdirSync(join(out, "Someone_Else"));
  writeFileSync(join(out, "Someone_Else/args.gn"), "is_debug=true\n");
  for (const phase of [[], ["--pgo-phase", "1"]]) {
    const foreign = run(t, ["--out-dir", "Someone_Else", ...phase, "--print-args"]);
    assert.equal(foreign.status, 64);
    assert.match(foreign.stderr, /already exists and engine-build --out-dir didn't make it/);
  }
  assert.deepEqual(readdirSync(out).sort(), ["PGO_Existing_arm64", "PGO_File", "PGO_Instrument_arm64", "Release_GN_arm64", "Someone_Else"]);
});

test("an option's value can't be another option, so --print-args is never swallowed", (t) => {
  const data = file(t, "ardia.profdata", INDEXED);
  for (const args of [["--out-dir", "PGO_X", "--pgo-phase", "2", "--pgo-data", "--print-args", "--pgo-data", data], ["--out-dir", "--print-args"], ["--pgo-phase", "--dry-run"]]) {
    const r = run(t, args);
    assert.equal(r.status, 64, args.join(" "));
    assert.match(r.stderr, /needs a value/);
    assert.doesNotMatch(r.stderr, /taking the chromium lock/);
  }
  const dashed = file(t, "-dash.profdata", INDEXED);
  const ok = run(t, ["--out-dir", "PGO_X", "--pgo-phase", "2", "--pgo-data", "./-dash.profdata", "--print-args"]);
  assert.equal(ok.status, 0, ok.stderr);
  assert.ok(values(ok.args, "pgo_data_path")[0].endsWith(`/-dash.profdata"`), dashed);
});

test("a --pgo-data folder that can't be entered stops engine-build instead of checking another path", { skip: process.getuid?.() === 0 && "root enters any folder" }, (t) => {
  const data = file(t, "locked/ardia.profdata", INDEXED);
  const folder = dirname(data);
  spawnSync("chmod", ["000", folder]);
  const r = run(t, ["--out-dir", "PGO_X", "--pgo-phase", "2", "--pgo-data", data, "--print-args"]);
  spawnSync("chmod", ["755", folder]);
  assert.equal(r.status, 64);
  assert.match(r.stderr, /--pgo-data: no such file, or its folder can't be entered/);
});

test("AC_ENGINE_BUILD_MIN_FREE_GB is a bounded decimal", (t) => {
  const { dir } = t.scratch ?? (t.scratch = scratch(t));
  mkdirSync(join(dir, "src/out/Release_GN_arm64"), { recursive: true });
  for (const value of ["08", "18446744073709551616", "1e3", "-1", ""]) {
    const r = run(t, ["--out-dir", "PGO_New", "--pgo-phase", "1", "--print-args"], { env: { AC_ENGINE_BUILD_MIN_FREE_GB: value } });
    assert.equal(r.status, 64, value);
    assert.match(r.stderr, /AC_ENGINE_BUILD_MIN_FREE_GB takes whole gigabytes from 0 to 999999/, value);
  }
  assert.equal(run(t, ["--out-dir", "PGO_New", "--pgo-phase", "1", "--print-args"], { env: { AC_ENGINE_BUILD_MIN_FREE_GB: "0" } }).status, 0);
});

test("a marked out dir whose args.gn isn't a regular file is refused", (t) => {
  const { dir } = t.scratch ?? (t.scratch = scratch(t));
  const target = join(dir, "src/out/PGO_X");
  mkdirSync(join(target, "args.gn"), { recursive: true });
  writeFileSync(join(target, ".ardia-engine-build"), "");
  const r = run(t, ["--out-dir", "PGO_X", "--pgo-phase", "1", "--print-args"]);
  assert.equal(r.status, 64);
  assert.match(r.stderr, /args\.gn isn't a regular file/);
});

test("--print-args for the release out dir says when the args.gn already there differs", (t) => {
  const { dir } = t.scratch ?? (t.scratch = scratch(t));
  const release = join(dir, "src/out/Release_GN_arm64");
  mkdirSync(release, { recursive: true });
  const expected = run(t, ["--print-args"]).stdout;
  writeFileSync(join(release, "args.gn"), expected);
  assert.match(run(t, ["--print-args"]).stderr, /matches out\/Release_GN_arm64\/args\.gn/);
  writeFileSync(join(release, "args.gn"), expected + "use_local_hack=true\n");
  const drifted = run(t, ["--print-args"]);
  assert.equal(drifted.status, 0);
  assert.equal(drifted.stdout, expected);
  assert.match(drifted.stderr, /out\/Release_GN_arm64\/args\.gn differs from these/);
});

test("--help documents the PGO, --synced, and --write-args options", () => {
  const r = spawnSync("bash", [engineBuild, "--help"], { encoding: "utf8" });
  assert.equal(r.status, 0);
  for (const flag of ["--out-dir NAME", "--pgo-phase 1", "--pgo-phase 2", "--print-args", "--synced", "--write-args", "Release_GN_*"]) {
    assert.ok(r.stdout.includes(flag), flag);
  }
});

test("--synced skips apply.sh and --write-args updates release args.gn only when bytes differ", (t) => {
  const { dir, env } = t.scratch ?? (t.scratch = scratch(t));
  const cb = join(dir, "cb");
  const src = join(cb, "chromium_git/chromium/src");
  const release = join(src, "out/Release_GN_arm64");
  const gnDir = join(src, "buildtools/mac");
  const depot = join(cb, "depot_tools");
  const fakeBin = join(dir, "bin");
  const calls = join(dir, "calls.log");
  mkdirSync(release, { recursive: true });
  mkdirSync(gnDir, { recursive: true });
  mkdirSync(depot, { recursive: true });
  mkdirSync(fakeBin, { recursive: true });
  mkdirSync(join(src, "components/neterror/resources/game"), { recursive: true });
  writeFileSync(join(gnDir, "gn"), `#!/bin/sh\necho "gn $*" >> "${calls}"\n`, { mode: 0o755 });
  writeFileSync(join(depot, "autoninja"), `#!/bin/sh\necho "autoninja $*" >> "${calls}"\necho "Build Succeeded"\n`, { mode: 0o755 });
  writeFileSync(join(fakeBin, "sysctl"), '#!/bin/sh\ncase "$2" in hw.memsize) echo 34359738368 ;; hw.ncpu) echo 8 ;; esac\n', { mode: 0o755 });
  writeFileSync(join(fakeBin, "stat"), '#!/bin/sh\nif [ "$1" = "-f" ] && [ "$2" = "%l" ]; then echo 1; else exec /usr/bin/stat "$@"; fi\n', { mode: 0o755 });
  chmodSync(join(gnDir, "gn"), 0o755);
  chmodSync(join(depot, "autoninja"), 0o755);
  chmodSync(join(fakeBin, "sysctl"), 0o755);
  chmodSync(join(fakeBin, "stat"), 0o755);

  const extra = { AC_CHROMIUM_BUILD: cb, CHROMIUM_SRC: src, AC_ENGINE_BUILD_LOCKED: "1", PATH: `${fakeBin}:${env.PATH}` };
  const first = run(t, ["--synced", "--write-args", "--dry-run"], { env: extra });
  assert.equal(first.status, 0, first.stderr);
  assert.match(first.stderr, /wrote out\/Release_GN_arm64\/args\.gn/);
  assert.doesNotMatch(first.stderr, /apply\.sh|sync_tree\.py/);
  assert.match(first.stderr, /offline-game-pipeline\/inline\.py/);
  assert.equal(existsSync(join(release, ".ardia-engine-build")), false);
  const argsPath = join(release, "args.gn");
  const expected = run(t, ["--print-args"], { env: extra }).stdout;
  assert.equal(readFileSync(argsPath, "utf8"), expected);
  assert.deepEqual(readFileSync(calls, "utf8").trim().split("\n"), [
    "gn gen -q out/Release_GN_arm64",
    "autoninja -C out/Release_GN_arm64 -n --quiet=false chrome_framework",
  ]);

  const past = new Date("2025-01-02T03:04:05.000Z");
  utimesSync(argsPath, past, past);
  const beforeMtime = statSync(argsPath).mtimeMs;
  const second = run(t, ["--synced", "--write-args", "--dry-run"], { env: extra });
  assert.equal(second.status, 0, second.stderr);
  assert.match(second.stderr, /out\/Release_GN_arm64\/args\.gn unchanged/);
  assert.equal(statSync(argsPath).mtimeMs, beforeMtime);
});
