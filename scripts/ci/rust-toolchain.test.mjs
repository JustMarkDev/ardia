import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const SCRIPT = join(REPO, ".github/actions/rust-env/toolchain.sh");
const HELPER = join(REPO, "scripts/ci/rustup.sh");
const ACTION = readFileSync(join(REPO, ".github/actions/rust-env/action.yml"), "utf8").replace(/\r\n/g, "\n");
const HOST = "aarch64-apple-darwin";
const PINNED_TOML = '[toolchain]\nchannel = "1.100.0"\ncomponents = ["rustfmt", "clippy"]\nprofile = "minimal"\n';

const FAKE_RUSTUP = `#!/bin/bash
state="$FAKE_STATE"
printf '%s\\n' "$*" >>"$state/calls"
fail_on() {
  local count=0
  [ -f "$state/$1.count" ] && count=$(cat "$state/$1.count")
  count=$((count + 1))
  echo "$count" >"$state/$1.count"
  local budget=0
  [ -f "$state/$1.fails" ] && budget=$(cat "$state/$1.fails")
  if [ "$count" -le "$budget" ]; then
    echo "error: could not download file from 'https://static.rust-lang.org/dist/channel-rust-1.100.0.toml.sha256': operation timed out" >&2
    exit 1
  fi
}
case "$1 $2" in
  "toolchain install") fail_on install; touch "$state/installed" ;;
  "component add") fail_on component ;;
  "target add") fail_on target ;;
  "override set") ;;
  "run "*) [ -f "$state/installed" ] || { echo "error: toolchain '$2' is not installed" >&2; exit 1; }; printf 'rustc 1.100.0\\nhost: ${HOST}\\n' ;;
  "component list") [ -f "$state/installed" ] || exit 1; cat "$state/components" 2>/dev/null; true ;;
  "target list") [ -f "$state/installed" ] || exit 1; cat "$state/targets" 2>/dev/null; true ;;
  *) echo "unexpected rustup $*" >&2; exit 2 ;;
esac
`;

const FAKE_CURL = `#!/bin/bash
state="$FAKE_STATE"
printf 'curl %s\\n' "$*" >>"$state/calls"
count=0
[ -f "$state/curl.count" ] && count=$(cat "$state/curl.count")
count=$((count + 1))
echo "$count" >"$state/curl.count"
budget=0
[ -f "$state/curl.fails" ] && budget=$(cat "$state/curl.fails")
if [ "$count" -le "$budget" ]; then
  echo "curl: (28) Failed to connect to sh.rustup.rs port 443: Operation timed out" >&2
  exit 28
fi
while [ $# -gt 0 ]; do
  if [ "$1" = -o ]; then out=$2; fi
  shift
done
printf '#!/bin/bash\\nmkdir -p "$HOME/.cargo/bin" && cp "$FAKE_STATE/rustup-source" "$HOME/.cargo/bin/rustup" && chmod +x "$HOME/.cargo/bin/rustup"\\n' >"$out"
`;

function writeExecutable(path, body) {
  writeFileSync(path, body);
  chmodSync(path, 0o755);
}

function run({ env = {}, toml = PINNED_TOML, withRustup = true, installed = false, components = [], targets = [], fails = {} } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "rust-toolchain-"));
  try {
    const bin = join(dir, "bin");
    const state = join(dir, "state");
    const home = join(dir, "home");
    const work = join(dir, "work");
    for (const path of [bin, state, home, work]) mkdirSync(path);
    writeFileSync(join(state, "rustup-source"), FAKE_RUSTUP);
    if (withRustup) writeExecutable(join(bin, "rustup"), FAKE_RUSTUP);
    writeExecutable(join(bin, "curl"), FAKE_CURL);
    if (toml !== null) writeFileSync(join(work, "rust-toolchain.toml"), toml);
    if (installed) writeFileSync(join(state, "installed"), "");
    writeFileSync(join(state, "components"), components.map((name) => `${name}\n`).join(""));
    writeFileSync(join(state, "targets"), targets.map((name) => `${name}\n`).join(""));
    for (const [what, count] of Object.entries(fails)) writeFileSync(join(state, `${what}.fails`), String(count));
    const log = join(dir, "rust-toolchain.log");
    const status = join(dir, "rust-toolchain.status");
    const started = Date.now();
    const result = spawnSync("bash", [SCRIPT], {
      cwd: work,
      encoding: "utf8",
      timeout: 30_000,
      env: {
        PATH: `${bin}:/usr/bin:/bin`,
        HOME: home,
        RUNNER_TEMP: dir,
        FAKE_STATE: state,
        RUST_TOOLCHAIN_LOG: log,
        RUST_TOOLCHAIN_STATUS: status,
        RUST_TOOLCHAIN_RETRY_DELAYS: "0 0",
        TOOLCHAIN: "",
        COMPONENTS: "",
        TARGET: "",
        ...env,
      },
    });
    const calls = existsSync(join(state, "calls")) ? readFileSync(join(state, "calls"), "utf8").trim().split("\n").filter(Boolean) : [];
    return {
      exit: result.status,
      signal: result.signal,
      seconds: (Date.now() - started) / 1000,
      status: existsSync(status) ? readFileSync(status, "utf8").trim() : null,
      log: existsSync(log) ? readFileSync(log, "utf8") : "",
      calls,
      installs: calls.filter((call) => call.startsWith("toolchain install")).length,
    };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("a static.rust-lang.org timeout on the first toolchain install is retried and the job carries on", () => {
  const outcome = run({ fails: { install: 1 } });
  assert.equal(outcome.status, "0", outcome.log);
  assert.equal(outcome.installs, 2, outcome.calls.join("\n"));
  assert.match(outcome.log, /::warning::rustup toolchain install --profile minimal failed with exit code 1 on attempt 1 of 3; retrying in 0s/);
});

test("a toolchain install that keeps failing stops after three attempts and fails the step", () => {
  const outcome = run({ fails: { install: 99 } });
  assert.equal(outcome.signal, null, "the script finishes instead of hanging");
  assert.equal(outcome.status, "1", outcome.log);
  assert.equal(outcome.installs, 3, outcome.calls.join("\n"));
  assert.match(outcome.log, /::error::rustup toolchain install --profile minimal failed with exit code 1 after 3 attempts/);
});

test("component and target downloads are retried too", () => {
  const outcome = run({ env: { TOOLCHAIN: "1.100.0", COMPONENTS: "clippy", TARGET: "x86_64-apple-darwin" }, fails: { component: 1, target: 2 } });
  assert.equal(outcome.status, "0", outcome.log);
  assert.equal(outcome.calls.filter((call) => call === "component add clippy").length, 2);
  assert.equal(outcome.calls.filter((call) => call === "target add x86_64-apple-darwin").length, 3);
  assert.ok(outcome.calls.includes("override set 1.100.0"));
});

test("a runner without rustup retries the sh.rustup.rs bootstrap", () => {
  const outcome = run({ withRustup: false, fails: { curl: 2 } });
  assert.equal(outcome.status, "0", outcome.log);
  assert.equal(outcome.calls.filter((call) => call.startsWith("curl ")).length, 3);
  assert.equal(outcome.installs, 1);
});

test("a toolchain restored from main's cache with every requested component skips static.rust-lang.org", () => {
  const outcome = run({ installed: true, env: { COMPONENTS: "clippy" }, components: [`cargo-${HOST}`, `clippy-${HOST}`, `rustc-${HOST}`, `rust-std-${HOST}`, `rustfmt-${HOST}`] });
  assert.equal(outcome.status, "0", outcome.log);
  assert.equal(outcome.installs, 0, outcome.calls.join("\n"));
  assert.deepEqual(outcome.calls.filter((call) => /\badd\b/.test(call)), []);
  assert.match(outcome.log, /Rust 1\.100\.0 with every requested component and target is already installed/);
});

test("a cached toolchain pinned through the toolchain input keeps its override and skips the download", () => {
  const outcome = run({ installed: true, toml: null, env: { TOOLCHAIN: "1.100.0", TARGET: "aarch64-pc-windows-msvc" }, targets: [HOST, "aarch64-pc-windows-msvc"] });
  assert.equal(outcome.status, "0", outcome.log);
  assert.equal(outcome.installs, 0, outcome.calls.join("\n"));
  assert.ok(outcome.calls.includes("override set 1.100.0"));
});

test("a cached toolchain missing a requested component, toml component or target still installs it", () => {
  const all = [`cargo-${HOST}`, `clippy-${HOST}`, `rustc-${HOST}`, `rust-std-${HOST}`, `rustfmt-${HOST}`];
  for (const [why, options] of Object.entries({
    "input component": { env: { COMPONENTS: "llvm-tools" }, components: all },
    "toml component": { components: [`cargo-${HOST}`, `clippy-${HOST}`, `rustc-${HOST}`] },
    target: { env: { TARGET: "x86_64-apple-darwin" }, components: all, targets: [HOST] },
  })) {
    const outcome = run({ installed: true, ...options });
    assert.equal(outcome.status, "0", `${why}: ${outcome.log}`);
    assert.equal(outcome.installs, 1, `${why}: ${outcome.calls.join("\n")}`);
  }
});

test("a moving channel or an unparsed multi-line toml list always asks rustup", () => {
  for (const toml of ['[toolchain]\nchannel = "stable"\n', '[toolchain]\nchannel = "1.100.0"\ncomponents = [\n  "rustfmt",\n]\n']) {
    const outcome = run({ installed: true, toml, components: [`rustfmt-${HOST}`] });
    assert.equal(outcome.status, "0", outcome.log);
    assert.equal(outcome.installs, 1, `${toml}: ${outcome.calls.join("\n")}`);
  }
});

function step(pattern) {
  const steps = ACTION.split(/\n(?=    - )/);
  const index = steps.findIndex((text) => pattern.test(text));
  assert.notEqual(index, -1, `rust-env has a step matching ${pattern}`);
  return { index, text: steps[index] };
}

function runBlock(text) {
  const body = text.match(/run: \|\n((?: {8}.*\n?)+)/)?.[1];
  assert.ok(body, "the step runs a script");
  return body.split("\n").map((line) => line.slice(8)).join("\n");
}

function keyOutputs(env, toml = PINNED_TOML, installed) {
  const dir = mkdtempSync(join(tmpdir(), "rust-toolchain-key-"));
  try {
    if (toml !== null) writeFileSync(join(dir, "rust-toolchain.toml"), toml);
    if (installed) {
      writeExecutable(join(dir, "rustup"), FAKE_RUSTUP);
      writeFileSync(join(dir, "installed"), "");
      for (const list of ["components", "targets"]) writeFileSync(join(dir, list), installed[list].join("\n") + "\n");
    }
    const out = join(dir, "out");
    writeFileSync(out, "");
    const result = spawnSync("bash", ["-c", runBlock(step(/- id: rustup-key\n/).text)], {
      cwd: dir,
      encoding: "utf8",
      env: {
        HOME: dir, FAKE_STATE: dir, GITHUB_ACTION_PATH: join(REPO, ".github/actions/rust-env"), GITHUB_OUTPUT: out,
        RUNNER_OS: "macOS", RUNNER_ARCH: "ARM64", TOOLCHAIN: "", COMPONENTS: "", TARGET: "", ...env,
        PATH: `${dir}:${env.PATH ?? "/usr/bin:/bin"}`,
      },
    });
    assert.equal(result.status, 0, result.stderr);
    if (installed) {
      const calls = existsSync(join(dir, "calls")) ? readFileSync(join(dir, "calls"), "utf8") : "";
      assert.doesNotMatch(calls, /install | add |override/);
      if (readFileSync(out, "utf8").includes("enabled=false")) {
        assert.match(result.stdout, /already installed on the runner/);
        assert.match(calls, /run .* rustc -vV\ncomponent list --installed .*\ntarget list --installed /);
      }
    }
    return Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").map((line) => line.split(/=(.*)/s).slice(0, 2)));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("rust-env skips cache I/O only for a verifiable pin with every requested component and target", () => {
  const env = { COMPONENTS: "llvm-tools", TARGET: "aarch64-pc-windows-msvc" };
  const installed = { components: [`rustfmt-${HOST}`, "clippy", `llvm-tools-${HOST}`], targets: [env.TARGET, HOST] };
  const toml = PINNED_TOML + `targets = ["${HOST}"]\n`;
  assert.deepEqual(keyOutputs(env, toml, installed), { enabled: "false", ready: "true" });
  assert.deepEqual(keyOutputs({ ...env, TOOLCHAIN: "1.100.0" }, null, installed), { enabled: "false" });
  for (const list of ["components", "targets"]) {
    for (const item of installed[list]) {
      assert.equal(keyOutputs(env, toml, { ...installed, [list]: installed[list].filter((x) => x !== item) }).enabled, "true", item);
    }
    assert.equal(keyOutputs(env, toml.replace(`${list} = [`, `  ${list} = [\n`), installed).enabled, "true");
  }
  assert.equal(keyOutputs(env, toml).enabled, "true");
  assert.match(step(/- id: rustup-key\n/).text, /COMPONENTS: \$\{\{ inputs.components \}\}/);
  assert.equal(step(/- id: rustup-cache\n/).text.includes("if: steps.rustup-key.outputs.enabled == 'true'"), true);
  assert.match(step(/name: Start the Rust toolchain install\n/).text, /if: inputs\.toolchain_started != 'true' && steps\.rustup-key\.outputs\.ready != 'true'/);
  const joinStep = step(/name: Rust toolchain\n/).text;
  assert.match(joinStep, /TOOLCHAIN_READY: \$\{\{ steps\.rustup-key\.outputs\.ready \}\}/);
  assert.match(joinStep, /if \[ "\$\{TOOLCHAIN_READY:-\}" != true \]; then/);
  assert.match(joinStep, /sleep 0\.2/);
  assert.match(step(/name: Metal toolchain\n/).text, /sleep 0\.2/);
});

test("the toolchain cache key names the runner, the pinned channel and the target, and jobs that differ only in components share it", () => {
  assert.deepEqual(keyOutputs({ COMPONENTS: "clippy  rustfmt" }), {
    enabled: "true",
    path: "~/.rustup/toolchains/1.100.0-*",
    key: "rust-toolchain-v2-macOS-ARM64-host-1.100.0",
  });
  assert.deepEqual(keyOutputs({ COMPONENTS: "clippy" }), keyOutputs({}), "rust-toolchain.toml already installs every job's components, so one cache serves them all");
  const cross = keyOutputs({ TOOLCHAIN: "1.99.0", TARGET: "aarch64-pc-windows-msvc", RUSTUP_HOME: "/opt/rustup" }, null);
  assert.equal(cross.path, "/opt/rustup/toolchains/1.99.0-*");
  assert.equal(cross.key, "rust-toolchain-v2-macOS-ARM64-aarch64-pc-windows-msvc-1.99.0");
  assert.match(step(/- id: rustup-cache\n/).text, /key: \$\{\{ steps\.rustup-key\.outputs\.key \}\}-\$\{\{ hashFiles\('rust-toolchain\.toml'\) \}\}/, "a rust-toolchain.toml change starts a new cache");
  const fakeBin = mkdtempSync(join(tmpdir(), "rust-toolchain-cygpath-"));
  try {
    writeExecutable(join(fakeBin, "cygpath"), '#!/bin/bash\n[ "$1" = -m ] && printf "%s\\n" "$2" | tr "\\\\" /\n');
    const windows = keyOutputs({ RUNNER_OS: "Windows", RUNNER_ARCH: "X64", RUSTUP_HOME: "C:\\Users\\runneradmin\\.rustup", TARGET: "x86_64-pc-windows-msvc", PATH: `${fakeBin}:/usr/bin:/bin` });
    assert.equal(windows.path, "C:/Users/runneradmin/.rustup/toolchains/1.100.0-*", "actions/cache gets a Windows path, not an MSYS one");
    assert.equal(windows.key, "rust-toolchain-v2-Windows-X64-host-1.100.0", "the native target uses the Windows host cache");
    assert.equal(keyOutputs({ RUNNER_OS: "Windows", RUNNER_ARCH: "ARM64", TARGET: "aarch64-pc-windows-msvc" }).key, "rust-toolchain-v2-Windows-ARM64-host-1.100.0");
    assert.equal(keyOutputs({ RUNNER_OS: "Linux", RUNNER_ARCH: "X64", TARGET: "x86_64-unknown-linux-musl" }).key, "rust-toolchain-v2-Linux-X64-x86_64-unknown-linux-musl-1.100.0", "a cross target keeps its own cache");
  } finally {
    rmSync(fakeBin, { recursive: true, force: true });
  }
  assert.deepEqual(keyOutputs({}, '[toolchain]\nchannel = "stable"\n'), { enabled: "false" });
});

test("GPUI Windows starts retried rustup alongside Cargo without a serial toolchain cache", () => {
  const workflow = readFileSync(join(REPO, ".github/workflows/gpui.yml"), "utf8");
  assert.match(workflow, /cache_prefix: gpui-windows-v4\s+cache_toolchain: "false"/);
  const { jobs } = YAML.parse(readFileSync(join(REPO, ".github/workflows/windows.yml"), "utf8"));
  for (const cpu of ["x64", "arm64"]) {
    const rust = jobs[`gpui-${cpu}-build`].steps.find((step) => step.uses === "./.github/actions/rust-env");
    assert.equal(rust.with.cache_toolchain, "false");
    assert.match(rust.with.cache_prefix, /^gpui-win-app-v4-/);
    assert.equal(rust.with.target, cpu === "arm64" ? "aarch64-pc-windows-msvc" : "${{ env.TARGET }}");
  }
  assert.match(ACTION, /cache_toolchain:\s+default: "true"/);
  assert.match(step(/- id: rustup-key\n/).text, /if: inputs.cache_toolchain == 'true'/);
  assert.doesNotMatch(ACTION, /rust-toolchain\.tar|windows_toolchain_archive/);
  const start = step(/name: Start the Rust toolchain install\n/);
  assert.doesNotMatch(start.text, /pwsh|Start-Process/i);
  assert.match(start.text, /if: inputs.toolchain_started != 'true'/);
  const builder = YAML.parse(workflow).jobs["windows-build"].steps;
  const launch = builder.findIndex((step) => step.id === "windows-rust");
  assert.ok(launch > 0 && launch < builder.findIndex((step) => step.env?.WINDOWS_SOURCES));
  assert.match(builder[launch].run, /TOOLCHAIN="\$channel" bash \.github\/actions\/rust-env\/toolchain.sh --start/);
  const settings = builder.find((step) => step.id === "env").with;
  assert.equal(settings.toolchain_started, "true");
  assert.equal(settings.toolchain, "${{ steps.windows-rust.outputs.channel }}");
  assert.match(start.text, /bash "\$GITHUB_ACTION_PATH\/toolchain\.sh" --start/);
  assert.match(readFileSync(SCRIPT, "utf8"), /nohup bash .* >\/dev\/null 2>&1 <\/dev\/null &$/m);
  const env = { RUNNER_OS: "Windows" };
  const cold = run({ env, fails: { install: 1 } });
  assert.equal(cold.status, "0", cold.log);
  assert.equal(cold.installs, 2);
  assert.match(cold.log, /installation completed in \d+s/);
  const warm = run({ env, installed: true, components: ["rustfmt", "clippy"] });
  assert.equal(warm.status, "0", warm.log);
  assert.equal(warm.installs, 0);
});

test("the Windows launch step releases its pipes before rustup can finish and publishes the worker result", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "rust worker-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const status = join(dir, "rust-toolchain.status");
  writeFileSync(status, "stale");
  writeExecutable(join(dir, "rustup"), `#!/bin/bash
until [ -f release ]; do
  (( SECONDS < 10 )) || exit 99
  sleep 0.05
done
echo "worker released" >&2
exit 42
`);
  const options = {
    cwd: dir, encoding: "utf8", timeout: 5000,
    env: {
      PATH: `${dir}:/usr/bin:/bin`, HOME: dir, RUNNER_OS: "Windows", RUNNER_TEMP: dir,
      GITHUB_ACTION_PATH: join(REPO, ".github/actions/rust-env"), RUST_TOOLCHAIN_RETRY_DELAYS: "",
    },
  };
  const start = spawnSync("bash", ["-c", runBlock(step(/name: Start the Rust toolchain install\n/).text)], options);
  assert.equal(start.status, 0, start.error?.message || start.stderr);
  assert.equal(existsSync(status), false);
  writeFileSync(join(dir, "release"), "");
  const wait = spawnSync("bash", ["-c", runBlock(step(/name: Rust toolchain\n/).text)], options);
  assert.equal(wait.status, 1, wait.error?.message || wait.stderr);
  assert.equal(readFileSync(status, "utf8").trim(), "42");
  assert.match(readFileSync(join(dir, "rust-toolchain.log"), "utf8"), /worker released/);
  assert.match(wait.stdout, /worker released[\s\S]*install failed with exit code 42/);
});

test("rust-env skips waiting on a background worker when rustup-key already verified the toolchain", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "rust-ready-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeExecutable(join(bin, "rustc"), '#!/bin/bash\necho "rustc 1.100.0 (ready)"\n');
  const ghPath = join(dir, "github-path");
  writeFileSync(ghPath, "");
  const wait = spawnSync("bash", ["--norc", "-c", runBlock(step(/name: Rust toolchain\n/).text)], {
    cwd: dir,
    encoding: "utf8",
    timeout: 5000,
    env: {
      PATH: `${bin}:/usr/bin:/bin`,
      HOME: dir,
      RUNNER_OS: "macOS",
      RUNNER_TEMP: dir,
      GITHUB_PATH: ghPath,
      TOOLCHAIN_READY: "true",
      USE_LLD: "false",
      USE_MOLD: "false",
    },
  });
  assert.equal(wait.status, 0, wait.stderr);
  assert.match(wait.stdout, /rustc 1\.100\.0 \(ready\)/);
  assert.match(readFileSync(ghPath, "utf8"), new RegExp(`${dir.replace(/[.+^${}()|[\]\\]/g, "\\$&")}/\\.cargo/bin`));
});

test("rust-env restores the pinned nextest binary and only saves main push misses", () => {
  const { steps } = YAML.parse(ACTION).runs;
  const index = steps.findIndex((step) => step.id === "nextest-cache");
  const [restore, install, stage, save] = steps.slice(index, index + 4);
  assert.match(restore.uses, /^actions\/cache\/restore@/);
  assert.equal(restore.if, "inputs.nextest == 'true'");
  assert.equal(install.uses, "./.github/actions/rust-env/install-nextest");
  assert.doesNotMatch(ACTION, /taiki-e\/install-action/);
  const [installer] = YAML.parse(readFileSync(join(REPO, install.uses, "action.yml"), "utf8")).runs.steps;
  assert.match(installer.uses, /^taiki-e\/install-action@[0-9a-f]{40}$/);
  assert.equal(installer.with.tool, "${{ inputs.tool }}");
  assert.match(install.with.tool, /^cargo-nextest@\d+\.\d+\.\d+$/);
  assert.equal(restore.with.key, "nextest-v1-${{ runner.os }}-${{ runner.arch }}-" + install.with.tool.split("@")[1]);
  assert.equal(install.if, "inputs.nextest == 'true' && steps.nextest-cache.outputs.cache-hit != 'true'");
  assert.equal(stage.if, install.if);
  assert.match(save.uses, /^actions\/cache\/save@/);
  assert.equal(save.if, install.if + " && github.event_name == 'push' && github.ref == 'refs/heads/main'");
  assert.equal(save.with.path, restore.with.path);
  assert.equal(save.with.key, "${{ steps.nextest-cache.outputs.cache-primary-key }}");
});

test("the toolchain cache restores before rustup starts, and only a push to main saves it", () => {
  const key = step(/- id: rustup-key\n/);
  const restore = step(/- id: rustup-cache\n/);
  const start = step(/name: Start the Rust toolchain install\n/);
  const wait = step(/name: Rust toolchain\n/);
  const save = step(/actions\/cache\/save@\S+\n {6}with:\n {8}path: \$\{\{ steps\.rustup-key\.outputs\.path \}\}/);
  assert.ok(key.index < restore.index && restore.index < start.index, "rustup sees the restored toolchain");
  assert.ok(wait.index < save.index, "the save waits for the install to finish");
  assert.match(restore.text, /uses: actions\/cache\/restore@/);
  assert.doesNotMatch(restore.text, /restore-keys/, "only the exact toolchain restores");
  const gate = save.text.match(/^ {4}- if: (.+)$/m)?.[1];
  assert.equal(gate, "steps.rustup-key.outputs.enabled == 'true' && steps.rustup-cache.outputs.cache-hit != 'true' && github.event_name == 'push' && github.ref == 'refs/heads/main'");
  assert.match(save.text, /key: \$\{\{ steps\.rustup-cache\.outputs\.cache-primary-key \}\}/);
  assert.match(restore.text, /path: \$\{\{ steps\.rustup-key\.outputs\.path \}\}/);
  const writers = ACTION.split(/\n(?=    - )/).filter((text) => /actions\/cache\/save@/.test(text) && /rustup/.test(text));
  assert.equal(writers.length, 1, "nothing else writes the toolchain cache");
});

const RAW_RUSTUP = /\brustup\s+(?:toolchain\s+install|component\s+add|target\s+add|install|update)\b|rustup-init|sh\.rustup\.rs/;

const CI_BUILD_SCRIPTS = ["packages/core-rs/scripts/build-xcframework.sh", "scripts/phonon/build-phonon-android"];

export function rawRustupInstalls(root) {
  const files = [
    ...readdirSync(join(root, ".github/workflows")).filter((name) => /\.ya?ml$/.test(name)).map((name) => `.github/workflows/${name}`),
    ...readdirSync(join(root, ".github/actions"), { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .flatMap((entry) => readdirSync(join(root, ".github/actions", entry.name)).map((name) => `.github/actions/${entry.name}/${name}`))
      .filter((path) => /\.(?:ya?ml|sh)$/.test(path)),
    ...CI_BUILD_SCRIPTS.filter((path) => existsSync(join(root, path))),
  ];
  return files.flatMap((path) =>
    readFileSync(join(root, path), "utf8")
      .split(/\r?\n/)
      .flatMap((line, index) => (RAW_RUSTUP.test(line.replace(/\bwith_retries\s+rustup\b/g, "")) ? [`${path}:${index + 1}: ${line.trim()}`] : [])),
  );
}

test("workflows, actions and the build scripts they run install Rust only through scripts/ci/rustup.sh or rust-env, which retry every download", () => {
  assert.deepEqual(rawRustupInstalls(REPO), [], "run scripts/ci/rustup.sh <rustup args> or use .github/actions/rust-env: a raw rustup download fails the job on the first static.rust-lang.org timeout");
});

test("the checker catches each way a workflow can download Rust without retries", () => {
  const dir = mkdtempSync(join(tmpdir(), "rust-toolchain-scan-"));
  try {
    mkdirSync(join(dir, ".github/workflows"), { recursive: true });
    mkdirSync(join(dir, ".github/actions/setup"), { recursive: true });
    const raw = [
      "rustup toolchain install --profile minimal",
      "rustup component add clippy rustfmt",
      "(cd packages/core-rs && rustup target add x86_64-unknown-linux-musl)",
      'curl -fsSLo "$init" "https://static.rust-lang.org/rustup/dist/$HOST/rustup-init.exe"',
      "curl -fsSL https://sh.rustup.rs | sh -s -- -y",
      "rustup install stable",
      "rustup update",
    ];
    const retried = [
      "scripts/ci/rustup.sh toolchain install --profile minimal",
      "../../scripts/ci/rustup.sh component add llvm-tools",
      '"$GITHUB_WORKSPACE/scripts/ci/rustup.sh" target add x86_64-apple-darwin',
      'RUSTUP_INIT_HOST="$AGENT_RUST_HOST" .agent-check-tools/scripts/ci/rustup.sh',
      "rustup show active-toolchain",
      "rustup set default-host x86_64-pc-windows-msvc",
      "uses: ./.github/actions/rust-env",
      'with_retries rustup toolchain install "$TOOLCHAIN" --profile minimal',
    ];
    writeFileSync(join(dir, ".github/workflows/ci.yml"), `jobs:\n  build:\n    steps:\n${[...raw, ...retried].map((line) => `      - run: ${line}`).join("\n")}\n`);
    writeFileSync(join(dir, ".github/actions/setup/action.yml"), "runs:\n  steps:\n    - run: rustup target add wasm32-unknown-unknown\n");
    writeFileSync(join(dir, ".github/actions/setup/install.sh"), "with_retries rustup component add clippy\ncurl https://sh.rustup.rs | sh\n");
    mkdirSync(join(dir, "packages/core-rs/scripts"), { recursive: true });
    writeFileSync(join(dir, "packages/core-rs/scripts/build-xcframework.sh"), 'rustup target add "${missing[@]}"\n');
    const found = rawRustupInstalls(dir);
    assert.deepEqual(found.map((hit) => hit.split(":").slice(0, 2).join(":")), [
      ...raw.map((_, index) => `.github/workflows/ci.yml:${index + 4}`),
      ".github/actions/setup/action.yml:3",
      ".github/actions/setup/install.sh:2",
      "packages/core-rs/scripts/build-xcframework.sh:1",
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("Phonon's Android build falls back to rustup when the helper script is absent", () => {
  const phonon = readFileSync(join(REPO, "scripts/phonon/build-phonon-android"), "utf8");
  assert.match(phonon, /^\[ -x "\$retriedRustup" \] \|\| retriedRustup=rustup$/m, "an older tools archive without the helper still builds");
});

function runHelper(args, { withRustup = true, env = {}, fails = {} } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "rustup-helper-"));
  try {
    const bin = join(dir, "bin");
    const state = join(dir, "state");
    const home = join(dir, "home");
    for (const path of [bin, state, home]) mkdirSync(path);
    writeFileSync(join(state, "rustup-source"), FAKE_RUSTUP);
    if (withRustup) writeExecutable(join(bin, "rustup"), FAKE_RUSTUP);
    writeExecutable(join(bin, "curl"), FAKE_CURL);
    writeExecutable(join(bin, "sleep"), '#!/bin/bash\nprintf \'sleep %s\\n\' "$1" >>"$FAKE_STATE/calls"\n');
    for (const [what, count] of Object.entries(fails)) writeFileSync(join(state, `${what}.fails`), String(count));
    const githubPath = join(dir, "github-path");
    writeFileSync(githubPath, "");
    const result = spawnSync("bash", [HELPER, ...args], {
      encoding: "utf8",
      timeout: 30_000,
      env: { PATH: `${bin}:/usr/bin:/bin`, HOME: home, RUNNER_TEMP: dir, FAKE_STATE: state, GITHUB_PATH: githubPath, ...env },
    });
    const calls = existsSync(join(state, "calls")) ? readFileSync(join(state, "calls"), "utf8").trim().split("\n").filter(Boolean) : [];
    return { ...result, calls, githubPath: readFileSync(githubPath, "utf8"), home };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("scripts/ci/rustup.sh retries a rustup download 5 and 15 seconds apart and fails after three attempts", () => {
  const recovered = runHelper(["component", "add", "llvm-tools"], { fails: { component: 2 } });
  assert.equal(recovered.status, 0, recovered.stdout + recovered.stderr);
  assert.deepEqual(recovered.calls, ["component add llvm-tools", "sleep 5", "component add llvm-tools", "sleep 15", "component add llvm-tools"]);
  assert.match(recovered.stdout, /::warning::rustup component add llvm-tools failed with exit code 1 on attempt 2 of 3; retrying in 15s/);
  const failed = runHelper(["target", "add", "x86_64-unknown-linux-musl"], { fails: { target: 99 } });
  assert.equal(failed.status, 1);
  assert.equal(failed.calls.filter((call) => call.startsWith("target add")).length, 3);
  assert.match(failed.stdout, /::error::rustup target add x86_64-unknown-linux-musl failed with exit code 1 after 3 attempts/);
  assert.equal(failed.githubPath, "", "a runner that already has rustup keeps its PATH");
});

test("scripts/ci/rustup.sh bootstraps a missing rustup with retries and hands its bin directory to later steps", () => {
  const outcome = runHelper(["toolchain", "install"], { withRustup: false, env: { RUST_TOOLCHAIN_RETRY_DELAYS: "0 0" }, fails: { curl: 1 } });
  assert.equal(outcome.status, 0, outcome.stdout + outcome.stderr);
  const downloads = outcome.calls.filter((call) => call.startsWith("curl "));
  assert.equal(downloads.length, 2);
  assert.match(downloads[0], /--proto =https --tlsv1\.2 -sSfL -o \S+\/rustup-init\.sh https:\/\/sh\.rustup\.rs$/);
  assert.ok(outcome.calls.includes("toolchain install"));
  assert.equal(outcome.githubPath, `${outcome.home}/.cargo/bin\n`);
});

test("scripts/ci/rustup.sh installs rustup for RUSTUP_INIT_HOST from static.rust-lang.org instead of guessing the host", () => {
  const outcome = runHelper([], { withRustup: false, env: { RUSTUP_INIT_HOST: "x86_64-pc-windows-msvc" } });
  assert.equal(outcome.status, 0, outcome.stdout + outcome.stderr);
  const download = outcome.calls.find((call) => call.startsWith("curl "));
  assert.match(download, /-o \S+\/rustup-init\.exe https:\/\/static\.rust-lang\.org\/rustup\/dist\/x86_64-pc-windows-msvc\/rustup-init\.exe$/);
  assert.ok(!outcome.calls.some((call) => /sh\.rustup\.rs/.test(call)));
});

test("scripts/ci/rustup.sh -h prints its usage and runs nothing", () => {
  const outcome = runHelper(["-h"]);
  assert.equal(outcome.status, 0);
  assert.match(outcome.stdout, /scripts\/ci\/rustup\.sh toolchain install \[args\]/);
  assert.deepEqual(outcome.calls, []);
});

function mainScopeOutputs(dir, env) {
  const out = join(dir, ".gh-output");
  writeFileSync(out, "");
  const result = spawnSync("bash", ["-c", runBlock(step(/- id: key\n/).text)], {
    cwd: dir,
    encoding: "utf8",
    env: { PATH: process.env.PATH, GITHUB_OUTPUT: out, PREFIX: "gpui-linux-v3", XCODE: "", LOCK: "deadbeef", TOOLCHAIN: "", ...env },
  });
  assert.equal(result.status, 0, result.stderr);
  return Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").map((line) => line.split(/=(.*)/s).slice(0, 2)));
}

test("GitHub-hosted main keys rotate at UTC window boundaries and default to daily", () => {
  const dir = mkdtempSync(join(tmpdir(), "rust-env-utc-"));
  try {
    const action = YAML.parse(ACTION);
    assert.equal(action.inputs.cache_window_hours.default, "");
    assert.equal(action.runs.steps.find((step) => step.id === "key").env.CACHE_WINDOW_HOURS, "${{ inputs.cache_window_hours }}");
    const { jobs } = YAML.parse(readFileSync(join(REPO, ".github/workflows/gpui.yml"), "utf8"));
    const lint = jobs["macos-lint"].steps.find((step) => step.id === "env").with;
    writeFileSync(join(dir, "date"), `#!/bin/bash
[ "$*" = "-u +%Y%m%d%H" ] || exit 2
echo "$STAMP"
`, { mode: 0o755 });
    const scope = (stamp, hours = action.inputs.cache_window_hours.default, environment = "github-hosted", components = "") => mainScopeOutputs(dir, {
      RUNNER_ENVIRONMENT: environment, COMPONENTS: components, CACHE_WINDOW_HOURS: hours, STAMP: stamp, PATH: dir + ":" + process.env.PATH,
    }).main_scope;
    for (const [stamp, bucket] of [["2026121908", "08"], ["2026121909", "08"], ["2026121910", "10"], ["2026121923", "22"], ["2026122000", "00"]]) {
      const daily = "main-deadbeef-" + stamp.slice(0, 8);
      assert.equal(scope(stamp), daily);
      assert.equal(scope(stamp, lint.cache_window_hours, "github-hosted", lint.components), daily + "-" + bucket);
      assert.equal(scope(stamp, "2", "self-hosted"), daily + "-" + bucket);
    }
    for (const environment of ["github-hosted", "self-hosted"]) {
      for (const invalid of ["0", "-1", "5", "25", "02", "1+1"]) {
        assert.throws(() => scope("2026121909", invalid, environment), /positive divisor of 24/);
      }
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("rust-env rotates Blacksmith and GitHub-hosted Clippy main keys with the Rust workspace", () => {
  const dir = mkdtempSync(join(tmpdir(), "rust-env-scope-"));
  try {
    const git = (...args) => {
      const res = spawnSync("git", args, {
        cwd: dir,
        encoding: "utf8",
        env: { ...process.env, GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" },
      });
      assert.equal(res.status, 0, res.stderr);
    };
    writeFileSync(join(dir, "rust-toolchain.toml"), PINNED_TOML);
    const fallback = mainScopeOutputs(dir, { RUNNER_ENVIRONMENT: "self-hosted" });
    assert.match(fallback.main_scope, /^main-deadbeef-\d{8}-[0-3]$/, "falls back to 6-hour bucket outside a git repo");
    const ghHosted = mainScopeOutputs(dir, { RUNNER_ENVIRONMENT: "github-hosted" });
    assert.match(ghHosted.main_scope, /^main-deadbeef-\d{8}$/, "github-hosted keeps daily scope");

    mkdirSync(join(dir, "crates/demo"), { recursive: true });
    mkdirSync(join(dir, "apps/site"), { recursive: true });
    writeFileSync(join(dir, "Cargo.toml"), "[workspace]\n");
    writeFileSync(join(dir, "crates/demo/lib.rs"), "pub fn a() {}\n");
    writeFileSync(join(dir, "apps/site/index.html"), "v1\n");
    git("init", "-q");
    git("add", "rust-toolchain.toml", "Cargo.toml", "crates/demo/lib.rs", "apps/site/index.html");
    git("commit", "-qm", "initial");

    const clippyScopes = () => ["clippy", "clippy rustfmt"].map((COMPONENTS) => mainScopeOutputs(dir, {
      RUNNER_ENVIRONMENT: "github-hosted", COMPONENTS, CACHE_WINDOW_HOURS: "2",
    }).main_scope);
    const windowedSelfHosted = mainScopeOutputs(dir, { RUNNER_ENVIRONMENT: "self-hosted", CACHE_WINDOW_HOURS: "2" });
    assert.match(windowedSelfHosted.main_scope, /^main-deadbeef-\d{8}-\d{2}$/, "explicit cache_window_hours throttles Blacksmith inside a git repo");
    const { jobs } = YAML.parse(readFileSync(join(REPO, ".github/workflows/gpui.yml"), "utf8"));
    const native = jobs.macos.steps.find((step) => step.id === "env").with;
    const nativeScope = () => mainScopeOutputs(dir, {
      RUNNER_ENVIRONMENT: "self-hosted", PREFIX: native.cache_prefix,
      CACHE_WINDOW_HOURS: native.cache_window_hours ?? YAML.parse(ACTION).inputs.cache_window_hours.default,
    });
    const first = nativeScope();
    assert.deepEqual(clippyScopes(), [first.main_scope, first.main_scope]);
    assert.match(first.main_scope, /^main-deadbeef-[0-9a-f]{12}$/, "Blacksmith hashes git tree/blob OIDs into a 12-char hex suffix");
    const ghInRepo = mainScopeOutputs(dir, { RUNNER_ENVIRONMENT: "github-hosted" });
    assert.match(ghInRepo.main_scope, /^main-deadbeef-\d{8}$/, "github-hosted still uses daily scope in a git repo");

    writeFileSync(join(dir, "apps/site/index.html"), "v2\n");
    git("add", "apps/site/index.html");
    git("commit", "-qm", "site only");
    const afterSite = nativeScope();
    assert.equal(afterSite.main_scope, first.main_scope, "unrelated changes outside Rust workspace inputs keep the same scope");

    git("sparse-checkout", "init", "--cone");
    git("sparse-checkout", "set", "crates");
    const sparse = nativeScope();
    assert.deepEqual(clippyScopes(), [first.main_scope, first.main_scope]);
    assert.equal(sparse.main_scope, first.main_scope, "sparse checkouts resolve the same HEAD:<path> OIDs");

    writeFileSync(join(dir, "crates/demo/lib.rs"), "pub fn b() {}\n");
    git("add", "crates/demo/lib.rs");
    git("commit", "-qm", "crate change");
    const afterCrate = nativeScope();
    assert.match(afterCrate.main_scope, /^main-deadbeef-[0-9a-f]{12}$/);
    assert.deepEqual(clippyScopes(), [afterCrate.main_scope, afterCrate.main_scope]);
    assert.equal(YAML.parse(ACTION).runs.steps.find((step) => step.id === "key").env.COMPONENTS, "${{ inputs.components }}");
    assert.notEqual(afterCrate.main_scope, first.main_scope, "a crate change immediately rotates Blacksmith main_scope");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("rust-env reports the Windows linker and prefers PATH, LLVM, then bundled LLD", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "windows linker "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const llvm = join(dir, "Program Files/LLVM/bin");
  const bin = join(dir, "bin");
  for (const path of [llvm, bin, join(dir, "lib")]) mkdirSync(path, { recursive: true });
  const script = runBlock(step(/name: Rust toolchain\n/).text).replaceAll("/c/Program Files/LLVM/bin", llvm);
  writeExecutable(join(bin, "cat"), '#!/bin/bash\nexec /bin/cat "$@"\n');
  writeExecutable(join(bin, "rustc"), '#!/bin/bash\necho "$HOME/lib"\n');
  writeExecutable(join(bin, "cygpath"), '#!/bin/bash\necho "$2"\n');
  writeFileSync(join(dir, "rust-toolchain.status"), "0");
  const env = {
    RUNNER_OS: "Windows", USE_LLD: "true", USE_MOLD: "false", HOME: dir, RUNNER_TEMP: dir,
    PATH: bin, GITHUB_PATH: join(dir, "path"), GITHUB_ENV: join(dir, "env"),
  };
  const run = (linker, message) => {
    writeFileSync(env.GITHUB_ENV, "");
    const result = spawnSync("/bin/bash", ["-c", script], { encoding: "utf8", env });
    assert.equal(result.status, 0, result.stderr);
    assert.ok(result.stdout.includes(message), result.stdout);
    assert.equal(readFileSync(env.GITHUB_ENV, "utf8"), linker ?
      `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=${linker}\nCARGO_TARGET_AARCH64_PC_WINDOWS_MSVC_LINKER=${linker}\n` : "");
  };
  run("", "::warning::No lld-link or bundled rust-lld found");
  writeExecutable(join(bin, "rust-lld.exe"), "#!/bin/bash\n");
  run(`${dir}/lib/../bin/rust-lld.exe`, "rust-lld.exe (bundled, link flavor)");
  writeExecutable(join(llvm, "lld-link.exe"), "#!/bin/bash\n");
  writeExecutable(join(llvm, "lld-link"), "#!/bin/bash\n");
  run("lld-link", `Windows MSVC linker: ${llvm}/lld-link`);
  writeExecutable(join(bin, "lld-link"), "#!/bin/bash\n");
  run("lld-link", `Windows MSVC linker: ${bin}/lld-link`);
});

test("rust-env defaults to native PowerShell for Defender on hosted and self-hosted Windows", () => {
  const defender = step(/name: Exclude Rust and the workspace from Windows Defender\n/);
  assert.equal(YAML.parse(ACTION).inputs.skip_defender.default, "false");
  assert.match(defender.text, /^ {6}if: runner\.os == 'Windows' && inputs\.skip_defender != 'true'$/m);
  assert.match(defender.text, /^ {6}shell: powershell$/m);
  assert.doesNotMatch(defender.text, /^ {6}shell: pwsh$/m);
});

test("gpui-cache-times.py records and restores timestamps cleanly under sparse checkout", () => {
  const dir = mkdtempSync(join(tmpdir(), "gpui-cache-times-sparse-"));
  try {
    const repo = join(dir, "repo");
    mkdirSync(join(repo, "crates/demo"), { recursive: true });
    mkdirSync(join(repo, "apps/site"), { recursive: true });
    writeFileSync(join(repo, "crates/demo/lib.rs"), "pub fn x() {}\n");
    writeFileSync(join(repo, "apps/site/index.html"), "site\n");
    const git = (...args) => {
      const res = spawnSync("git", args, {
        cwd: repo,
        encoding: "utf8",
        env: { ...process.env, GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" },
      });
      assert.equal(res.status, 0, res.stderr);
      return res.stdout.trim();
    };
    git("init", "-q");
    git("add", "-A");
    git("commit", "-qm", "init");
    const sha = git("rev-parse", "HEAD");
    const script = join(REPO, "scripts/ci/gpui-cache-times.py");
    const fullReceipt = join(dir, "full.json");
    const sparseReceipt = join(dir, "sparse.json");
    const targetTime = 1_700_000_000;
    utimesSync(join(repo, "crates/demo/lib.rs"), targetTime, targetTime);

    const recFull = spawnSync("python3", ["-I", script, "record", sha, fullReceipt], { cwd: repo, encoding: "utf8" });
    assert.equal(recFull.status, 0, recFull.stderr);
    assert.ok(JSON.parse(readFileSync(fullReceipt, "utf8"))["apps/site/index.html"], "full receipt includes apps/site");

    git("sparse-checkout", "init", "--cone");
    git("sparse-checkout", "set", "crates");
    assert.equal(existsSync(join(repo, "apps/site/index.html")), false, "sparse checkout excludes apps/site");

    const recSparse = spawnSync("python3", ["-I", script, "record", sha, sparseReceipt], { cwd: repo, encoding: "utf8" });
    assert.equal(recSparse.status, 0, recSparse.stderr);
    const sparseData = JSON.parse(readFileSync(sparseReceipt, "utf8"));
    assert.ok(sparseData["crates/demo/lib.rs"], "sparse receipt records materialized files");
    assert.equal(sparseData["apps/site/index.html"], undefined, "sparse receipt skips non-materialized files");

    utimesSync(join(repo, "crates/demo/lib.rs"), targetTime + 500, targetTime + 500);
    const restoreFullIntoSparse = spawnSync("python3", ["-I", script, "restore", sha, fullReceipt], { cwd: repo, encoding: "utf8" });
    assert.equal(restoreFullIntoSparse.status, 0, restoreFullIntoSparse.stderr);
    assert.equal(Math.floor(statSync(join(repo, "crates/demo/lib.rs")).mtimeMs / 1000), targetTime, "restoring a full receipt into a sparse checkout restores materialized files and skips missing ones");
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
