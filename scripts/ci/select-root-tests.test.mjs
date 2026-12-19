import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import { test } from "node:test";
import YAML from "yaml";
import { chooseShards, fileWeight, partitionFiles, readRootTestGlobs, selectGlobs, shardOnePenalty } from "./select-root-tests.mjs";

const allGlobs = readRootTestGlobs();
const fullShards = [1, 2, 3, 4];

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
