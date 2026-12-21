import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const repo = join(dirname(fileURLToPath(import.meta.url)), "..");
const root = realpathSync(mkdtempSync(join(tmpdir(), "gpui-checks-shaders-")));
test.after(() => rmSync(root, { recursive: true, force: true }));

const tree = join(root, "tree");
const bin = join(root, "bin");
mkdirSync(join(tree, "scripts", "lib"), { recursive: true });
mkdirSync(join(tree, "scripts", "agent"), { recursive: true });
mkdirSync(bin, { recursive: true });
mkdirSync(join(tree, "scripts", "ci"), { recursive: true });
mkdirSync(join(tree, "crates", "ardia-app"), { recursive: true });
copyFileSync(join(repo, "scripts", "ci", "gpui-tests.py"), join(tree, "scripts", "ci", "gpui-tests.py"));
copyFileSync(join(repo, "scripts", "gpui-checks.sh"), join(tree, "scripts", "gpui-checks.sh"));
copyFileSync(join(repo, "scripts", "lib", "current-copy.sh"), join(tree, "scripts", "lib", "current-copy.sh"));
copyFileSync(join(repo, "scripts", "lib", "runtime-shaders.sh"), join(tree, "scripts", "lib", "runtime-shaders.sh"));
copyFileSync(join(repo, "scripts", "agent", "deadline"), join(tree, "scripts", "agent", "deadline"));
chmodSync(join(tree, "scripts", "gpui-checks.sh"), 0o755);
chmodSync(join(tree, "scripts", "agent", "deadline"), 0o755);

const dependency = (name, extra = {}) => ({ name, rename: null, kind: null, target: null, optional: false, ...extra });
const member = (name, features, dependencies) => ({
  name,
  features: Object.fromEntries(features.map((feature) => [feature, []])),
  dependencies,
  targets: [{ name: name.replaceAll("-", "_"), kind: ["lib"] }],
});
const metadata = {
  packages: [
    member("ardia-import-readers", ["test-hooks"], [dependency("ardia-fs"), dependency("ardia-state"), dependency("ardia-theme")]),
    member("ardia-fs", ["test-hooks"], []),
    member("ardia-platform", ["test-hooks"], []),
    member("ardia-sync", ["test-hooks"], [dependency("ardia-fs"), dependency("ardia-state"), dependency("ardia-theme")]),
    member("ardia-webkit", ["test-hooks"], [dependency("ardia-state"), dependency("ardia-engine"), dependency("ardia-telemetry"), dependency("ardia-profile"), dependency("ardia-import-readers", { target: 'cfg(target_os = "macos")' })]),
    member("ardia-state", ["test-hooks"], []),
    member("ardia-theme", ["test-hooks"], []),
    member("ardia-shell", [], [dependency("gpui"), dependency("gpui", { kind: "dev" })]),
    member("ardia-ui", [], [
      dependency("ardia-shell"),
      dependency("gpui"),
      dependency("gpui_macos", { target: 'cfg(target_os = "macos")' }),
      dependency("gpui_platform", { kind: "dev", target: 'cfg(target_os = "macos")' }),
    ]),
    member("ardia-app", ["attached-harness"], [
      dependency("ardia-import-readers"),
      dependency("ardia-fs"),
      dependency("ardia-sync"),
      dependency("ardia-webkit"),
      dependency("ardia-ui"),
      dependency("gpui_platform"),
      dependency("gpui_macos", { target: 'cfg(target_os = "macos")' }),
    ]),
    member("ardia-app-host", [], [dependency("ardia-app"), dependency("gpui_platform")]),
    member("renamed-host", [], [dependency("gpui_macos", { rename: "mac_backend" })]),
    member("gpui", ["default", "font-kit"], [dependency("gpui_platform", { kind: "dev" })]),
    member("gpui_apple", ["default", "runtime_shaders"], [dependency("gpui")]),
    member("gpui_macos", ["default", "runtime_shaders"], [dependency("gpui"), dependency("gpui_apple", { target: 'cfg(target_os = "macos")' })]),
    member("gpui_platform", ["default", "runtime_shaders", "x11"], [dependency("gpui"), dependency("gpui_macos", { target: 'cfg(target_os = "macos")' })]),
    member("gpui_linux", ["default"], [dependency("gpui", { target: 'cfg(target_os = "linux")' })]),
  ],
};
const metadataFile = join(root, "metadata.json");
writeFileSync(metadataFile, JSON.stringify(metadata));

function tool(name, body) {
  writeFileSync(join(bin, name), `#!/bin/sh\n${body}\n`);
  chmodSync(join(bin, name), 0o755);
}
tool("cargo", 'echo "cargo $*" >> "$FAKE_LOG"\nif [ "$1" = metadata ]; then [ -z "$FAKE_METADATA_FAILS" ] || exit 101; cat "$FAKE_METADATA"; fi\nif [ "$1" = test ] && [ -n "$FAKE_BUILD" ]; then cat "$FAKE_BUILD"; fi\nexit 0');
tool("uname", 'if [ "$1" = -s ]; then echo "$FAKE_UNAME"; else exec /usr/bin/uname "$@"; fi');
tool("xcrun", 'echo "xcrun $*" >> "$FAKE_LOG"\nif [ -n "$FAKE_METAL" ]; then echo "Apple metal version 32023.922"; exit 0; fi\necho \'xcrun: error: unable to find utility "metal", not a developer tool or in PATH\' >&2\nexit 72');

function hostEnv() {
  const env = { ...process.env };
  for (const name of ["CI", "GPUI_CHECKS_RUNTIME_SHADERS", "GPUI_CHECKS_CI", "GPUI_CHECKS_OUT", "ARDIA_REQUIRE_TRANSLATE_SHIM", "GITHUB_ACTIONS", "SDKROOT"]) delete env[name];
  return env;
}

let runs = 0;
function run(args, { os = "Darwin", metal = false, env = {} } = {}) {
  const log = join(root, `run-${++runs}.log`);
  writeFileSync(log, "");
  const result = spawnSync(join(tree, "scripts", "gpui-checks.sh"), args, {
    cwd: tree,
    encoding: "utf8",
    env: {
      ...hostEnv(),
      PATH: `${bin}:${process.env.PATH}`,
      GPUI_CHECKS_HERE: "1",
      FAKE_LOG: log,
      FAKE_METADATA: metadataFile,
      FAKE_UNAME: os,
      FAKE_METAL: metal ? "1" : "",
      ...env,
    },
  });
  const calls = readFileSync(log, "utf8").split("\n").filter(Boolean);
  return { ...result, calls, cargo: calls.filter((line) => line.startsWith("cargo ") && !line.startsWith("cargo metadata")) };
}

const featuresOf = (line) => (line.match(/--features (\S+)/) || [])[1]?.split(",") ?? [];
const onlyCall = (result, prefix) => {
  assert.equal(result.status, 0, result.stderr);
  const lines = result.cargo.filter((line) => line.startsWith(prefix));
  assert.equal(lines.length, 1, result.calls.join("\n"));
  return lines[0];
};

test("a Mac without a Metal compiler builds Metal crates with gpui_macos runtime shaders", () => {
  for (const crate of ["ardia-ui", "ardia-app", "gpui_macos", "gpui_platform"]) {
    const result = run(["--crates", crate, "clippy"]);
    const line = onlyCall(result, "cargo clippy");
    assert.ok(featuresOf(line).includes("gpui_macos/runtime_shaders"), line);
    assert.match(line, new RegExp(`-p ${crate} --features \\S+ --all-targets -- -D warnings$`));
    assert.match(result.stderr, /no Metal compiler \(xcrun metal fails\)/);
  }
  const workspace = onlyCall(run(["check"]), "cargo check");
  assert.equal(workspace, "cargo check --locked --workspace --all-targets --features gpui_apple/runtime_shaders,gpui_macos/runtime_shaders,gpui_platform/runtime_shaders,mac_backend/runtime_shaders");
  const all = onlyCall(run(["clippy"]), "cargo clippy");
  assert.match(all, /-p ardia-import-readers\b/);
  assert.match(all, /-p ardia-fs\b/);
  assert.match(all, /-p ardia-platform\b/);
  assert.match(all, /-p ardia-sync\b/);
  assert.match(all, /-p ardia-webkit\b/);
  assert.deepEqual(featuresOf(all), ["gpui_macos/runtime_shaders", "gpui_platform/runtime_shaders"]);
});

test("a Metal crate reached only through gpui_platform or a renamed dependency gets a feature its own manifest names", () => {
  assert.deepEqual(featuresOf(onlyCall(run(["--crates", "ardia-app-host", "clippy"]), "cargo clippy")), ["gpui_platform/runtime_shaders"]);
  assert.deepEqual(featuresOf(onlyCall(run(["--crates", "gpui", "clippy"]), "cargo clippy")), ["gpui_platform/runtime_shaders"]);
  assert.deepEqual(featuresOf(onlyCall(run(["--crates", "gpui_apple", "clippy"]), "cargo clippy")), ["gpui_apple/runtime_shaders"]);
  assert.deepEqual(featuresOf(onlyCall(run(["--crates", "renamed-host", "clippy"]), "cargo clippy")), ["mac_backend/runtime_shaders"]);
});

test("a Mac without a Metal compiler passes no feature to crates that never build Metal", () => {
  for (const crates of ["ardia-import-readers", "ardia-fs", "ardia-platform", "ardia-sync", "ardia-webkit", "ardia-state", "ardia-theme", "ardia-shell", "gpui_linux", "ardia-state,ardia-theme"]) {
    const line = onlyCall(run(["--crates", crates, "clippy"]), "cargo clippy");
    assert.doesNotMatch(line, /--features/, crates);
  }
  const mixed = onlyCall(run(["--crates", "ardia-state,ardia-ui", "clippy"]), "cargo clippy");
  assert.match(mixed, /^cargo clippy --locked --no-deps -p ardia-state -p ardia-ui --features gpui_macos\/runtime_shaders,gpui_platform\/runtime_shaders --all-targets/);
});

test("the test step builds and runs with the same runtime shader features", () => {
  const result = run(["--crates", "ardia-ui", "test"]);
  assert.equal(result.status, 0, result.stderr);
  const tests = result.cargo.filter((line) => line.startsWith("cargo test"));
  assert.ok(tests.length >= 3, result.calls.join("\n"));
  for (const line of tests) assert.match(line, /-p ardia-ui --features gpui_macos\/runtime_shaders,gpui_platform\/runtime_shaders( |$)/, line);
  const state = run(["--crates", "ardia-state", "test"]);
  assert.equal(state.status, 0, state.stderr);
  for (const line of state.cargo.filter((entry) => entry.startsWith("cargo test"))) assert.doesNotMatch(line, /--features/, line);
});

test("the macOS app test group runs the built dispatcher once per case and keeps the other targets", () => {
  tool("macos_harnesses", 'test "$PWD" = "$CARGO_MANIFEST_DIR" || exit 1\necho "dispatch $*" >> "$FAKE_LOG"');
  const build = join(root, "build.json");
  writeFileSync(build, ["integration", "macos_harnesses", "refusal_dialog_attached"].map((name) =>
    JSON.stringify({ target: { name, kind: ["test"] }, executable: join(bin, name) })).join("\n"));
  const result = run(["--crates", "ardia-app", "test"], { env: { FAKE_BUILD: build } });
  assert.equal(result.status, 0, result.stderr + result.stdout);
  assert.ok(result.cargo.some((line) => line.endsWith("--bins --test integration --test refusal_dialog_attached")));
  const calls = result.calls.filter((line) => line.startsWith("dispatch "));
  assert.equal(new Set(calls).size, 10);
  assert.equal(calls.length, 10);
  assert.ok(calls.includes("dispatch quit_question_attached"));
});

test("the macOS attached and dialogs harnesses get the features too", () => {
  assert.equal(onlyCall(run(["attached"]), "cargo test"), "cargo test --locked -p gpui_platform --features gpui_macos/runtime_shaders,gpui_platform/runtime_shaders --test attached_macos");
  assert.equal(onlyCall(run(["dialogs"]), "cargo test"), "cargo test --locked -p ardia-app --features gpui_macos/runtime_shaders,gpui_platform/runtime_shaders --test macos_harnesses -- quit_question_attached");
});

test("a Mac with a Metal compiler runs exactly the commands it ran before", () => {
  const expected = {
    "--crates ardia-ui clippy": "cargo clippy --locked --no-deps -p ardia-ui --all-targets -- -D warnings",
    check: "cargo check --locked --workspace --all-targets",
    attached: "cargo test --locked -p gpui_platform --test attached_macos",
    dialogs: "cargo test --locked -p ardia-app --test macos_harnesses -- quit_question_attached",
  };
  for (const [args, command] of Object.entries(expected)) {
    const result = run(args.split(" "), { metal: true });
    assert.deepEqual(result.cargo, [command], args);
    assert.deepEqual(result.calls.filter((line) => line.startsWith("cargo metadata")), [], args);
    assert.deepEqual(result.calls.filter((line) => line.startsWith("xcrun")), ["xcrun -sdk macosx metal --version"], args);
    assert.doesNotMatch(result.stderr, /runtime_shaders/, args);
  }
  const tests = run(["--crates", "ardia-ui", "test"], { metal: true });
  assert.equal(tests.status, 0, tests.stderr);
  for (const line of tests.cargo.filter((entry) => entry.startsWith("cargo test"))) assert.doesNotMatch(line, /--features/, line);
});

test("Linux never asks for xcrun and passes no extra feature", () => {
  for (const args of [["--crates", "ardia-ui", "clippy"], ["check"], ["--crates", "ardia-app", "test"]]) {
    const result = run(args, { os: "Linux" });
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(result.calls.filter((line) => line.startsWith("xcrun")), [], args.join(" "));
    for (const line of result.cargo) assert.doesNotMatch(line, /--features/, line);
  }
  assert.equal(onlyCall(run(["--crates", "ardia-ui", "clippy"], { os: "Linux" }), "cargo clippy"), "cargo clippy --locked --no-deps -p ardia-ui --all-targets -- -D warnings");
});

test("CI never falls back, so it keeps proving the precompiled shaders", () => {
  const result = run(["--crates", "ardia-ui", "clippy"], { env: { CI: "1" } });
  assert.equal(onlyCall(result, "cargo clippy"), "cargo clippy --locked --no-deps -p ardia-ui --all-targets -- -D warnings");
  assert.deepEqual(result.calls.filter((line) => line.startsWith("xcrun") || line.startsWith("cargo metadata")), []);
  const forced = run(["--crates", "ardia-ui", "clippy"], { env: { CI: "1", GPUI_CHECKS_RUNTIME_SHADERS: "1" } });
  assert.deepEqual(featuresOf(onlyCall(forced, "cargo clippy")), ["gpui_macos/runtime_shaders", "gpui_platform/runtime_shaders"]);
});

test("the probe asks for the SDK the build script compiles with", () => {
  const result = run(["--crates", "ardia-ui", "clippy"], { metal: true, env: { SDKROOT: "/sdk/MacOSX.sdk" } });
  assert.deepEqual(result.calls.filter((line) => line.startsWith("xcrun")), ["xcrun -sdk /sdk/MacOSX.sdk metal --version"]);
});

test("steps that compile nothing never probe for the Metal compiler", () => {
  const result = run(["fmt"]);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.calls.filter((line) => line.startsWith("xcrun") || line.startsWith("cargo metadata")), []);
});

test("GPUI_CHECKS_RUNTIME_SHADERS overrides the probe either way", () => {
  const off = run(["--crates", "ardia-ui", "clippy"], { env: { GPUI_CHECKS_RUNTIME_SHADERS: "0" } });
  assert.equal(onlyCall(off, "cargo clippy"), "cargo clippy --locked --no-deps -p ardia-ui --all-targets -- -D warnings");
  assert.deepEqual(off.calls.filter((line) => line.startsWith("xcrun")), []);
  const on = run(["--crates", "ardia-ui", "clippy"], { os: "Linux", metal: true, env: { GPUI_CHECKS_RUNTIME_SHADERS: "1" } });
  assert.deepEqual(featuresOf(onlyCall(on, "cargo clippy")), ["gpui_macos/runtime_shaders", "gpui_platform/runtime_shaders"]);
});

test("a failed cargo metadata stops the run instead of building without the features", () => {
  const result = run(["--crates", "ardia-ui", "clippy"], { env: { FAKE_METADATA_FAILS: "1" } });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /cargo metadata failed, so the runtime_shaders features for ardia-ui are unknown/);
  assert.deepEqual(result.cargo, []);
});

const realCargo = spawnSync("cargo", ["metadata", "--locked", "--offline", "--format-version", "1"], { cwd: repo, encoding: "utf8", maxBuffer: 1 << 28, env: hostEnv() });
const offlineWorkspace = realCargo.status === 0 ? false : "needs cargo and this workspace's dependencies already fetched";

test("every flag the real workspace gets is one Cargo accepts, and it turns runtime_shaders on wherever gpui_apple builds", { skip: offlineWorkspace }, () => {
  const realBin = join(root, "real-bin");
  mkdirSync(realBin, { recursive: true });
  const cargo = execFileSync("sh", ["-c", "command -v cargo"], { encoding: "utf8" }).trim();
  writeFileSync(join(realBin, "cargo"), `#!/bin/sh\nif [ "$1" = metadata ]; then exec "${cargo}" "$@" --offline --manifest-path "${join(repo, "Cargo.toml")}"; fi\necho "cargo $*" >> "$FAKE_LOG"\n`);
  chmodSync(join(realBin, "cargo"), 0o755);
  for (const crate of ["ardia-app", "ardia-app-host", "ardia-ui", "ardia-import-readers", "ardia-fs", "ardia-platform", "ardia-sync", "ardia-webkit", "ardia-state", "ardia-theme", "ardia-shell", "gpui", "gpui_macos", "gpui_platform", "gpui_apple"]) {
    const log = join(root, `real-${crate}.log`);
    writeFileSync(log, "");
    const result = spawnSync(join(tree, "scripts", "gpui-checks.sh"), ["--crates", crate, "clippy"], {
      cwd: tree,
      encoding: "utf8",
      env: { ...hostEnv(), PATH: `${realBin}:${bin}:${process.env.PATH}`, GPUI_CHECKS_HERE: "1", GPUI_CHECKS_RUNTIME_SHADERS: "1", FAKE_LOG: log },
    });
    assert.equal(result.status, 0, result.stderr);
    const line = readFileSync(log, "utf8").trim();
    const features = featuresOf(line);
    const resolved = spawnSync(cargo, ["tree", "--locked", "--offline", "--target", "aarch64-apple-darwin", "-e", "normal,build,dev", "-p", crate, "-i", "gpui_apple", "-f", "{p} {f}", ...(features.length ? ["--features", features.join(",")] : [])], { cwd: repo, encoding: "utf8", env: hostEnv() });
    if (features.length === 0) {
      assert.match(resolved.stderr, /did not match any packages/, `${crate}: ${resolved.stderr}`);
    } else {
      assert.equal(resolved.status, 0, `${crate} ${features}: ${resolved.stderr}`);
      assert.match(resolved.stdout.split("\n")[0], /^gpui_apple .*\bruntime_shaders\b/, crate);
    }
  }
});


test("the lint step fails when the pattern lint or the render reach check fails, so CI can't pass over their errors (#13067)", () => {
  const patterns = join(tree, "scripts", "lint-patterns.sh");
  const reach = join(tree, "scripts", "lint-render-reach.mjs");
  writeFileSync(patterns, '#!/bin/sh\necho "lint-patterns $*" >> "$FAKE_LOG"\nexit "${FAKE_PATTERNS_EXIT:-0}"\n');
  chmodSync(patterns, 0o755);
  writeFileSync(reach, 'import { appendFileSync } from "node:fs";\nappendFileSync(process.env.FAKE_LOG, "render-reach\\n");\nprocess.exit(Number(process.env.FAKE_REACH_EXIT || 0));\n');
  try {
    for (const [patternsExit, reachExit, ok] of [["0", "0", true], ["1", "0", false], ["0", "1", false], ["2", "0", false]]) {
      const result = run(["lint"], { os: "Linux", env: { FAKE_PATTERNS_EXIT: patternsExit, FAKE_REACH_EXIT: reachExit } });
      const label = `lint-patterns exit ${patternsExit}, render reach exit ${reachExit}`;
      assert.ok(result.calls.includes("lint-patterns --test"), `${label}: ${result.calls}`);
      assert.equal(result.status === 0, ok, `${label}: gpui-checks exited ${result.status}\n${result.stderr}`);
    }
  } finally {
    rmSync(patterns, { force: true });
    rmSync(reach, { force: true });
  }
});
