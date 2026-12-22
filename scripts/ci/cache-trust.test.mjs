import assert from "node:assert/strict";
import { test } from "node:test";
import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { checkRepo, checkTexts, evaluate, reaching } from "./cache-trust.mjs";
import { requirePackage } from "../lib/packages.cjs";

const { parse } = requirePackage("yaml");

const ROOT = fileURLToPath(new URL("../../", import.meta.url));

const workflow = (on, steps, { jobIf = "", env = "", jobEnv = "" } = {}) => `name: T
on:
${on}
${env ? `env:\n${env}\n` : ""}jobs:
  build:
${jobIf ? `    if: ${jobIf}\n` : ""}    runs-on: x
${jobEnv ? `    env:\n${jobEnv}\n` : ""}    steps:
${steps}
`;
const PR = "  pull_request:\n  push:\n    branches: [main]";
const save = (condition = "", key = "k-${{ github.sha }}") => `      - ${condition ? `if: ${condition}\n        ` : ""}uses: actions/cache/save@abc
        with:
          path: p
          key: ${key}`;
const problems = (text, extra = {}) => checkTexts({ workflows: { "w.yml": text, ...extra } });

test("no untrusted run in this repository can write a cache a trusted run restores", () => {
  assert.deepEqual(checkRepo(ROOT), []);
});

test("Mac release toolchains only write the Intel key on a main miss after an enabled restore", () => {
  const { jobs } = parse(readFileSync(new URL("../../.github/workflows/release.yml", import.meta.url), "utf8"));
  assert.equal(jobs.preflight.outputs.cache_scope, "${{ github.ref == 'refs/heads/main' }}");
  const saves = (job) => jobs[job].steps.filter((step) => step.uses?.startsWith("actions/cache/save@") && step.with.path === "${{ steps.cargo-inputs.outputs.path }}");
  assert.deepEqual(saves("build"), []);
  const intel = saves("intel-build");
  assert.equal(intel.length, 1);
  assert.equal(intel[0].if, "needs.preflight.outputs.cache_scope == 'true' && steps.rustup-cache.outcome == 'success' && steps.rustup-cache.outputs.cache-hit != 'true'");
  assert.equal(intel[0].with.key, "${{ steps.rustup-cache.outputs.cache-primary-key }}");
});

test("a matching main lock skips the immutable PR key and only a miss enables the PR restore", () => {
  const action = (name) => parse(readFileSync(new URL(`../../.github/actions/${name}/action.yml`, import.meta.url), "utf8"));
  const rust = action("rust-env");
  const save = action("rust-cache-save").runs.steps.find((step) => step.uses?.startsWith("actions/cache/save@"));
  const restores = rust.runs.steps.filter((step) => step.with?.path === "${{ inputs.cache_path }}");
  assert.deepEqual(restores.map((step) => step.id), ["main-cache", "cache"]);
  const [main, direct] = restores;
  assert.match(main.uses, /^actions\/cache\/restore@/);
  assert.equal(direct.uses, main.uses);
  const prefix = "${{ steps.key.outputs.base }}-main-${{ inputs.lock_hash }}-${{ steps.key.outputs.xcode_prefix }}";
  assert.equal(main.with.key, prefix + "latest");
  const [mainPrimary, mainPrevious] = main.with["restore-keys"].trim().split("\n");
  assert.equal(mainPrimary, prefix);
  assert.equal(mainPrevious, "${{ steps.key.outputs.xcode_prefix && steps.key.outputs.previous_base && format('{0}-main-{1}-', steps.key.outputs.previous_base, inputs.lock_hash) || '' }}");
  assert.equal(direct.with.key, "${{ steps.key.outputs.base }}-${{ github.event_name == 'pull_request' && format('pr-{0}-{1}', github.event.pull_request.number, inputs.lock_hash) || steps.key.outputs.main_scope }}");
  assert.equal(save.with.key, direct.with.key.replace("steps.key.outputs.base", "inputs.key_prefix")
    .replace("inputs.lock_hash", "inputs.lock").replace("steps.key.outputs.main_scope", "inputs.main_scope"));
  assert.equal(save.if, "inputs.save == 'true'");
  const [lock, xcodeFallback, toolchain, legacy, ...fallback] = direct.with["restore-keys"].trim().split("\n");
  assert.equal(lock, "${{ github.event_name != 'pull_request' && format('{0}-main-{1}-{2}', steps.key.outputs.base, inputs.lock_hash, steps.key.outputs.xcode_prefix) || '' }}");
  assert.equal(xcodeFallback, "${{ steps.key.outputs.xcode_prefix && format('{0}-main-{1}-', steps.key.outputs.base, inputs.lock_hash) || '' }}");
  assert.equal(toolchain, "${{ steps.key.outputs.base }}-main-");
  assert.equal(legacy, "${{ steps.key.outputs.legacy }}-main-");
  for (const key of fallback) assert.match(key, /format\('\{0\}-main-/);
  function enabled(event, matched, restore = "true") {
    return restores.map((step) => evaluate(step.if.replace("inputs.restore_cargo_cache", `'${restore}'`)
      .replace("steps.main-cache.outputs.cache-matched-key", `'${matched}'`), event));
  }
  const pr = "gpui-pr-11811-abc";
  const fresh = "gpui-main-abc-new";
  function restorePR(newestFirst) {
    const lockPrefix = mainPrimary
      .replace("${{ steps.key.outputs.base }}", "gpui")
      .replace("${{ inputs.lock_hash }}", "abc")
      .replace("${{ steps.key.outputs.xcode_prefix }}", "");
    const matched = newestFirst.find((key) => key.startsWith(lockPrefix)) ?? "";
    const [probe, fallback] = enabled("pull_request", matched);
    assert.equal(probe, true);
    assert.equal(fallback, matched === "");
    return fallback && newestFirst.includes(pr) ? pr : matched;
  }
  assert.equal(restorePR([fresh, pr, "gpui-main-abc-old"]), fresh);
  assert.equal(restorePR(["gpui-main-other-new", pr]), pr);
  for (const event of ["push", "workflow_dispatch", "workflow_call"]) {
    assert.deepEqual(enabled(event, ""), [false, true]);
  }
  for (const event of ["push", "pull_request"]) assert.deepEqual(enabled(event, "", "false"), [false, false]);
  const policy = rust.runs.steps.find((step) => step.id === "policy");
  assert.equal(policy.env.MATCHED, "${{ steps.main-cache.outputs.cache-matched-key || steps.cache.outputs.cache-matched-key }}");
  assert.equal(policy.env.HIT, "${{ steps.cache.outputs.cache-hit || steps.main-cache.outputs.cache-hit }}");
  assert.equal(rust.outputs.matched_key.value, policy.env.MATCHED);
  assert.equal(rust.outputs.cache_hit.value, policy.env.HIT);
  assert.equal(rust.outputs.save.value, "${{ steps.policy.outputs.save }}");
});

test("GPUI macOS native and lint jobs share source-keyed main caches under the Rust save policy", () => {
  const { jobs } = parse(readFileSync(new URL("../../.github/workflows/gpui.yml", import.meta.url), "utf8"));
  for (const [id, prefix] of [["macos", "gpui-macos-v3"], ["macos-lint", "gpui-macos-clippy-v2"]]) {
    const { steps } = jobs[id];
    const rust = steps.find((step) => step.uses === "./.github/actions/rust-env");
    assert.equal(rust.with.cache_prefix, prefix, id);
    assert.equal(rust.with.cache_window_hours, id === "macos-lint" ? "2" : undefined, id);
    assert.equal(rust.with.fallback_cache_prefix, undefined, id);
    const save = steps.find((step) => step.uses === "./.github/actions/rust-cache-save");
    for (const key of ["key_prefix", "lock", "save", "main_scope"]) {
      assert.equal(save.with[key], "${{ steps.env.outputs." + key + " }}", `${id}.${key}`);
    }
  }
});

test("Linux saves the restored Flatpak paths only after a trusted cache miss and successful pruning", () => {
  const { jobs } = parse(readFileSync(new URL("../../.github/workflows/linux.yml", import.meta.url), "utf8"));
  for (const id of ["gpui-install", "release-flatpak-x64", "release-flatpak-arm64"]) {
    const { steps } = jobs[id];
    const restore = steps.find((step) => step.id === "tools-cache");
    const prune = steps.find((step) => step.id === "prune-tools");
    const save = steps[steps.indexOf(prune) + 1];
    assert.equal(restore.with["restore-keys"], "linux-tools-v2${{ env.SUFFIX }}-main-full-");
    assert.ok(restore.with.key.startsWith(restore.with["restore-keys"]));
    assert.ok(restore.with.key.includes(prune.run));
    assert.equal(prune.run, "scripts/linux/prune-flatpak-cache.sh");
    assert.match(save.uses, /^actions\/cache\/save@/);
    assert.equal(save.with.path, restore.with.path);
    assert.equal(save.with.key, "${{ steps.tools-cache.outputs.cache-primary-key }}");
    for (const step of [prune, save]) assert.equal(evaluate(step.if, "pull_request"), false);
    let miss = prune.if.replace("success()", "true").replace("steps.tools-cache.outputs.cache-hit", "'false'");
    if (id !== "gpui-install") {
      const recheck = steps.find((step) => step.id === "tools-recheck");
      assert.equal(recheck.with["lookup-only"], true);
      assert.equal(recheck.with.key, save.with.key);
      assert.equal(recheck.with.path, save.with.path);
      assert.equal(evaluate(miss.replace("steps.tools-recheck.outputs.cache-hit", "'true'"), "push"), false);
      miss = miss.replace("steps.tools-recheck.outputs.cache-hit", "'false'");
    }
    assert.equal(evaluate(miss.replace("github.ref", "'refs/heads/main'").replace("matrix.suite", "'flatpak-ubuntu'"), "push"), true);
    assert.equal(evaluate(miss.replace("github.ref", "'refs/heads/topic'").replace("matrix.suite", "'flatpak-ubuntu'"), "workflow_dispatch"), false);
    if (id === "gpui-install") assert.equal(evaluate(miss.replace("github.ref", "'refs/heads/main'").replace("matrix.suite", "'flatpak-fedora'"), "push"), false);
    assert.equal(evaluate(prune.if.replace("github.ref", "'refs/heads/main'").replace("steps.tools-cache.outputs.cache-hit", "'true'"), "push"), false);
    for (const outcome of ["success", "failure", "skipped"]) {
      const condition = save.if.replace("success()", "true").replace("steps.prune-tools.outcome", `'${outcome}'`);
      assert.equal(evaluate(condition.replace("github.ref", "'refs/heads/main'"), "workflow_dispatch"), outcome === "success");
      assert.equal(evaluate(condition.replace("github.ref", "'refs/heads/topic'"), "workflow_dispatch"), false);
    }
  }
});

test("Linux and Windows workflows guard every actions/cache/save step to refs/heads/main", () => {
  for (const name of ["linux.yml", "windows.yml"]) {
    const { jobs } = parse(readFileSync(new URL(`../../.github/workflows/${name}`, import.meta.url), "utf8"));
    let count = 0;
    for (const [id, job] of Object.entries(jobs)) {
      for (const step of job.steps ?? []) {
        if (!step.uses?.startsWith("actions/cache/save@")) continue;
        count += 1;
        assert.match(step.if ?? "", /github\.ref == 'refs\/heads\/main'/, `${name} ${id} saves ${step.with?.key} without main ref guard`);
        assert.equal(evaluate((step.if ?? "").replace("github.ref", "'refs/heads/topic'"), "workflow_dispatch"), false, `${name} ${id} allows non-main dispatch`);
      }
    }
    assert.ok(count >= 6, `${name} still has guarded cache saves`);
  }
});

test("Linux install containers save on main pushes and allow main dispatches for deb only", () => {
  const { steps } = parse(readFileSync(new URL("../../.github/workflows/linux.yml", import.meta.url), "utf8")).jobs["gpui-install"];
  const restore = steps.find((step) => step.id === "distro-cache");
  assert.match(restore.uses, /^actions\/cache\/restore@/);
  assert.equal(restore.with.key, "linux-distro-v1-${{ matrix.suite }}-${{ steps.apt-meta.outputs.week }}${{ (matrix.suite == 'rpm-alma' || matrix.suite == 'rpm-fedora') && '-repodata' || '' }}");
  const save = steps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.path === restore.with.path);
  assert.equal(save.with.key, "${{ steps.distro-cache.outputs.cache-primary-key }}");
  for (const step of [steps.find((step) => step.id === "distro-packages"), save]) {
    assert.equal(evaluate(step.if, "pull_request"), false);
    const ready = step.if.replace("steps.install.outputs.tested", "'true'")
      .replace("steps.distro-cache.outputs.cache-hit", "'false'").replace("steps.distro-packages.outputs.save", "'true'");
    const main = ready.replace("github.ref", "'refs/heads/main'");
    for (const suite of ["deb", "rpm-fedora", "flatpak-ubuntu"]) {
      const condition = main.replace("matrix.suite", `'${suite}'`);
      assert.equal(evaluate(condition, "push"), true);
      assert.equal(evaluate(condition, "workflow_dispatch"), suite === "deb");
    }
    assert.equal(evaluate(ready.replace("github.ref", "'refs/heads/topic'"), "workflow_dispatch"), false);
  }
});

const RUNS_AFTER_FAILURE = /\b(?:always|cancelled|failure)\(\)/;
const NAMES_SUCCESS = /steps\.[\w-]+\.(?:outcome|conclusion) == 'success'/;
const savesAfterFailure = (steps) =>
  steps.filter(({ if: condition = "", uses = "", with: { key = "", path = "" } = {} }) => {
    if (!/^(?:actions\/cache\/save@|\.\/\.github\/actions\/[\w-]*cache-save$)/.test(uses) || !RUNS_AFTER_FAILURE.test(condition)) return false;
    const onlyThisRun = /github\.(?:run_id|sha)\b/.test(key);
    const namesContent = String(path).split("\n").some((saved) => saved && key.includes(`hashFiles('${saved}/`));
    return !NAMES_SUCCESS.test(condition) && !onlyThisRun && !namesContent;
  });
const cacheSteps = () =>
  globSync([".github/workflows/*.yml", ".github/actions/*/action.yml"], { cwd: ROOT }).flatMap((file) => {
    const { env, jobs, runs } = parse(readFileSync(`${ROOT}${file}`, "utf8"), { merge: true });
    return Object.entries(jobs ?? { action: runs }).map(([job, { steps = [], env: jobEnv }]) => ({ where: `${file} ${job}`, steps, env: { ...env, ...jobEnv } }));
  });

test("a failed job never saves a cache under a key later runs reuse", () => {
  const cached = (condition, key = "deps-${{ hashFiles('lock') }}", uses = "actions/cache/save@abc") => savesAfterFailure([{ if: condition, uses, with: { path: "deps", key } }]).length;
  assert.equal(cached("${{ !cancelled() && steps.gradle.outputs.cache-hit != 'true' }}"), 1);
  assert.equal(cached("always()"), 1);
  assert.equal(cached("${{ !cancelled() }}", undefined, "./.github/actions/rust-cache-save"), 1);
  assert.equal(cached("${{ success() && steps.gradle.outputs.cache-hit != 'true' }}"), 0);
  assert.equal(cached("${{ github.event_name == 'push' }}"), 0);
  assert.equal(cached("${{ !cancelled() && steps.install.outcome == 'success' }}"), 0);
  assert.equal(cached("always()", "deps-${{ github.run_id }}"), 0);
  assert.equal(cached("always()", "maps-${{ hashFiles('deps/*.gz') }}"), 0);
  const jobs = cacheSteps();
  assert.ok(jobs.flatMap(({ steps }) => steps).filter(({ uses }) => uses?.startsWith("actions/cache/save@")).length > 30);
  const found = jobs.flatMap(({ where, steps }) => savesAfterFailure(steps).map(({ with: { key } = {} }) => `${where}: ${key}`));
  assert.deepEqual(found, [], "a partial install saved under a fixed key breaks every later run: drop !cancelled(), or require steps.<id>.outcome == 'success' of the step that fills it");
});

test("no cache path holds a .. segment, which actions/cache refuses with only a warning", () => {
  const climbs = (env) => ({ uses = "", with: { path = "" } = {} }) =>
    /^actions\/cache(?:\/|@)/.test(uses) && /(?:^|\/)\.\.(?:\/|$)/m.test(String(path).replace(/\$\{\{ *env\.(\w+) *\}\}/g, (whole, name) => env[name] ?? whole));
  const overlay = { uses: "actions/cache/save@abc", with: { path: "${{ env.OVERLAY }}" } };
  assert.ok(climbs({ OVERLAY: "${{ github.workspace }}/../engine-overlay" })(overlay));
  assert.ok(!climbs({ OVERLAY: "/home/runner/engine-overlay" })(overlay));
  assert.deepEqual(cacheSteps().flatMap(({ where, steps, env }) => steps.filter(climbs(env)).map(({ with: { path } }) => `${where}: ${path}`)), []);
});

test("a job that installs zstd, itself or through mac_tree.sh, does it before its first cache step, so saves and restores use one format", () => {
  const installs = ({ run = "" }) => /brew install[^\n]*\bzstd\b/.test(run);
  const late = (steps) => {
    const cache = steps.findIndex(({ uses = "" }) => /^actions\/cache(?:\/|@)/.test(uses));
    if (cache < 0 || !steps.some((step) => installs(step) || /\bmac_tree\.sh\b/.test(step.run ?? ""))) return false;
    return !steps.slice(0, cache).some(installs);
  };
  const restore = { uses: "actions/cache/restore@abc" };
  const install = { run: "command -v zstd >/dev/null || brew install -q zstd" };
  const tree = { run: "scripts/engine/ci/mac_tree.sh prefix" };
  assert.ok(late([tree, restore, tree]));
  assert.ok(late([restore, install]));
  assert.ok(!late([install, restore, tree]));
  assert.ok(!late([restore]));
  assert.deepEqual(cacheSteps().filter(({ steps }) => late(steps)).map(({ where }) => where), []);
});

test("the check sees this repository's untrusted events, reusable calls and composite actions", () => {
  const breach = (workflows, actions = {}) => checkTexts({ workflows, actions });
  const real = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
  assert.ok(breach({ "w.yml": real(".github/workflows/rust.yml").replace("github.event_name == 'push' && steps.cache.outputs.cache-hit != 'true'", "steps.cache.outputs.cache-hit != 'true'") }).some((p) => /rust\.yml|w\.yml/.test(p) && /cache save/.test(p)), "rust.yml's core-rs save is what keeps pull requests out");
  const action = real(".github/actions/core-rs-xcframework/action.yml").replace("github.event_name == 'push' && ", "");
  assert.ok(breach({ "w.yml": workflow(PR, "      - uses: ./.github/actions/core-rs-xcframework") }, { ".github/actions/core-rs-xcframework": action }).some((p) => /core-rs-xcframework/.test(p)), "a composite action is checked against the events of the step that uses it");
  assert.deepEqual(breach({ "w.yml": workflow("  push:", "      - uses: ./.github/actions/core-rs-xcframework") }, { ".github/actions/core-rs-xcframework": action }), [], "a push caller lets the composite action save");
});

test("an event comparison counts only where it decides the condition", () => {
  assert.equal(evaluate("${{ !cancelled() && github.event_name == 'push' && steps.x.outputs.cache-hit != 'true' }}", "pull_request"), false);
  assert.equal(evaluate("github.event_name == 'schedule'", "pull_request_target"), false);
  assert.equal(evaluate("${{ github.event_name == 'push' || github.event_name == 'workflow_dispatch' }}", "pull_request"), false, "an || of trusted events still keeps pull requests out");
  assert.equal(evaluate("${{ github.event_name == 'push' || always() }}", "pull_request"), null);
  assert.equal(evaluate("${{ !(github.event_name == 'pull_request') }}", "pull_request"), false);
  assert.equal(evaluate("${{ !(github.event_name == 'pull_request') }}", "pull_request_target"), true);
  assert.equal(evaluate("${{ contains(format('{0}', github.event_name == 'push'), 'true') }}", "pull_request"), null, "a comparison inside a function's argument decides nothing");
  assert.equal(evaluate("${{ contains(fromJSON('[\"push\"]'), github.event_name) }}", "pull_request"), null);
  assert.equal(evaluate("${{ github.event_name == 'push' }} extra", "pull_request"), null, "text around an expression makes a string, which is always true");
  assert.equal(evaluate("github.event_name == 'PUSH'", "push"), true, "comparisons ignore case as Actions does");
  assert.equal(evaluate("github.event_name == ", "pull_request"), null, "an expression that doesn't parse decides nothing");
  assert.equal(evaluate("1 == '1'", "pull_request"), null, "Actions coerces values of different types, so their comparison decides nothing");
  assert.equal(evaluate("github.event_name != 1 && github.event_name == 'push'", "pull_request"), false);
  assert.equal(evaluate("${{ github.event_name == 'push' || true == 'true' }}", "pull_request"), null);
  assert.deepEqual([...reaching("${{ github.event_name != 'pull_request' }}", new Set(["pull_request", "pull_request_target"]))], ["pull_request_target"]);
});

test("a pull request run's cache save needs a trusted gate or a key naming the pull request", () => {
  assert.equal(problems(workflow(PR, save())).length, 1);
  assert.equal(problems(workflow(PR, save("${{ !cancelled() && github.event_name == 'push' }}"))).length, 0);
  assert.equal(problems(workflow(PR, save("${{ github.event_name == 'push' || github.head_ref == 'mine' }}"))).length, 1, "an escape for one branch still lets a pull request save");
  assert.equal(problems(workflow(PR, save("${{ format('{0}', github.event_name == 'push') }}"))).length, 1);
  assert.equal(problems(workflow(PR, save("", "k-pr-${{ github.event.pull_request.number }}"))).length, 0);
  assert.equal(problems(workflow("  push:\n    branches: [main]", save())).length, 0, "a workflow no untrusted event starts can save");
  assert.equal(problems(workflow(PR, save(), { jobIf: "${{ github.event_name == 'push' }}" })).length, 0, "a job gated to a trusted event can save");
});

test("a key's env reference resolves step over job over workflow", () => {
  const keyed = (stepEnv) => workflow(PR, `      - uses: actions/cache/save@abc
${stepEnv ? `        env:\n${stepEnv}\n` : ""}        with:
          key: overlay-\${{ env.BRANCH }}`, {
    env: "  BRANCH: pr-${{ github.event.pull_request.number }}",
    jobEnv: "      BRANCH: ${{ github.ref_name }}",
  });
  assert.equal(problems(keyed("")).length, 1, "the job's env hides the workflow's");
  assert.equal(problems(keyed("          BRANCH: pr-${{ github.event.pull_request.number }}")).length, 0, "the step's env wins");
  const composite = (callerEnv) => checkTexts({
    workflows: { "w.yml": workflow(PR, `      - uses: ./.github/actions/saver\n${callerEnv ? `        env:\n${callerEnv}\n` : ""}`) },
    actions: { ".github/actions/saver": "runs:\n  using: composite\n  steps:\n    - uses: actions/cache/save@abc\n      with:\n        key: overlay-${{ env.BRANCH }}\n" },
  });
  assert.equal(composite("").length, 1);
  assert.equal(composite("          BRANCH: pr-${{ github.event.pull_request.number }}").length, 0, "a composite action's step sees the env of the step that uses it");
  assert.equal(composite("          BRANCH: pr-${{ github.event.pull_request.number }}\n          branch: stable").length, 1, "Windows merges env case-insensitively, so a name set in two cases is unknown");
  const rewritten = (writer) => workflow(PR, `      - run: ${writer}
      - uses: actions/cache/save@abc
        with:
          key: overlay-\${{ env.BRANCH }}`, { jobEnv: "      BRANCH: pr-${{ github.event.pull_request.number }}" });
  assert.equal(problems(rewritten('Add-Content $env:github_env "BRANCH=stable"')).length, 1, "a step that writes GITHUB_ENV can change what a later key's env names");
  assert.equal(problems(rewritten('echo BRANCH=stable >> "${{ github.env }}"')).length, 1, "github.env names the same file");
});

test("pull request jobs mount a sticky disk without committing it and get no cache credential", () => {
  const disk = (commit) => workflow(PR, `      - uses: useblacksmith/stickydisk@abc
        with:
          key: tree
          path: /t${commit === undefined ? "" : `\n          commit: ${commit}`}`);
  assert.equal(problems(disk(undefined)).length, 1, "a sticky disk commits by default");
  assert.equal(problems(disk('"true"')).length, 1);
  assert.equal(problems(disk("${{ github.event_name == 'push' }}")).length, 1, "an expression for commit can't be read, so it fails");
  assert.equal(problems(disk('"false"')).length, 0);
  assert.equal(problems(disk("false")).length, 0);
  assert.equal(problems(workflow(PR, `      - run: sccache --start-server
        env:
          TOKEN: \${{ secrets.SCCACHE_BUCKET_KEY }}`)).length, 1);
  assert.equal(problems(workflow(PR, "      - run: true", { jobEnv: "      TOKEN: ${{ secrets.ARDIA_CACHE_TOKEN }}" })).length, 1);
  assert.equal(problems(workflow(PR, "      - run: true", { env: "  TOKEN: ${{ secrets.ARDIA_CACHE_TOKEN }}" })).length, 1);
});

test("events other than pull_request work in the base branch's scope, so they use no cache and check out no pull request code", () => {
  for (const on of ["  pull_request_target:", "  workflow_run:\n    workflows: [CI]", "  issue_comment:"]) {
    assert.equal(problems(workflow(on, `      - uses: actions/cache@abc
        with:
          key: k`)).length, 1, `${on.trim()} restores and saves nothing`);
  }
  assert.equal(problems(workflow("  pull_request_target:", `      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.pull_request.head.sha }}`)).length, 1);
  assert.equal(problems(workflow("  workflow_run:\n    workflows: [CI]", `      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.workflow_run.head_sha }}`)).length, 1);
  assert.equal(problems(workflow("  pull_request_target:", `      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.repository.default_branch }}`)).length, 0);
  assert.equal(problems(workflow("  pull_request_target:\n  pull_request:", save("${{ github.event_name != 'pull_request' }}"))).length, 2, "!= 'pull_request' lets pull_request_target in");
});

test("a reusable workflow is checked with every untrusted event that reaches the job calling it, however deep", () => {
  const called = `name: Called
on:
  workflow_call:
jobs:
  build:
    runs-on: x
    steps:
      - uses: actions/cache@abc
        with:
          key: k
`;
  const caller = (on, name) => `name: Caller
on:
${on}
jobs:
  call:
    uses: ./.github/workflows/${name}
`;
  assert.deepEqual(checkTexts({ workflows: { "called.yml": called, "w.yml": caller("  pull_request:", "called.yml") } }), [], "pull_request runs may use actions/cache");
  assert.equal(checkTexts({ workflows: { "called.yml": called, "middle.yml": caller("  workflow_call:", "called.yml"), "w.yml": caller("  pull_request_target:", "middle.yml") } }).length, 1, "pull_request_target two calls away still reaches the cache");
  assert.equal(checkTexts({ workflows: { "called.yml": called, "w.yml": caller("  workflow_run:\n    workflows: [CI]", "called.yml") } }).length, 1);
  assert.deepEqual(checkTexts({ workflows: { "called.yml": called, "w.yml": caller("  push:", "called.yml") } }), []);
});

test("quoted keys, comments and anchors read as Actions reads them", () => {
  const quoted = `"name": T
"on":
  "pull_request":
jobs:
  "build":
    "runs-on": x
    "steps":
      - "uses": "actions/cache/save@abc" # a comment
        "with":
          "key": "k"
`;
  assert.equal(problems(quoted).length, 1);
  assert.equal(problems(`name: T
on: [push, pull_request]
jobs:
  build:
    runs-on: x
    steps:
      - &saving
        uses: actions/cache/save@abc
        with: { key: k }
  again:
    runs-on: x
    steps:
      - *saving
`).length, 2, "an inline trigger list, an inline with: and an aliased step are read");
  assert.equal(problems(`name: T
on:
  pull_request:
jobs:
  build:
    runs-on: x
    steps:
      - <<: { uses: actions/cache/save@abc }
        with:
          key: k
`).length, 1, "a merge key is resolved");
  assert.ok(problems("name: T\non: [pull_request\n").some((p) => /doesn't parse/.test(p)), "YAML that doesn't parse fails the check");
});

test("Release runs only from workflow_dispatch or workflow_call", () => {
  const release = (on) => checkTexts({ workflows: { "release.yml": workflow(on, "      - run: true") } });
  assert.equal(release("  workflow_dispatch:").length, 0);
  assert.equal(release("  workflow_dispatch:\n  pull_request:").length, 1);
});

test("setup actions with their cache on are cache steps", () => {
  const setup = (on, uses, inputs = "") => problems(workflow(on, `      - uses: ${uses}${inputs ? `\n        with:\n${inputs}` : ""}`));
  const target = "  pull_request_target:";
  assert.equal(setup(target, "actions/setup-node@abc", "          cache: pnpm").length, 1);
  assert.equal(setup(target, "actions/setup-node@abc").length, 1, "setup-node caches its package manager unless told not to");
  assert.equal(setup(target, "actions/setup-node@abc", "          package-manager-cache: false").length, 0);
  assert.equal(setup(target, "actions/setup-python@abc", "          cache: pip").length, 1);
  assert.equal(setup(target, "actions/setup-go@abc").length, 1, "setup-go caches unless told not to");
  assert.equal(setup(target, "actions/setup-go@abc", "          cache: false").length, 0);
  assert.equal(setup(target, "Swatinem/rust-cache@abc").length, 1);
  assert.equal(setup("  pull_request:", "actions/setup-node@abc", "          cache: pnpm").length, 0, "a pull request run's own cache stays under its ref");
});

test("local actions resolve at any depth, and one that can't be checked fails", () => {
  const caching = `name: A
runs:
  using: composite
  steps:
    - uses: actions/cache@abc
      with:
        key: k
`;
  const wrapper = (path) => `name: W
runs:
  using: composite
  steps:
    - uses: ${path}
`;
  const caller = (on, path) => workflow(on, `      - uses: ${path}`);
  const target = "  pull_request_target:";
  assert.equal(checkTexts({ workflows: { "w.yml": caller(target, "./tools/outer") }, actions: { "tools/outer": wrapper("./tools/inner/deep/"), "tools/inner/deep": caching } }).length, 1, "a cache two local actions down is reached");
  assert.equal(checkTexts({ workflows: { "w.yml": caller(target, "./tools/outer") }, actions: { "tools/outer": wrapper("./tools/../tools/inner/deep"), "tools/inner/deep": caching } }).length, 1, "a path through .. resolves");
  assert.ok(checkTexts({ workflows: { "w.yml": caller("  pull_request:", "./tools/missing") } }).some((p) => /can't be found/.test(p)));
  assert.ok(checkTexts({ workflows: { "w.yml": caller("  pull_request:", "./tools/node") }, actions: { "tools/node": "name: N\nruns:\n  using: node20\n  main: index.js\n" } }).some((p) => /isn't composite/.test(p)));
  assert.deepEqual(checkTexts({ workflows: { "w.yml": caller("  push:", "./tools/missing") } }), [], "only an action untrusted runs reach must be found");
  const callJob = (target) => `name: C
on:
  pull_request:
jobs:
  call:
    uses: ${target}
`;
  assert.ok(checkTexts({ workflows: { "w.yml": callJob("./.github/workflows/gone.yml") } }).some((p) => /can't be found/.test(p)));
  assert.ok(checkTexts({ workflows: { "w.yml": callJob("someone/else/.github/workflows/x.yml@v1") } }).some((p) => /can't be found/.test(p)), "a remote reusable workflow can't be read here");
});
