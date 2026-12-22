import { spawn, spawnSync } from "node:child_process";
import * as fs from "node:fs";
import { appendFileSync, existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { availableParallelism, tmpdir } from "node:os";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { scansPath as pipefailLintScans } from "../lint-pipefail-readers.mjs";

const SKIP_REPORTER = new URL("./skip-reporter.mjs", import.meta.url).href;
const NEEDS_A_MAC = /\b(?:macos|mac|appkit|mach-o|plutil|plistbuddy|lipo|codesign|bsd stat)\b|\/applications\b/i;
const RUN_BY_ANOTHER_WORKFLOW = [
  /^needs [\w, -]+ \(the Linux workflow installs them\)$/,
  /^runs only as root$/,
  /^root never hands over$/,
  /^requires cargo, rustc, git, tar, zstd and python3$/,
  /^needs the history back to [0-9a-f]+ \(fetch-depth: 0\)$/,
  /^needs clang with its profile runtime and llvm-profdata$/,
  /^needs Clang and llvm-profdata$/,
  /^needs lsof and (?:flock|lockf|a user who can be refused)$/,
  /^needs origin\/main$/,
];
const RUN_BY_NO_JOB_YET = [
  /^no v\* tags in this clone$/,
  /^needs cargo and this workspace's dependencies already fetched$/,
  /^pnpm isn't installed$/,
  /^needs lld-link$/,
];
const FULL_RUN_SHARDS = [1, 2, 3, 4];
const SMALL_SUBSET_FILE_LIMIT = 20;
const HEAVY_WEIGHT_THRESHOLD = 150;
const SHARD_ONE_BASE_PENALTY = 12;
const SHARD_ONE_DOCS_PENALTY = 36;
const SHARD_ONE_PIN_PENALTY = 28;

const HEAVY_SECONDS = {
  "scripts/ci/workflow-paths.test.mjs": 48,
  "scripts/agent/run.test.mjs": 45,
  "scripts/linux/smoke-gpui-wayland.test.mjs": 37,
  "scripts/linux/smoke-gpui.test.mjs": 36,
  "scripts/linux/smoke-gpui-wayland-input.test.mjs": 29,
  "scripts/agent/locked.test.mjs": 28,
  "scripts/find-replace-page.test.mjs": 22,
  "scripts/symbolicate-crash.test.mjs": 21,
  "scripts/ci/workflow-embeds.test.mjs": 18,
  "engine/engine-key.test.mjs": 17,
  "scripts/release/appcast.test.mjs": 16,
  "scripts/gpui-checks.test.mjs": 16,
  "scripts/release/preflight.test.mjs": 16,
  "scripts/gpui-checks-touched.test.mjs": 15,
  "scripts/page-media-scripts.test.mjs": 14,
  "packages/ardiacore/tests/ubo-hiding-cleanup.test.mjs": 14,
  "scripts/release/publish.test.mjs": 14,
  "scripts/release/official-plugins.test.mjs": 14,
  "scripts/agent/warm-main.test.mjs": 14,
  "scripts/gpui-invariants.test.mjs": 13,
  "scripts/ci/linux-fixture-scope.test.mjs": 13,
  "packages/ardiacore/tests/ubo-dom-watcher.test.mjs": 13,
  "scripts/linux/smoke-gpui-record.test.mjs": 13,
  "scripts/linux/release-assets.test.mjs": 13,
  "scripts/linux/drm-check.test.mjs": 12,
  "scripts/agent/deadline.test.mjs": 11,
  "scripts/benchmarks/desktop/processes.test.mjs": 10,
  "scripts/agent/film-android.test.mjs": 10,
  "scripts/lib/worktree-deps.test.mjs": 10,
  "scripts/release/smoke-harness.test.mjs": 9,
  "scripts/build-gpui-macos-engine-fallback.test.mjs": 9,
  "scripts/agent/guard-git.test.mjs": 9,
  "packages/ardiacore/tests/mac-crash-guards-wiring.test.mjs": 8,
  "apps/browser/src/boundaries.test.mjs": 8,
  "scripts/ci/select-root-tests.test.mjs": 7,
  "scripts/release/artifact-entry-fetch.test.mjs": 7,
  "scripts/verify-packaged-features.test.mjs": 7,
  "scripts/agent/disk-guard.test.mjs": 7,
  "scripts/lib/cargo-path.test.mjs": 6,
  "scripts/agent/ci-status.test.mjs": 6,
  "packages/ardiacore/tests/engine-match.test.mjs": 5,
  "scripts/test-lab/test-lab.test.mjs": 5,
  "scripts/agent/land.test.mjs": 5,
  "scripts/agent/pick-host.test.mjs": 5,
  "scripts/linux/ardia-update.test.mjs": 5,
  "scripts/release/update-tap.test.mjs": 5,
  "scripts/engine/upstream-pins.test.mjs": 5,
  "packages/ardiacore/tests/ubo-my-filters.test.mjs": 4,
  "packages/ardiacore/tests/fullscreen-own-capture-wiring.test.mjs": 4,
  "scripts/benchmarks/desktop/bench-sweep.test.mjs": 4,
  "scripts/agent/guard-kill.test.mjs": 4,
};

const FULL_RUN_FILES = new Set([
  "package.json",
  "pnpm-lock.yaml",
  "pnpm-workspace.yaml",
  ".nvmrc",
  ".github/workflows/checks.yml",
]);

const TEST_FILE_PATTERN = /\.test\.[cm]?[jt]sx?$|(?:-test\.mjs|Tests\.swift|Test\.kt)$|(?:^|\/)test_[^/]+\.py$/;
const GPUI_CORE_PATTERN = /^(?:crates|third_party\/gpui)\//;
const GPUI_MANIFEST_FILES = new Set(["Cargo.toml", "Cargo.lock", "clippy.toml", "rust-toolchain.toml", "version.env"]);
const WORKFLOW_PATHS_CRATE_TRIGGER = /(?:^|\/)Cargo\.toml$|\/(?:icons|resources)\/|\.icns$/;
const CARGO_PATH_CONSUMERS = new Set([
  "scripts/agent/locked",
  "scripts/agent/warm-main",
  "scripts/agent/warm-main-lib.mjs",
  "scripts/linux/build-gpui.sh",
  "scripts/linux/release.sh",
  "scripts/linux/update-verify.sh",
]);
const GPUI_INVARIANTS_SCAN_PATTERN = /^(?:(?:crates|engine|packages|apps|scripts|third_party\/gpui)\/.*\.(?:rs|mm|m|h|hh|c|cc|cpp|swift|kt|java|toml|json|ya?ml|js|cjs|mjs|ts|tsx|py|sh)|.*\.(?:rs|mm?|swift))$/s;
const PRIVACY_SCAN_PATTERN = /^(?:crates|engine|packages|scripts\/windows\/engine)\/|^spec\/privacy\.md$|^apps\/browser\/official-plugins\.json$/;
const OFFICIAL_PLUGINS_LINUX_IMPORTS = new Set(["scripts/linux/runtime_files.py", "scripts/linux/elf_fixture.py"]);
const UBO_SOURCE_PATTERN = /^crates\/(?:ardia-app\/resources\/ubo\.sh|ardia-app\/src\/content_blocker\/|ardia-ui\/src\/settings\/data\.rs)/;
const MOBILE_OR_CLI_PATTERN = /^apps\/(?:phone|android|iphone|cli)\//;
const SCANNED_ONLY_APP_PATTERN = /^apps\/(?:bot|dashboard|videos)\//;
const DOT_CONFIG_PATTERN = /^\.(?:github|agents|claude|config)\//;

export function readRootTestGlobs(pkgPath = "package.json") {
  const script = JSON.parse(readFileSync(pkgPath, "utf8")).scripts["test:root"];
  const tokens = script.trim().split(/\s+/);
  return tokens
    .slice(tokens.indexOf("--test") + 1)
    .filter((token) => !token.startsWith("-"))
    .map((token) => token.replace(/^"|"$/g, ""));
}

export function globToRegExp(glob) {
  const escaped = glob
    .replace(/[.+^${}()|[\]\\]/g, "\\$&")
    .replace(/\*\*\//g, "\u0001")
    .replace(/\*\*/g, "\u0000")
    .replace(/\*/g, "[^/]*")
    .replace(/\u0000/g, ".*")
    .replace(/\u0001/g, "(?:.*/)?");
  return new RegExp(`^${escaped}$`, "s");
}

export function selectGlobs({ eventName, fullCi, allGlobs, changedFiles }) {
  if (eventName !== "pull_request" || fullCi === "true") {
    return { full: true, globs: allGlobs };
  }
  if (!changedFiles || !changedFiles.length) {
    return { full: true, globs: allGlobs };
  }
  const selected = new Set();
  for (const file of changedFiles) {
    if (FULL_RUN_FILES.has(file) || file.startsWith("scripts/lib/") || file.startsWith("scripts/ci/")) {
      return { full: true, globs: allGlobs };
    }
    if (pipefailLintScans(file)) selected.add("scripts/lint-pipefail-readers.test.mjs");
    if (GPUI_INVARIANTS_SCAN_PATTERN.test(file)) selected.add("scripts/gpui-invariants.test.mjs");
    if (PRIVACY_SCAN_PATTERN.test(file)) selected.add("scripts/privacy-endpoints.test.mjs");
    if (TEST_FILE_PATTERN.test(file)) {
      selected.add("scripts/ci/parity-tests.test.mjs");
      selected.add("scripts/ci/promises.test.mjs");
    }
    if (GPUI_CORE_PATTERN.test(file) || GPUI_MANIFEST_FILES.has(file)) {
      selected.add("scripts/gpui-invariants.test.mjs");
      selected.add("scripts/gpui-ux-invariants.test.mjs");
      selected.add("scripts/gpui-checks.test.mjs");
      selected.add("scripts/ci/workflow-embeds.test.mjs");
      if (GPUI_MANIFEST_FILES.has(file) || WORKFLOW_PATHS_CRATE_TRIGGER.test(file)) {
        selected.add("scripts/ci/workflow-paths.test.mjs");
      }
      selected.add("scripts/ci/parity-tests.test.mjs");
      selected.add("scripts/ci/promises.test.mjs");
      selected.add("scripts/engine/op-coverage.test.mjs");
      selected.add("apps/browser/src/boundaries.test.mjs");
      if (UBO_SOURCE_PATTERN.test(file)) {
        selected.add("packages/ardiacore/tests/ubo-*.test.mjs");
      }
    } else if (file.startsWith("engine/") || file.startsWith("apps/browser/assets/offline-game") || file.startsWith("packages/ardiacore/")) {
      selected.add("engine/*.test.mjs");
      selected.add("packages/ardiacore/tests/*.test.mjs");
      selected.add("scripts/engine/*.test.mjs");
      selected.add("scripts/gpui-invariants.test.mjs");
      selected.add("scripts/ci/workflow-paths.test.mjs");
      selected.add("scripts/ci/engine-trust.test.mjs");
      selected.add("scripts/windows/engine/tests/*.test.mjs");
      selected.add("scripts/build-gpui-macos*.test.mjs");
      selected.add("scripts/release/engine-checks.test.mjs");
      selected.add("scripts/release/shipped-engine.test.mjs");
      selected.add("apps/browser/src/boundaries.test.mjs");
    } else if (file.startsWith("packages/")) {
      selected.add("packages/ardiacore/tests/*.test.mjs");
      selected.add("scripts/gpui-invariants.test.mjs");
      selected.add("scripts/ci/workflow-paths.test.mjs");
      selected.add("scripts/ci/parity-tests.test.mjs");
      selected.add("scripts/ci/promises.test.mjs");
      selected.add("apps/browser/src/boundaries.test.mjs");
      selected.add("apps/site/src/**/*.test.ts");
    } else if (file.startsWith("apps/site/") || file.startsWith("infra/site/") || file === "scripts/benchmarks/perf/vs-browsers.md") {
      selected.add("apps/site/src/**/*.test.ts");
      selected.add("scripts/release-notes-paths.test.mjs");
      selected.add("apps/docs/scripts/cli-examples.test.mjs");
      if (file.startsWith("apps/site/src/assets/")) selected.add("scripts/gpui-invariants.test.mjs");
    } else if (file.startsWith("assets/brand/")) {
      selected.add("scripts/gpui-invariants.test.mjs");
    } else if (file.startsWith("apps/docs/") || file.startsWith("infra/docs/") || file.startsWith("infra/hexclave-cli/")) {
      selected.add("apps/docs/scripts/*.test.mjs");
    } else if (file.startsWith("apps/vault/") || file.startsWith("infra/vault/")) {
      selected.add("scripts/ci/parity-tests.test.mjs");
      selected.add("scripts/ci/promises.test.mjs");
    } else if (file.startsWith("apps/browser/")) {
      if (file === "apps/browser/official-plugins.json") selected.add("apps/docs/scripts/cli-examples.test.mjs");
      selected.add("apps/browser/src/boundaries.test.mjs");
      selected.add("packages/ardiacore/tests/*.test.mjs");
      selected.add("scripts/release/official-plugins.test.mjs");
      selected.add("scripts/release/official-signatures.test.mjs");
      selected.add("scripts/gpui-invariants.test.mjs");
      selected.add("scripts/ci/workflow-paths.test.mjs");
    } else if (MOBILE_OR_CLI_PATTERN.test(file)) {
      selected.add("scripts/ci/parity-tests.test.mjs");
      selected.add("scripts/ci/promises.test.mjs");
      selected.add("scripts/ci/workflow-paths.test.mjs");
    } else if (SCANNED_ONLY_APP_PATTERN.test(file)) {
      continue;
    } else if (file.startsWith("extras/")) {
      selected.add("extras/raycast-ardia/src/scripts.test.ts");
      selected.add("scripts/gpui-invariants.test.mjs");
    } else if (DOT_CONFIG_PATTERN.test(file)) {
      selected.add("scripts/ci/*.test.mjs");
      selected.add("scripts/gpui-invariants.test.mjs");
      selected.add("scripts/release/*.test.mjs");
      selected.add("engine/engine-key.test.mjs");
    } else if (file.startsWith("scripts/agent/")) {
      selected.add("scripts/agent/*.test.mjs");
      if (CARGO_PATH_CONSUMERS.has(file)) selected.add("scripts/ci/workflow-paths.test.mjs");
    } else if (file.startsWith("scripts/benchmarks/")) {
      selected.add("scripts/benchmarks/**/*.test.mjs");
    } else if (file.startsWith("scripts/linux/")) {
      selected.add("scripts/linux/*.test.mjs");
      selected.add("scripts/gpui-invariants.test.mjs");
      if (OFFICIAL_PLUGINS_LINUX_IMPORTS.has(file)) selected.add("scripts/release/official-plugins.test.mjs");
      if (CARGO_PATH_CONSUMERS.has(file)) selected.add("scripts/ci/workflow-paths.test.mjs");
    } else if (file.startsWith("scripts/release/")) {
      selected.add("scripts/release/*.test.mjs");
      selected.add("scripts/release-notes-paths.test.mjs");
      selected.add("scripts/ci/workflow-paths.test.mjs");
    } else if (file.startsWith("scripts/windows/")) {
      selected.add("scripts/windows/**/*.test.mjs");
      selected.add("engine/engine-key.test.mjs");
      selected.add("scripts/gpui-invariants.test.mjs");
    } else if (file.startsWith("scripts/engine/")) {
      selected.add("scripts/engine/*.test.mjs");
    } else if (file.startsWith("scripts/symbols/")) {
      selected.add("scripts/symbols/*.test.mjs");
      selected.add("scripts/symbolicate-crash.test.mjs");
    } else if (file.startsWith("scripts/test-lab/")) {
      selected.add("scripts/test-lab/*.test.mjs");
    } else if (file.startsWith("scripts/")) {
      selected.add("scripts/*.test.mjs");
      selected.add("scripts/ci/workflow-paths.test.mjs");
    } else if (file.startsWith("spec/")) {
      selected.add("scripts/ci/parity-tests.test.mjs");
      selected.add("scripts/ci/promises.test.mjs");
      selected.add("apps/browser/src/boundaries.test.mjs");
    } else {
      return { full: true, globs: allGlobs };
    }
  }
  return { full: false, globs: [...selected] };
}

export function namedPaths(testFile, source) {
  const named = new Set();
  for (const [, double, single, template] of source.matchAll(/"([^"\n]*)"|'([^'\n]*)'|`([^`$\n]*)`/g)) {
    const literal = double ?? single ?? template;
    if (!literal || literal.includes("*")) continue;
    const path = posix.normalize(/^\.\.?\//.test(literal) ? posix.join(posix.dirname(testFile), literal) : literal).replace(/\/+$/, "");
    if (path !== "." && !path.startsWith("../")) named.add(path);
  }
  return named;
}

export function namesFile(named, file) {
  if (named.has(file)) return true;
  for (let end = file.lastIndexOf("/"); end > 0; end = file.lastIndexOf("/", end - 1)) {
    const folder = file.slice(0, end);
    if (folder.includes("/") && named.has(folder)) return true;
  }
  return false;
}

export function scopedTestFiles({ globs, allGlobs, changedFiles, expand, namedPathsOf }) {
  const selected = expand(globs);
  const all = expand(allGlobs);
  if (!selected || !all) return null;
  const files = new Set(selected);
  for (const testFile of all) {
    if (files.has(testFile)) continue;
    const named = namedPathsOf(testFile);
    if (changedFiles.some((file) => namesFile(named, file))) files.add(testFile);
  }
  return [...files].sort();
}

function namedPathsOnDisk(testFile) {
  try {
    return namedPaths(testFile, readFileSync(testFile, "utf8"));
  } catch {
    return new Set();
  }
}

function readChangedFiles() {
  let event;
  try {
    event = JSON.parse(readFileSync(process.env.GITHUB_EVENT_PATH, "utf8"));
  } catch {
    return null;
  }
  const git = (...args) => spawnSync("git", args, {
    encoding: "utf8", env: { ...process.env, GIT_NO_LAZY_FETCH: "1" },
  });
  let base;
  if (process.env.GITHUB_EVENT_NAME === "pull_request") {
    if (event.pull_request?.changed_files >= 3000) return null;
    const head = git("rev-parse", "--verify", "HEAD^2");
    if (head.status !== 0 || head.stdout.trim() !== event.pull_request?.head?.sha) return null;
    base = "HEAD^1";
  } else if (process.env.GITHUB_EVENT_NAME === "push" && !event.forced && /^[0-9a-f]{40}$/.test(event.before)) {
    base = event.before;
  } else {
    return null;
  }
  const diff = git("diff", "--no-renames", "--name-only", "-z", base, "HEAD", "--");
  return diff.status === 0 && diff.stdout ? diff.stdout.split("\0").filter(Boolean) : null;
}

function runScope() {
  const files = readChangedFiles();
  const filters = JSON.parse(process.env.FILTERS);
  for (const [name, globs] of Object.entries(filters)) {
    const patterns = globs.map(globToRegExp);
    const run = !files || files.some((file) => patterns.some((pattern) => pattern.test(file)));
    appendFileSync(process.env.GITHUB_OUTPUT, `${name}=${run}\n`);
  }
}

function expandFromGitTree(globs) {
  const tree = spawnSync("git", ["ls-tree", "-r", "--name-only", "HEAD"], { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
  if (tree.status !== 0) return null;
  const tracked = tree.stdout.split("\n").filter(Boolean);
  const patterns = globs.map(globToRegExp);
  return tracked.filter((file) => patterns.some((pattern) => pattern.test(file))).sort();
}

function expandFromDisk(globs) {
  if (typeof fs.globSync !== "function") {
    return expandFromGitTree(globs) ?? [];
  }
  const files = new Set();
  for (const glob of globs) {
    for (const match of fs.globSync(glob)) {
      files.add(match.replace(/\\/g, "/"));
    }
  }
  return [...files].sort();
}

export function chooseShards({ full, files }) {
  if (full || !files) return FULL_RUN_SHARDS;
  const weight = files.reduce((sum, file) => sum + fileWeight(file), 0);
  return files.length > SMALL_SUBSET_FILE_LIMIT || weight >= HEAVY_WEIGHT_THRESHOLD ? [1, 2] : [1];
}

export function fileWeight(file) {
  return HEAVY_SECONDS[file] ?? 1;
}

export function shardOnePenalty({ RUN_DOCS, RUN_PIN }) {
  return SHARD_ONE_BASE_PENALTY
    + (RUN_DOCS === "true" ? SHARD_ONE_DOCS_PENALTY : 0)
    + (RUN_PIN === "true" ? SHARD_ONE_PIN_PENALTY : 0);
}

export function partitionFiles(files, totalShards, penalty = 0) {
  const buckets = Array.from({ length: totalShards }, (_, index) => ({
    weight: index === 0 ? penalty : 0,
    files: [],
  }));
  const ranked = [...files].sort((a, b) => fileWeight(b) - fileWeight(a) || a.localeCompare(b));
  for (const file of ranked) {
    let target = 0;
    const eligibleShards = file === "scripts/lib/release-note.test.mjs" ? 1 : totalShards;
    for (let index = 1; index < eligibleShards; index++) {
      if (buckets[index].weight < buckets[target].weight) target = index;
    }
    buckets[target].weight += fileWeight(file);
    buckets[target].files.push(file);
  }
  return buckets;
}

export function skipExpected(reason, platform = process.platform) {
  return (platform !== "darwin" && NEEDS_A_MAC.test(reason)) || [...RUN_BY_ANOTHER_WORKFLOW, ...RUN_BY_NO_JOB_YET].some((known) => known.test(reason));
}

function runTestFile(file) {
  return new Promise((resolve) => {
    const started = Date.now();
    const chunks = [];
    const reports = mkdtempSync(join(tmpdir(), "root-test-"));
    const skipped = join(reports, "skipped");
    const child = spawn(process.execPath, [
      "--no-warnings", "--test",
      "--test-reporter=spec", "--test-reporter-destination=stdout",
      `--test-reporter=${SKIP_REPORTER}`, `--test-reporter-destination=${skipped}`,
      file,
    ], {
      stdio: ["ignore", "pipe", "pipe"],
    });
    child.stdout.on("data", (chunk) => chunks.push(chunk));
    child.stderr.on("data", (chunk) => chunks.push(chunk));
    child.on("close", (code, signal) => {
      const output = Buffer.concat(chunks).toString("utf8");
      const skips = code === 0 && existsSync(skipped) ? readFileSync(skipped, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line)) : [];
      rmSync(reports, { recursive: true, force: true });
      const surprises = process.env.CI ? skips.filter(({ reason }) => !skipExpected(reason)) : [];
      resolve({
        file,
        code: (code ?? 1) || Number(surprises.length > 0),
        signal,
        durationMs: Date.now() - started,
        output,
        skips,
        surprises,
      });
    });
  });
}

async function runPool(files, concurrency) {
  const results = [];
  let cursor = 0;
  const workerCount = Math.min(concurrency, files.length);
  const workers = Array.from({ length: workerCount }, async () => {
    while (cursor < files.length) {
      const file = files[cursor++];
      const outcome = await runTestFile(file);
      results.push(outcome);
      const seconds = (outcome.durationMs / 1000).toFixed(2);
      if (outcome.code === 0) {
        console.log(`PASS ${file} (${seconds}s)`);
      } else {
        console.error(`FAIL ${file} (${seconds}s, exit=${outcome.code}${outcome.signal ? `, signal=${outcome.signal}` : ""})`);
        if (outcome.output) process.stderr.write(outcome.output.endsWith("\n") ? outcome.output : `${outcome.output}\n`);
      }
      for (const { name, reason } of outcome.skips) console.log(`  SKIP ${name}: ${reason || "no reason given"}`);
      for (const { name, reason } of outcome.surprises) console.error(`::error file=${file}::"${name}" didn't run in CI: ${reason || "no reason given"}. Give this job what the test needs, or list the reason in scripts/ci/select-root-tests.mjs`);
    }
  });
  await Promise.all(workers);
  return results;
}

function runPlan() {
  const allGlobs = readRootTestGlobs();
  const changedFiles = process.env.EVENT_NAME === "pull_request" && process.env.FULL_CI !== "true" ? readChangedFiles() : null;
  const { full, globs } = selectGlobs({
    eventName: process.env.EVENT_NAME ?? "",
    fullCi: process.env.FULL_CI ?? "",
    allGlobs,
    changedFiles,
  });
  const files = full ? null : scopedTestFiles({ globs, allGlobs, changedFiles, expand: expandFromGitTree, namedPathsOf: namedPathsOnDisk });
  const shards = chooseShards({ full, files });
  console.log(`Planned root tests: full=${full} files=${files ? files.length : "all"} shards=${JSON.stringify(shards)}`);
  if (process.env.GITHUB_OUTPUT) {
    appendFileSync(process.env.GITHUB_OUTPUT, `repo_shards=${JSON.stringify(shards)}\n`);
  }
}

async function runTests() {
  const allGlobs = readRootTestGlobs();
  const changedFiles = process.env.EVENT_NAME === "pull_request" && process.env.FULL_CI !== "true" ? readChangedFiles() : null;
  const { full, globs } = selectGlobs({
    eventName: process.env.EVENT_NAME ?? "",
    fullCi: process.env.FULL_CI ?? "",
    allGlobs,
    changedFiles,
  });
  const files = full ? expandFromDisk(globs) : scopedTestFiles({ globs, allGlobs, changedFiles, expand: expandFromDisk, namedPathsOf: namedPathsOnDisk });
  const shard = Math.max(1, Number.parseInt(process.env.SHARD ?? "1", 10) || 1);
  const totalShards = Math.max(1, Number.parseInt(process.env.SHARDS ?? "1", 10) || 1);
  const concurrency = Math.max(1, Number.parseInt(process.env.TEST_CONCURRENCY ?? "", 10) || availableParallelism());
  const penalty = totalShards > 1 ? shardOnePenalty(process.env) : 0;
  const buckets = partitionFiles(files, totalShards, penalty);
  const assigned = buckets[shard - 1]?.files ?? [];
  console.log(`Shard ${shard}/${totalShards}: running ${assigned.length}/${files.length} test files (full=${full}, concurrency=${concurrency})`);
  if (!assigned.length) {
    console.log("No test files assigned to this shard.");
    return;
  }
  const started = Date.now();
  const outcomes = await runPool(assigned, concurrency);
  const failed = outcomes.filter((outcome) => outcome.code !== 0);
  const slowest = [...outcomes].sort((a, b) => b.durationMs - a.durationMs).slice(0, 5);
  const elapsed = ((Date.now() - started) / 1000).toFixed(1);
  console.log(`Shard ${shard}/${totalShards} finished in ${elapsed}s: ${outcomes.length - failed.length} passed, ${failed.length} failed`);
  console.log(`Slowest: ${slowest.map((item) => `${item.file} (${(item.durationMs / 1000).toFixed(1)}s)`).join(", ")}`);
  if (failed.length) {
    console.error(`Failed files: ${failed.map((item) => item.file).join(", ")}`);
    process.exit(1);
  }
}

const isMain = process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
if (isMain) {
  if (process.argv.includes("--scope")) {
    runScope();
  } else if (process.argv.includes("--plan")) {
    runPlan();
  } else if (process.argv.includes("--run")) {
    await runTests();
  } else {
    console.error("Usage: node scripts/ci/select-root-tests.mjs <--scope|--plan|--run>");
    process.exit(64);
  }
}
