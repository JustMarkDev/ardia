import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { globSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { chooseShards, fileWeight, globToRegExp, namedPaths, namesFile, partitionFiles, readRootTestGlobs, scopedTestFiles, selectGlobs, shardOnePenalty, skipExpected } from "./select-root-tests.mjs";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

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
  const vault = commit("apps/vault/nested/日本語 file");
  check("push", { before: manifest }, ["repo", "vault"]);
  commit("infra/vault/nested/日本語 file");
  check("push", { before: vault }, ["vault"]);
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

test("a PR changing any file the pipefail lint scans runs that lint, wherever the file sits", () => {
  for (const file of ["scripts/engine/ci/commit-tables.sh", "engine/patches/build/env.sh", "scripts/agent/guard-git", "crates/ardia-app/resources/ubo.sh", "scripts/windows/engine/toolchain.bash"]) {
    const { full, globs } = selectGlobs({ eventName: "pull_request", allGlobs, changedFiles: [file] });
    assert.equal(full, false, file);
    assert.ok(globs.includes("scripts/lint-pipefail-readers.test.mjs"), file);
  }
  for (const file of ["scripts/engine/ci/superseded_tables.py", "crates/ardia-app/src/lib.rs", "third_party/gpui/script.sh"]) {
    const { globs } = selectGlobs({ eventName: "pull_request", allGlobs, changedFiles: [file] });
    assert.ok(!globs.includes("scripts/lint-pipefail-readers.test.mjs"), file);
  }
});

test("scoped PRs use one shard for small subsets and two for larger or slow subsets", () => {
  const files = Array.from({ length: 20 }, (_, i) => `test-${i}.test.mjs`);
  assert.deepEqual(chooseShards({ full: false, files }), [1]);
  assert.deepEqual(chooseShards({ full: false, files: [...files, "extra.test.mjs"] }), [1, 2]);
  const slow = ["scripts/agent/run.test.mjs", "scripts/symbolicate-crash.test.mjs", "scripts/linux/smoke-gpui-wayland.test.mjs", "scripts/linux/smoke-gpui-wayland-input.test.mjs"];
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
    for (const size of fullShards) {
      const shards = partitionFiles(files, size, penalty);
      assert.ok(shards[0].files.includes("scripts/lib/release-note.test.mjs"));
      assert.deepEqual(shards.flatMap((bucket) => bucket.files).sort(), files);
    }
    assert.deepEqual(buckets.flatMap((bucket) => bucket.files).sort(), files);
    assert.deepEqual(partitionFiles(files.toReversed(), 4, penalty), buckets);
    const weights = buckets.map((bucket, index) => bucket.files.reduce((sum, file) => sum + fileWeight(file), index === 0 ? penalty : 0));
    assert.ok(Math.max(...weights) - Math.min(...weights) <= 1, weights.join(", "));
    assert.ok(!buckets[0].files.includes("scripts/agent/run.test.mjs"));
    if (expected === 12) {
      const slowest = files.toSorted((a, b) => fileWeight(b) - fileWeight(a) || a.localeCompare(b)).slice(0, 4);
      for (const bucket of buckets) assert.ok(slowest.includes(bucket.files[0]));
      for (const file of ["scripts/linux/smoke-gpui-wayland-input.test.mjs", "scripts/agent/run.test.mjs", "scripts/symbolicate-crash.test.mjs", "scripts/linux/smoke-gpui-wayland.test.mjs"]) {
        assert.ok(slowest.includes(file), file);
      }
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
  const { env } = repo.steps.find((step) => step.run?.includes("node scripts/ci/select-root-tests.mjs --run"));
  assert.equal(env.SHARD, "${{ matrix.shard }}");
  assert.equal(env.SHARDS, "${{ strategy.job-total }}");
});

const rootTests = () => globSync(allGlobs).map((file) => file.replace(/\\/g, "/")).sort();
const trackedFiles = () => execFileSync("git", ["ls-files", "-z"], { encoding: "utf8", maxBuffer: 1 << 30 }).split("\0").filter(Boolean);
const CONTRACT_TEST = "scripts/ci/select-root-tests.test.mjs";
const FIXTURE_NAMES = {
  "engine/engine-key.test.mjs": [".gitignore", "README.md"],
  "packages/ardiacore/tests/engine-match.test.mjs": [".gitignore"],
  "scripts/agent/run.test.mjs": [".gitignore"],
  "scripts/agent/warm-main.test.mjs": [".gitignore"],
  "scripts/ci/linux-fixture-scope.test.mjs": ["spec/control-socket.md"],
  "scripts/ci/workflow-paths.test.mjs": ["AGENTS.md", "LICENSE", "NOTICE", "deny.toml", "pnpm-lock.yaml", "pnpm-workspace.yaml", "rustfmt.toml", "sgconfig.yml", "tsconfig.base.json", "turbo.json"],
  "scripts/ci/test-files-run.test.mjs": [".gitignore"],
  "scripts/lib/worktree-deps.test.mjs": [".gitignore", "pnpm-lock.yaml", "pnpm-workspace.yaml"],
  "scripts/release/site-version.test.mjs": ["README.md"],
};

function namedRepoFiles(testFile, source, tracked) {
  const named = namedPaths(testFile, source);
  return tracked.filter((file) => namesFile(named, file)).sort();
}

function routing(tests, sources) {
  const named = new Map(tests.map((testFile) => [testFile, namedPaths(testFile, sources.get(testFile) ?? readFileSync(testFile, "utf8"))]));
  const expand = (globs) => {
    const patterns = globs.map(globToRegExp);
    return tests.filter((testFile) => patterns.some((pattern) => pattern.test(testFile)));
  };
  return (file) => {
    const { full, globs } = selectGlobs({ eventName: "pull_request", allGlobs, changedFiles: [file] });
    return full ? tests : scopedTestFiles({ globs, allGlobs, changedFiles: [file], expand, namedPathsOf: (testFile) => named.get(testFile) });
  };
}

function checksGaps(files) {
  const { on, jobs } = YAML.parse(readFileSync(".github/workflows/checks.yml", "utf8"));
  const triggers = on.pull_request.paths.map(globToRegExp);
  const repo = JSON.parse(jobs.changes.steps.find((step) => step.id === "filter").env.FILTERS).repo.map(globToRegExp);
  return files.flatMap((file) => [
    ...(triggers.some((pattern) => pattern.test(file)) ? [] : [`${file} never starts Checks`]),
    ...(repo.some((pattern) => pattern.test(file)) ? [] : [`${file} never starts the repository job`]),
  ]);
}

function namedPathGaps(testFile, named, { tests = [testFile], sources = new Map(), fixtures = [] } = {}) {
  const route = routing(tests, sources);
  return named.flatMap((file) => [
    ...(route(file).includes(testFile) ? [] : [`${file} leaves ${testFile} out of the scoped run`]),
    ...(fixtures.includes(file) ? [] : checksGaps([file])),
  ]);
}

test("a pull request that changes a file any root test names runs that test", () => {
  const tracked = trackedFiles();
  const tests = rootTests();
  const sources = new Map(tests.map((testFile) => [testFile, readFileSync(testFile, "utf8")]));
  assert.ok(tests.length > 150 && tests.includes("scripts/gpui-invariants.test.mjs") && tests.includes("apps/browser/src/boundaries.test.mjs"));
  const route = routing(tests, sources);
  const routes = new Map();
  const gaps = [];
  for (const testFile of tests) {
    const named = namedRepoFiles(testFile, sources.get(testFile), tracked);
    const fixtures = FIXTURE_NAMES[testFile] ?? [];
    for (const fixture of fixtures) {
      assert.ok(named.includes(fixture), `${testFile} no longer names ${fixture}, so drop it from FIXTURE_NAMES`);
      assert.notDeepEqual(checksGaps([fixture]), [], `${fixture} starts Checks now, so drop it from FIXTURE_NAMES`);
    }
    for (const file of named) {
      if (!routes.has(file)) routes.set(file, route(file));
      if (!routes.get(file).includes(testFile)) gaps.push(`${file} leaves ${testFile} out of the scoped run`);
    }
    if (testFile === CONTRACT_TEST) continue;
    gaps.push(...checksGaps(named.filter((file) => !fixtures.includes(file))).map((gap) => `${gap} though ${testFile} reads it`));
  }
  for (const [testFile, path] of [
    ["scripts/gpui-invariants.test.mjs", ".github/land/gate.cjs"],
    ["scripts/gpui-invariants.test.mjs", "tools/lint-rules/design-system.cjs"],
    ["scripts/gpui-invariants.test.mjs", "scripts/gpui-invariants-baseline.json"],
    ["scripts/engine/op-coverage.test.mjs", "spec/engine/desktop-tab-ops.json"],
    ["scripts/release/preflight.test.mjs", "apps/browser/official-plugins.json"],
    ["scripts/windows/engine/tests/launch_features.test.mjs", "crates/ardia-engine/src/page_script.js"],
  ]) {
    assert.ok(namedRepoFiles(testFile, sources.get(testFile), tracked).includes(path), `${testFile} still names ${path}`);
  }
  assert.deepEqual(gaps, []);
});

function scannedFiles(source, tracked) {
  const corpus = source.match(/const corpusPaths = tracked\(([^)]*)\)\s*\.filter\(\(path\) => \/(.+?)\/\.test\(path\)/);
  const appKit = source.match(/"ls-files", "-z", "--", ((?:"\*\.\w+",?\s*)+)\]/);
  assert.ok(corpus && appKit, "scripts/gpui-invariants.test.mjs no longer scans the pub item corpus or AppKit sources the way this contract reads them");
  const roots = [...corpus[1].matchAll(/"([^"]+)"/g)].map(([, root]) => root);
  const corpusExtension = new RegExp(corpus[2]);
  const appKitExtensions = [...appKit[1].matchAll(/"\*(\.\w+)"/g)].map(([, extension]) => extension);
  return tracked.filter((file) => (roots.some((root) => file.startsWith(`${root}/`)) && corpusExtension.test(file))
    || appKitExtensions.some((extension) => file.endsWith(extension)));
}

test("a pull request that changes a file gpui-invariants scans without naming runs it", () => {
  const testFile = "scripts/gpui-invariants.test.mjs";
  const tracked = trackedFiles();
  const scanned = scannedFiles(readFileSync(testFile, "utf8"), tracked);
  for (const prefix of [["apps", "iphone"], ["apps", "android"], ["apps", "dashboard"], ["packages", "core"], ["scripts", "agent"], ["extras", "plugins"]].map(([top, folder]) => `${top}/${folder}/`)) {
    assert.ok(scanned.some((file) => file.startsWith(prefix)), `${testFile} still scans ${prefix}`);
  }
  const gaps = [];
  for (const file of scanned) {
    const { full, globs } = selectGlobs({ eventName: "pull_request", allGlobs, changedFiles: [file] });
    if (!full && !globs.includes(testFile)) gaps.push(`${file} leaves ${testFile} out of the scoped run`);
  }
  gaps.push(...checksGaps(scanned).map((gap) => `${gap} though ${testFile} scans it`));
  assert.deepEqual(gaps, []);
});

test("a pull request that changes anything the privacy host scan reads runs it", () => {
  const scan = readFileSync("scripts/privacy-endpoints.test.mjs", "utf8").match(/const SCANNED = \[([\s\S]*?)\];/)[1];
  const roots = [...scan.matchAll(/"([^"]+)"/g)].map((match) => match[1]);
  assert.ok(roots.length > 5);
  for (const file of ["spec/privacy.md", ...roots.map((root) => (root.endsWith(".json") ? root : `${root}/src/new.rs`))]) {
    const { full, globs } = selectGlobs({ eventName: "pull_request", fullCi: "", allGlobs: readRootTestGlobs(), changedFiles: [file] });
    assert.ok(full || globs.includes("scripts/privacy-endpoints.test.mjs"), file);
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
  assert.deepEqual(namedPathGaps(testFile, ["apps/iphone/Ardia/App.swift", "notes/b.txt", "README.md"], { fixtures: ["README.md"] }), [
    "notes/b.txt never starts Checks",
    "notes/b.txt never starts the repository job",
  ]);
  const opCoverage = "scripts/engine/op-coverage.test.mjs";
  const sources = new Map([[opCoverage, 'readFileSync("spec/engine/desktop-tab-ops.json"); scan("scripts/windows/engine/src/ardia/win")']]);
  assert.deepEqual(namedPathGaps(opCoverage, ["spec/engine/desktop-tab-ops.json", "scripts/windows/engine/src/ardia/win/tab.cc"], { sources }), []);
  assert.deepEqual(namedPathGaps(opCoverage, ["spec/engine/desktop-tab-ops.json"], { sources: new Map([[opCoverage, ""]]) }), [
    `spec/engine/desktop-tab-ops.json leaves ${opCoverage} out of the scoped run`,
  ]);
  assert.equal(namesFile(new Set(["spec"]), "spec/engine/build.md"), false);
  assert.equal(namesFile(new Set(["spec/engine"]), "spec/engine/build.md"), true);
  assert.equal(namesFile(new Set(["spec/engine/build"]), "spec/engine/build.md"), false);
});

test("the gpui-invariants scan contract follows the test's own corpus roots and extensions", () => {
  const tracked = ["apps/iphone/App.swift", "apps/iphone/logo.png", "infra/tool.swift", "infra/x.ts", "crates/a/src/lib.rs", "spec/x.md"];
  const source = 'const corpusPaths = tracked("crates", "apps")\n    .filter((path) => /\\.(?:rs|swift)$/.test(path) && ok);\nexecFileSync("git", ["ls-files", "-z", "--", "*.rs", "*.swift"])';
  assert.deepEqual(scannedFiles(source, tracked), ["apps/iphone/App.swift", "infra/tool.swift", "crates/a/src/lib.rs"]);
});

test("Checks plans scoped shards from the same test sources the run reads", () => {
  const { steps } = YAML.parse(readFileSync(".github/workflows/checks.yml", "utf8")).jobs.changes;
  const sparse = steps[0].with["sparse-checkout"].trim().split("\n");
  for (const glob of allGlobs) assert.ok(sparse.includes(`/${glob}`), `the which-checks-run checkout leaves out ${glob}, so --plan cannot read those tests`);
});

test("--run adds the root tests that name a changed path and only those", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "checks-named-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", [
    "-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", ...args,
  ], { cwd, encoding: "utf8" }).trim();
  const write = (path, text) => {
    mkdirSync(dirname(join(cwd, path)), { recursive: true });
    writeFileSync(join(cwd, path), text);
  };
  git("init", "-q", "-b", "base");
  write("package.json", JSON.stringify({ scripts: { "test:root": 'node --test "scripts/**/*.test.mjs"' } }));
  write("spec/engine/desktop-tab-ops.json", "{}");
  write("spec/engine/unread.json", "{}");
  const pass = 'import { test } from "node:test"; test("ok", () => {});';
  write("scripts/engine/op-coverage.test.mjs", `const spec = "spec/engine/desktop-tab-ops.json";\n${pass}`);
  write("scripts/agent/other.test.mjs", `const spec = "spec/engine/other.json";\n${pass}`);
  git("add", ".");
  git("commit", "-qm", "base");
  git("checkout", "-qb", "topic");
  const run = (changed) => {
    git("checkout", "-q", "-B", "topic", "base");
    write(changed, `{"v":${Date.now()}}`);
    git("commit", "-qam", "change");
    const head = git("rev-parse", "HEAD");
    git("checkout", "-q", "base");
    git("checkout", "-q", "-B", "merge");
    git("merge", "-q", "--no-ff", "--no-edit", "topic");
    const env = {
      PATH: process.env.PATH, EVENT_NAME: "pull_request", GITHUB_EVENT_NAME: "pull_request",
      GITHUB_EVENT_PATH: join(cwd, ".event"), GITHUB_OUTPUT: join(cwd, ".output"), SHARD: "1", SHARDS: "1",
    };
    writeFileSync(env.GITHUB_EVENT_PATH, JSON.stringify({ pull_request: { head: { sha: head } } }));
    writeFileSync(env.GITHUB_OUTPUT, "");
    const script = resolve("scripts/ci/select-root-tests.mjs");
    const plan = execFileSync(process.execPath, [script, "--plan"], { cwd, env, encoding: "utf8" });
    const output = execFileSync(process.execPath, [script, "--run"], { cwd, env, encoding: "utf8" });
    return { plan, ran: [...output.matchAll(/^PASS (\S+)/gm)].map(([, file]) => file) };
  };
  assert.deepEqual(run("spec/engine/desktop-tab-ops.json"), {
    plan: "Planned root tests: full=false files=1 shards=[1]\n",
    ran: ["scripts/engine/op-coverage.test.mjs"],
  });
  assert.deepEqual(run("spec/engine/unread.json").ran, []);
});

test("--run prints every skipped test, and in CI fails on one that skips for a reason nobody listed", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "checks-skips-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  writeFileSync(join(cwd, "package.json"), JSON.stringify({ scripts: { "test:root": 'node --test "*.test.mjs"' } }));
  const run = (skip, env = {}, name = "held back") => {
    writeFileSync(join(cwd, "a.test.mjs"), `import { describe, test } from "node:test"; test("ran", () => {}); describe("group", () => { test(${JSON.stringify(name)}, { skip: ${JSON.stringify(skip)} }, () => {}); });`);
    const { status, stdout, stderr } = spawnSync(process.execPath, [resolve("scripts/ci/select-root-tests.mjs"), "--run"], { cwd, env: { PATH: process.env.PATH, ...env }, encoding: "utf8" });
    return { status, printed: stdout.match(/^  SKIP .*$/m)?.[0], error: stderr.match(/^::error .*$/m)?.[0] ?? "" };
  };
  assert.deepEqual(run("no browser"), { status: 0, printed: "  SKIP held back: no browser", error: "" });
  const inCi = run("no browser", { CI: "true" });
  assert.equal(inCi.status, 1);
  assert.match(inCi.error, /file=a\.test\.mjs::"held back" didn't run in CI: no browser/);
  assert.equal(run(true, { CI: "true" }).status, 1, "a skip without a reason fails too");
  assert.equal(run("no v* tags in this clone", { CI: "true" }).status, 0);
  for (const [name, reason] of [["held back", "download failed (1ms) # needs lld-link"], ["case (1ms) # needs codesign", "download failed"]]) {
    const { status, printed } = run(reason, { CI: "true" }, name);
    assert.deepEqual({ status, printed }, { status: 1, printed: `  SKIP ${name}: ${reason}` });
  }
  assert.equal(skipExpected("needs a browser. Download failed (the Linux workflow installs them)", "linux"), false);
  assert.equal(skipExpected("needs codesign", "linux"), true);
  assert.equal(skipExpected("needs codesign", "darwin"), false, "a Mac has it");
});

test("a change to the Linux ELF checks official-plugins.py imports runs the official plugins tests", () => {
  for (const file of ["scripts/linux/runtime_files.py", "scripts/linux/elf_fixture.py"]) {
    assert.ok(selectGlobs({ eventName: "pull_request", allGlobs: [], changedFiles: [file] }).globs.includes("scripts/release/official-plugins.test.mjs"), file);
  }
  assert.ok(!selectGlobs({ eventName: "pull_request", allGlobs: [], changedFiles: ["scripts/linux/x11_click.py"] }).globs.includes("scripts/release/official-plugins.test.mjs"));
});

test("ordinary crate edits run the fast embed test without the full workflow-paths suite, while manifest, workflow and cargo-path changes still run workflow-paths", () => {
  const tests = rootTests();
  const sources = new Map(tests.map((testFile) => [testFile, readFileSync(testFile, "utf8")]));
  const route = routing(tests, sources);
  for (const file of ["crates/ardia-ui/src/sidebar/row.rs", "crates/ardia-state/src/tabs.rs", "crates/ardia-omnibox/src/lib.rs"]) {
    const picked = route(file);
    assert.ok(picked.includes("scripts/ci/workflow-embeds.test.mjs"), `${file} runs workflow-embeds.test.mjs`);
    assert.ok(!picked.includes("scripts/ci/workflow-paths.test.mjs"), `${file} skips workflow-paths.test.mjs`);
  }
  for (const file of ["Cargo.toml", "crates/ardia-ui/Cargo.toml", ".github/workflows/gpui.yml", "scripts/lib/cargo-path.sh", "scripts/linux/build-gpui.sh", "scripts/agent/locked"]) {
    assert.ok(route(file).includes("scripts/ci/workflow-paths.test.mjs"), `${file} runs workflow-paths.test.mjs`);
  }
});
