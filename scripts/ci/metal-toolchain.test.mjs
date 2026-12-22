import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..");
const script = join(here, "metal-toolchain.sh");

test("nothing but scripts/ci/metal-toolchain.sh downloads the Metal toolchain", () => {
  const found = execFileSync("git", ["-C", repo, "grep", "-l", "-e", ["-downloadComponent", "MetalToolchain"].join(" "), "--", ".github", "scripts"], { encoding: "utf8" })
    .split("\n")
    .filter(Boolean);
  assert.deepEqual(found, ["scripts/ci/metal-toolchain.sh"], "call scripts/ci/metal-toolchain.sh instead: it retries Apple's catalog and waits for the mount");
});

test("the Agent check workflow runs main's own CI scripts, never the checked-out branch's", () => {
  const workflow = readFileSync(join(repo, ".github/workflows/agent-check.yml"), "utf8");
  const steps = workflow.split("\n").filter((line) => !/^\s+description:/.test(line));
  const fromBranch = steps.filter((line) => /scripts\//.test(line) && !/\.agent-check-tools\/scripts\/|sparse-checkout: \/scripts\/ci\//.test(line));
  assert.deepEqual(fromBranch, [], "it runs on main's workflow against any branch, so its own steps take scripts from .agent-check-tools (github.workflow_sha)");
  assert.match(workflow, /ref: \$\{\{ github\.workflow_sha \}\}\n\s+path: \.agent-check-tools/);
});

function stubs(t, { failedFetches = 0, mountAfterPolls = 0, installed = false }) {
  const dir = mkdtempSync(join(tmpdir(), "metal-toolchain-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  mkdirSync(bin);
  const state = join(dir, "state");
  mkdirSync(state);
  if (installed) writeFileSync(join(state, "mounted"), "");
  const write = (name, body) => {
    writeFileSync(join(bin, name), `#!/bin/bash\nstate=${JSON.stringify(state)}\n${body}\n`);
    chmodSync(join(bin, name), 0o755);
  };
  write("xcrun", '[ "$1" = metal ] && [ -e "$state/mounted" ]');
  write(
    "xcodebuild",
    `echo "$*" >> "$state/calls"
case "$1" in
  -downloadComponent)
    n=$(( $(cat "$state/fetches" 2>/dev/null || echo 0) + 1 )); echo $n > "$state/fetches"
    [ $n -gt ${failedFetches} ] || { echo "xcodebuild: error: Failed fetching catalog" >&2; exit 70; }
    touch "$state/downloaded" ;;
  -showComponent)
    n=$(( $(cat "$state/polls" 2>/dev/null || echo 0) + 1 )); echo $n > "$state/polls"
    [ -e "$state/downloaded" ] && [ $n -ge ${mountAfterPolls} ] && touch "$state/mounted"; true ;;
  -version) echo "Build version 27A1" ;;
esac`,
  );
  write("sleep", 'echo "$1" >> "$state/sleeps"');
  const run = () => spawnSync(script, [], { encoding: "utf8", env: { ...process.env, PATH: `${bin}:${process.env.PATH}` } });
  const read = (name) => {
    try {
      return readFileSync(join(state, name), "utf8").trim().split("\n").filter(Boolean);
    } catch {
      return [];
    }
  };
  return { run, read, dir, bin };
}

test("an installed toolchain is left alone", (t) => {
  const { run, read } = stubs(t, { installed: true });
  assert.equal(run().status, 0);
  assert.deepEqual(read("calls"), []);
});

test("failed catalog fetches are retried 20 and 40 s apart, then it waits for the mount", (t) => {
  const { run, read } = stubs(t, { failedFetches: 2, mountAfterPolls: 3 });
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  assert.equal(read("fetches")[0], "3");
  assert.deepEqual(read("sleeps"), ["20", "40", "5", "5"]);
});

test("four failed fetches fail with Apple's catalog named", (t) => {
  const { run, read } = stubs(t, { failedFetches: 4 });
  const result = run();
  assert.equal(result.status, 1);
  assert.match(result.stderr, /catalog didn't serve the Metal toolchain after 4 tries/);
  assert.deepEqual(read("sleeps"), ["20", "40", "60"]);
});

test("a download that never mounts fails after 30 s with the Xcode build", (t) => {
  const { run, read } = stubs(t, { mountAfterPolls: 1000 });
  const result = run();
  assert.equal(result.status, 1);
  assert.match(result.stderr, /didn't mount for Xcode 27A1/);
  assert.equal(read("sleeps").length, 6);
});

test("the native and bundle jobs defer installation until compilation for complete shader pairs", (t) => {
  const { dir, bin, read } = stubs(t, {});
  const config = (file) => YAML.parse(readFileSync(join(repo, ".github", file), "utf8"));
  const { macos, bundle } = config("workflows/gpui.yml").jobs;
  const [check, bundleCheck] = [macos, bundle].map((job) => job.steps.find((step) => step.run?.includes("metal-inputs.py cached")));
  assert.equal(bundleCheck.run, check.run);
  const save = config("actions/rust-cache-save/action.yml").runs.steps.find((step) => step.run?.includes("metal-inputs.py record"));
  const stamp = "target/gpui-metal-inputs.sha256";
  const output = config("actions/rust-env/action.yml").outputs.metal_stamp.value;
  assert.ok(output.includes("inputs.metal == 'if-needed'") && output.includes(stamp));
  for (const name of ["scripts", "third_party", "Cargo.lock", "rust-toolchain.toml"]) symlinkSync(join(repo, name), join(dir, name));
  const env = {
    ...process.env, PATH: `${bin}:${process.env.PATH}`, XCODE: "27A1", METAL_STAMP: stamp,
    RUNNER_OS: "macOS", RECORD_TIMES: "false",
    RUNNER_TEMP: dir, GITHUB_WORKSPACE: dir, GITHUB_PATH: join(dir, "paths"),
  };
  const run = (step) => execFileSync("bash", ["-ec", step.run], { cwd: dir, env, encoding: "utf8" });
  const out = join(dir, "target/debug/build/gpui_apple/abcd/out");
  mkdirSync(out, { recursive: true });
  for (const name of ["shaders.metallib", "shaders.stamp"]) writeFileSync(join(out, name), "shader");
  run(save);
  assert.match(run(check), /Found cached GPUI Metal shaders/);
  assert.deepEqual(read("calls"), []);
  const fallback = join(readFileSync(env.GITHUB_PATH, "utf8").trim(), "xcrun");
  const invoke = (...args) => execFileSync("bash", ["-ec", 'exec() { echo "$@"; }; source "$0"', fallback, ...args], { env, encoding: "utf8" });
  assert.equal(invoke("--show-sdk-path").trim(), "/usr/bin/xcrun --show-sdk-path");
  assert.deepEqual(read("calls"), []);
  const compile = ["-sdk", "macosx", "metal", "-gline-tables-only", "-mmacosx-version-min=14.0", "-MO", "-c", "shaders.metal", "-include", "scene.h", "-o", "shaders.air"];
  assert.equal(invoke(...compile).trim(), ["/usr/bin/xcrun", ...compile].join(" "));
  assert.equal(invoke("-sdk", "macosx", "metallib", "shaders.air", "-o", "shaders.metallib").trim(), "/usr/bin/xcrun -sdk macosx metallib shaders.air -o shaders.metallib");
  assert.equal(read("fetches")[0], "1");
  rmSync(join(dir, "state/mounted"));
  assert.match(run(bundleCheck), /Found cached GPUI Metal shaders/);
  rmSync(join(dir, stamp));
  assert.match(run(check), /Found cached GPUI Metal shaders/);
  env.XCODE = "";
  run(check);
  assert.equal(read("fetches")[0], "2");
  rmSync(join(dir, "state/mounted"));
  env.XCODE = "27A2";
  writeFileSync(join(out, "shaders.stamp"), "");
  run(check);
  assert.equal(read("fetches")[0], "3");
  rmSync(join(dir, "state/mounted"));
  rmSync(join(dir, "target"), { recursive: true });
  run(check);
  assert.equal(read("fetches")[0], "4");
  rmSync(join(dir, "state/mounted"));
  writeFileSync(join(bin, "python3"), "#!/bin/bash\nexit 2\n", { mode: 0o755 });
  run(bundleCheck);
  assert.equal(read("fetches")[0], "5");
});

test("xcode-cache-build reads version.plist without invoking xcodebuild and falls back when absent", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "xcode-cache-build-test-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  const contents = join(dir, "Xcode.app/Contents");
  const devDir = join(contents, "Developer");
  mkdirSync(bin, { recursive: true });
  mkdirSync(devDir, { recursive: true });
  writeFileSync(
    join(contents, "version.plist"),
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>ProductBuildVersion</key><string>27C47</string></dict></plist>
`,
  );
  writeFileSync(
    join(bin, "plutil"),
    `#!/bin/bash\n[ "$1" = -extract ] && [ "$3" = raw ] || exit 1\nexec env -u DEVELOPER_DIR python3 -I -c 'import plistlib, sys; print(plistlib.load(open(sys.argv[2], "rb"))[sys.argv[1]])' "$2" "$4"\n`,
    { mode: 0o755 },
  );
  const calls = join(dir, "xcodebuild.calls");
  writeFileSync(
    join(bin, "xcodebuild"),
    `#!/bin/bash\necho "$*" >> ${JSON.stringify(calls)}\necho "Xcode 27.0"\necho "Build version 27F99"\n`,
    { mode: 0o755 },
  );
  const out = join(dir, "github.out");
  const env = { ...process.env, PATH: `${bin}:${process.env.PATH}`, DEVELOPER_DIR: devDir, GITHUB_OUTPUT: out };
  const fromPlist = spawnSync(join(here, "xcode-cache-build.sh"), [], { encoding: "utf8", env });
  assert.equal(fromPlist.status, 0, fromPlist.stderr);
  assert.equal(readFileSync(out, "utf8").trim(), "build=27C47");
  assert.throws(() => readFileSync(calls, "utf8"));

  rmSync(join(contents, "version.plist"));
  writeFileSync(out, "");
  const fallback = spawnSync(join(here, "xcode-cache-build.sh"), [], { encoding: "utf8", env });
  assert.equal(fallback.status, 0, fallback.stderr);
  assert.equal(readFileSync(out, "utf8").trim(), "build=27F99");
  assert.equal(readFileSync(calls, "utf8").trim(), "-version");
});

test("metal-fallback xcrun waits for background Metal installation and surfaces failures", (t) => {
  const { dir, bin, read } = stubs(t, {});
  const statusFile = join(dir, "metal.rc");
  const logFile = join(dir, "metal.log");
  writeFileSync(logFile, "background metal setup\n");
  const fallback = join(repo, "scripts/ci/metal-fallback/xcrun");
  const env = {
    ...process.env,
    PATH: `${bin}:${process.env.PATH}`,
    RUNNER_TEMP: dir,
    GITHUB_WORKSPACE: repo,
    ARDIA_METAL_STATUS_FILE: statusFile,
    ARDIA_METAL_LOG_FILE: logFile,
  };
  const invoke = (...args) =>
    spawnSync("bash", ["-ec", 'exec() { echo "$@"; }; source "$0"', fallback, ...args], { env, encoding: "utf8" });

  writeFileSync(statusFile, "1\n");
  const failed = invoke("-sdk", "macosx", "metal", "-v");
  assert.equal(failed.status, 1);
  assert.match(failed.stderr, /background metal setup/);
  assert.match(failed.stderr, /::error::metal failed/);
  assert.deepEqual(read("calls"), []);

  rmSync(statusFile);
  const delayed = spawnSync(
    "bash",
    [
      "-ec",
      '(sleep 0.3; printf "0\\n" > "$ARDIA_METAL_STATUS_FILE.part" && mv "$ARDIA_METAL_STATUS_FILE.part" "$ARDIA_METAL_STATUS_FILE") & exec() { echo "$@"; }; source "$0" -sdk macosx metal -v',
      fallback,
    ],
    { env, encoding: "utf8" },
  );
  assert.equal(delayed.status, 0, delayed.stderr);
  assert.equal(delayed.stdout.trim(), "/usr/bin/xcrun -sdk macosx metal -v");
  assert.match(delayed.stderr, /background metal setup/);
  assert.deepEqual(read("calls"), []);
});

test("release Metal setup defers on cached shaders and propagates a background install failure", (t) => {
  const { dir, bin, read } = stubs(t, { failedFetches: 4 });
  const { jobs } = YAML.parse(readFileSync(join(repo, ".github/workflows/release.yml"), "utf8"));
  const target = join(dir, ".gpui-target");
  mkdirSync(join(dir, "prep"));
  const env = {
    ...process.env, PATH: bin + ":" + process.env.PATH, XCODE: "27A1", MATCHED: "main",
    RUNNER_TEMP: dir, GITHUB_WORKSPACE: repo, GITHUB_PATH: join(dir, "paths"), GITHUB_ENV: join(dir, "env"), GPUI_TREE: repo, GPUI_TARGET_DIR: target,
  };
  for (const job of [jobs.build, jobs["intel-build"]]) {
    env.METAL_PROFILE = job.env.METAL_PROFILE;
    const out = join(target, env.METAL_PROFILE, "build/gpui_apple/hash/out");
    mkdirSync(out, { recursive: true });
    for (const name of ["shaders.metallib", "shaders.stamp"]) writeFileSync(join(out, name), "shader");
    const record = job.steps.find((s) => s.id === "prepare-cache").run.split("\n").find((line) => line.includes("metal-inputs.py record"));
    execFileSync("bash", ["-ec", record], { cwd: repo, env });
    const check = job.steps.find((s) => s.id === "metal").run + "\nwait_bg metal";
    const run = (extra) => {
      rmSync(join(dir, "prep/metal.rc"), { force: true });
      writeFileSync(env.GITHUB_ENV, "");
      return spawnSync("bash", ["-ec", check], { cwd: repo, env: { ...env, ...extra }, encoding: "utf8", timeout: 15000 });
    };
    const warm = run({});
    assert.equal(warm.status, 0, warm.stderr);
    assert.match(warm.stdout, /Found cached GPUI Metal shaders/);
    assert.equal(readFileSync(env.GITHUB_PATH, "utf8").trim().split("\n").at(-1), join(repo, "scripts/ci/metal-fallback"));
    assert.equal(readFileSync(env.GITHUB_ENV, "utf8"), "");
    if (job === jobs.build) {
      assert.deepEqual(read("calls"), []);
      const cold = run({ MATCHED: "" });
      assert.equal(cold.status, 1);
      assert.match(cold.stdout, /metal failed/);
      assert.match(readFileSync(env.GITHUB_ENV, "utf8"), /ARDIA_METAL_STATUS_FILE=.*\/prep\/metal\.rc/);
      assert.match(readFileSync(env.GITHUB_ENV, "utf8"), /ARDIA_METAL_LOG_FILE=.*\/prep\/metal\.log/);
    } else {
      const changed = run({ XCODE: "27A2" });
      assert.match(changed.stdout, /Found cached GPUI Metal shaders/);
      assert.equal(read("fetches")[0], "4");
      rmSync(join(out, "shaders.stamp"));
      assert.equal(run({}).status, 0);
      assert.equal(changed.status, 0, changed.stderr);
      assert.equal(read("fetches")[0], "5");
    }
  }
});
