import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..", "..");
const lib = path.join(here, "cargo-path.sh");
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "cargo-path-")));
test.after(() => fs.rmSync(root, { recursive: true, force: true }));

const HOST_TOOLS = ["bash", "sh", "env", "dirname", "basename", "sed", "awk", "cat", "cut", "tr", "head", "tail", "grep", "sort", "find", "stat", "date", "mkdir", "rm", "mv", "cp", "ls", "mktemp", "git", "python3", "shasum", "sha256sum", "perl", "flock", "lockf", "sleep", "readlink", "touch", "chmod", "wc", "xargs", "tee", "uname", "id", "ps", "kill"];
const RUST_TOOLS = ["cargo", "rustc", "rustup"];
let serial = 0;

function fresh(name) {
  const dir = path.join(root, `${name}-${serial++}`);
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}

function fakeRust(dir) {
  fs.mkdirSync(dir, { recursive: true });
  for (const tool of RUST_TOOLS) {
    fs.writeFileSync(path.join(dir, tool), `#!/bin/bash\nprintf '%s %s\\n' ${tool} "$*" >>"$RUST_LOG"\n[ "$1" = --version ] && echo "${tool} 1.0.0 (fake)"\nexit 0\n`, { mode: 0o755 });
  }
  return dir;
}

function hostTools(dir, overrides = {}) {
  fs.mkdirSync(dir, { recursive: true });
  for (const tool of HOST_TOOLS.filter((name) => !(name in overrides))) {
    const found = spawnSync("/bin/sh", ["-c", 'command -v "$1"', "sh", tool], { encoding: "utf8" }).stdout.trim();
    if (found.startsWith("/")) fs.symlinkSync(found, path.join(dir, tool));
  }
  for (const [tool, body] of Object.entries(overrides)) fs.writeFileSync(path.join(dir, tool), `#!/bin/bash\n${body}\n`, { mode: 0o755 });
  return dir;
}

function sandbox(name, { rustIn = "brew", overrides } = {}) {
  const base = fresh(name);
  const home = path.join(base, "home");
  const brew = path.join(base, "brew");
  fs.mkdirSync(home, { recursive: true });
  const rust = fakeRust(rustIn === "brew" ? path.join(brew, "opt", "rustup", "bin") : path.join(base, "cargo-home", "bin"));
  const env = {
    HOME: home,
    HOMEBREW_PREFIX: brew,
    PATH: hostTools(path.join(base, "tools"), overrides),
    RUST_LOG: path.join(base, "rust.log"),
    TMPDIR: path.join(base, "tmp"),
    LANG: "C",
  };
  if (rustIn === "cargo-home") env.CARGO_HOME = path.join(base, "cargo-home");
  fs.mkdirSync(env.TMPDIR, { recursive: true });
  return { base, env, rust, calls: () => (fs.existsSync(env.RUST_LOG) ? fs.readFileSync(env.RUST_LOG, "utf8") : "") };
}

function run(script, args, env, cwd = repo) {
  return spawnSync(path.join(repo, script), args, { cwd, env, encoding: "utf8", timeout: 60_000 });
}

test("ardia_cargo_on_path adds Homebrew's keg-only rustup for each tool PATH lacks, and leaves a PATH that has them alone", () => {
  const { env, rust } = sandbox("helper");
  const probe = (wanted, extra = {}) => spawnSync("/bin/bash", ["-c", '. "$1"; shift; ardia_cargo_on_path "$@"; printf %s "$PATH"', "bash", lib, ...wanted], { env: { ...env, ...extra }, encoding: "utf8" }).stdout;
  assert.equal(probe([]), `${env.PATH}:${rust}`);
  assert.equal(probe(["rustup"]), `${env.PATH}:${rust}`);
  assert.equal(probe(["cargo", "rustc", "rustup"]), `${env.PATH}:${rust}`, "one folder is added once");
  const own = fakeRust(path.join(path.dirname(env.PATH), "own-bin"));
  assert.equal(probe(["cargo", "rustup"], { PATH: `${own}:${env.PATH}` }), `${own}:${env.PATH}`);
  const dirs = spawnSync("/bin/bash", ["-c", '. "$1" && rust_tool_dirs rustc', "bash", lib], { env, encoding: "utf8" }).stdout.trim().split("\n");
  assert.equal(dirs[0], rust);
});

test("a cargo already on PATH keeps winning when only rustup comes from a fallback folder", () => {
  const { env, rust } = sandbox("mixed", { rustIn: "cargo-home" });
  const custom = path.join(path.dirname(env.PATH), "custom-bin");
  fs.mkdirSync(custom, { recursive: true });
  fs.writeFileSync(path.join(custom, "cargo"), "#!/bin/bash\necho custom-cargo\n", { mode: 0o755 });
  const result = spawnSync("/bin/bash", ["-c", '. "$1" && ardia_cargo_on_path cargo rustup && command -v cargo rustup', "bash", lib], { env: { ...env, PATH: `${custom}:${env.PATH}` }, encoding: "utf8" });
  assert.deepEqual(result.stdout.trim().split("\n"), [path.join(custom, "cargo"), path.join(rust, "rustup")]);
});

test("ardia_cargo_on_path takes cargo from a custom CARGO_HOME before Homebrew", () => {
  const { env, rust } = sandbox("custom", { rustIn: "cargo-home" });
  fakeRust(path.join(env.HOMEBREW_PREFIX, "opt", "rustup", "bin"));
  const out = spawnSync("/bin/bash", ["-c", '. "$1" && ardia_cargo_on_path cargo rustup && command -v cargo rustup', "bash", lib], { env, encoding: "utf8" }).stdout.trim().split("\n");
  assert.deepEqual(out, [path.join(rust, "cargo"), path.join(rust, "rustup")]);
});

test("ardia_cargo_on_path survives set -euo pipefail with several candidate folders", () => {
  const { env, rust } = sandbox("strict", { rustIn: "cargo-home" });
  fakeRust(path.join(env.HOME, ".cargo", "bin"));
  fakeRust(path.join(env.HOMEBREW_PREFIX, "opt", "rustup", "bin"));
  const result = spawnSync("/bin/bash", ["-c", 'set -euo pipefail; . "$1"; ardia_cargo_on_path cargo rustc rustup; command -v cargo', "bash", lib], { env, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), path.join(rust, "cargo"));
});

for (const rustIn of ["brew", "cargo-home"]) {
  const where = rustIn === "brew" ? "Homebrew's keg-only rustup" : "a custom CARGO_HOME";
  test(`scripts/linux/update-verify.sh finds cargo and rustup in ${where}`, () => {
    const { env, base, calls } = sandbox(`update-verify-${rustIn}`, { rustIn });
    const result = run("scripts/linux/update-verify.sh", ["--cpu", "x64"], { ...env, CARGO_TARGET_DIR: path.join(base, "target") });
    assert.doesNotMatch(result.stderr, /is required/);
    assert.match(calls(), /^rustup target add x86_64-unknown-linux-musl$/m);
    assert.match(calls(), /^cargo build --locked --release --quiet -p ardia-update-verify --target x86_64-unknown-linux-musl$/m);
  });

  test(`scripts/phonon/build-phonon-android finds rustup in ${where}`, () => {
    const { env, base } = sandbox(`phonon-${rustIn}`, { rustIn, overrides: { uname: "echo Linux" } });
    const result = run("scripts/phonon/build-phonon-android", [], { ...env, ARDIA_PHONON_CACHE: path.join(base, "cache"), ANDROID_HOME: path.join(base, "sdk") });
    assert.notEqual(result.status, 0);
    assert.doesNotMatch(result.stderr, /rustup is missing/);
    assert.match(result.stderr, /no NDK 27\.1\.12297006/, "it gets past the rustup lookup to the NDK one");
  });

  test(`scripts/mobile/build-core.sh finds rustc in ${where} for --check and the build`, () => {
    const { env, calls } = sandbox(`build-core-${rustIn}`, { rustIn });
    const checked = run("scripts/mobile/build-core.sh", ["--check"], env);
    assert.doesNotMatch(checked.stdout, /without rustc and git/);
    assert.match(checked.stdout, /mobile core (?:isn't built|is up to date)|older than the Rust sources/);
    const hashed = run("scripts/mobile/build-core.sh", ["--print-hash"], env);
    assert.equal(hashed.status, 0, hashed.stderr);
    assert.match(hashed.stdout.trim(), /^[0-9a-f]{64}$/);
    assert.match(calls(), /^rustc --version$/m);
  });

  test(`scripts/mobile/build-android-core.sh finds cargo in ${where}`, () => {
    const { env, calls } = sandbox(`build-android-core-${rustIn}`, { rustIn });
    const result = run("scripts/mobile/build-android-core.sh", ["--check", "--abi", "arm64-v8a"], env);
    assert.doesNotMatch(result.stderr, /command not found/);
    assert.match(calls(), /^cargo tree --locked -p ardia-mobile/m);
  });

  test(`packages/core-rs/scripts/build-xcframework.sh finds rustup and cargo in ${where}`, { skip: process.platform !== "darwin" && "the XCFramework builds on macOS" }, () => {
    const { env, base, calls } = sandbox(`xcframework-${rustIn}`, { rustIn });
    const result = run("packages/core-rs/scripts/build-xcframework.sh", ["--force"], { ...env, ARDIA_CORE_RS_XCFRAMEWORK: path.join(base, "out", "ArdiaCoreRS.xcframework"), CARGO_TARGET_DIR: path.join(base, "target"), RUST_TOOLCHAIN_RETRY_DELAYS: "" });
    assert.doesNotMatch(result.stderr, /rustup isn't installed/);
    assert.match(calls(), /^rustup toolchain install --profile minimal --no-self-update$/m);
    assert.match(calls(), /^cargo rustc --release --locked -p ardia-apple-ffi --lib --target aarch64-apple-darwin --crate-type staticlib$/m);
  });
}

function homeOnlyCargoLookups(name, text) {
  if (name === "scripts/lib/cargo-path.sh") return [];
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => !/^(?:#|\/\/)/.test(line) && /\.cargo\}?\/bin/.test(line) && !/opt\/rustup\/bin|command -v sccache/.test(line))
    .map((line) => `${name}: ${line}`);
}

test("the lookup checker flags every way a script reached for ~/.cargo/bin alone", () => {
  const shapes = [
    'command -v rustup >/dev/null || [ ! -x "$HOME/.cargo/bin/rustup" ] || PATH="$HOME/.cargo/bin:$PATH"',
    'PATH="$PATH:$HOME/.cargo/bin"',
    'for bin in "${CARGO_HOME:-$HOME/.cargo}/bin" "$HOME/.cargo/bin"; do',
    '[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"',
  ];
  for (const shape of shapes) assert.equal(homeOnlyCargoLookups("scripts/x.sh", shape).length, 1, shape);
  const fine = [
    '. "$root/scripts/lib/cargo-path.sh"',
    'export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"',
    'wrapper=$(PATH="$PATH:$HOME/.cargo/bin:/opt/homebrew/bin"; command -v sccache 2>/dev/null || true)',
    "# cargo is found in ~/.cargo/bin or Homebrew's rustup",
  ];
  for (const shape of fine) assert.deepEqual(homeOnlyCargoLookups("scripts/x.sh", shape), [], shape);
});

test("scripts find cargo and rustup through scripts/lib/cargo-path.sh, never in ~/.cargo/bin alone", () => {
  const known = new Set(["scripts/ci/rustup.sh"]);
  const dirs = ["scripts", ...["apps", "packages"].flatMap((top) => fs.readdirSync(path.join(repo, top)).map((name) => `${top}/${name}/scripts`))].filter((dir) => fs.existsSync(path.join(repo, dir)));
  const offenders = [];
  for (const dir of dirs) {
    for (const entry of fs.readdirSync(path.join(repo, dir), { recursive: true }).map(String)) {
      const name = `${dir}/${entry}`;
      if (/(?:^|\/)node_modules\//.test(name) || /\.test\.[cm]?[jt]s$/.test(name) || known.has(name)) continue;
      const file = path.join(repo, name);
      if (!fs.statSync(file).isFile()) continue;
      offenders.push(...homeOnlyCargoLookups(name, fs.readFileSync(file, "utf8")));
    }
  }
  assert.deepEqual(offenders, [], "source scripts/lib/cargo-path.sh and call ardia_cargo_on_path with the tools the script needs");
  for (const name of known) assert.ok(fs.existsSync(path.join(repo, name)), `${name} is gone; drop it from the baseline`);
});
