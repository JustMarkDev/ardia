import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { globSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import YAML from "yaml";
import { chooseShards, fileWeight, partitionFiles, readRootTestGlobs, selectGlobs, shardOnePenalty } from "./select-root-tests.mjs";

const allGlobs = readRootTestGlobs();
const fullShards = [1, 2, 3, 4];

test("release bounds macOS root tests beside sync and leaves Linux fixtures to Ubuntu", (t) => {
  const { jobs } = YAML.parse(readFileSync(".github/workflows/release.yml", "utf8"));
  const { run } = jobs["checks-macos"].steps.find((step) => step.name === "Sync and root tests in parallel");
  const dir = mkdtempSync(join(tmpdir(), "macos-tests-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const result = spawnSync("bash", ["-ec", `pnpm() { echo "$*"; }
node() { printf '%s\\n' "$@"; }
${run}`], { encoding: "utf8", env: { ...process.env, RUNNER_TEMP: dir } });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /^--filter @ardia\/sync test$/m);
  const args = readFileSync(join(dir, "checks-macos-logs/root.log"), "utf8").trim().split("\n");
  assert.ok(args.includes("--test") && args.includes("--test-concurrency=2"), args.join(" "));
  const files = globSync(args.filter((arg) => !arg.startsWith("-")));
  assert.ok(!files.some((file) => file.startsWith("scripts/linux/") || file.includes("linux-fixture")));
  for (const file of globSync(allGlobs)) {
    if (file.startsWith("scripts/linux/")) continue;
    if (file.startsWith("scripts/release/") || /process\.platform\s*[!=]==\s*["']darwin["']/.test(readFileSync(file, "utf8"))) {
      assert.ok(files.includes(file), `missing macOS coverage for ${file}`);
    }
  }
  assert.match(JSON.stringify(jobs.checks), /pnpm run test:portable/);
  assert.match(JSON.parse(readFileSync("package.json", "utf8")).scripts["test:portable"], /pnpm run test:root/);
});

test("full runs and unavailable file lists plan four shards", () => {
  for (const input of [
    { eventName: "push" },
    { eventName: "pull_request", fullCi: "true", changedFiles: ["apps/site/index.ts"] },
    { eventName: "pull_request", changedFiles: [".github/workflows/checks.yml"] },
    { eventName: "pull_request", changedFiles: null },
  ]) {
    const { full } = selectGlobs({ ...input, allGlobs });
    assert.equal(full, true);
    assert.deepEqual(chooseShards({ full, files: [] }), fullShards);
  }
  assert.deepEqual(chooseShards({ full: false, files: null }), fullShards);
});

test("scoped PRs use one shard for small subsets and two for larger or slow subsets", () => {
  const files = Array.from({ length: 20 }, (_, i) => `test-${i}.test.mjs`);
  assert.deepEqual(chooseShards({ full: false, files }), [1]);
  assert.deepEqual(chooseShards({ full: false, files: [...files, "extra.test.mjs"] }), [1, 2]);
  const slow = ["scripts/agent/run.test.mjs", "scripts/agent/guard-git.test.mjs", "scripts/linux/smoke-gpui-wayland.test.mjs", "scripts/linux/smoke-gpui-wayland-input.test.mjs"];
  assert.deepEqual(chooseShards({ full: false, files: slow }), [1, 2]);
});

test("every root test lands exactly once with balanced work including shard one's extra steps", () => {
  const files = globSync(allGlobs).sort();
  assert.ok(files.length > 100);
  for (const [env, expected] of [
    [{}, 12],
    [{ RUN_DOCS: "true" }, 48],
    [{ RUN_PIN: "true" }, 40],
    [{ RUN_DOCS: "true", RUN_PIN: "true" }, 76],
  ]) {
    const penalty = shardOnePenalty(env);
    assert.equal(penalty, expected);
    const buckets = partitionFiles(files, fullShards.length, penalty);
    assert.equal(buckets.length, 4);
    assert.deepEqual(buckets.flatMap((bucket) => bucket.files).sort(), files);
    assert.deepEqual(partitionFiles(files.toReversed(), 4, penalty), buckets);
    const weights = buckets.map((bucket, index) => bucket.files.reduce((sum, file) => sum + fileWeight(file), index === 0 ? penalty : 0));
    assert.ok(Math.max(...weights) - Math.min(...weights) <= 1, weights.join(", "));
    assert.ok(!buckets[0].files.includes("scripts/agent/run.test.mjs"));
    if (expected === 12) {
      const slowest = files.toSorted((a, b) => fileWeight(b) - fileWeight(a) || a.localeCompare(b)).slice(0, 4);
      for (const bucket of buckets) assert.ok(slowest.includes(bucket.files[0]));
    }
  }
});

test("Checks forwards the planned matrix and falls back to four free runners", () => {
  const { changes, repo } = YAML.parse(readFileSync(".github/workflows/checks.yml", "utf8")).jobs;
  assert.equal(
    changes.outputs.repo_shards,
    "${{ steps.shard-plan.outcome == 'success' && ((steps.shard-plan.outputs.repo_shards == '[1]' && '[1]') || (steps.shard-plan.outputs.repo_shards == '[1,2]' && '[1, 2]') || (steps.shard-plan.outputs.repo_shards == '[1,2,3]' && '[1, 2, 3]') || '[1, 2, 3, 4]') || '[1, 2, 3, 4]' }}",
  );
  assert.equal(repo.strategy.matrix.shard, "${{ fromJSON(needs.changes.outputs.repo_shards || '[1, 2, 3, 4]') }}");
  assert.equal(repo["runs-on"], "ubuntu-24.04");
  assert.equal(repo.name, "repository, vouch and stale tests (${{ matrix.shard }}/${{ strategy.job-total }})");
  const { env } = repo.steps.find((step) => step.run === "node scripts/ci/select-root-tests.mjs --run");
  assert.equal(env.SHARD, "${{ matrix.shard }}");
  assert.equal(env.SHARDS, "${{ strategy.job-total }}");
});
