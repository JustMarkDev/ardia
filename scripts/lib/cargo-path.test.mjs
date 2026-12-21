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

const HOST_TOOLS = ["bash", "sh", "env", "dirname", "basename", "sed", "awk", "cat", "cut", "tr", "head", "tail", "grep", "sort", "find", "stat", "date", "mkdir", "rm", "mv", "cp", "ls", "mktemp", "git", "python3", "shasum", "sha256sum", "perl", "flock", "lockf", "sleep", "readlink", "touch", "chmod", "wc", "xargs", "tee", "uname", "id", "ps", "kill", "du", "pwd"];
const RUST_TOOLS = ["cargo", "rustc", "rustup"];
let serial = 0;

function fresh(name) {
  const dir = path.join(root, `${name}-${serial++}`);
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}

function fakeRust(dir, label = "") {
  fs.mkdirSync(dir, { recursive: true });
  for (const tool of RUST_TOOLS) {
    const which = tool === "rustup" ? '[ "$1" = which ] && echo "${FAKE_TOOLCHAIN_BIN:-${0%/*}}/$2"\n' : "";
    fs.writeFileSync(path.join(dir, tool), `#!/bin/bash\nprintf '%s %s\\n' ${label}${tool} "$*" >>"$RUST_LOG"\n[ "$1" = --version ] && echo "${tool} 1.0.0 (fake)"\n${which}exit 0\n`, { mode: 0o755 });
  }
  return dir;
}

function hostTools(dir, overrides = {}) {
  fs.mkdirSync(dir, { recursive: true });
  for (const tool of HOST_TOOLS.filter((name) => !(name in overrides))) {
    const found = spawnSync("/bin/sh", ["-c", 'command -v "$1"', "sh", tool], { encoding: "utf8" }).stdout.trim();
    if (found.startsWith("/")) fs.symlinkSync(found, path.join(dir, tool));
  }
  for (const [tool, body] of Object.entries(overrides)) fs.writeFileSync(path.join(dir, tool), fakeTool(body), { mode: 0o755 });
  return dir;
}

function fakeTool(body) {
  return `#!/bin/bash\n[ -p /dev/stdin ] && cat >/dev/null\n${body}\n`;
}

function ended(result, status, stderr = null) {
  const detail = `exited ${result.status ?? `on ${result.signal}`}${result.error ? ` (${result.error.message})` : ""}, expected ${status}\nstderr:\n${result.stderr}\nstdout:\n${result.stdout}`;
  assert.equal(result.status, status, detail);
  if (stderr) assert.match(result.stderr, stderr, detail);
  return result;
}

function sandbox(name, { rustIn = "brew", overrides } = {}) {
  const base = fresh(name);
  const home = path.join(base, "home");
  const brew = path.join(base, "brew");
  fs.mkdirSync(home, { recursive: true });
  const rust = fakeRust(rustIn === "brew" ? path.join(brew, "opt", "rustup", "bin") : rustIn === "none" ? path.join(base, "unused-bin") : path.join(base, "cargo-home", "bin"));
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

test("a fake host tool drains the pipe it reads, so a script's pipefail pipeline into it never dies of SIGPIPE", () => {
  const tools = hostTools(fresh("drain"), { sha256sum: 'echo "pinned  -"' });
  const piped = spawnSync("/bin/bash", ["--norc", "-c", "set -euo pipefail; digest=$(head -c 1048576 /dev/zero | sha256sum | cut -c1-6); echo \"$digest\""], { env: { PATH: tools, LANG: "C" }, encoding: "utf8" });
  ended(piped, 0);
  assert.equal(piped.stdout, "pinned\n");
  const bare = spawnSync("/bin/bash", ["--norc", "-c", 'set -euo pipefail; [ "$(sha256sum file)" = "pinned  -" ]'], { env: { PATH: tools, LANG: "C" }, encoding: "utf8", input: "" });
  ended(bare, 0);
});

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
    const result = ended(run("scripts/linux/update-verify.sh", ["--cpu", "x64"], { ...env, CARGO_TARGET_DIR: path.join(base, "target") }), 1, /cargo built no /);
    assert.doesNotMatch(result.stderr, /is required/);
    assert.match(calls(), /^rustup target add x86_64-unknown-linux-musl$/m);
    assert.match(calls(), /^cargo build --locked --release --quiet -p ardia-update-verify --target x86_64-unknown-linux-musl$/m);
  });

  test(`scripts/phonon/build-phonon-android finds rustup in ${where}`, () => {
    const { env, base } = sandbox(`phonon-${rustIn}`, { rustIn, overrides: { uname: "echo Linux" } });
    const result = ended(run("scripts/phonon/build-phonon-android", [], { ...env, ARDIA_PHONON_CACHE: path.join(base, "cache"), ANDROID_HOME: path.join(base, "sdk") }), 1, /no NDK 27\.1\.12297006/);
    assert.doesNotMatch(result.stderr, /rustup is missing/);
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
    const result = ended(run("scripts/mobile/build-android-core.sh", ["--check", "--abi", "arm64-v8a"], env), 1, /cargo tree listed no local crates for ardia-mobile/);
    assert.doesNotMatch(result.stderr, /command not found/);
    assert.match(calls(), /^cargo tree --locked -p ardia-mobile/m);
  });

  test(`packages/core-rs/scripts/build-xcframework.sh finds rustup and cargo in ${where}`, { skip: process.platform !== "darwin" && "the XCFramework builds on macOS" }, () => {
    const { env, base, calls } = sandbox(`xcframework-${rustIn}`, { rustIn });
    const result = ended(run("packages/core-rs/scripts/build-xcframework.sh", ["--force"], { ...env, ARDIA_CORE_RS_XCFRAMEWORK: path.join(base, "out", "ArdiaCoreRS.xcframework"), CARGO_TARGET_DIR: path.join(base, "target"), RUST_TOOLCHAIN_RETRY_DELAYS: "" }), 127, /xcodebuild: command not found/);
    assert.doesNotMatch(result.stderr, /rustup isn't installed/);
    assert.match(calls(), /^rustup toolchain install --profile minimal --no-self-update$/m);
    assert.match(calls(), /^cargo rustc --release --locked -p ardia-apple-ffi --lib --target aarch64-apple-darwin --crate-type staticlib$/m);
  });
}

function homeOnlyCargoLookups(name, text) {
  if (name === "scripts/lib/cargo-path.sh") return [];
  const powershell = /\.ps1$/i.test(name);
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => !/^(?:#|\/\/)/.test(line) && /\.cargo\}?[\\/]bin/.test(line) && !/opt\/rustup\/bin|command -v sccache/.test(line) && !(powershell && /\$env:CARGO_HOME\b/.test(line)))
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
  const powershellShapes = [
    '$cargoBin = Join-Path $env:USERPROFILE ".cargo\\bin"',
    'if (Test-Path "$env:USERPROFILE\\.cargo\\bin") { $env:PATH = "$env:USERPROFILE\\.cargo\\bin;$env:PATH" }',
    'if ($env:CARGO_HOME) { $x = 1 }\n$env:PATH = "$HOME/.cargo/bin;$env:PATH"',
  ];
  for (const shape of powershellShapes) assert.equal(homeOnlyCargoLookups("scripts/x.ps1", shape).length, 1, shape);
  assert.equal(homeOnlyCargoLookups("scripts/x.sh", '$dirs = @((Join-Path $env:CARGO_HOME "bin"), (Join-Path $env:USERPROFILE ".cargo\\bin"))').length, 1, "CARGO_HOME alone doesn't excuse a bash lookup");
  const fine = [
    '. "$root/scripts/lib/cargo-path.sh"',
    'export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"',
    'wrapper=$(PATH="$PATH:$HOME/.cargo/bin:/opt/homebrew/bin"; command -v sccache 2>/dev/null || true)',
    "# cargo is found in ~/.cargo/bin or Homebrew's rustup",
  ];
  for (const shape of fine) assert.deepEqual(homeOnlyCargoLookups("scripts/x.sh", shape), [], shape);
  assert.deepEqual(homeOnlyCargoLookups("scripts/x.ps1", '$rustupDirs = @($(if ($env:CARGO_HOME) { Join-Path $env:CARGO_HOME "bin" }), $(if ($env:USERPROFILE) { Join-Path $env:USERPROFILE ".cargo\\bin" }))'), []);
});

test("scripts find cargo and rustup through scripts/lib/cargo-path.sh, never in ~/.cargo/bin alone", () => {
  const known = new Set(["scripts/ci/rustup.sh"]);
  const dirs = ["scripts", ...["apps", "packages"].flatMap((top) => fs.readdirSync(path.join(repo, top)).map((name) => `${top}/${name}/scripts`))].filter((dir) => fs.existsSync(path.join(repo, dir)));
  const offenders = [];
  for (const dir of dirs) {
    for (const entry of fs.readdirSync(path.join(repo, dir), { recursive: true }).map(String)) {
      const name = `${dir}/${entry}`;
      if (/(?:^|\/)node_modules\//.test(name) || /\.test\.(?:[cm]?[jt]s|ps1)$/.test(name) || known.has(name)) continue;
      const file = path.join(repo, name);
      if (!fs.statSync(file).isFile()) continue;
      offenders.push(...homeOnlyCargoLookups(name, fs.readFileSync(file, "utf8")));
    }
  }
  assert.deepEqual(offenders, [], "source scripts/lib/cargo-path.sh and call ardia_cargo_on_path with the tools the script needs");
  for (const name of known) assert.ok(fs.existsSync(path.join(repo, name)), `${name} is gone; drop it from the baseline`);
});

const GIT_ID = ["-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false"];

function miniRepo(name, { copy = [], write = {}, git = true } = {}) {
  const dir = fresh(name);
  for (const file of copy) {
    fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
    fs.copyFileSync(path.join(repo, file), path.join(dir, file));
  }
  for (const [file, body] of Object.entries(write)) {
    fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
    fs.writeFileSync(path.join(dir, file), body);
  }
  if (git) {
    for (const args of [["init", "-q"], ["add", "-A"], [...GIT_ID, "commit", "-qm", "base"]]) {
      const result = spawnSync("git", args, { cwd: dir, encoding: "utf8" });
      assert.equal(result.status, 0, result.stderr);
    }
  }
  return dir;
}

function touchHelper(dir) {
  fs.appendFileSync(path.join(dir, "scripts/lib/cargo-path.sh"), "\ntrue\n");
}

function runIn(dir, script, args, env) {
  return spawnSync(path.join(dir, script), args, { cwd: dir, env, encoding: "utf8", timeout: 60_000 });
}

test("apps/iphone/scripts/release-ios refuses to archive while scripts/lib/cargo-path.sh has uncommitted changes", () => {
  const { env } = sandbox("release-ios", { overrides: { uname: "echo Darwin", xcodebuild: "exit 0" } });
  const dir = miniRepo("release-ios-tree", { copy: ["apps/iphone/scripts/release-ios", "scripts/lib/releases.sh", "scripts/lib/cargo-path.sh", "version.env"] });
  touchHelper(dir);
  const result = runIn(dir, "apps/iphone/scripts/release-ios", ["1", "--unsigned"], env);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /the native tree has uncommitted changes, commit them first: scripts\/lib\/cargo-path\.sh/);
});

test("scripts/linux/release.sh refuses a release while scripts/lib/cargo-path.sh has uncommitted changes", () => {
  const { env } = sandbox("linux-release");
  const version = fs.readFileSync(path.join(repo, "version.env"), "utf8").match(/^ARDIA_VERSION=(.+)$/m)[1];
  const dir = miniRepo("linux-release-tree", {
    copy: ["scripts/linux/release.sh", "scripts/lib/releases.sh", "scripts/lib/cargo-path.sh", "version.env"],
    write: { [`apps/site/src/content/release-notes/${version}.md`]: "notes\n" },
  });
  touchHelper(dir);
  const result = runIn(dir, "scripts/linux/release.sh", [version, "--cpu", "x64"], env);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /^ M scripts\/lib\/cargo-path\.sh$/m);
  assert.match(result.stderr, /uncommitted changes in the release inputs/);
});

test("scripts/mobile/build-core.sh's inputs hash changes when scripts/lib/cargo-path.sh changes, committed or not", () => {
  const { env } = sandbox("build-core-digest");
  const dir = miniRepo("build-core-tree", { copy: ["scripts/mobile/build-core.sh", "scripts/lib/cargo-path.sh"] });
  const hash = () => {
    const result = runIn(dir, "scripts/mobile/build-core.sh", ["--print-hash"], env);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout.trim(), /^[0-9a-f]{64}$/);
    return result.stdout.trim();
  };
  const clean = hash();
  touchHelper(dir);
  const edited = hash();
  assert.notEqual(edited, clean, "an uncommitted helper change counts");
  assert.equal(spawnSync("git", [...GIT_ID, "commit", "-qam", "helper"], { cwd: dir }).status, 0);
  assert.notEqual(hash(), clean, "a committed helper change counts");
});

test("scripts/mobile/build-android-core.sh's source hash changes when scripts/lib/cargo-path.sh changes", () => {
  const { env, rust } = sandbox("android-digest");
  fs.writeFileSync(path.join(rust, "cargo"), '#!/bin/bash\n[ "$1" = tree ] && echo "ardia-mobile v0.1.0 ($PWD/crates/ardia-mobile)"\nexit 0\n', { mode: 0o755 });
  const dir = miniRepo("android-tree", {
    git: false,
    copy: ["scripts/mobile/build-android-core.sh", "scripts/lib/cargo-path.sh", "scripts/ci/rustup.sh", "packages/mobile-core/android/core.properties", "packages/mobile-core/android/uniffi.toml"],
    write: { "Cargo.toml": "", "Cargo.lock": "", "rust-toolchain.toml": "", "crates/ardia-mobile/src/lib.rs": "" },
  });
  const hash = () => {
    const result = runIn(dir, "scripts/mobile/build-android-core.sh", ["--print-hash"], env);
    assert.equal(result.status, 0, result.stderr);
    assert.match(result.stdout.trim(), /^[0-9a-f]{64}$/);
    return result.stdout.trim();
  };
  const clean = hash();
  touchHelper(dir);
  assert.notEqual(hash(), clean);
});

const MISSING_RUSTC_SCRIPTS = [
  { script: "scripts/mobile/build-core.sh", args: [["--print-hash"], []] },
  { script: "scripts/mobile/build-android-core.sh", args: [["--print-hash"], ["--check", "--abi", "arm64-v8a"]] },
];

test("the mobile core scripts stop with a clear error instead of hashing a rustc --version that failed", () => {
  for (const { script, args } of MISSING_RUSTC_SCRIPTS) {
    for (const argv of args) {
      const { env, rust } = sandbox("broken-rustc");
      fs.writeFileSync(path.join(rust, "rustc"), "#!/bin/bash\nexit 1\n", { mode: 0o755 });
      fs.writeFileSync(path.join(rust, "cargo"), '#!/bin/bash\n[ "$1" = tree ] && echo "ardia-mobile v0.1.0 ($PWD/crates/ardia-mobile)"\nexit 0\n', { mode: 0o755 });
      const result = run(script, argv, env);
      assert.notEqual(result.status, 0, `${script} ${argv.join(" ")}`);
      assert.equal(result.stdout.match(/[0-9a-f]{64}/), null, `${script} ${argv.join(" ")} printed a hash`);
      assert.match(result.stderr, /rustc --version failed/, `${script} ${argv.join(" ")}`);
    }
  }
});

const FALLBACK_RUSTC = ["/opt/homebrew/opt/rustup/bin/rustc", "/usr/local/opt/rustup/bin/rustc"].find((file) => fs.existsSync(file));

test("the mobile core scripts stop with a clear error when no rustc can be found", { skip: FALLBACK_RUSTC && `${FALLBACK_RUSTC} is a fallback the helper always searches` }, () => {
  for (const { script, args } of MISSING_RUSTC_SCRIPTS) {
    for (const argv of args) {
      const { env, base } = sandbox("missing-rustc", { rustIn: "none" });
      const cargoOnly = path.join(base, "cargo-only");
      fs.mkdirSync(cargoOnly);
      fs.writeFileSync(path.join(cargoOnly, "cargo"), '#!/bin/bash\n[ "$1" = tree ] && echo "ardia-mobile v0.1.0 ($PWD/crates/ardia-mobile)"\nexit 0\n', { mode: 0o755 });
      const result = run(script, argv, { ...env, PATH: `${env.PATH}:${cargoOnly}` });
      assert.notEqual(result.status, 0, `${script} ${argv.join(" ")}`);
      assert.equal(result.stdout.match(/[0-9a-f]{64}/), null, `${script} ${argv.join(" ")} printed a hash`);
      assert.match(result.stderr, /rustc isn't on PATH/, `${script} ${argv.join(" ")}`);
    }
  }
});

const XCFRAMEWORK_CRATES = ["ardia-crypto", "ardia-sync-core", "ardia-ffi", "ardia-import-core", "ardia-import-ffi", "ardia-apple-ffi"];
const FAKE_XCODEBUILD = 'while [ $# -gt 0 ]; do [ "$1" = -output ] && out=$2; shift; done\nfor slice in macos-arm64 ios-arm64 ios-arm64-simulator; do mkdir -p "$out/$slice"; echo lib >"$out/$slice/libardia_apple.a"; done';

function xcframeworkTree(name) {
  return miniRepo(name, {
    git: false,
    copy: ["packages/core-rs/scripts/build-xcframework.sh", "scripts/lib/cargo-path.sh", "scripts/ci/rustup.sh"],
    write: Object.fromEntries([
      ...["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", ".cargo/config.toml", "include/ardia_core.h", "include/ardia_import.h"].map((file) => [`packages/core-rs/${file}`, ""]),
      ...XCFRAMEWORK_CRATES.map((crate) => [`packages/core-rs/crates/${crate}/src/lib.rs`, ""]),
    ]),
  });
}

function xcframeworkEnv(env, base) {
  return { ...env, ARDIA_CORE_RS_LOCKED: "1", ARDIA_CORE_RS_XCFRAMEWORK: path.join(base, "out", "ArdiaCoreRS.xcframework"), CARGO_TARGET_DIR: path.join(base, "target"), RUST_TOOLCHAIN_RETRY_DELAYS: "" };
}

test("packages/core-rs/scripts/build-xcframework.sh rebuilds when scripts/lib/cargo-path.sh changes", () => {
  const { env, base } = sandbox("xcframework-digest", { overrides: { xcodebuild: FAKE_XCODEBUILD } });
  const dir = xcframeworkTree("xcframework-tree");
  const runEnv = xcframeworkEnv(env, base);
  const built = runIn(dir, "packages/core-rs/scripts/build-xcframework.sh", ["--force"], runEnv);
  assert.equal(built.status, 0, built.stderr);
  assert.equal(runIn(dir, "packages/core-rs/scripts/build-xcframework.sh", ["--check"], runEnv).status, 0, "current right after a build");
  touchHelper(dir);
  const checked = runIn(dir, "packages/core-rs/scripts/build-xcframework.sh", ["--check"], runEnv);
  assert.equal(checked.status, 1, checked.stdout);
  assert.match(checked.stdout, /needs a build/);
});

test("packages/core-rs/scripts/build-xcframework.sh builds with the pinned rustup toolchain over a standalone cargo earlier on PATH", () => {
  const { env, base, calls } = sandbox("xcframework-pinned", { overrides: { xcodebuild: FAKE_XCODEBUILD } });
  const toolchain = fakeRust(path.join(base, "rustup-home", "toolchains", "pinned", "bin"), "toolchain:");
  const standalone = path.join(base, "standalone-bin");
  fs.mkdirSync(standalone);
  for (const tool of ["cargo", "rustc"]) {
    fs.writeFileSync(path.join(standalone, tool), `#!/bin/bash\nprintf '%s %s\\n' standalone:${tool} "$*" >>"$RUST_LOG"\nexit 0\n`, { mode: 0o755 });
  }
  const dir = xcframeworkTree("xcframework-pinned-tree");
  const result = runIn(dir, "packages/core-rs/scripts/build-xcframework.sh", ["--force"], { ...xcframeworkEnv(env, base), PATH: `${standalone}:${env.PATH}`, FAKE_TOOLCHAIN_BIN: toolchain });
  assert.equal(result.status, 0, result.stderr);
  assert.doesNotMatch(calls(), /^standalone:/m);
  assert.match(calls(), /^toolchain:cargo rustc --release --locked -p ardia-apple-ffi --lib --target aarch64-apple-darwin --crate-type staticlib$/m);
});

function standaloneAhead(env, base) {
  const standalone = path.join(base, "standalone-bin");
  fs.mkdirSync(standalone, { recursive: true });
  for (const tool of ["cargo", "rustc"]) {
    fs.writeFileSync(path.join(standalone, tool), `#!/bin/bash\nprintf '%s %s\\n' standalone:${tool} "$*" >>"$RUST_LOG"\n[ "$1" = --version ] && echo "${tool} 0.0.0 (standalone)"\nexit 0\n`, { mode: 0o755 });
  }
  return `${standalone}:${env.PATH}`;
}

function pinnedToolchain(base) {
  const bin = fakeRust(path.join(base, "rustup-home", "toolchains", "pinned", "bin"), "toolchain:");
  fs.rmSync(path.join(bin, "rustup"));
  fs.writeFileSync(path.join(bin, "cargo"), `#!/bin/bash\nprintf '%s %s\\n' toolchain:cargo "$*" >>"$RUST_LOG"\n[ "$1" = tree ] && echo "ardia-mobile v0.1.0 ($PWD/crates/ardia-mobile)"\nexit 0\n`, { mode: 0o755 });
  return bin;
}

function fakeNdk(dir, version, hostTag) {
  fs.mkdirSync(path.join(dir, "toolchains", "llvm", "prebuilt", hostTag, "bin"), { recursive: true });
  fs.writeFileSync(path.join(dir, "source.properties"), `Pkg.Revision = ${version}\n`);
  fs.writeFileSync(path.join(dir, "toolchains", "llvm", "prebuilt", hostTag, "bin", "clang"), "#!/bin/bash\nexit 0\n", { mode: 0o755 });
  return dir;
}

test("scripts/mobile/build-android-core.sh hashes and builds with the pinned rustup toolchain over a standalone cargo earlier on PATH", () => {
  const { env, base, calls } = sandbox("android-pinned");
  const toolchain = pinnedToolchain(base);
  const dir = miniRepo("android-pinned-tree", {
    git: false,
    copy: ["scripts/mobile/build-android-core.sh", "scripts/lib/cargo-path.sh", "scripts/ci/rustup.sh", "packages/mobile-core/android/core.properties", "packages/mobile-core/android/uniffi.toml"],
    write: { "Cargo.toml": "", "Cargo.lock": "", "rust-toolchain.toml": "", "crates/ardia-mobile/src/lib.rs": "" },
  });
  const ndkVersion = fs.readFileSync(path.join(dir, "packages/mobile-core/android/core.properties"), "utf8").match(/^ndkVersion=(.+)$/m)[1];
  const ndk = fakeNdk(path.join(base, "ndk", ndkVersion), ndkVersion, process.platform === "darwin" ? "darwin-x86_64" : "linux-x86_64");
  const runEnv = { ...env, PATH: standaloneAhead(env, base), FAKE_TOOLCHAIN_BIN: toolchain, CARGO_TARGET_DIR: path.join(base, "target"), RUST_TOOLCHAIN_RETRY_DELAYS: "" };
  const hashed = runIn(dir, "scripts/mobile/build-android-core.sh", ["--print-hash"], runEnv);
  assert.equal(hashed.status, 0, hashed.stderr);
  ended(runIn(dir, "scripts/mobile/build-android-core.sh", ["--abi", "arm64-v8a", "--ndk", ndk], runEnv), 1, /^cp: .*No such file or directory$/m);
  assert.doesNotMatch(calls(), /^standalone:/m);
  assert.match(calls(), /^rustup toolchain install --profile minimal --no-self-update$/m);
  assert.match(calls(), /^toolchain:rustc --version$/m);
  assert.match(calls(), /^rustup target add aarch64-linux-android$/m);
  assert.match(calls(), /^toolchain:cargo rustc --locked --profile mobile --target aarch64-linux-android -p ardia-mobile /m);
});

test("scripts/mobile/build-android-core.sh --check with a prebuilt core never installs or pins a toolchain", () => {
  const { env, calls } = sandbox("android-prebuilt");
  const result = run("scripts/mobile/build-android-core.sh", ["--check", "--abi", "arm64-v8a"], { ...env, ARDIA_MOBILE_PREBUILT: "1" });
  assert.match(`${result.stdout}${result.stderr}`, /prebuilt/);
  assert.equal(calls(), "");
});

test("scripts/linux/update-verify.sh builds with the pinned rustup toolchain over a standalone cargo earlier on PATH", () => {
  const { env, base, calls } = sandbox("update-verify-pinned");
  const toolchain = pinnedToolchain(base);
  ended(run("scripts/linux/update-verify.sh", ["--cpu", "x64"], { ...env, PATH: standaloneAhead(env, base), FAKE_TOOLCHAIN_BIN: toolchain, CARGO_TARGET_DIR: path.join(base, "target") }), 1, /cargo built no /);
  assert.doesNotMatch(calls(), /^standalone:/m);
  assert.match(calls(), /^rustup target add x86_64-unknown-linux-musl$/m);
  assert.match(calls(), /^toolchain:cargo build --locked --release --quiet -p ardia-update-verify --target x86_64-unknown-linux-musl$/m);
});

test("scripts/phonon/build-phonon-android builds with Rust's pinned rustup cargo over a standalone cargo earlier on PATH", () => {
  const revision = fs.readFileSync(path.join(repo, "packages/phone/ios/ArdiaTalk/Package.resolved"), "utf8").match(/"revision" *: *"([0-9a-f]{40})"/)[1];
  const phonon = fs.readFileSync(path.join(repo, "scripts/phonon/build-phonon-android"), "utf8");
  const headerSha = phonon.match(/^headerSha=([0-9a-f]{64})$/m)[1];
  const ndkVersion = phonon.match(/^ndkVersion=(.+)$/m)[1];
  const { env, base, calls } = sandbox("phonon-pinned", {
    overrides: {
      uname: "echo Linux",
      flock: "exit 0",
      sha256sum: `echo "${headerSha}  -"`,
      git: `[ "$3" = rev-parse ] && echo ${revision}\nexit 0`,
    },
  });
  const toolchain = pinnedToolchain(base);
  const ndk = fakeNdk(path.join(base, "ndk", ndkVersion), ndkVersion, "linux-x86_64");
  const result = ended(run("scripts/phonon/build-phonon-android", [], { ...env, PATH: standaloneAhead(env, base), FAKE_TOOLCHAIN_BIN: toolchain, ANDROID_NDK_HOME: ndk, ARDIA_PHONON_CACHE: path.join(base, "cache"), RUST_TOOLCHAIN_RETRY_DELAYS: "" }), 1, /libptts_ffi\.so'?: No such file or directory/);
  assert.doesNotMatch(result.stderr, /no NDK|rustup is missing|could not/);
  assert.doesNotMatch(calls(), /^standalone:/m);
  assert.match(calls(), /^rustup target add --toolchain 1\.\d+\.\d+ aarch64-linux-android x86_64-linux-android$/m);
  assert.match(calls(), /^toolchain:cargo build --quiet --locked --release --manifest-path \S+ -p ptts-ffi --target aarch64-linux-android$/m);
});

const LINUX_X64 = 'case "$1" in -s) echo Linux ;; -m) echo x86_64 ;; *) echo "Linux x86_64" ;; esac';

function fakeZigbuild(cache) {
  const zig = path.join(cache, "ardia-zigbuild", "zig-0.14.1");
  const zigbuild = path.join(cache, "ardia-zigbuild", "cargo-zigbuild-0.24.1", "bin");
  fs.mkdirSync(zig, { recursive: true });
  fs.mkdirSync(zigbuild, { recursive: true });
  fs.writeFileSync(path.join(zig, "zig"), "#!/bin/bash\necho 0.14.1\n", { mode: 0o755 });
  fs.writeFileSync(path.join(zigbuild, "cargo-zigbuild"), `#!/bin/bash\n[ "$1" = --version ] && { echo "cargo-zigbuild 0.24.1"; exit 0; }\nprintf 'zigbuild %s with %s\\n' "$*" "$(command -v cargo)" >>"$RUST_LOG"\nexit 0\n`, { mode: 0o755 });
}

for (const native of [true, false]) {
  const how = native ? "a native cargo build" : "cargo-zigbuild";
  test(`scripts/linux/build-gpui.sh builds through ${how} with the pinned rustup toolchain over a standalone cargo earlier on PATH`, () => {
    const { env, base, calls } = sandbox(`linux-gpui-${native ? "native" : "zig"}`, { overrides: { uname: LINUX_X64, curl: "exit 1" } });
    const toolchain = pinnedToolchain(base);
    const cache = path.join(base, "cache");
    fakeZigbuild(cache);
    const target = path.join(base, "target");
    ended(run("scripts/linux/build-gpui.sh", ["app-lib", "--cpu", "x64", ...(native ? ["--native"] : []), "--target-dir", target], { ...env, PATH: standaloneAhead(env, base), FAKE_TOOLCHAIN_BIN: toolchain, XDG_CACHE_HOME: cache }), 1, /built no /);
    assert.doesNotMatch(calls(), /^standalone:/m);
    assert.match(calls(), /^rustup which cargo$/m);
    assert.match(calls(), /^rustup target add x86_64-unknown-linux-gnu$/m);
    if (native) assert.match(calls(), new RegExp(`^toolchain:cargo build --locked --profile ci-package -p ardia-app-host --target x86_64-unknown-linux-gnu --target-dir ${target}$`, "m"));
    else assert.match(calls(), new RegExp(`^zigbuild zigbuild --locked --release -p ardia-app-host --target x86_64-unknown-linux-gnu\\.2\\.28 --target-dir ${target} with ${path.join(toolchain, "cargo")}$`, "m"));
  });
}

const FALLBACK_RUSTUP = ["/opt/homebrew/opt/rustup/bin/rustup", "/usr/local/opt/rustup/bin/rustup"].find((file) => fs.existsSync(file));
const NO_RUSTUP = { skip: FALLBACK_RUSTUP && `${FALLBACK_RUSTUP} is a fallback the helper always searches` };

test("scripts/linux/build-gpui.sh stops with a clear error when no rustup can be found", NO_RUSTUP, () => {
  const { env, base, calls } = sandbox("linux-gpui-no-rustup", { rustIn: "none", overrides: { uname: LINUX_X64 } });
  const result = run("scripts/linux/build-gpui.sh", ["app-lib", "--native", "--target-dir", path.join(base, "target")], { ...env, PATH: standaloneAhead(env, base) });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /rustup is required to add x86_64-unknown-linux-gnu/);
  assert.doesNotMatch(calls(), /cargo build/);
});

const DARWIN_ARM64 = 'case "$1" in -s) echo Darwin ;; -m) echo arm64 ;; *) echo "Darwin arm64" ;; esac';

for (const arch of ["x86_64", "arm64"]) {
  test(`scripts/build-gpui-macos.sh --arch ${arch} builds with the pinned rustup toolchain over a standalone cargo earlier on PATH`, () => {
    const { env, base, calls } = sandbox(`macos-gpui-${arch}`, { overrides: { uname: DARWIN_ARM64, curl: "exit 1" } });
    const toolchain = pinnedToolchain(base);
    const target = path.join(base, "target");
    ended(run("scripts/build-gpui-macos.sh", ["--release", "--arch", arch, "--no-framework", "--out", path.join(base, "out")], { ...env, CI: "1", PATH: standaloneAhead(env, base), FAKE_TOOLCHAIN_BIN: toolchain, CARGO_TARGET_DIR: target }), 1, /isn't built; drop --skip-build/);
    assert.doesNotMatch(calls(), /^standalone:/m);
    assert.match(calls(), /^rustup which cargo$/m);
    if (arch === "x86_64") assert.match(calls(), /^rustup target add x86_64-apple-darwin$/m);
    else assert.doesNotMatch(calls(), /^rustup target add/m);
    assert.match(calls(), new RegExp(`^toolchain:cargo build -p ardia-app ${arch === "x86_64" ? "--target x86_64-apple-darwin " : ""}--release `, "m"));
  });
}

test("scripts/build-gpui-macos.sh --print-framework never runs rustup or cargo, so the release jobs' background toolchain install has nothing to race", () => {
  const { env, base, calls } = sandbox("macos-gpui-print-framework", { overrides: { uname: DARWIN_ARM64 } });
  const framework = path.join(base, "Chromium Framework.framework");
  fs.mkdirSync(framework, { recursive: true });
  fs.writeFileSync(path.join(framework, "Chromium Framework"), "", { mode: 0o755 });
  const result = run("scripts/build-gpui-macos.sh", ["--release", "--arch", "x86_64", "--framework", framework, "--print-framework"], { ...env, CI: "1", PATH: standaloneAhead(env, base), CARGO_TARGET_DIR: path.join(base, "target") });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(result.stdout.trim(), framework);
  assert.equal(calls(), "");
});

test("scripts/build-gpui-macos.sh --arch x86_64 stops with a clear error when no rustup can be found", NO_RUSTUP, () => {
  const { env, base, calls } = sandbox("macos-gpui-no-rustup", { rustIn: "none", overrides: { uname: DARWIN_ARM64, curl: "exit 1" } });
  const result = run("scripts/build-gpui-macos.sh", ["--release", "--arch", "x86_64", "--no-framework", "--out", path.join(base, "out")], { ...env, CI: "1", PATH: standaloneAhead(env, base), CARGO_TARGET_DIR: path.join(base, "target") });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /rustup is required to add x86_64-apple-darwin/);
  assert.doesNotMatch(calls(), /cargo build/);
});

const RUSTUP_TARGET_ADD = /rustup(?:\.sh)?"?\s+target\s+add\b/i;
const CARGO_INVOCATION = /\bcargo\s+(?:build|rustc|run|tree|test|check|clippy|metadata)\b|(?:^|["\s])zigbuild\s|\bcargo-zigbuild\s+(?:build|zigbuild|rustc|run|test|check|clippy)\b/;

function unpinnedTargetAdds(name, text) {
  const lines = text.split("\n").map((line) => line.trim());
  const code = (line) => !/^(?:#|\/\/)/.test(line);
  const adds = lines.findIndex((line) => code(line) && RUSTUP_TARGET_ADD.test(line));
  if (adds < 0) return [];
  const pin = lines.findIndex((line) => code(line) && !/^function\s|\(\)\s*\{/.test(line) && /\b(?:ardia_use_rustup_toolchain|Use-RustupToolchain)\b/.test(line));
  const cargo = lines.findIndex((line) => code(line) && !/\bardia_cargo_on_path\b/.test(line) && CARGO_INVOCATION.test(line));
  if (cargo < 0 || (pin >= 0 && pin < cargo)) return [];
  return [`${name}:${adds + 1}: ${lines[adds]}`];
}

test("the pin checker flags a script that adds a rustup target and runs a cargo that PATH, not rustup, picks", () => {
  const unpinned = [
    'rustup target add "$target"\ncargo build --target "$target"',
    'scripts/ci/rustup.sh target add "$triple"\ncargo rustc --target "$triple"',
    '"$retriedRustup" target add --toolchain "$rust" "${targets[@]}"\ncargo build --release',
    'cargo tree -p ardia-mobile\nardia_use_rustup_toolchain "$root"\nrustup target add "$t"',
    'rustup target add "$t"\n"$zigbuild_bin" zigbuild --release',
    'rustup target add "$t"\ncargo-zigbuild build --release',
    'rustup target add "$t"\nzigbuild --release',
    'ardia_cargo_on_path cargo rustc rustup\nrustup target add "$t"\ncargo build',
    '& rustup target add $target | Out-Null\n& cargo build --release',
    '# ardia_use_rustup_toolchain\nrustup target add "$t"\ncargo build',
    'function Use-RustupToolchain([string]$Dir) {\n}\n& rustup target add $target | Out-Null\n& cargo build --release',
    'ardia_use_rustup_toolchain() {\n}\nrustup target add "$t"\ncargo build',
  ];
  for (const shape of unpinned) assert.equal(unpinnedTargetAdds("scripts/x.sh", shape).length, 1, shape);
  const pinned = [
    'ardia_use_rustup_toolchain "$root"\nrustup target add "$t"\ncargo build',
    'rustup target add "$t"\nardia_use_rustup_toolchain || exit 1\ncargo build',
    '"$repo/scripts/ci/rustup.sh" target add "${missing[@]}"',
    "# scripts/ci/rustup.sh target add x86_64-apple-darwin\ncargo build",
    'usage="fetches cargo-zigbuild when missing and runs that cargo-zigbuild with zig"\nardia_use_rustup_toolchain "$root"\nrustup target add "$t"\n"$zigbuild_bin" zigbuild --release',
    'function Use-RustupToolchain([string]$Dir) {\n}\nUse-RustupToolchain $core\n& rustup target add $target | Out-Null\n& cargo build --release',
  ];
  for (const shape of pinned) assert.deepEqual(unpinnedTargetAdds("scripts/x.sh", shape), [], shape);
});

test("scripts that run rustup target add build with the pinned rustup cargo through ardia_use_rustup_toolchain", () => {
  const dirs = ["scripts", ...["apps", "packages"].flatMap((top) => fs.readdirSync(path.join(repo, top)).map((name) => `${top}/${name}/scripts`))].filter((dir) => fs.existsSync(path.join(repo, dir)));
  const offenders = [];
  for (const dir of dirs) {
    for (const entry of fs.readdirSync(path.join(repo, dir), { recursive: true }).map(String)) {
      const name = `${dir}/${entry}`;
      if (/(?:^|\/)node_modules\//.test(name) || /\.test\.(?:[cm]?[jt]s|ps1)$/.test(name)) continue;
      const file = path.join(repo, name);
      if (!fs.statSync(file).isFile()) continue;
      offenders.push(...unpinnedTargetAdds(name, fs.readFileSync(file, "utf8")));
    }
  }
  assert.deepEqual(offenders, [], "source scripts/lib/cargo-path.sh and call ardia_use_rustup_toolchain before the first cargo, or a standalone cargo earlier on PATH builds without the target rustup just added");
});

test("ardia_use_rustup_toolchain refuses a rustup that names no executable cargo", () => {
  const { env, rust } = sandbox("toolchain-missing");
  const probe = (toolchainBin) => spawnSync("/bin/bash", ["-c", '. "$1" && ardia_cargo_on_path rustup && ardia_use_rustup_toolchain && printf %s "$PATH"', "bash", lib], { env: { ...env, FAKE_TOOLCHAIN_BIN: toolchainBin }, encoding: "utf8" });
  const missing = probe(path.join(rust, "..", "nowhere"));
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /not an executable/);
  const found = probe(rust);
  assert.equal(found.status, 0, found.stderr);
  assert.equal(found.stdout, `${rust}:${env.PATH}:${rust}`);
});

test("the core-rs-xcframework action's core_hash matches build-xcframework.sh's inputs hash, cargo-path.sh included", () => {
  const action = fs.readFileSync(path.join(repo, ".github/actions/core-rs-xcframework/action.yml"), "utf8");
  const coreHash = action.match(/^( *)core_hash\(\) \{\n[\s\S]*?^\1\}$/m)?.[0];
  assert.ok(coreHash, "the action defines core_hash");
  const { env, base } = sandbox("xcframework-action-hash", { overrides: { xcodebuild: FAKE_XCODEBUILD } });
  const dir = xcframeworkTree("xcframework-action-tree");
  const runEnv = xcframeworkEnv(env, base);
  const actionHash = () => {
    const result = spawnSync("/bin/bash", ["-c", `set -euo pipefail\n${coreHash}\ncore_hash aarch64-apple-darwin aarch64-apple-ios aarch64-apple-ios-sim`], { cwd: dir, env, encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  for (const step of ["clean", "helper edited"]) {
    if (step !== "clean") touchHelper(dir);
    const built = runIn(dir, "packages/core-rs/scripts/build-xcframework.sh", ["--force"], runEnv);
    assert.equal(built.status, 0, built.stderr);
    assert.equal(actionHash(), fs.readFileSync(`${runEnv.ARDIA_CORE_RS_XCFRAMEWORK}.inputs`, "utf8").trim(), step);
  }
});
