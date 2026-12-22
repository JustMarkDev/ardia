import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { globSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, posix } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const CONFIG = ".config/nextest.toml";
const JOB_SETUP_BUDGET_SECONDS = 15 * 60;
const MIN_TEST_KILL_SECONDS = 120;
const NEXTEST_RUN = /\bnextest\s+run\b/;
const UNITS = { ms: 0.001, s: 1, sec: 1, m: 60, min: 60, h: 3600 };

const read = (path) => readFileSync(join(REPO, path), "utf8").replace(/\r\n/g, "\n");

function parseDuration(text) {
  const parts = [...text.matchAll(/(\d+)\s*([a-z]+)/g)];
  const rest = text.replace(/(\d+)\s*([a-z]+)/g, "").trim();
  if (!parts.length || rest) throw new Error(`unsupported duration ${JSON.stringify(text)}`);
  return parts.reduce((total, [, value, unit]) => {
    if (!(unit in UNITS)) throw new Error(`unsupported duration unit ${unit} in ${JSON.stringify(text)}`);
    return total + Number(value) * UNITS[unit];
  }, 0);
}

function ciProfile(toml) {
  const lines = toml.split("\n").map((line) => line.trim()).filter(Boolean);
  const start = lines.indexOf("[profile.ci]");
  if (start < 0) throw new Error(`${CONFIG} has no [profile.ci]`);
  const end = lines.findIndex((line, index) => index > start && line.startsWith("["));
  const body = lines.slice(start + 1, end < 0 ? undefined : end);
  const value = (key) => body.find((line) => line.startsWith(`${key} `) || line.startsWith(`${key}=`))?.split("=").slice(1).join("=").trim();
  const slow = value("slow-timeout");
  const table = slow?.match(/^\{\s*period\s*=\s*"([^"]+)"\s*,\s*terminate-after\s*=\s*(\d+)\s*\}$/);
  if (!table) throw new Error(`[profile.ci] slow-timeout must be { period = "...", terminate-after = N }, got ${slow}`);
  const global = value("global-timeout")?.match(/^"([^"]+)"$/);
  if (!global) throw new Error("[profile.ci] must set global-timeout");
  const period = parseDuration(table[1]);
  const terminateAfter = Number(table[2]);
  return { period, terminateAfter, terminate: period * terminateAfter, global: parseDuration(global[1]) };
}

function workingDirectory(workflow, job, step) {
  return step["working-directory"] ?? job.defaults?.run?.["working-directory"] ?? workflow.defaults?.run?.["working-directory"] ?? ".";
}

function nextestInvocations(files = globSync(".github/workflows/*.{yml,yaml}", { cwd: REPO })) {
  const found = [];
  for (const file of files.sort()) {
    const workflow = YAML.parse(read(file));
    for (const [id, job] of Object.entries(workflow.jobs ?? {})) {
      for (const step of job.steps ?? []) {
        for (const line of (step.run ?? "").split("\n")) {
          if (NEXTEST_RUN.test(line)) found.push({ file, id, workflow, job, step, line: line.trim(), cwd: workingDirectory(workflow, job, step) });
        }
      }
    }
  }
  return found;
}

function flag(line, name) {
  return line.match(new RegExp(`(?:^|\\s)${name}(?:\\s+|=)(\\S+)`))?.[1];
}

function invocationProblems({ file, id, job, line, cwd }, profile) {
  const where = `${file} job ${id}: ${line}`;
  const problems = [];
  if (flag(line, "--profile") !== "ci") problems.push(`${where} does not pass --profile ci`);
  const configFile = flag(line, "--config-file");
  const resolved = configFile ? posix.normalize(posix.join(cwd, configFile)) : posix.normalize(posix.join(cwd, CONFIG));
  if (resolved !== CONFIG) problems.push(`${where} runs in ${cwd} and reads ${resolved} instead of ${CONFIG}`);
  const limit = Number(job["timeout-minutes"]) * 60;
  if (!Number.isFinite(limit) || limit <= 0) problems.push(`${where} has no job timeout-minutes`);
  else if (profile.global > limit - JOB_SETUP_BUDGET_SECONDS) {
    problems.push(`${where} can run ${profile.global}s of tests, more than ${limit - JOB_SETUP_BUDGET_SECONDS}s under the ${limit}s job limit`);
  }
  return problems;
}

function checkoutKeeps(t, job, path) {
  const checkout = job.steps.find((step) => step.uses?.startsWith("actions/checkout@"))?.with ?? {};
  if (!checkout["sparse-checkout"]) return true;
  const dir = mkdtempSync(join(tmpdir(), "nextest-sparse-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const rules = join(dir, "rules");
  writeFileSync(rules, checkout["sparse-checkout"]);
  const cone = checkout["sparse-checkout-cone-mode"] === false ? "--no-cone" : "--cone";
  const result = spawnSync("git", ["sparse-checkout", "check-rules", cone, "--rules-file", rules], { cwd: REPO, input: `${path}\n`, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trim() === path;
}

function triggersOn(workflow, job, path) {
  const paths = workflow.on?.pull_request?.paths;
  const missing = [];
  if (paths && !paths.includes(path) && !paths.includes(".config/**")) missing.push("on.pull_request.paths");
  const changes = workflow.jobs.changes;
  const filter = changes?.steps?.find((step) => step.uses?.startsWith("dorny/paths-filter@"));
  if (filter) {
    const filters = YAML.parse(filter.with.filters);
    for (const [, output] of `${job.if ?? ""}`.matchAll(/needs\.changes\.outputs\.(\w+)/g)) {
      const expr = `${changes.outputs[output] ?? ""}`.replace(/^\$\{\{\s*|\s*\}\}$/g, "");
      const disjunctiveKeys = expr
        .split("||")
        .map((clause) => clause.trim().match(/^steps\.filter\.outputs\.(\w+)\s*==\s*'true'$/)?.[1])
        .filter(Boolean);
      if (disjunctiveKeys.length) {
        if (!disjunctiveKeys.some((key) => filters[key]?.includes(path))) {
          missing.push(`changes filter ${disjunctiveKeys.join(" or ")}`);
        }
        continue;
      }
      for (const [, key] of expr.matchAll(/steps\.filter\.outputs\.(\w+)/g)) {
        if (!filters[key]?.includes(path)) missing.push(`changes filter ${key}`);
      }
    }
  }
  return missing;
}

test("the ci nextest profile stops a hung test and the whole run well before any job limit", () => {
  const profile = ciProfile(read(CONFIG));
  assert.ok(profile.period >= 30, `slow-timeout period ${profile.period}s reports slow tests too eagerly`);
  assert.ok(profile.terminateAfter >= 2, "terminate-after must allow at least two slow periods");
  assert.ok(profile.terminate >= MIN_TEST_KILL_SECONDS, `a ${profile.terminate}s per-test kill would stop healthy slow tests`);
  assert.ok(profile.terminate < profile.global, `the per-test kill (${profile.terminate}s) must fire before global-timeout (${profile.global}s)`);
});

test("every CI nextest run uses the ci profile, keeps its config in the checkout and fails before its job times out", (t) => {
  const profile = ciProfile(read(CONFIG));
  const invocations = nextestInvocations();
  assert.deepEqual(
    [...new Set(invocations.map(({ file, id }) => `${file}:${id}`))],
    [".github/workflows/mobile-core.yml:rust", ".github/workflows/rust.yml:core-linux", ".github/workflows/rust.yml:core-windows"],
  );
  assert.deepEqual(invocations.flatMap((invocation) => invocationProblems(invocation, profile)), []);
  for (const { file, id, workflow, job } of invocations) {
    assert.ok(checkoutKeeps(t, job, CONFIG), `${file} job ${id} sparse checkout drops ${CONFIG}`);
    assert.deepEqual(triggersOn(workflow, job, CONFIG), [], `${file} job ${id} does not rerun when ${CONFIG} changes`);
  }
});

test("composite actions never run nextest outside a job whose timeout the guard can check", () => {
  const actions = globSync(".github/actions/**/action.{yml,yaml}", { cwd: REPO });
  assert.ok(actions.length > 0);
  for (const file of actions) {
    const runs = (YAML.parse(read(file)).runs?.steps ?? []).map((step) => step.run ?? "");
    assert.ok(!runs.some((run) => NEXTEST_RUN.test(run)), `${file} runs nextest`);
  }
});

test("the guard rejects a run without the ci profile, a missing config file, and a deadline past the job limit", () => {
  const profile = { period: 60, terminateAfter: 5, terminate: 300, global: 600 };
  const job = { "timeout-minutes": 30 };
  const base = { file: "w.yml", id: "j", job, cwd: "." };
  assert.deepEqual(invocationProblems({ ...base, line: "cargo nextest run --locked --profile ci" }, profile), []);
  assert.match(invocationProblems({ ...base, line: "cargo nextest run --locked" }, profile)[0], /does not pass --profile ci/);
  assert.match(invocationProblems({ ...base, line: "cargo nextest run --profile default" }, profile)[0], /does not pass --profile ci/);
  const nested = { ...base, cwd: "packages/core-rs" };
  assert.match(invocationProblems({ ...nested, line: "cargo nextest run --profile ci" }, profile)[0], /reads packages\/core-rs\/\.config\/nextest\.toml/);
  assert.deepEqual(invocationProblems({ ...nested, line: "cargo nextest run --config-file ../../.config/nextest.toml --profile ci" }, profile), []);
  assert.match(invocationProblems({ ...base, job: { "timeout-minutes": 20 }, line: "cargo nextest run --profile ci" }, profile)[0], /more than 300s under the 1200s job limit/);
  assert.match(invocationProblems({ ...base, job: {}, line: "cargo nextest run --profile ci" }, profile)[0], /no job timeout-minutes/);
});

test("the profile parser accepts nextest durations and refuses a profile without a kill", () => {
  assert.equal(parseDuration("60s"), 60);
  assert.equal(parseDuration("1m 30s"), 90);
  assert.equal(parseDuration("10m"), 600);
  assert.throws(() => parseDuration("soon"), /unsupported duration/);
  assert.deepEqual(
    ciProfile('[profile.ci]\nslow-timeout = { period = "60s", terminate-after = 5 }\nglobal-timeout = "10m"\n'),
    { period: 60, terminateAfter: 5, terminate: 300, global: 600 },
  );
  assert.throws(() => ciProfile('[profile.default]\nslow-timeout = { period = "60s", terminate-after = 5 }\n'), /no \[profile\.ci\]/);
  assert.throws(() => ciProfile('[profile.ci]\nslow-timeout = "60s"\nglobal-timeout = "10m"\n'), /terminate-after/);
  assert.throws(() => ciProfile('[profile.ci]\nslow-timeout = { period = "60s", terminate-after = 5 }\n'), /global-timeout/);
  assert.throws(() => ciProfile('[profile.ci]\n[profile.ci.junit]\nslow-timeout = { period = "60s", terminate-after = 5 }\n'), /slow-timeout/);
});

test("triggersOn accepts any ungated disjunctive paths-filter branch and rejects gated or missing ones", () => {
  const makeWorkflow = (outputExpr, filters) => ({
    on: { pull_request: { paths: [CONFIG] } },
    jobs: {
      changes: {
        outputs: { rust: outputExpr },
        steps: [{ uses: "dorny/paths-filter@abc", with: { filters: YAML.stringify(filters) } }],
      },
    },
  });
  const job = { if: "needs.changes.outputs.rust == 'true'" };
  assert.deepEqual(
    triggersOn(
      makeWorkflow("${{ steps.filter.outcome != 'success' || steps.filter.outputs.rust == 'true' || steps.filter.outputs.rust_checks_only == 'true' }}", {
        rust: ["crates/**"],
        rust_checks_only: [CONFIG],
      }),
      job,
      CONFIG,
    ),
    [],
  );
  assert.deepEqual(
    triggersOn(
      makeWorkflow("${{ steps.filter.outputs.rust == 'true' || steps.filter.outputs.rust_checks_only == 'true' }}", {
        rust: ["crates/**"],
        rust_checks_only: ["other.toml"],
      }),
      job,
      CONFIG,
    ),
    ["changes filter rust or rust_checks_only"],
  );
  assert.deepEqual(
    triggersOn(
      makeWorkflow("${{ steps.filter.outputs.rust == 'true' && steps.filter.outputs.rust_checks_only == 'true' }}", {
        rust: ["crates/**"],
        rust_checks_only: [CONFIG],
      }),
      job,
      CONFIG,
    ),
    ["changes filter rust"],
  );
});

test("rust.yml disables dev and test debuginfo and incremental bloat and prunes transient artifacts before saving core-rs target caches", () => {
  const workflow = YAML.parse(read(".github/workflows/rust.yml"));
  assert.equal(workflow.env?.CARGO_INCREMENTAL, "0");
  assert.equal(workflow.env?.CARGO_PROFILE_DEV_DEBUG, "0");
  assert.equal(workflow.env?.CARGO_PROFILE_TEST_DEBUG, "0");
  for (const id of ["core-linux", "core-linux-exports", "core-macos", "core-windows"]) {
    const step = workflow.jobs[id].steps.find((item) => item.name === "Record cached source timestamps");
    assert.ok(step?.run, `${id} records source timestamps before cache save`);
    assert.match(step.run, /rm -rf packages\/core-rs\/target\/debug\/incremental/, `${id} prunes incremental dirs`);
    assert.match(step.run, /packages\/core-rs\/target\/doc/, `${id} prunes doc dirs`);
    const save = workflow.jobs[id].steps.find((item) => item.uses?.startsWith("actions/cache/save@") && item.with?.path?.includes("packages/core-rs/target"));
    assert.ok(save, `${id} saves packages/core-rs/target`);
    const restore = workflow.jobs[id].steps.find((item) => item.uses?.startsWith("actions/cache/restore@") && item.with?.path?.includes("packages/core-rs/target"));
    assert.match(restore.with.key, /-v3-/, `${id} restores bumped v3 target cache`);
    assert.match(save.with.key, /-v3-|cache-primary-key/, `${id} saves bumped v3 target cache`);
    if (id === "core-windows") {
      assert.match(step.run, /-name '\*\.pdb'/, "core-windows prunes pdb sidecars before cache save");
      assert.match(step.run, /-name '\*\.ilk'/, "core-windows prunes ilk sidecars before cache save");
      assert.match(step.run, /-name '\*\.exp'/, "core-windows prunes exp sidecars before cache save");
      assert.match(step.run, /-delete\b/, "core-windows deletes matched sidecars before cache save");
    }
  }
});

test("rust.yml checks the Windows workspace without linking unused test binaries and keeps core-macos focused on Apple/Swift", () => {
  const { jobs } = YAML.parse(read(".github/workflows/rust.yml"));
  const winRun = jobs["core-windows"].steps.find((item) => item.name === "Test and release static libraries")?.run ?? "";
  assert.match(winRun, /cargo check --locked --workspace --all-targets --all-features/);
  assert.doesNotMatch(winRun, /cargo nextest run[^\n]*--no-run/);
  assert.match(winRun, /cargo nextest run --locked --all-features -p ardia-shell-migration -p ardia-update-verify --config-file \.\.\/\.\.\/\.config\/nextest\.toml --profile ci/);
  assert.match(winRun, /cargo build --locked --release -p ardia-ffi -p ardia-update-ffi -p ardia-import-ffi(?:\s|$)/);
  assert.doesNotMatch(winRun, /cargo build[^\n]*\bardia-apple-ffi\b/, "core-windows skips compiling the Apple-only static library in release mode");
  for (const id of ["core-macos", "core-windows"]) {
    const steps = jobs[id].steps;
    const startIdx = steps.findIndex((item) => item.name === "Start Toolchain");
    const cacheIdx = steps.findIndex((item) => item.id === "cache");
    const joinIdx = steps.findIndex((item) => item.name === "Toolchain");
    assert.ok(startIdx >= 0 && startIdx < cacheIdx && cacheIdx < joinIdx, `${id} overlaps Rust toolchain setup with target cache restore`);
  }
  const macSteps = jobs["core-macos"].steps;
  assert.equal(macSteps.some((item) => item.uses?.startsWith("actions/setup-node@")), false, "core-macos does not need Node once hostile inputs run on Linux");
  const buildStep = macSteps.find((item) => item.run?.includes("ardia-apple-ffi"));
  assert.ok(buildStep, "core-macos builds ardia-apple-ffi");
  assert.doesNotMatch(buildStep.run, /\bardia-import-ffi\b/, "core-macos skips ardia-import-ffi now that Rust C-ABI import checks run on Linux");
});
