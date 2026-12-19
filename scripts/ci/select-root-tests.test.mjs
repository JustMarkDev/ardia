import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { globSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, posix, resolve } from "node:path";
import { test } from "node:test";
import YAML from "yaml";
import { chooseShards, fileWeight, globToRegExp, partitionFiles, readRootTestGlobs, selectGlobs, shardOnePenalty } from "./select-root-tests.mjs";

const allGlobs = readRootTestGlobs();
const fullShards = [1, 2, 3, 4];

test("Checks scopes a local merge and push without a PR files API or a second checkout", (t) => {
  const { steps } = YAML.parse(readFileSync(".github/workflows/checks.yml", "utf8")).jobs.changes;
  const [checkout, filter, plan] = steps;
  assert.deepEqual(steps.filter((step) => step.uses), [checkout]);
  assert.match(checkout.uses, /^actions\/checkout@/);
  assert.equal(checkout.if, undefined);
  assert.equal(checkout.with["fetch-depth"], 2);
  assert.equal(checkout.with.filter, "blob:none");
  assert.equal(checkout.with["persist-credentials"], false);
  assert.equal(filter.run, "node scripts/ci/select-root-tests.mjs --scope");
  assert.equal(plan.id, "shard-plan");
  assert.match(plan.if, /github.event_name == 'pull_request'.*steps.filter.outputs.repo == 'true'.*!contains.*'full-ci'/);
  const cwd = mkdtempSync(join(tmpdir(), "checks-scope-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", [
    "-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", ...args,
  ], { cwd, encoding: "utf8" }).trim();
  git("init", "-q", "-b", "base");
  function commit(path) {
    mkdirSync(dirname(join(cwd, path)), { recursive: true });
    writeFileSync(join(cwd, path), path);
    git("add", path);
    git("commit", "-qm", "fixture");
    return git("rev-parse", "HEAD");
  }
  const all = ["code", "repo", "docs", "pin", "vault", "translate"];
  function check(name, event, expected) {
    const env = {
      PATH: process.env.PATH, ...filter.env, GITHUB_EVENT_NAME: name,
      GITHUB_EVENT_PATH: join(cwd, "event"), GITHUB_OUTPUT: join(cwd, "output"),
    };
    writeFileSync(env.GITHUB_EVENT_PATH, JSON.stringify(event));
    writeFileSync(env.GITHUB_OUTPUT, "");
    execFileSync(process.execPath, [resolve("scripts/ci/select-root-tests.mjs"), "--scope"], { cwd, env });
    const outputs = readFileSync(env.GITHUB_OUTPUT, "utf8").trim().split("\n").map((line) => line.split("="));
    assert.deepEqual(Object.fromEntries(outputs), Object.fromEntries(all.map((key) => [key, String(expected.includes(key))])));
  }
  const before = commit("apps/docs/.hidden.md");
  git("checkout", "-qb", "topic");
  git("mv", "apps/docs/.hidden.md", "removed.md");
  const sha = commit("apps/vault/nested/file.txt");
  git("checkout", "-q", "base");
  const base = commit("apps/browser/official-plugins.json");
  git("merge", "-q", "--no-edit", "topic");
  check("pull_request", { pull_request: { head: { sha } } }, ["repo", "docs", "vault"]);
  check("push", { before }, ["code", "repo", "docs", "pin", "vault"]);
  check("push", { before: base, forced: true }, all);
  check("push", { before: "0".repeat(40) }, all);
  check("workflow_dispatch", {}, all);
  check("pull_request", { pull_request: { head: { sha: base } } }, all);
  check("pull_request", { pull_request: { head: { sha }, changed_files: 3000 } }, all);
  const merge = git("rev-parse", "HEAD");
  const translate = commit("crates/ardia-app/src/translate/test.js");
  check("push", { before: merge }, ["repo", "translate"]);
  const manifest = commit("third_party/gpui/Cargo.toml");
  check("push", { before: translate }, ["repo"]);
  commit("apps/vault/nested/日本語 file");
  check("push", { before: manifest }, ["vault"]);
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
  assert.deepEqual(chooseShards({ full: false, files: [...slow.slice(0, 3), "scripts/ci/workflow-paths.test.mjs"] }), [1, 2]);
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

const NAMED_PATH_TESTS = ["scripts/gpui-invariants.test.mjs"];
const trackedFiles = () => execFileSync("git", ["ls-files", "-z"], { encoding: "utf8", maxBuffer: 1 << 30 }).split("\0").filter(Boolean);

function namedRepoFiles(testFile, source, tracked) {
  const files = new Set(tracked);
  const named = new Set();
  for (const [, double, single, template] of source.matchAll(/"([^"\n]*)"|'([^'\n]*)'|`([^`$\n]*)`/g)) {
    const literal = double ?? single ?? template;
    if (!literal || literal.includes("*")) continue;
    const path = posix.normalize(/^\.\.?\//.test(literal) ? posix.join(posix.dirname(testFile), literal) : literal).replace(/\/+$/, "");
    if (files.has(path)) named.add(path);
    else if (path.includes("/") && !path.startsWith("../")) for (const file of tracked) if (file.startsWith(`${path}/`)) named.add(file);
  }
  return [...named].sort();
}

function namedPathGaps(testFile, named) {
  const { on, jobs } = YAML.parse(readFileSync(".github/workflows/checks.yml", "utf8"));
  const triggers = on.pull_request.paths.map(globToRegExp);
  const repo = JSON.parse(jobs.changes.steps.find((step) => step.id === "filter").env.FILTERS).repo.map(globToRegExp);
  return named.flatMap((file) => {
    const { full, globs } = selectGlobs({ eventName: "pull_request", allGlobs, changedFiles: [file] });
    return [
      ...(full || globs.some((glob) => globToRegExp(glob).test(testFile)) ? [] : [`${file} leaves ${testFile} out of the scoped run`]),
      ...(triggers.some((pattern) => pattern.test(file)) ? [] : [`${file} never starts Checks`]),
      ...(repo.some((pattern) => pattern.test(file)) ? [] : [`${file} never starts the repository job`]),
    ];
  });
}

test("a pull request that changes a file a named-path test reads runs that test", () => {
  const tracked = trackedFiles();
  for (const testFile of NAMED_PATH_TESTS) {
    const named = namedRepoFiles(testFile, readFileSync(testFile, "utf8"), tracked);
    for (const path of [".github/land/gate.cjs", "tools/lint-rules/design-system.cjs", "packages/core/src/appUrls.ts", "clippy.toml", "version.env", "scripts/gpui-invariants-baseline.json"]) {
      assert.ok(named.includes(path), `${testFile} still names ${path}`);
    }
    assert.ok(named.some((path) => path.startsWith("third_party/gpui/gpui_macos/src/window/")), `${testFile} still reads the GPUI fork`);
    assert.deepEqual(namedPathGaps(testFile, named), []);
  }
});

test("the named-path contract reads literal, relative and folder paths and flags each gap", () => {
  const testFile = "scripts/gpui-invariants.test.mjs";
  const tracked = ["assets/brand/ardia/source/app-icon.svg", "apps/site/src/assets/app-icon.svg", "scripts/a-baseline.json", "spec/x/one.md", "spec/x/two.md", "spec/y.md", "notes/b.txt", "README.md"];
  const source = 'read("assets/brand/ardia/source/app-icon.svg"); read(`apps/site/src/assets/app-icon.svg`); import x from "./a-baseline.json"; files(\'spec/x\'); read(`${dir}/y.md`); "spec/*.md"; "README.md"; "notes"';
  assert.deepEqual(namedRepoFiles(testFile, source, tracked), [
    "README.md", "apps/site/src/assets/app-icon.svg", "assets/brand/ardia/source/app-icon.svg", "scripts/a-baseline.json", "spec/x/one.md", "spec/x/two.md",
  ]);
  assert.deepEqual(namedPathGaps(testFile, ["assets/brand/ardia/source/app-icon.svg", "apps/site/src/assets/app-icon.svg"]), []);
  assert.deepEqual(namedPathGaps(testFile, ["apps/iphone/Ardia/App.swift", "notes/b.txt"]), [
    "apps/iphone/Ardia/App.swift leaves scripts/gpui-invariants.test.mjs out of the scoped run",
    "apps/iphone/Ardia/App.swift never starts Checks",
    "apps/iphone/Ardia/App.swift never starts the repository job",
    "notes/b.txt never starts Checks",
    "notes/b.txt never starts the repository job",
  ]);
});

test("a change to the Linux ELF checks official-plugins.py imports runs the official plugins tests", () => {
  for (const file of ["scripts/linux/runtime_files.py", "scripts/linux/elf_fixture.py"]) {
    assert.ok(selectGlobs({ eventName: "pull_request", allGlobs: [], changedFiles: [file] }).globs.includes("scripts/release/official-plugins.test.mjs"), file);
  }
  assert.ok(!selectGlobs({ eventName: "pull_request", allGlobs: [], changedFiles: ["scripts/linux/x11_click.py"] }).globs.includes("scripts/release/official-plugins.test.mjs"));
});
