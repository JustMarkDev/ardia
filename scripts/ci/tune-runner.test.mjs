import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import YAML from "yaml";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const SCRIPT = join(REPO, "scripts/ci/tune-runner.sh");

function parseEnvFile(text) {
  const entries = {};
  for (const line of text.split(/\r?\n/)) {
    if (!line) continue;
    const eq = line.indexOf("=");
    assert.notEqual(eq, -1, `invalid GITHUB_ENV line: ${line}`);
    entries[line.slice(0, eq)] = line.slice(eq + 1);
  }
  return entries;
}

function runWithMocks(mocks, extraEnv = {}) {
  const dir = mkdtempSync(join(tmpdir(), "tune-runner-test-"));
  const binDir = join(dir, "bin");
  const envFile = join(dir, "github-env");
  const logFile = join(dir, "calls.log");
  try {
    mkdirSync(binDir, { recursive: true });
    writeFileSync(envFile, "");
    writeFileSync(logFile, "");
    for (const [name, body] of Object.entries(mocks)) {
      const target = join(binDir, name);
      writeFileSync(target, `#!/usr/bin/env bash\n${body}\n`);
      chmodSync(target, 0o755);
    }
    const result = spawnSync("bash", [SCRIPT], {
      encoding: "utf8",
      env: {
        PATH: `${binDir}:${process.env.PATH ?? "/usr/bin:/bin:/usr/sbin:/sbin"}`,
        HOME: dir,
        GITHUB_ENV: envFile,
        CALLS_LOG: logFile,
        ...extraEnv,
      },
    });
    return {
      result,
      exported: parseEnvFile(readFileSync(envFile, "utf8")),
      calls: readFileSync(logFile, "utf8").trim().split("\n").filter(Boolean),
    };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("tune-runner.sh prints help and rejects unknown flags", () => {
  const help = spawnSync("bash", [SCRIPT, "-h"], { encoding: "utf8" });
  assert.equal(help.status, 0, help.stderr);
  assert.match(help.stdout, /nodiscard/);
  assert.match(help.stdout, /--eatmydata/);
  const bad = spawnSync("bash", [SCRIPT, "--unknown"], { encoding: "utf8" });
  assert.equal(bad.status, 64);
});

test("tune-runner.sh enables nodiscard, sysctl writeback and cache tuning, parallel git checkout, and opt-in eatmydata", () => {
  const text = readFileSync(SCRIPT, "utf8");
  assert.match(text, /mount -o remount,nodiscard \//);
  assert.match(text, /vm\.dirty_background_ratio=50/);
  assert.match(text, /vm\.dirty_ratio=80/);
  assert.match(text, /vm\.swappiness=1/);
  assert.match(text, /vm\.vfs_cache_pressure=10/);
  assert.match(text, /checkout\.workers 0/);
  assert.match(text, /LD_PRELOAD=/);
  assert.match(text, /if \[ "\$eatmydata" != true \]/);
});

test("tune-runner.sh exports CPU and RAM saturation env vars on macOS and clamps NODE_OPTIONS", () => {
  const makeMocks = (cpus, memBytes) => ({
    uname: 'echo "Darwin"',
    git: 'echo "git $*" >> "$CALLS_LOG"',
    sudo: 'echo "sudo $*" >> "$CALLS_LOG"',
    sysctl: `case "$2" in hw.ncpu) echo "${cpus}" ;; hw.memsize) echo "${memBytes}" ;; esac`,
  });

  const big = runWithMocks(makeMocks(16, 32 * 1024 * 1024 * 1024));
  assert.equal(big.result.status, 0, big.result.stderr);
  assert.deepEqual(big.exported, {
    CARGO_HTTP_MULTIPLEXING: "true",
    CARGO_BUILD_PIPELINING: "true",
    ZSTD_NBTHREADS: "0",
    XZ_OPT: "-T0",
    MAKEFLAGS: "-j16",
    CMAKE_BUILD_PARALLEL_LEVEL: "16",
    RAYON_NUM_THREADS: "16",
    NODE_OPTIONS: "--max-old-space-size=12288",
  });

  const medium = runWithMocks(makeMocks(4, 16 * 1024 * 1024 * 1024));
  assert.equal(medium.result.status, 0, medium.result.stderr);
  assert.equal(medium.exported.NODE_OPTIONS, "--max-old-space-size=8192");
  assert.equal(medium.exported.MAKEFLAGS, "-j4");

  const floor = runWithMocks(makeMocks(4, 4 * 1024 * 1024 * 1024));
  assert.equal(floor.result.status, 0, floor.result.stderr);
  assert.equal(floor.exported.NODE_OPTIONS, "--max-old-space-size=4096");

  const small = runWithMocks(makeMocks(2, 2 * 1024 * 1024 * 1024));
  assert.equal(small.result.status, 0, small.result.stderr);
  assert.equal("NODE_OPTIONS" in small.exported, false);
});

test("tune-runner.sh never overrides env vars explicitly set by the caller", () => {
  const run = runWithMocks(
    {
      uname: 'echo "Darwin"',
      git: 'echo "git $*" >> "$CALLS_LOG"',
      sudo: 'echo "sudo $*" >> "$CALLS_LOG"',
      sysctl: 'case "$2" in hw.ncpu) echo "8" ;; hw.memsize) echo "17179869184" ;; esac',
    },
    {
      CARGO_HTTP_MULTIPLEXING: "false",
      XZ_OPT: "-T2",
      MAKEFLAGS: "-j2",
      CMAKE_BUILD_PARALLEL_LEVEL: "2",
      RAYON_NUM_THREADS: "2",
      NODE_OPTIONS: "--max-old-space-size=2048",
    },
  );
  assert.equal(run.result.status, 0, run.result.stderr);
  assert.deepEqual(run.exported, {
    CARGO_BUILD_PIPELINING: "true",
    ZSTD_NBTHREADS: "0",
  });
});

test("tune-runner.sh applies Linux mount and VM sysctls and exports Linux CPU env vars", () => {
  const run = runWithMocks({
    uname: 'echo "Linux"',
    nproc: 'echo "12"',
    free: 'printf "              total        used        free\\nMem:          16384        1000       15384\\n"',
    git: 'echo "git $*" >> "$CALLS_LOG"',
    sudo: 'shift; echo "priv $*" >> "$CALLS_LOG"',
    mount: 'echo "priv mount $*" >> "$CALLS_LOG"',
    sysctl: 'echo "priv sysctl $*" >> "$CALLS_LOG"',
  });
  assert.equal(run.result.status, 0, run.result.stderr);
  assert.equal(run.exported.MAKEFLAGS, "-j12");
  assert.equal(run.exported.CMAKE_BUILD_PARALLEL_LEVEL, "12");
  assert.equal(run.exported.RAYON_NUM_THREADS, "12");
  assert.ok(run.calls.some((line) => line.includes("mount -o remount,nodiscard /")), run.calls.join("\n"));
  assert.ok(
    run.calls.some(
      (line) =>
        line.includes("sysctl -q -w") &&
        line.includes("vm.swappiness=1") &&
        line.includes("vm.vfs_cache_pressure=10"),
    ),
    run.calls.join("\n"),
  );
});

test("tune-runner.sh detects Windows CPU fallback and skips Linux sysctls", () => {
  const run = runWithMocks(
    {
      uname: 'echo "MINGW64_NT-10.0"',
      nproc: "exit 1",
      wmic: 'printf "TotalPhysicalMemory  \\r\\n17179869184          \\r\\n"',
      git: 'echo "git $*" >> "$CALLS_LOG"',
      sudo: 'echo "sudo $*" >> "$CALLS_LOG"',
      mount: 'echo "mount $*" >> "$CALLS_LOG"',
      sysctl: 'echo "sysctl $*" >> "$CALLS_LOG"',
    },
    { NUMBER_OF_PROCESSORS: "8" },
  );
  assert.equal(run.result.status, 0, run.result.stderr);
  assert.equal(run.exported.MAKEFLAGS, "-j8");
  assert.equal(run.exported.CMAKE_BUILD_PARALLEL_LEVEL, "8");
  assert.equal(run.exported.RAYON_NUM_THREADS, "8");
  assert.equal(
    run.calls.some((line) => /^(?:sudo|mount|sysctl)\b/.test(line)),
    false,
    run.calls.join("\n"),
  );
});

test("durability test, live smoke, release, and ASan jobs never enable eatmydata so LD_PRELOAD stays clean", () => {
  const load = (name) => YAML.parse(readFileSync(join(REPO, ".github/workflows", name), "utf8"));
  const eatmydataValues = (job) =>
    (job.steps || [])
      .filter((step) => step && step.uses === "./.github/actions/tune-runner")
      .map((step) => String(step.with?.eatmydata ?? "false"));

  const gpui = load("gpui.yml");
  assert.ok(gpui.jobs["linux-test"], "gpui.yml defines linux-test");
  for (const val of eatmydataValues(gpui.jobs["linux-test"])) {
    assert.equal(val, "false", "gpui.yml linux-test must not preload eatmydata");
  }

  const linux = load("linux.yml");
  assert.ok(linux.jobs["gpui-verify"], "linux.yml defines gpui-verify");
  for (const val of eatmydataValues(linux.jobs["gpui-verify"])) {
    assert.equal(val, "false", "linux.yml gpui-verify must not preload eatmydata");
  }
  assert.ok(linux.jobs["gpui-x64"], "linux.yml defines gpui-x64");
  for (const val of eatmydataValues(linux.jobs["gpui-x64"])) {
    assert.notEqual(val, "true", "linux.yml gpui-x64 must gate eatmydata off in release mode");
    if (val !== "false") {
      assert.match(val, /RELEASE_MODE\s*!=\s*'true'/, "linux.yml gpui-x64 eatmydata must disable itself in release mode");
    }
  }

  const fixtures = load("linux-engine-fixtures.yml");
  for (const [id, job] of Object.entries(fixtures.jobs || {})) {
    for (const val of eatmydataValues(job)) {
      assert.equal(val, "false", `linux-engine-fixtures.yml job ${id} must not preload eatmydata`);
    }
  }
});

test("tune-runner composite action resolves the script from github.workspace so subdirectory jobs work", () => {
  const action = readFileSync(join(REPO, ".github/actions/tune-runner/action.yml"), "utf8");
  assert.match(action, /working-directory: \$\{\{ github\.workspace \}\}/);
  assert.match(action, /"\$GITHUB_WORKSPACE\/scripts\/ci\/tune-runner\.sh"/);
});
