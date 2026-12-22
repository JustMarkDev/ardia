import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { chmodSync, existsSync, globSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, posix, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { CHECK_CLIENT_SOURCE } from "../verify-packaged-features.mjs";
import { citations, DOC } from "./parity-tests.mjs";
import { LOCK, parseLock } from "./promises.mjs";
import { globToRegExp, readRootTestGlobs } from "./select-root-tests.mjs";
import { SUITES } from "./linux-fixture-scope.mjs";
import { changeFilters, embeddedInputs, globPattern, matched, REPO, tracked, triggerPaths, workflow } from "./workflow-embeds.mjs";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const repoFile = (path) => readFileSync(join(REPO, path), "utf8").replace(/\r\n/g, "\n");

test("nightly publications wait behind pending stable updates to the shared Arch repository", () => {
  const { publish } = YAML.parse(workflow("arch.yml")).jobs;
  assert.deepEqual(publish.concurrency, { group: "arch-repo", queue: "max" });
});

test("GPUI release smoke records failed extraction and returns its failure status", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "gpui-ux-setup-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const step = workflow("release.yml").match(/- name: GPUI UI, navigation and idle invariants\n +run: \|\n((?:          [^\n]*\n)+)/)?.[1];
  assert.ok(step, "the release workflow has a GPUI UX step");
  const setup = [
    'mktemp() { command mktemp -d "$RUNNER_TEMP/fixture.XXXXXX"; }',
    'ditto() { printf "%s\\n" "fixture extraction failed" >&2; return 42; }',
    'node() { printf "%s\\n" "unexpected harness invocation"; }',
  ].join("\n");
  const run = spawnSync("bash", ["-c", `${setup}\n${step}`], {
    encoding: "utf8", env: { ...process.env, RUNNER_TEMP: dir, VERSION: "test" },
  });
  assert.equal(run.error, undefined);
  assert.equal(run.status, 42, run.stdout + run.stderr);
  assert.equal(readFileSync(join(dir, "gpui-ux.log"), "utf8"), "fixture extraction failed\n");
  assert.deepEqual(readdirSync(dir), ["gpui-ux.log"]);
});

test("pattern artifact downloads merge into one directory whatever number of artifacts match", () => {
  const unmerged = [];
  for (const name of readdirSync(join(REPO, ".github/workflows")).filter((file) => /\.ya?ml$/.test(file))) {
    const jobs = YAML.parse(workflow(name))?.jobs ?? {};
    for (const [job, spec] of Object.entries(jobs)) {
      for (const step of spec.steps ?? []) {
        const downloads = String(step.uses ?? "").startsWith("actions/download-artifact@");
        if (downloads && step.with?.pattern !== undefined && step.with?.["merge-multiple"] !== true) {
          unmerged.push(`${name} ${job} ${step.with.pattern}`);
        }
      }
    }
  }
  assert.deepEqual(unmerged, []);
});

const covers = (outer, inner) => outer === inner || (outer.endsWith("/**") && inner.startsWith(outer.slice(0, -2)));

function assertTriggersMatchFilters(triggers, filters, own) {
  const globs = Object.values(filters).flat();
  for (const glob of globs) {
    assert.ok(triggers.some((trigger) => covers(trigger, glob)), `a change to ${glob} starts the workflow`);
  }
  for (const trigger of triggers.filter((trigger) => trigger !== own)) {
    assert.ok(globs.some((glob) => covers(trigger, glob)), `${trigger} starts the workflow for a job that reads it`);
  }
  assert.equal(new Set(triggers).size, triggers.length, "no trigger path is listed twice");
}

function filesUnder(dir, pick) {
  if (!existsSync(join(REPO, dir))) return [];
  return readdirSync(join(REPO, dir), { withFileTypes: true }).flatMap((entry) => {
    const path = posix.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "node_modules" || entry.name === "__pycache__" ? [] : filesUnder(path, pick);
    return pick(entry.name) ? [path] : [];
  });
}

const REPO_PATH = /['"`](?:\.\.\/)*((?:apps|packages|engine|docs|infra|\.claude)\/[A-Za-z0-9_.@/-]+)['"`]/g;

function repoPathsNamedIn(files, root = REPO) {
  const named = new Set();
  for (const file of files) {
    for (const [, path] of readFileSync(join(root, file), "utf8").matchAll(REPO_PATH)) {
      const clean = path.replace(/\/+$/, "");
      if (clean.split("/").includes("node_modules")) continue;
      if (existsSync(join(root, clean))) named.add(statSync(join(root, clean)).isDirectory() ? `${clean}/` : clean);
    }
  }
  return [...named].sort();
}

function assertRepoJobStartsOnNamedPaths(repo, files, root = REPO) {
  for (const path of repoPathsNamedIn(files, root)) {
    const probe = path.endsWith("/") ? `${path}any` : path;
    assert.ok(matched(repo, probe), `a change to ${path}, which a root test names, runs the repository job`);
  }
}

test("Checks starts on the paths its jobs read, the same on pull requests and on main", () => {
  const text = workflow("checks.yml");
  const filters = changeFilters(text);
  assert.deepEqual(Object.keys(filters).sort(), ["code", "docs", "pin", "repo", "translate", "vault"]);
  assertTriggersMatchFilters(triggerPaths(text, "pull_request"), filters, ".github/workflows/checks.yml");
  assert.match(text, /^  push:\n    branches: \[main\]\n    paths: \*inputs$/m);
});

test("every Checks job runs when its filter matches, when the filter can't tell and when the changes job fails", () => {
  const text = workflow("checks.yml");
  for (const name of ["code", "docs", "repo", "pin", "vault", "translate"]) {
    const fallback = `      ${name}: \${{ steps.filter.outcome != 'success' || steps.filter.outputs.${name} == 'true' }}`;
    assert.ok(text.includes(fallback), `${name} falls back to running`);
  }
  const jobs = text.split(/\n  (?=[a-z0-9-]+:\n)/).slice(1);
  const letThrough = "\\(needs\\.gate\\.result == 'skipped' \\|\\| \\(needs\\.gate\\.result == 'success' && needs\\.gate\\.outputs\\.run == 'true'\\)\\)";
  const changes = jobs.find((job) => job.startsWith("changes:\n"));
  assert.match(changes, new RegExp(`\\n    needs: gate\\n    if: \\$\\{\\{ !cancelled\\(\\) && ${letThrough} \\}\\}\\n`), "the changes job waits for the fork vouch gate");
  const downstream = jobs.filter((job) => /\n    needs: \[gate, changes\]\n/.test(job));
  assert.equal(downstream.length, 4, "four jobs wait on the vouch gate and the changes job");
  for (const job of downstream) {
    const name = job.match(/^[a-z0-9-]+/)[0];
    assert.match(
      job,
      new RegExp(`\\n    if: \\$\\{\\{ !cancelled\\(\\) && ${letThrough} && \\(needs\\.changes\\.result != 'success' \\|\\| needs\\.changes\\.outputs\\.(code|repo|vault|translate) == 'true'\\) \\}\\}\\n`),
      `${name} runs when the changes job failed or timed out, but never past a vouch gate that held it back`,
    );
    assert.match(
      job,
      /\n    concurrency:\n      group: checks-(?:code|vault|translate|repo-\$\{\{ matrix\.shard \}\})-\$\{\{ github\.ref \}\}\n      cancel-in-progress: true\n/,
      `${name} cancels only superseded runs of the same job on main`,
    );
  }
  assert.match(text, /\nconcurrency:\n  group: checks-\$\{\{ github\.event_name == 'pull_request' && github\.ref \|\| github\.run_id \}\}\n  cancel-in-progress: true\n/);
  assert.match(text, /- id: filter\n        if: github\.event_name != 'pull_request' \|\| github\.event\.pull_request\.changed_files < 3000\n        continue-on-error: true\n/);
});

test("Linux engine fixtures start on every repository file its fixture suites read", () => {
  const suites = [...SUITES, "scripts/linux"];
  const files = suites.flatMap((dir) => filesUnder(dir, (name) => /\.(?:py|mjs|sh)$/.test(name)));
  const triggers = triggerPaths(workflow("linux-engine-fixtures.yml"), "pull_request");
  const named = repoPathsNamedIn(files);
  assert.ok(named.length > 20, "the suites still name the files they read");
  for (const path of named) {
    const probe = path.endsWith("/") ? `${path}any` : path;
    assert.ok(matched(triggers, probe), `a change to ${path} starts linux-engine-fixtures.yml`);
  }
  assert.match(workflow("linux-engine-fixtures.yml"), /^  push:\n    branches: \[main\]\n    paths: \*linux$/m);
});

test("Linux engine fixtures start on every crate source a fixture module reads, named literally so a crate-only change can be scoped", () => {
  const suites = ["engine/ardiacore-linux/tests", "engine/patches/build/tests", "engine/chromium/src/chrome/browser/ardia/tests", "engine/ardiacore-desktop/tests"];
  const triggers = triggerPaths(workflow("linux-engine-fixtures.yml"), "pull_request");
  const named = new Set();
  for (const file of suites.flatMap((dir) => filesUnder(dir, () => true))) {
    for (const [path] of readFileSync(join(REPO, file), "latin1").matchAll(/(?<![\w/-])crates\/[A-Za-z0-9_.@/-]*[A-Za-z0-9_]/g)) named.add(path);
  }
  assert.ok(named.size > 20, "the fixture modules still read crate sources");
  for (const path of named) {
    assert.ok(existsSync(join(REPO, path)), `${path}, which a fixture module names, exists, so the scope reads every crate dependency literally`);
    const probe = statSync(join(REPO, path)).isDirectory() ? `${path}/any.rs` : path;
    assert.ok(matched(triggers, probe), `a change to ${path} starts linux-engine-fixtures.yml`);
  }
  for (const path of ["crates/ardia-ui/src/sidebar/mod.rs", "crates/ardia-app/src/download.rs", "apps/phone/src/lib/probe.ts", "scripts/agent/land"]) {
    assert.ok(!matched(triggers, path), `${path} is read by no fixture, so it leaves linux-engine-fixtures.yml alone`);
  }
});

test("Linux engine fixtures scope a pull request's run to the modules it reaches and run everything on main, by hand and with full-ci", (t) => {
  const text = workflow("linux-engine-fixtures.yml");
  const scopeJob = text.match(/^  scope:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(scopeJob, "the workflow has its scope job");
  assert.match(scopeJob, /^          persist-credentials: false\n          fetch-depth: 2$/m, "the merge commit's first parent is there to diff against");
  assert.match(scopeJob, /^    permissions:\n      contents: read\n      pull-requests: read$/m, "a re-run can read the pull request's labels as they are now");
  const jobs = YAML.parse(text).jobs;
  assert.equal(jobs.checks["runs-on"], "ubuntu-24.04");
  const checkout = jobs.scope.steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  const paths = checkout.with["sparse-checkout"].trim().split("\n");
  for (const path of [".github/workflows", "scripts/ci", ...SUITES]) assert.ok(paths.includes(path), path);
  const matrix = jobs.scope.steps.find((step) => step.id === "shards");
  const dir = mkdtempSync(join(tmpdir(), "linux-matrix-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const [only, expected] of [["test_cast.py", [1]], ["", [1, 2, 3, 4, 5]]]) {
    const output = join(dir, `shards-${expected.length}`);
    const run = spawnSync("bash", ["-c", matrix.run], { encoding: "utf8", env: { ...process.env, ONLY: only, GITHUB_OUTPUT: output } });
    assert.equal(run.status, 0, run.stderr);
    assert.equal(readFileSync(output, "utf8").trim(), `shards=${JSON.stringify(expected)}`);
  }
  const step = scopeJob.match(/^      - id: scope\n((?: {8}[^\n]*\n)+)/m)?.[1];
  assert.ok(step, "the scope job has a scope step");
  assert.match(step, /^        if: github\.event_name == 'pull_request'\n        continue-on-error: true\n/m);
  const script = step.match(/^        run: \|\n((?: {10}[^\n]*\n)+)/m)?.[1].replace(/^ {10}/gm, "");
  assert.ok(script, "the scope step runs a script");
  const scope = (env) => {
    const dir = mkdtempSync(join(tmpdir(), "fixture-scope-"));
    try {
      const output = join(dir, "output");
      writeFileSync(output, "");
      const stubs = [
        'gh() { printf "%s\\n" "gh $*" >>"$CALLS"; printf "%s\\n" "$LIVE_LABELS"; }',
        'node() { printf "%s\\n" "node $*" >>"$CALLS"; echo "only=engine/ardiacore-linux/tests/test_cast.py" >>"$GITHUB_OUTPUT"; }',
      ].join("\n");
      const calls = join(dir, "calls");
      writeFileSync(calls, "");
      const run = spawnSync("bash", ["-c", `${stubs}\n${script}`], { encoding: "utf8", env: { ...process.env, GITHUB_OUTPUT: output, CALLS: calls, GITHUB_REPOSITORY: "o/r", PR: "7", ...env } });
      assert.equal(run.status, 0, run.stdout + run.stderr);
      return { only: readFileSync(output, "utf8").trim(), calls: readFileSync(calls, "utf8").trim().split("\n").filter(Boolean) };
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  };
  const scoped = scope({ GITHUB_RUN_ATTEMPT: "1", LABELS: '["bug"]', LIVE_LABELS: '["full-ci"]' });
  assert.deepEqual(scoped, { only: "only=engine/ardiacore-linux/tests/test_cast.py", calls: ["node scripts/ci/linux-fixture-scope.mjs --base HEAD^1"] }, "a first attempt reads the event's labels without an API call");
  assert.deepEqual(scope({ GITHUB_RUN_ATTEMPT: "1", LABELS: '["full-ci"]', LIVE_LABELS: "[]" }), { only: "", calls: [] }, "full-ci in the event runs everything");
  assert.deepEqual(scope({ GITHUB_RUN_ATTEMPT: "2", LABELS: '["bug"]', LIVE_LABELS: '["bug","full-ci"]' }), { only: "", calls: ["gh api repos/o/r/pulls/7 --jq [.labels[].name]"] }, "full-ci added before a re-run runs everything");
  assert.equal(scope({ GITHUB_RUN_ATTEMPT: "2", LABELS: '["full-ci"]', LIVE_LABELS: '["bug"]' }).only, "only=engine/ardiacore-linux/tests/test_cast.py", "full-ci taken off before a re-run scopes again");
  const job = text.match(/^  checks:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(job, "the workflow has its checks job");
  assert.match(job, /^    name: Linux engine fixtures$/m, "the check keeps its name");
  assert.match(job, /^        shard: \$\{\{ fromJSON\(needs\.scope\.outputs\.shards\) \}\}$/m, "the checks job shards full runs across parallel runners");
  assert.match(job, /scripts\/engine\/linux-fixtures\.sh --logs "\$RUNNER_TEMP\/checks" --only "\$ONLY"/, "scoped runs pass --only");
  assert.match(job, /scripts\/engine\/linux-fixtures\.sh --logs "\$RUNNER_TEMP\/checks" --shard "\$SHARD\/\$SHARDS"/, "full runs shard every fixture across the matrix");
  const triggers = triggerPaths(text, "pull_request");
  for (const path of ["scripts/ci/linux-fixture-scope.mjs", "scripts/engine/linux-fixtures.sh", ".github/workflows/linux-engine-fixtures.yml", "packages/ardiacore/prebuilt-engines-linux.tsv", "packages/ardiacore/prebuilt-engines-linux-arm64.tsv", "engine/chromium/src/chrome/browser/ardia/probe.cc", "engine/ardiacore-linux/src/probe.cc", "engine/patches/series", "scripts/linux/package.py"]) {
    assert.ok(matched(triggers, path), `${path} starts linux-engine-fixtures.yml`);
  }
});

test("desktop packaging plans even for foreign OS sources so skipped builds can report success", () => {
  for (const name of ["linux.yml", "windows.yml"]) {
    const text = workflow(name);
    const triggers = triggerPaths(text, "pull_request");
    for (const path of ["crates/ardia-engine/src/macos/probe.mm", "crates/ardia-app/swift/translate/Probe.swift", "crates/ardia-app/src/probe_macos.rs", "crates/ardia-app/tests/macos_integration/probe.rs", "crates/ardia-app/tests/macos_harnesses/probe.rs", "third_party/gpui/gpui_macos/src/probe.rs", "crates/ardia-app/src/probe.rs", "third_party/gpui/gpui_linux/src/probe.rs", "third_party/gpui/gpui_windows/src/probe.rs", "scripts/ci/gpui-plan.py"]) {
      assert.ok(matched(triggers, path), path);
    }
    assert.match(text, /sparse-checkout: \|\n +version.env\n +scripts\/ci\/gpui-plan.py/);
    const depth = YAML.parse(text).jobs.identity.steps.find((step) => step.id === "depth").with.script;
    assert.ok(depth.includes('["rev-parse", "--verify", "HEAD^2"]'));
    if (name === "linux.yml") {
      assert.ok(depth.includes("head !== context.payload.pull_request.head.sha"));
      assert.ok(depth.includes('"--package", "linux", "--base", "HEAD^1"'));
      assert.doesNotMatch(depth, /process\.env\.BASE/);
    } else {
      const pr = depth.split('} else if (context.eventName === "push")')[0];
      assert.ok(pr.includes('if (head === context.payload.pull_request.head.sha) base = "HEAD^1"'));
      assert.ok(pr.includes('let base = process.env.BASE'));
      assert.ok(pr.includes('"--package", "windows", "--base", base'));
    }
  }
});

const desktopWorkflows = ["gpui.yml", "linux.yml", "windows.yml", "release.yml", "checks.yml", "rust.yml", "linux-engine-fixtures.yml", "windows-engine-inputs.yml"];

test("desktop workflows explicitly filter blobs for every sparse checkout", () => {
  for (const name of desktopWorkflows) {
    const { jobs } = YAML.parse(workflow(name));
    for (const [id, job] of Object.entries(jobs)) {
      for (const step of job.steps ?? []) {
        if (!step.uses?.startsWith("actions/checkout@") || !step.with?.["sparse-checkout"]) continue;
        assert.equal(step.with.filter, "blob:none", `${name} ${id}`);
      }
    }
  }
});

test("GPUI planner, Windows lint, macOS and Linux build jobs share their checkout", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  const sources = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with["sparse-checkout"];
  const paths = jobs.macos.steps.find((step) => step.env?.GPUI_SOURCES).env.GPUI_SOURCES;
  assert.ok(paths);
  assert.equal(sources("planner-tests"), paths);
  for (const id of ["macos", "macos-lint", "bundle"]) {
    const { steps } = jobs[id];
    const start = steps.findIndex((step) => step.env?.GPUI_SOURCES);
    const setup = steps.findIndex((step) => step.id === "env");
    assert.equal(sources(id), sources("macos"), id);
    assert.doesNotMatch(sources(id), /crates|third_party/);
    assert.deepEqual(steps[start], jobs.macos.steps.find((step) => step.env?.GPUI_SOURCES), id);
    assert.ok(start >= 0 && start < setup, id);
    assert.equal(steps[setup].with.restore_times, "false", id);
    assert.deepEqual(steps[setup + 1], jobs.macos.steps.find((step) => step.name === "Finish macOS checkout and restore source timestamps"), id);
    assert.equal(steps[setup + 2].name, "Check cached Metal shaders", id);
  }
  for (const id of ["lint", "linux", "windows-lint"]) {
    assert.equal(jobs[id].steps.find((step) => step.env?.GPUI_SOURCES).env.GPUI_SOURCES, paths, id);
    assert.equal(sources(id), sources("linux"), id);
  }
  for (const path of ["tools/lint-rules", "scripts", "crates", "third_party"]) assert.ok(paths.split("\n").includes(path));
  const [first, retry] = jobs.lint.steps.filter((step) => step.uses?.startsWith("actions/checkout@"));
  assert.equal(first.with["fetch-depth"], 2);
  assert.equal(first["continue-on-error"], true);
  assert.equal(retry.if, "steps.checkout.outcome == 'failure'");
  assert.equal(retry["continue-on-error"], undefined);
  assert.deepEqual(first.with, retry.with);
  for (const step of [first, retry]) assert.equal(step["timeout-minutes"], 6);
  assert.ok(jobs.lint.steps.some((step) => step.env?.ARDIA_DESIGN_BASE === "HEAD^1"));
  const check = jobs["windows-lint"].steps.find((step) => step.name === "Check workspace");
  const result = spawnSync("bash", ["--norc", "-ec", 'cargo() { echo "$*"; }\n' + check.run], { env: { GPUI_CRATES: "ardia-app" }, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  for (const name of ["ardia-mobile", "ardia-mobile-store", "ardia-uniffi-bindgen"]) {
    assert.ok(result.stdout.trim().split("--exclude ").slice(1).map((arg) => arg.trim()).includes(name));
  }
});

test("gpui.yml combines the draft policy and independent macOS scopes", () => {
  const text = workflow("gpui.yml");
  assert.match(text, /^  pull_request:\n    types: \[opened, synchronize, reopened, ready_for_review\]$/m);
  for (const [name, runner, output] of [["GPUI macOS \\(native\\)", "blacksmith-6vcpu-macos-27", "run_macos"], ["GPUI macOS bundle", "blacksmith-6vcpu-macos-27", "run_macos_bundle"], ["GPUI lint \\(macOS\\)", "macos-26", "run_macos_lint"]]) {
    assert.match(text, new RegExp('name: ' + name + '\\n    needs: plan\\n    if: [^\\n]*outputs\\.' + output + " == 'true' [^\\n]*\\n    runs-on: " + runner));
    assert.ok(text.includes(output + ": $" + "{{ steps.draft.outputs.macos == 'true' && steps.scope.outputs." + output + " == 'true' }}"));
  }
  assert.match(text, /case "\$labels" in \*'"full-ci"'\* \| \*'"land"'\*\) ;; \*\) macos=false ;; esac/);
});

test("macOS film tools promote a working prior week without bundling the launchers as binaries", (t) => {
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs.macos;
  const restore = steps.find((step) => step.id === "brew-cache");
  const bundle = steps.find((step) => step.id === "film-bundle");
  const save = steps.find((step) => step.with?.path === restore.with.path && step.uses.includes("cache/save"));
  assert.equal(restore.with["restore-keys"], "homebrew-ffmpeg-v3-macos-arm64-");
  assert.equal(restore.with.key, restore.with["restore-keys"] + "${{ steps.brew-meta.outputs.week }}");
  assert.match(bundle.if, /steps\.brew-cache\.outputs\.cache-hit != 'true'/);
  assert.match(save.if, /github\.event_name == 'push' && github\.ref == 'refs\/heads\/main' && steps\.film-bundle\.outcome == 'success'/);
  assert.equal(save.with.key, "${{ steps.brew-cache.outputs.cache-primary-key }}");
  const dir = mkdtempSync(join(tmpdir(), "film-cache-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  const cache = join(dir, ".cache/gpui-film-tools");
  mkdirSync(bin);
  mkdirSync(cache, { recursive: true });
  for (const tool of ["ffmpeg", "ffprobe"]) {
    writeFileSync(join(cache, tool), "#!/bin/bash\nexit 0\n", { mode: 0o755 });
  }
  const install = steps.find((step) => step.name === "Start film tools install").run;
  const worker = install.split("<<'EOF'\n")[1].split("\nEOF")[0];
  const run = (script) => spawnSync("bash", ["--norc", "-ec", script.replaceAll("/opt/homebrew/bin", bin), "test", "log", "status"], {
    cwd: dir, encoding: "utf8", env: { ...process.env, HOME: dir },
  });
  assert.equal(run("brew() { exit 42; }\n" + worker).status, 0);
  for (const tool of ["ffmpeg", "ffprobe"]) assert.equal(realpathSync(join(bin, tool)), realpathSync(join(cache, tool)));
  assert.equal(run(bundle.run).status, 0);
  rmSync(join(bin, "ffprobe"));
  rmSync(join(cache, "ffprobe"));
  const fallback = run('brew() { echo "$*"; }\n' + worker);
  assert.equal(fallback.status, 0, fallback.stderr);
  assert.equal(readFileSync(join(dir, "log"), "utf8").trim(), "install --overwrite ffmpeg");
});

test("macOS Clippy runs only in the scoped lint job with Metal and a separate pruned cache", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  const { plan, macos, "macos-lint": lint, coverage } = jobs;
  for (const [id, job] of Object.entries(jobs)) {
    for (const step of job.steps ?? []) {
      if (step.uses === "./.github/actions/rust-env") {
        assert.equal(step.with.cache_window_hours, id === "macos-lint" ? "2" : undefined, id);
      }
    }
  }
  const macEnv = macos.steps.findIndex((step) => step.id === "env");
  const macMetal = macos.steps.findIndex((step) => step.name === "Check cached Metal shaders");
  const macBrewMeta = macos.steps.findIndex((step) => step.id === "brew-meta");
  const macBrewCache = macos.steps.findIndex((step) => step.id === "brew-cache");
  const macFilmInstall = macos.steps.findIndex((step) => step.name === "Start film tools install");
  const macTests = macos.steps.findIndex((step) => step.name === "Native tests");
  assert.ok(macEnv < macMetal && macMetal < macBrewMeta && macBrewMeta < macBrewCache && macBrewCache < macFilmInstall && macFilmInstall < macTests);
  assert.equal(macos.steps[macBrewCache]["continue-on-error"], true);
  assert.equal(macos.steps[macBrewCache]["timeout-minutes"], 1);
  assert.equal(macos.steps[macTests].env.UNIFY_CRATES, "${{ needs.plan.outputs.full != 'true' && (steps.env.outputs.main_lock_hit == 'true' || (needs.plan.outputs.macos_all_tests != 'true' && contains(format(',{0},', env.GPUI_CRATES), ',ardia-app,'))) && needs.plan.outputs.macos_unify_crates_csv || '' }}");
  const macFilmBundle = macos.steps.find((step) => step.id === "film-bundle");
  assert.match(macFilmBundle.if, /steps\.brew-cache\.outcome == 'success'/);
  assert.equal(plan.outputs.macos_lint_crates_csv, "${{ steps.scope.outputs.macos_lint_crates_csv }}");
  assert.match(lint.env.GPUI_CRATES, /needs\.plan\.outputs\.macos_lint_crates_csv/);
  assert.equal(coverage.steps[0].env.NEED_MACOS_LINT, "${{ needs.plan.outputs.run_macos_lint }}");
  assert.equal(coverage.steps[0].env.MACOS_LINT_RESULT, "${{ needs.macos-lint.result }}");
  assert.doesNotMatch(JSON.stringify(macos.steps), /--macos-clippy|components.*clippy/);
  const { steps } = lint;
  const rust = steps.find((step) => step.id === "env");
  assert.equal(rust.with.components, "clippy");
  assert.equal(rust.with.metal, "if-needed");
  assert.equal(rust.with.nextest, undefined);
  const clippy = steps.findIndex((step) => step.run?.includes('scripts/gpui-checks.sh --crates "$GPUI_CRATES" clippy'));
  assert.match(steps[clippy].run, /MACOSX_DEPLOYMENT_TARGET=.*app_version_setting ARDIA_MIN_MACOS/);
  const prune = steps.findIndex((step) => step.run?.includes("gpui-tests.py prune-lint"));
  const save = steps.findIndex((step) => step.uses === "./.github/actions/rust-cache-save");
  assert.ok(clippy < prune && prune < save);
  assert.equal(steps[prune].if, "steps.env.outputs.save == 'true'");
  assert.equal(steps[save].with.crates, "${{ env.GPUI_CRATES }}");
});

test("macOS Clippy enables incremental queries for app and UI without changing lint targets", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "clippy-args-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "cargo"), '#!/bin/bash\necho "$*"\n', { mode: 0o755 });
  for (const enabled of ["0", "1"]) {
    const result = spawnSync("bash", ["--norc", join(REPO, "scripts/gpui-checks.sh"), "--crates", "ardia-app,ardia-test-features", "clippy"], {
      encoding: "utf8",
      env: { CI: "1", GIT_DIR: join(dir, "git"), PATH: dir + ":" + process.env.PATH, GPUI_MACOS_CLIPPY_INCREMENTAL: enabled },
    });
    assert.equal(result.status, 0, result.stderr);
    const flags = enabled === "1" ? " --config profile.dev.package.ardia-app.incremental=true --config profile.dev.package.ardia-ui.incremental=true" : "";
    assert.ok(result.stdout.includes("clippy --locked --no-deps -p ardia-app -p ardia-test-features --all-targets" + flags + " -- -D warnings"), result.stdout);
  }
});

test("GPUI Clippy keeps full main coverage and unifies only warm PR scopes", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  for (const [id, scoped, main] of [
    ["macos-lint", "macos_lint_crates_csv", "main_macos_lint_crates_csv"],
    ["lint", "crates_csv", "main_lint_crates_csv"],
    ["windows-lint", "windows_lint_crates_csv", "main_lint_crates_csv"],
  ]) {
    const { env, steps } = jobs[id];
    const setup = steps.find((step) => step.id === "env");
    const clippy = steps.find((step) => step.run?.includes(" clippy --locked") || step.run?.includes('--crates "$GPUI_CRATES" clippy'));
    assert.ok(steps.indexOf(clippy) > steps.indexOf(setup), id);
    assert.equal(jobs.plan.outputs[main], "${{ steps.scope.outputs." + main + " }}");
    assert.equal(env.GPUI_CRATES, "${{ (needs.plan.outputs.full == 'true' || (github.event_name == 'push' && github.ref == 'refs/heads/main')) && needs.plan.outputs." + main + " || needs.plan.outputs." + scoped + " }}");
    const warm = "warm_" + (id === "lint" ? "linux" : id.split("-")[0]) + "_lint_crates_csv";
    assert.equal(jobs.plan.outputs[warm], "${{ steps.scope.outputs." + warm + " }}");
    assert.equal(env.WARM_LINT_CRATES, "${{ needs.plan.outputs." + warm + " }}");
    if (id === "macos-lint") {
      assert.equal(clippy.env.GPUI_CRATES, "${{ github.event_name == 'pull_request' && needs.plan.outputs.full != 'true' && steps.env.outputs.matched_key != '' && env.WARM_LINT_CRATES || env.GPUI_CRATES }}");
      assert.equal(env.CARGO_INCREMENTAL, undefined);
      assert.equal(env.CARGO_PROFILE_DEV_INCREMENTAL, "false");
      assert.equal(clippy.env.GPUI_MACOS_CLIPPY_INCREMENTAL, "1");
      assert.match(clippy.run, /rm -rf target\/debug\/incremental && mkdir -p target\/debug && mv target\/clippy-incremental target\/debug\/incremental[\s\S]*scripts\/gpui-checks\.sh/);
      continue;
    }
    assert.equal(clippy.env.GPUI_CRATES, "${{ github.event_name == 'pull_request' && needs.plan.outputs.full != 'true' && steps.env.outputs.main_lock_hit == 'true' && env.WARM_LINT_CRATES || env.GPUI_CRATES }}");
    const record = steps.find((step) => step.run?.includes("gpui-lock-hash"));
    assert.equal(setup.with.restore_cargo_cache, "false");
    assert.equal(record.env.LOCK, "${{ steps.env.outputs.lock }}");
    assert.match(record.if, /^github.event_name == 'push' && github.ref == 'refs\/heads\/main'/);
    assert.ok(steps.indexOf(record) > steps.indexOf(clippy));
    assert.equal(record.run, jobs.linux.steps.find((step) => step.run?.includes("gpui-lock-hash")).run);
  }
});

test("GPUI bundles can reuse native main artifacts and still save their own PR cache", (t) => {
  const { macos, bundle } = YAML.parse(workflow("gpui.yml")).jobs;
  const inputs = (job) => job.steps.find((step) => step.id === "env").with;
  assert.equal(inputs(macos).nextest, undefined);
  assert.equal(inputs(bundle).fallback_cache_prefix, inputs(macos).cache_prefix);
  assert.equal(inputs(bundle).lock_hash, inputs(macos).lock_hash);
  assert.equal(inputs(bundle).metal, "if-needed");
  const check = bundle.steps.find((step) => step.name === "Check cached Metal shaders");
  assert.deepEqual(check, macos.steps.find((step) => step.name === check.name));
  assert.doesNotMatch(check.run, /MAIN_LOCK_HIT/);
  assert.equal(check.env.XCODE, "${{ steps.env.outputs.xcode_build }}");
  assert.equal(check.env.METAL_STAMP, "${{ steps.env.outputs.metal_stamp }}");
  const save = bundle.steps.find((step) => step.uses === "./.github/actions/rust-cache-save");
  assert.equal(save.with.save, "${{ steps.env.outputs.save }}");
  assert.equal(save.with.metal_stamp, check.env.METAL_STAMP);
  assert.equal(save.with.xcode_build, check.env.XCODE);
  for (const name of ["CARGO_INCREMENTAL", "CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_PROFILE_DEV_CODEGEN_UNITS", "CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS"]) {
    assert.equal(macos.env[name], bundle.env[name], name);
  }
  assert.equal(macos.env.CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS, "-C link-arg=-Wl,-no_deduplicate");
  const windows = YAML.parse(workflow("gpui.yml")).jobs["windows-build"];
  assert.equal(windows.env.CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS, "-C link-arg=/DEBUG:NONE");
  assert.doesNotMatch(repoFile(".github/actions/rust-env/action.yml"), /CARGO_TARGET_(AARCH64_APPLE_DARWIN|X86_64_PC_WINDOWS_MSVC)_RUSTFLAGS=/);
  assert.match(macos.steps.find((step) => step.name === "Native tests").run, /MACOSX_DEPLOYMENT_TARGET=.*app_version_setting ARDIA_MIN_MACOS/);

  const action = YAML.parse(repoFile(".github/actions/rust-env/action.yml"));
  const step = (id) => action.runs.steps.find((item) => item.id === id);
  assert.equal(step("key").env.FALLBACK_PREFIX, "${{ inputs.fallback_cache_prefix }}");
  assert.equal(step("policy").env.BASE, "${{ steps.key.outputs.base }}");
  assert.equal(save.with.key_prefix, "${{ steps.env.outputs.key_prefix }}");
  assert.equal(step("policy").env.FALLBACK_BASE, "${{ steps.key.outputs.fallback_base }}");
  assert.equal(action.outputs.fallback_lock_hit.value, "${{ steps.policy.outputs.fallback_lock_hit }}");
  const dir = mkdtempSync(join(tmpdir(), "gpui-bundle-cache-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const output = join(dir, "outputs");
  function run(id, env, cwd = dir) {
    writeFileSync(output, "");
    const result = spawnSync("bash", ["--norc", "-c", step(id).run], {
      cwd, encoding: "utf8",
      env: { PATH: process.env.PATH, GITHUB_OUTPUT: output, RUNNER_ENVIRONMENT: "self-hosted", LOCK: "abc", ...env },
    });
    assert.equal(result.status, 0, result.stderr);
    return Object.fromEntries(readFileSync(output, "utf8").trim().split("\n").map((line) => line.split("=")));
  }
  const key = (FALLBACK_PREFIX) => run("key", { PREFIX: inputs(bundle).cache_prefix, FALLBACK_PREFIX, XCODE: "27A9275", TOOLCHAIN: "1.100.0" });
  assert.equal(key(action.inputs.fallback_cache_prefix.default).fallback_base, undefined);
  const { base, fallback_base, previous_base, suffix, xcode_prefix } = key(inputs(bundle).fallback_cache_prefix);
  assert.equal(xcode_prefix, "27A9275-");
  assert.equal(previous_base, "gpui-bundle-macos-v2-27A9275-rust-1.100.0");
  assert.equal(action.outputs.cache_suffix.value, "${{ steps.key.outputs.suffix }}");
  const probe = macos.steps.findIndex((item) => item.id === "bundle-probe");
  const [nativeSave, lookup, isolate, restoreBundle, warm, seed] = macos.steps.slice(probe - 1, probe + 5);
  assert.equal(nativeSave.uses, save.uses);
  assert.equal(lookup.if, "github.event_name == 'push' && github.ref == 'refs/heads/main' && needs.plan.outputs.run_macos_bundle == 'true'");
  assert.equal(lookup["continue-on-error"], true);
  assert.equal(lookup["timeout-minutes"], 2);
  assert.equal(lookup.with["lookup-only"], true);
  assert.equal(lookup.with.path, action.inputs.cache_path.default);
  assert.equal(isolate.if, "steps.bundle-probe.outcome == 'success' && steps.bundle-probe.outputs.cache-hit != 'true'");
  assert.equal(isolate.run, 'mv target "$RUNNER_TEMP/native-target"');
  assert.equal(restoreBundle.id, "bundle-cache");
  assert.equal(restoreBundle.if, "steps.isolate-native.outcome == 'success'");
  assert.match(restoreBundle.uses, /^actions\/cache\/restore@/);
  assert.deepEqual(restoreBundle.with, {
    key: lookup.with.key,
    path: lookup.with.path,
    "restore-keys": seed.with.key_prefix + "-main-",
  });
  assert.equal(warm.env.MATCHED, "${{ steps.bundle-cache.outputs.cache-matched-key }}");
  assert.match(warm.run, /if \[\[ -z "\$MATCHED" \]\][\s\S]*mv "\$RUNNER_TEMP\/native-target" target[\s\S]*else[\s\S]*touch -ch[\s\S]*gpui-cache-times.py restore/);
  assert.equal(warm.id, "warm-bundle");
  assert.equal(warm.if, "github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.bundle-cache.outcome == 'success' && steps.bundle-cache.outputs.cache-hit != 'true'");
  assert.equal(warm["continue-on-error"], true);
  assert.equal(warm["timeout-minutes"], 10);
  const prune = 'python3 -I scripts/ci/gpui-tests.py prune-bundle "$RUNNER_TEMP/bundle.jsonl"';
  assert.deepEqual(warm.run.trim().split("\n").slice(-2), [
    'ARDIA_LINK_CHROMIUM_FRAMEWORK="" cargo build --locked -p ardia-app --message-format=json-render-diagnostics > "$RUNNER_TEMP/bundle.jsonl"',
    prune,
  ]);
  const build = bundle.steps.find((step) => step.env?.GPUI_BUNDLE_MESSAGES);
  assert.equal(build.env.GPUI_BUNDLE_MESSAGES, "${{ steps.env.outputs.save == 'true' && format('{0}/bundle.jsonl', runner.temp) || '' }}");
  assert.match(build.run, /gpui-checks\.sh bundle/);
  const cleanup = bundle.steps[bundle.steps.indexOf(save) - 1];
  assert.equal(cleanup.if, "steps.env.outputs.save == 'true'");
  assert.equal(cleanup.run, prune);
  assert.ok(bundle.steps.indexOf(build) < bundle.steps.indexOf(cleanup));
  assert.equal(seed.if, "github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.warm-bundle.outcome == 'success'");
  assert.equal(seed["continue-on-error"], true);
  assert.equal(seed["timeout-minutes"], 5);
  assert.equal(seed.uses, save.uses);
  assert.equal(seed.with.crates, "ardia-app");
  assert.equal(seed.with.key_prefix.replace("${{ steps.env.outputs.cache_suffix }}", suffix), base);
  assert.equal(lookup.with.key, seed.with.key_prefix + "-" + seed.with.main_scope);
  assert.equal(seed.with.main_scope, "main-${{ steps.env.outputs.lock }}-${{ steps.env.outputs.xcode_build }}-bundle");
  assert.equal(base, "gpui-bundle-macos-v2-rust-1.100.0");
  assert.equal(fallback_base, "gpui-macos-v3-rust-1.100.0");
  const restore = step("cache").with["restore-keys"].trim().split("\n");
  assert.match(restore.at(-6), /outputs\.legacy/);
  assert.match(restore.at(-5), /previous_base, inputs.lock_hash/);
  assert.match(restore.at(-4), /previous_base && format/);
  assert.match(restore.at(-3), /fallback_base && format\('\{0\}-main-\{1\}-\{2\}', steps.key.outputs.fallback_base, inputs.lock_hash, steps.key.outputs.xcode_prefix\)/);
  assert.match(restore.at(-2), /fallback_base && steps.key.outputs.xcode_prefix && format\('\{0\}-main-\{1\}-', steps.key.outputs.fallback_base, inputs.lock_hash\)/);
  assert.match(restore.at(-1), /fallback_base && format\('\{0\}-main-', steps.key.outputs.fallback_base\)/);
  const policy = (MATCHED, env = {}) => run("policy", {
    BASE: base, XCODE_PREFIX: xcode_prefix, PREVIOUS_BASE: previous_base, FALLBACK_BASE: fallback_base, MATCHED, EVENT: "pull_request", SAME_REPO: "true", HIT: "false", RESTORE_CARGO_CACHE: "true", ...env,
  });
  assert.deepEqual(policy(`${base}-main-abc-27A9275-tree`), { save: "false", main_lock_hit: "true" });
  assert.deepEqual(policy(`${previous_base}-main-abc-tree`), { save: "false", main_lock_hit: "true" });
  assert.deepEqual(policy(`${base}-main-abc-27A0000-tree`), { save: "true", main_lock_hit: "false" });
  assert.deepEqual(policy(`${base}-main-abc-27A0000-tree`, { EVENT: "push" }), { save: "true", main_lock_hit: "false" });
  assert.deepEqual(policy(`${base}-pr-11811-abc`, { HIT: "true" }), { save: "false", main_lock_hit: "false" });
  const windowsKey = run("key", { PREFIX: inputs(windows).cache_prefix, RUNNER_OS: "Windows", XCODE: "", TOOLCHAIN: "1.100.0" });
  assert.equal(windowsKey.previous_base, "gpui-windows-v4-rust-1.100.0");
  assert.equal(windowsKey.base, windowsKey.previous_base + "-tar-v1");
  const prefix = "gpui-win-app-v4-x64-ci-package-pax";
  const appKey = run("key", { PREFIX: prefix, RUNNER_OS: "Windows", XCODE: "", TOOLCHAIN: "1.100.0" });
  assert.equal(appKey.previous_base, prefix + "-rust-1.100.0-tar-v1");
  assert.equal(appKey.base, prefix + "-rust-1.100.0-tar-zstd-v2");
  assert.deepEqual(policy(`${windowsKey.previous_base}-main-abc-tree`, { BASE: windowsKey.base, XCODE_PREFIX: "", PREVIOUS_BASE: windowsKey.previous_base }),
    { save: "false", main_lock_hit: "true" });
  const fallback = `${fallback_base}-main-abc-27A9275-tree`;
  assert.deepEqual(policy(fallback), { save: "true", main_lock_hit: "false", fallback_lock_hit: "true" });
  assert.equal(step("key").env.MAIN_SCOPE_SUFFIX, "${{ inputs.main_scope_suffix }}");
  const fullScopeExpr = "${{ needs.plan.outputs.full == 'true' && 'full' || '' }}";
  assert.equal(inputs(macos).main_scope_suffix, fullScopeExpr);
  assert.equal(inputs(windows).main_scope_suffix, fullScopeExpr);
  const plainScope = run("key", { PREFIX: inputs(macos).cache_prefix, XCODE: "27A9275", TOOLCHAIN: "1.100.0" }, REPO).main_scope;
  const fullScope = run("key", { PREFIX: inputs(macos).cache_prefix, XCODE: "27A9275", TOOLCHAIN: "1.100.0", MAIN_SCOPE_SUFFIX: "full" }, REPO).main_scope;
  assert.match(plainScope, /^main-abc-27A9275-[0-9a-f]{12}$/);
  assert.equal(fullScope, `${plainScope}-full`);
  writeFileSync(output, "");
  const badSuffix = spawnSync("bash", ["--norc", "-c", step("key").run], {
    cwd: dir, encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      GITHUB_OUTPUT: output,
      RUNNER_ENVIRONMENT: "self-hosted",
      LOCK: "abc",
      PREFIX: inputs(macos).cache_prefix,
      XCODE: "27A9275",
      TOOLCHAIN: "1.100.0",
      MAIN_SCOPE_SUFFIX: "full/bad",
    },
  });
  assert.notEqual(badSuffix.status, 0);
  assert.deepEqual(
    policy(`${fallback_base}-${plainScope}`, { BASE: fallback_base, FALLBACK_BASE: "", EVENT: "push", HIT: "false" }),
    { save: "true", main_lock_hit: "true" },
  );
  assert.equal(policy(fallback, { SAME_REPO: "false" }).save, "false");
  assert.equal(policy(fallback, { RUNNER_ENVIRONMENT: "github-hosted" }).save, "false");
  for (const key of ["", `${base}-main-other-tree`, `${fallback_base}-main-abcd-tree`, `${fallback_base}-pr-11811-abc`]) {
    assert.deepEqual(policy(key), { save: "true", main_lock_hit: "false" });
    assert.equal(policy(key, { SAME_REPO: "false" }).save, "false");
    assert.equal(policy(key, { RUNNER_ENVIRONMENT: "github-hosted" }).save, "false");
  }
});

test("gpui.yml uploads a dmg of the selected macOS bundle and GPUI crates requires it", () => {
  const text = workflow("gpui.yml");
  const bundle = text.match(/^  bundle:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(bundle, "gpui.yml has a bundle job");
  assert.match(bundle, /mv "\$RUNNER_TEMP\/gpui-app\/Ardia\.app" "\$stage\/"\n +readme="\$stage\/README.txt"/);
  assert.match(bundle, /hdiutil create -quiet -volname "\$volume" -srcfolder "\$stage\/Ardia\.app" -srcfolder "\$readme" -ov -format ULFO "\$DMG" && break/);
  assert.match(bundle, /hdiutil attach -quiet -readonly -nobrowse -noverify -mountpoint "\$mount" "\$DMG"/);
  assert.match(bundle, /trap 'rc=\$\?; if \[ -n "\$mount" \]; then hdiutil detach -quiet "\$mount" 2>\/dev\/null \|\| true; fi; printf "%s\\n" "\$rc" > "\$status\.part" && mv "\$status\.part" "\$status"' EXIT/);
  assert.match(bundle, /cmp "\$readme" "\$mount\/README.txt"/);
  assert.match(bundle, /codesign --verify --deep --strict "\$mount\/Ardia\.app"/);
  assert.match(bundle, /^          volume="Ardia-PR-\$PR"$/m);
  assert.match(bundle, /^          built=\$\(git rev-parse HEAD\)\n/m, "the README names the merge commit the checkout built, not only the head");
  assert.match(bundle, /^          Ardia Dev for pull request \$PR: built from \$built, its head$/m);
  assert.match(bundle, /^            "\/Volumes\/\$volume\/Ardia\.app\/Contents\/MacOS\/ardia" --data-dir ~\/ardia-pr-\$PR --mock-engine$/m, "the dmg says how to start the mock-engine build on a scratch folder, the only way it starts");
  assert.match(bundle, /^            gh run download \$GITHUB_RUN_ID -R \$GITHUB_REPOSITORY -n \$ARTIFACT$/m);
  assert.match(bundle, /^            cat "\$readme"$/m, "the job summary repeats the dmg's README");
  assert.match(bundle, /^          hdiutil verify -quiet "\$DMG" &$/m, "a corrupt dmg fails the job instead of being uploaded");
  assert.match(
    bundle,
    /wait "\$verify_pid" \|\| verify_rc=\$\?\n\s+if \[ "\$attach_rc" != 0 \]; then exit "\$attach_rc"; fi\n\s+if \[ "\$verify_rc" != 0 \]; then exit "\$verify_rc"; fi/,
    "parallel dmg verification joins both branches and explicitly exits on failure",
  );
  assert.match(bundle, /^          name: Ardia-\$\{\{ github\.event\.pull_request\.head\.sha \}\}-macos-dmg$/m);
  assert.match(bundle, /^          if-no-files-found: error\n          overwrite: true\n          compression-level: 0\n          retention-days: 14$/m, "a re-run replaces the first attempt's dmg instead of failing on its name");
  assert.equal(bundle.match(/^      - (?:name: (?:Start|Finish) packaging the app as a dmg\n {8})?if: github\.event_name == 'pull_request'$/gm)?.length, 3, "only a pull request packages, joins and uploads the dmg");
  const steps = YAML.parse(text).jobs.bundle.steps;
  const startDmg = steps.findIndex((s) => s.name === "Start packaging the app as a dmg");
  const prune = steps.findIndex((s) => s.name === "Prune the bundle cache");
  const save = steps.findIndex((s) => s.uses === "./.github/actions/rust-cache-save");
  const finishDmg = steps.findIndex((s) => s.name === "Finish packaging the app as a dmg");
  const upload = steps.findIndex((s) => s.uses?.startsWith("actions/upload-artifact@"));
  assert.ok(startDmg >= 0 && startDmg < prune && prune < save && save < finishDmg && finishDmg < upload, "DMG packaging overlaps with cache pruning and saving and joins before upload");
  const scriptMatch = steps[startDmg].run.match(/cat > "\$RUNNER_TEMP\/package-dmg\.sh" <<'SCRIPT'\n([\s\S]+?)\nSCRIPT/);
  assert.ok(scriptMatch, "Start packaging the app as a dmg embeds package-dmg.sh");
  const dir = mkdtempSync(join(tmpdir(), "gpui-dmg-join-"));
  try {
    const bin = join(dir, "bin");
    mkdirSync(bin, { recursive: true });
    writeFileSync(join(bin, "git"), "#!/usr/bin/env bash\necho deadbeef\n", { mode: 0o755 });
    writeFileSync(
      join(bin, "hdiutil"),
      [
        "#!/usr/bin/env bash",
        'sub="$1"; shift',
        'case "$sub" in',
        '  create) touch "${@: -1}" ;;',
        '  verify) [ "${FAIL_MODE:-}" = verify ] && exit 11 || exit 0 ;;',
        '  attach) [ "${FAIL_MODE:-}" = attach ] && exit 12; while [ $# -gt 0 ]; do if [ "$1" = -mountpoint ]; then mnt="$2"; break; fi; shift; done; mkdir -p "$mnt/Ardia.app"; printf ok > "$mnt/README.txt" ;;',
        "  detach) exit 0 ;;",
        "esac",
        "",
      ].join("\n"),
      { mode: 0o755 },
    );
    writeFileSync(join(bin, "cmp"), '#!/usr/bin/env bash\n[ "${FAIL_MODE:-}" = cmp ] && exit 13 || exit 0\n', { mode: 0o755 });
    writeFileSync(join(bin, "codesign"), '#!/usr/bin/env bash\n[ "${FAIL_MODE:-}" = codesign ] && exit 14 || exit 0\n', { mode: 0o755 });
    const scriptPath = join(dir, "package-dmg.sh");
    writeFileSync(scriptPath, scriptMatch[1], { mode: 0o755 });
    for (const [mode, expectedRc] of [["ok", 0], ["verify", 11], ["attach", 12], ["cmp", 13], ["codesign", 14]]) {
      const runTemp = join(dir, `run-${mode}`);
      mkdirSync(join(runTemp, "gpui-app", "Ardia.app"), { recursive: true });
      const res = spawnSync("bash", ["--norc", scriptPath], {
        env: {
          PATH: `${bin}:${process.env.PATH}`,
          RUNNER_TEMP: runTemp,
          DMG: join(runTemp, "out.dmg"),
          ARTIFACT: "test-dmg",
          PR: "1",
          HEAD_SHA: "abc123",
          GITHUB_RUN_ID: "1",
          GITHUB_REPOSITORY: "ardia-browser/ardia",
          FAIL_MODE: mode,
        },
        encoding: "utf8",
      });
      assert.equal(res.status, expectedRc, `${mode}: ${res.stderr}`);
      assert.equal(readFileSync(join(runTemp, "dmg.status"), "utf8").trim(), String(expectedRc), `${mode} status file`);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("gpui.yml builds GPUI Linux once on an 8-vCPU Blacksmith runner with mold and a sticky disk, runs free shards and gates GPUI crates", () => {
  const text = workflow("gpui.yml");
  const linux = text.match(/^  linux:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(linux, "gpui.yml has a linux job");
  assert.match(linux, /^    name: GPUI Linux \(x64\) build$/m);
  assert.match(linux, /^    runs-on: blacksmith-8vcpu-ubuntu-2404$/m);
  assert.doesNotMatch(linux, /matrix/, "one job builds the test binaries once instead of every shard building them");
  assert.match(linux, /^          use_mold: "true"$/m);
  assert.match(linux, /run_linux_os == 'true' && '--harnesses'/);
  const { plan, linux: build, "linux-test": shards } = YAML.parse(text).jobs;
  assert.equal(plan.outputs.linux_shards, "${{ steps.scope.outputs.linux_shards }}");
  const upload = build.steps.find((step) => step.with?.name === "gpui-linux-tests");
  assert.equal(upload.with["compression-level"], 0);
  assert.ok(shards.steps.some((step) => step.with?.name === upload.with.name));
  assert.equal(shards.strategy["fail-fast"], false);
  assert.equal(shards.strategy["max-parallel"], undefined);
  const linuxTest = text.match(/^  linux-test:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(linuxTest, "gpui.yml has a linux-test shard job");
  assert.match(linuxTest, /^    runs-on: ubuntu-24\.04$/m);
  assert.match(linuxTest, /^        shard: \$\{\{ fromJSON\(needs\.plan\.outputs\.linux_shards\) \}\}$/m);
  assert.match(linuxTest, /^          SHARD: \$\{\{ matrix\.shard \}\}\/\$\{\{ strategy\.job-total \}\}$/m);
  assert.match(linuxTest, /^          name: gpui-report-linux-\$\{\{ matrix\.shard \}\}$/m);
  const lint = text.match(/^  lint:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.match(lint, /^    runs-on: blacksmith-4vcpu-ubuntu-2404$/m);
  assert.match(lint, /^          use_mold: "true"$/m);
  assert.match(text, /^    name: GPUI Linux shards\n    needs: \[plan, linux, linux-test\]$/m);
  assert.match(text, /verify-linux "\$RUNNER_TEMP"\/gpui-linux-reports\/linux-\*\.json/);
  assert.match(text, /^    name: GPUI crates\n    needs: \[plan, planner-tests, lint, linux, linux-shards, macos, macos-lint, bundle, windows-lint, windows-shards\]$/m);
  assert.match(text, /args\+=\(--linux "\$RUNNER_TEMP"\/gpui-reports\/linux-\*\.json\)/);
  assert.match(repoFile(".github/actions/rust-env/action.yml"), /linker=mold/);
  assert.match(repoFile("scripts/ci/gpui-linux-dev-packages.sh"), / mold /, "the dev packages install mold");
});

test("sticky disk readers discard overlays before post actions and only writers prune", () => {
  for (const [file, ids] of [["gpui.yml", ["lint", "linux", "windows-lint"]], ["linux.yml", ["gpui-x64", "gpui-arm64"]]]) {
    const text = workflow(file);
    const { jobs } = YAML.parse(text);
    for (const script of ["scripts/ci/gpui-linux-sticky.sh", "scripts/ci/gpui-tests.py"]) {
      assert.ok(matched(triggerPaths(text, "pull_request"), script), file);
    }
    for (const id of ids) {
      const { steps, env } = jobs[id];
      const [reader, writer] = steps.filter(step => step.uses?.startsWith("useblacksmith/stickydisk@"));
      assert.equal(reader.with.commit, "false");
      assert.equal(reader.id, "sticky_reader");
      assert.equal(writer.with.commit, "true");
      assert.equal(reader.with.key, writer.with.key);
      assert.equal(reader.with.path, env.STICKY_ROOT ?? dirname(env.CARGO_TARGET_DIR));
      const prepare = steps[steps.indexOf(writer) + 1];
      assert.match(prepare.run, /gpui-linux-sticky\.sh prepare .*steps\.sticky_reader\.outcome/);
      if (file === "linux.yml") {
        assert.equal(writer.id, "sticky_writer");
        const build = steps.find((step) => step.id === "build");
        assert.match(steps.find(step => step.env?.GPUI_SOURCES).run, /sticky-ready" \|\| \$SECONDS -ge 12[\s\S]*-s "\$pack"[\s\S]*git index-pack --stdin[\s\S]*git sparse-checkout/);
        assert.match(prepare.run, /touch "\$RUNNER_TEMP\/sticky-ready"/);
        assert.match(build.run, /STICKY_WRITER == success \]\]; then\s+export ARDIA_CARGO_MESSAGES[\s\S]*prune-sticky "\$STICKY_ROOT" --package-messages "\$ARDIA_CARGO_MESSAGES" "\$ARDIA_VERIFY_MESSAGES"/);
        assert.equal(build.env.STICKY_WRITER, "${{ steps.sticky_writer.outcome }}");
        assert.match(build.run, /cp "\$update_verify"[\s\S]*if \[\[ "\$STICKY_WRITER" == success \]\][\s\S]*gpui-cache-times\.py record[\s\S]*gpui-tests\.py prune-sticky[\s\S]*tar -C/);
        assert.equal(steps.at(-2).if, "always() && steps.sticky_writer.outcome == 'success' && steps.build.outputs.maintenance == 'started'");
        assert.match(steps.at(-3).uses, /^actions\/upload-artifact@/);
      } else {
        if (id === "linux") {
          assert.match(steps.find(step => step.env?.GPUI_SOURCES).run, /sticky-ready" \|\| \$SECONDS -ge 12/);
        }
        const prune = steps.at(-2);
        assert.match(prune.run, /gpui-tests\.py prune-sticky/);
        assert.equal(prune.if, writer.if);
      }
      assert.match(steps.at(-1).run, /gpui-linux-sticky\.sh discard/);
      assert.equal(steps.at(-1).if, "always() && steps.sticky_reader.outcome == 'success'");
      const checkout = steps.find(step => step.uses?.startsWith("actions/checkout@"));
      const paths = checkout.with["sparse-checkout"].split("\n");
      for (const script of ["gpui-linux-sticky.sh", "gpui-tests.py"]) assert.ok(paths.includes("/scripts/ci/" + script));
      const upload = steps.findIndex(step => step.uses?.startsWith("actions/upload-artifact@"));
      if (upload >= 0) {
        assert.equal(steps[upload - 1].if, "steps.sticky_reader.outcome == 'success'");
        assert.equal(steps[upload - 1].run, steps.at(-1).run.replace(" discard ", " start-discard "));
        assert.ok(steps[upload].with.path.startsWith("${{ runner.temp }}/"));
        assert.match(steps[upload - 2].run, /gpui-tests\.py|linux-bins\.tar\.zst/);
      }
    }
  }
});

test("Linux readers overlap unmount with upload and propagate the worker result", (t) => {
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs.linux;
  const start = steps.findIndex(step => step.run?.includes("gpui-linux-sticky.sh start-discard"));
  assert.equal(steps[start - 1].name, "Build and archive Linux tests");
  assert.equal(steps[start].if, "steps.sticky_reader.outcome == 'success'");
  assert.equal(steps[start + 1].with.name, "gpui-linux-tests");
  for (const code of [0, 17]) {
    const dir = mkdtempSync(join(tmpdir(), "gpui-unmount-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    writeFileSync(join(dir, "findmnt"), "#!/bin/bash\nexit 0\n", { mode: 0o755 });
    writeFileSync(join(dir, "sudo"), `#!/bin/bash
echo "$@" >> "$RUNNER_TEMP/calls"
until [[ -f "$RUNNER_TEMP/upload" || $SECONDS -ge 5 ]]; do sleep 0.05; done
[[ -f "$RUNNER_TEMP/upload" ]] || exit 1
exit ${code}
`, { mode: 0o755 });
    const result = spawnSync("bash", ["--norc", "-ec", [steps[start].run, 'touch "$RUNNER_TEMP/upload"', steps.at(-1).run].join("\n")], {
      cwd: REPO, encoding: "utf8", timeout: 10000,
      env: { PATH: dir + ":" + process.env.PATH, RUNNER_TEMP: dir, CARGO_TARGET_DIR: join(dir, "target") },
    });
    assert.equal(result.status, code, result.stdout + result.stderr);
    assert.equal(readFileSync(join(dir, "calls"), "utf8"), `umount -- ${dir}\n`);
  }
});

test("unavailable OverlayFS disables incremental writes and never unmounts the backing disk", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "gpui-overlay-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const envFile = join(dir, "env");
  const result = spawnSync("bash", ["--norc", "-c", `
    sudo() { echo "$1"; return 1; }
    findmnt() { return 1; }
    source scripts/ci/gpui-linux-sticky.sh prepare "$RUNNER_TEMP/cache" success
    source scripts/ci/gpui-linux-sticky.sh discard "$RUNNER_TEMP/cache"
  `], { cwd: REPO, encoding: "utf8", env: { PATH: process.env.PATH, RUNNER_TEMP: dir, GITHUB_ENV: envFile } });
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /^mount\n::warning::/);
  assert.doesNotMatch(result.stdout, /umount/);
  assert.equal(readFileSync(envFile, "utf8"), "CARGO_INCREMENTAL=0\nAPP_INCREMENTAL=0\n");
});

test("GPUI Linux unifies focused builds only on a matching main sticky disk stamp", (t) => {
  const { linux } = YAML.parse(workflow("gpui.yml")).jobs;
  const action = YAML.parse(repoFile(".github/actions/rust-env/action.yml"));
  const policy = action.runs.steps.find((step) => step.id === "policy");
  const setup = linux.steps.find((step) => step.id === "env");
  const build = linux.steps.find((step) => step.env?.UNIFY_CRATES);
  const record = linux.steps.find((step) => step.run?.includes("gpui-lock-hash"));
  assert.equal(setup.with.restore_cargo_cache, "false");
  assert.equal(setup.with.lock_hash, "${{ hashFiles('rust-toolchain.toml', 'Cargo.lock') }}");
  assert.equal(action.outputs.lock.value, "${{ inputs.lock_hash }}");
  assert.equal(action.outputs.main_lock_hit.value, "${{ steps.policy.outputs.main_lock_hit }}");
  assert.equal(policy.env.LOCK, "${{ inputs.lock_hash }}");
  assert.equal(policy.env.RESTORE_CARGO_CACHE, "${{ inputs.restore_cargo_cache }}");
  assert.equal(record.if, "github.event_name == 'push' && github.ref == 'refs/heads/main'");
  assert.equal(record.env.LOCK, "${{ steps.env.outputs.lock }}");
  assert.ok(linux.steps.indexOf(record) > linux.steps.indexOf(build));
  assert.equal(build.env.UNIFY_CRATES, "${{ steps.env.outputs.main_lock_hit == 'true' && needs.plan.outputs.full != 'true' && needs.plan.outputs.linux_unify_crates_csv || '' }}");
  assert.match(build.run, /args\+=\(--unify-crates "\$UNIFY_CRATES"\)/);

  const dir = mkdtempSync(join(tmpdir(), "gpui-sticky-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const output = join(dir, "outputs");
  function run(script, lock) {
    const result = spawnSync("bash", ["--norc", "-eo", "pipefail", "-c", script], {
      cwd: dir, encoding: "utf8",
      env: { PATH: process.env.PATH, CARGO_TARGET_DIR: dir, GITHUB_OUTPUT: output, LOCK: lock, RESTORE_CARGO_CACHE: "false" },
    });
    assert.equal(result.status, 0, result.stderr);
  }
  function check(lock, hit) {
    writeFileSync(output, "");
    run(policy.run, lock);
    assert.deepEqual(readFileSync(output, "utf8").trim().split("\n").sort(), [`main_lock_hit=${hit}`, "save=false"]);
  }
  check("current", false);
  run(`python3() { return 0; }\n${record.run}`, "current");
  check("current", true);
  check("changed", false);
  writeFileSync(join(dir, "gpui-lock-hash"), "");
  check("", false);
});

test("gpui.yml builds the Windows tests once, runs them in shards by the plan's scope with every Windows-only check, and a green shard check when none ran", () => {
  const text = workflow("gpui.yml");
  const build = text.match(/^  windows-build:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(build, "gpui.yml has a windows-build job");
  assert.match(build, /^    name: GPUI Windows \(x64\) build$/m);
  assert.match(build, /&& needs\.plan\.outputs\.run_windows_tests == 'true' \}\}$/m, "a pull request with no Windows tests in scope starts no Windows runner");
  assert.match(build, /^      GPUI_CRATES: \$\{\{ needs\.plan\.outputs\.windows_test_crates_csv \}\}$/m);
  assert.match(build, /^      HARNESSES: \$\{\{ needs\.plan\.outputs\.windows_tests \}\}$/m, "all builds every Windows harness, focused builds the affected harnesses");
  assert.match(build, /gpui-tests\.py windows-build "\$RUNNER_TEMP\/gpui-windows-tests" --crates "\$GPUI_CRATES" --harnesses "\$HARNESSES"/);
  assert.match(build, /^          name: gpui-windows-tests\n          path: \$\{\{ runner\.temp \}\}\/gpui-windows-tests\n/m);
  assert.match(build, /^          compression-level: 0$/m, "the archive is already zstd, so the upload doesn't deflate it again");
  assert.match(build, /^          retention-days: 7$/m, "a shard re-run of failed jobs a day or more later still finds the build it needs, like the shard reports it is checked against");
  assert.match(build, /^          save: \$\{\{ steps\.env\.outputs\.save \}\}$/m, "the one job that compiles saves the cache");
  const windows = text.match(/^  windows:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(windows, "gpui.yml has a windows job");
  assert.match(windows, /^    name: GPUI Windows \(x64\) shard \$\{\{ matrix\.shard \}\}$/m, "the shard check names stay");
  assert.match(windows, /^    needs: \[plan, windows-build\]\n    if: \$\{\{ !cancelled\(\) && needs\.windows-build\.result == 'success' \}\}$/m);
  assert.match(windows, /^        shard: \$\{\{ fromJSON\(needs\.plan\.outputs\.windows_shards\) \}\}$/m);
  assert.match(windows, /^      WINDOWS_CHECKS: \$\{\{ \(matrix\.shard == 2 \|\| strategy\.job-total == 1\) && /m, "the one-off gpui_windows checks run beside the second shard, not the first that reports the doctests");
  assert.match(windows, /^      GPUI_CRATES: \$\{\{ needs\.plan\.outputs\.windows_test_crates_csv \}\}$/m);
  assert.match(windows, /^      HARNESSES: \$\{\{ needs\.plan\.outputs\.windows_tests \}\}$/m, "all runs every Windows harness, focused runs the affected harnesses");
  assert.match(windows, /--crates "\$GPUI_CRATES" --harnesses "\$HARNESSES" --shard "\$SHARD" --archive "\$RUNNER_TEMP\/gpui-windows-tests"/);
  assert.match(windows, /\[ "\$WINDOWS_CHECKS" = true \] && args\+=\(--gpui-windows-checks\)/);
  assert.match(windows, /^          name: gpui-windows-tests\n          path: \$\{\{ runner\.temp \}\}\/gpui-windows-tests\n/m, "every shard downloads the one build");
  assert.doesNotMatch(windows, /rust-env|rust-cache-save|cargo /, "a shard compiles nothing");
  const linux = text.match(/^  linux:\n((?: {4}[^\n]*\n|\n)+)/m)[1];
  const overrides = [...repoFile("scripts/ci/gpui-tests.py").matchAll(/"--config", "(profile\.test\.package\.[\w-]+\.opt-level=\d+)"/g)].map(([, flag]) => `--config ${flag}`).join(" ");
  assert.ok(overrides, "gpui-tests.py raises some packages' test opt-level");
  assert.equal(linux.match(/^      GPUI_TEST_PROFILE: (.+)$/m)?.[1], overrides, "the one-off cargo test steps reuse the binaries gpui-tests.py built");
  const gpuiTests = repoFile("scripts/ci/gpui-tests.py");
  const checks = gpuiTests.match(/^GPUI_WINDOWS_CHECKS = \(\n((?: {4}[^\n]*\n)+)\)/m)?.[1] ?? "";
  const windowsChecks = [...checks.matchAll(/^ {4}\("([^"]+)", "([^"]+)", (\([^)]*\)), (\d+)\),$/gm)]
    .map(([, , selector, options, count]) => [selector, options, Number(count)]);
  const windowFrame = repoFile("third_party/gpui/gpui_windows/src/window_frame.rs");
  assert.equal(
    windowsChecks.find(([selector]) => selector === "window_frame::")?.[2],
    windowFrame.match(/^[ \t]*#\[test\][ \t]*$/gm)?.length ?? 0,
    "GPUI_WINDOWS_CHECKS must match the number of tests in window_frame.rs",
  );
  assert.deepEqual(
    windowsChecks,
    [
      ["window_icon::", "()", 7],
      ["foreign_window_shade::", '("--test-threads=1",)', 11],
      ["window_frame::", '("--test-threads=1",)', 14],
      ["taskbar_icon::", '("--test-threads=1",)', 7],
      ["dialog::tests::", '("--include-ignored", "--test-threads=1")', 13],
      ["fast::layers::tests::a_knocked_out_shadow", "()", 1],
    ],
    "every gpui_windows check keeps its selector, options and exact passing count",
  );
  const shards = text.match(/^  windows-shards:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.match(shards, /^    needs: \[plan, windows-build, windows\]$/m);
  assert.match(shards, /^    if: \$\{\{ always\(\) && !cancelled\(\) && needs\.plan\.result == 'success' && needs\.plan\.outputs\.windows_tests != 'none' \}\}$/m);
  assert.match(shards, /\[ "\$BUILD_RESULT" = success \] \|\| \{ echo "::error::GPUI Windows \(x64\) build ended \$BUILD_RESULT"; exit 1; \}/, "a failed build fails the shard check, not just skips the shards");
  assert.equal(shards.match(/^        if: needs\.plan\.outputs\.windows_tests != 'none'$/gm)?.length, 3);
  const plan = text.match(/^  plan:\n((?: {4}[^\n]*\n|\n)+)/m)?.[1];
  assert.ok(plan.indexOf("      - id: draft\n") < plan.indexOf("      - id: scope\n"), "the label step runs before the plan reads it");
  assert.match(plan, /case "\$labels" in \*'"full-ci"'\*\) full_ci=true ;; esac/);
  assert.match(plan, /^          FULL_CI: \$\{\{ steps\.draft\.outputs\.full_ci \}\}$/m);
  assert.match(text, /^      windows_tests: \$\{\{ steps\.draft\.outputs\.macos == 'true' && steps\.scope\.outputs\.windows_tests \|\| 'none' \}\}$/m);
  for (const job of [build, windows]) {
    assert.match(job, /^      PORTABLE_CRATES: \$\{\{ needs\.plan\.outputs\.windows_portable_crates_csv \}\}$/m);
    assert.match(job, /--portable-crates "\$PORTABLE_CRATES"/);
  }
  for (const output of ["windows_test_crates_csv", "windows_portable_crates_csv", "windows_shards"]) {
    assert.match(text, new RegExp(`^      ${output}: \\$\\{\\{ steps\\.scope\\.outputs\\.${output} \\}\\}$`, "m"));
  }
});

test("native macOS discovers focused tests after source checkout during cache restore", () => {
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs.macos;
  const start = steps.findIndex((step) => step.env?.GPUI_SOURCES);
  const scan = steps.findIndex((step) => step.id === "selectors");
  const restore = steps.findIndex((step) => step.id === "env");
  assert.ok(start < scan && scan < restore);
  assert.equal(steps[scan].if, "needs.plan.outputs.macos_all_tests != 'true'");
  assert.match(steps[scan].run, /sources\.status[\s\S]*== 0[\s\S]*gpui-tests\.py macos-selectors .*--crates "\$GPUI_CRATES"[\s\S]*nohup .*&\s*$/);
  const native = steps.find((step) => step.name === "Native tests");
  assert.equal(native.env.GPUI_MACOS_SELECTORS, "${{ steps.selectors.outputs.path }}");
  assert.equal(
    native.env.FOCUSED_ONLY,
    "${{ needs.plan.outputs.macos_all_tests != 'true' && needs.plan.outputs.run_linux_portable != 'true' && '--focused-only' || '' }}",
  );
  assert.match(native.run, /\[ -n "\$FOCUSED_ONLY" \] && args\+=\("\$FOCUSED_ONLY"\)/);
});

test("GPUI macOS and Windows prune every Cargo cache save, including focused test scopes", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  for (const name of ["macos", "windows-build"]) {
    const { steps } = jobs[name];
    const tests = steps.find((step) => step.env?.PRUNE_STALE);
    const save = steps.find((step) => step.uses === "./.github/actions/rust-cache-save");
    assert.equal(tests.env.PRUNE_STALE, "${{ steps.env.outputs.save == 'true' && '--prune-stale-executables' || '' }}");
    assert.match(tests.run, /(?:args|extra)\+=\("\$PRUNE_STALE"\)/);
    assert.equal(save.with.save, "${{ steps.env.outputs.save }}");
    if (name === "windows-build") {
      assert.equal(tests.env.FULL_WINDOWS, "${{ needs.plan.outputs.full }}");
      assert.equal(tests.env.UNIFY_CRATES, "${{ needs.plan.outputs.full != 'true' && (steps.env.outputs.main_lock_hit == 'true' || (github.event_name == 'push' && needs.plan.outputs.windows_tests == 'focused')) && needs.plan.outputs.windows_unify_crates_csv || '' }}");
      assert.match(tests.run, /\[ "\$FULL_WINDOWS" = true \] && extra\+=\(--full-windows\)/);
    }
    assert.ok(steps.indexOf(tests) < steps.indexOf(save));
  }
  const prefix = jobs["windows-build"].steps.find((step) => step.id === "env").with.cache_prefix;
  assert.equal(prefix, "gpui-windows-v4");
  assert.ok(!workflow("agent-check.yml").includes(`prefix=${prefix}-rust-`));
});

test("GPUI desktop test builds leave ardia-ui at opt-level zero", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  for (const name of ["linux", "macos", "windows-build"]) {
    const { env } = jobs[name];
    assert.equal(env.CARGO_PROFILE_TEST_OPT_LEVEL, "0", name);
    assert.doesNotMatch(env.GPUI_TEST_EXTRA_CONFIG ?? "", /profile\.test\.package\.ardia-ui\.opt-level/, name);
  }
});

test("GPUI runs planner tests alongside builds on pushes and relevant pull requests", (t) => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  const { plan, "planner-tests": tests, coverage } = jobs;
  const scope = plan.steps.find((step) => step.id === "scope").run;
  for (const step of plan.steps) assert.doesNotMatch(step.run ?? "", /rustup\.sh|gpui-tests\.test\.py/);
  for (const [name, job] of Object.entries(jobs)) {
    if (name !== "coverage") assert.ok(![job.needs].flat().includes("planner-tests"), `${name} must not wait for planner tests`);
  }
  assert.equal(plan.outputs.run_planner_tests, "${{ steps.scope.outputs.run_planner_tests }}");
  assert.equal(tests.needs, "plan");
  assert.equal(tests.if, "${{ !cancelled() && needs.plan.result == 'success' && needs.plan.outputs.run_planner_tests == 'true' }}");
  assert.equal(tests["runs-on"], "ubuntu-24.04");
  assert.ok(tests.steps.some((step) => step.run === "python3 -IB scripts/ci/gpui-tests.test.py"));
  assert.ok(tests.steps.some((step) => step.run === "python3 -IB scripts/ci/gpui-plan.test.py"));
  assert.ok(tests.steps.some((step) => step.run === "python3 -IB scripts/ci/metal-inputs.test.py"));
  assert.equal(coverage.steps[0].env.PLANNER_TESTS_RESULT, "${{ needs.planner-tests.result }}");
  assert.equal(coverage.steps[0].env.NEED_PLANNER_TESTS, "${{ needs.plan.outputs.run_planner_tests }}");
  const dir = mkdtempSync(join(tmpdir(), "gpui-scope-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  assert.equal(plan.steps.find((step) => step.id === "scope").env.BEFORE, "${{ github.event.before }}");
  const sha = "a".repeat(40);
  for (const [ref, before, local, fetch, full, scoped] of [
    ["heads/main", sha, true, false, false, true],
    ["heads/main", sha, false, true, false, true],
    ["heads/main", sha, false, false, false, false],
    ["heads/main", "0".repeat(40), true, true, false, false],
    ["heads/main", sha, true, true, true, false],
    ["tags/v1", sha, true, true, false, false],
  ]) {
    const script = [
      'git() { [[ $1 == cat-file ]] && "$LOCAL"; }',
      'timeout() { echo "$*" >&2; "$FETCH"; }',
      'python3() { echo "$*"; }',
      scope,
    ].join("\n");
    const result = spawnSync("bash", ["--norc", "-eo", "pipefail", "-c", script], {
      encoding: "utf8", env: { GITHUB_EVENT_NAME: "push", GITHUB_REF: "refs/" + ref, BEFORE: before,
        FULL_CI: String(full), LOCAL: String(local), FETCH: String(fetch), GITHUB_OUTPUT: join(dir, "output") },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stderr.trim(), local ? "" : "45 git fetch --no-tags --depth=1 origin " + sha);
    assert.equal(result.stdout.trim(), "-I scripts/ci/gpui-plan.py " + (scoped ? "--base " + sha + " --land --push" : "--full"));
  }
  const commands = [
    'git() { case "$*" in "rev-parse --verify HEAD^2") ;; "diff --name-only HEAD^1 HEAD") echo "$CHANGED" ;; *) return 1 ;; esac; }',
    'python3() { echo "$*"; }',
    scope,
  ].join("\n");
  for (const [event, changed, run, override = "", expected = "--base HEAD^1"] of [
    ["push", "", true, "", "--full"],
    ["pull_request", "crates/example", true, "LAND", "--base HEAD^1 --land"],
    ["pull_request", "crates/example", true, "FULL_CI", "--full"],
    ["pull_request", "Cargo.lock\ncrates/ardia-ui/src/lib.rs", true],
    ["pull_request", "scripts/ci/gpui-plan.py", true],
    ["pull_request", "scripts/ci/metal-inputs.py", true],
    ["pull_request", "third_party/gpui/gpui_apple/build.rs", true],
    ["pull_request", ".github/workflows/gpui.yml", true],
    ["pull_request", "Cargo.lock\nthird_party/gpui/src/lib.rs", false],
  ]) {
    const output = join(dir, "output");
    writeFileSync(output, "");
    const result = spawnSync("bash", ["--norc", "-eo", "pipefail", "-c", commands], {
      encoding: "utf8", env: { GITHUB_EVENT_NAME: event, CHANGED: changed, GITHUB_OUTPUT: output, LAND: String(override === "LAND"), FULL_CI: String(override === "FULL_CI") },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), `-I scripts/ci/gpui-plan.py ${expected}`);
    assert.equal(readFileSync(output, "utf8").trim(), `run_planner_tests=${run}`, changed);
  }
});

test("GPUI lint (Linux) runs fmt, pattern lint and clippy in parallel and fails when any one fails", () => {
  const step = workflow("gpui.yml").split("\n      - name: Rustfmt, pattern lint, and Clippy\n")[1].match(/        run: \|\n((?: {10}[^\n]*\n)+)/)[1];
  const harness = [
    'npm() { return 0; }',
    'cargo() { echo "cargo $*"; return "$CHECK_RC"; }',
    'function scripts/gpui-checks.sh {',
    '  case "$*" in',
    '    fmt) echo "fmt-out"; return "$FMT_RC" ;;',
    '    lint) echo "lint-out"; return "$LINT_RC" ;;',
    '    *clippy*) echo "clippy-out"; return "$CLIPPY_RC" ;;',
    '    check) echo "check-out"; return "$CHECK_RC" ;;',
    '  esac',
    '}',
    step,
  ].join("\n");
  for (const [fmt, lint, check, clippy] of [[0, 0, 0, 0], [1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]) {
    const tmp = mkdtempSync(join(tmpdir(), "gpui-lint-test-"));
    try {
      const result = spawnSync("bash", ["--norc", "-eo", "pipefail", "-c", harness], {
        encoding: "utf8",
        env: {
          PATH: process.env.PATH,
          RUNNER_TEMP: tmp,
          FULL: "true",
          RUN_CLIPPY: "true",
          GPUI_CRATES: "ardia-state,ardia-ui",
          FMT_RC: String(fmt),
          LINT_RC: String(lint),
          CHECK_RC: String(check),
          CLIPPY_RC: String(clippy),
        },
      });
      const ok = !fmt && !lint && !check && !clippy;
      assert.equal(result.status === 0, ok, result.stdout + result.stderr);
      assert.match(result.stdout, /fmt-out/);
      assert.match(result.stdout, /lint-out/);
      assert.match(result.stdout, /cargo check --locked --workspace --all-targets --exclude ardia-state --exclude ardia-ui/);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  }
  for (const [full, runClippy, expectCheck, expectClippy] of [
    ["false", "true", false, true],
    ["false", "false", false, false],
    ["true", "false", true, false],
  ]) {
    const tmp = mkdtempSync(join(tmpdir(), "gpui-lint-mode-"));
    try {
      const result = spawnSync("bash", ["--norc", "-eo", "pipefail", "-c", harness], {
        encoding: "utf8",
        env: {
          PATH: process.env.PATH,
          RUNNER_TEMP: tmp,
          FULL: full,
          RUN_CLIPPY: runClippy,
          GPUI_CRATES: runClippy === "true" ? "ardia-state" : "none",
          FMT_RC: "0",
          LINT_RC: "0",
          CHECK_RC: "0",
          CLIPPY_RC: "0",
        },
      });
      assert.equal(result.status, 0, result.stdout + result.stderr);
      assert.match(result.stdout, /fmt-out/);
      assert.match(result.stdout, /lint-out/);
      assert.equal(/check-out|cargo check/.test(result.stdout), expectCheck, result.stdout);
      assert.equal(/clippy-out/.test(result.stdout), expectClippy, result.stdout);
    } finally {
      rmSync(tmp, { recursive: true, force: true });
    }
  }
});

test("GPUI aggregators allow planned skips and reject missing jobs and failed reports", () => {
  const text = workflow("gpui.yml");
  const check = (job, env, success) => {
    const step = text.split("\n  " + job + ":\n")[1].match(/        run: \|\n((?: {10}[^\n]*\n)+)/)[1];
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", step], { env: { ...process.env, ...env }, encoding: "utf8" });
    assert.equal(result.status, success ? 0 : 1, result.stdout + result.stderr);
    return result.stdout;
  };
  for (const [job, cond, okEnv, badEnv] of [
    [
      "linux-shards",
      /if: \$\{\{ always\(\) && !cancelled\(\) && needs\.plan\.result == 'success' && needs\.plan\.outputs\.run_linux_portable == 'true' \}\}/,
      { NEED_LINUX: "true", BUILD_RESULT: "success", LINUX_RESULT: "success" },
      { NEED_LINUX: "true", BUILD_RESULT: "success", LINUX_RESULT: "skipped" },
    ],
    [
      "windows-shards",
      /if: \$\{\{ always\(\) && !cancelled\(\) && needs\.plan\.result == 'success' && needs\.plan\.outputs\.windows_tests != 'none' \}\}/,
      { WINDOWS_TESTS: "focused", BUILD_RESULT: "success", WINDOWS_RESULT: "success" },
      { WINDOWS_TESTS: "focused", BUILD_RESULT: "success", WINDOWS_RESULT: "failure" },
    ],
  ]) {
    const block = text.split("\n  " + job + ":\n")[1].split("\n\n")[0];
    assert.match(block, cond);
    check(job, okEnv, true);
    check(job, badEnv, false);
  }
  const env = {
    NEED_PLANNER_TESTS: "true", PLANNER_TESTS_RESULT: "success",
    NEED_LINUX: "true", LINT_RESULT: "success", LINUX_RESULT: "success", LINUX_SHARDS_RESULT: "success",
    NEED_MACOS_LINT: "false", MACOS_LINT_RESULT: "skipped",
    NEED_MACOS: "false", MACOS_RESULT: "skipped", NEED_BUNDLE: "false", BUNDLE_RESULT: "skipped",
    NEED_WINDOWS_LINT: "false", WINDOWS_LINT_RESULT: "skipped",
    NEED_WINDOWS: "false", WINDOWS_SHARDS_RESULT: "skipped",
  };
  assert.match(check("coverage", env, true), /::notice::/);
  check("coverage", { ...env, NEED_PLANNER_TESTS: "false", PLANNER_TESTS_RESULT: "skipped" }, true);
  check("coverage", { ...env, NEED_LINUX: "false", LINUX_RESULT: "skipped", LINUX_SHARDS_RESULT: "skipped" }, true);
  for (const result of ["skipped", "failure", "cancelled"]) check("coverage", { ...env, PLANNER_TESTS_RESULT: result }, false);
  for (const result of ["skipped", "failure", "cancelled"]) check("coverage", { ...env, NEED_LINUX: "true", LINUX_SHARDS_RESULT: result }, false);
  for (const result of ["skipped", "failure", "cancelled"]) check("coverage", { ...env, NEED_WINDOWS: "true", WINDOWS_SHARDS_RESULT: result }, false);
  check("coverage", { ...env, NEED_WINDOWS: "true", WINDOWS_SHARDS_RESULT: "success" }, true);
  check("coverage", { ...env, NEED_MACOS: "true", MACOS_RESULT: "success" }, true);
  const mac = { ...env, NEED_MACOS: "true", MACOS_RESULT: "success", NEED_MACOS_LINT: "true" };
  check("coverage", { ...mac, MACOS_LINT_RESULT: "success" }, true);
  for (const result of ["skipped", "failure", "cancelled"]) check("coverage", { ...mac, MACOS_LINT_RESULT: result }, false);
  check("coverage", { ...env, NEED_BUNDLE: "true", BUNDLE_RESULT: "success" }, true);
  for (const name of ["NEED_MACOS", "NEED_BUNDLE", "NEED_WINDOWS_LINT"]) check("coverage", { ...env, [name]: "true" }, false);
  for (const name of ["LINUX_SHARDS_RESULT", "LINT_RESULT", "LINUX_RESULT"]) check("coverage", { ...env, [name]: "failure" }, false);
});

test("Linux GPUI consumers wait only for their own architecture's build", () => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  for (const id of ["gpui-x64", "gpui-arm64"]) {
    assert.deepEqual(jobs[id]?.needs, ["gate", "identity"], id);
  }
  assert.match(jobs["gpui-x64"].if, /inputs\.cpu != 'arm64'/);
  assert.ok(jobs["gpui-arm64"].if.includes("(inputs.cpu == 'arm64' || (inputs.cpu == '' && needs.identity.outputs.arm64_build == 'true'))"));
  assert.equal(jobs["gpui-verify"]["runs-on"], "ubuntu-24.04");
  assert.equal(jobs["gpui-verify-arm64"]["runs-on"], "ubuntu-24.04-arm");
  for (const [id, build, prerequisites] of [
    ["gpui-verify", "gpui-x64", ["gate", "identity"]],
    ["gpui-install", "gpui-x64", ["gate", "identity"]],
    ["gpui-verify-arm64", "gpui-arm64", ["gate", "identity"]],
  ]) {
    assert.deepEqual(jobs[id].needs, [...prerequisites, build], id);
    assert.ok(jobs[id].if.includes(`needs.${build}.result == 'success'`), id);
  }
  for (const [x64, arm64] of [["gpui-x64", "gpui-arm64"], ["gpui-verify", "gpui-verify-arm64"]]) {
    assert.equal(jobs[x64].steps, jobs[arm64].steps, `${x64} and ${arm64} share steps`);
    assert.equal(jobs[x64].env.CPU, "x64");
    assert.equal(jobs[arm64].env.CPU, "arm64");
    assert.doesNotMatch(JSON.stringify([jobs[x64], jobs[arm64]]), /matrix\.cpu/);
  }
});

test("Mac release shards run sync once and every release and Darwin root test exactly once", () => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const job = jobs["macos-tests"];
  assert.equal(job["runs-on"], "macos-26");
  assert.equal(job.strategy["fail-fast"], false);
  assert.equal(job.if, "${{ needs.preflight.outputs.promoted != 'true' && needs.preflight.outputs.run_checks_macos != 'false' }}");
  const suites = job.strategy.matrix.suite;
  assert.deepEqual(suites, ["sync", "smoke", "release", "tools", "desktop"]);
  const sync = job.steps.find((step) => step.run === "pnpm --filter @ardia/sync test");
  assert.equal(sync.if, "matrix.suite == 'sync'");
  const coverage = jobs.preflight.steps.find((step) => step.id === "macos-coverage").run;
  assert.ok(coverage.includes(`if .name == "${job.name.replace("${{ matrix.suite }}", "sync")}" then .steps[] | select(.name == "${sync.name}")`));
  assert.ok(coverage.includes('elif .name == "checks-macos" then .steps[] | select(.name == "Sync and root tests in parallel")'));
  const root = job.steps.find((step) => step.name === "Mac root tests");
  assert.equal(root.if, "matrix.suite != 'sync'");
  assert.equal(root.env.SUITE, "${{ matrix.suite }}");
  const invariantsCheckout = jobs["gpui-invariants"].steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  assert.equal(invariantsCheckout?.with?.filter, "blob:none");
  assert.match(invariantsCheckout?.with?.["sparse-checkout"] ?? "", /\/scripts\/gpui-ux-invariants\.mjs/);
  assert.match(invariantsCheckout?.with?.["sparse-checkout"] ?? "", /\/scripts\/release\/launch-check\.sh/);
  assert.match(invariantsCheckout?.with?.["sparse-checkout"] ?? "", /\/scripts\/verify-packaged-features\.mjs/);
  assert.match(invariantsCheckout?.with?.["sparse-checkout"] ?? "", /\/scripts\/verify-packaged-features-client\.c/);
  assert.match(invariantsCheckout?.with?.["sparse-checkout"] ?? "", /\/scripts\/lib\//);
  assert.match(invariantsCheckout?.with?.["sparse-checkout"] ?? "", /\/version\.env/);
  const files = suites.slice(1).flatMap((SUITE) => {
    const result = spawnSync("bash", ["-ec", 'node() { printf "%s\\n" "$@"; }\n' + root.run], {
      cwd: REPO, encoding: "utf8", env: { ...process.env, SUITE },
    });
    assert.equal(result.status, 0, result.stderr);
    const args = result.stdout.trim().split("\n");
    assert.deepEqual(args.slice(0, 3), ["--no-warnings", "--test", "--test-concurrency=4"]);
    assert.ok(args.length > 3, SUITE);
    return args.slice(3);
  });
  const expected = globSync(readRootTestGlobs(join(REPO, "package.json")), { cwd: REPO }).filter((file) =>
    !file.startsWith("scripts/linux/") && (file.startsWith("scripts/release/") ||
      ["scripts/ci/select-root-tests.test.mjs", "scripts/ci/workflow-paths.test.mjs"].includes(file) ||
      /process\.platform\s*[!=]==\s*["']darwin["']/.test(repoFile(file))));
  assert.deepEqual(files.sort(), expected.sort());
  assert.match(JSON.stringify(jobs.checks), /pnpm run test:portable/);
  assert.match(JSON.parse(repoFile("package.json")).scripts["test:portable"], /pnpm run test:root/);
});

test("the Mac release gate accepts only a successful matrix or explicit main reuse", () => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const gate = jobs["checks-macos"];
  assert.deepEqual(gate.needs, ["preflight", "macos-tests"]);
  assert.equal(gate["runs-on"], "ubuntu-24.04");
  assert.equal(gate.if, "${{ !cancelled() && needs.preflight.result == 'success' && needs.preflight.outputs.promoted != 'true' }}");
  const [step] = gate.steps;
  assert.deepEqual(step.env, { RUN_TESTS: "${{ needs.preflight.outputs.run_checks_macos }}", RESULT: "${{ needs.macos-tests.result }}" });
  for (const RUN_TESTS of ["true", "false", ""]) {
    for (const RESULT of ["success", "skipped", "failure", "cancelled", ""]) {
      const result = spawnSync("bash", ["-ec", step.run], { env: { ...process.env, RUN_TESTS, RESULT } });
      assert.equal(result.status === 0, RESULT === (RUN_TESTS === "false" ? "skipped" : "success"), `${RUN_TESTS} ${RESULT}`);
    }
  }
});

test("promotions read every check page and fall back to serial pagination on inconsistent snapshots", (t) => {
  const { preflight } = YAML.parse(workflow("release.yml")).jobs;
  const planIndex = preflight.steps.findIndex((step) => step.id === "plan");
  const covIndex = preflight.steps.findIndex((step) => step.id === "macos-coverage");
  assert.ok(planIndex >= 0 && covIndex > planIndex, "macos-coverage runs after plan waits for in-progress checks");
  assert.equal(preflight.steps[covIndex].if, "steps.plan.outputs.promoted != 'true'");
  const plan = preflight.steps.find((step) => step.id === "plan").run;
  const script = plan.slice(plan.indexOf("read_checks()"), plan.indexOf("(rc=0; read_checks"));
  const dir = mkdtempSync(join(tmpdir(), "release-check-pages-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "gh"), `#!/bin/bash
case "$*" in
  *--paginate*) echo serial ;;
  *page=2) [ "$MODE" != outage ] || exit 1; cat "$pf/$MODE" ;;
  *) cat "$pf/first" ;;
esac
`, { mode: 0o755 });
  const page = (name, ids, count = 101) => writeFileSync(join(dir, name), JSON.stringify({
    total_count: count,
    check_runs: ids.map((id) => ({ id, status: "completed", conclusion: id === 101 ? "failure" : "success", name: "test", details_url: "url" })),
  }));
  page("first", Array.from({ length: 100 }, (_, index) => index + 1));
  page("complete", [101]);
  page("duplicate", [100]);
  page("short", []);
  page("changed", [101], 102);
  for (const MODE of ["complete", "duplicate", "short", "changed", "outage"]) {
    const result = spawnSync("bash", ["--norc", "-ec", script + "\nread_checks"], {
      cwd: REPO, encoding: "utf8", env: { PATH: `${dir}:${process.env.PATH}`, pf: dir, RUNNER_TEMP: dir, promoted: "true", MODE },
    });
    assert.equal(result.status, 0, result.stderr);
    const rows = result.stdout.trim().split("\n");
    if (MODE === "complete") {
      assert.equal(rows.length, 101);
      assert.ok(rows.includes("101\tcompleted\tfailure\ttest\turl"));
    } else assert.deepEqual(rows, ["serial"], MODE);
  }
});

test("publish and AUR keep their scripts and keys and forward only verified tarball digests", (t) => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const { publish, aur } = jobs;
  const selected = sparseSelection(t, (id) => jobs[id].steps[0].with);
  const arch = ["publish-aur.sh", "update-pkgbuild.sh", "PKGBUILD", "aur_known_hosts"].map((name) => `scripts/linux/arch/${name}`);
  const inputs = [".claude/skills", "version.env", "scripts/lib/releases.sh", "scripts/lib/repo.mjs", "scripts/lib/release-note.mjs",
    ...["publish.sh", "publish-lock.sh", "appcast.py", "update-tap.sh"].map((name) => `.agents/skills/release/scripts/${name}`),
    "scripts/linux/release-assets.sh", "scripts/linux/rpm/repodata.py", "scripts/linux/rpm/previous-repodata.sh", "scripts/linux/rpm/ardia.asc",
    "scripts/release/windows-feeds.sh", "scripts/release/windows-feed-check.mjs", "scripts/release/feed-check.mjs", "scripts/release/preflight.mjs",
    "scripts/windows/sign-update.mjs", "scripts/windows/windows-update.pem", ...arch];
  assert.deepEqual(selected("publish", [...inputs, "apps/videos/public/movie.mp4"]), inputs);
  assert.deepEqual(selected("aur", inputs), arch);
  const validate = publish.steps.find((step) => step.id === "linux-assets");
  assert.ok(publish.steps.indexOf(validate) < publish.steps.findIndex((step) => step.name === "Tag"));
  const step = aur.steps.find((step) => step.name === "ardia-bin");
  assert.equal(step.env.HAS_ARM64, validate.env.HAS_ARM64);
  const dir = mkdtempSync(join(tmpdir(), "aur-digests-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const run = (script, extra) => spawnSync("bash", ["--norc", "-ec", script], {
    cwd: dir, encoding: "utf8", env: { PATH: process.env.PATH, RUNNER_TEMP: dir, DRY_RUN: "true", VERSION: "1.2.3", HAS_ARM64: "true", ...extra },
  });
  mkdirSync(join(dir, "scripts/linux/arch"), { recursive: true });
  writeFileSync(join(dir, "scripts/linux/arch/publish-aur.sh"), '#!/bin/bash\necho "$@"\n', { mode: 0o755 });
  const hashes = { X64_SHA: "a".repeat(64), ARM64_SHA: "b".repeat(64) };
  const args = `1.2.3 --sha256 ${hashes.X64_SHA}`;
  const both = `${args} --arm64-sha256 ${hashes.ARM64_SHA} --dry-run\n`;
  const GITHUB_OUTPUT = join(dir, "outputs");
  writeFileSync(join(dir, "scripts/linux/release-assets.sh"), '#!/bin/bash\n[ "$4" != "$FAIL_CPU" ]\n', { mode: 0o755 });
  for (const [cpu, folder, sha] of [["x64", "linux", hashes.X64_SHA], ["arm64", "linux-arm64", hashes.ARM64_SHA]]) {
    const path = join(dir, "dist/1.2.3", folder);
    mkdirSync(path, { recursive: true });
    writeFileSync(join(path, `Ardia-1.2.3-linux-${cpu}.tar.xz.sha256`), `${sha}  Ardia-1.2.3-linux-${cpu}.tar.xz\n`);
  }
  for (const FAIL_CPU of ["x64", "arm64", ""]) {
    writeFileSync(GITHUB_OUTPUT, "");
    const result = run(validate.run, { HAS_X64: "true", FAIL_CPU, GITHUB_OUTPUT });
    assert.equal(result.status, FAIL_CPU ? 1 : 0, result.stderr);
    const lines = readFileSync(GITHUB_OUTPUT, "utf8").trim().split("\n").sort();
    assert.deepEqual(lines, [`linux_arm64_sha256=${hashes.ARM64_SHA}`, `linux_x64_sha256=${hashes.X64_SHA}`].filter((line) => !FAIL_CPU || !line.includes(FAIL_CPU)));
  }
  assert.equal(run(step.run, hashes).stdout, both);
  assert.equal(run(step.run, { ...hashes, HAS_ARM64: "false" }).stdout, `${args} --dry-run\n`);
  for (const [cpu, key, artifact, folder] of [["x64", "X64_SHA", "linux", "linux"], ["arm64", "ARM64_SHA", "linux-arm64-signed", "linux-arm64"]]) {
    const output = `linux_${cpu}_sha256`;
    assert.equal(publish.outputs[output], `\${{ steps.linux-assets.outputs.${output} }}`);
    assert.equal(step.env[key], `\${{ needs.publish.outputs.${output} }}`);
    assert.ok(aur.steps.find((s) => s.with?.name === artifact).if.endsWith(`needs.publish.outputs.${output} == ''`));
    const missing = { ...hashes, [key]: "" };
    assert.notEqual(run(step.run, missing).status, 0);
    mkdirSync(join(dir, folder));
    const name = `Ardia-1.2.3-linux-${cpu}.tar.xz`;
    const file = join(dir, folder, name + ".sha256");
    const line = `${hashes[key]}  ${name}\n`;
    for (const invalid of [line + line, line + "\n", line.replace(name, "wrong"), line.toUpperCase()]) {
      writeFileSync(file, invalid);
      assert.notEqual(run(step.run, missing).status, 0);
    }
    writeFileSync(file, line);
    assert.equal(run(step.run, missing).stdout, both);
    for (const invalid of ["g".repeat(64), "A".repeat(64), "a".repeat(63), "a".repeat(65)]) {
      assert.notEqual(run(step.run, { ...hashes, [key]: invalid }).status, 0);
    }
  }
});

test("preflight and both signing jobs expand sparse checkouts for release videos before reading notes", () => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  for (const id of ["build", "intel-build"]) {
    assert.equal(jobs[id].steps.some((step) => step.run?.includes("release-videos")), false, `${id} does not fetch release videos`);
  }
  for (const id of ["preflight", "sign-package", "intel-sign-package"]) {
    const { steps } = jobs[id];
    const checkout = steps.findIndex((step) => step.uses?.startsWith("actions/checkout@"));
    const video = steps.findIndex((step) => step.run?.includes("git sparse-checkout add"));
    const notes = steps.findIndex((step) => step.run?.includes("scripts/release/preflight.mjs"));
    assert.ok(checkout >= 0 && checkout < video && video < notes, id);
    for (const VERSION of ["0.2.46", "0.1.0"]) {
      const run = spawnSync("bash", ["-ec", 'git() { echo "$*"; }\n' + steps[video].run], {
        cwd: REPO, encoding: "utf8", env: { ...process.env, VERSION },
      });
      assert.equal(run.status, 0, run.stderr);
      assert.equal(run.stdout.trim(), VERSION === "0.2.46" ? "sparse-checkout add apps/site/public/release-videos" : "");
    }
  }
});

test("both sparse Mac signing checkouts include the port key, packaging, Sparkle and signing inputs", (t) => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  const selected = sparseSelection(t, (id) => checkout(id).with);
  const files = tracked();
  const required = [
    "version.env", "NOTICE", ...files.filter((path) => path.startsWith("LICENSE")),
    ".claude/skills", ".agents/skills/release/scripts/appcast.py", ".agents/skills/release/scripts/ed25519.swift",
    ".github/release/unpack-build.py", ".github/release/signing.sh", ".github/release/check-sparkle.sh",
    "apps/browser/official-plugins.json", "apps/browser/official-plugins-history.json", "apps/cli/install.sh",
    ...files.filter((path) => path.startsWith("apps/site/src/content/release-notes/")),
    "crates/ardia-app/resources/Info.plist",
    "crates/ardia-app/resources/release/Info.plist", "crates/ardia-app/resources/release/Ardia.entitlements",
    "crates/ardia-app/resources/release/Ardia-ICloudPasskeys.entitlements", "scripts/dmg/DS_Store", "scripts/dmg/background.tiff",
    "packages/ardiacore/prebuilt-engines.tsv", "packages/ardiacore/prebuilt-engines-mac-x64.tsv",
    ...files.filter((path) => /^(scripts\/(lib|release)|packages\/ardiacore\/scripts|engine|apps\/browser\/assets\/offline-game(-pipeline)?)\//.test(path)),
    ...files.filter((path) => path.startsWith("engine/") && path.endsWith("/copies.tsv"))
      .flatMap((path) => repoFile(path).trim().split("\n").map((line) => line.split("\t")[0])),
  ];
  for (const id of ["sign-package", "intel-sign-package"]) {
    const step = checkout(id);
    assert.equal(step.with.filter, "blob:none");
    assert.equal(step.with["fetch-depth"], 1);
    assert.equal(step.with["persist-credentials"], false);
    assert.deepEqual(selected(id, [...required, "crates/ardia-app/src/main.rs", "third_party/gpui/Cargo.toml", "apps/site/public/release-videos/release-0246.mp4"]), required);
    const restore = jobs[id].steps.find((item) => item.run?.includes("port_build_matches"));
    assert.match(restore.run, /GIT_NO_LAZY_FETCH=1 git cat-file -e "\$PORT_SHA\^\{commit\}" .*\|\| git fetch --no-tags --depth 1 --refetch --no-filter origin "\$PORT_SHA"\nport_build_matches/);
  }
});

test("appcast generation and Intel launch check out their scripts without build inputs", (t) => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  const selected = sparseSelection(t, (id) => checkout(id).with);
  const excluded = ["crates/ardia-app/src/main.rs", "third_party/gpui/Cargo.toml", "engine/engine-key.sh"];
  const sparkle = [
    ".claude/skills", ".agents/skills/release/scripts/appcast.py", ".agents/skills/release/scripts/ed25519.swift",
    ".github/release/signing.sh", ".github/release/check-sparkle.sh", "scripts/lib/releases.sh",
    "scripts/lib/launchservices.sh", "scripts/release/lib.sh", "scripts/release/keychains.sh",
    "scripts/release/sparkle.sh", "scripts/release/sparkle-delta.sh", "scripts/release/appcast.sh",
  ];
  for (const id of ["appcast-deltas", "intel-appcast-deltas"]) assert.deepEqual(selected(id, [...sparkle, ...excluded]), sparkle);
  const intelLaunchCheckout = checkout("intel-launch");
  assert.equal(intelLaunchCheckout.with.filter, "blob:none");
  assert.equal(intelLaunchCheckout.with["fetch-depth"], 1);
  assert.equal(intelLaunchCheckout.with["persist-credentials"], false);
  const launch = [
    "version.env", "scripts/release.sh", "scripts/release/lib.sh", "scripts/release/engine-checks.sh",
    "scripts/release/launch-check.sh", "scripts/release/artifact-entry-fetch.mjs", "scripts/release/gpui-premain-dylibs.mjs", "scripts/lib/releases.sh",
    "scripts/lib/paths.sh", "scripts/lib/launchservices.sh", "scripts/lib/instance.mjs", "scripts/lib/launchEnv.mjs",
    "scripts/lib/pid.mjs", "scripts/verify-packaged-features.mjs", "scripts/verify-packaged-features-client.c",
  ];
  assert.deepEqual(selected("intel-launch", [...launch, ...excluded]), launch);
});

test("Mac release checkouts omit unrelated media and skip release videos before building", (t) => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const bootstrap = sparseSelection(t, (id) => jobs[id].steps.find((s) => s.uses?.startsWith("actions/checkout@")).with);
  const selected = sparseSelection(t, (id) => ({
    "sparse-checkout-cone-mode": false,
    "sparse-checkout": jobs[id].steps.find((s) => s.env?.RELEASE_SOURCES).env.RELEASE_SOURCES,
  }));
  const paths = new Set(tracked());
  const setup = [
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "version.env",
    ...cargoWorkspaces(tracked()).find(({ manifest }) => manifest === "Cargo.toml").members.flatMap((dir) => [
      dir + "/Cargo.toml", ...explicitCargoTargets(dir, paths).map(({ entry }) => entry),
    ]),
    ".github/release/mac-setup.sh", ".github/actions/rust-env/toolchain.sh",
    "scripts/build-gpui-macos.sh", "scripts/lib/releases.sh", "scripts/lib/runtime-shaders.sh", "scripts/lib/cargo-path.sh",
    "scripts/lib/engine-symbols-published.sh", "scripts/engine/ci/release-eligible.sh",
    "scripts/ci/rustup.sh", "scripts/ci/xcode-cache-build.sh", "scripts/ci/metal-inputs.py",
    "scripts/ci/metal-toolchain.sh", "scripts/ci/metal-fallback/xcrun",
    "packages/ardiacore/prebuilt-engines.tsv", "packages/ardiacore/prebuilt-engines-mac-x64.tsv",
    ...tracked().filter((path) => (
      (path.startsWith("engine/") && !path.startsWith("engine/ardiacore-linux/") && !path.startsWith("engine/ardiacore-desktop/"))
      || ((path.startsWith("engine/") || path.startsWith("scripts/windows/engine/")) && /(?:^|\/)(?:BUILD\.gn|[^/]+\.gni|copies\.tsv)$/.test(path))
    )),
  ];
  const engineMetadata = tracked().filter((path) => (
    (path.startsWith("engine/") || path.startsWith("scripts/windows/engine/"))
    && /(?:^|\/)(?:BUILD\.gn|[^/]+\.gni|copies\.tsv)$/.test(path)
  ));
  const required = ["Cargo.toml", "rust-toolchain.toml", ".github/release/pack-build.sh", "scripts/release.sh", "apps/site/src/content/release-notes/0.2.46.md", "apps/browser/official-plugins.json", ...engineMetadata, ...embeddedInputs().inputs.flatMap((input) => input.reads)];
  for (const id of ["build", "intel-build"]) {
    const excluded = [
      "apps/videos/test.mp4",
      "apps/iphone/project.yml",
      "apps/site/public/release-videos/release-0246.mp4",
      "apps/site/public/og.png",
      "engine/ardiacore-linux/src/ardia/linux/ac_linux_page_status.cc",
      "engine/ardiacore-desktop/src/ardia/desktop/ac_desktop_crash.h",
      "scripts/dmg/background.tiff",
      "scripts/linux/release.sh",
      "scripts/windows/release.ps1",
      "packages/shaders/glass.wgsl",
      "packages/import/fixtures/bookmarks.html",
      "packages/sync/sync.md",
      "scripts/benchmarks/desktop/speedometer.mjs",
      "scripts/agent/run",
      "spec/example.md",
      "infra/example.md",
    ];
    assert.deepEqual(bootstrap(id, [...setup, "crates/ardia-app/src/control_ops/features.rs", ...excluded]), setup);
    assert.deepEqual(selected(id, [...required, ...excluded]), required);
    const { steps } = jobs[id];
    const portCheckout = steps.find((s) => s.uses?.startsWith("actions/checkout@") && s.with?.path === "gpui");
    assert.equal(portCheckout.with.filter, "blob:none");
    assert.equal(portCheckout.with["sparse-checkout-cone-mode"], false);
    assert.equal(portCheckout.with["sparse-checkout"], steps.find((s) => s.env?.RELEASE_SOURCES).env.RELEASE_SOURCES);
    const start = steps.findIndex((s) => s.env?.RELEASE_SOURCES);
    const finish = steps.findIndex((s) => s.run?.includes("wait_bg sources"));
    const video = steps.findIndex((s) => s.run === jobs["sign-package"].steps[2].run);
    assert.match(steps[start].run, /start_bg sources .*printenv RELEASE_SOURCES \| git sparse-checkout set --no-cone --stdin/);
    assert.equal(steps[start].if, "steps.paths.outcome == 'success'");
    assert.ok(steps.findIndex((s) => s.run?.includes("start_bg engine")) < start && start < steps.findIndex((s) => s.id === "rustup-cache"));
    assert.equal(video, -1, `${id} skips release videos`);
    assert.ok(steps.findIndex((s) => s.id === "metal") < finish && finish < steps.findIndex((s) => s.name === "Build"));
    assert.match(steps[finish].run, /wait_bg sources[\s\S]*gpui-cache-times\.py" restore[\s\S]*p_times=\$![\s\S]*wait "\$p_times"/);
  }
});

test("Mac release builds overlap engine and Metal setup and join both before archiving", () => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  for (const [id, profile] of [["build", "release"], ["intel-build", "x86_64-apple-darwin/release"]]) {
    const { env, steps } = jobs[id];
    assert.equal(env.METAL_PROFILE, profile);
    const index = (id) => steps.findIndex((s) => s.id === id);
    const start = steps.findIndex((s) => s.run?.includes("start_bg engine"));
    const setup = steps.findIndex((s) => s.uses?.startsWith("actions/setup-node@"));
    const build = steps.findIndex((s) => s.name === "Build");
    const rust = steps.findIndex((s) => s.run?.includes("start_rustup"));
    assert.ok(index("cargo-inputs") >= 0 && index("cargo-inputs") < start && start < index("rustup-cache"));
    assert.ok(index("rustup-cache") < rust && rust < index("gpui-cache"));
    assert.ok(start < index("gpui-cache") && index("gpui-cache") + 1 === index("metal") && index("metal") < setup);
    assert.equal(steps.filter((s) => s.run?.includes("metal-toolchain.sh")).length, 1);
    const metal = steps[index("metal")];
    assert.equal(metal.env.MATCHED, "${{ steps.gpui-cache.outputs.cache-matched-key }}");
    assert.equal(metal.env.XCODE, "${{ steps.xcode.outputs.build }}");
    assert.match(metal.run, /-n "\$MATCHED" && -x scripts\/ci\/metal-fallback\/xcrun/);
    assert.match(metal.run, /start_bg metal scripts\/ci\/metal-toolchain.sh/);
    const finish = steps.findIndex((s) => s.run?.includes("wait_bg engine"));
    assert.ok(setup < finish && finish < build);
    const fetch = steps.findIndex((s) => s.run?.includes("start_bg dependencies"));
    assert.ok(index("metal") < fetch && fetch < setup);
    assert.match(steps[fetch].run, /wait_bg rustup[\s\S]*if \[ -z "\$MATCHED" \][\s\S]*cd "\$GPUI_TREE"[\s\S]*cargo fetch --locked --target "\$target"/);
    assert.match(steps[finish].run, /start_bg symbols scripts\/lib\/engine-symbols-published/);
    assert.doesNotMatch(steps[finish].run, /wait_bg metal/);
    assert.match(metal.run, /ARDIA_METAL_STATUS_FILE=\$prep\/metal\.rc/);
    assert.match(metal.run, /ARDIA_METAL_LOG_FILE=\$prep\/metal\.log/);
    assert.equal(steps[build].env?.ARDIA_WAIT_FOR_METAL, undefined);
    assert.equal(steps[build].env?.GPUI_BUNDLE_MESSAGES, "${{ runner.temp }}/release-cargo.jsonl");
    assert.match(steps[start].run, /start_bg feed /);
    assert.match(steps[build].run, /wait_bg feed/);
    assert.match(steps[build].run, /export APPCAST_BASE="\$prep\/base-feed\.xml"/);
    const cacheRestore = steps[index("gpui-cache")].with["restore-keys"].trim().split("\n");
    const targetPrefix = id === "build" ? "gpui-release-target-arm64-v4" : "gpui-release-target-x86_64-v3";
    assert.equal(cacheRestore.at(-2), `${targetPrefix}-\${{ needs.preflight.outputs.cache_scope }}-`);
    assert.equal(cacheRestore.at(-1), `${targetPrefix}-true-`);
    assert.match(repoFile("scripts/ci/metal-fallback/xcrun"), /ARDIA_METAL_STATUS_FILE/);
    assert.match(repoFile("scripts/release/gpui-archive.sh"), /ARDIA_WAIT_FOR_METAL[\s\S]*wait_bg metal[\s\S]*"\$gpui\/scripts\/build-gpui-macos.sh" "\$\{build_args/);
    const archive = steps.findIndex((step) => step.run?.includes("start_bg archive"));
    const verify = steps.findIndex((step) => step.run?.includes("wait_bg symbols"));
    assert.ok(build < archive && archive < verify && verify < index("prepare-cache"));
    assert.match(steps[verify].run, /ARDIA_METAL_STATUS_FILE[\s\S]*wait_bg metal[\s\S]*wait_bg symbols[\s\S]*wait_bg dependencies/);
    assert.equal(steps[verify].env.MATCHED, steps[fetch].env.MATCHED);
    assert.ok(build < index("prepare-cache") && index("prepare-cache") < index("enable-fast-zstd") && index("enable-fast-zstd") < index("save-gpui-cache") && index("save-gpui-cache") < index("restore-default-zstd"));
    if (id === "build") {
      assert.match(steps[finish].run, /wait_bg sources[\s\S]*engine\/engine-key\.sh" --platform macos > "\$prep\/engine\.key" &[\s\S]*p_times=\$![\s\S]*wait "\$p_times"/);
      assert.equal(steps[index("enable-fast-zstd")].if, steps[index("save-gpui-cache")].if);
    } else {
      assert.ok(index("save-gpui-cache") < index("save-rustup-cache") && index("save-rustup-cache") < index("restore-default-zstd"));
      assert.match(steps[index("enable-fast-zstd")].if, /steps\.gpui-cache\.outputs\.cache-hit != 'true'/);
      assert.match(steps[index("enable-fast-zstd")].if, /steps\.rustup-cache\.outputs\.cache-hit != 'true'/);
    }
    const prepare = steps[index("prepare-cache")];
    assert.match(prepare.run, /gpui-cache-times\.py" record "\$PORT_SHA" "\$GPUI_TARGET_DIR\/gpui-source-times\.json"\) &\s+times_pid=\$!/);
    assert.match(prepare.run, /wait "\$metal_pid"/);
    assert.match(prepare.run, /wait "\$times_pid"/);
    assert.match(prepare.run, /gpui-tests\.py prune-release "\$RUNNER_TEMP\/release-cargo\.jsonl" "\$GPUI_TARGET_DIR" "\$METAL_PROFILE"/);
    assert.match(prepare.run, /rm -rf "\$GPUI_TARGET_DIR\/gpui-ubo\/ubo"/);
    assert.match(prepare.run, /find "\$GPUI_TARGET_DIR" -maxdepth 6 -type d \\\( -name deps -o -name \.fingerprint -o -name 'gpui-\*' \\\) -prune/);
    assert.match(prepare.run, /find "\$GPUI_TARGET_DIR" -type d \\\( -name \.fingerprint -o -name 'gpui-\*' \\\) -prune -o -type f \\\( -name '\*\.d' -o -name '\*\.rcgu\.o' \\\) -exec rm -f \{\} \+/);
    assert.equal(prepare.if, steps[index("save-gpui-cache")].if);
    assert.match(steps[index("enable-fast-zstd")].run, /exec zstd -T0 -1 "\$@"/);
    assert.equal(steps[index("restore-default-zstd")].if, "always()");
    assert.match(steps[index("restore-default-zstd")].run, /rm -f "\$RUNNER_TEMP\/gpui-release-zstd\/zstdmt"/);
    assert.match(prepare.if, /success\(\).*steps.gpui-cache.outputs.cache-hit != 'true'/);
    assert.equal(prepare.env.XCODE, metal.env.XCODE);
    for (const [step, command] of [[metal, "cached"], [prepare, "record"]]) {
      assert.ok(step.run.includes('metal-inputs.py ' + command + ' "$GPUI_TARGET_DIR/gpui-metal-inputs.sha256" --root "$GPUI_TREE" --profile "$METAL_PROFILE"'));
    }
  }
  const uboUpload = jobs["ubo-seed"].steps.find((s) => s.uses?.startsWith("actions/upload-artifact@") && s.with?.name === "ubo-seeded");
  assert.equal(uboUpload?.with["compression-level"], 1);
  const gpuiJobs = YAML.parse(workflow("gpui.yml")).jobs;
  const dmgUpload = gpuiJobs.bundle.steps.find((s) => s.uses?.startsWith("actions/upload-artifact@") && s.with?.name?.endsWith("-macos-dmg"));
  assert.equal(dmgUpload?.with["compression-level"], 0);
  const macReportUpload = gpuiJobs.macos.steps.find((s) => s.uses?.startsWith("actions/upload-artifact@") && s.with?.name === "gpui-report-macos");
  assert.equal(macReportUpload?.with["compression-level"], 1);
});

test("Mac release builds hand each unsigned archive to its matching signing job", () => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  for (const [prefix, arch] of [["", "arm64"], ["intel-", "x86_64"]]) {
    const build = jobs[prefix + "build"];
    const sign = jobs[prefix + "sign-package"];
    assert.equal(build.env.ARDIA_ARCH, arch);
    assert.equal(build.env.ARDIA_DEFER_SIGNING, "1");
    assert.doesNotMatch(JSON.stringify(build), /secrets\.|signing\.sh|codesign|notarytool|hdiutil|BinaryDelta|pack-symbols|appcast\.sh/);
    assert.deepEqual(sign.needs, ["preflight", prefix + "build"]);
    assert.equal(sign.env.ARDIA_ARCH, arch);
    const upload = build.steps.find((s) => s.uses?.includes("upload-artifact") && s.if !== "failure()");
    const download = sign.steps.find((s) => s.uses?.includes("download-artifact"));
    assert.equal(upload.with.name, "unsigned-${{ env.ARDIA_ARCH }}");
    assert.equal(upload.with["compression-level"], 0);
    assert.equal(upload.with["retention-days"], 3);
    assert.equal(upload.with.path, "${{ runner.temp }}/build.tar.zst");
    const pack = build.steps.findIndex((s) => s.run?.includes("start_bg archive bash .github/release/pack-build.sh"));
    const save = build.steps.findIndex((s) => s.id === "save-gpui-cache");
    const join = build.steps.findIndex((s) => s.run?.includes("wait_bg archive"));
    assert.ok(pack > 0 && pack < save && save < join && join < build.steps.indexOf(upload));
    assert.match(repoFile(".github/release/pack-build.sh"), /COPYFILE_DISABLE=1 tar --no-mac-metadata -cf - .* Ardia.xcarchive provenance.txt \|\s+zstd -T0 -1 -o "\$RUNNER_TEMP\/build.tar.zst"/);
    for (const job of [build, sign]) assert.ok(job.steps.some((s) => s.run?.includes("command -v zstd")));
    assert.equal(download.with.name, upload.with.name);
    const assets = sign.steps.filter((s) => s.uses?.includes("upload-artifact") && s.if !== "failure()");
    assert.deepEqual(assets.map((s) => s.with.name), [prefix + "release-zip", prefix + "release-dmg", prefix + "release-symbols", prefix + "release-meta"]);
    for (const asset of assets) {
      if (asset.with.name === prefix + "release-meta") {
        assert.equal(asset.with["retention-days"], 3);
        assert.deepEqual(asset.with.path.trim().split("\n").map((file) => posix.basename(file)), [
          "base-feed.xml", "headline.txt", "notes-body.md", "release-notes.md", "provenance.txt",
        ]);
      } else {
        assert.equal(asset.with["retention-days"], 14);
        assert.ok(jobs.publish.steps.find((s) => s.id === "download").run.includes("fetch " + asset.with.name + " "));
      }
    }
    const deltas = jobs[prefix + "appcast-deltas"];
    const deltaDownloads = deltas.steps.filter((s) => s.uses?.includes("download-artifact")).map((s) => s.with.name);
    assert.deepEqual(deltaDownloads, [prefix + "release-zip", prefix + "release-meta"]);
    const deltaUploads = deltas.steps.filter((s) => s.uses?.includes("upload-artifact") && s.if !== "failure()");
    assert.deepEqual(deltaUploads.map((s) => s.with.name), [prefix + "release"]);
    assert.equal(deltaUploads[0].with["retention-days"], 14);
    assert.doesNotMatch(deltaUploads[0].with.path, /\.dmg/);
    if (prefix) assert.match(deltaUploads[0].with.path, /\*\.delta[\s\S]*appcast-x86_64\.xml/);
    assert.ok(jobs.publish.steps.find((s) => s.id === "download").run.includes("fetch " + prefix + "release "));
  }
});

test("Linux binary uploads join the writer and propagate record, prune and timeout failures", (t) => {
  const { steps } = YAML.parse(workflow("linux.yml")).jobs["gpui-x64"];
  const script = steps.find((step) => step.id === "build").run;
  const start = script.slice(script.indexOf('if [[ "$STICKY_WRITER"'), script.indexOf('tar -C "$bins"'));
  const finish = steps.find((step) => step.name === "Wait for sticky disk maintenance")?.run;
  assert.ok(start && finish, "the writer starts and joins sticky disk maintenance");
  const dir = mkdtempSync(join(tmpdir(), "linux writer "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const work = join(dir, "linux-build");
  mkdirSync(work);
  assert.equal(spawnSync("git", ["init", "-q"], { cwd: dir }).status, 0);
  writeFileSync(join(dir, "source"), "source");
  assert.equal(spawnSync("git", ["add", "source"], { cwd: dir }).status, 0);
  const output = join(dir, "output");
  const stub = join(dir, "python3");
  writeFileSync(stub, '#!/bin/sh\necho "$3"\nif [ "$3" = record ]; then exit "$RECORD"; fi\nexit "$PRUNE"\n', { mode: 0o755 });
  const run = (command, env = {}) => spawnSync("bash", ["-euc", command], {
    encoding: "utf8", timeout: 5000, cwd: dir,
    env: { ...process.env, PATH: dir + ":" + process.env.PATH, STICKY_ROOT: dir, GITHUB_SHA: "head", GITHUB_OUTPUT: output, RUNNER_TEMP: dir, work, ...env },
  });
  assert.equal(run(start, { STICKY_WRITER: "skipped" }).status, 0);
  assert.ok(!existsSync(join(work, "sticky.log")));
  assert.ok(!existsSync(output));
  for (const [record, prune] of [[0, 0], [42, 0], [0, 17]]) {
    const worker = run(start, { STICKY_WRITER: "success", RECORD: String(record), PRUNE: String(prune) });
    assert.equal(worker.status, 0, worker.stderr);
    assert.equal(readFileSync(output, "utf8").trim(), "maintenance=started");
    rmSync(output);
    const result = run(finish);
    assert.equal(result.status, record || prune, result.stderr);
    assert.equal(result.stdout.trim(), record ? "record" : "record\nprune-sticky");
    const imported = spawnSync("git", ["index-pack", "--stdin"], { cwd: dir, input: readFileSync(join(dir, "sources.pack")) });
    assert.equal(imported.status, 0, imported.stderr.toString());
  }
  rmSync(join(work, "sticky.status"));
  const timeout = run("SECONDS=300\n" + finish);
  assert.equal(timeout.status, 1);
  assert.match(timeout.stdout, /maintenance timed out/);
});

test("Linux sticky writes prune superseded Cargo units only with a complete build receipt", (t) => {
  if (spawnSync("python3", ["--version"]).status !== 0) return t.skip("requires python3");
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "linux cargo ")));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const target = "x86_64-unknown-linux-gnu";
  const profile = join(dir, "target", target, "ci-package");
  const unit = (hash) => {
    const base = join(profile, "build", "example", hash.repeat(16));
    mkdirSync(join(base, "fingerprint"), { recursive: true });
    writeFileSync(join(base, "fingerprint", "lib-example.json"), JSON.stringify({ profile: 1, compile_kind: 1, deps: [] }));
    writeFileSync(join(base, "fingerprint", "lib-example"), hash.repeat(16));
    return base;
  };
  const old = unit("a");
  const active = unit("b");
  const messages = join(dir, "app.jsonl");
  const library = join(profile, "libardia_app_host.rlib");
  const verifier = join(dir, "core-rs-target", "x86_64-unknown-linux-musl", "release", "ardia-update-verify");
  mkdirSync(dirname(verifier), { recursive: true });
  writeFileSync(verifier, "binary");
  writeFileSync(library, "library");
  const verify = join(dir, "verify.jsonl");
  writeFileSync(verify, [{ reason: "compiler-artifact", filenames: [verifier] }, { reason: "build-finished", success: true }].map(row => JSON.stringify(row)).join("\n"));
  const artifact = { reason: "compiler-artifact", filenames: [library, join(active, "out", "libexample.rlib")] };
  for (const success of [false, true]) {
    writeFileSync(messages, [artifact, { reason: "build-finished", success }].map(row => JSON.stringify(row)).join("\n"));
    const run = spawnSync("python3", ["-I", "scripts/ci/gpui-tests.py", "prune-sticky", dir, "--package-messages", messages, verify], { cwd: REPO, encoding: "utf8" });
    assert.equal(run.status, success ? 0 : 1, run.stderr);
    assert.equal(existsSync(old), !success, run.stdout);
    assert.ok(existsSync(active));
  }
});

test("Linux releases fan out from each compiler to native packaging and Flatpak export on free runners", () => {
  const { jobs, on } = YAML.parse(workflow("linux.yml"));
  const { jobs: release } = YAML.parse(workflow("release.yml"));
  for (const key of ["version", "build"]) assert.equal(on.workflow_call.outputs[key].value, "${{ jobs.identity.outputs." + key + " }}");
  for (const [cpu, runner] of [["x64", "ubuntu-24.04"], ["arm64", "ubuntu-24.04-arm"]]) {
    const build = jobs[`gpui-${cpu}`];
    assert.equal(build.name, `Linux GPUI (${cpu})`);
    const setup = build.steps.find((step) => step.name === "Prepare sticky disk, dev packages and Rust toolchains");
    assert.equal(setup.env?.ARDIA_APT_CACHE, "${{ env.STICKY_ROOT }}/build-apt");
    assert.equal(setup.env.ARDIA_APT_OFFLINE, "1");
    assert.equal(setup.env.ARDIA_APT_REPLACE_OSS, "1");
    assert.match(setup.run, /apt-install\.sh libxcb1-dev[\s\S]*libasound2t64 libasound2-dev libssl-dev pkg-config lld mold/);
    assert.doesNotMatch(JSON.stringify(build.steps), /xvfb|mesa-vulkan-drivers|gnome-keyring|gpui-linux-dev-packages|release\.sh|flatpak|fetch-engine|actions\/ubo|actions\/cache/);
    const upload = build.steps.find((step) => step.uses?.startsWith("actions/upload-artifact@"));
    assert.equal(upload.with.name, "linux-ci-bins-${{ env.CPU }}");
    assert.equal(upload.with.path, "${{ runner.temp }}/linux-bins-archive/linux-bins.tar.zst");
    assert.equal(upload.with["compression-level"], 0);
    assert.match(build.steps.find((step) => step.id === "build").run, /tar -C "\$bins" -I 'zstd -T0 -3' -cf "\$RUNNER_TEMP\/linux-bins-archive\/linux-bins\.tar\.zst" libardia_app_host\.so libardia_app_host\.so\.debug ardia-update-verify/);
    assert.doesNotMatch(upload.if, /RELEASE_MODE/);
    const packages = jobs[`release-packages-${cpu}`];
    const flatpak = jobs[`release-flatpak-${cpu}`];
    for (const job of [packages, flatpak]) {
      assert.equal(job["runs-on"], runner);
      assert.deepEqual(job.needs, ["identity", `gpui-${cpu}`]);
      assert.ok(job.if.includes("inputs.version != ''") && job.if.includes(`needs.gpui-${cpu}.result == 'success'`));
      assert.equal(job.env.CPU, cpu);
    }
    const verifyJob = jobs[cpu === "x64" ? "gpui-verify" : "gpui-verify-arm64"];
    for (const job of [packages, flatpak, verifyJob, ...(cpu === "x64" ? [jobs["gpui-install"]] : [])]) {
      const i = job.steps.findIndex((step) => step.uses?.startsWith("actions/download-artifact@"));
      assert.deepEqual(job.steps[i].with, { name: upload.with.name, path: "${{ runner.temp }}/linux-bins-archive" });
      const extract = job.steps[i + 1].run;
      assert.match(extract, /tar -I 'zstd -d -T0' -xf "\$RUNNER_TEMP\/linux-bins-archive\/linux-bins\.tar\.zst" -C "\$RUNNER_TEMP\/linux-bins"/);
      assert.ok(extract.includes('chmod +x "$RUNNER_TEMP/linux-bins/ardia-update-verify"'));
    }
    const verify = packages.steps.find((step) => step.id === "release-build").run;
    assert.match(verify, /--external-flatpak/);
    const lanes = [...packages.strategy.matrix.lane];
    if (cpu === "x64") {
      const rpm = jobs["release-rpm-x64"];
      assert.equal(rpm.steps, packages.steps);
      assert.equal(rpm["runs-on"], runner);
      assert.deepEqual(rpm.needs, packages.needs);
      assert.deepEqual(rpm.strategy.matrix.lane, ["rpm"]);
      lanes.push(...rpm.strategy.matrix.lane);
      const install = jobs["release-rpm-install"];
      assert.equal(install["runs-on"], runner);
      assert.deepEqual(install.needs, ["identity", "release-rpm-x64"]);
      assert.deepEqual(install.strategy.matrix.include.map(row => row.image), ["fedora:43", "almalinux:9", "opensuse/tumbleweed"]);
      assert.equal(install.strategy["fail-fast"], false);
      assert.equal(install.steps.find(step => step.uses?.startsWith("actions/download-artifact@")).with.name, "linux-native-x64-rpm");
      assert.match(install.steps.at(-2).run, /sha256sum -c[\s\S]*rpm-install-test\.sh .* "\$IMAGE"/);
    }
    assert.equal(packages.strategy["fail-fast"], false);
    assert.deepEqual(lanes.sort(), ["appimage", "deb", "rpm", "tar"]);
    assert.match(verify, /--ci-lane "\$LANE"/);
    const native = jobs[`release-native-${cpu}`];
    assert.equal(native["runs-on"], "ubuntu-24.04");
    assert.deepEqual(native.needs, ["identity", `release-packages-${cpu}`, ...(cpu === "x64" ? ["release-rpm-install"] : [])]);
    assert.ok(native.if.includes(`needs.release-packages-${cpu}.result == 'success'`));
    for (const lane of lanes) {
      const name = "linux-native-${{ env.CPU }}-" + lane;
      const staged = packages.steps.find((step) => step.with?.name === name);
      assert.ok(staged.if.includes(`matrix.lane == '${lane}'`));
      assert.match(staged.if, /steps\.release-build\.outcome == 'success'/);
      if (lane === "tar") assert.match(staged.if, /steps\.release-build\.outputs\.wayland == 'success'/);
      const assets = {
        tar: [".tar.xz", ".src.tar.gz", ".tar.gz", "-symbols.tar.xz"],
        deb: [".deb"],
        rpm: [".rpm"],
        appimage: [".AppImage"],
      }[lane];
      const paths = staged.with.path.trim().split("\n");
      const prefix = lane === "tar" ? "" : lane + "-";
      assert.ok(paths.pop().endsWith("/" + prefix + "provenance.txt"));
      assert.equal(paths.length, assets.length * 2);
      for (const [index, extension] of assets.entries()) {
        assert.ok(paths[index * 2].endsWith(extension));
        assert.equal(paths[index * 2 + 1], paths[index * 2] + ".sha256");
      }
      const download = native.steps.find((step) => step.uses?.startsWith("actions/download-artifact@"));
      assert.equal(download.with.pattern, "linux-native-${{ env.CPU }}-*");
      assert.equal(download.with["merge-multiple"], true);
    }
    assert.match(verify, /timed smoke-tar tar\.xz[\s\S]+timed smoke-wayland tar\.xz/);
    assert.doesNotMatch(verify, /--nearest|bundle-flatpak|--allow-host-glibc/);
    assert.ok(flatpak.steps.some((step) => step.run?.includes("--flatpak-only")));
    const bundle = jobs[`release-bundle-${cpu}`];
    assert.doesNotMatch(JSON.stringify(flatpak.steps), /bundle-release|flatpak-install-test|docker pull/);
    const exported = flatpak.steps.find((step) => step.with?.name === "linux-flatpak-export-${{ env.CPU }}");
    assert.match(exported.with.path, /flatpak-repo\.tar/);
    assert.equal(bundle.steps.find((step) => step.id === "repository").with.name, exported.with.name);
    assert.equal(bundle["runs-on"], "ubuntu-24.04");
    const bundling = bundle.steps.find((step) => step.run?.includes("scripts/linux/bundle-release.sh"));
    assert.equal(bundling.env.ARDIA_FLATPAK_PARALLEL_XZ, "1");
    assert.ok(bundle.steps.some((step) => step.run?.includes("apt-install.sh flatpak ostree liblzma-dev || scripts/linux/apt-install.sh flatpak")));
    assert.deepEqual(bundle.needs, ["identity", `release-flatpak-${cpu}`]);
    const assemble = jobs[`release-assemble-${cpu}`];
    assert.ok(assemble.needs.includes(`release-native-${cpu}`));
    assert.ok(assemble.needs.includes(`release-bundle-${cpu}`));
    assert.equal(assemble.env.FLATPAK_RESULT_OK, "${{ needs.release-bundle-" + cpu + ".result == 'success' }}");
  }
  assert.equal(jobs["release-assemble-x64"].steps, jobs["release-assemble-arm64"].steps);
  assert.match(jobs["release-bundle-arm64"].if, /!inputs\.defer_flatpak/);
  assert.ok(!release["linux-arm64"].with.defer_flatpak);
  assert.doesNotMatch(JSON.stringify(release["linux-arm64-flatpak"]), /bundle-flatpak/);
  for (const [id, name] of [["linux-sign", "linux"], ["linux-rpm-sign", "linux-rpm-unsigned"], ["linux-arm64-sign", "linux-arm64"], ["linux-arm64-flatpak", "linux-arm64-flatpak"]]) {
    assert.equal(release[id].steps.find((step) => step.uses?.startsWith("actions/download-artifact@")).with.name, name);
    assert.ok(release.publish.needs.includes(id));
  }
});

test("Native release checks start on each completed format and keep the release gates", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const run = jobs["release-packages-x64"].steps.find((step) => step.id === "release-build").run.replace("${{ steps.ubo.outputs.ext_dir }}", "ubo");
  const fixture = `
    nproc() { echo 4; }
    node() { touch "$logs/unit"; }
    docker() { return 0; }
    python3() {
      if [ "\${kind:-}" = drm ]; then
        [[ " $* " == *" scripts/linux/drm-check.mjs --package $deb_pkg "* ]] || exit 43
      fi
      if [ -n "\${kind:-}" ]; then check; fi
    }
    timeout() { if [ -n "\${kind:-}" ]; then check; fi; }
    check() {
      test -f "$out/.ready-$format" || exit 42
      touch "$logs/$kind.started"
      [ "$kind" != "$FAIL" ]
    }
    function scripts/linux/release.sh {
      mkdir "$out"
      touch "$out/provenance.txt"
      for format in $ORDER; do
        touch "$out/Ardia-$VERSION-linux-$CPU.$format" "$out/.ready-$format"
        for kind in $EXPECTED; do
          case "$format:$kind" in
            tar.xz:smoke-tar|tar.xz:smoke-wayland|deb:drm|deb:deb|deb:smoke-deb|rpm:rpm|rpm:smoke-rpm|AppImage:smoke-appimage)
              until [ -f "$logs/$kind.started" ]; do sleep 0.02; done ;;
          esac
        done
      done
    }
  `;
  for (const [lane, order, expected, fail, status, cpu = "x64"] of [
    ["tar", "tar.xz", "smoke-tar smoke-wayland", "smoke-wayland", 1],
    ["tar", "tar.xz", "smoke-tar smoke-wayland", "", 0, "arm64"],
    ["deb", "deb", "drm deb smoke-deb", "deb", 0],
    ["deb", "deb", "drm deb smoke-deb", "drm", 1],
    ["deb", "deb", "drm deb smoke-deb", "smoke-deb", 1],
    ["deb", "deb", "", "", 0, "arm64"],
    ["rpm", "rpm", "smoke-rpm", "smoke-rpm", 0],
    ["rpm", "", "", "", 0],
    ["rpm", "rpm", "", "", 0, "arm64"],
    ["appimage", "AppImage", "smoke-appimage", "smoke-appimage", 1],
    ["appimage", "AppImage", "", "", 0, "arm64"],
  ]) {
    const dir = mkdtempSync(join(tmpdir(), "linux-lane-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    writeFileSync(join(dir, "chrome"), "ArdiaAppStart ardia-shared-wayland-display");
    writeFileSync(join(dir, "libwayland-client.so.0"), "");
    const result = spawnSync("bash", ["-c", fixture + run], {
      cwd: dir, encoding: "utf8", timeout: 10000,
      env: { ...process.env, LANE: lane, CPU: cpu, VERSION: "1.0.0", GITHUB_SHA: "sha", ENGINE_DIR: dir, RUNNER_TEMP: dir,
        GITHUB_RUN_ID: "42", GITHUB_STEP_SUMMARY: join(dir, "summary"), GITHUB_OUTPUT: join(dir, "output"), FLATHUB_LINT: "lint",
        FAIL: fail, ORDER: order, EXPECTED: expected },
    });
    assert.equal(result.status, status, result.stdout + result.stderr);
    const logs = readdirSync(join(dir, "release-verify-logs"));
    assert.deepEqual(logs.filter((name) => name.endsWith(".started")).sort(), expected.split(" ").filter(Boolean).map((kind) => kind + ".started").sort());
    for (const name of ["unit", "flathub-lint.time"]) assert.equal(logs.includes(name), lane === "tar" && cpu === "x64");
    const provenance = join(dir, "linux", lane === "tar" ? "provenance.txt" : lane + "-provenance.txt");
    assert.ok(existsSync(provenance));
    if (fail === "smoke-rpm" || fail === "deb") assert.equal(existsSync(join(dir, "linux", "Ardia-1.0.0-linux-x64." + fail.replace("smoke-", ""))), false);
  }
});

test("Native assembly joins matching provenance and verifies every surviving package", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const steps = jobs["release-native-x64"].steps;
  assert.equal(steps, jobs["release-native-arm64"].steps);
  const merge = steps.find((step) => step.name === "Merge native release provenance").run;
  const dir = mkdtempSync(join(tmpdir(), "linux-native-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  let pathEnv = process.env.PATH || "";
  if (spawnSync("sha256sum", ["--version"]).status !== 0) {
    const bin = join(dir, ".bin");
    mkdirSync(bin);
    const shim = join(bin, "sha256sum");
    writeFileSync(shim, "#!/bin/sh\nexec shasum -a 256 \"$@\"\n");
    chmodSync(shim, 0o755);
    pathEnv = `${bin}:${pathEnv}`;
  }
  const writeAsset = (name, body = "asset") => {
    writeFileSync(join(dir, name), body);
    writeFileSync(join(dir, name + ".sha256"), `${createHash("sha256").update(body).digest("hex")}  ${name}\n`);
  };
  const base = "version 1.0.0, stable, linux-x64, gpui\ncommit abc\nengine key e (exact), from /a\nengine source commit s\nchromium 136\napp lib def\n";
  const tail = "flatpak deferred: repo\narch a\ncli b\n";
  const run = ({ rpm = "rpm d", deb = "deb b  fixture.deb", rpmIdentity = base, appIdentity = base, debIdentity = base, cli = "cli b", cpu = "x64", omit = "" } = {}) => {
    const manifests = {
      "provenance.txt": base + "package a\nflatpak deferred: repo\narch a",
      "deb-provenance.txt": debIdentity.replace("/a", "/b") + deb,
      "rpm-provenance.txt": rpmIdentity.replace("/a", "/c") + rpm,
      "appimage-provenance.txt": appIdentity.replace("/a", "/d") + "appimage c",
    };
    for (const [name, text] of Object.entries(manifests)) {
      if (name === omit) rmSync(join(dir, name), { force: true });
      else writeFileSync(join(dir, name), text.replace("linux-x64", `linux-${cpu}`) + "\n" + cli + "\n");
    }
    return spawnSync("bash", ["-c", merge], {
      cwd: dir,
      encoding: "utf8",
      env: { ...process.env, PATH: pathEnv, GITHUB_RUN_ID: "42", GITHUB_STEP_SUMMARY: join(dir, "summary"), CPU: cpu, SUFFIX: cpu === "arm64" ? "-arm64" : "", VERSION: "1.0.0" },
    });
  };
  const formats = ["tar.xz", "deb", "AppImage", "rpm"];
  const assets = [...formats.map((format) => "Ardia-1.0.0-linux-x64." + format), "ardia-bin-1.0.0.src.tar.gz", "ardia-cli-1.0.0-linux-x64.tar.gz"];
  for (const name of assets) writeAsset(name);
  const rpm = "Ardia-1.0.0-linux-x64.rpm";
  const receipt = readFileSync(join(dir, rpm + ".sha256"));
  for (const distro of ["fedora", "alma", "opensuse"]) writeFileSync(join(dir, `rpm-${distro}.result`), receipt);
  const result = run();
  assert.equal(result.status, 0, result.stderr);
  const merged = () => readFileSync(join(dir, "provenance.txt"), "utf8");
  const expected = base + "package a\ndeb b  fixture.deb\nrpm d\nappimage c\n" + tail;
  assert.equal(merged(), expected);
  for (const distro of ["fedora", "alma", "opensuse"]) {
    const proof = join(dir, `rpm-${distro}.result`);
    rmSync(proof);
    assert.notEqual(run().status, 0);
    writeFileSync(proof, "wrong digest");
    assert.notEqual(run().status, 0);
    writeFileSync(proof, "failed\n");
    assert.equal(run().status, 0);
    assert.ok(merged().includes(`rpm dropped: failed the ${distro} install test`));
    assert.ok(!existsSync(join(dir, rpm)) && !existsSync(join(dir, rpm + ".sha256")));
    writeAsset(rpm);
    writeFileSync(proof, receipt);
  }
  for (const omit of ["provenance.txt", "deb-provenance.txt", "rpm-provenance.txt", "appimage-provenance.txt"]) {
    assert.notEqual(run({ omit }).status, 0, omit);
  }
  for (const lane of ["debIdentity", "rpmIdentity", "appIdentity"]) {
    assert.notEqual(run({ [lane]: base.replace("commit s", "commit other") }).status, 0, lane);
  }
  for (const name of assets) {
    const file = join(dir, name);
    writeFileSync(file, "changed");
    assert.notEqual(run().status, 0, name);
    rmSync(file);
    assert.notEqual(run().status, 0, name);
    writeAsset(name);
    writeFileSync(file + ".sha256", readFileSync(file + ".sha256", "utf8").replace(name, name === assets[0] ? assets[1] : assets[0]));
    assert.notEqual(run().status, 0, name);
    rmSync(file + ".sha256");
    assert.notEqual(run().status, 0, name);
    writeAsset(name);
  }
  const dropped = { deb: "deb b  fixture.deb\ndeb dropped: install", rpm: "rpm d\nrpm dropped: smoke" };
  assert.notEqual(run(dropped).status, 0);
  for (const format of ["deb", "rpm"]) {
    const file = join(dir, "Ardia-1.0.0-linux-x64." + format);
    rmSync(file);
    rmSync(file + ".sha256");
  }
  assert.equal(run(dropped).status, 0);
  assert.equal(merged(), expected + "deb dropped: install\nrpm dropped: smoke\n");
  assert.equal(run({ ...dropped, rpm: "rpm dropped: build failed" }).status, 0);
  assert.equal(merged(), expected.replace("rpm d", "rpm dropped: build failed") + "deb dropped: install\n");
  for (const format of formats) writeAsset("Ardia-1.0.0-linux-arm64." + format);
  writeAsset("ardia-bin-1.0.0-arm64.src.tar.gz");
  assert.notEqual(run({ cpu: "arm64" }).status, 0);
  const armDrop = run({ cli: "cli dropped: no pinned Linux arm64 command", cpu: "arm64" });
  assert.equal(armDrop.status, 0, armDrop.stderr);
});

test("Missing Linux release tool status blocks native packaging but only drops Flatpak export", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  for (const kind of ["packages", "flatpak"]) {
    const { steps } = jobs[`release-${kind}-x64`];
    const wait = steps.find((step) => step.id === "apt-wait");
    const dir = mkdtempSync(join(tmpdir(), "linux-apt-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const output = join(dir, "output");
    writeFileSync(output, "");
    writeFileSync(join(dir, "apt-release.log"), "installing");
    const result = spawnSync("bash", ["-ec", `sleep() { SECONDS=1000; }\n${wait.run}`], {
      env: { ...process.env, ...wait.env, RUNNER_TEMP: dir, GITHUB_OUTPUT: output },
      timeout: 5000,
    });
    assert.equal(result.status, kind === "flatpak" ? 0 : 1);
    assert.equal(readFileSync(output, "utf8"), "");
    if (kind === "flatpak") {
      assert.match(readFileSync(join(dir, "flatpak-build.log"), "utf8"), /did not finish/);
      assert.equal(steps.find((step) => step.run?.includes("--flatpak-only")).if, "steps.apt-wait.outputs.finished == 'true'");
    }
  }
});

test("Ubuntu Widevine and Fedora install the same x64 repository as the bundle on independent free runners", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const assemble = jobs["release-assemble-x64"];
  assert.equal(assemble.env.FLATPAK_INSTALL_OK, "${{ needs.release-flatpak-ubuntu.outputs.passed == 'true' && needs.release-flatpak-fedora.outputs.passed == 'true' }}");
  for (const [distro, image, drm] of [["ubuntu", "ubuntu:24.04", "--drm "], ["fedora", "fedora:43", ""]]) {
    const id = "release-flatpak-" + distro;
    const job = jobs[id];
    assert.equal(job["runs-on"], "ubuntu-24.04");
    assert.equal(job.needs, "release-flatpak-x64");
    assert.ok(assemble.needs.includes(id));
    assert.equal(job.outputs.passed, "${{ steps.install.outcome == 'success' }}");
    const install = job.steps.find((step) => step.id === "install");
    assert.equal(install["continue-on-error"], true);
    const flag = job.steps[job.steps.indexOf(install) + 1];
    assert.equal(flag.if, "steps.install.outcome == 'failure'", "a failed install test is flagged in its own job, not only in the publish log");
    const summary = join(mkdtempSync(join(tmpdir(), "flatpak-flag-")), "summary");
    const flagged = spawnSync("bash", ["-ec", flag.run], { env: { ...process.env, ...job.env, GITHUB_STEP_SUMMARY: summary }, encoding: "utf8" });
    assert.equal(flagged.status, 0, flagged.stderr);
    assert.match(flagged.stdout, new RegExp(`^::error title=Flatpak left out of the release::the x64 Flatpak failed scripts/linux/flatpak-install-test\\.sh on ${image.replace(".", "\\.")}`, "m"));
    assert.match(readFileSync(summary, "utf8"), /^- Linux: the x64 Flatpak failed/);
    assert.match(flagged.stdout, /the install step log names why/);
    assert.equal(job.steps.find((step) => step.id === "tools").if, "steps.repository.outcome == 'success'");
    assert.equal(install.if, "steps.tools.outputs.finished == 'true'");
    assert.equal(job.steps.find((step) => step.id === "repository"), jobs["release-bundle-x64"].steps.find((step) => step.id === "repository"));
    const dir = mkdtempSync(join(tmpdir(), "flatpak-install-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    for (const status of [0, 1]) {
      const result = spawnSync("bash", ["-ec", `tar() { echo "$*"; }
        timeout() { echo "$*"; return ${status}; }
        ${install.run}`], { env: { ...process.env, ...job.env, RUNNER_TEMP: dir }, encoding: "utf8" });
      assert.equal(result.status, status, result.stderr);
      assert.equal(result.stdout, `-xf ${dir}/export/flatpak-repo.tar -C ${dir}/linux-flatpak-repo\n` +
        `-k 1m 30m scripts/linux/flatpak-install-test.sh ${drm}--cpu x64 ${dir}/linux-flatpak-repo ${image}\n`);
    }
  }
});

test("Linux release assembly preserves package checksums and replaces deferred Flatpak provenance on success or omission", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const { steps } = jobs["release-assemble-x64"];
  const uploads = new Map(steps.filter((step) => step.uses?.startsWith("actions/upload-artifact@")).map((step) => [step.with.name, step.with.path]));
  const linux = uploads.get("linux${{ env.SUFFIX }}").split("\n");
  for (const format of [".tar.xz", ".deb", ".rpm", ".AppImage", ".flatpak", ".src.tar.gz", ".tar.gz"]) {
    const asset = linux.find((path) => path.endsWith(format) && (format !== ".tar.gz" || path.includes("/ardia-cli-")));
    assert.ok(asset && linux.includes(asset + ".sha256"), format);
  }
  assert.match(uploads.get("linux-arm64-flatpak-repo"), /\*\.sha256[\s\S]*provenance.txt[\s\S]*flatpak-repo.tar/);
  assert.match(uploads.get("linux-arm64-flatpak"), /\.flatpak\.sha256[\s\S]*flatpak-provenance.txt/);
  assert.match(uploads.get("linux-rpm-unsigned"), /\.rpm\.sha256/);
  assert.match(uploads.get("linux-manifest${{ env.SUFFIX }}"), /\*\.sha256[\s\S]*provenance.txt/);
  const dir = mkdtempSync(join(tmpdir(), "linux-release-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const exportRun = jobs["release-flatpak-x64"].steps.find((step) => step.name === "Export the native Flatpak repository").run;
  const extractEngine = exportRun.match(/python3 -I - "\$ENGINE_DIR" >"\$RUNNER_TEMP\/flatpak-engine\.txt" <<'PY'\n[\s\S]+?\nPY/)?.[0];
  assert.ok(extractEngine, "Flatpak export records its resolved engine identity");
  const engineDir = join(dir, "engine");
  mkdirSync(engineDir);
  writeFileSync(join(engineDir, "manifest.json"), JSON.stringify({ engine_key: "k123", source_commit: "c456", chromium_version: "136.0.0.1" }));
  const recorded = spawnSync("bash", ["-euo", "pipefail", "-c", extractEngine], {
    cwd: dir,
    env: { ...process.env, ENGINE_DIR: engineDir, RUNNER_TEMP: dir },
  });
  assert.equal(recorded.status, 0, recorded.stderr.toString());
  const matchingEngine = readFileSync(join(dir, "flatpak-engine.txt"), "utf8");
  assert.equal(matchingEngine, "engine_key=k123\nengine_commit=c456\nchromium=136.0.0.1\n");
  const finalize = steps.find((step) => step.name === "Finalize Flatpak provenance").run;
  const baseProvenance = [
    "engine key k123 (exact, this commit's k123), from /tmp/eng",
    "engine source commit c456",
    "chromium 136.0.0.1",
    "package def  tarball",
    "flatpak deferred: repo",
    "cli ghi  cli",
    "",
  ].join("\n");
  for (const line of ["flatpak abc  Ardia-1.0.0-linux-x64.flatpak", "flatpak dropped: build failed"]) {
    writeFileSync(join(dir, "provenance.txt"), baseProvenance);
    writeFileSync(join(dir, "flatpak-provenance.txt"), line + "\n");
    writeFileSync(join(dir, "flatpak-engine.txt"), matchingEngine);
    const result = spawnSync("bash", ["-c", finalize], { cwd: dir, env: { ...process.env, CPU: "x64", FLATPAK_INSTALL_OK: "true" } });
    assert.equal(result.status, 0, result.stderr.toString());
    assert.equal(readFileSync(join(dir, "provenance.txt"), "utf8"), baseProvenance.replace("flatpak deferred: repo\n", "") + `${line}\n`);
  }
  writeFileSync(join(dir, "provenance.txt"), baseProvenance);
  writeFileSync(join(dir, "flatpak-provenance.txt"), "flatpak abc  Ardia-1.0.0-linux-x64.flatpak\n");
  writeFileSync(join(dir, "flatpak-engine.txt"), "engine_key=other\nengine_commit=c456\nchromium=136.0.0.1\n");
  writeFileSync(join(dir, "Ardia-1.0.0-linux-x64.flatpak"), "bundle");
  writeFileSync(join(dir, "Ardia-1.0.0-linux-x64.flatpak.sha256"), "abc  Ardia-1.0.0-linux-x64.flatpak\n");
  const mismatch = spawnSync("bash", ["-c", finalize], { cwd: dir, env: { ...process.env, CPU: "x64", FLATPAK_INSTALL_OK: "true", GITHUB_RUN_ID: "42" } });
  assert.equal(mismatch.status, 0, mismatch.stderr.toString());
  assert.equal(existsSync(join(dir, "Ardia-1.0.0-linux-x64.flatpak")), false);
  assert.match(readFileSync(join(dir, "provenance.txt"), "utf8"), /flatpak dropped: engine identity did not match the native release in run 42/);
  for (const verdict of ["false", ""]) {
    writeFileSync(join(dir, "provenance.txt"), baseProvenance);
    writeFileSync(join(dir, "flatpak-provenance.txt"), "flatpak abc  Ardia-1.0.0-linux-x64.flatpak\n");
    writeFileSync(join(dir, "flatpak-engine.txt"), matchingEngine);
    for (const suffix of ["", ".sha256"]) writeFileSync(join(dir, "Ardia-1.0.0-linux-x64.flatpak" + suffix), "stale");
    const result = spawnSync("bash", ["-c", finalize], {
      cwd: dir, env: { ...process.env, CPU: "x64", FLATPAK_INSTALL_OK: verdict, GITHUB_RUN_ID: "42", GITHUB_STEP_SUMMARY: join(dir, "summary") },
    });
    assert.equal(result.status, 0, result.stderr.toString());
    for (const suffix of ["", ".sha256"]) assert.equal(existsSync(join(dir, "Ardia-1.0.0-linux-x64.flatpak" + suffix)), false);
    assert.match(readFileSync(join(dir, "provenance.txt"), "utf8"), /flatpak dropped: it failed scripts\/linux\/flatpak-install-test.sh in run 42/);
    assert.match(readFileSync(join(dir, "summary"), "utf8"), /Flatpak is left out/);
  }
  rmSync(join(dir, "flatpak-provenance.txt"), { force: true });
  writeFileSync(join(dir, "provenance.txt"), baseProvenance);
  const missing = spawnSync("bash", ["-c", finalize], { cwd: dir, env: { ...process.env, GITHUB_RUN_ID: "43" } });
  assert.equal(missing.status, 0, missing.stderr.toString());
  assert.match(readFileSync(join(dir, "provenance.txt"), "utf8"), /flatpak dropped: Flatpak build failed in run 43/);
});

test("Linux verifies each recorded display independently and keeps both failure reports", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const { steps, strategy } = jobs["gpui-verify"];
  assert.deepEqual(jobs["gpui-verify-arm64"].strategy, strategy);
  assert.equal(strategy["fail-fast"], false);
  assert.deepEqual(strategy.matrix.include, [{ display: "X11", suffix: "" }, { display: "Wayland", suffix: "-wayland" }]);
  assert.equal(steps.find((step) => step.uses?.startsWith("actions/upload-artifact@")).with.name, "smoke-gpui-linux-${{ env.CPU }}${{ matrix.suffix }}${{ github.run_attempt != '1' && format('-attempt-{0}', github.run_attempt) || '' }}");
  const smoke = steps.find((step) => step.id === "smoke");
  assert.equal(smoke.env.SMOKE_DISPLAY, "${{ matrix.display }}");
  for (const { display } of strategy.matrix.include) {
    const dir = mkdtempSync(join(tmpdir(), "linux-smoke-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const summary = join(dir, "summary");
    mkdirSync(join(dir, "linux"));
    for (const ext of ["tar.xz", "AppImage"]) writeFileSync(join(dir, "linux", "Ardia-test-linux-x64." + ext), "");
    const mock = `
      sudo() { [[ $1 == chpasswd ]] && cat >/dev/null; }
      openssl() { echo fixture; }
      timeout() {
        if [[ "$*" == *reauth-check* ]]; then
          touch "$RUNNER_TEMP/reauth-started"
          if [[ "$*" == *AppImage* ]]; then
            touch "$RUNNER_TEMP/reauth-appimage-started"
            test -f "$RUNNER_TEMP/reauth-tar-done" || return 46
            return 44
          fi
          deadline=$((SECONDS + 1))
          until [[ -f "$RUNNER_TEMP/reauth-appimage-started" || $SECONDS -ge $deadline ]]; do sleep 0.01; done
          test ! -f "$RUNNER_TEMP/reauth-appimage-started" || return 47
          touch "$RUNNER_TEMP/reauth-tar-done"
          return 43
        fi
        if [[ "$SMOKE_DISPLAY" == X11 ]]; then
          until [[ -f "$RUNNER_TEMP/reauth-started" || $SECONDS -ge 4 ]]; do sleep 0.01; done
          test -f "$RUNNER_TEMP/reauth-started" || return 45
        fi
        echo "$HOME $XDG_RUNTIME_DIR $*"
        if [[ "$*" == *--wayland* ]]; then return 42; fi
        return 41
      }
    `;
    const result = spawnSync("bash", ["-c", mock + smoke.run], {
      encoding: "utf8", timeout: 10000,
      env: { ...process.env, RUNNER_TEMP: dir, GITHUB_STEP_SUMMARY: summary, VERSION: "test", CPU: "x64",
        SMOKE_DISPLAY: display, HAS_LOADER: "true", HAS_WAYLAND: "true", ENGINE_EXACT: "true", DRM_CHECK: "false" },
    });
    assert.equal(result.status, 1, result.stdout + result.stderr);
    const kind = display.toLowerCase();
    assert.ok(result.stdout.includes(`${dir}/${kind}-home ${dir}/${kind}-runtime`));
    assert.match(result.stdout, /--require-ubo .*--record/);
    const rows = [...readFileSync(summary, "utf8").matchAll(/\| ([\w-]+) \| \d+ \| (\d+) \|/g)];
    assert.deepEqual(rows.map((row) => row.slice(1)), display === "X11"
      ? [[kind, "41"], ["reauth-tar", "43"], ["reauth-appimage", "44"]] : [[kind, "42"]]);
  }
});

test("the Linux reauth check allows a dropped question only with an engine that lacks the #13236 fix", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const { run } = jobs["gpui-verify"].steps.find((step) => step.id === "smoke");
  const [snippet] = run.match(/^ *reauth_args=\(--package [\s\S]*?^ *fi$/m) ?? [];
  assert.ok(snippet, "the smoke step builds reauth_args");
  assert.match(run, /node scripts\/linux\/reauth-check\.mjs "\$\{reauth_args\[@\]\}"/);
  const source = "engine/ardiacore-linux/src/ardia/linux";
  assert.ok(existsSync(join(REPO, source, "ac_linux_password_check.h")));
  const checkout = jobs["gpui-verify"].steps.find((step) => step.with?.["sparse-checkout"]).with["sparse-checkout"];
  assert.ok(checkout.split("\n").includes("/engine/"));
  const allows = (exact, files) => {
    const dir = mkdtempSync(join(tmpdir(), "reauth-args-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    mkdirSync(join(dir, source), { recursive: true });
    for (const file of files) writeFileSync(join(dir, source, file), "");
    const result = spawnSync("bash", ["-c", `set -euo pipefail\n${snippet}\nprintf '%s\\n' "\${reauth_args[@]}"`], {
      cwd: dir, encoding: "utf8", env: { ...process.env, ENGINE_EXACT: exact, RUNNER_TEMP: dir, reauth_package: "a b.tar.xz", format: "tar" },
    });
    assert.equal(result.status, 0, result.stderr);
    const args = result.stdout.trim().split("\n");
    assert.deepEqual(args.slice(0, 4), ["--package", "a b.tar.xz", "--out", `${dir}/reauth/tar`]);
    return args.includes("--allow-lost-answer");
  };
  const unfixed = ["ac_linux_password_check.h"];
  const fixed = [...unfixed, "ac_linux_password_turn.h"];
  assert.equal(allows("false", unfixed), true, "an older engine, before the fix");
  assert.equal(allows("false", fixed), true, "an older engine under a commit with the fix");
  assert.equal(allows("true", unfixed), true, "this commit's engine, before the fix");
  assert.equal(allows("true", fixed), false, "this commit's engine, with the fix");
  assert.equal(allows("true", []), false, "a checkout without the engine sources proves nothing");
});

test("the engine fix for #13236 lands with the marker that ends the reauth check's gap", () => {
  const [, marker] = repoFile("scripts/linux/reauth-check.mjs").match(/^export const FIX_MARKER = "([^"]{20,})";$/m) ?? [];
  assert.ok(marker, "reauth-check.mjs names the fixed engine's marker");
  assert.equal(
    repoFile("engine/chromium/src/chrome/browser/ardia/ac_reauth_linux.cc").includes(marker),
    existsSync(join(REPO, "engine/ardiacore-linux/src/ardia/linux/ac_linux_password_turn.h")),
  );
});

function sparseSelection(t, checkout) {
  const dir = mkdtempSync(join(tmpdir(), "sparse-checkout-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return (id, paths) => {
    const rules = join(dir, id);
    assert.equal(checkout(id)["sparse-checkout-cone-mode"], false);
    writeFileSync(rules, checkout(id)["sparse-checkout"]);
    const result = spawnSync("git", ["sparse-checkout", "check-rules", "--no-cone", "--rules-file", rules], {
      cwd: REPO, input: paths.join("\n") + "\n", encoding: "utf8",
    });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim().split("\n");
  };
}

test("every Checks job that runs the root test selector checks out each module the selector imports", (t) => {
  const modules = [];
  const visit = (path) => {
    if (modules.includes(path)) return;
    modules.push(path);
    for (const [, spec] of repoFile(path).matchAll(/^import [^;]*?from "(\.\.?\/[^"]+)";$/gm)) visit(posix.normalize(posix.join(posix.dirname(path), spec)));
  };
  visit("scripts/ci/select-root-tests.mjs");
  assert.ok(modules.includes("scripts/lint-pipefail-readers.mjs"), modules.join(", "));
  const { jobs } = YAML.parse(workflow("checks.yml"));
  const runners = Object.entries(jobs).filter(([, job]) => job.steps?.some((step) => step.run?.includes("scripts/ci/select-root-tests.mjs")));
  assert.ok(runners.some(([id]) => id === "changes"), runners.map(([id]) => id).join(", "));
  const selected = sparseSelection(t, (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with);
  for (const [id, job] of runners) {
    const checkout = job.steps.find((step) => step.uses?.startsWith("actions/checkout@"))?.with;
    if (!checkout?.["sparse-checkout"]) continue;
    assert.deepEqual(selected(id, modules), modules, `${id} checks out the selector and everything it imports`);
  }
});

test("GPUI lint keeps the design diff base, pattern rules, workspace and embedded build inputs", (t) => {
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs.lint;
  const checkout = steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  assert.equal(checkout["fetch-depth"], 2);
  assert.equal(checkout["sparse-checkout-cone-mode"], false);
  const expansion = steps.find((step) => step.env?.GPUI_SOURCES);
  assert.match(expansion.run, /sparse-checkout set --cone --stdin/);
  assert.equal(steps.find((step) => step.run?.includes("gpui-checks.sh lint")).env.ARDIA_DESIGN_BASE, "HEAD^1");
  const dir = mkdtempSync(join(tmpdir(), "lint-sparse-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  assert.equal(spawnSync("git", ["init", "-q"], { cwd: dir }).status, 0);
  const configured = spawnSync("git", ["sparse-checkout", "set", "--cone", "--stdin"], {
    cwd: dir, input: expansion.env.GPUI_SOURCES, encoding: "utf8",
  });
  assert.equal(configured.status, 0, configured.stderr);
  const files = tracked();
  const checked = spawnSync("git", ["sparse-checkout", "check-rules"], {
    cwd: dir, input: files.join("\n") + "\n", encoding: "utf8",
  });
  assert.equal(checked.status, 0, checked.stderr);
  const { inputs } = embeddedInputs();
  const required = new Set(["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "clippy.toml", "rustfmt.toml", "sgconfig.yml",
    ...files.filter((path) => /^(crates|third_party|packages\/core-rs|scripts|tools\/lint-rules|\.github\/actions)\//.test(path)),
    ...inputs.flatMap((input) => input.reads)]);
  const kept = new Set(checked.stdout.trim().split("\n"));
  assert.deepEqual(files.filter((path) => required.has(path) && !kept.has(path)), []);
  assert.ok(![...kept].some((path) => /^apps\/(site|videos|iphone|phone)\//.test(path)));
});

test("Mac launch and smoke checkouts contain their harnesses without build or packaging sources", (t) => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const selected = sparseSelection(t, checkout);
  const shared = ["scripts/lib/releases.sh", "scripts/lib/launchservices.sh", "scripts/lib/control-start.mjs", "scripts/lib/instance.mjs", "scripts/lib/launchEnv.mjs", "scripts/lib/pid.mjs"];
  const launch = [...shared, "version.env", "scripts/release.sh", "scripts/lib/paths.sh", "scripts/release/lib.sh", "scripts/release/engine-checks.sh",
    "scripts/release/launch-check.sh", "scripts/release/artifact-entry-fetch.mjs", "scripts/release/gpui-premain-dylibs.mjs", "scripts/verify-packaged-features.mjs", relative(REPO, CHECK_CLIENT_SOURCE).replaceAll("\\", "/")];
  const smoke = [...shared, ".claude/skills", ".github/release/signing.sh", "scripts/ci/ensure-timeout.sh", "scripts/release/keychains.sh",
    "scripts/release/shipped-engine.py", "scripts/release/sparkle.sh", "packages/ardiacore/tests/fixtures/ext/manifest.json",
    ...tracked().filter((path) => path.startsWith(".agents/skills/release/scripts/"))];
  assert.equal(jobs["intel-launch"]["runs-on"], "blacksmith-6vcpu-macos-27");
  assert.deepEqual(selected("intel-launch", tracked()).sort(), launch.sort());
  for (const id of ["intel-launch", "gpui-smoke", "gpui-update-smoke"]) {
    assert.equal(checkout(id)["fetch-depth"], 1);
    assert.equal(checkout(id)["persist-credentials"], false);
    assert.match(jobs[id].steps[0].run, /git config --global checkout.workers 0/);
    const required = id === "intel-launch" ? launch : smoke;
    assert.deepEqual(selected(id, [...required, "scripts/build-gpui-macos.sh", "crates/ardia-app/src/main.rs", "scripts/dmg/background.tiff"]), required);
  }
});

test("Linux fixture shards keep all triggered inputs and join the Rust installer after setup and cache restore", (t) => {
  const text = workflow("linux-engine-fixtures.yml");
  const { steps } = YAML.parse(text).jobs.checks;
  const checkout = steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const selected = sparseSelection(t, () => checkout);
  const files = tracked();
  const kept = new Set(selected("checks", files));
  const triggers = triggerPaths(text, "pull_request").map(globPattern);
  assert.deepEqual(files.filter((path) => !kept.has(path) && triggers.some((pattern) => pattern.test(path))), []);
  for (const path of [".claude/skills", ".agents/skills/release/scripts/publish.sh", "scripts/security/hostile-inputs.mjs", "scripts/windows/engine/src/ardia/win/tab_calls.cc"]) assert.ok(kept.has(path), path);
  assert.ok(![...kept].some((path) => /^(third_party\/gpui|apps\/videos|apps\/site\/public\/release-videos)\//.test(path)));
  const start = steps.findIndex((step) => step.run?.includes("nohup bash ../../.github/actions/rust-env/toolchain.sh"));
  const build = steps.findIndex((step) => step.run?.includes("cargo build --locked -p ardia-ffi"));
  const setup = steps.find((step) => step.id === "linux-setup");
  assert.equal(setup.env.ARDIA_APT_OFFLINE, "1");
  assert.equal(setup.with["cache-key"], "debs-${{ steps.shard-needs.outputs.apt_bucket }}");
  assert.match(steps.find((step) => step.id === "shard-needs").run, /apt_bucket=.*6 \* 86400/);
  for (const id of ["linux-setup", "core-rs-cache"]) {
    const at = steps.findIndex((step) => step.id === id);
    assert.ok(start >= 0 && start < at && at < build, id);
  }
  assert.equal(steps[start].if, "steps.shard-needs.outputs.need_core_rs == 'true'");
  assert.equal(steps[start]["working-directory"], "packages/core-rs");
  assert.equal(steps[build].if, steps[start].if);
  const dir = mkdtempSync(join(tmpdir(), "fixture-rust-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const status of [null, "1", "0"]) {
    if (status !== null) writeFileSync(join(dir, "rust-toolchain.status"), status);
    const result = spawnSync("bash", ["-ec", "SECONDS=900\ncargo() { echo built; }\n" + steps[build].run], {
      cwd: REPO, env: { ...process.env, RUNNER_TEMP: dir, GITHUB_PATH: join(dir, "path") }, encoding: "utf8",
    });
    assert.equal(result.status, status === "0" ? 0 : 1);
    assert.equal(result.stdout.includes("built"), status === "0");
  }
});

test("GPUI Linux shards keep runtime source scans, harness manifests and fixtures without build inputs", (t) => {
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs["linux-test"];
  const checkout = steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const selected = sparseSelection(t, () => checkout);
  const files = tracked();
  const runtime = [
    ...files.filter((path) => /^(crates|third_party\/gpui)\/[^/]+\/Cargo\.toml$/.test(path)),
    ...files.filter((path) => /^crates\/[^/]+\/src\/.*\.rs$|^crates\/ardia-app\/tests\/.*\.rs$/.test(path)),
    ".github/actions/tune-runner/action.yml", "scripts/ci/tune-runner.sh", "scripts/ci/gpui-plan.py", "scripts/ci/gpui-tests.py",
    "scripts/linux/apt-install.sh", "scripts/linux/install.sh", "scripts/linux/package.py", "scripts/linux/linux_formats.py",
    "scripts/security/hostile-inputs.mjs", "crates/ardia-engine/tests/page_script.test.mjs", "crates/ardia-engine/src/page_script.js",
    "crates/ardia-app/tests/capture_target/target.test.mjs", "crates/ardia-app/src/control_ops/fixtures/challenge_dom.mjs",
    "crates/ardia-app/tests/fixtures_calendar.json", "crates/ardia-app/assets/capture/target.js", "crates/ardia-webkit/assets/webkit/page_media.js",
    "crates/ardia-state/src/live/fixtures/github.json", "crates/ardia-state/tests/fixtures/sync-js-interop.json",
    "crates/ardia-sync/src/store/fixtures/foreign-deviceless/sync-journal-1.nns", "crates/ardia-mobile-sync/tests/vectors/crypto.json",
    "third_party/gpui/gpui/examples/image/exif-orientation-rotate-180.jpg", "third_party/gpui/gpui_linux/src/linux/test-fonts.conf",
    "third_party/gpui/gpui/resources/fonts/ibm-plex-sans/IBMPlexSans-Regular.ttf", "third_party/gpui/gpui/resources/fonts/lilex/Lilex-Regular.ttf",
    "extras/plugins/kitchen-sink/plugin.json", "extras/plugins/opencode-sidechat/plugin.json", "extras/plugins/zen-tiling-shell/src/main.ts",
    "packages/ardiacore/ios/page_script.js", "packages/import/fixtures/csv/chrome-passwords.csv",
    "packages/sync/tests/fixtures/windows-interop/mac.json", "packages/sync/tests/fixtures/sync-vectors/expected.json",
  ];
  const build = ["Cargo.lock", "apps/browser/official-plugins.json", "scripts/agent/run", "crates/ardia-app/resources/app-icons/daylight.png",
    "third_party/gpui/gpui_wgpu/src/shaders.wgsl", ".github/workflows/gpui.yml", "packages/core-rs/Cargo.toml"];
  assert.deepEqual(selected("linux-test", [...runtime, ...build]), runtime);
});

test("portable Linux shards drop Mesa and Xvfb with their own offline dpkg cache hash", (t) => {
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs["linux-test"];
  const meta = steps.find((step) => step.id === "apt-meta");
  const packages = steps.find((step) => step.id === "packages");
  const start = steps.find((step) => step.name === "Start Linux runtime packages");
  const dir = mkdtempSync(join(tmpdir(), "gpui-packages-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const hashes = new Map();
  const fullHashes = new Map();
  for (const [os, crates, full] of [["true", "ardia-app", true], ["false", "ardia-app,gpui_linux", true], ["false", "ardia-app", false]]) {
    const output = join(dir, "output");
    const envFile = join(dir, "env");
    writeFileSync(output, "");
    writeFileSync(envFile, "");
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", meta.run], {
      env: { ...process.env, GITHUB_OUTPUT: output, GITHUB_ENV: envFile, GPUI_CRATES: crates, LINUX_OS: os },
    });
    assert.equal(result.status, 0, result.stderr.toString());
    const data = readFileSync(output, "utf8");
    const envText = readFileSync(envFile, "utf8");
    for (const pkg of ["mesa-vulkan-drivers", "xvfb", "xauth"]) {
      assert.equal(data.includes(pkg), full, `${os}/${crates}: ${pkg}`);
    }
    assert.doesNotMatch(envText, /ARDIA_APT_CACHE_EXTRA/);
    hashes.set(`${os}:${crates}`, data.match(/^hash=(.+)$/m)[1]);
    fullHashes.set(`${os}:${crates}`, data.match(/^full_hash=(.+)$/m)[1]);
  }
  assert.equal(hashes.get("true:ardia-app"), hashes.get("false:ardia-app,gpui_linux"));
  assert.notEqual(hashes.get("false:ardia-app"), hashes.get("true:ardia-app"));
  assert.equal(fullHashes.get("false:ardia-app"), hashes.get("true:ardia-app"));
  assert.equal(fullHashes.get("true:ardia-app"), hashes.get("true:ardia-app"));
  assert.equal(
    meta.env.CACHE_WRITER,
    "${{ matrix.shard == 1 && github.event_name == 'push' && github.ref == 'refs/heads/main' }}",
  );
  assert.equal(packages.with["restore-keys"], "${{ steps.apt-meta.outputs.restore_keys }}");
  for (const [writer, expectKeys] of [
    ["false", [
      `apt-v1-ubuntu-24.04-x86_64-gpui-runtime-debs-${hashes.get("false:ardia-app")}-`,
      `apt-v1-ubuntu-24.04-x86_64-gpui-runtime-debs-${hashes.get("true:ardia-app")}-`,
    ]],
    ["true", []],
  ]) {
    const output = join(dir, `output-${writer}`);
    const envFile = join(dir, `env-${writer}`);
    writeFileSync(output, "");
    writeFileSync(envFile, "");
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", meta.run], {
      env: {
        ...process.env,
        GITHUB_OUTPUT: output,
        GITHUB_ENV: envFile,
        GPUI_CRATES: "ardia-app",
        LINUX_OS: "false",
        CACHE_WRITER: writer,
      },
    });
    assert.equal(result.status, 0, result.stderr.toString());
    const data = readFileSync(output, "utf8");
    const block = data.match(/^restore_keys<<EOF\n([\s\S]*?)\nEOF$/m);
    const actual = block ? block[1].split("\n") : [];
    assert.deepEqual(actual, expectKeys, `writer=${writer}`);
  }
  assert.equal(
    start.env.ARDIA_APT_CACHE_EXTRA,
    "${{ (matrix.shard != 1 || github.event_name != 'push' || github.ref != 'refs/heads/main') && steps.apt-meta.outputs.hash != steps.apt-meta.outputs.full_hash && startsWith(steps.packages.outputs.cache-matched-key, format('apt-v1-ubuntu-24.04-x86_64-gpui-runtime-debs-{0}-', steps.apt-meta.outputs.full_hash)) && 'xvfb xauth mesa-vulkan-drivers' || '' }}",
  );
});

test("Windows shards overlap source checkout with artifact download and join before mapping paths", (t) => {
  const { windows: { steps }, "windows-build": build } = YAML.parse(workflow("gpui.yml")).jobs;
  const fast = (steps) => steps.find((step) => step.name === "Fast Git checkout").run;
  assert.equal(fast(steps), fast(build.steps));
  const checkout = steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  assert.deepEqual(checkout.with["sparse-checkout"].trim().split("\n"), ["/scripts/ci/gpui-plan.py", "/scripts/ci/gpui-tests.py"]);
  const start = steps.findIndex((step) => step.env?.WINDOWS_SOURCES);
  const download = steps.findIndex((step) => step.uses?.startsWith("actions/download-artifact@"));
  const finish = steps.findIndex((step) => step.name === "Finish Windows shard checkout");
  const map = steps.findIndex((step) => step.name?.startsWith("Map the build workspace"));
  assert.ok(steps.indexOf(checkout) < start && start < download && download < finish && finish < map);
  assert.ok(map < steps.findIndex((step) => step.name === "Tests and harnesses"));
  assert.match(steps[start].run, /sparse-checkout set --no-cone --stdin/);
  assert.match(steps[start].run, /timeout -k 5 55/);
  assert.equal(steps[start].run, build.steps.find((step) => step.env?.WINDOWS_SOURCES).run);
  assert.equal(steps[start].run, YAML.parse(workflow("gpui.yml")).jobs.macos.steps.find((step) => step.env?.GPUI_SOURCES).run);
  const dir = mkdtempSync(join(tmpdir(), "shard checkout "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const run = (script) => spawnSync("bash", ["-c", script], {
    cwd: dir, encoding: "utf8", timeout: 10000, env: { ...process.env, RUNNER_TEMP: dir, ...steps[start].env },
  });
  const failure = run(steps[start].run + "\n" + steps[finish].run);
  assert.equal(failure.status, 1, failure.stderr);
  assert.match(failure.stdout, /::error::Windows source checkout failed/);
  assert.equal(failure.stdout.match(/Sparse checkout attempt/g)?.length, 3);
  const setup = run(`
    set -e
    git init -q
    mkdir -p scripts/ci crates/ardia-app/src
    touch scripts/ci/gpui-{plan,tests}.py crates/ardia-app/src/main.rs Cargo.lock
    git add .
    git -c user.name=test -c user.email=test@example.com -c commit.gpgsign=false commit -qm fixture
    git sparse-checkout set --no-cone --stdin <<< "${checkout.with["sparse-checkout"]}"
    touch .git/index.lock .git/info/sparse-checkout.lock
  `);
  assert.equal(setup.status, 0, setup.stderr);
  assert.ok(!existsSync(join(dir, "crates/ardia-app/src/main.rs")));
  writeFileSync(join(dir, "git"), `#!/bin/bash
if [[ "$1" == sparse-checkout && ! -e retried ]]; then
  touch retried .git/index.lock .git/info/sparse-checkout.lock
  exit 142
fi
exec "$REAL_GIT" "$@"
`, { mode: 0o755 });
  const success = run('export REAL_GIT="$(command -v git)" PATH="$PWD:$PATH"\n' + steps[start].run + "\n" + steps[finish].run);
  assert.equal(success.status, 0, success.stdout + success.stderr);
  assert.match(success.stdout, /Sparse checkout attempt 1 failed \(142\)/);
  for (const path of ["scripts/ci/gpui-plan.py", "scripts/ci/gpui-tests.py", "crates/ardia-app/src/main.rs"]) {
    assert.ok(existsSync(join(dir, path)), path);
  }
  assert.ok(!existsSync(join(dir, "Cargo.lock")));
  rmSync(join(dir, "sources.status"));
  assert.match(run("SECONDS=300\n" + steps[finish].run).stdout, /::error::Windows source checkout timed out/);
});

test("GPUI Windows checks out compile inputs on the builder and selectors and runtime fixtures on shards", (t) => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const selected = sparseSelection(t, (id) => ({
    ...checkout(id), "sparse-checkout": (id === "windows" ? "" : checkout(id)["sparse-checkout"]) + jobs[id].steps.find((step) => step.env?.WINDOWS_SOURCES).env.WINDOWS_SOURCES,
  }));
  const files = tracked();
  const { inputs, members } = embeddedInputs();
  const sources = files.filter((path) => members.some((dir) => path === `${dir}/Cargo.toml` ||
    (path.endsWith(".rs") && (path.startsWith(`${dir}/src/`) || path.startsWith(`${dir}/tests/`)))));
  const shared = ["scripts/ci/gpui-plan.py", "scripts/ci/gpui-tests.py", "third_party/gpui/gpui_windows/src/shaders.hlsl"];
  const build = [
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "scripts/ci/gpui-cache-times.py", "scripts/ci/gpui-rustdoc.rs", "scripts/ci/rustup.sh",
    "scripts/ci/tune-runner.sh", ".github/actions/rust-env/toolchain.sh", ".github/actions/rust-env/windows-cache.sh", ".github/actions/rust-cache-save/action.yml",
    ".github/actions/tune-runner/action.yml", "crates/ardia-app/resources/app-icons/daylight.png", "packages/core-rs/Cargo.toml",
    "crates/ardia-app/swift/translate/ArdiaTranslate.swift", "crates/ardia-app-host/resources/app-host.manifest.xml",
  ];
  const runtime = [
    "packages/import/fixtures/csv/chrome-passwords.csv", "packages/sync/tests/fixtures/windows-interop/mac.json",
    "packages/sync/tests/fixtures/sync-vectors/expected.json", "packages/ardiacore/ios/page_script.js",
    "extras/plugins/kitchen-sink/plugin.json", "extras/plugins/zen-tiling-shell/src/main.ts", "scripts/security/hostile-inputs.mjs",
    "crates/ardia-app/tests/fixtures_calendar.json", "crates/ardia-app/assets/capture/target.js",
    "crates/ardia-webkit/assets/webkit/page_media.js", "third_party/gpui/gpui/examples/image/exif-orientation-rotate-180.jpg",
  ];
  const unrelated = ["assets/brand/icon.png", "apps/browser/src/probe.ts", "scripts/agent/run", ".github/workflows/gpui.yml"];
  const trackedPaths = new Set(files);
  const foreign = (path) => /^third_party\/gpui\/gpui_(apple|macos|linux|wgpu)\//.test(path);
  const embeds = inputs.filter((input) => !foreign(input.file)).flatMap((input) => input.reads).filter((path) => trackedPaths.has(path));
  const roots = sources.filter((path) => !foreign(path) || /\/(Cargo\.toml|src\/gpui_\w+\.rs|tests\/[^/]+\.rs)$/.test(path));
  const required = [...new Set([...shared, ...roots, ...build, ...embeds,
    "third_party/gpui/gpui_apple/src/fast/rounded_clip_shader.rs", "third_party/gpui/gpui_wgpu/src/gpui_wgpu.rs",
    "crates/ardia-app/resources/AppIcon.appiconset/icon_128x128_2x.png",
    "crates/ardia-app/resources/AppIcon.appiconset/icon_512x512_2x.png",
  ])];
  const excluded = files.filter((path) => (
    (foreign(path) && /\/(src|test-fonts|tests\/fonts)\//.test(path)) || path.includes("/resources/AppIcon.appiconset/")
  ) && !required.includes(path));
  assert.deepEqual(selected("windows-build", [...required, ...excluded, ...unrelated]), required);
  const selectors = sources.filter((path) => !path.startsWith("packages/") && !foreign(path));
  const tests = [...shared, ...selectors, ...runtime];
  assert.deepEqual(selected("windows", [...tests, ...build, ...unrelated]), tests);
});

test("desktop sparse checkout retries are bounded and preserve each job's failure policy", (t) => {
  const linux = YAML.parse(workflow("linux.yml")).jobs.identity.steps.find((step) => step.id === "engine-history").run;
  const windows = YAML.parse(workflow("windows.yml")).jobs["gpui-x64-build"].steps.find((step) => step.env?.WINDOWS_SOURCES);
  assert.match(linux, /timeout -k 5 60 git sparse-checkout add/);
  assert.match(windows.run, /taskkill\.exe[\s\S]+}, 60000\)/);
  for (const success of [1, 3, 4]) {
    const dir = mkdtempSync(join(tmpdir(), "checkout-retry-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const run = (script) => spawnSync("bash", ["-ec", script], {
      cwd: dir, encoding: "utf8", timeout: 10000,
      env: { ...process.env, ...windows.env, RUNNER_TEMP: dir, GITHUB_OUTPUT: join(dir, "output"), PATH: `${dir}:${process.env.PATH}` },
    });
    writeFileSync(join(dir, "git"), `#!/bin/bash\necho attempt >> calls\ncat >/dev/null\n[[ $(wc -l < calls) -eq ${success} ]] || exit 42\n`, { mode: 0o755 });
    const result = run(windows.run + "\nwait \"$!\"");
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(join(dir, "sources.status"), "utf8").trim(), success > 3 ? "42" : "0");
    assert.equal(readFileSync(join(dir, "calls"), "utf8"), "attempt\n".repeat(Math.min(success, 3)));
    const history = run(`timeout() {
      if [[ "$4" == git ]]; then echo attempt; (( ++attempts >= ${success} )); else echo history; fi
    }
    attempts=0
    ${linux}`);
    assert.equal(history.status, 0, history.stderr);
    assert.equal(history.stdout.match(/^attempt$/gm)?.length, Math.min(success, 3));
    if (success > 3) assert.match(history.stdout, /using per-job lookup/);
    else assert.equal(readFileSync(join(dir, "output"), "utf8"), "keys=history\n");
  }
});

test("Linux parallel checkout bounds slow transfers and stalled promisor connections", () => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  for (const id of ["gpui-x64", "gpui-arm64", "gpui-scripts", "gpui-verify", "gpui-verify-arm64", "gpui-install",
    "release-packages-x64", "release-packages-arm64", "release-flatpak-x64", "release-flatpak-arm64"]) {
    const { steps } = jobs[id];
    const checkout = steps.findIndex((step) => step.uses?.startsWith("actions/checkout@"));
    const setup = steps[checkout - 1];
    assert.equal(setup.name, "Parallel checkout", id);
    for (const setting of ["checkout.workers 0", "http.lowSpeedLimit 1000", "http.lowSpeedTime 30"]) {
      for (const scope of ["system", "global"]) assert.ok(setup.run.includes(`git config --${scope} ${setting}`), id);
    }
  }
});

test("Linux verify and install checkouts include engine key inputs, packaging, smoke and install suites", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const selected = sparseSelection(t, checkout);
  const inputs = [
    ".github/actions/tune-runner/action.yml", ".github/actions/ubo/action.yml", "scripts/ci/free-disk.sh", "scripts/ci/tune-runner.sh",
    "crates/ardia-app/resources/ubo.sh", "engine/engine-key.sh", "engine/patches/series.py", "packages/ardiacore/ios/page_script.js",
    "packages/core-rs/BUILD.gn", "apps/browser/assets/offline-game/index.html", "apps/browser/assets/offline-game-pipeline/build_assets.py",
    "packages/ardiacore/scripts/fetch-engine.sh", "packages/ardiacore/prebuilt-engines-linux.tsv",
    "engine/chromium/src/chrome/app/theme/chromium/product_logo_256.png", "apps/site/src/content/release-notes/0.1.0.md",
    "scripts/linux/apt-install.sh", "scripts/linux/build-gpui.sh", "scripts/linux/package.py", "scripts/linux/linux_formats.py",
    "scripts/linux/flathub/zypak-bus-wait.patch", "scripts/linux/rpm/test-repo-build.sh", "scripts/linux/install-test-deps.sh",
    "scripts/linux/deb-install-test.sh", "scripts/linux/rpm-install-test.sh", "scripts/linux/flatpak-install-test.sh", "scripts/linux/quit-hang-report.sh",
  ];
  for (const id of ["gpui-install", "gpui-verify", "gpui-verify-arm64"]) {
    assert.equal(checkout(id).filter, "blob:none");
    assert.equal(checkout(id)["fetch-depth"], 1);
    const required = [...inputs, "version.env", "apps/cli/install.sh", "engine/engine-key.py", "scripts/linux/fetch-engine.sh",
      "scripts/linux/runtime_files.py", "scripts/linux/wayland_dispatch_probe.py", "scripts/linux/glibc_baseline.py"];
    if (id !== "gpui-install") {
      const { env } = jobs[id].steps.find((step) => step.id === "runtime-start");
      assert.equal(env.ARDIA_APT_EATMYDATA, "1");
      assert.equal(env.ARDIA_APT_NO_DOCS, "1");
      required.push("packages/ardiacore/prebuilt-engines-linux-arm64.tsv", "scripts/linux/smoke-gpui.mjs",
        "scripts/linux/drm-check.mjs", "scripts/linux/widevine-check.html", "scripts/verify-packaged-features.mjs",
        "scripts/verify-packaged-features-client.c", "scripts/lib/instance.mjs", "scripts/lib/launchEnv.mjs", "scripts/lib/pid.mjs");
    }
    assert.deepEqual(selected(id, [...required, "crates/ardia-app/src/main.rs", "third_party/gpui/Cargo.toml"]), required);
  }
});

test("Linux deb installs use the weekly distro cache and prefetch both images while packaging", () => {
  const { steps } = YAML.parse(workflow("linux.yml")).jobs["gpui-install"];
  const restore = steps.find((step) => step.id === "distro-cache");
  assert.equal(restore.if, undefined);
  assert.equal(restore.with.path, "~/.cache/ardia-distro-${{ matrix.suite }}");
  const run = steps.find((step) => step.id === "install").run;
  assert.match(run, /deb\) pull_images=\(debian:13 ubuntu:24\.04\)[\s\S]*docker pull -q "\$img".* &[\s\S]*package\.py .* --deb /);
  assert.match(run, /export ARDIA_DEB_APT_CACHE_DIR="\$HOME\/\.cache\/ardia-distro-\$SUITE"\s+timeout .*deb-install-test\.sh .*\n\s+echo "tested=true" >> "\$GITHUB_OUTPUT"/);
  assert.match(steps.find((step) => step.id === "distro-packages").if, /steps\.install\.outputs\.tested == 'true' && steps\.distro-cache\.outputs\.cache-hit != 'true'/);
});

test("Windows configures Git through the environment and selects the newest working Node 24 for the runner", (t) => {
  const { env: gitEnv, jobs } = YAML.parse(workflow("windows.yml"));
  const dir = mkdtempSync(join(tmpdir(), "windows tools "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const tools = jobs["gpui-x64"].steps.find((step) => step.run?.includes("nohup bash node24.sh"));
  const select = jobs["gpui-x64"].steps.find((step) => step.id === "tools");
  assert.ok(tools);
  for (const id of ["gpui-x64", "gpui-x64-smoke", "gpui-arm64", "gpui-x64-build", "gpui-arm64-build"]) {
    const { steps } = jobs[id];
    const setup = steps.find((step) => step.run?.includes("GIT_CONFIG_COUNT=6"));
    assert.ok(setup && steps.indexOf(setup) < steps.findIndex((step) => step.uses?.startsWith("actions/checkout@")));
    assert.doesNotMatch(setup.run, /git config --(global|system)/);
    if (id === "gpui-x64" || id === "gpui-x64-smoke") {
      assert.equal(setup.run, tools.run);
      const finish = steps.findIndex((step) => step.id === "tools");
      assert.equal(steps[finish].run, select.run);
      const restore = steps.findIndex((step) => step.id === "engine-cache");
      assert.ok(restore > steps.indexOf(setup) && finish > restore);
      assert.ok(steps[finish + 1].uses.startsWith("actions/setup-node@"));
    } else assert.ok(tools.run.endsWith(setup.run));
  }
  for (const path of ["24.9.0/x64", "24.12.1/x64", "24.13.0/x64", "24.8.0/arm64", "25.0.0/x64"]) {
    const folder = join(dir, "node", path);
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, "node.exe"), `#!/bin/bash\nexit ${path.startsWith("24.13") ? 1 : 0}\n`, { mode: 0o755 });
  }
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "cygpath"), '#!/bin/bash\necho "$2"\n', { mode: 0o755 });
  const env = { RUNNER_TEMP: dir, RUNNER_TOOL_CACHE: dir, GITHUB_ENV: join(dir, "env"), GITHUB_OUTPUT: join(dir, "output"), GITHUB_PATH: join(dir, "path") };
  writeFileSync(join(dir, "node24.part"), "incomplete");
  const pending = spawnSync("bash", ["-eo", "pipefail", "-c", select.run], { env: { ...process.env, ...env }, timeout: 5000 });
  assert.equal(pending.status, 0, pending.error?.message);
  assert.ok(!existsSync(env.GITHUB_OUTPUT) && !existsSync(env.GITHUB_PATH));
  for (const [arch, onPath, expected] of [["X64", true, ""], ["X64", false, "24.12.1/x64"], ["ARM64", false, "24.8.0/arm64"], ["X86", false, ""]]) {
    for (const file of [env.GITHUB_ENV, env.GITHUB_OUTPUT, env.GITHUB_PATH]) writeFileSync(file, "");
    writeFileSync(join(bin, "node"), `#!/bin/bash\n${onPath}\n`, { mode: 0o755 });
    writeFileSync(join(dir, "node24.path"), "stale");
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", `${tools.run}\nwait "$!"\n${select.run}`], {
      encoding: "utf8", env: { ...process.env, ...env, RUNNER_ARCH: arch, PATH: `${bin}:${process.env.PATH}` },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(env.GITHUB_PATH, "utf8").trim(), expected && join(dir, "node", expected));
    assert.equal(readFileSync(env.GITHUB_OUTPUT, "utf8").trim(), onPath || expected ? "node24=true" : "");
    const settings = { ...gitEnv, ...Object.fromEntries(readFileSync(env.GITHUB_ENV, "utf8").trim().split("\n").map((line) => line.split("="))) };
    assert.deepEqual(Array.from({ length: Number(settings.GIT_CONFIG_COUNT) }, (_, i) => [settings[`GIT_CONFIG_KEY_${i}`], settings[`GIT_CONFIG_VALUE_${i}`]]),
      [["http.lowSpeedLimit", "1000"], ["http.lowSpeedTime", "30"], ["core.autocrlf", "false"], ["core.fscache", "true"], ["core.preloadindex", "true"], ["checkout.workers", "0"]]);
  }
});

test("Windows reuses only a nonempty exact verifier hit and retains the Cargo fallback on both architectures", (t) => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  for (const cpu of ["x64", "arm64"]) {
    const { env, steps } = jobs[`gpui-${cpu}-build`];
    const find = (id) => steps.find((step) => step.id === id);
    const restore = find("verifier");
    const check = find("check-verifier");
    const fallback = find("verify-cache");
    const build = find("build");
    assert.ok(steps.indexOf(restore) > steps.findIndex((step) => step.run?.includes("gpui-cache-times.py restore")));
    assert.match(restore.uses, /^actions\/cache\/restore@/);
    assert.equal(restore.with["restore-keys"], undefined);
    for (const input of ["env.SLUG", "env.TARGET", "scripts/windows/update-verify.ps1", ...[
      "rust-toolchain.toml", "Cargo.lock", "Cargo.toml", "crates/ardia-crypto/**", "crates/ardia-update-core/**", "crates/ardia-update-verify/**",
    ].map((path) => "packages/core-rs/" + path)]) assert.ok(restore.with.key.includes(input), input);
    assert.match(check.if, /steps.verifier.outputs.cache-hit == 'true'/);
    assert.match(fallback.if, /steps.check-verifier.outputs.ready != 'true'/);
    assert.equal(build.env.VERIFIER_READY, "${{ steps.check-verifier.outputs.ready }}");
    const save = steps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.path === restore.with.path);
    assert.equal(save.with.key, "${{ steps.verifier.outputs.cache-primary-key }}");
    assert.match(save.if, /steps.verifier.outputs.cache-hit != 'true'/);
    for (const event of ["push", "workflow_dispatch", "workflow_call"]) assert.ok(save.if.includes(`github.event_name == '${event}'`));
    assert.deepEqual(restore.with.path.trim().split("\n"), [
      "${{ runner.temp }}/win-verify/ardia-update-verify.exe", "${{ runner.temp }}/win-verify/ardia_update_verify.pdb",
    ]);
    assert.match(restore.with.key, /^gpui-win-verifier-v2-/);
    for (const [cached, cachedPdb, cachedMatches] of [[null, null, true], ["", "symbols", true], ["cached", null, true], ["cached", "stale", false], ["cached", "symbols", true]]) {
      const dir = mkdtempSync(join(tmpdir(), "windows verifier "));
      t.after(() => rmSync(dir, { recursive: true, force: true }));
      const [binary, pdb] = restore.with.path.trim().split("\n").map((path) => path.replace("${{ runner.temp }}", dir));
      mkdirSync(dirname(binary), { recursive: true });
      if (cached !== null) writeFileSync(binary, cached);
      if (cachedPdb !== null) writeFileSync(pdb, cachedPdb);
      const reused = Boolean(cached) && cachedPdb !== null && cachedMatches;
      const stub = `
        cargo() {
          [[ \${CARGO_PROFILE_CI_PACKAGE_STRIP:-} == none ]] || return 44
          mkdir -p "target/$TARGET/$APP_PROFILE"
          echo host > "target/$TARGET/$APP_PROFILE/ardia_app_host.dll"
          echo symbols > "target/$TARGET/$APP_PROFILE/ardia_app_host.pdb"
        }
        node() {
          [[ $1 == scripts/windows/app-symbols.mjs && $2 == check ]] || return 43
          shift 2
          (( $# >= 2 && $# % 2 == 0 )) || return 43
          while (( $# >= 2 )); do
            case "$1|$2" in
              "$RUNNER_TEMP/win-bins/ardia_app_host.dll|$RUNNER_TEMP/win-bins/ardia_app_host.pdb") echo checked > "$RUNNER_TEMP/symbols-checked" ;;
              "$RUNNER_TEMP/win-bins/ardia-update-verify.exe|$RUNNER_TEMP/win-bins/ardia_update_verify.pdb") echo checked > "$RUNNER_TEMP/verifier-symbols-checked" ;;
              "$RUNNER_TEMP/win-verify/ardia-update-verify.exe|$RUNNER_TEMP/win-verify/ardia_update_verify.pdb") [[ $(<"$2") != stale ]] || return 1 ;;
              *) return 43 ;;
            esac
            shift 2
          done
        }
        pwsh() {
          [[ $3 == scripts/windows/update-verify.ps1 && $5 == "$SLUG" && $6 == -Out ]] || return 42
          echo built > "$7/ardia-update-verify.exe"
          echo built > "$7/ardia_update_verify.pdb"
        }
        touch "$GITHUB_OUTPUT"
        ${check.run}
        VERIFIER_READY=$(sed -n 's/^ready=//p' "$GITHUB_OUTPUT")
      `;
      const result = spawnSync("bash", ["-eo", "pipefail", "-c", stub + build.run], {
        cwd: dir, encoding: "utf8", env: { ...process.env, ...env, APP_PROFILE: "ci-package", RUNNER_TEMP: dir,
          GITHUB_OUTPUT: join(dir, "output"), GITHUB_STEP_SUMMARY: join(dir, "summary") },
      });
      assert.equal(result.status, 0, result.stdout + result.stderr);
      assert.equal(readFileSync(join(dir, "win-bins/ardia-update-verify.exe"), "utf8").trim(), reused ? cached : "built");
      assert.equal(readFileSync(join(dir, "win-bins/ardia_update_verify.pdb"), "utf8").trim(), reused ? cachedPdb : "built");
      assert.equal(existsSync(join(dir, "win-build/verify.log")), !reused);
      assert.ok(existsSync(join(dir, "verifier-symbols-checked")));
      assert.ok(existsSync(join(dir, "win-bins/ardia_app_host.dll")));
      assert.ok(existsSync(join(dir, "win-bins/ardia_app_host.pdb")));
      assert.ok(existsSync(join(dir, "symbols-checked")));
    }
  }
});

test("Windows x64 package and smoke extract both compressed binaries before assembly", (t) => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  const build = jobs["gpui-x64-build"].steps;
  const artifact = (steps) => steps.findIndex((step) => step.with?.name === "windows-x64-bins");
  const upload = artifact(build);
  const dir = mkdtempSync(join(tmpdir(), "windows binaries "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "win-bins"));
  const checkZstd = (step, args) => {
    const stub = `
      PATH=/missing
      choco() {
        [[ "$*" == "install -y zstandard --no-progress" ]] || return 1
        zstd() { echo "$*"; }
      }
    `;
    const result = spawnSync("bash", ["-ec", stub + step.run], {
      encoding: "utf8", env: { ...process.env, RUNNER_TEMP: dir },
    });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), args);
  };
  assert.equal(build[upload].with.path, "${{ runner.temp }}/win-bins/*.zst");
  assert.equal(build[upload].with["compression-level"], 0);
  checkZstd(build[upload - 1], "-T0 -1 ardia_app_host.dll ardia_app_host.pdb ardia-update-verify.exe ardia_update_verify.pdb");
  for (const id of ["gpui-x64", "gpui-x64-smoke"]) {
    const { steps } = jobs[id];
    const download = artifact(steps);
    assert.equal(steps[download].with.path, "${{ runner.temp }}/win-bins");
    assert.equal(steps[download + 1].if, steps[download].if);
    checkZstd(steps[download + 1], "-d ardia_app_host.dll.zst ardia_app_host.pdb.zst ardia-update-verify.exe.zst ardia_update_verify.pdb.zst");
    assert.ok(download + 1 < steps.findIndex((step) => step.id === "assemble"));
  }
  const armBuild = jobs["gpui-arm64-build"].steps;
  const armUpload = armBuild.findIndex((step) => step.with?.name === "windows-arm64-bins");
  assert.deepEqual(armBuild[armUpload].with.path.trim().split("\n"), [
    "${{ runner.temp }}/win-bins/*.zst", "${{ runner.temp }}/win-bins/vc-redist",
  ]);
  assert.equal(armBuild[armUpload].with["compression-level"], 0);
  checkZstd(armBuild[armUpload - 1], "-T0 -1 ardia_app_host.dll ardia_app_host.pdb ardia-update-verify.exe ardia_update_verify.pdb");
  const armPackage = jobs["gpui-arm64"].steps;
  const armDownload = armPackage.findIndex((step) => step.with?.name === "windows-arm64-bins");
  assert.equal(armPackage[armDownload].with.path, "${{ runner.temp }}/win-bins");
  assert.equal(armPackage[armDownload + 1].if, armPackage[armDownload].if);
  checkZstd(armPackage[armDownload + 1], "-d ardia_app_host.dll.zst ardia_app_host.pdb.zst ardia-update-verify.exe.zst ardia_update_verify.pdb.zst");
  assert.ok(armDownload + 1 < armPackage.findIndex((step) => step.id === "assemble"));
});

test("Windows sparse checkouts keep build inputs separate from packaging and smoke inputs", (t) => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const expansion = (id) => jobs[id].steps.find((step) => step.env?.WINDOWS_SOURCES);
  const selected = sparseSelection(t, (id) => ({
    ...checkout(id), "sparse-checkout": checkout(id)["sparse-checkout"] + (expansion(id)?.env.WINDOWS_SOURCES ?? ""),
  }));
  assert.deepEqual(checkout("gpui-arm64-build"), checkout("gpui-x64-build"));
  assert.deepEqual(expansion("gpui-arm64-build"), expansion("gpui-x64-build"));
  for (const id of ["gpui-arm64", "gpui-x64-smoke"]) assert.deepEqual(checkout(id), checkout("gpui-x64"));
  const build = [
    "Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "packages/core-rs/Cargo.toml",
    ...tracked().filter((path) => /^(crates|third_party\/gpui|packages\/core-rs\/crates)\/[^/]+\/(Cargo\.toml|build\.rs|src\/(lib|main|gpui_\w+)\.rs)$/.test(path)),
    ".github/actions/rust-env/windows-cache.sh", "scripts/ci/rustup.sh", "scripts/ci/gpui-cache-times.py", "scripts/ci/gpui-tests.py", "scripts/windows/vc-runtime.ps1",
    "scripts/windows/pe-imports.ps1", "scripts/windows/update-verify.ps1", "apps/browser/official-plugins.json",
    "packages/core/src/tlds.ts", "packages/core/src/bangList.json", "crates/ardia-app-host/resources/app-host.rc",
    "crates/ardia-app/resources/app-icons/daylight.png", "crates/ardia-app/resources/AppIcon.appiconset/icon_128x128_2x.png",
    "engine/chromium/src/chrome/browser/ardia/subdir/service.cc", "engine/ardiacore/src/ardia/core/service.mm",
  ];
  const packaging = [
    "scripts/windows/installer/Ardia.iss", "scripts/windows/engine/inputs/Ardia.ico", "scripts/windows/engine/prebuilt.json",
    "scripts/windows/installer-check.ps1", "scripts/lib/pid.mjs", "scripts/lib/launchEnv.mjs",
    "scripts/windows/windows-update.pem", "scripts/verify-packaged-features.mjs", "scripts/lib/instance.mjs",
    "crates/ardia-app/resources/ubo.sh", "crates/ardia-app/resources/extensions/ublock-lite-settings/manifest.json",
  ];
  const excluded = [
    "packages/core-rs/crates/ardia-sync-vectors/tests/foundation-base64.json", "third_party/gpui/gpui_linux/tests/fonts/Han.ttf",
    "third_party/gpui/gpui/src/fast/tests/layers_lists.rs", "third_party/gpui/gpui_apple/test-fonts/sbix-test/SbixTest.ttf",
    "apps/browser/src/probe.ts", "crates/ardia-app/src/adopt/tests.rs", "crates/ardia-mobile-sync/src/probe.rs",
    "crates/ardia-app/src/keep_on_top_tests.rs", "crates/ardia-ui/src/tests/config_matrix.rs", "packages/core-rs/tests/probe.rs",
    ...["macos", "linux", "apple", "wgpu"].map((platform) => `third_party/gpui/gpui_${platform}/src/fast/probe.rs`),
  ];
  assert.deepEqual(selected("gpui-x64-build", [...build, ...packaging, ...excluded]), build);
  assert.deepEqual(selected("gpui-x64", [...packaging, "crates/ardia-app/src/main.rs", "scripts/ci/gpui-plan.py"]), packaging);
});

const TARGET_DIRS = { test: "tests", bench: "benches", example: "examples", bin: "src/bin" };
const tomlString = (body, key) => body.match(new RegExp(`^${key}\\s*=\\s*["']([^"']+)["']`, "m"))?.[1];

function cargoWorkspaces(files) {
  const manifests = new Set(files.filter((path) => path === "Cargo.toml" || path.endsWith("/Cargo.toml")));
  return [...manifests].flatMap((manifest) => {
    const text = repoFile(manifest);
    if (!/^\[workspace\]/m.test(text)) return [];
    const root = posix.dirname(manifest);
    const list = (key) => (text.match(new RegExp(`^${key}\\s*=\\s*\\[([^\\]]*)\\]`, "m"))?.[1].match(/"[^"]+"/g) ?? [])
      .map((entry) => posix.join(root, entry.slice(1, -1)));
    const excluded = new Set(list("exclude"));
    const members = list("members").flatMap((pattern) => pattern.includes("*")
      ? globSync(pattern, { cwd: REPO }).map((dir) => dir.split("\\").join("/")).sort()
      : [pattern]).filter((dir) => manifests.has(`${dir}/Cargo.toml`) && !excluded.has(dir));
    if (/^\[package\]/m.test(text)) members.unshift(root);
    return [{ manifest, members }];
  });
}

function explicitCargoTargets(dir, trackedPaths) {
  const text = repoFile(posix.join(dir, "Cargo.toml"));
  const pkg = tomlString(text.match(/^\[package\]\n((?:(?!\[).*\n?)*)/m)?.[1] ?? "", "name");
  return [...text.matchAll(/^\[\[(test|bench|example|bin)\]\]\n((?:(?!\[).*\n?)*)/gm)].map(([, kind, body]) => {
    const name = tomlString(body, "name");
    const path = tomlString(body, "path");
    const candidates = path ? [path] : [`${TARGET_DIRS[kind]}/${name}.rs`, `${TARGET_DIRS[kind]}/${name}/main.rs`, ...(kind === "bin" && name === pkg ? ["src/main.rs"] : [])];
    const entry = candidates.map((candidate) => posix.normalize(posix.join(dir, candidate))).find((candidate) => trackedPaths.has(candidate));
    return { dir, kind, name, entry: entry ?? posix.join(dir, candidates[0]) };
  });
}

function sparseSelections(jobId, job) {
  let rules = null;
  let cone = true;
  for (const step of job.steps ?? []) {
    if (step.uses?.startsWith("actions/checkout@") && step.with?.["sparse-checkout"]) {
      rules = step.with["sparse-checkout"];
      cone = step.with["sparse-checkout-cone-mode"] !== false;
    }
    if (step.env?.RELEASE_SOURCES) {
      rules = step.env.RELEASE_SOURCES;
      cone = false;
    } else if (step.env?.GPUI_SOURCES) {
      rules = step.env.GPUI_SOURCES;
      cone = true;
    } else if (step.env?.WINDOWS_SOURCES) {
      const appends = /sparse-checkout", "add"|sparse-checkout add/.test(step.run) &&
        (!/sparse-checkout set/.test(step.run) || step.run.includes(`== ${jobId} ]]`));
      rules = (appends && rules ? `${rules.trimEnd()}\n` : "") + step.env.WINDOWS_SOURCES;
      cone = false;
    }
  }
  return rules && { rules, cone };
}

test("every sparse checkout that loads a Cargo workspace keeps each explicit Cargo target's entry file", (t) => {
  const files = tracked();
  const trackedPaths = new Set(files);
  const workspaces = cargoWorkspaces(files).map((workspace) => ({
    ...workspace, targets: workspace.members.flatMap((dir) => explicitCargoTargets(dir, trackedPaths)),
  }));
  const targets = workspaces.flatMap((workspace) => workspace.targets);
  assert.ok(targets.some((target) => target.entry === "crates/ardia-ui/tests/shots/main.rs" && target.name === "shots"));
  assert.deepEqual(targets.filter((target) => !trackedPaths.has(target.entry)).map((target) => target.entry), []);
  const dir = mkdtempSync(join(tmpdir(), "cargo-targets-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const probe = [...new Set(workspaces.flatMap((workspace) => [
    workspace.manifest, ...workspace.members.map((member) => `${member}/Cargo.toml`), ...workspace.targets.map((target) => target.entry),
  ]))];
  const loaded = [];
  const missing = [];
  for (const file of readdirSync(join(REPO, ".github/workflows")).filter((name) => /\.ya?ml$/.test(name)).sort()) {
    for (const [id, job] of Object.entries(YAML.parse(workflow(file))?.jobs ?? {})) {
      const sparse = sparseSelections(id, job);
      if (!sparse) continue;
      const rulesFile = join(dir, `${file}-${id}`);
      writeFileSync(rulesFile, sparse.rules);
      const result = spawnSync("git", ["sparse-checkout", "check-rules", sparse.cone ? "--cone" : "--no-cone", "--rules-file", rulesFile], {
        cwd: REPO, input: probe.join("\n") + "\n", encoding: "utf8",
      });
      assert.equal(result.status, 0, result.stderr);
      const selected = new Set(result.stdout.split("\n"));
      if (file === "gpui.yml" && id === "plan") {
        const root = workspaces.find((workspace) => workspace.manifest === "Cargo.toml");
        for (const manifest of [root.manifest, ...root.members.map((member) => `${member}/Cargo.toml`)]) {
          assert.ok(selected.has(manifest), `gpui.yml plan selects ${manifest}`);
        }
        assert.doesNotMatch(JSON.stringify(job.steps), /rust-env|rustup|cargo /);
        continue;
      }
      for (const workspace of workspaces) {
        if (![workspace.manifest, ...workspace.members.map((member) => `${member}/Cargo.toml`)].every((path) => selected.has(path))) continue;
        loaded.push(`${file} ${id}`);
        for (const target of workspace.targets) {
          if (!selected.has(target.entry)) missing.push(`${file} ${id}: ${target.dir} [[${target.kind}]] ${target.name} -> ${target.entry}`);
        }
      }
    }
  }
  for (const job of ["linux.yml gpui-x64", "linux.yml gpui-arm64", "windows.yml gpui-x64-build", "windows.yml gpui-arm64-build", "gpui.yml windows-build", "gpui.yml macos", "release.yml build"]) {
    assert.ok(loaded.includes(job), `${job} loads the Cargo workspace from its sparse checkout`);
  }
  assert.deepEqual(missing, []);
});

test("desktop builds expand sources during setup and join before reusing timestamps", (t) => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  const desktop = YAML.parse(workflow("gpui.yml")).jobs;
  const { macos, "macos-lint": lint, "windows-build": gpui } = desktop;
  const packages = YAML.parse(workflow("linux.yml")).jobs;
  const pack = packages["gpui-x64"];
  assert.deepEqual(pack.steps, packages["gpui-arm64"].steps);
  const linux = [desktop.linux, desktop.lint, desktop["windows-lint"], pack];
  for (const job of [jobs["gpui-x64-build"], jobs["gpui-arm64-build"], gpui, macos, lint, ...linux]) {
    const { steps } = job;
    const start = steps.findIndex((step) => step.env?.WINDOWS_SOURCES || step.env?.GPUI_SOURCES);
    const restore = steps.findIndex((step) => step.id === "env" || step.name === "Prepare sticky disk, dev packages and Rust toolchains");
    const finish = steps.findIndex((step) => step.run?.includes("gpui-cache-times.py restore"));
    const build = steps.findIndex((step) => ["Build binaries", "Build and archive Linux tests", "Rustfmt, pattern lint, and Clippy", "Check workspace"].includes(step.name)
      || step.name === "Native tests" || step.name === "macOS Clippy" || step.id === "verify-cache" || step.run?.includes("gpui-tests.py windows-build"));
    assert.ok(start >= 0 && start < restore && restore < finish && finish < build);
    if (job !== pack) assert.equal(steps[restore].with.restore_times, "false");
    assert.equal(steps[finish].if, steps[start].if);
    if (job === macos || job === lint) {
      const check = steps.findIndex((step) => step.run?.includes("metal-inputs.py cached"));
      assert.ok(finish < check && check < build);
      assert.equal(steps[restore].with.metal, "if-needed");
      assert.equal(steps[check].env.XCODE, "${{ steps.env.outputs.xcode_build }}");
      assert.equal(steps[check].env.METAL_STAMP, "${{ steps.env.outputs.metal_stamp }}");
      const save = steps.find((step) => step.uses === "./.github/actions/rust-cache-save");
      assert.equal(save.with.metal_stamp, steps[check].env.METAL_STAMP);
      assert.equal(save.with.xcode_build, steps[check].env.XCODE);
      assert.match(steps[check].run, /then\s+scripts\/ci\/metal-toolchain\.sh/);
    }
    if (job === jobs["gpui-arm64-build"]) continue;
    if (job === gpui) {
      const fast = steps.find((step) => step.name === "Fast Git checkout");
      assert.doesNotMatch(fast.run, /git config/);
      assert.match(fast.run, /GIT_CONFIG_COUNT=6/);
      assert.ok(steps.slice(restore + 1, finish).some((step) => step.uses?.startsWith("actions/setup-python@")));
    }
    const dir = mkdtempSync(join(tmpdir(), "sparse checkout "));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const run = (cmd, args, options = {}) => {
      const result = spawnSync(cmd, args, {
        encoding: "utf8", cwd: dir, timeout: 10000,
        env: { ...process.env, ...steps[start].env, RUNNER_TEMP: dir, CARGO_TARGET_DIR: job.env?.CARGO_TARGET_DIR, STICKY_ROOT: dir, GITHUB_SHA: "example", GITHUB_JOB: job === gpui ? "windows-build" : "" }, ...options,
      });
      assert.equal(result.status, 0, result.error?.message ?? result.stdout + result.stderr);
    };
    run("git", ["init", "-q"]);
    const source = "crates/ardia-app/src/main.rs";
    const bootstrap = ["Cargo.lock", "scripts/ci/gpui-cache-times.py"];
    if (linux.includes(job)) {
      const mount = steps.findIndex((step) => step.id === "sticky_reader");
      assert.ok(start < mount && mount < restore);
      if (job === pack) {
        bootstrap.push("packages/core-rs/rust-toolchain.toml");
        assert.ok(steps[finish].run.includes('"$STICKY_ROOT/target-zigbuild"'));
        assert.ok(steps[finish].run.includes('"$app_target/gpui-source-times-release.json"'));
        assert.ok(steps[finish].run.includes('python3 -I scripts/ci/gpui-cache-times.py restore "$GITHUB_SHA" "$times_file"'));
      } else {
        assert.equal(steps[restore].with.times_file, job.env.CARGO_TARGET_DIR + "/gpui-source-times.json");
        assert.ok(steps[finish].run.includes('python3 -I scripts/ci/gpui-cache-times.py restore "$GITHUB_SHA" "$CARGO_TARGET_DIR/gpui-source-times.json"'));
        bootstrap.push("scripts/ci/gpui-linux-dev-packages.sh");
      }
      bootstrap.push("scripts/linux/apt-install.sh", "scripts/ci/free-disk.sh", "scripts/ci/gpui-linux-sticky.sh", "scripts/ci/gpui-tests.py");
    }
    if (steps[start].env.GPUI_SOURCES) {
      if (job !== pack) bootstrap.push(".github/actions/rust-env/action.yml", ".github/actions/rust-env/toolchain.sh");
      bootstrap.push("Cargo.toml", "rust-toolchain.toml", ".github/actions/tune-runner/action.yml",
        "scripts/ci/rustup.sh", "scripts/ci/tune-runner.sh");
      if (!linux.includes(job)) bootstrap.push("scripts/ci/metal-inputs.py", "scripts/ci/metal-toolchain.sh", "scripts/ci/xcode-cache-build.sh");
    }
    const binaries = job === pack ? ["scripts/lib/cargo-path.sh", "scripts/linux/build-gpui.sh", "scripts/linux/update-verify.sh",
      "packages/core-rs/Cargo.toml", "apps/browser/official-plugins.json", "packages/core/src/tlds.ts",
      "engine/chromium/src/chrome/browser/ardia/service.cc", "engine/ardiacore-desktop/src/ardia/desktop/renderer/favicon_links.js"] : [];
    for (const path of [source, ...bootstrap, ...binaries, "version.env", "apps/phone/probe", "engine/ardiacore/probe"]) {
      mkdirSync(dirname(join(dir, path)), { recursive: true });
      writeFileSync(join(dir, path), path);
    }
    run("git", ["add", "."]);
    run("git", ["-c", "user.name=test", "-c", "user.email=test@example.com", "-c", "commit.gpgsign=false", "commit", "-qm", "fixture"]);
    const checkout = steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
    assert.equal(checkout["sparse-checkout-cone-mode"], false);
    const rules = checkout["sparse-checkout"];
    run("git", ["sparse-checkout", "set", "--no-cone", "--stdin"], { input: rules });
    for (const path of bootstrap) assert.ok(existsSync(join(dir, path)), path);
    assert.ok(!existsSync(join(dir, source)));
    run("bash", ["-c", steps[start].run]);
    const finishScript = `${steps[start].env.GPUI_SOURCES ? "python3" : "python"}() { test -f ${source} && echo restored > restored; }\n${steps[finish].run}`;
    run("bash", ["-c", finishScript]);
    assert.ok(existsSync(join(dir, "restored")));
    for (const path of binaries) assert.ok(existsSync(join(dir, path)), path);
    if (steps[start].env.GPUI_SOURCES) {
      assert.ok(existsSync(join(dir, "version.env")));
      assert.ok(existsSync(join(dir, "engine/ardiacore/probe")));
      assert.ok(!existsSync(join(dir, "apps/phone/probe")));
    }
    rmSync(join(dir, "restored"));
    writeFileSync(join(dir, "sources.status"), "42\n");
    run("bash", ["-c", `if ( ${finishScript} ); then exit 1; fi`]);
    assert.ok(!existsSync(join(dir, "restored")));
    rmSync(join(dir, "sources.status"));
    run("bash", ["-c", `SECONDS=300; if ( ${finishScript} ); then exit 1; fi`]);
    assert.ok(!existsSync(join(dir, "restored")));
  }
});

test("Windows starts Peek after smoke navigation, joins both processes and reports both failures", (t) => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  const smoke = (job) => jobs[job].steps.find((step) => step.name === "Smoke test and Peek clicks");
  const { run } = smoke("gpui-x64-smoke");
  assert.equal(smoke("gpui-x64").run, run);
  const script = repoFile("scripts/windows/smoke-gpui.ps1");
  assert.match(script, /ARDIA_BACKGROUND"\] = "1"[\s\S]*if \(-not \$loadedTab\)[\s\S]*WriteAllText\(\$ReadyFile[\s\S]*& node @featureArgs/);
  for (const [smokeCode, peekCode] of [[0, 0], [0, 42], [17, 0], [17, 42]]) {
    const dir = mkdtempSync(join(tmpdir(), "windows smoke "));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const summary = join(dir, "summary");
    const stub = `
      pwsh() {
        [[ $4 == -App && $6 == -Out ]] || return 88
        mkdir -p "$7"
        name=\${7##*/}
        echo "$name" > "$7/$name.md"
        if [[ $3 == scripts/windows/smoke-gpui.ps1 ]]; then
          [[ $8 == -ExpectedVersion && $9 == 1.2.3 && \${10} == -ReadyFile ]] || return 89
          if [[ $SMOKE_CODE == 17 && $PEEK_CODE == 0 ]]; then return 17; fi
          touch "\${11}"
          read -r -t 5 < signal || return 90
          return "$SMOKE_CODE"
        fi
        [[ $3 == scripts/windows/peek-clicks-gpui.ps1 ]] || return 91
        if [[ $SMOKE_CODE != 17 || $PEEK_CODE != 0 ]]; then
          [[ -f smoke.ready ]] || return 92
          echo started > signal
        fi
        return "$PEEK_CODE"
      }
      mkfifo signal
    `;
    const result = spawnSync("bash", ["-c", stub + run], {
      encoding: "utf8", cwd: dir, timeout: 10000,
      env: { ...process.env, RUNNER_TEMP: dir, GITHUB_STEP_SUMMARY: summary, VERSION: "1.2.3", SMOKE_CODE: smokeCode, PEEK_CODE: peekCode },
    });
    assert.equal(result.status, smokeCode || peekCode ? 1 : 0, result.error?.message ?? result.stdout + result.stderr);
    assert.ok(result.stdout.includes(`smoke-gpui (exit ${smokeCode})`), result.stdout);
    assert.ok(result.stdout.includes(`peek-clicks (exit ${peekCode})`), result.stdout);
    assert.equal(readFileSync(summary, "utf8"), "smoke-gpui\npeek-clicks\n");
  }
});

test("macOS Cargo saves use fast zstd and keep long-distance frames for gpui-macos-v3", (t) => {
  const { steps } = YAML.parse(repoFile(".github/actions/rust-cache-save/action.yml")).runs;
  const save = steps.findIndex((step) => step.uses?.startsWith("actions/cache/save@"));
  const setup = steps[save - 1];
  assert.equal(setup.if, "runner.os == 'macOS' && inputs.save == 'true'");
  assert.equal(steps[save + 1].if, "always() && runner.os == 'macOS' && inputs.save == 'true'");
  const temp = mkdtempSync(join(tmpdir(), "gpui-macos-save-"));
  t.after(() => rmSync(temp, { recursive: true, force: true }));
  const dir = join(temp, "workspace");
  mkdirSync(dir);
  const env = { ...process.env, GITHUB_PATH: join(temp, "path"), RUNNER_TEMP: temp, RUNNER_OS: "macOS",
    KEY_PREFIX: "gpui-macos-v3-rust-1.100.0",
    CARGO_TARGET_DIR: join(dir, "target"), CARGO_INCREMENTAL: "1", CARGO_NET_OFFLINE: "true" };
  const run = (command, args, extraEnv = {}) => {
    const result = spawnSync(command, args, { cwd: dir, encoding: "utf8", env: { ...env, ...extraEnv } });
    assert.equal(result.status, 0, result.error?.message ?? result.stderr);
    return result.stdout;
  };
  run("bash", ["-ec", setup.run]);
  const bin = readFileSync(env.GITHUB_PATH, "utf8").trim();
  assert.match(readFileSync(join(bin, "zstdmt"), "utf8"), /-T0 -1 --long=27/);
  env.PATH = bin + ":" + env.PATH;
  const tar = process.platform === "darwin" ? "gtar" : "tar";
  if (spawnSync("bash", ["-c", "command -v cargo && command -v zstd && command -v unzstd && command -v " + tar]).status === 0) {
    writeFileSync(join(dir, "Cargo.toml"), '[package]\nname="warm"\nversion="0.1.0"\n[lib]\npath="lib.rs"\n');
    writeFileSync(join(dir, "lib.rs"), "#[test] fn warm() {}");
    writeFileSync(join(dir, "build.rs"), "fn main() {}");
    const build = () => run("cargo", ["test", "--no-run", "--message-format=json"]).trim().split("\n")
      .map((line) => JSON.parse(line)).filter((m) => m.reason === "compiler-artifact").map((m) => m.fresh);
    assert.deepEqual(build(), [false, false, false]);
    run("bash", ["-ec", steps.find((step) => step.name === "Prune transient Cargo artifacts").run]);
    run(tar, ["--posix", "-I", "zstdmt", "-cf", "../cache.tzst", "target"]);
    rmSync(env.CARGO_TARGET_DIR, { recursive: true });
    run(tar, ["-I", "unzstd", "-xf", "../cache.tzst"]);
    assert.deepEqual(build(), [true, true, true]);
  }
  run("bash", ["-ec", setup.run], { KEY_PREFIX: "gpui-bundle-macos-v2-rust-1.100.0" });
  const fastWrapper = readFileSync(join(bin, "zstdmt"), "utf8");
  assert.match(fastWrapper, /exec zstd -T0 -1 "\$@"/);
  assert.doesNotMatch(fastWrapper, /--long=27/);
  run("bash", ["-ec", steps[save + 1].run]);
  assert.ok(!existsSync(join(bin, "zstdmt")));
});

test("rust-cache-save skips Windows-only target prune walk on macOS and overlaps metadata recording", (t) => {
  const { steps } = YAML.parse(repoFile(".github/actions/rust-cache-save/action.yml")).runs;
  const prune = steps.find((step) => step.name === "Prune transient Cargo artifacts");
  assert.ok(prune);
  assert.equal(steps.some((step) => step.name === "Record GPUI Metal inputs"), false);
  assert.equal(steps.some((step) => step.name === "Record cached source timestamps"), false);
  assert.equal(prune.env.METAL_STAMP, "${{ inputs.metal_stamp }}");
  assert.equal(prune.env.RECORD_TIMES, "${{ inputs.record_times }}");
  assert.equal(prune.env.TIMES_FILE, "${{ inputs.times_file }}");

  const temp = mkdtempSync(join(tmpdir(), "rust-cache-save-prune-"));
  t.after(() => rmSync(temp, { recursive: true, force: true }));
  const macDir = join(temp, "mac");
  mkdirSync(join(macDir, "target/debug/incremental/a"), { recursive: true });
  mkdirSync(join(macDir, "target/debug/deps"), { recursive: true });
  mkdirSync(join(macDir, "target/debug/.fingerprint/pkg"), { recursive: true });
  mkdirSync(join(macDir, "target/debug/build/x/out/foo.dSYM"), { recursive: true });
  mkdirSync(join(macDir, "target/debug/build/pkg/hash/out/bar.dSYM"), { recursive: true });
  mkdirSync(join(macDir, "target/debug/build/pkg/hash/out/nested/keep.dSYM"), { recursive: true });
  mkdirSync(join(macDir, "target/doc"), { recursive: true });
  mkdirSync(join(macDir, "scripts/ci"), { recursive: true });
  writeFileSync(join(macDir, "target/debug/deps/libkeep.rlib"), "rlib");
  writeFileSync(join(macDir, "target/debug/.fingerprint/pkg/invoked.timestamp"), "ts");
  writeFileSync(join(macDir, "target/debug/keep.pdb"), "untouched-on-macos");
  writeFileSync(join(macDir, "scripts/ci/metal-inputs.py"), "import sys, pathlib\npathlib.Path(sys.argv[2]).write_text('metal-ok')\n");
  writeFileSync(join(macDir, "scripts/ci/gpui-cache-times.py"), "import sys, pathlib\npathlib.Path(sys.argv[3]).write_text('times-ok')\n");
  const macRes = spawnSync("bash", ["--norc", "-c", prune.run], {
    cwd: macDir,
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      RUNNER_OS: "macOS",
      XCODE: "27A9275",
      METAL_STAMP: "target/gpui-metal-inputs.sha256",
      RECORD_TIMES: "true",
      GITHUB_SHA: "deadbeef",
      TIMES_FILE: "target/gpui-source-times.json",
      SCOPED_CRATES: "ardia-app",
    },
  });
  assert.equal(macRes.status, 0, macRes.stderr);
  assert.ok(!existsSync(join(macDir, "target/debug/incremental")));
  assert.ok(!existsSync(join(macDir, "target/debug/build/x/out/foo.dSYM")));
  assert.ok(!existsSync(join(macDir, "target/debug/build/pkg/hash/out/bar.dSYM")));
  assert.ok(existsSync(join(macDir, "target/debug/build/pkg/hash/out/nested/keep.dSYM")));
  assert.ok(!existsSync(join(macDir, "target/doc")));
  assert.ok(existsSync(join(macDir, "target/debug/deps/libkeep.rlib")));
  assert.ok(existsSync(join(macDir, "target/debug/.fingerprint/pkg/invoked.timestamp")));
  assert.ok(existsSync(join(macDir, "target/debug/keep.pdb")));
  assert.match(prune.run, /-name deps -o -name \.fingerprint -o -name build/);
  assert.match(prune.run, /find target\/debug\/build -maxdepth 4 /);
  assert.equal(readFileSync(join(macDir, "target/gpui-metal-inputs.sha256"), "utf8"), "metal-ok");
  assert.equal(readFileSync(join(macDir, "target/gpui-source-times.json"), "utf8"), "times-ok");

  const failRes = spawnSync("bash", ["--norc", "-c", prune.run], {
    cwd: macDir,
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      RUNNER_OS: "macOS",
      METAL_STAMP: "target/gpui-metal-inputs.sha256",
      RECORD_TIMES: "false",
    },
  });
  assert.equal(failRes.status, 0, failRes.stderr);
  writeFileSync(join(macDir, "scripts/ci/metal-inputs.py"), "import sys\nsys.exit(1)\n");
  const errRes = spawnSync("bash", ["--norc", "-c", prune.run], {
    cwd: macDir,
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      RUNNER_OS: "macOS",
      METAL_STAMP: "target/gpui-metal-inputs.sha256",
      RECORD_TIMES: "false",
    },
  });
  assert.notEqual(errRes.status, 0);

  const winDir = join(temp, "win");
  mkdirSync(join(winDir, "target/debug"), { recursive: true });
  mkdirSync(join(winDir, "target/x86_64-pc-windows-msvc/ci-package"), { recursive: true });
  writeFileSync(join(winDir, "target/debug/drop.pdb"), "x");
  writeFileSync(join(winDir, "target/debug/drop.ilk"), "x");
  writeFileSync(join(winDir, "target/debug/drop.exp"), "x");
  writeFileSync(join(winDir, "target/debug/drop.d"), "x");
  writeFileSync(join(winDir, "target/debug/drop.rcgu.obj"), "x");
  writeFileSync(join(winDir, "target/x86_64-pc-windows-msvc/ci-package/ardia_app_host.pdb"), "keep");
  const winRes = spawnSync("bash", ["--norc", "-c", prune.run], {
    cwd: winDir,
    encoding: "utf8",
    env: { PATH: process.env.PATH, RUNNER_OS: "Windows", RECORD_TIMES: "false" },
  });
  assert.equal(winRes.status, 0, winRes.stderr);
  for (const dropped of ["drop.pdb", "drop.ilk", "drop.exp", "drop.d", "drop.rcgu.obj"]) {
    assert.ok(!existsSync(join(winDir, "target/debug", dropped)), dropped);
  }
  assert.ok(existsSync(join(winDir, "target/x86_64-pc-windows-msvc/ci-package/ardia_app_host.pdb")));
});

function windowsCacheScripts(steps) {
  const action = (name) => YAML.parse(repoFile(`.github/actions/${name}/action.yml`));
  const restore = action("rust-env");
  const save = action("rust-cache-save");
  const paths = (name, action) => steps.find((step) => step.uses === `./.github/actions/${name}`).with.cache_path ?? action.inputs.cache_path.default;
  const cachePaths = paths("rust-env", restore);
  assert.equal(paths("rust-cache-save", save), cachePaths);
  const unpack = restore.runs.steps.find((step) => step.name === "Unpack Windows Cargo cache");
  const pack = save.runs.steps.find((step) => step.name === "Pack Windows Cargo cache");
  assert.equal(unpack.if, "runner.os == 'Windows' && inputs.restore_cargo_cache == 'true'");
  assert.equal(pack.if, "runner.os == 'Windows' && inputs.save == 'true'");
  assert.equal(restore.runs.steps[restore.runs.steps.indexOf(unpack) - 1].id, "cache");
  const prep = save.runs.steps[save.runs.steps.indexOf(pack) - 1];
  assert.equal(prep.name, "Prune transient Cargo artifacts");
  assert.match(prep.run, /gpui-cache-times\.py record/);
  assert.ok(save.runs.steps.indexOf(pack) < save.runs.steps.findIndex((step) => step.uses?.startsWith("actions/cache/save@")));
  for (const step of [pack, unpack]) assert.equal(step.env.CACHE_PATHS, "${{ inputs.cache_path }}");
  for (const action of [restore, save]) assert.equal(action.inputs.windows_cache_zstd.default, "true");
  assert.equal(pack.env.WINDOWS_CACHE_ZSTD, "${{ inputs.windows_cache_zstd }}");
  const key = restore.runs.steps.find((step) => step.id === "key");
  assert.equal(key.env.WINDOWS_CACHE_ZSTD, pack.env.WINDOWS_CACHE_ZSTD);
  assert.equal(restore.runs.steps.find((step) => step.id === "main-cache").env.ARDIA_PACKED_CACHE, "true");
  assert.equal(restore.runs.steps.find((step) => step.id === "cache").env.ARDIA_PACKED_CACHE, "${{ contains(steps.key.outputs.base, '-tar-') }}");
  const prefix = steps.find((step) => step.id === "env").with.cache_prefix;
  const enableNative = restore.runs.steps.find((step) => step.name === "Enable native Windows Cargo cache extraction");
  for (const id of ["main-cache", "cache"]) {
    assert.equal(restore.runs.steps.find((step) => step.id === id).env.ARDIA_WINDOWS_CACHE_RESTORE,
      "${{ runner.os == 'Windows' && runner.debug != '1' }}");
  }
  return {
    setup: `
      export WINDOWS_CACHE_ZSTD="${save.inputs.windows_cache_zstd.default}"
      (
        export RUNNER_OS=Windows TOOLCHAIN=1.100.0 XCODE="" LOCK=abc PREFIX='${prefix}' GITHUB_OUTPUT="$PWD/keys"
        ${key.run}
        grep -Fx "previous_base=$PREFIX-rust-1.100.0-tar-v1" keys
        grep -Fx "base=$PREFIX-rust-1.100.0-tar-zstd-v2" keys
      )
      export CACHE_PATHS='${cachePaths}' RUNNER_TEMP="$PWD" HOME="$PWD/home dir"
      mkdir -p "$HOME/.cargo/registry/index" "$HOME/.cargo/registry/cache" System32
      echo index > "$HOME/.cargo/registry/index/marker"
      echo crate > "$HOME/.cargo/registry/cache/marker"
      cygpath() { echo "$PWD"; }
      export -f cygpath
    `,
    enableNative: enableNative.run.replace("$GITHUB_ACTION_PATH", "$GITHUB_WORKSPACE/.github/actions/rust-env"),
    pack: pack.run.replace("$GITHUB_ACTION_PATH", "$GITHUB_WORKSPACE/.github/actions/rust-cache-save"),
    unpack: unpack.run.replace("$GITHUB_ACTION_PATH", "$GITHUB_WORKSPACE/.github/actions/rust-env"),
  };
}

test("Windows Cargo cache compresses distant duplicates and restores every compiled unit fresh", (t) => {
  assert.match(repoFile(".github/actions/rust-cache-save/windows/zstd"), /exec zstd\.exe -7 --long=27 "\$@"/);
  const dir = mkdtempSync(join(tmpdir(), "gpui cache "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const { steps } = YAML.parse(workflow("gpui.yml")).jobs["windows-build"];
  const save = steps.findIndex((step) => step.uses === "./.github/actions/rust-cache-save");
  assert.equal(save, steps.length - 1);
  const cache = windowsCacheScripts(steps);
  const enable = steps[save - 1];
  assert.equal(enable.if, "steps.env.outputs.save == 'true'");
  const prune = YAML.parse(repoFile(".github/actions/rust-cache-save/action.yml")).runs.steps[0];
  if (spawnSync("bash", ["-c", "command -v cargo && command -v zstd && command -v tar && command -v python3"]).status !== 0) {
    return;
  }
  const run = (script) => {
    const result = spawnSync("bash", ["-euo", "pipefail", "-c", script], {
      cwd: dir, encoding: "utf8",
      env: { ...process.env, RUNNER_OS: "Windows", GITHUB_WORKSPACE: REPO, GITHUB_PATH: join(dir, "paths"),
        CARGO_TARGET_DIR: join(dir, "target"), CARGO_INCREMENTAL: "0", CARGO_PROFILE_TEST_DEBUG: "0" },
    });
    assert.equal(result.status, 0, result.error?.message ?? result.stdout + result.stderr);
    return result.stdout;
  };
  writeFileSync(join(dir, "Cargo.toml"), '[package]\nname="cache_probe"\nversion="0.1.0"\n[lib]\npath="lib.rs"\n');
  writeFileSync(join(dir, "build.rs"), 'fn main() { println!("cargo:rerun-if-changed=build.rs"); }');
  writeFileSync(join(dir, "lib.rs"), "pub fn probe() -> u32 { 115 }");
  const build = "cargo test --offline --no-run --message-format=json";
  run(build);
  run(prune.run);
  run(`
    ln -s "$(command -v zstd)" zstd.exe
    export PATH="$PWD:$PATH"
    ${enable.run}
    python3 -c 'import random; open("target/sample", "wb").write(random.Random(115).randbytes(5 << 20) * 2)'
    ${cache.setup}
    cp -R target original
    ${cache.pack}
    test -s target/cargo-cache.tar.zst
    test ! -e "$HOME/.cargo/registry/cache"
    test ! -e "$HOME/.cargo/registry/index"
    tar --format=pax -cf - original | zstd -T2 -q > control.zst
    tar --format=pax -cf - target | PATH="$(cat paths):$PATH" GITHUB_WORKSPACE="$PWD" zstd -T2 -q > cache.zst
    mv target packed
    zstd -dc cache.zst | tar -xf -
    mkdir -p "$HOME/.cargo/registry/index"
    touch "$HOME/.cargo/registry/index/existing"
    ${cache.unpack}
    test -f "$HOME/.cargo/registry/index/existing"
    test -f "$HOME/.cargo/registry/cache/marker"
    test -f "$HOME/.cargo/registry/index/marker"
    diff -qr original target
  `);
  assert.ok(statSync(join(dir, "cache.zst")).size + 4 * 2 ** 20 < statSync(join(dir, "control.zst")).size);
  for (const format of ["tar-zstd-v2", "tar-v1"]) {
    if (format === "tar-v1") run(`
      ${cache.setup}
      WINDOWS_CACHE_ZSTD=false ${cache.pack}
      test -s target/cargo-cache.tar
      ${cache.unpack}
    `);
    const artifacts = run(build).trim().split("\n").map(JSON.parse).filter((row) => row.reason === "compiler-artifact");
    assert.ok(artifacts.some((row) => row.profile.test));
    assert.deepEqual(artifacts.filter((row) => !row.fresh), []);
    t.diagnostic(`${format} restored ${artifacts.length} Cargo units, 0 rebuilt`);
  }
});

for (const os of ["macOS", "Windows"]) test(`${os} cache saves prune transient artifacts without disk usage walks and preserve generated outputs`, (t) => {
  const dir = mkdtempSync(join(tmpdir(), "gpui-win-save-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const { steps } = YAML.parse(repoFile(".github/actions/rust-cache-save/action.yml")).runs;
  const prune = steps.find((step) => step.name === "Prune transient Cargo artifacts");
  assert.equal(prune.if, "inputs.save == 'true'");
  const keep = ["deps/host.dll", "deps/test.exe", "deps/libcore.rlib", ".fingerprint/lib", "build/native/out/generated.d"];
  const drop = ["incremental/state", "doc/index.html", "app.dSYM/symbols"];
  if (os === "Windows") drop.push("deps/test.pdb", "deps/test.ilk", "deps/test.exp", "ardia.d", "ardia.rcgu.o", "ardia.rcgu.obj");
  else {
    keep.push("deps/test.pdb", "deps/test.ilk", "deps/test.exp", "build/demo/123/out/demo-123", "build/demo/123/out/libdemo.dylib", "build/demo/123/fingerprint/test-lib-demo");
    drop.push("build/demo/123/out/demo.dSYM/symbols");
  }
  for (const file of [...keep, ...drop]) {
    const path = join(dir, "target/debug", file);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, file);
  }
  const result = spawnSync("bash", ["-eo", "pipefail", "-c", prune.run], {
    cwd: dir, encoding: "utf8", env: { ...process.env, HOME: dir, RUNNER_OS: os },
  });
  assert.equal(result.status, 0, result.stderr);
  assert.doesNotMatch(prune.run, /\bdu\s/);
  for (const file of [...keep, ...drop]) assert.equal(existsSync(join(dir, "target/debug", file)), keep.includes(file), file);
});

for (const file of desktopWorkflows) test(`${file} bounds every checkout and passes Git low-speed limits to promisor fetches`, (t) => {
  const { env, jobs } = YAML.parse(workflow(file));
  const dir = mkdtempSync(join(tmpdir(), "desktop-git-"));
  const baseEnv = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_CONFIG_")));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const [id, job] of Object.entries(jobs)) {
    const settings = { ...env, ...job.env };
    for (const step of job.steps ?? []) {
      if (step.run?.includes("source checkout timed out")) assert.match(step.run, /\$SECONDS -ge 300/, id);
      if (step.run?.includes("GIT_CONFIG_COUNT=")) {
        const output = join(dir, id);
        const result = spawnSync("bash", ["-ec", "git() { :; }\nnohup() { :; }\n" + step.run], {
          cwd: dir, encoding: "utf8", env: { ...baseEnv, RUNNER_TEMP: dir, GITHUB_ENV: output },
        });
        assert.equal(result.status, 0, result.stderr);
        Object.assign(settings, Object.fromEntries(readFileSync(output, "utf8").trim().split("\n").map((line) => line.split("="))));
      }
      if (!step.uses?.startsWith("actions/checkout@")) continue;
      assert.equal(step["timeout-minutes"], 6, id);
      assert.ok(job["timeout-minutes"] > step["timeout-minutes"], id);
      const git = spawnSync("git", ["config", "--list", "--show-scope"], {
        cwd: dir, encoding: "utf8", env: { ...baseEnv, ...settings, ...step.env },
      });
      assert.equal(git.status, 0, git.stderr);
      const config = Object.fromEntries([...git.stdout.matchAll(/^command\s+([^=]+)=(.*)$/gm)].map(([, key, value]) => [key, value]));
      assert.equal(config["http.lowspeedlimit"], "1000", id);
      assert.equal(config["http.lowspeedtime"], "30", id);
      if ((file === "gpui.yml" && ["windows-build", "windows"].includes(id)) || id === "core-windows") {
        assert.equal(config["checkout.workers"], "0", id);
        assert.equal(config["core.autocrlf"], "false", id);
        assert.equal(config["core.fscache"], "true", id);
        assert.equal(config["core.preloadindex"], "true", id);
      }
    }
  }
});

test("Windows starts the detached Rust worker before either Cargo restore and joins after both", () => {
  const { steps } = YAML.parse(repoFile(".github/actions/rust-env/action.yml")).runs;
  const start = steps.findIndex((step) => step.name === "Start the Rust toolchain install");
  const wait = steps.findIndex((step) => step.name === "Rust toolchain");
  assert.equal(steps[start].shell, "bash");
  assert.doesNotMatch(steps[start].run, /pwsh|Start-Process/i);
  const helper = repoFile(".github/actions/rust-env/toolchain.sh");
  assert.match(steps[start].run, /toolchain\.sh" --start/);
  assert.match(helper, /export RUST_TOOLCHAIN_LOG="\$RUNNER_TEMP\/rust-toolchain\.log"/);
  assert.match(helper, /export RUST_TOOLCHAIN_STATUS="\$RUNNER_TEMP\/rust-toolchain\.status"/);
  assert.deepEqual(steps.slice(start + 1, wait).filter((step) => step.with?.path === "${{ inputs.cache_path }}").map((step) => step.id), ["main-cache", "cache"]);
});

test("GPUI Windows overlaps bounded Defender setup with checkout and the shard download", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  const { steps } = jobs["windows-build"];
  const packaging = YAML.parse(workflow("windows.yml")).jobs["gpui-x64"].steps;
  const start = steps.findIndex((step) => step.name === "Start Windows Defender exclusions");
  const checkout = steps.findIndex((step) => step.uses?.startsWith("actions/checkout@"));
  const wait = steps.findIndex((step) => step.name === "Wait for Windows Defender exclusions");
  const rust = steps.findIndex((step) => step.uses === "./.github/actions/rust-env");
  assert.ok(start >= 0 && start < checkout && checkout < wait && wait < rust);
  const action = YAML.parse(repoFile(".github/actions/rust-env/action.yml"));
  const defender = action.runs.steps.find((step) => step.name?.includes("Windows Defender"));
  assert.equal(steps[rust].with.skip_defender, "true");
  for (const tool of defender.run.match(/"[\w.-]+\.exe"/g)) assert.ok(steps[start].run.includes(tool), tool);
  assert.equal(steps[start].shell, "bash");
  assert.equal(steps[start].if, "runner.environment == 'github-hosted'");
  assert.equal(jobs["windows-build"]["runs-on"], "blacksmith-8vcpu-windows-2025");
  assert.equal(steps[wait].if, steps[start].if);
  assert.equal(jobs.windows["runs-on"], "windows-latest");
  assert.match(steps[start].run, /Get-Service WinDefend.*Status -ne "Running".*\s+"Windows Defender is not running"\s+return/);
  assert.match(steps[start].run, /Add-MpPreference -ExclusionPath \$paths -ExclusionProcess \$processes/);
  assert.match(steps[start].run, /"cargo.exe", "rustc.exe"/);
  const worker = (step) => step.run.slice(step.run.indexOf("cat > defender-worker.sh"));
  assert.equal(worker(steps[start]), worker(packaging.find((step) => step.name === steps[start].name)));
  assert.equal(steps[wait].run, packaging.find((step) => step.name === steps[wait].name).run);
  assert.equal(steps[rust].with.use_lld, "true");
  const shard = jobs.windows.steps;
  const launch = shard.findIndex((step) => step.name === steps[start].name);
  const join = shard.findIndex((step) => step.name === steps[wait].name);
  const clone = shard.findIndex((step) => step.uses?.startsWith("actions/checkout@"));
  const download = shard.findIndex((step) => step.uses?.startsWith("actions/download-artifact@"));
  const map = shard.findIndex((step) => step.name?.startsWith("Map the build workspace"));
  const tests = shard.findIndex((step) => step.name === "Tests and harnesses");
  assert.ok(launch === 0 && launch < clone && clone < download && download < join && join < map && map < tests);
  assert.deepEqual(shard[launch], steps[start]);
  assert.deepEqual(shard[join], steps[wait]);
  assert.match(shard[launch].run, /if \(\$env:GITHUB_JOB -eq "windows-build"\) \{\s+\$paths \+= .*CARGO_HOME.*\s+\$processes \+= .*cargo\.exe/);
});

test("Windows packaging overlaps Defender with setup and bounds the wait before engine prep", () => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  for (const id of ["gpui-x64", "gpui-arm64", "gpui-x64-smoke"]) {
    const { steps } = jobs[id];
    const start = steps.findIndex((step) => step.name === "Start Windows Defender exclusions");
    const join = steps.findIndex((step) => step.name === "Wait for Windows Defender exclusions");
    const setup = steps.slice(start + 1, join);
    assert.ok(start >= 0 && join > start);
    for (const step of [steps[start], steps[join]]) {
      assert.equal(step.shell, "bash");
      assert.equal(step.if, "runner.os == 'Windows' && runner.environment == 'github-hosted'");
    }
    assert.match(steps[start].run, /Add-MpPreference -ExclusionPath \$paths -ExclusionProcess \$processes/);
    const installer = steps[start].run.match(/if \(\$env:FULL -eq "true"\) \{([^}]+)\}/)?.[1];
    for (const item of ["[System.IO.Path]::GetTempPath()", "Programs\\Ardia", "ISCC.exe", "Ardia-Setup-$env:SLUG.exe", "Ardia-Setup-$env:SLUG.tmp", "unins000.exe"]) {
      assert.ok(installer?.includes(item), item);
    }
    assert.doesNotMatch(steps[join].run, /powershell/i);
    for (const action of ["checkout", "download-artifact", "cache/restore"]) {
      assert.ok(setup.some((step) => step.uses?.startsWith(`actions/${action}@`)), `${id} overlaps ${action}`);
    }
    if (id !== "gpui-arm64") {
      const node = setup.find((step) => step.uses?.startsWith("actions/setup-node@"));
      assert.match(setup.find((step) => step.run?.includes("node24.sh")).run, /process.versions.node.*=== '24'/);
      assert.match(node.if, /steps.tools.outputs.node24 != 'true'/);
      assert.equal(node.with["node-version"], 24);
    }
    assert.match(steps[join + 1].name, /^Fetch Windows engine/);
    assert.match(steps[join].run, /::warning::/);
  }
});

test("Windows Defender runs detached and publishes the worker result after the log", (t) => {
  const { steps } = YAML.parse(workflow("windows.yml")).jobs["gpui-x64"];
  const dir = mkdtempSync(join(tmpdir(), "defender worker "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const stub = (name, script) => writeFileSync(join(dir, name), `#!/bin/bash\n${script}\n`, { mode: 0o755 });
  stub("cat", 'if [[ $1 == /proc/*/winpid ]]; then echo 5678; else exec /bin/cat "$@"; fi');
  stub("powershell.exe", `
    echo "$*"
    exec 3<>release
    read -r -t 10 result <&3 || exit 1
    echo "worker finished"
    exit "$result"
  `);
  const run = (script) => {
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", script], {
      encoding: "utf8", timeout: 10000,
      env: { ...process.env, RUNNER_TEMP: dir, PATH: `${dir}:${process.env.PATH}` },
    });
    assert.equal(result.status, 0, result.error?.message ?? result.stdout + result.stderr);
    return result.stdout;
  };
  const start = steps.find((step) => step.name === "Start Windows Defender exclusions").run;
  const wait = steps.find((step) => step.name === "Wait for Windows Defender exclusions").run;
  run('mkfifo "$RUNNER_TEMP/release"');
  for (const code of [0, 42]) {
    run(start);
    assert.ok(!existsSync(join(dir, "defender.status")));
    const output = run(`sleep() { echo ${code} > "$RUNNER_TEMP/release"; unset -f sleep; }\n${wait}`);
    assert.match(readFileSync(join(dir, "defender.pid"), "utf8"), /^\d+ 5678\n$/);
    assert.equal(readFileSync(join(dir, "defender.status"), "utf8"), `${code}\n`);
    assert.match(output, /-NoProfile -NonInteractive -ExecutionPolicy Bypass -File defender-exclusions.ps1\nworker finished\n/);
    if (code === 0) assert.doesNotMatch(output, /::warning::/);
    else assert.match(output, /::warning::.*42/);
  }
});

test("Windows Defender timeout only terminates the matching native worker tree", () => {
  const { steps } = YAML.parse(workflow("windows.yml")).jobs["gpui-arm64"];
  const wait = steps.find((step) => step.name === "Wait for Windows Defender exclusions").run;
  for (const native of ["5678", "9876"]) {
    const dir = mkdtempSync(join(tmpdir(), "defender-timeout-"));
    try {
      writeFileSync(join(dir, "defender.pid"), "1234 5678\n");
      const mock = `
        sleep() { SECONDS=15; }
        cat() { [[ $1 == /proc/1234/winpid ]] && echo ${native}; }
        taskkill.exe() { echo "$*" > killed; return 1; }
      `;
      const result = spawnSync("bash", ["-eo", "pipefail", "-c", mock + wait], {
        encoding: "utf8", timeout: 5000, env: { ...process.env, RUNNER_TEMP: dir },
      });
      assert.equal(result.status, 0, result.stdout + result.stderr);
      assert.match(result.stdout, /::warning::.*timed out.*15 seconds/);
      if (native === "5678") assert.equal(readFileSync(join(dir, "killed"), "utf8"), "//PID 5678 //T //F\n");
      else assert.ok(!existsSync(join(dir, "killed")));
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

test("Windows Defender join deducts elapsed setup time from the 15-second wait budget", () => {
  const { steps } = YAML.parse(workflow("windows.yml")).jobs["gpui-arm64"];
  const wait = steps.find((step) => step.name === "Wait for Windows Defender exclusions").run;
  const expired = mkdtempSync(join(tmpdir(), "defender-expired-"));
  try {
    writeFileSync(join(expired, "defender.started"), `${Math.floor(Date.now() / 1000) - 20}\n`);
    writeFileSync(join(expired, "defender.pid"), "1234 5678\n");
    const mock = `
      sleep() { echo slept > slept; return 1; }
      cat() { [[ $1 == /proc/1234/winpid ]] && echo 5678; }
      taskkill.exe() { echo "$*" > killed; }
    `;
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", mock + wait], {
      encoding: "utf8", timeout: 5000, env: { ...process.env, RUNNER_TEMP: expired },
    });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.ok(!existsSync(join(expired, "slept")));
    assert.equal(readFileSync(join(expired, "killed"), "utf8"), "//PID 5678 //T //F\n");
    assert.match(result.stdout, /::warning::Defender setup timed out after 15 seconds \(waited 0 seconds after setup\)/);
  } finally {
    rmSync(expired, { recursive: true, force: true });
  }
  const partial = mkdtempSync(join(tmpdir(), "defender-partial-"));
  try {
    writeFileSync(join(partial, "defender.started"), "1000\n");
    writeFileSync(join(partial, "defender.pid"), "1234 5678\n");
    const mock = `
      date() { echo 1010; }
      sleep() { echo tick >> ticks; SECONDS=$((SECONDS + 5)); }
      cat() { [[ $1 == /proc/1234/winpid ]] && echo 5678; }
      taskkill.exe() { echo "$*" > killed; }
    `;
    const result = spawnSync("bash", ["-eo", "pipefail", "-c", mock + wait], {
      encoding: "utf8", timeout: 5000, env: { ...process.env, RUNNER_TEMP: partial },
    });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.equal(readFileSync(join(partial, "ticks"), "utf8"), "tick\n");
    assert.equal(readFileSync(join(partial, "killed"), "utf8"), "//PID 5678 //T //F\n");
    assert.match(result.stdout, /::warning::Defender setup timed out after 15 seconds \(waited 5 seconds after setup\)/);
  } finally {
    rmSync(partial, { recursive: true, force: true });
  }
});

test("Windows package cache restores host and target fingerprints without rebuilding or hiding edits", (t) => {
  const { steps } = YAML.parse(workflow("windows.yml")).jobs["gpui-x64-build"];
  const cache = windowsCacheScripts(steps);
  const prune = YAML.parse(repoFile(".github/actions/rust-cache-save/action.yml")).runs.steps[0];
  const restore = steps.find((step) => step.run?.includes("gpui-cache-times.py restore")).run;
  if (spawnSync("bash", ["-c", "command -v git && command -v tar && command -v zstd && python3 --version && cargo --version && rustc --version"]).status !== 0) {
    return t.skip("requires cargo, rustc, git, tar, zstd and python3");
  }
  const dir = mkdtempSync(join(tmpdir(), "windows package "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const run = (script) => {
    const result = spawnSync("bash", ["-euo", "pipefail", "-c", script], {
      cwd: dir, encoding: "utf8",
      env: { ...process.env, RUNNER_TEMP: dir, GITHUB_WORKSPACE: REPO, GITHUB_PATH: join(dir, "paths"),
        CARGO_INCREMENTAL: "0", CARGO_TARGET_DIR: join(dir, "target"), APP_PROFILE: "debug" },
    });
    assert.equal(result.status, 0, result.error?.message ?? result.stdout + result.stderr);
    return result.stdout;
  };
  writeFileSync(join(dir, "Cargo.toml"), '[package]\nname="package_probe"\nversion="0.1.0"\n[lib]\npath="lib.rs"\n');
  writeFileSync(join(dir, "build.rs"), 'fn main() { println!("cargo:rerun-if-changed=build.rs"); }');
  writeFileSync(join(dir, "lib.rs"), "pub fn probe() -> u32 { 119 }");
  const target = run("rustc -vV | sed -n 's/^host: //p'").trim();
  const build = () => run(`cargo build --offline --target ${target} --message-format=json`).trim().split("\n")
    .map(JSON.parse).filter((row) => row.reason === "compiler-artifact");
  const cold = build();
  assert.ok(cold.length >= 2 && cold.every((unit) => !unit.fresh));
  run(`
    export TARGET="${target}"
    git init -q
    git add Cargo.toml build.rs lib.rs
    git -c user.name=test -c user.email=test@example.com -c commit.gpgsign=false commit -qm fixture
    GITHUB_SHA=$(git rev-parse HEAD)
    mkdir -p scripts/ci
    ln -s "$GITHUB_WORKSPACE/scripts/ci/gpui-cache-times.py" scripts/ci/gpui-cache-times.py
    python3 -I scripts/ci/gpui-cache-times.py record "$GITHUB_SHA" target/gpui-source-times.json
    ${cache.setup}
    ln -s "$(command -v bsdtar || command -v tar)" System32/tar.exe
    if command -v gtar >/dev/null; then ln -s "$(command -v gtar)" tar; fi
    ln -s "$(command -v zstd)" zstd.exe
    export PATH="$PWD:$PATH"
    mkdir -p target/debug/.fingerprint/legacy
    echo marker > target/debug/.fingerprint/legacy/dep-lib-marker
    ${cache.unpack}
    tar --format=pax -cf target/fingerprints.tar target/debug/.fingerprint
    rm -rf target/debug/.fingerprint
    ${cache.unpack}
    test ! -e target/fingerprints.tar
    out="target/debug/build/$(printf 'long%.0s' {1..40})/out"
    mkdir -p "$HOME/.cargo/git/db/repo" "$out"
    touch "$HOME/.cargo/git/db/repo/HEAD" "$out/generated.rs"
    metadata() {
      python3 -I - <<'PYTHON'
import hashlib, pathlib
for root in ("target", "home dir/.cargo/git/db", "home dir/.cargo/registry/index"):
    for path in sorted(pathlib.Path(root).rglob("*")):
        if path.is_file():
            info = path.stat()
            print(path, info.st_mode, info.st_nlink, info.st_mtime_ns, hashlib.sha256(path.read_bytes()).hexdigest())
PYTHON
    }
    touch target/debug/ardia_app_host.pdb target/debug/unrelated.pdb
    RUNNER_OS=Windows
    ${prune.run}
    test -f target/debug/ardia_app_host.pdb
    test ! -f target/debug/unrelated.pdb
    metadata > before
    export COPYFILE_DISABLE=1
    ${cache.pack}
    test "$(find target -mindepth 1)" = target/cargo-cache.tar.zst
    zstd -tq target/cargo-cache.tar.zst
    test ! -e "$HOME/.cargo/registry/index"
    test ! -e "$HOME/.cargo/git/db"
    test -f "$HOME/.cargo/registry/cache/marker"
    tar --format=pax -cf - target | ZSTD_CLEVEL=1 zstd -T2 -q > cache.zst
    mv target packed
    if tar --version | grep -q "GNU tar"; then
      ${cache.enableNative}
      (
        export PATH="$(cat paths):$PATH" GITHUB_WORKSPACE="$PWD" ARDIA_WINDOWS_CACHE_RESTORE=true ARDIA_PACKED_CACHE=true
        tar -xf cache.zst -P -C "$PWD" --force-local --use-compress-program "zstd -d" 2> native.log
        if grep -F "Streaming outer Cargo cache" native.log; then
          test -d .cargo-cache-restore/ready/target
          test ! -e target
          tar -xf cache.zst -P -C "$PWD" --force-local --use-compress-program "zstd -d" 2>> native.log
          test -d .cargo-cache-restore/ready/target
          test -z "$(find .cargo-cache-restore/ready -maxdepth 1 -name 'stage.*')"
          test -z "$(find .cargo-cache-restore -maxdepth 1 -name 'stage.*')"
        else
          grep -F "Extracting outer Cargo cache with zstd.exe" native.log
        fi
        echo invalid > broken.zst
        if tar -xf broken.zst -P -C "$PWD" --force-local --use-compress-program "zstd -d"; then exit 1; fi
      )
    else
      zstd -dc cache.zst | tar -xf -
    fi
    mkdir -p "$HOME/.cargo/registry/index"
    echo 0 > sources.status
    touch sources.log lib.rs build.rs
    ${cache.unpack}
    test -f "$HOME/.cargo/registry/index/marker"
    test -f "$HOME/.cargo/git/db/repo/HEAD"
    python() { test -f target/debug/.fingerprint/legacy/dep-lib-marker && python3 "$@"; }
    ${restore}
    metadata > after
    diff -u before after
    mv target restored
    cp -R packed target
    mv System32/tar.exe System32/unavailable
    ${cache.unpack}
    metadata > fallback
    diff -u before fallback
    mv target fallback-target
    mv restored target
  `);
  const warm = build();
  t.diagnostic(`${readFileSync(join(dir, "before"), "utf8").trim().split("\n").length} files checked, ${warm.length} Cargo units, ${warm.filter((unit) => !unit.fresh).length} rebuilt`);
  assert.equal(warm.length, cold.length);
  assert.deepEqual(warm.filter((unit) => !unit.fresh), []);
  writeFileSync(join(dir, "lib.rs"), "pub fn probe() -> u32 { 120 }");
  assert.ok(build().some((unit) => unit.target.name === "package_probe" && !unit.fresh));
});

test("Windows builds use their Cargo profile for both cache selection and pruning", () => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  for (const cpu of ["x64", "arm64"]) {
    const { env, steps } = jobs[`gpui-${cpu}-build`];
    assert.equal(env.SLUG, cpu);
    assert.equal(env.APP_PROFILE, "${{ inputs.version != '' && 'release' || 'ci-package' }}");
    const rust = steps.find((step) => step.id === "env").with;
    assert.equal(rust.fallback_cache_prefix, "gpui-win-app-v4-${{ env.SLUG }}-${{ env.APP_PROFILE }}");
    assert.equal(rust.cache_prefix, rust.fallback_cache_prefix + "-pax");
    assert.equal(rust.toolchain_started, "true");
    assert.equal(rust.toolchain, "${{ steps.windows-rust.outputs.channel }}");
    const launch = steps.findIndex((step) => step.id === "windows-rust");
    assert.ok(launch > steps.findIndex((step) => step.uses?.startsWith("actions/checkout@")));
    assert.ok(launch < steps.findIndex((step) => step.env?.WINDOWS_SOURCES));
    assert.equal(steps[launch].if, "env.PACKAGE_BUILD == 'true'");
    assert.match(steps[launch].run, /TOOLCHAIN="\$channel" bash \.github\/actions\/rust-env\/toolchain.sh --start/);
    assert.equal(env.TARGET, cpu === "arm64" ? "aarch64-pc-windows-msvc" : "x86_64-pc-windows-msvc");
    const save = steps.findIndex((step) => step.uses === "./.github/actions/rust-cache-save");
    assert.equal(steps[save].with.cache_path, "~/.cargo/registry/index\n~/.cargo/git/db\ntarget\n");
    assert.equal(steps.find((step) => step.id === "env").with.cache_path, steps[save].with.cache_path);
    assert.doesNotMatch(JSON.stringify(steps.slice(save + 1)), /(?<!core-rs\/)\btarget\b/);
    assert.equal(steps[save].env.ZSTD_CLEVEL, "1");
    const cratesRestore = steps.find((step) => step.id === "crates-cache");
    assert.match(cratesRestore.uses, /^actions\/cache\/restore@/);
    assert.equal(cratesRestore.with.path, "~/.cargo/registry/cache");
    assert.equal(cratesRestore.with.key, "windows-cargo-crates-v1-${{ hashFiles('Cargo.lock') }}");
    assert.equal(cratesRestore.with["restore-keys"], "windows-cargo-crates-v1-");
    const cratesSave = steps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.path === "~/.cargo/registry/cache");
    assert.equal(cratesSave.with.key, cratesRestore.with.key);
    assert.match(cratesSave.if, /steps\.crates-cache\.outputs\.cache-hit != 'true'/);
    assert.match(cratesSave.if, /github\.event_name == 'push' && github\.ref == 'refs\/heads\/main'/);
    const start = steps.findIndex((step) => step.name === "Start Windows Defender exclusions");
    const checkout = steps.findIndex((step) => step.uses?.startsWith("actions/checkout@"));
    const join = steps.findIndex((step) => step.name === "Wait for Windows Defender exclusions");
    const restore = steps.findIndex((step) => step.id === "env");
    assert.ok(start >= 0 && start < checkout && checkout < join && join < restore);
    assert.equal(steps[restore].with.skip_defender, "true");
    for (const step of [steps[start], steps[join]]) {
      assert.equal(step.if, "env.PACKAGE_BUILD == 'true' && runner.environment == 'github-hosted'");
      assert.equal(step.run, jobs["gpui-x64"].steps.find((other) => other.name === step.name).run);
    }
    assert.match(steps[start].run, /Get-Service WinDefend.*Status -ne "Running"/);
    assert.match(steps[start].run, /GITHUB_JOB -like "gpui-\*-build"[^}]+CARGO_HOME[^}]+RUSTUP_HOME[^}]+git\.exe[^}]+rustc\.exe[^}]+lld-link\.exe/);
    const build = steps.findIndex((step) => step.id === "build");
    assert.match(steps[build].run, /if \[\[ -f "\$profile\/deps\/ardia_app_host\.dll" && ! -s "\$profile\/ardia_app_host\.pdb" \]\]; then[\s\S]*Remove-Item[\s\S]*fi\nprofile_env=/);
    assert.doesNotMatch(JSON.stringify(steps.slice(build + 1, save)), /ardia_app_host\*\.dll/);
    assert.match(steps[build].run, /--profile "\$APP_PROFILE".*--message-format=json-render-diagnostics/);
    assert.equal(steps[save].with.save, "${{ steps.env.outputs.save }}");
    assert.doesNotMatch(JSON.stringify(steps), /rust-cache-save\/windows/);
    if (cpu === "arm64") {
      const tools = steps.findIndex((step) => step.run?.includes("Microsoft.VisualStudio.Component.VC.Tools.ARM64"));
      const waitTools = steps.findIndex((step) => step.name === "Wait for MSVC ARM64 toolchain and redist");
      assert.ok(tools >= 0 && tools < checkout && waitTools > restore && waitTools < build);
      assert.match(steps[tools].run, /libcmt\.lib[^]+vcruntime140\.dll/);
    }
    const prune = steps.findIndex((step) => step.run?.includes("gpui-tests.py prune-package"));
    assert.ok(prune > build && prune < steps.findIndex((step) => step.uses === "./.github/actions/rust-cache-save"));
    assert.match(steps[prune].if, /steps\.env\.outputs\.save == 'true'/);
    assert.match(steps[prune].run, /"\$TARGET" "\$APP_PROFILE"/);
    assert.ok(steps[prune].run.includes('du -sh "target/$APP_PROFILE" "target/$TARGET/$APP_PROFILE"'));
  }
});

test("Windows upgrades short-circuit matching rows and still look up reordered or trailing files", () => {
  const template = repoFile("scripts/windows/installer/Ardia.iss");
  const cleanup = template.slice(template.indexOf("function RemoveStaleOwnFiles"), template.indexOf("procedure NoteInstalledShells"));
  assert.match(cleanup, /if I < Kept.Count then\s+if CompareText\(Kept\[I\], Entry\) = 0 then Continue;\s+if ExactEntryValid\(Entry\) and not InList\(Kept, Entry\) then\s+RemoveOwnedFile/);
  const check = repoFile("scripts/windows/installer-check.ps1");
  assert.match(check, /\$previous\[0\], \$previous\[-1\] = \$previous\[-1\], \$previous\[0\][\s\S]*the upgrade over a locked legacy asset[\s\S]*foreach \(\$path in \$previous\)[\s\S]*the upgrade after the legacy asset unlocked/);
});

test("Windows skips installer compression only for unversioned runs", () => {
  const { jobs } = YAML.parse(workflow("windows.yml"));
  for (const cpu of ["x64", "arm64"]) {
    const installer = jobs[`gpui-${cpu}`].steps.find((step) => step.id === "installer");
    assert.equal(installer.env.RELEASE_VERSION, "${{ inputs.version }}");
    assert.deepEqual(installer.run.split("\n").filter((line) => line.includes("FastCompression")), [
      "if (-not $env:RELEASE_VERSION) { $installerParams.FastCompression = $true }",
    ]);
  }
  const make = repoFile("scripts/windows/make-installer.ps1");
  assert.deepEqual(make.split("\n").filter((line) => /\/D(CompressionLevel|SolidCompressionMode|NoLzmaThreads)/.test(line)), [
    '  if ($FastCompression) { $isccArgs += @("/DCompressionLevel=none", "/DSolidCompressionMode=no", "/DNoLzmaThreads") }',
  ]);
  const template = repoFile("scripts/windows/installer/Ardia.iss");
  assert.match(template, /^#define CompressionLevel "lzma2\/max"$/m);
  assert.match(template, /^#define SolidCompressionMode "yes"$/m);
  assert.match(template, /^Compression=\{#CompressionLevel\}$/m);
  assert.match(template, /^SolidCompression=\{#SolidCompressionMode\}$/m);
});

test("linux.yml and windows.yml skip the package build of a regular pull request on a free runner and keep the job green", () => {
  for (const [name, jobs] of [
    ["linux.yml", [["gpui-x64", "package_build", "blacksmith-8vcpu-ubuntu-2404"], ["gpui-arm64", "package_build", "blacksmith-16vcpu-ubuntu-2404-arm"]]],
    ["windows.yml", [["gpui-x64-build", "package_build", "blacksmith-8vcpu-windows-2025"], ["gpui-x64", "package_build", "windows-latest"], ["gpui-arm64-build", "arm64_build", "blacksmith-8vcpu-windows-2025"], ["gpui-arm64", "arm64_build", "windows-11-arm"]]],
  ]) {
    const text = workflow(name);
    assert.match(text, /^      package_build: \$\{\{ steps\.depth\.outputs\.package_build \}\}$/m);
    assert.match(text, /core\.setOutput\("package_build", build \? "true" : "false"\);/);
    assert.match(text, /^      arm64_build: \$\{\{ steps\.depth\.outputs\.arm64_build \}\}$/m);
    assert.match(text, /core\.setOutput\("arm64_build", arm64 \? "true" : "false"\);/);
    assert.match(text, /full = build = arm64 = fullCi;/, `${name}: full-ci runs everything`);
    assert.match(text, /full = build = arm64 = true;\n/, `${name}: a diff that fails runs everything`);
    for (const [id, output, builder] of jobs) {
      const job = text.match(new RegExp(`^  ${id}:\\n((?: {4}[^\\n]*\\n|\\n)+)`, "m"))?.[1];
      assert.ok(job, `${name} has a ${id} job`);
      const prefix = name === "linux.yml" && id === "gpui-x64"
        ? "needs.identity.outputs.package_build == 'true' && inputs.version != '' && 'blacksmith-16vcpu-ubuntu-2404' || "
        : "";
      assert.ok(job.includes(prefix));
      const runner = job.replace(prefix, "").match(new RegExp(`^    runs-on: \\$\\{\\{ needs\\.identity\\.outputs\\.${output} == 'true' && '([^']+)' \\|\\| 'ubuntu-24\\.04' \\}\\}$`, "m"));
      assert.ok(runner, `${name} ${id} picks a free runner when it builds nothing`);
      assert.equal(runner[1], builder);
      assert.match(job, new RegExp(`^      PACKAGE_BUILD: \\$\\{\\{ needs\\.identity\\.outputs\\.${output} \\}\\}$`, "m"));
    }
    const buildJob = name === "windows.yml" ? "\n  gpui-x64-build:\n" : "\n  gpui-x64:\n";
    const steps = text.slice(text.indexOf(buildJob));
    const build = steps.indexOf("        id: build\n");
    const throughBuild = steps.slice(steps.indexOf("\n    steps:"), steps.indexOf("\n      - ", build));
    const unguarded = throughBuild.split(/\n      - /).slice(1).filter((step) => !/^(?:[^\n]*\n {8})*?if: [^\n]*env\.PACKAGE_BUILD [!=]= 'true'/.test(step));
    assert.deepEqual(unguarded.map((step) => step.split("\n")[0]), [], `${name}: every step through the build waits for PACKAGE_BUILD`);
    assert.match(steps.slice(build), /^        id: build\n        if: env\.PACKAGE_BUILD == 'true'\n/);
    if (name === "windows.yml") {
      assert.match(steps, /^      - uses: \.\/\.github\/actions\/rust-cache-save\n        if: env\.PACKAGE_BUILD == 'true'\n/m, `${name}: the local cache action needs the checkout the skip leaves out`);
    } else {
      assert.match(steps, /^        if: env\.PACKAGE_BUILD == 'true' && /m, `${name}: sticky disk mount waits for PACKAGE_BUILD`);
    }
  }
});

test("linux.yml and windows.yml never cancel in-progress main pushes and Linux separates zigbuild sticky targets", (t) => {
  for (const name of ["linux.yml", "windows.yml"]) {
    const doc = YAML.parse(workflow(name));
    assert.equal(doc.concurrency["cancel-in-progress"], "${{ github.event_name == 'pull_request' }}", name);
  }
  const linux = YAML.parse(workflow("linux.yml")).jobs;
  const finish = linux["gpui-x64"].steps.find((step) => step.run?.includes("gpui-cache-times.py restore")).run;
  const build = linux["gpui-x64"].steps.find((step) => step.id === "build").run;
  const dir = mkdtempSync(join(tmpdir(), "linux-sticky-mode-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "sources.status"), "0\n");
  writeFileSync(join(dir, "sources.log"), "");
  for (const [full, release, expected] of [
    ["false", "false", `${dir}/target/gpui-source-times.json`],
    ["true", "false", `${dir}/target-zigbuild/gpui-source-times.json`],
    ["true", "true", `${dir}/target-zigbuild/gpui-source-times-release.json`],
  ]) {
    const res = spawnSync("bash", ["-euc", `python3() { echo "$5"; }\n${finish}`], {
      encoding: "utf8",
      env: { ...process.env, RUNNER_TEMP: dir, STICKY_ROOT: dir, GITHUB_SHA: "abc", FULL: full, RELEASE_MODE: release },
    });
    assert.equal(res.status, 0, res.stderr);
    assert.equal(res.stdout.trim(), expected);
  }
  assert.match(build, /target-zigbuild/);
  assert.match(build, /gpui-source-times-release\.json/);
  const scriptsJob = linux["gpui-scripts"];
  const scriptsCheckout = scriptsJob.steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  assert.equal(scriptsCheckout.with.filter, "blob:none");
  assert.ok(scriptsCheckout.with["sparse-checkout"]);
  const scriptsSelected = sparseSelection(t, () => scriptsCheckout.with);
  const scriptFixtures = [
    "infra/site/nginx.conf",
    "apps/site/public/rpm/ardia.repo",
    "crates/ardia-app/src/linux_update_kind.rs",
    "crates/ardia-app/src/sync_engine/actions/platform/linux_reauth.rs",
    "engine/ardiacore-linux/src/ardia/linux/ac_linux_import_readers.cc",
    "engine/chromium/src/chrome/app/theme/chromium/product_logo_256.png",
  ];
  assert.deepEqual(scriptsSelected("gpui-scripts", scriptFixtures), scriptFixtures);
  const aptStart = scriptsJob.steps.findIndex((step) => step.id === "apt-start");
  const setupNode = scriptsJob.steps.findIndex((step) => step.uses?.startsWith("actions/setup-node@"));
  const aptWait = scriptsJob.steps.findIndex((step) => step.name === "Wait for script test tools");
  assert.ok(aptStart >= 0 && aptStart < setupNode && setupNode < aptWait);
  const windows = YAML.parse(workflow("windows.yml")).jobs;
  for (const cpu of ["x64", "arm64"]) {
    const { steps } = windows[`gpui-${cpu}-build`];
    const probe = steps.findIndex((step) => step.id === "python");
    const setup = steps.findIndex((step) => step.uses?.startsWith("actions/setup-python@"));
    assert.ok(probe >= 0 && setup === probe + 1);
    assert.equal(steps[setup].if, "env.PACKAGE_BUILD == 'true' && steps.python.outputs.ready != 'true'");
  }
});

test("Windows main push narrows arm64 builds to ARM64-impacting paths", async () => {
  const depth = YAML.parse(workflow("windows.yml")).jobs.identity.steps.find((step) => step.id === "depth").with.script;
  const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;
  const run = async (changed, planResult) => {
    const outputs = {};
    const execFileSync = (cmd, args) => {
      if (cmd === "git" && args[0] === "cat-file") return "";
      if (cmd === "python3") return JSON.stringify(planResult);
      if (cmd === "git" && args[0] === "diff") return changed.join("\0") + "\0";
      throw new Error(`unexpected ${cmd} ${args.join(" ")}`);
    };
    const fn = new AsyncFunction("require", "context", "core", "process", "github", depth);
    await fn(
      (mod) => (mod === "child_process" ? { execFileSync } : {}),
      { eventName: "push", payload: { forced: false } },
      { setOutput: (k, v) => { outputs[k] = v; }, info: () => {}, warning: () => {} },
      { env: { BEFORE: "1".repeat(40) } },
      {},
    );
    return outputs;
  };
  assert.equal((await run(["scripts/windows/smoke-gpui.ps1"], { full: true, build: true })).arm64_build, "false");
  assert.equal((await run(["scripts/windows/peek-clicks-gpui.ps1"], { full: true, build: true })).arm64_build, "false");
  assert.equal((await run(["scripts/windows/windows.md"], { full: true, build: true })).arm64_build, "false");
  assert.equal((await run(["scripts/windows/gpui-layout.test.ps1"], { full: true, build: true })).arm64_build, "false");
  assert.equal((await run(["scripts/windows/engine/prebuilt.json"], { full: true, build: true })).arm64_build, "true");
  assert.equal((await run(["scripts/windows/installer/Ardia.iss"], { full: true, build: true })).arm64_build, "true");
  assert.equal((await run(["scripts/windows/assemble-gpui.ps1"], { full: true, build: true })).arm64_build, "true");
  assert.equal((await run(["scripts/windows/app-symbols.mjs"], { full: true, build: true })).arm64_build, "true");
  assert.equal((await run([".github/workflows/windows.yml"], { full: true, build: true })).arm64_build, "true");
  assert.equal((await run(["engine/chromium/src/chrome/browser/ardia/ac_downloads.cc"], { full: true, build: true })).arm64_build, "true");
  assert.equal((await run(["crates/ardia-engine/src/lib.rs"], { full: false, build: true })).arm64_build, "false");
});

test("gpui.yml cancels superseded pull requests, finishes in-flight main pushes, and isolates every release tag run", () => {
  assert.deepEqual(YAML.parse(workflow("gpui.yml")).concurrency, {
    group: "gpui-${{ github.ref_type == 'tag' && github.run_id || github.ref }}${{ github.event.pull_request.draft && '-draft' || '' }}",
    "cancel-in-progress": "${{ github.event_name == 'pull_request' }}",
  });
});

test("gpui.yml runs a main push only on its pull request paths and every release tag in full", () => {
  const text = workflow("gpui.yml");
  assert.match(text, /^  pull_request:\n    types: [^\n]*\n    paths: &gpui$/m);
  assert.match(text, /^  push:\n    branches: \[main\]\n    tags: \["v\*"\]\n    paths: \*gpui$/m, "GitHub doesn't apply path filters to tag pushes, so a release tag runs everything");
  const triggers = triggerPaths(text, "pull_request");
  for (const path of ["apps/iphone/App/Assets.xcassets/Icon.png", "apps/site/icons/file", "apps/phone/android/resources/image", "packages/phone/app.icns"]) {
    assert.ok(!matched(triggers, path), path);
  }
  for (const path of tracked().filter((path) => /^(crates|third_party|engine)\/.*(\/(icons|resources)\/|\.icns$)/.test(path))) {
    assert.ok(matched(triggers, path), path);
  }
  for (const path of ["crates/ardia-app/src/probe.rs", "crates/ardia-mobile-sync/tests/vectors/crypto.json", "third_party/gpui/gpui/src/probe.rs", "Cargo.lock", ".github/workflows/gpui.yml", "scripts/linux/apt-install.sh", "scripts/linux/install.sh", "scripts/linux/package.py", "scripts/linux/linux_formats.py", "scripts/linux/rpm/ardia.repo", "scripts/windows/sign-update.mjs", "scripts/release/windows-feeds.sh"]) assert.ok(matched(triggers, path), `${path} starts gpui.yml`);
  for (const path of ["version.env", "apps/site/src/content/release-notes/0.0.0-nightly.1.md", "apps/phone/src/lib/probe.ts", "crates/ardia-mobile/src/lib.rs", "crates/ardia-mobile/resources/icon.png", "crates/ardia-mobile-store/src/lib.rs", "crates/ardia-uniffi-bindgen/src/main.rs", "scripts/linux/build-gpui.sh", "scripts/windows/make-installer.ps1", "scripts/windows/engine/accepted-patches.txt", "scripts/release/windows-installer.sh"]) assert.ok(!matched(triggers, path), `${path} leaves gpui.yml alone, and release preflight carries the run over`);
  const plannerCheck = spawnSync("python3", ["-IB", "-c", `
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("gpui_plan", sys.argv[1])
planner = importlib.util.module_from_spec(spec)
spec.loader.exec_module(planner)
paths = json.load(sys.stdin)
packages = planner.cargo_packages()
print(json.dumps([p for p in paths if not planner.is_gpui_input(packages, p)]))
`, join(REPO, "scripts/ci/gpui-plan.py")], {
    input: JSON.stringify(tracked().filter((path) => matched(triggers, path))),
    encoding: "utf8",
  });
  assert.equal(plannerCheck.status, 0, plannerCheck.error?.message ?? plannerCheck.stderr);
  assert.deepEqual(JSON.parse(plannerCheck.stdout), [], "every tracked file that starts gpui.yml is recognized by gpui-plan.py");
  for (const script of ["scripts/build-gpui-macos.sh", "scripts/gpui-checks.sh"]) {
    const sourced = [...readFileSync(join(REPO, script), "utf8").matchAll(/^\. "\$repo\/(scripts\/lib\/[\w.-]+)"$/gm)].map(([, path]) => path);
    assert.ok(sourced.length, `${script} still sources shared helpers`);
    for (const path of sourced) assert.ok(matched(triggers, path), `${script} sources ${path}, so a change to it starts gpui.yml`);
  }
  assert.match(workflow("release.yml"), /awk '\/\^    paths: &gpui\$\//, "release preflight reads the same path list to carry a run over");
  assert.match(workflow("release.yml"), /if \(sub\(\/\^!\/, ""\)\) print ":\(exclude,glob\)" \$0; else print ":\(glob\)" \$0;/, "release preflight translates negated gpui paths into git exclude pathspecs");
});

test("Checks keeps every root test and downloads release movies only on shard one", (t) => {
  const checkout = YAML.parse(workflow("checks.yml")).jobs.repo.steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const rules = checkout["sparse-checkout"];
  const conditional = /\$\{\{ matrix.shard == 1 && '([^']+)' \|\| '([^']+)' \}\}/;
  assert.match(rules, conditional);
  const selected = sparseSelection(t, (id) => ({ ...checkout, "sparse-checkout": rules.replace(conditional, id === "one" ? "$1" : "$2") }));
  const files = tracked();
  const tests = readRootTestGlobs().map(globToRegExp);
  const required = files.filter((file) => tests.some((pattern) => pattern.test(file)));
  const videos = files.filter((file) => /^apps\/site\/public\/release-videos\/.*\.mp4$/.test(file));
  assert.ok(required.length > 100 && videos.length > 0);
  const probe = [...required, ...videos, "apps/videos/public/launch/daybreak.mp4", "apps/iphone/store/screenshots/phone/example.png"];
  assert.deepEqual(selected("one", probe), [...required, ...videos]);
  assert.deepEqual(selected("others", probe), required);

  const checkCheckout = YAML.parse(workflow("checks.yml")).jobs.check.steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  assert.equal(checkCheckout.filter, "blob:none");
  const checkSelected = sparseSelection(t, () => checkCheckout);
  const checkRequired = [
    ".github/actions/tune-runner/action.yml",
    "scripts/ci/tune-runner.sh",
    "package.json",
    "pnpm-lock.yaml",
    "pnpm-workspace.yaml",
    "turbo.json",
    "tsconfig.base.json",
    "packages/core/package.json",
    "packages/core/src/url.ts",
    "packages/sync/package.json",
    "packages/sync/src/scope.ts",
    "packages/shaders/package.json",
    "scripts/security/hostile-inputs.mjs",
  ];
  assert.deepEqual(
    checkSelected("check", [...checkRequired, "apps/videos/public/launch/daybreak.mp4", "crates/ardia-app/src/main.rs", "engine/patches/series", "packages/shaders/src/meadow.wgsl"]),
    checkRequired,
  );

  const convCheckout = YAML.parse(workflow("conventions.yml")).jobs.conventions.steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  assert.equal(convCheckout.filter, "blob:none");
  const convSelected = sparseSelection(t, () => convCheckout);
  const convRequired = [
    "apps/browser/src/conventions.test.mjs",
    "apps/videos/scripts/check-design.mjs",
    "apps/videos/src/design/system.json",
    "apps/iphone/store/screenshots/iphone-medium/01-shot.png",
    "scripts/ci/linux-node24.sh",
  ];
  assert.deepEqual(
    convSelected("conv", [...convRequired, "apps/videos/public/launch/daybreak.mp4", "apps/site/public/release-videos/release-0246.mp4"]),
    convRequired,
  );
});

test("the repository job starts on every test test:root runs and every repository file those tests name", () => {
  const script = JSON.parse(readFileSync(join(REPO, "package.json"), "utf8")).scripts["test:root"];
  const tokens = script.trim().split(/\s+/);
  const globs = tokens.slice(tokens.indexOf("--test") + 1).filter((token) => !token.startsWith("-")).map((token) => token.replace(/^"|"$/g, ""));
  const repo = changeFilters(workflow("checks.yml")).repo;
  const runs = globs.flatMap((glob) => {
    const fixed = glob.split("/").findIndex((part) => part.includes("*"));
    const dir = fixed < 0 ? posix.dirname(glob) : glob.split("/").slice(0, fixed).join("/");
    return filesUnder(dir, () => true).filter((path) => globPattern(glob).test(path));
  });
  assert.ok(runs.length > 10, "test:root still finds its tests");
  for (const path of runs) assert.ok(matched(repo, path), `a change to ${path} runs the repository job`);
  assertRepoJobStartsOnNamedPaths(repo, runs);
});

test("the repository job isn't asked to start on a folder an install adds under a path a root test names", () => {
  const root = mkdtempSync(join(tmpdir(), "workflow-paths-"));
  try {
    mkdirSync(join(root, "apps/site/node_modules/real"), { recursive: true });
    writeFileSync(join(root, "apps/site/build.mjs"), "");
    writeFileSync(join(root, "named.test.mjs"), 'const files = ["apps/site/node_modules", "apps/site/node_modules/real", "apps/site/build.mjs"];\n');
    const repo = changeFilters(workflow("checks.yml")).repo;
    assertRepoJobStartsOnNamedPaths(repo, ["named.test.mjs"], root);
    assert.deepEqual(repoPathsNamedIn(["named.test.mjs"], root), ["apps/site/build.mjs"]);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("the repository job starts on the parity doc, the promises lock and every test either one cites", () => {
  const repo = changeFilters(workflow("checks.yml")).repo;
  const locked = parseLock(readFileSync(join(REPO, LOCK), "utf8")).map((promise) => promise.file);
  const cited = citations(readFileSync(join(REPO, DOC), "utf8")).found.map((citation) => citation.file);
  assert.ok(locked.length > 0 && cited.length > 0, "the lock and the doc still name their tests");
  for (const path of [DOC, LOCK, ...locked, ...cited]) assert.ok(matched(repo, path), `a change to ${path} runs the repository job`);
});

test("the conventions check runs on every pull request and push to main, with no paths filter and no install", () => {
  const text = workflow("conventions.yml");
  assert.match(text, /^on:\n  pull_request:\n  push:\n    branches: \[main\]\n\n/m, "no paths filter, so a file in a new folder is checked too");
  assert.match(text, /apps\/browser\/src\/conventions\.test\.mjs/);
  assert.doesNotMatch(text, /pnpm install|npm ci|paths:/);
});

test("the weekly expiry run lists skips past their date in its summary, without an install", () => {
  const text = workflow("expiring-skips.yml");
  assert.match(text, /^  schedule:\n    - cron: "[^"]+"\n  workflow_dispatch:\n/m);
  assert.match(text, /\n        run: node apps\/browser\/src\/conventions\.test\.mjs --expired --summary "\$GITHUB_STEP_SUMMARY"\n/);
  assert.doesNotMatch(text, /pnpm install|npm ci/);
});

test("Deploy starts on main only for the paths one of its services deploys from", () => {
  const text = workflow("deploy.yml");
  assertTriggersMatchFilters(triggerPaths(text, "push"), changeFilters(text), ".github/workflows/deploy.yml");
});

test("the path globs these tests use read like GitHub's", () => {
  assert.ok(matched(["packages/*/src/**", "!packages/phone/**"], "packages/core/src/a.ts"));
  assert.ok(!matched(["packages/*/src/**", "!packages/phone/**"], "packages/phone/src/a.ts"));
  assert.ok(!matched(["packages/*/package.json"], "packages/core/src/package.json"));
  assert.ok(matched(["**/*.test.*"], "example.test.mjs"));
  assert.ok(matched(["**/*.test.*"], "apps/browser/src/a/b.test.mjs"));
  assert.ok(!matched(["**/*.test.*"], "apps/browser/src/a/b.mjs"));
  const repo = changeFilters(workflow("checks.yml")).repo;
  for (const path of ["apps/phone/android/app/src/test/java/com/ardia/browser/android/ShareSheetTest.kt", "apps/phone/test/release/a.test.sh", "engine/x/tests/test_a.py", "packages/sync/tests/ATests.swift"]) assert.ok(matched(repo, path), `a change to ${path} runs the repository job`);
  assert.equal(relative(REPO, dirname(fileURLToPath(import.meta.url))), "scripts/ci");
});

test("Rust sparse checkouts include each job's actions, build inputs and cross-platform fixtures", (t) => {
  const { jobs } = YAML.parse(workflow("rust.yml"));
  const checkout = (id) => jobs[id].steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  const selected = sparseSelection(t, checkout);
  const keys = ["scripts/linux/linux-update.pem", "scripts/windows/windows-update.pem"];
  const logo = "engine/chromium/src/chrome/app/theme/chromium/product_logo_256.png";
  const hostile = "scripts/security/hostile-inputs.mjs";
  const imports = ["scripts/ci/core-smoke.sh", hostile, "engine/ardiacore-linux/tests/fixtures/import_base.h",
    "engine/ardiacore-linux/src/ardia/linux/ac_linux_import_formats.cc", "engine/ardiacore-linux/src/ardia/linux/ac_linux_import_formats.h"];
  const inputs = {
    gate: [".github/vouch/vouch.cjs", ".github/TEAM.td", ".github/VOUCHED.td"],
    changes: [".github/workflows/rust.yml"],
    "core-linux": [...keys, ...imports, "scripts/ci/linux-node24.sh", logo, ".github/workflows/release.yml", "scripts/windows/sign-update.test.mjs",
      "scripts/windows/sign-update.mjs", "scripts/linux/package.py", "scripts/linux/update-verify.sh", "engine/ardiacore-linux/copies.tsv",
      "engine/ardiacore-linux/src/ardia/linux/ac_linux_sync_keys.cc", "engine/ardiacore-linux/src/ardia/linux/ac_linux_sync_keys.h",
      "engine/ardiacore-linux/src/ardia/linux/ac_linux_self_update_policy.h", "packages/sync/tests/fixtures/sync-vectors/expected.json",
      "packages/sync/ios/Core/Wordlist.swift", "packages/phone/android/src/main/java/com/ardia/sync/core/Wordlist.kt"],
    "core-linux-exports": [...keys, "packages/core-rs/tests/check_exports.py"],
    "core-linux-boringssl": ["packages/core-rs/tests/boringssl/check.sh"],
    "core-macos": ["scripts/ci/core-smoke.sh", "packages/import/ios/Core/NetscapeBookmarks.swift"],
    "core-windows": [...keys, hostile],
    "linux-update-helper": [logo, "scripts/ci/linux-node24.sh", "scripts/linux/update-helper-test.sh", "scripts/linux/arch/PKGBUILD", "scripts/linux/linux_formats_test.py",
      "packages/core-rs/crates/ardia-update-verify/src/main.rs"],
  };
  for (const [id, { steps }] of Object.entries(jobs)) {
    assert.equal(checkout(id).filter, "blob:none");
    assert.equal(checkout(id)["persist-credentials"], false);
    const required = [...inputs[id], ...steps.filter((step) => step.uses?.startsWith("./")).map((step) => step.uses.slice(2) + "/action.yml")];
    if (steps.some((step) => step.uses === "./.github/actions/tune-runner")) {
      required.push("scripts/ci/tune-runner.sh", "scripts/ci/rustup.sh", "packages/core-rs/Cargo.lock", "packages/core-rs/rust-toolchain.toml");
    }
    for (const file of ["scripts/ci/gpui-cache-times.py", "scripts/linux/apt-install.sh"]) {
      if (steps.some((step) => step.run?.includes(file))) required.push(file);
    }
    assert.deepEqual(selected(id, [...required, "apps/site/package.json", "crates/ardia-app/src/main.rs", "third_party/gpui/Cargo.toml", "engine/patches/series"]), required, id);
  }
});

test("rust-env stages the installed nextest executable at the cache path before saving", (t) => {
  const { steps } = YAML.parse(repoFile(".github/actions/rust-env/action.yml")).runs;
  const index = steps.findIndex((step) => step.id === "nextest-cache");
  const [restore, install, stage, save] = steps.slice(index, index + 4);
  assert.equal(install.uses, "./.github/actions/rust-env/install-nextest");
  assert.equal(stage.shell, "bash");
  assert.match(save.uses, /^actions\/cache\/save@/);
  assert.equal(save.with.path, restore.with.path);
  assert.equal(save.with.path, "~/.cargo/bin/cargo-nextest${{ runner.os == 'Windows' && '.exe' || '' }}");
  const dir = mkdtempSync(join(tmpdir(), "nextest-cache-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const os of ["macOS", "Linux", "Windows"]) {
    const home = join(dir, os);
    const bin = join(home, ".install-action", "bin");
    const name = os === "Windows" ? "cargo-nextest.exe" : "cargo-nextest";
    const cargo = join(home, ".cargo", "bin");
    mkdirSync(bin, { recursive: true });
    writeFileSync(join(bin, name), os, { mode: 0o755 });
    for (const source of [bin, cargo]) {
      const result = spawnSync("bash", ["-c", stage.run], {
        encoding: "utf8", env: { ...process.env, HOME: home, RUNNER_OS: os, PATH: source + ":/usr/bin:/bin" },
      });
      assert.equal(result.status, 0, result.stderr);
      assert.equal(readFileSync(join(cargo, name), "utf8"), os);
      assert.ok(statSync(join(cargo, name)).mode & 0o111);
    }
  }
});

test("Rust restores pinned nextest binaries and fills misses only on main pushes", () => {
  const { jobs } = YAML.parse(workflow("rust.yml"));
  for (const id of ["core-linux", "core-windows"]) {
    const { steps } = jobs[id];
    const index = steps.findIndex((step) => step.uses?.startsWith("taiki-e/install-action@") && step.with.tool.startsWith("cargo-nextest@"));
    const [restore, install, save] = steps.slice(index - 1, index + 2);
    assert.match(restore.uses, /^actions\/cache\/restore@/);
    assert.equal(restore.id, "nextest-cache");
    assert.equal(restore.with.key, "nextest-v1-${{ runner.os }}-${{ runner.arch }}-" + install.with.tool.split("@")[1]);
    assert.equal(restore.with.path, "~/.cargo/bin/cargo-nextest${{ runner.os == 'Windows' && '.exe' || '' }}");
    assert.equal(install.if, "steps.nextest-cache.outputs.cache-hit != 'true'");
    assert.match(save.uses, /^actions\/cache\/save@/);
    assert.equal(save.if, "${{ success() && github.event_name == 'push' && github.ref == 'refs/heads/main' && steps.nextest-cache.outputs.cache-hit != 'true' }}");
    assert.deepEqual(save.with, { path: restore.with.path, key: "${{ steps.nextest-cache.outputs.cache-primary-key }}" });
  }
});

test("Rust weekly archive restores stay within their package set and BoringSSL probes actual build tools", (t) => {
  const { jobs } = YAML.parse(workflow("rust.yml"));
  for (const job of Object.values(jobs)) {
    for (const step of job.steps.filter((step) => step.with?.key?.startsWith("apt-v"))) {
      assert.equal(step.with["restore-keys"], step.with.key.split("${{ steps.apt.outputs.week }}")[0]);
    }
  }
  const helper = jobs["linux-update-helper"].steps.find((step) => step.id === "apt-cache");
  assert.equal(helper.with["restore-keys"], "update-helper-debs-v1-");
  const { steps, env } = jobs["core-linux-boringssl"];
  const probe = steps.find((step) => step.id === "apt");
  const setup = steps.find((step) => step.run?.includes("apt-install.sh"));
  assert.ok(steps.indexOf(probe) > steps.findIndex((step) => step.id === "boringssl-cache"));
  assert.equal(steps.find((step) => step.id === "apt-cache").if, "steps.apt.outputs.ready != 'true'");
  assert.equal(setup.env.BUILD_DEPS_READY, "${{ steps.apt.outputs.ready }}");
  assert.equal(steps.find((step) => step.run === "tests/boringssl/check.sh").if, undefined);
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "boringssl ")));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const cwd = join(dir, "packages/core-rs");
  const stub = (name, body) => {
    const path = join(dir, name);
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, "#!/bin/bash\n" + body + "\n", { mode: 0o755 });
  };
  stub("scripts/linux/apt-install.sh", 'echo "$*"');
  stub(`.cache/ardia-bindgen-cli-${env.BINDGEN_CLI_VERSION}/bin/bindgen`, `
    if [[ $1 == --version ]]; then echo "bindgen $BINDGEN_CLI_VERSION"; exit 0; fi
    [[ $CASE != libclang && $* == "--formatter none /usr/include/stdint.h" ]]
  `);
  const build = join(cwd, "target/boringssl-build-clang");
  mkdirSync(join(cwd, "target/boringssl-src"), { recursive: true });
  writeFileSync(join(cwd, "target/boringssl-src/CMakeLists.txt"), "fixture");
  for (const scenario of ["cold", "missing-ninja", "invalid", "libclang", "warm"]) {
    if (scenario !== "cold") {
      mkdirSync(build, { recursive: true });
      writeFileSync(join(build, "CMakeCache.txt"), "CMAKE_CACHEFILE_DIR:INTERNAL=" + build + "\n");
    }
    const ninjaSetup = scenario === "missing-ninja"
      ? 'command() { if [[ "$1" == -v && "$2" == ninja ]]; then return 1; fi; builtin command "$@"; }'
      : 'ninja() { [[ "$CASE" != invalid ]]; }';
    const result = spawnSync("bash", ["-ec", `
      ${ninjaSetup}
      cmake() { echo "cmake version 3.31.6"; }
      clang() { :; }
      clang++() { :; }
      go() { :; }
      rustup() { :; }
      rustc() { :; }
      cargo() { :; }
      ( ${probe.run} )
      BUILD_DEPS_READY=$(sed -n 's/^ready=//p' "$GITHUB_OUTPUT")
      ${setup.run}
    `], { cwd, encoding: "utf8", env: { ...process.env, ...env, HOME: dir, CHANNEL: "fixture", CASE: scenario,
      GITHUB_OUTPUT: join(dir, scenario), GITHUB_ENV: join(dir, "env") } });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(result.stdout.trim(), scenario === "warm" ? "" : "cmake ninja-build clang libclang-dev", scenario);
    assert.equal(existsSync(build), ["missing-ninja", "libclang", "warm"].includes(scenario), scenario);
  }
});

test("Rust on Linux shares a complete toolchain and offline mold archives from successful main setup", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "rust-setup-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const { jobs } = YAML.parse(workflow("rust.yml"));
  const { steps } = jobs["core-linux"];
  const toolchain = steps.find((step) => step.id === "rustup-cache");
  const apt = steps.find((step) => step.id === "apt-cache");
  assert.match(toolchain.with.key, /rustfmt-clippy-llvm-tools-x86_64-unknown-linux-musl-.*rust-toolchain\.toml/);
  assert.match(apt.with.key, /rust-mold-offline-.*outputs.week/);
  for (const restore of [toolchain, apt]) {
    const save = steps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.path === restore.with.path);
    assert.equal(save.with.key, "${{ steps." + restore.id + ".outputs.cache-primary-key }}");
    assert.match(save.if, /success\(\).*github.event_name == 'push'.*refs\/heads\/main/);
    const exports = jobs["core-linux-exports"].steps.filter((step) => step.with?.path === restore.with.path);
    assert.equal(exports.length, 1);
    assert.equal(exports[0].with.key, restore.with.key);
    assert.match(exports[0].uses, /^actions\/cache\/restore@/);
  }
  for (const id of ["core-linux", "core-linux-exports"]) {
    const setup = jobs[id].steps.find((step) => step.run?.includes("apt-install.sh mold"));
    assert.equal(setup.env.ARDIA_APT_OFFLINE, "1");
    assert.match(setup.env.ARDIA_APT_CACHE_READ_ONLY, id === "core-linux" ? /github.event_name != 'push'.*cache-hit/ : /^true$/);
    const warm = [
      "mold() { :; }", "rustc() { :; }", "cargo() { :; }",
      'rustup() { case "$1" in component) printf "rustfmt\\nclippy\\nllvm-tools-preview\\n" ;; target) echo x86_64-unknown-linux-musl ;; run) return 0 ;; *) return 1 ;; esac; }',
    ];
    const result = spawnSync("bash", ["-ec", [...warm, setup.run].join("\n")], {
      cwd: dir, encoding: "utf8", env: { ...process.env, RUNNER_TEMP: dir, GITHUB_ENV: join(dir, "env"), CHANNEL: "test" },
    });
    assert.equal(result.status, 0, result.stdout + result.stderr);
  }
});

for (const [file, id] of [["rust.yml", "core-linux"], ["rust.yml", "linux-update-helper"], ["gpui.yml", "lint"], ["conventions.yml", "conventions"]]) test(`${id} uses Node 24 from PATH or the Ubuntu tool cache before setup-node`, (t) => {
  const { steps, defaults } = YAML.parse(workflow(file)).jobs[id];
  const probe = steps.find((step) => step.id === "node");
  const fallback = steps.find((step) => step.uses?.startsWith("actions/setup-node@"));
  assert.equal(fallback.if, "steps.node.outputs.ready != 'true'");
  assert.equal(fallback.with["node-version"], 24);
  for (const [path, cache] of [[24, 24], [24, 22], [22, 24], [22, 22]]) {
    const dir = mkdtempSync(join(tmpdir(), "rust node "));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const bin = join(dir, "node/24.12.0/x64/bin");
    mkdirSync(bin, { recursive: true });
    const stub = (folder, major) => writeFileSync(join(folder, "node"), "#!/bin/sh\necho v" + major + ".12.0\n", { mode: 0o755 });
    const pathBin = join(dir, "bin");
    mkdirSync(pathBin);
    stub(pathBin, path);
    stub(bin, cache);
    const env = { HOME: dir, PATH: pathBin + ":/usr/bin:/bin", RUNNER_TOOL_CACHE: dir, GITHUB_OUTPUT: join(dir, "output"), GITHUB_PATH: join(dir, "path") };
    for (const file of [env.GITHUB_OUTPUT, env.GITHUB_PATH]) writeFileSync(file, "");
    const result = spawnSync("/bin/bash", ["-exc", probe.run], { encoding: "utf8", env, cwd: join(REPO, defaults?.run?.["working-directory"] ?? "") });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(env.GITHUB_OUTPUT, "utf8").trim(), path === 24 || cache === 24 ? "ready=true" : "", result.stderr);
    assert.equal(readFileSync(env.GITHUB_PATH, "utf8").trim(), path !== 24 && cache === 24 ? bin : "");
  }
});

test("Rust smoke suites isolate outputs and report every failure in launch order", (t) => {
  const { jobs } = YAML.parse(workflow("rust.yml"));
  const dir = mkdtempSync(join(tmpdir(), "core smoke "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const stub = (name, body) => writeFileSync(join(dir, name), [
    "#!/bin/bash", "set -eu",
    'if [[ $1 == -I && $2 == - ]]; then PATH="$ORIGINAL_PATH" exec python3 "$@"; fi',
    'echo "suite=$(basename "$TMPDIR") $*"', body,
  ].join("\n"), { mode: 0o755 });
  stub("node", "exit 23");
  stub("python3", 'if [[ $2 == tests/import-* ]]; then echo "$ARDIA_REQUIRE_IMPORT_CROSSCHECK"; fi');
  for (const compiler of ["cc", "c++"]) stub(compiler, 'if [[ $TMPDIR == */apple-core ]]; then exit 17; fi\nln -s /usr/bin/true "$TMPDIR/smoke"');
  for (const platform of ["linux", "macos"]) {
    const step = jobs["core-" + platform].steps.find((step) => step.run?.includes("core-smoke.sh"));
    const result = spawnSync("bash", ["-ec", step.run], {
      cwd: join(REPO, "packages/core-rs"), encoding: "utf8", timeout: 30000,
      env: { ...process.env, RUNNER_TEMP: dir, ORIGINAL_PATH: process.env.PATH, PATH: dir + ":" + process.env.PATH },
    });
    assert.equal(result.status, 1, result.stdout + result.stderr);
    const groups = [...result.stdout.matchAll(/^::group::(\S+) \(exit \d+\)\nsuite=(\S+)/gm)];
    assert.deepEqual(groups.map((match) => match[1]), groups.map((match) => match[2]));
    assert.match(result.stdout, /::error::apple-core failed with exit code 17\n::group::apple-import \(exit 0\)/);
    if (platform === "linux") {
      assert.match(result.stdout, /::group::import-netscape-LinuxNetscapeBookmarks /);
      assert.match(result.stdout, /::group::import-netscape-RustNetscapeBookmarksThroughTheCAbi /);
      assert.match(result.stdout, /::group::import-bookmarks-RustChromiumBookmarksThroughTheCAbi /);
      assert.match(result.stdout, /::group::import-bookmarks-HostileInputsThroughTheCAbi /);
      assert.doesNotMatch(result.stdout, /Swift(?:Netscape|Chromium)Bookmarks/);
      assert.match(result.stdout, /::error::windows-sign failed with exit code 23[\s\S]*::group::import-cpp-asan .*\n.*-fsanitize=address,undefined/);
      assert.match(result.stdout, /^rust,linux$/m);
      assert.match(result.stdout, /^rust$/m);
    } else {
      assert.match(result.stdout, /::group::import-netscape-SwiftNetscapeBookmarks /);
      assert.match(result.stdout, /::group::import-bookmarks-SwiftChromiumBookmarks /);
      assert.doesNotMatch(result.stdout, /LinuxNetscapeBookmarks|Rust(?:Netscape|Chromium)BookmarksThroughTheCAbi|HostileInputsThroughTheCAbi/);
      assert.match(result.stdout, /^swift$/m);
      assert.doesNotMatch(result.stdout, /^rust/m);
    }
  }
});

test("Rust isolates the export builds and restores the same BoringSSL inputs main saves", () => {
  const jobs = YAML.parse(workflow("rust.yml")).jobs;
  const exports = jobs["core-linux-exports"];
  assert.deepEqual(exports.strategy.matrix.suite, ["ffi", "workspace"]);
  assert.equal(exports.strategy["fail-fast"], false);
  const checks = exports.steps.filter((step) => step.run?.includes("tests/check_exports.py"));
  assert.deepEqual(checks.map((step) => step.if), ["matrix.suite == 'ffi'", "matrix.suite == 'ffi'", "matrix.suite == 'workspace'"]);
  assert.match(checks[0].run, /cargo build --locked --release -p ardia-ffi/);
  assert.match(checks[1].run, /--profile release-fast --all-targets -p ardia-ffi/);
  assert.match(checks[1].run, /tests\/check_exports\.py --profile release-fast/);
  assert.match(checks[2].run, /--profile release-fast --workspace --all-targets --all-features/);
  assert.match(checks[2].run, /tests\/check_exports\.py --profile release-fast/);
  assert.match(exports.steps.find((step) => step.id === "cache").with.key, /matrix.suite/);
  const checkExportsUnit = spawnSync("python3", ["-I", "packages/core-rs/tests/test_check_exports.py"], { cwd: REPO, encoding: "utf8" });
  assert.equal(checkExportsUnit.status, 0, checkExportsUnit.stdout + checkExportsUnit.stderr);
  const { steps } = jobs["core-linux-boringssl"];
  const setup = steps.find((step) => step.run?.includes("apt-install.sh"));
  assert.equal(setup.env.ARDIA_APT_OFFLINE, "1");
  assert.match(setup.run, /apt-install.sh cmake ninja-build clang libclang-dev/);
  for (const id of ["bindgen", "apt-cache", "boringssl-cache"]) {
    const restore = steps.find((step) => step.id === id);
    const save = steps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.path === restore.with.path);
    assert.equal(save.with.key, "${{ steps." + id + ".outputs.cache-primary-key }}");
    assert.match(save.if, /success\(\).*github.event_name == 'push'.*refs\/heads\/main/);
  }
});

test("Rust workflow scopes update helper files deeply and honors the fork vouch gate", () => {
  const text = workflow("rust.yml");
  const filters = changeFilters(text);
  assert.ok(matched(filters.update_helper, "packages/core-rs/crates/ardia-update-verify/src/main.rs"));
  assert.ok(matched(filters.update_helper, "packages/core-rs/crates/ardia-update-core/src/lib.rs"));
  for (const job of ["core-linux", "core-linux-exports", "core-linux-boringssl", "core-macos", "core-windows", "linux-update-helper"]) {
    const section = text.match(new RegExp(`^  ${job}:\\n(?:    .*\\n)+`, "m"))?.[0];
    assert.ok(section, `${job} exists in rust.yml`);
    assert.match(section, /needs\.changes\.result == 'success'/, `${job} stays gated when changes is skipped by the vouch gate`);
  }
});

test("Mobile core coalesces main pushes, scopes ios_native without negations, splits iOS caches, scopes Cargo lock hashing, and slims Gradle v3", (t) => {
  const text = workflow("mobile-core.yml");
  const doc = YAML.parse(text);
  assert.equal(doc.concurrency["cancel-in-progress"], "${{ github.event_name == 'pull_request' }}");

  const triggers = triggerPaths(text, "pull_request");
  const filters = changeFilters(text);
  assertTriggersMatchFilters(triggers, filters, ".github/workflows/mobile-core.yml");
  assert.ok(filters.ios_native.every((glob) => !glob.startsWith("!")));
  assert.deepEqual(filters.cargo_manifests, ["Cargo.toml", "Cargo.lock"]);
  assert.deepEqual(filters.rust_checks_only, [
    "scripts/security/hostile-inputs.mjs",
    "scripts/ci/mobile-lock-hash.py",
    "deny.toml",
    ".config/nextest.toml",
  ]);
  for (const checkOnly of filters.rust_checks_only) {
    assert.ok(!filters.rust.includes(checkOnly), `${checkOnly} stays out of native rust filter`);
  }
  assert.deepEqual(filters.ardia_ui, ["apps/iphone/ArdiaUI/**", ".github/workflows/mobile-core.yml"]);
  assert.ok(filters.mobile_core.every((glob) => !glob.startsWith("apps/iphone/")));
  assert.equal(doc.jobs.changes.outputs.mobile_lock_hash, "${{ steps.lock.outputs.mobile_lock_hash }}");
  assert.ok(doc.jobs.changes.outputs.rust.includes("steps.filter.outputs.rust_checks_only == 'true'"));
  assert.ok(doc.jobs.changes.outputs.rust.includes("steps.lock.outputs.manifest_changed == 'true'"));
  assert.ok(!doc.jobs.changes.outputs.xcframework.includes("rust_checks_only"));
  assert.ok(!doc.jobs.changes.outputs.android.includes("rust_checks_only"));
  assert.equal(doc.jobs.changes.outputs.ardia_ui, "${{ steps.filter.outcome != 'success' || steps.filter.outputs.ardia_ui == 'true' }}");
  assert.equal(doc.jobs.changes.outputs.mobile_core_changed, "${{ steps.filter.outcome != 'success' || steps.filter.outputs.mobile_core == 'true' || steps.filter.outputs.rust == 'true' || steps.lock.outputs.manifest_changed == 'true' }}");
  const changesSteps = doc.jobs.changes.steps;
  const fetchBeforeIdx = changesSteps.findIndex((step) => step.name === "Ensure push base commit is available for path filter");
  const filterIdx = changesSteps.findIndex((step) => step.id === "filter");
  assert.ok(fetchBeforeIdx >= 0 && fetchBeforeIdx < filterIdx);
  assert.equal(changesSteps[fetchBeforeIdx].if, "github.event_name == 'push'");
  assert.ok(changesSteps[fetchBeforeIdx].run.includes('git fetch --no-tags --depth=1 --filter=blob:none origin "$BEFORE"'));

  const iphone = (path) => `apps/iphone/${path}`;
  for (const included of [
    iphone("App/ArdiaApp.swift"),
    iphone("Ardia.xcodeproj/project.pbxproj"),
    iphone("Ardia.xctestplan"),
    iphone("ArdiaRuntime/Package.swift"),
    iphone("ArdiaUI/Sources/ArdiaDesign/Tokens.swift"),
    iphone("Config/Ardia-Info.plist"),
    iphone("Extensions/Share/ShareViewController.swift"),
    iphone("scripts/generate-project.mjs"),
  ]) {
    assert.ok(matched(triggers, included) && matched(filters.ios_native, included), included);
  }
  for (const excluded of [
    iphone("AGENTS.md"),
    iphone("SearchEngineLogos.md"),
    iphone("store/listing.json"),
    iphone("scripts/asc.mjs"),
    iphone("scripts/asc.test.mjs"),
  ]) {
    assert.ok(!matched(triggers, excluded) && !matched(filters.ios_native, excluded), excluded);
  }

  const rustEnv = doc.jobs.rust.steps.find((step) => step.id === "env");
  assert.equal(rustEnv.with.lock_hash, "${{ needs.changes.outputs.mobile_lock_hash }}");

  const xcSteps = doc.jobs.xcframework.steps;
  const xcPrebuilt = xcSteps.find((step) => step.id === "prebuilt");
  assert.ok(xcPrebuilt.with.key.includes("${{ needs.changes.outputs.mobile_lock_hash }}"));
  assert.ok(!xcPrebuilt.with.key.includes("'Cargo.lock'"));
  assert.ok(!xcPrebuilt.with.key.includes("'Cargo.toml'"));
  const xcRustEnv = xcSteps.find((step) => step.id === "env");
  assert.equal(xcRustEnv.with.lock_hash, "${{ needs.changes.outputs.mobile_lock_hash }}");
  assert.equal(xcRustEnv.with.cache_window_hours, "4");
  const casKey = xcSteps.find((step) => step.id === "cas-key");
  assert.ok(casKey.run.includes("date -u '+%G-W%V %Y%m%d %H'"));
  assert.ok(casKey.run.includes("window="));
  assert.ok(casKey.run.includes("ardia_ui_hash="));
  assert.ok(!casKey.run.includes("date -u +%Y-%m"));
  assert.ok(!casKey.run.includes("date -u +%d"));
  const casRestore = xcSteps.find((step) => step.id === "cas");
  assert.equal(casRestore.with.key, "${{ steps.cas-key.outputs.prefix }}${{ steps.cas-key.outputs.window }}");
  const spmRestore = xcSteps.find((step) => step.id === "spm");
  assert.ok(spmRestore.with.key.startsWith("mobile-core-spm-checkouts-v1-"));
  assert.equal(spmRestore.with.path.trim(), ".ci/spm");
  const spmSave = xcSteps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.key === "${{ steps.spm.outputs.cache-primary-key }}");
  assert.equal(spmSave.with.path.trim(), ".ci/spm");
  const uiRestore = xcSteps.find((step) => step.id === "ardia-ui");
  assert.equal(uiRestore.if, "needs.changes.outputs.ardia_ui == 'true'");
  assert.equal(uiRestore.with.key, "mobile-core-ardia-ui-v1-noindex-${{ steps.cas-key.outputs.xcode }}-${{ steps.cas-key.outputs.ardia_ui_hash }}");
  assert.equal(uiRestore.with.path.trim(), ".ci/ardia-ui");
  const uiSave = xcSteps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.key === "${{ steps.ardia-ui.outputs.cache-primary-key }}");
  assert.equal(uiSave.with.path.trim(), ".ci/ardia-ui");
  assert.ok(uiSave.if.includes("needs.changes.outputs.ardia_ui == 'true'"));
  const restoreTimesIdx = xcSteps.findIndex((step) => step.run?.includes('gpui-cache-times.py restore "$GITHUB_SHA" .ci/ardia-ui/source-times.json'));
  const simTestIdx = xcSteps.findIndex((step) => step.name === "Simulator tests, iPhone UI tests, and app build");
  const rustSaveIdx = xcSteps.findIndex((step) => step.uses === "./.github/actions/rust-cache-save");
  const recordTimesIdx = xcSteps.findIndex((step) => step.run?.includes('gpui-cache-times.py record "$GITHUB_SHA" .ci/ardia-ui/source-times.json'));
  assert.equal(xcSteps[restoreTimesIdx].if, "needs.changes.outputs.ardia_ui == 'true'");
  assert.ok(xcSteps[recordTimesIdx].if.includes("needs.changes.outputs.ardia_ui == 'true'"));
  assert.ok(xcSteps[recordTimesIdx].run.includes("rm -rf .ci/ardia-ui/repositories"));
  assert.ok(xcSteps[recordTimesIdx].run.includes("find .ci/ardia-ui -type d -name index -prune -exec rm -rf {} +"));
  assert.ok(restoreTimesIdx >= 0 && restoreTimesIdx < simTestIdx);
  assert.ok(simTestIdx < rustSaveIdx);
  assert.ok(simTestIdx < recordTimesIdx && recordTimesIdx < xcSteps.indexOf(uiSave));
  const simStep = xcSteps[simTestIdx];
  assert.equal(simStep.env.RUN_ARDIA_UI_TESTS, "${{ needs.changes.outputs.ardia_ui }}");
  assert.equal(simStep.env.RUN_MOBILE_CORE_TESTS, "${{ needs.changes.outputs.mobile_core_changed }}");
  assert.ok(simStep.run.includes("swift test --disable-index-store"));
  assert.equal((simStep.run.match(/COMPILATION_CACHE_LIMIT_SIZE=2048/g) ?? []).length, 3);
  assert.ok(repoFile("apps/iphone/scripts/release-ios").includes("COMPILATION_CACHE_LIMIT_SIZE=2048"));
  const cargoToml = repoFile("Cargo.toml");
  assert.match(cargoToml, /\[profile\.mobile-ci\]\ninherits = "release"\nopt-level = 0\nlto = false\ncodegen-units = 64\ndebug = 0\npanic = "unwind"\n\n\[profile\.mobile-ci\.package\."\*"]\nopt-level = 1/);

  const androidSteps = doc.jobs.android.steps;
  const androidPrebuilt = androidSteps.find((step) => step.id === "prebuilt");
  assert.ok(androidPrebuilt.with.key.includes("${{ needs.changes.outputs.mobile_lock_hash }}"));
  assert.ok(!androidPrebuilt.with.key.includes("'Cargo.lock'"));
  const androidRustEnv = androidSteps.find((step) => step.id === "env");
  assert.equal(androidRustEnv.with.lock_hash, "${{ needs.changes.outputs.mobile_lock_hash }}");
  assert.equal(androidRustEnv.with.cache_window_hours, "4");
  const androidPrewarm = androidSteps.find((step) => step.run?.includes(":app:mergeExtDexDebug"));
  assert.ok(androidPrewarm);
  for (const task of [":design:assembleDebug", ":engine:assembleDebug", ":app:generateSeededSchemes", ":app:generateMaterialSymbols", ":app:shareLauncherIcon", ":app:sharePhoneSources", ":app:mergeExtDexDebug"]) {
    assert.ok(androidPrewarm.run.includes(task), task);
  }
  const androidBuildStep = androidSteps.find((step) => step.name === "Build the app and test the bindings");
  assert.equal(androidBuildStep.env.ARDIA_MOBILE_PREBUILT, "1");
  assert.equal(androidBuildStep.env.PREBUILT_CACHE_HIT, "${{ steps.prebuilt.outputs.cache-hit == 'true' && '1' || '0' }}");
  assert.ok(androidBuildStep.run.includes('if [ "$PREBUILT_CACHE_HIT" = 0 ]'));
  const gradleKey = androidSteps.find((step) => step.id === "gradle-key");
  assert.ok(gradleKey.run.includes("mobile-core-gradle-v3-"));
  assert.ok(gradleKey.run.includes("GITHUB_RUN_ID"));
  const gradleRestore = androidSteps.find((step) => step.id === "gradle");
  assert.equal(gradleRestore.with.key, "${{ steps.gradle-key.outputs.save_key }}");
  assert.ok(!gradleRestore.with["restore-keys"].includes("gradle-phone-"));
  assert.ok(!gradleRestore.with["restore-keys"].includes("mobile-core-gradle-v2-"));
  assert.ok(gradleRestore.with["restore-keys"].includes("mobile-core-gradle-v3-"));
  const gradleSave = androidSteps.find((step) => step.uses?.startsWith("actions/cache/save@") && step.with.key === "${{ steps.gradle-key.outputs.save_key }}");
  assert.ok(gradleSave);
  assert.ok(gradleSave.if.includes("!startsWith(steps.gradle.outputs.cache-matched-key, steps.gradle-key.outputs.prefix)"));

  const buildAndroid = repoFile("scripts/mobile/build-android-core.sh");
  assert.doesNotMatch(buildAndroid, /cargo rustc --locked --target "\$host_triple"/);
  assert.match(buildAndroid, /cargo rustc --locked -p ardia-mobile --lib --crate-type cdylib/);

  const iosRelease = YAML.parse(workflow("ios-release.yml")).jobs.release;
  assert.equal(iosRelease["timeout-minutes"], 30);
  const iosMobileLockIdx = iosRelease.steps.findIndex((step) => step.id === "mobile-lock");
  const iosPrebuiltIdx = iosRelease.steps.findIndex((step) => step.id === "prebuilt");
  assert.ok(iosMobileLockIdx >= 0 && iosMobileLockIdx < iosPrebuiltIdx);
  assert.ok(iosRelease.steps[iosPrebuiltIdx].with.key.includes("${{ steps.mobile-lock.outputs.hash }}"));
  assert.ok(!iosRelease.steps[iosPrebuiltIdx].with.key.includes("'Cargo.lock'"));
  const iosCasKey = iosRelease.steps.find((step) => step.id === "cas-key");
  assert.ok(iosCasKey.run.includes("date -u +%G-W%V"));
  assert.ok(!iosCasKey.run.includes("date -u +%Y-%m"));
  const iosRustEnv = iosRelease.steps.find((step) => step.id === "rust-env");
  assert.equal(iosRustEnv.with.cache_prefix, "ios-release-macos-v1");
  assert.equal(iosRustEnv.with.lock_hash, "${{ steps.mobile-lock.outputs.hash }}");
  const iosSpmRestore = iosRelease.steps.find((step) => step.uses?.startsWith("actions/cache/restore@") && step.with.key?.startsWith("mobile-core-spm-checkouts-v1-"));
  assert.equal(iosSpmRestore.with.path.trim(), ".ci/spm");
  assert.ok(iosSpmRestore.with["restore-keys"].includes("mobile-core-spm-${{ steps.cas-key.outputs.xcode }}-"));
  const iosArchive = iosRelease.steps.find((step) => step.run?.includes("RELEASE_SPM_CACHE_DIR="));
  assert.ok(iosArchive.run.includes('RELEASE_SPM_CACHE_DIR="$GITHUB_WORKSPACE/.ci/spm"'));

  const androidRelease = YAML.parse(workflow("android-release.yml")).jobs.release;
  const androidRelLockIdx = androidRelease.steps.findIndex((step) => step.id === "mobile-lock");
  const androidRelPrebuiltIdx = androidRelease.steps.findIndex((step) => step.id === "prebuilt");
  assert.ok(androidRelLockIdx >= 0 && androidRelLockIdx < androidRelPrebuiltIdx);
  assert.ok(androidRelease.steps[androidRelPrebuiltIdx].with.key.includes("steps.mobile-lock.outputs.hash"));
  const androidRelRust = androidRelease.steps.find((step) => step.id === "rust-env");
  assert.equal(androidRelRust.with.cache_prefix, "mobile-core-android-v2");
  const androidRelGradleKey = androidRelease.steps.find((step) => step.id === "gradle-key");
  assert.ok(androidRelGradleKey.run.includes("mobile-core-gradle-v3-"));
  const androidRelGradle = androidRelease.steps.find((step) => step.id === "gradle");
  assert.ok(!androidRelGradle.with["restore-keys"].includes("mobile-core-gradle-v1-"));
  assert.ok(!androidRelGradle.with["restore-keys"].includes("mobile-core-gradle-v2-"));
  assert.ok(androidRelGradle.with["restore-keys"].includes("mobile-core-gradle-v3-"));

  for (const [label, steps] of [["mobile-core.yml", androidSteps], ["android-release.yml", androidRelease.steps]]) {
    const trim = steps.find((step) => step.name === "Trim volatile Gradle files before cache save");
    assert.ok(trim, `${label} has Gradle trim step`);
    const dir = mkdtempSync(join(tmpdir(), "gradle-trim-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    const home = join(dir, "home");
    const wrapperProps = join(dir, "apps/android/gradle/wrapper/gradle-wrapper.properties");
    mkdirSync(dirname(wrapperProps), { recursive: true });
    writeFileSync(wrapperProps, "distributionUrl=https\\://services.gradle.org/distributions/gradle-9.9.1-bin.zip\n");
    for (const rel of [
      ".gradle/caches/9.9.1/transforms/a",
      ".gradle/caches/9.9.1/generated-gradle-jars/b",
      ".gradle/caches/9.9.1/fileHashes/c",
      ".gradle/caches/9.9.1/scripts/keep",
      ".gradle/caches/8.14/scripts/stale",
      ".gradle/caches/transforms-4/old",
      ".gradle/caches/jars-9/old",
      ".gradle/caches/build-cache-1/old",
      ".gradle/caches/journal-1/old",
      ".gradle/caches/modules-2/files-2.1/keep",
      ".gradle/caches/modules-2/metadata-2.107/keep",
      ".gradle/wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1/bin",
      ".gradle/wrapper/dists/gradle-8.14-bin/hash/gradle-8.14/bin",
    ]) {
      mkdirSync(join(home, rel), { recursive: true });
    }
    writeFileSync(join(home, ".gradle/caches/9.9.1/file-access.bin"), "x");
    writeFileSync(join(home, ".gradle/caches/modules-2/modules-2.lock"), "x");
    writeFileSync(join(home, ".gradle/caches/modules-2/gc.properties"), "x");
    writeFileSync(join(home, ".gradle/wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1-bin.zip"), "zip");
    writeFileSync(join(home, ".gradle/wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1-bin.zip.ok"), "ok");
    const result = spawnSync("bash", ["-c", trim.run], { cwd: dir, env: { ...process.env, HOME: home }, encoding: "utf8" });
    assert.equal(result.status, 0, `${label}: ${result.stdout}${result.stderr}`);
    for (const removed of [
      ".gradle/caches/9.9.1/transforms",
      ".gradle/caches/9.9.1/generated-gradle-jars",
      ".gradle/caches/9.9.1/fileHashes",
      ".gradle/caches/9.9.1/file-access.bin",
      ".gradle/caches/8.14",
      ".gradle/caches/transforms-4",
      ".gradle/caches/jars-9",
      ".gradle/caches/build-cache-1",
      ".gradle/caches/journal-1",
      ".gradle/caches/modules-2/modules-2.lock",
      ".gradle/caches/modules-2/gc.properties",
      ".gradle/wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1-bin.zip",
      ".gradle/wrapper/dists/gradle-8.14-bin",
    ]) {
      assert.ok(!existsSync(join(home, removed)), `${label} removed ${removed}`);
    }
    for (const kept of [
      ".gradle/caches/9.9.1/scripts/keep",
      ".gradle/caches/modules-2/files-2.1/keep",
      ".gradle/caches/modules-2/metadata-2.107/keep",
      ".gradle/wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1-bin.zip.ok",
      ".gradle/wrapper/dists/gradle-9.9.1-bin/hash/gradle-9.9.1/bin",
    ]) {
      assert.ok(existsSync(join(home, kept)), `${label} kept ${kept}`);
    }
  }
});

test("Mobile core android_native watches every cross-platform file read by Android unit tests", (t) => {
  const text = workflow("mobile-core.yml");
  const doc = YAML.parse(text);
  const triggers = triggerPaths(text, "pull_request");
  const filters = changeFilters(text);
  const androidTests = [
    ...filesUnder("apps/android", (name) => /\.(?:kt|java)$/.test(name)).filter((path) => path.includes("/src/test/")),
    ...filesUnder("packages/mobile-core/android/src/test", (name) => /\.(?:kt|java)$/.test(name)),
  ];
  const refPattern = /['"`](?:\.\.\/)*((?:apps|packages|crates|engine|scripts|spec)\/[A-Za-z0-9_.@/-]+)['"`]/g;
  const namedFiles = new Set();
  for (const file of androidTests) {
    for (const [, raw] of readFileSync(join(REPO, file), "utf8").matchAll(refPattern)) {
      const clean = raw.replace(/\/+$/, "");
      const full = join(REPO, clean);
      if (existsSync(full) && statSync(full).isFile()) namedFiles.add(clean);
    }
  }
  const referenced = [...namedFiles].sort();
  assert.ok(referenced.includes("apps/iphone/ArdiaRuntime/Sources/ArdiaRuntime/NightShade.swift"));
  const checkout = doc.jobs.android.steps.find((step) => step.uses?.startsWith("actions/checkout@"));
  const dir = mkdtempSync(join(tmpdir(), "android-native-sparse-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const rulesFile = join(dir, "rules");
  writeFileSync(rulesFile, checkout.with["sparse-checkout"]);
  const sparse = spawnSync("git", ["sparse-checkout", "check-rules", "--cone", "--rules-file", rulesFile], {
    cwd: REPO, input: `${referenced.join("\n")}\n`, encoding: "utf8",
  });
  assert.equal(sparse.status, 0, sparse.stderr);
  const checkedOut = new Set(sparse.stdout.trim().split("\n").filter(Boolean));
  for (const path of referenced) {
    assert.ok(matched(triggers, path), `a change to ${path} starts mobile-core.yml`);
    assert.ok(matched(filters.android_native, path), `a change to ${path} runs android_native`);
    assert.ok(checkedOut.has(path), `the android job sparse-checkout includes ${path}`);
  }
  for (const unrelated of [
    "apps/iphone/App/ArdiaApp.swift",
    "apps/iphone/ArdiaRuntime/Sources/ArdiaRuntime/LiveServices.swift",
  ]) {
    assert.ok(!matched(filters.android_native, unrelated), unrelated);
  }
});

test("Mobile core seeds an isolated runtime SwiftPM directory on cold and warm caches", (t) => {
  const steps = YAML.parse(workflow("mobile-core.yml")).jobs.xcframework.steps;
  const run = steps.find((step) => step.run?.includes("spm-runtime")).run;
  const prepare = run.split("sim_log=")[0];
  const dir = mkdtempSync(join(tmpdir(), "mobile spm "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const script = `
    sysctl() { echo 4; }
    SCRATCH=.ci
    RUNNER_TEMP=tmp
    mkdir -p "$SCRATCH/spm-iphone" "$SCRATCH/spm-runtime"
    xcodebuild() { test "$1" = -resolvePackageDependencies; }
    ${prepare}
    test -d tmp/spm-runtime
    mkdir -p .ci/spm/checkouts
    echo cached > .ci/spm/checkouts/fixture
    xcodebuild() { return 42; }
    ${prepare}
    echo changed >> tmp/spm-runtime/checkouts/fixture
  `;
  const result = spawnSync("bash", ["-euc", script], { cwd: dir, encoding: "utf8" });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(readFileSync(join(dir, ".ci/spm/checkouts/fixture"), "utf8"), "cached\n");
  assert.equal(readFileSync(join(dir, "tmp/spm-runtime/checkouts/fixture"), "utf8"), "cached\nchanged\n");
});

test("Mobile core changes lock step skips desktop-only Cargo.lock churn and triggers on mobile closure edits or missing base", (t) => {
  const lockStep = YAML.parse(workflow("mobile-core.yml")).jobs.changes.steps.find((step) => step.id === "lock");
  assert.ok(lockStep);
  const dir = mkdtempSync(join(tmpdir(), "mobile-lock-step-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const git = (...args) => {
    const res = spawnSync("git", ["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", "-c", "user.name=t", "-c", "user.email=t@e", ...args], { cwd: dir, encoding: "utf8" });
    assert.equal(res.status, 0, `${args.join(" ")}: ${res.stdout}${res.stderr}`);
    return res.stdout.trim();
  };
  mkdirSync(join(dir, "scripts/ci"), { recursive: true });
  writeFileSync(join(dir, "scripts/ci/mobile-lock-hash.py"), repoFile("scripts/ci/mobile-lock-hash.py"));
  writeFileSync(join(dir, "rust-toolchain.toml"), '[toolchain]\nchannel = "1.100.0"\n');
  writeFileSync(join(dir, "Cargo.toml"), '[workspace]\nresolver = "2"\nmembers = []\n');
  const roots = [
    "ardia-mobile", "ardia-flight-recorder", "ardia-browsing-core", "ardia-content-rules", "ardia-mobile-store",
    "ardia-mobile-sync", "ardia-mobile-ux", "ardia-omnibox", "ardia-sync-merge",
    "ardia-sync-protocol", "ardia-theme", "ardia-uniffi-bindgen",
    "ardia-ffi", "ardia-import-ffi", "ardia-import-core", "ardia-sync-core", "ardia-crypto",
  ];
  const makeLock = (mobileDepVer, desktopDepVer) => [
    "version = 4",
    ...roots.map((name) => `\n[[package]]\nname = "${name}"\nversion = "0.3.0"${name === "ardia-mobile" ? '\ndependencies = [\n "mobile-leaf",\n]' : ""}`),
    `\n[[package]]\nname = "mobile-leaf"\nversion = "${mobileDepVer}"\nchecksum = "m-${mobileDepVer}"`,
    `\n[[package]]\nname = "ardia-app"\nversion = "0.3.0"\ndependencies = [\n "desktop-leaf",\n]`,
    `\n[[package]]\nname = "desktop-leaf"\nversion = "${desktopDepVer}"\nchecksum = "d-${desktopDepVer}"`,
  ].join("\n") + "\n";

  git("init", "-b", "main");
  writeFileSync(join(dir, "Cargo.lock"), makeLock("1.0.0", "1.0.0"));
  git("add", ".");
  git("commit", "-m", "base");

  const runLock = (extraEnv) => {
    const out = join(dir, "github_output");
    writeFileSync(out, "");
    const shim = 'command -v timeout >/dev/null 2>&1 || timeout() { shift; "$@"; }\n';
    const res = spawnSync("bash", ["-c", shim + lockStep.run], {
      cwd: dir,
      encoding: "utf8",
      env: { ...process.env, GITHUB_OUTPUT: out, FILTER_OUTCOME: "success", RUST_CHANGED: "false", MANIFEST_CHANGED: "true", BEFORE: "", ...extraEnv },
    });
    assert.equal(res.status, 0, res.stdout + res.stderr);
    return Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").map((line) => line.split("=")));
  };

  git("checkout", "-b", "desktop-pr");
  writeFileSync(join(dir, "Cargo.lock"), makeLock("1.0.0", "2.0.0"));
  git("commit", "-am", "bump desktop leaf");
  git("checkout", "main");
  git("merge", "--no-ff", "desktop-pr", "-m", "pr merge desktop");
  const desktopRes = runLock({ GITHUB_EVENT_NAME: "pull_request" });
  assert.equal(desktopRes.manifest_changed, "false");
  assert.match(desktopRes.mobile_lock_hash, /^[0-9a-f]{64}$/);

  git("checkout", "-b", "mobile-pr", "HEAD^1");
  writeFileSync(join(dir, "Cargo.lock"), makeLock("1.1.0", "1.0.0"));
  git("commit", "-am", "bump mobile leaf");
  git("checkout", "main");
  git("reset", "--hard", "HEAD^1");
  git("merge", "--no-ff", "mobile-pr", "-m", "pr merge mobile");
  const mobileRes = runLock({ GITHUB_EVENT_NAME: "pull_request" });
  assert.equal(mobileRes.manifest_changed, "true");
  assert.notEqual(mobileRes.mobile_lock_hash, desktopRes.mobile_lock_hash);

  const missingBaseRes = runLock({ GITHUB_EVENT_NAME: "push", BEFORE: "1111111111111111111111111111111111111111" });
  assert.equal(missingBaseRes.manifest_changed, "true");
});

test("Android host library and depfile follow Cargo's emitted path even with a stale default artifact", (t) => {
  const build = repoFile("scripts/mobile/build-android-core.sh");
  assert.match(build, /cargo run --locked -p ardia-uniffi-bindgen --bin uniffi-bindgen -- generate/);
  const host = build.slice(build.indexOf("if [[ $build_host -eq 1 ]]; then"), build.indexOf("if [[ $build_kotlin -eq 1 ]]; then"));
  const dir = mkdtempSync(join(tmpdir(), "android host "));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const output of ["target/debug", "target/x86_64-unknown-linux-gnu/debug"]) {
    const script = `
      build_host=1 target_dir=target out=core host_lib=libardia_mobile.so
      mkdir -p target/debug "${output}"
      echo stale > "target/debug/$host_lib"
      echo fresh > "${output}/$host_lib"
      cargo() {
        [[ "$*" == *--message-format=json-render-diagnostics* && "$*" != *--target* ]] || return 42
        echo '{"reason":"compiler-artifact","target":{"name":"ardia_mobile"},"filenames":["${output}/libardia_mobile.so"]}'
        echo '{"reason":"build-finished","success":true}'
      }
      ${host}
      test "\${depfiles[0]}" = "${output}/libardia_mobile.d"
    `;
    const result = spawnSync("bash", ["-euo", "pipefail", "-c", script], { cwd: dir, encoding: "utf8" });
    assert.equal(result.status, 0, result.stdout + result.stderr);
    assert.equal(readFileSync(join(dir, "core/host/libardia_mobile.so"), "utf8"), "fresh\n");
  }
});

const CARGO_PATH = "scripts/lib/cargo-path.sh";

const CARGO_PATH_AS_INPUT = /(?:^|[\s"])scripts\/lib\/cargo-path\.sh(?=[\s")]|$)/g;

function loadsCargoPath(text) {
  return text.split("\n").some((line) => line.replace(CARGO_PATH_AS_INPUT, "").includes("cargo-path.sh"));
}

let cargoPathSourcing;
function cargoPathConsumers() {
  if (!cargoPathSourcing) {
    const result = spawnSync("git", ["grep", "-l", "--untracked", "-F", "cargo-path.sh", "--", "scripts", "packages", "apps", ":!*.md", ":!*.test.mjs", `:!${CARGO_PATH}`], { cwd: REPO, encoding: "utf8" });
    assert.ok(result.status === 0 || result.status === 1, result.stderr);
    cargoPathSourcing = result.stdout.trim().split("\n").filter(Boolean).filter((name) => loadsCargoPath(readFileSync(join(REPO, name), "utf8")));
  }
  return cargoPathSourcing;
}

function sparseCheckoutsOf(name, text) {
  const { jobs = {} } = YAML.parse(text, { merge: true, maxAliasCount: -1 }) ?? {};
  return Object.entries(jobs).flatMap(([job, body]) => (body.steps ?? []).flatMap((step, index) =>
    step?.uses?.startsWith("actions/checkout@") && step.with?.["sparse-checkout"]
      ? [{ where: `${name} ${job} step ${index}`, rules: step.with["sparse-checkout"], cone: step.with["sparse-checkout-cone-mode"] !== false, job: JSON.stringify(body) }]
      : []));
}

function sparseCheckoutsMissingCargoPath(workflows, dir) {
  const consumers = cargoPathConsumers();
  const insideFolder = (consumer) => `${posix.dirname(consumer)}/sparse-probe/file`;
  return Object.entries(workflows).flatMap(([name, text]) => sparseCheckoutsOf(name, text).flatMap(({ where, rules, cone, job }, index) => {
    const file = join(dir, `${name}-${index}`);
    writeFileSync(file, rules);
    const result = spawnSync("git", ["sparse-checkout", "check-rules", cone ? "--cone" : "--no-cone", "--rules-file", file], {
      cwd: REPO, input: [...consumers, ...consumers.map(insideFolder), CARGO_PATH].join("\n") + "\n", encoding: "utf8",
    });
    assert.equal(result.status, 0, result.stderr);
    const kept = new Set(result.stdout.trim().split("\n"));
    const sourcing = consumers.filter((consumer) => kept.has(consumer) && (!cone || kept.has(insideFolder(consumer)) || job.includes(consumer)));
    return sourcing.length && !kept.has(CARGO_PATH) ? [`${where} checks out ${sourcing.join(", ")} without ${CARGO_PATH}`] : [];
  }));
}

function pathListsMissingCargoPath(workflows) {
  const consumers = new Set(cargoPathConsumers());
  return Object.entries(workflows).flatMap(([name, text]) => {
    const parsed = YAML.parse(text, { merge: true, maxAliasCount: -1 }) ?? {};
    const lists = Object.entries(parsed.on ?? {}).flatMap(([event, config]) => (config?.paths ? [[`on.${event}.paths`, config.paths]] : []));
    for (const [job, { steps = [] }] of Object.entries(parsed.jobs ?? {})) {
      for (const step of steps) {
        if (!step?.uses?.startsWith("dorny/paths-filter@") || typeof step.with?.filters !== "string") continue;
        for (const [filter, patterns] of Object.entries(YAML.parse(step.with.filters) ?? {})) lists.push([`${job} filter ${filter}`, [patterns].flat(Infinity)]);
      }
    }
    return lists.flatMap(([where, patterns]) => {
      const named = patterns.filter((pattern) => consumers.has(pattern));
      return named.length && !patterns.some((pattern) => typeof pattern === "string" && globToRegExp(pattern).test(CARGO_PATH)) ? [`${name} ${where} names ${named.join(", ")} without ${CARGO_PATH}`] : [];
    });
  });
}

const allWorkflows = () => Object.fromEntries(readdirSync(join(REPO, ".github/workflows")).filter((name) => /\.ya?ml$/.test(name)).map((name) => [name, workflow(name)]));

test("every sparse checkout holding a script that sources scripts/lib/cargo-path.sh also checks out the helper", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "cargo-path-sparse-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  assert.ok(cargoPathConsumers().includes("scripts/mobile/build-core.sh"));
  assert.deepEqual(sparseCheckoutsMissingCargoPath(allWorkflows(), dir), [], "add scripts/lib (cone) or /scripts/lib/cargo-path.sh (no-cone) to the sparse-checkout");
});

test("every path filter naming a script that sources scripts/lib/cargo-path.sh also watches the helper", () => {
  assert.deepEqual(pathListsMissingCargoPath(allWorkflows()), [], `add "${CARGO_PATH}" next to the script in the paths or filters`);
});

function cacheKeysMissingCargoPath(files) {
  const consumers = new Set(cargoPathConsumers());
  return Object.entries(files).flatMap(([name, text]) => [...text.matchAll(/hashFiles\(([^)]*)\)/g)].flatMap(([, list]) => {
    const patterns = [...list.matchAll(/'([^']+)'/g)].map(([, pattern]) => pattern);
    const named = patterns.filter((pattern) => consumers.has(pattern));
    return named.length && !patterns.some((pattern) => globToRegExp(pattern).test(CARGO_PATH)) ? [`${name} hashes ${named.join(", ")} without ${CARGO_PATH}`] : [];
  }));
}

const allActions = () => Object.fromEntries(globSync(".github/actions/**/action.y*ml", { cwd: REPO }).map((name) => [name, repoFile(name)]));

function actionPinProblems(files) {
  const pins = new Map();
  const problems = [];
  for (const [file, text] of Object.entries(files)) {
    const { jobs = {}, runs } = YAML.parse(text, { merge: true });
    const steps = Object.values(jobs).flatMap((job) => [job, ...(job.steps ?? [])]);
    for (const { uses } of [...steps, ...(runs?.steps ?? [])]) {
      if (uses === undefined || uses.startsWith("./") || uses.startsWith("docker://")) continue;
      const match = /^([^/@]+\/[^/@]+)(?:\/[^@]+)?@([a-f0-9]{40})$/i.exec(uses);
      if (!match) {
        problems.push(`${file}: ${uses} needs a full commit SHA`);
        continue;
      }
      const [, repository, sha] = match;
      const repo = repository.toLowerCase();
      const pin = pins.get(repo);
      if (!pin) pins.set(repo, { sha, file });
      else if (pin.sha !== sha) problems.push(`${file}: ${uses} conflicts with ${pin.file} at ${pin.sha}`);
    }
  }
  return problems;
}

test("external actions use one full commit SHA per repository across workflows and composite actions", () => {
  assert.deepEqual(actionPinProblems({ ...allWorkflows(), ...allActions() }), []);
});

test("action pins group subpaths and reject tags and short SHAs", () => {
  const sha = "a".repeat(40);
  const other = "b".repeat(40);
  const files = {
    "build.yml": `jobs: { build: { steps: [{ uses: actions/cache/restore@${sha} }] } }`,
    "action.yml": `runs: { steps: [{ uses: actions/cache/save@${other} }, { uses: actions/checkout@v4 }, { uses: owner/repo@abcd123 }] }`,
  };
  assert.deepEqual(actionPinProblems(files), [
    `action.yml: actions/cache/save@${other} conflicts with build.yml at ${sha}`,
    "action.yml: actions/checkout@v4 needs a full commit SHA",
    "action.yml: owner/repo@abcd123 needs a full commit SHA",
  ]);
});

test("every cache key hashing a script that sources scripts/lib/cargo-path.sh also hashes the helper", () => {
  assert.deepEqual(cacheKeysMissingCargoPath({ ...allWorkflows(), ...allActions() }), [], `add '${CARGO_PATH}' to the hashFiles list`);
  assert.deepEqual(cacheKeysMissingCargoPath({ "k.yml": "key: x-${{ hashFiles('Cargo.lock', 'scripts/mobile/build-core.sh') }}" }), [`k.yml hashes scripts/mobile/build-core.sh without ${CARGO_PATH}`]);
  assert.deepEqual(cacheKeysMissingCargoPath({ "k.yml": "key: x-${{ hashFiles('scripts/mobile/build-core.sh', 'scripts/lib/**') }}" }), []);
});

test("the cargo-path checkout and filter checks catch a helper left out of a cone, no-cone or plain sparse checkout and a filter", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "cargo-path-sparse-self-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const job = (body) => `jobs:\n  build:\n    steps:\n      - uses: actions/checkout@v4\n        with:\n${body}`;
  const missing = {
    "cone.yml": job("          sparse-checkout: |\n            scripts/mobile\n            scripts/ci\n"),
    "plain.yml": job("          sparse-checkout: scripts/linux\n"),
    "nocone.yml": job("          sparse-checkout-cone-mode: false\n          sparse-checkout: |\n            /scripts/phonon/build-phonon-android\n"),
    "anchored.yml": `x: &steps\n  - uses: actions/checkout@v4\n    with:\n      sparse-checkout: packages/core-rs\njobs:\n  build:\n    steps: *steps\n`,
    "runs.yml": job("          sparse-checkout: |\n            scripts/ci\n      - run: scripts/build-gpui-macos.sh --print-framework\n"),
  };
  assert.deepEqual(sparseCheckoutsMissingCargoPath(missing, dir).map((line) => line.split(" ")[0]), ["cone.yml", "plain.yml", "nocone.yml", "anchored.yml", "runs.yml"]);
  const fixed = {
    "cone.yml": job("          sparse-checkout: |\n            scripts/mobile\n            scripts/lib\n"),
    "nocone.yml": job("          sparse-checkout-cone-mode: false\n          sparse-checkout: |\n            /scripts/phonon/build-phonon-android\n            /scripts/lib/cargo-path.sh\n"),
    "unrelated.yml": job("          sparse-checkout: |\n            apps/site\n"),
    "parent-files.yml": job("          sparse-checkout: |\n            scripts/ci\n      - run: scripts/ci/select-root-tests.mjs\n"),
  };
  assert.deepEqual(sparseCheckoutsMissingCargoPath(fixed, dir), []);
  const filters = (extra) => `on:\n  pull_request:\n    paths:\n      - "scripts/mobile/build-core.sh"\n${extra}jobs:\n  changes:\n    steps:\n      - uses: dorny/paths-filter@v3\n        with:\n          filters: |\n            ios:\n              - "scripts/mobile/build-core.sh"\n${extra ? '              - "scripts/lib/**"\n' : ""}`;
  assert.deepEqual(pathListsMissingCargoPath({ "f.yml": filters("") }).map((line) => line.split(" ").slice(0, 2).join(" ")), ["f.yml on.pull_request.paths", "f.yml changes"]);
  assert.deepEqual(pathListsMissingCargoPath({ "f.yml": filters('      - "scripts/lib/cargo-path.sh"\n') }), []);
  for (const loads of ['. "$root/scripts/lib/cargo-path.sh"', 'cargoPath="$here/../lib/cargo-path.sh"', "str(REPO / 'scripts/lib/cargo-path.sh')", 'path.join(here, "..", "lib", "cargo-path.sh")', "find include ../../scripts/lib/cargo-path.sh \\"]) {
    assert.ok(loadsCargoPath(loads), loads);
  }
  for (const names of ["nativePaths=(apps/iphone scripts/mobile/build-core.sh scripts/lib/cargo-path.sh)", '    "scripts/release/official-plugins.py", "scripts/lib/cargo-path.sh",', "  scripts/lib/cargo-path.sh apps/cli/install.sh"]) {
    assert.ok(!loadsCargoPath(names), names);
  }
});

test("release preflight waits boundedly for in-progress checks and engine main-mac overlaps publish with pack on 6vcpu", () => {
  const release = YAML.parse(workflow("release.yml"));
  assert.equal(release.concurrency["cancel-in-progress"], false);
  assert.ok(release.jobs.preflight["timeout-minutes"] >= 12);
  const plan = release.jobs.preflight.steps.find((step) => step.id === "plan").run;
  assert.match(plan, /RELEASE_PREFLIGHT_WAIT_INTERVAL:-20/);
  assert.match(plan, /RELEASE_PREFLIGHT_WAIT_BUDGET:-360/);
  assert.ok(plan.indexOf("has failed checks:") < plan.indexOf("while [ -n \"$unfinished\" ]"));

  const engine = YAML.parse(workflow("engine-ci.yml"));
  assert.equal(engine.jobs["main-mac"]["runs-on"], "blacksmith-6vcpu-macos-27");
  assert.equal(engine.jobs["main-mac"].concurrency["cancel-in-progress"], false);
  const publish = engine.jobs["main-mac"].steps.find((step) => step.id === "publish");
  const pack = engine.jobs["main-mac"].steps.find((step) => step.id === "pack");
  assert.match(publish.run, /env -u TRIPWIRE_KEY scripts\/engine\/ci\/publish\.sh/);
  assert.match(publish.run, /env -u GH_TOKEN scripts\/engine\/ci\/mac_tree\.sh pack/);
  assert.equal(pack.env.PACKED, "${{ steps.publish.outputs.packed }}");
  assert.match(repoFile("scripts/engine/ci/publish.sh"), /AC_LOCK_ROOT=\$dest\/\.locks/);
});

test("ios-release exports the signed IPA on 6-vCPU Blacksmith, uploads on free macos-26, and gates wait-upload on upload", (t) => {
  const doc = YAML.parse(workflow("ios-release.yml"));
  const { release, upload, "wait-upload": waitUpload } = doc.jobs;
  assert.deepEqual(doc.concurrency, {
    group: "${{ inputs.mode == 'upload' && 'ios-release-upload' || format('ios-release-{0}-{1}', inputs.mode, github.run_id) }}",
    "cancel-in-progress": false,
  });
  assert.deepEqual(release.concurrency, { group: "ios-release", "cancel-in-progress": false });
  assert.equal(upload.concurrency, undefined);
  assert.equal(release["runs-on"], "blacksmith-6vcpu-macos-27");
  assert.equal(release.outputs.build, "${{ steps.plan.outputs.build }}");
  assert.equal(release.outputs.version, "${{ steps.plan.outputs.version }}");
  const archive = release.steps.find((step) => step.run?.includes("apps/iphone/scripts/release-ios"));
  assert.match(archive.run, /--export-ipa/);
  assert.match(archive.run, /--development/);
  assert.match(archive.run, /--no-upload/);
  const ipaUpload = release.steps.find((step) => step.with?.name === "ios-release-ipa");
  assert.equal(ipaUpload.if, "inputs.mode == 'upload'");
  assert.equal(ipaUpload.with["retention-days"], 1);
  assert.equal(ipaUpload.with["compression-level"], 0);
  assert.equal(ipaUpload.with["if-no-files-found"], "error");
  assert.equal(ipaUpload.with.path, "${{ github.workspace }}/.ci/ios-release/export/*.ipa");

  assert.equal(upload["runs-on"], "macos-26");
  assert.equal(upload.needs, "release");
  assert.equal(upload.if, "${{ !cancelled() && inputs.mode == 'upload' && needs.release.result == 'success' }}");
  assert.equal(upload.env, undefined);
  const download = upload.steps.find((step) => step.uses?.startsWith("actions/download-artifact@"));
  assert.equal(download.with.name, "ios-release-ipa");
  const send = upload.steps.find((step) => step.name === "Upload to App Store Connect");
  assert.deepEqual(Object.keys(send.env).sort(), ["ASC_ISSUER", "ASC_KEY_ID", "ASC_KEY_P8", "BUILD", "RELEASE_VERSION"]);
  assert.doesNotMatch(JSON.stringify(upload), /IOS_DEVELOPMENT_P12|ASC_APP_MANAGER/);
  assert.match(send.run, /xcrun altool --upload-app/);

  assert.deepEqual(waitUpload.needs, ["release", "upload"]);
  assert.equal(waitUpload.if, "${{ !cancelled() && inputs.mode == 'upload' && needs.release.result == 'success' && needs.upload.result == 'success' }}");

  const dir = mkdtempSync(join(tmpdir(), "ios-upload-step-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  mkdirSync(join(dir, "ios-release-ipa"));
  writeFileSync(join(dir, "ios-release-ipa", "Ardia.ipa"), "ipa");
  const summary = join(dir, "summary.md");
  writeFileSync(summary, "");
  const fakeKey = Buffer.from("-----BEGIN PRIVATE KEY-----\nTEST\n-----END PRIVATE KEY-----\n").toString("base64");
  const stub = [
    'xcrun() { [ -f "$API_PRIVATE_KEYS_DIR/AuthKey_${ASC_KEY_ID}.p8" ] || return 9; echo "uploaded $* with $ASC_KEY_ID and $ASC_ISSUER"; }',
  ].join("\n");
  const ok = spawnSync("bash", ["--norc", "-c", `${stub}\n${send.run}`], {
    encoding: "utf8",
    env: {
      PATH: process.env.PATH,
      RUNNER_TEMP: dir,
      GITHUB_STEP_SUMMARY: summary,
      ASC_KEY_P8: fakeKey,
      ASC_KEY_ID: "KEY1234567",
      ASC_ISSUER: "11111111-2222-3333-4444-555555555555",
      BUILD: "42",
      RELEASE_VERSION: "1.0.2",
    },
  });
  assert.equal(ok.status, 0, ok.stdout + ok.stderr);
  assert.match(readFileSync(summary, "utf8"), /Uploaded Ardia for iPhone \(native\) 1\.0\.2 \(42\) to App Store Connect\./);
  assert.ok(!existsSync(join(dir, "asc-keys", "AuthKey_KEY1234567.p8")));
  const log = readFileSync(join(dir, "ios-upload.log"), "utf8");
  assert.doesNotMatch(log, /KEY1234567|11111111-2222-3333-4444-555555555555/);
  assert.match(log, /<key id>.*<issuer>/);

  for (const args of [["42", "--export-ipa", "--unsigned"], ["42", "--export-ipa", "--development"]]) {
    const refused = spawnSync("bash", [join(REPO, "apps/iphone/scripts/release-ios"), ...args], { encoding: "utf8" });
    assert.notEqual(refused.status, 0);
    assert.match(refused.stderr, /--export-ipa/);
  }

  const planStep = release.steps.find((step) => step.id === "plan");
  assert.ok(planStep.run.includes("asc.mjs certificates --save"));
  assert.ok(planStep.run.includes("asc.mjs next-build"));
  const runPlan = (extraEnv, stubBody) => {
    const pdir = mkdtempSync(join(tmpdir(), "ios-plan-step-"));
    t.after(() => rmSync(pdir, { recursive: true, force: true }));
    const out = join(pdir, "out");
    const sum = join(pdir, "sum");
    const ascDir = join(pdir, "asc");
    mkdirSync(ascDir, { recursive: true });
    writeFileSync(out, "");
    writeFileSync(sum, "");
    const res = spawnSync("bash", ["--norc", "-c", `${stubBody}\n${planStep.run}`], {
      encoding: "utf8",
      env: {
        PATH: process.env.PATH,
        RUNNER_TEMP: pdir,
        GITHUB_OUTPUT: out,
        GITHUB_STEP_SUMMARY: sum,
        ASC_KEY: join(ascDir, "AuthKey.p8"),
        BUILD_INPUT: "",
        MODE: "upload",
        RELEASE_VERSION: "1.0.2",
        GITHUB_RUN_NUMBER: "9",
        GITHUB_RUN_ATTEMPT: "1",
        ...extraEnv,
      },
    });
    return {
      res,
      outputs: Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").filter(Boolean).map((line) => line.split("="))),
      certsExist: existsSync(join(ascDir, "certificates.json")),
    };
  };
  const okPlan = runPlan(
    {},
    'node() { if [ "$2" = certificates ]; then printf "[]" > "$4"; echo "0 certificates recorded"; else echo "asc: retry" >&2; echo "77"; fi; }',
  );
  assert.equal(okPlan.res.status, 0, okPlan.res.stdout + okPlan.res.stderr);
  assert.equal(okPlan.outputs.build, "77");
  assert.equal(okPlan.outputs.version, "1.0.2");
  assert.equal(okPlan.certsExist, true);
  const failCert = runPlan(
    {},
    'node() { if [ "$2" = certificates ]; then echo "cert boom"; return 1; else echo "77"; fi; }',
  );
  assert.notEqual(failCert.res.status, 0);
  const failBuild = runPlan(
    {},
    'node() { if [ "$2" = certificates ]; then printf "[]" > "$4"; else echo "build boom" >&2; return 1; fi; }',
  );
  assert.notEqual(failBuild.res.status, 0);
});

test("mobile-core cas-key produces weekly prefix and zero-padded 4-hour UTC window", (t) => {
  const casKey = YAML.parse(workflow("mobile-core.yml")).jobs.xcframework.steps.find((step) => step.id === "cas-key");
  const dir = mkdtempSync(join(tmpdir(), "mobile-cas-key-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const runCase = (stamp) => {
    const out = join(dir, `out-${stamp.replace(/\s+/g, "_")}`);
    writeFileSync(out, "");
    const stub = [
      'xcodebuild() { printf "Xcode 27.1\\nBuild version 27B123\\n"; }',
      `date() { echo "${stamp}"; }`,
      'git() { echo "abcdef0123456789"; }',
    ].join("\n");
    const res = spawnSync("bash", ["--norc", "-c", `${stub}\n${casKey.run}`], {
      encoding: "utf8",
      env: { PATH: process.env.PATH, GITHUB_OUTPUT: out, GITHUB_SHA: "0000000000000000" },
    });
    assert.equal(res.status, 0, res.stdout + res.stderr);
    return Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").map((line) => line.split("=")));
  };
  const morning = runCase("2026-W52 20261221 03");
  assert.equal(morning.prefix, "xcode-cas-mobile-core-27B123-2026-W52-");
  assert.equal(morning.window, "20261221-00");
  assert.equal(morning.ardia_ui_hash, "abcdef012345");
  const midday = runCase("2026-W52 20261221 09");
  assert.equal(midday.window, "20261221-08");
  const night = runCase("2026-W52 20261221 23");
  assert.equal(night.window, "20261221-20");
});

test("engine-series.yml uses blobless sparse checkout, main-only cache save, and gates checker tests on PRs", (t) => {
  const { jobs } = YAML.parse(workflow("engine-series.yml"));
  const { steps } = jobs.series;
  const checkout = steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  assert.equal(checkout.filter, "blob:none");
  assert.equal(checkout["sparse-checkout-cone-mode"], false);
  const selected = sparseSelection(t, () => checkout);
  const required = [
    ".github/workflows/engine-series.yml",
    "engine/patches/series",
    "packages/ardiacore/ios/page_script.js",
    "packages/core-rs/BUILD.gn",
    "scripts/engine/series-zero-fuzz.py",
    "scripts/windows/engine/series_win.py",
    "scripts/agent/locked",
    "scripts/agent/engine-build",
    "scripts/lib/cargo-path.sh",
    "scripts/lib/paths.sh",
  ];
  assert.deepEqual(selected("series", [...required, "apps/site/package.json"]), required);
  const restore = steps.find((step) => step.id === "series-base-cache");
  assert.match(restore.uses, /^actions\/cache\/restore@/);
  const save = steps.find((step) => step.uses?.startsWith("actions/cache/save@"));
  assert.ok(save, "engine-series.yml saves series-base cache separately");
  assert.equal(save.if, "${{ github.event_name == 'push' && steps.series-base-cache.outputs.cache-hit != 'true' }}");
  assert.equal(save.with.key, restore.with.key);
  const checker = steps.find((step) => step.name === "Checker tests");
  assert.equal(checker.if, "steps.since.outputs.run_checker_tests == 'true'");
  const checksRepo = YAML.parse(workflow("checks.yml")).jobs.repo.steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  assert.equal(checksRepo.filter, "blob:none");
  const conv = YAML.parse(workflow("conventions.yml")).jobs.conventions.steps.find((step) => step.uses?.startsWith("actions/checkout@")).with;
  assert.equal(conv.filter, "blob:none");
});

test("Linux dev packages default to compile-only while agent-check opts into runtime packages", (t) => {
  const script = repoFile("scripts/ci/gpui-linux-dev-packages.sh");
  assert.match(script, /--runtime\)/);
  const agent = YAML.parse(workflow("agent-check.yml")).jobs.run.steps.find((step) => step.name === "Linux dev packages");
  assert.match(agent.run, /gpui-linux-dev-packages\.sh --runtime /);
  const dir = mkdtempSync(join(tmpdir(), "gpui-dev-pkgs-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  const cache = join(dir, "apt");
  mkdirSync(bin, { recursive: true });
  mkdirSync(cache, { recursive: true });
  writeFileSync(join(cache, "xvfb_21.deb"), "stale");
  writeFileSync(join(dir, "installed"), "");
  writeFileSync(join(bin, "dpkg-query"), `#!/usr/bin/env bash
pkg="\${@: -1}"
if grep -Fxq "$pkg" "${dir}/installed" 2>/dev/null; then
  printf 'installed'
  exit 0
fi
exit 1
`, { mode: 0o755 });
  writeFileSync(join(bin, "sudo"), `#!/usr/bin/env bash
for arg in "$@"; do
  if [[ "$arg" == apt-get ]]; then
    printf '%s\\n' "$@" > "${dir}/apt.args"
    printf '%s\\n' "$@" > "${dir}/pending"
    touch "${cache}/mold_2.deb"
    exit 0
  fi
  if [[ "$arg" == dpkg ]]; then
    if [[ -f "${dir}/pending" ]]; then
      cat "${dir}/pending" >> "${dir}/installed"
      rm -f "${dir}/pending"
    fi
    exit 0
  fi
done
exit 0
`, { mode: 0o755 });
  const env = { ...process.env, PATH: `${bin}:${process.env.PATH}` };
  const compileRes = spawnSync("bash", ["--norc", "scripts/ci/gpui-linux-dev-packages.sh", cache], { cwd: REPO, encoding: "utf8", env });
  assert.equal(compileRes.status, 0, compileRes.stdout + compileRes.stderr);
  const compileArgs = readFileSync(join(dir, "apt.args"), "utf8");
  assert.match(compileArgs, /\bmold\b/);
  assert.match(compileArgs, /\blibasound2t64\b/);
  assert.doesNotMatch(compileArgs, /\bxvfb\b|\bmesa-vulkan-drivers\b|\bgnome-keyring\b|\bbubblewrap\b/);
  assert.equal(existsSync(join(cache, "xvfb_21.deb")), false);
  const runtimeRes = spawnSync("bash", ["--norc", "scripts/ci/gpui-linux-dev-packages.sh", "--runtime", cache], { cwd: REPO, encoding: "utf8", env });
  assert.equal(runtimeRes.status, 0, runtimeRes.stdout + runtimeRes.stderr);
  const runtimeArgs = readFileSync(join(dir, "apt.args"), "utf8");
  for (const pkg of ["xvfb", "mesa-vulkan-drivers", "dbus", "gnome-keyring", "lld", "bubblewrap"]) {
    assert.match(runtimeArgs, new RegExp(`\\b${pkg}\\b`));
  }
});

test("GPUI Linux sticky jobs store rustup and apt caches on their sticky disks", () => {
  const { jobs } = YAML.parse(workflow("gpui.yml"));
  for (const id of ["lint", "linux", "windows-lint"]) {
    const { env, steps } = jobs[id];
    const sticky = dirname(env.CARGO_TARGET_DIR);
    assert.equal(env.RUSTUP_HOME, `${sticky}/rustup`);
    const rust = steps.find((step) => step.id === "env");
    assert.equal(rust.with.linux_packages, undefined);
  }
  for (const id of ["lint", "linux"]) {
    const prep = jobs[id].steps.find((step) => step.run?.includes("gpui-linux-dev-packages.sh"));
    assert.ok(prep, `${id} installs dev packages from sticky disk`);
    assert.match(prep.run, /gpui-linux-dev-packages\.sh "\$sticky\/gpui-apt"/);
  }
  const xwin = jobs["windows-lint"].steps.find((step) => step.name === "Start cross-compile tools install for cargo-xwin");
  assert.equal(xwin.env.ARDIA_APT_CACHE, "/home/runner/.gpui-cache/windows-lint/xwin-apt");
  assert.equal(xwin.env.ARDIA_APT_OFFLINE, "1");
  assert.match(xwin.env.ARDIA_APT_CACHE_READ_ONLY, /github\.event_name != 'push' \|\| github\.ref != 'refs\/heads\/main'/);
});

test("Linux engine cache keys depend on the matched TSV row digest rather than the full table", (t) => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const expectedJobs = [
    "release-packages-x64",
    "release-packages-arm64",
    "release-flatpak-x64",
    "release-flatpak-arm64",
    "gpui-verify",
    "gpui-verify-arm64",
    "gpui-install",
  ];
  for (const id of expectedJobs) {
    const { steps } = jobs[id];
    const keyStep = steps.find((step) => step.id === "engine-key");
    assert.ok(keyStep, `${id} computes engine-key`);
    assert.match(keyStep.run, /row_digest=/);
    const caches = steps.filter((step) => step.with?.key?.startsWith("engine-linux-"));
    assert.ok(caches.length >= 1, `${id} uses engine-linux cache`);
    for (const step of caches) {
      assert.equal(step.with.key, "engine-linux-${{ env.CPU }}-v3-${{ steps.engine-key.outputs.tree }}-${{ steps.engine-key.outputs.row_digest }}");
    }
  }
  const dir = mkdtempSync(join(tmpdir(), "linux-engine-key-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  let pathEnv = process.env.PATH || "";
  if (spawnSync("sha256sum", ["--version"]).status !== 0) {
    const bin = join(dir, ".bin");
    mkdirSync(bin);
    const shim = join(bin, "sha256sum");
    writeFileSync(shim, "#!/bin/sh\nexec shasum -a 256 \"$@\"\n");
    chmodSync(shim, 0o755);
    pathEnv = `${bin}:${pathEnv}`;
  }
  mkdirSync(join(dir, "engine"), { recursive: true });
  mkdirSync(join(dir, "packages/ardiacore"), { recursive: true });
  writeFileSync(join(dir, "engine/engine-key.sh"), "#!/usr/bin/env bash\necho aaaa1111bbbb2222cccc3333dddd4444eeee5555\n", { mode: 0o755 });
  const keyStep = jobs["gpui-verify"].steps.find((step) => step.id === "engine-key");
  const evalDigest = (tsv) => {
    const out = join(dir, "out");
    const tablePath = join(dir, "packages/ardiacore/prebuilt-engines-linux.tsv");
    writeFileSync(out, "");
    if (tsv === null) rmSync(tablePath, { force: true });
    else writeFileSync(tablePath, tsv);
    const res = spawnSync("bash", ["--norc", "-c", keyStep.run], {
      cwd: dir, encoding: "utf8", env: { ...process.env, PATH: pathEnv, GITHUB_OUTPUT: out, SUFFIX: "" },
    });
    assert.equal(res.status, 0, res.stderr);
    return Object.fromEntries(readFileSync(out, "utf8").trim().split("\n").map((line) => line.split("=")));
  };
  const row1 = "aaaa1111bbbb2222cccc3333dddd4444eeee5555\tengine-aaaa1111bbbb\t1111\n";
  const unrelated = "ffff9999eeee8888dddd7777cccc6666bbbb5555\tengine-ffff9999eeee\t9999\n";
  const ancestor = "1111222233334444555566667777888899990000\tengine-111122223333\t3333\n";
  const a = evalDigest(row1);
  const b = evalDigest(row1 + unrelated);
  const c = evalDigest("aaaa1111bbbb2222cccc3333dddd4444eeee5555\tengine-aaaa1111bbbb\t2222\n");
  const d = evalDigest(unrelated);
  const e = evalDigest(unrelated + ancestor);
  const f = evalDigest(null);
  assert.equal(a.row_digest, b.row_digest);
  assert.notEqual(a.row_digest, c.row_digest);
  assert.match(d.row_digest, /^table-[0-9a-f]{16}$/);
  assert.match(e.row_digest, /^table-[0-9a-f]{16}$/);
  assert.notEqual(d.row_digest, e.row_digest);
  assert.equal(f.row_digest, "none");
});

test("Engine CI covers PGO inputs and training never writes the shipping tree or promotes on a schedule", () => {
  const ci = workflow("engine-ci.yml");
  const triggers = triggerPaths(ci, "pull_request");
  for (const path of ["engine/pgo-profiles.json", "engine/patches/build/pgo.py", "scripts/windows/engine/build-env.sh",
    "scripts/engine/pgo/train.mjs", "scripts/engine/pgo/merge.mjs", "scripts/engine/pgo/test_pgo.py", "scripts/engine/pgo/pgo.test.mjs",
    "scripts/benchmarks/desktop/pgo-train.mjs", "scripts/benchmarks/desktop/speedometer.mjs", "scripts/linux/runtime_files.py",
    ".github/workflows/engine-pgo.yml"]) assert.ok(matched(triggers, path), path);
  assert.match(ci, /unittest discover -s scripts\/engine\/pgo/);
  assert.match(ci, /node --test scripts\/engine\/pgo\/\*\.test\.mjs/);
  const { on, jobs, permissions } = YAML.parse(workflow("engine-pgo.yml"));
  assert.deepEqual(Object.keys(on).sort(), ["schedule", "workflow_dispatch"]);
  assert.deepEqual(on.workflow_dispatch.inputs.platform.options.sort(), ["linux-arm64", "linux-x64", "mac-arm64", "mac-x64", "win-arm64", "win-x64"]);
  assert.equal(permissions.contents, "read");
  assert.equal(on.workflow_dispatch.inputs.publish.default, false);
  assert.equal(jobs.build.steps.find((s) => s.uses?.startsWith("useblacksmith/stickydisk@")).with.commit, "false");
  const runs = (job) => jobs[job].steps.map((step) => step.run).join("\n");
  assert.match(runs("build"), /pgo\.py check .*\$CHROMIUM_REF[\s\S]+tree\.sh instrument[\s\S]+stage\.py/);
  assert.match(runs("train"), /node scripts\/engine\/pgo\/train\.mjs/);
  assert.match(runs("merge"), /merge\.mjs[\s\S]+pgo\.py candidate[\s\S]+GITHUB_STEP_SUMMARY/);
  assert.match(jobs.publish.if, /github\.event_name == 'workflow_dispatch' && inputs\.publish$/);
  assert.match(runs("publish"), /pgo\.py verify[\s\S]+gh release upload/);
  assert.doesNotMatch(runs("publish"), /--clobber/);
});

test("Windows GPUI seeds and caches its own OS-native uBlock Origin seed", () => {
  const ubo = YAML.parse(repoFile(".github/actions/ubo/action.yml"));
  const seed = YAML.parse(repoFile(".github/actions/ubo-seed/action.yml"));
  const restore = ubo.runs.steps.find((step) => step.uses?.startsWith("actions/cache/restore@"));
  const save = seed.runs.steps.find((step) => step.uses?.startsWith("actions/cache/save@"));
  assert.ok(restore && save);
  assert.equal(restore.with.path, "${{ inputs.out_dir }}");
  assert.equal(save.with.path, "${{ inputs.out_dir }}");
  assert.equal(restore.with.key, save.with.key);
  assert.equal(
    restore.with.key,
    "${{ runner.os == 'Windows' && 'gpui-ubo-win-v2-' || 'gpui-ubo-v2-' }}${{ hashFiles('crates/ardia-app/resources/ubo.sh', 'scripts/ubo/seed.mjs') }}",
  );
  const winText = workflow("windows.yml");
  assert.ok(matched(triggerPaths(winText, "pull_request"), ".github/actions/ubo-seed/action.yml"));
  const win = YAML.parse(winText);
  const x64 = win.jobs["gpui-x64"].steps;
  const seedIndex = x64.findIndex((step) => step.uses === "./.github/actions/ubo-seed");
  const assembleIndex = x64.findIndex((step) => step.id === "assemble");
  assert.ok(seedIndex > 0 && assembleIndex > seedIndex);
  assert.equal(x64[seedIndex].with.out_dir, "${{ runner.temp }}/gpui-ubo");
  assert.equal(x64[seedIndex].with.chrome, "${{ runner.temp }}/engine/chrome.exe");
  assert.equal(x64[seedIndex].with.save, "${{ steps.ubo.outputs.cache_hit != 'true' }}");
});

test("Linux release and verify apt caches fall back to warm verify and prior-epoch caches", () => {
  const { jobs } = YAML.parse(workflow("linux.yml"));
  const relMeta = jobs["release-packages-x64"].steps.find((step) => step.id === "apt-meta");
  const relCache = jobs["release-packages-x64"].steps.find((step) => step.id === "apt-cache");
  assert.match(relMeta.run, /verify_key=apt-v3-ubuntu-24\.04-\$\{\{ env\.MACHINE \}\}-linux-verify-debs-\$epoch/);
  assert.match(relMeta.run, /prev_prefix=apt-v2-ubuntu-24\.04-\$\{\{ env\.MACHINE \}\}-linux-release-\$\{\{ matrix\.lane == 'appimage' && 'deb' \|\| matrix\.lane \}\}-/);
  assert.equal(
    relCache.with["restore-keys"].trim(),
    "${{ steps.apt-meta.outputs.verify_key }}\n${{ steps.apt-meta.outputs.prev_prefix }}",
  );
  const verifyCache = jobs["gpui-verify"].steps.find((step) => step.id === "apt-cache");
  assert.equal(
    verifyCache.with["restore-keys"],
    "apt-v3-ubuntu-24.04-${{ env.MACHINE }}-linux-verify-debs-",
  );
  const relInstall = jobs["release-packages-x64"].steps.find((step) => step.name === "Runtime and packaging tools (release)");
  const verifyInstall = jobs["gpui-verify"].steps.find((step) => step.id === "runtime-start");
  for (const step of [relInstall, verifyInstall]) {
    assert.equal(
      step.env.ARDIA_APT_REFRESH_CACHE,
      "${{ steps.apt-cache.outputs.cache-hit != 'true' && github.event_name != 'pull_request' }}",
    );
  }
});

const DRAFT_AWARE = ["gpui.yml", "linux.yml", "mobile-core.yml", "windows.yml"];

function pullRequestRun(file, { draft, id }) {
  const { name, concurrency, jobs } = YAML.parse(workflow(file));
  const github = { ref: "refs/pull/1/merge", ref_type: "branch", event_name: "pull_request", workflow: name, run_id: id, event: { pull_request: { draft } } };
  const fill = (text) => String(text).replace(/\$\{\{(.*?)\}\}/g, (_, expression) => new Function("github", "inputs", `return ${expression}`)(github, {}));
  assert.equal(fill(concurrency["cancel-in-progress"]), "true", file);
  const names = Object.values(jobs).map((job) => job.name).filter((job) => job && /pull_request\.draft/.test(job)).map(fill);
  assert.equal(names.length, 1, `${file} marks one job of a run that started as a draft`);
  return { id, draft, workflow: name, group: fill(concurrency.group), job: names[0], conclusion: "SUCCESS" };
}

test("a run that started as a draft never stands in for the ready one, whatever order the push and ready events arrive in", () => {
  const gate = createRequire(import.meta.url)("../../.github/land/gate.cjs");
  const readsDraft = globSync("*.yml", { cwd: join(REPO, ".github/workflows") }).filter((file) => {
    const doc = YAML.parse(workflow(file));
    return doc.concurrency && /pull_request\.draft|pr\.draft/.test(workflow(file));
  });
  assert.deepEqual(readsDraft.sort(), DRAFT_AWARE);
  const check = (entry, name = entry.job) => ({ kind: "check", id: entry.id, suiteId: entry.id, app: "github-actions", workflow: entry.workflow, event: "pull_request", name, status: "COMPLETED", conclusion: entry.conclusion });
  const suite = (entry, status = "COMPLETED") => ({ id: entry.id, app: "github-actions", workflow: entry.workflow, event: "pull_request", hasRun: true, status, conclusion: status === "COMPLETED" ? entry.conclusion : "" });
  const anchor = { id: 1, workflow: gate.ANCHOR_WORKFLOW, conclusion: "SUCCESS" };
  const land = (runs, suites = runs.map((entry) => suite(entry))) => gate.evaluate({
    labels: ["vouch:trusted", gate.LAND], issue: { state: "linked", numbers: [1] }, visual: { state: "unneeded" }, uiSurface: { state: "unneeded" },
    codex: { head: "a", complete: true, review: { commit_sha: "a", status: "completed", has_any_findings: false } },
    contexts: [check(anchor, "conventions"), check({ id: 2, workflow: gate.MERGE_CHECK.workflow, conclusion: "SUCCESS" }, gate.MERGE_CHECK.job), ...runs.map((entry) => check(entry))], suites,
  });
  const enter = (entries) => entries.forEach((entry, at) => {
    if (entries.slice(at + 1).some((later) => later.group === entry.group)) entry.conclusion = "CANCELLED";
  });
  for (const file of DRAFT_AWARE) {
    for (const [order, drafts] of [["push, then ready", [true, false]], ["ready, then push", [false, false]]]) {
      for (const ids of [[10, 20], [20, 10]]) {
        for (const reversed of [false, true]) {
          const runs = drafts.map((draft, at) => pullRequestRun(file, { draft, id: ids[at] }));
          enter(reversed ? [...runs].reverse() : runs);
          const about = `${file}: ${order}, ids ${ids}, ${reversed ? "second" : "first"} run enters first`;
          assert.ok(runs.some((entry) => !entry.draft && entry.conclusion === "SUCCESS"), `${about}: a ready run finishes`);
          if (order === "push, then ready") {
            const [draft, real] = runs;
            assert.equal(real.conclusion, "SUCCESS", about);
            assert.equal(land(runs).state, "success", `${about}: ${land(runs).reasons}`);
            real.conclusion = "FAILURE";
            assert.equal(land(runs).state, "failure", `${about}: the ready run's failure counts`);
            assert.equal(land([draft], [suite(draft), suite(real, "QUEUED")]).state, "pending", `${about}: the ready run hasn't started a job`);
            assert.deepEqual(land([draft]).reasons, [`Ran only as a draft: ${draft.workflow} (push again if no new run starts)`], about);
          }
        }
      }
    }
  }
});

test("Engine CI and PGO blobless checkouts use sparse checkout covering every engine-key input and stream macOS PGO restore", (t) => {
  const engineCi = YAML.parse(workflow("engine-ci.yml"));
  const enginePgo = YAML.parse(workflow("engine-pgo.yml"));
  const seedMac = YAML.parse(workflow("engine-seed-mac.yml"));
  const seedTree = YAML.parse(workflow("engine-seed-tree.yml"));
  const seriesBase = YAML.parse(workflow("engine-series-base.yml"));
  const targets = [
    ...["plan", "pr-tree", "pr-mac", "main-tree", "main-mac"].map((id) => ({
      name: `engine-ci.yml:${id}`,
      step: engineCi.jobs[id].steps.find((s) => s.uses?.startsWith("actions/checkout@")),
    })),
    {
      name: "engine-pgo.yml:build",
      step: enginePgo.jobs.build.steps.find((s) => s.uses?.startsWith("actions/checkout@")),
    },
    {
      name: "engine-seed-mac.yml:chunk",
      step: seedMac.jobs.chunk.steps.find((s) => s.uses?.startsWith("actions/checkout@")),
    },
    {
      name: "engine-seed-tree.yml:chunk",
      step: seedTree.jobs.chunk.steps.find((s) => s.uses?.startsWith("actions/checkout@")),
    },
    ...["pack-linux", "pack-mac", "publish"].map((id) => ({
      name: `engine-series-base.yml:${id}`,
      step: seriesBase.jobs[id].steps.find((s) => s.uses?.startsWith("actions/checkout@")),
    })),
  ];
  const engineInputs = new Set([
    "engine/engine-key.sh",
    "scripts/engine/ci/plan.py",
    "scripts/engine/ci/tree.sh",
    "scripts/engine/ci/mac_tree.sh",
    "scripts/engine/ci/artifact_store.py",
    "scripts/engine/ci/publish.sh",
    "scripts/publish-engine.sh",
    "scripts/linux/publish-engine.sh",
    "scripts/ci/metal-toolchain.sh",
    "packages/ardiacore/prebuilt-engines.tsv",
    "packages/ardiacore/prebuilt-engines-mac-x64.tsv",
    "packages/ardiacore/prebuilt-engines-linux.tsv",
    "packages/ardiacore/prebuilt-engines-linux-arm64.tsv",
    "packages/core-rs/BUILD.gn",
    "apps/browser/assets/offline-game/index.html",
    ".github/engine-ci/age-recipient.txt",
  ]);
  const repoFiles = tracked();
  for (const platform of ["macos", "linux", "win"]) {
    const out = spawnSync(join(REPO, "engine/engine-key.sh"), ["--platform", platform, "--paths"], { cwd: REPO, encoding: "utf8" });
    assert.equal(out.status, 0, out.stderr);
    for (const line of out.stdout.split("\n")) {
      if (!line || line.startsWith(":(")) continue;
      const prefix = `${line}/`;
      const matchedFiles = repoFiles.filter((file) => file === line || file.startsWith(prefix));
      if (matchedFiles.length > 0) {
        for (const file of matchedFiles) engineInputs.add(file);
      } else {
        engineInputs.add(`${line}/probe.txt`);
      }
    }
  }
  const required = [...engineInputs];
  const excluded = [
    "apps/site/public/release-videos/release-0246.mp4",
    "apps/videos/public/launch/daybreak.mp4",
    "apps/iphone/project.yml",
    "apps/android/build.gradle.kts",
    "crates/ardia-app/src/main.rs",
    "third_party/gpui/gpui/src/lib.rs",
    "packages/phone/android/build.gradle.kts",
  ];
  const selected = sparseSelection(t, (name) => targets.find((item) => item.name === name).step.with);
  for (const { name, step } of targets) {
    assert.equal(step.with.filter, "blob:none", name);
    assert.equal(step.with["sparse-checkout-cone-mode"], false, name);
    assert.deepEqual(selected(name, [...required, ...excluded]), required, name);
  }
  const pgoSteps = enginePgo.jobs.build.steps;
  assert.match(pgoSteps[0].run ?? "", /git config --global checkout\.workers 0/);
  const pgoMacRestore = pgoSteps.find((s) => s.run?.includes("artifact_store.py fetch-tree"));
  assert.match(pgoMacRestore.run, /--unpack-root "\$TREE"/);
  assert.match(pgoMacRestore.run, /--finish-preunpacked/);
});

test("Windows arm64 build overlaps MSVC ARM64 setup with checkout and Rust cache restore", (t) => {
  const { steps } = YAML.parse(workflow("windows.yml")).jobs["gpui-arm64-build"];
  const start = steps.findIndex((s) => s.name === "Start MSVC ARM64 toolchain and redist check");
  const checkout = steps.findIndex((s) => s.uses?.startsWith("actions/checkout@"));
  const envStep = steps.findIndex((s) => s.id === "env");
  const waitStep = steps.findIndex((s) => s.name === "Wait for MSVC ARM64 toolchain and redist");
  const build = steps.findIndex((s) => s.id === "build");
  assert.ok(start >= 0 && start < checkout && checkout < envStep && envStep < waitStep && waitStep < build);
  assert.equal(steps[start].if, "env.PACKAGE_BUILD == 'true'");
  assert.equal(steps[waitStep].if, "env.PACKAGE_BUILD == 'true'");
  assert.match(steps[start].run, /Microsoft\.VCToolsVersion\.default\.txt/);
  assert.match(steps[start].run, /Microsoft\.VCRedistVersion\.default\.txt/);
  assert.match(steps[start].run, /mv msvc-arm64\.status\.part msvc-arm64\.status/);
  const dir = mkdtempSync(join(tmpdir(), "win-msvc-join-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(join(dir, "msvc-arm64.log"), "msvc check ok\n");
  writeFileSync(join(dir, "msvc-arm64.status"), "0\n");
  const ok = spawnSync("bash", ["-c", steps[waitStep].run], { encoding: "utf8", env: { ...process.env, RUNNER_TEMP: dir } });
  assert.equal(ok.status, 0, ok.stderr);
  assert.match(ok.stdout, /msvc check ok/);
  writeFileSync(join(dir, "msvc-arm64.status"), "1\n");
  const fail = spawnSync("bash", ["-c", steps[waitStep].run], { encoding: "utf8", env: { ...process.env, RUNNER_TEMP: dir } });
  assert.equal(fail.status, 1);
  assert.match(fail.stdout, /MSVC ARM64 toolchain setup failed/);
});

test("Mac release builds reuse preflight engine key and signing/smoke jobs probe Node 24 and overlap setup", () => {
  const { jobs } = YAML.parse(workflow("release.yml"));
  const buildFinish = jobs.build.steps.find((s) => s.name === "Finish toolchain and engine setup");
  assert.equal(buildFinish.env.PREFLIGHT_TREE, "${{ needs.preflight.outputs.tree }}");
  const buildKeyMatch = buildFinish.run.match(
    /if \[ "\$PORT_SHA" = "\$GITHUB_SHA" \] && \[ -n "\$PREFLIGHT_TREE" \]; then\n([\s\S]*?)\n\s*else\n([\s\S]*?)\n\s*fi/,
  );
  assert.ok(buildKeyMatch, "build Finish step branches on PORT_SHA == GITHUB_SHA and PREFLIGHT_TREE");
  assert.match(buildKeyMatch[1], /printf '%s\\n' "\$PREFLIGHT_TREE" > "\$prep\/engine\.key"/);
  assert.doesNotMatch(buildKeyMatch[1], /engine-key\.sh/);
  assert.match(buildKeyMatch[2], /"\$GPUI_TREE\/engine\/engine-key\.sh" --platform macos > "\$prep\/engine\.key" &/);
  assert.doesNotMatch(buildFinish.run.slice(buildKeyMatch.index + buildKeyMatch[0].length), />\s*"\$prep\/engine\.key"/);
  const intelEngine = jobs["intel-build"].steps.find((s) => s.id === "engine");
  assert.equal(intelEngine.env.PREFLIGHT_TREE, "${{ needs.preflight.outputs.tree }}");
  const intelKeyMatch = intelEngine.run.match(
    /if \[ "\$PORT_SHA" = "\$GITHUB_SHA" \] && \[ -n "\$PREFLIGHT_TREE" \]; then\n([\s\S]*?)\n\s*else\n([\s\S]*?)\n\s*fi/,
  );
  assert.ok(intelKeyMatch, "intel-build engine step branches on PORT_SHA == GITHUB_SHA and PREFLIGHT_TREE");
  assert.match(intelKeyMatch[1], /key="\$PREFLIGHT_TREE"/);
  assert.doesNotMatch(intelKeyMatch[1], /engine-key\.sh/);
  assert.match(intelKeyMatch[2], /key=\$\("\$tree\/engine\/engine-key\.sh" --platform macos\)/);
  assert.doesNotMatch(intelEngine.run.slice(intelKeyMatch.index + intelKeyMatch[0].length), /(?:^|\n)\s*key=/);
  for (const id of ["sign-package", "intel-sign-package", "gpui-invariants", "gpui-smoke"]) {
    const { steps } = jobs[id];
    const probe = steps.findIndex((s) => s.id === "mac-node");
    const setup = steps.findIndex((s) => s.uses?.startsWith("actions/setup-node@"));
    assert.ok(probe >= 0 && setup === probe + 1, `${id} probes preinstalled Node 24 before setup-node`);
    assert.equal(steps[setup].if, "steps.mac-node.outcome == 'success' && steps.mac-node.outputs.ready != 'true'");
    assert.equal(steps[setup].with["node-version"], 24);
    assert.equal(steps[setup].with["package-manager-cache"], false);
  }
  for (const id of ["sign-package", "intel-sign-package"]) {
    const restore = jobs[id].steps.find((s) => s.name === "Validate and finish the unsigned archive");
    const sparkleStart = restore.run.indexOf('scripts/release/sparkle.sh >"$sparkle_out" 2>"$sparkle_log" &');
    const unpackAt = restore.run.indexOf("unpack-build.py");
    const portMatchAt = restore.run.indexOf("port_build_matches");
    const sparkleWait = restore.run.lastIndexOf('wait "$sparkle_pid"');
    const finishAt = restore.run.indexOf("finish-archive.sh");
    assert.ok(sparkleStart >= 0 && unpackAt >= 0 && portMatchAt >= 0 && sparkleWait >= 0 && finishAt >= 0);
    assert.ok(sparkleStart < unpackAt && sparkleWait > portMatchAt && sparkleWait < finishAt);
    assert.match(restore.run, /\[ "\$sparkle_rc" = 0 \] \|\| exit "\$sparkle_rc"/);
    const pack = jobs[id].steps.find((s) => s.name === "Sign, notarize and package");
    const preflightStart = pack.run.indexOf("node scripts/release/preflight.mjs");
    const releaseNoteAt = pack.run.indexOf("scripts/lib/release-note.mjs");
    const identityAt = pack.run.indexOf("security find-identity");
    const preflightWait = pack.run.lastIndexOf('wait "$preflight_pid"');
    const exportAt = pack.run.indexOf("export-sign.sh");
    assert.ok(preflightStart >= 0 && releaseNoteAt >= 0 && identityAt >= 0 && preflightWait >= 0 && exportAt >= 0);
    assert.ok(preflightStart < releaseNoteAt && preflightWait > identityAt && preflightWait < exportAt);
    assert.match(pack.run, /\[ "\$preflight_rc" = 0 \] \|\| exit "\$preflight_rc"/);
  }
});

test("rust.yml parallelizes checkouts, overlaps fmt with clippy, and narrows core_macos scope", () => {
  const doc = YAML.parse(workflow("rust.yml"));
  const { jobs } = doc;
  for (const id of ["core-linux", "core-linux-exports", "core-linux-boringssl", "core-macos", "linux-update-helper"]) {
    const first = jobs[id].steps[0];
    assert.equal(first.name, "Parallel checkout", id);
    assert.match(first.run, /checkout\.workers 0/, id);
    if (jobs[id].defaults?.run?.["working-directory"]) {
      assert.equal(first["working-directory"], ".", `${id} configures checkout before working-directory exists`);
    }
  }
  const fmtClippy = jobs["core-linux"].steps.find((s) => s.name === "Format and Clippy");
  assert.ok(fmtClippy, "core-linux combines Format and Clippy");
  assert.match(fmtClippy.run, /cargo fmt --check >"\$fmt_log" 2>&1 &/);
  assert.match(fmtClippy.run, /cargo clippy --locked --all-targets --all-features -- -D warnings \|\| clippy_rc=\$\?/);
  assert.match(fmtClippy.run, /\[ "\$fmt_rc" -eq 0 \] \|\| exit "\$fmt_rc"/);
  assert.match(fmtClippy.run, /\[ "\$clippy_rc" -eq 0 \] \|\| exit "\$clippy_rc"/);
  const filters = YAML.parse(jobs.changes.steps.find((s) => s.id === "filter").with.filters);
  const macMatch = (path) => filters.core_macos.some((pattern) => globToRegExp(pattern).test(path));
  for (const hit of [
    "packages/core-rs/Cargo.toml",
    "packages/core-rs/Cargo.lock",
    "packages/core-rs/.cargo/config.toml",
    "packages/core-rs/crates/ardia-apple-ffi/src/lib.rs",
    "packages/core-rs/crates/ardia-ffi/src/lib.rs",
    "packages/core-rs/crates/ardia-crypto/src/lib.rs",
    "packages/core-rs/crates/ardia-sync-core/src/lib.rs",
    "packages/core-rs/crates/ardia-import-ffi/src/lib.rs",
    "packages/core-rs/crates/ardia-import-core/src/lib.rs",
    "packages/core-rs/crates/ardia-update-core/Cargo.toml",
    "packages/core-rs/tests/c/smoke.c",
    "packages/core-rs/tests/import-netscape/test_import_netscape.py",
    "packages/core-rs/tests/import-netscape-vectors.json",
    "packages/core-rs/tests/import-bookmarks/test_import_bookmarks.py",
    "packages/core-rs/tests/import-bookmarks-vectors.json",
    "packages/import/ios/Core/NetscapeBookmarks.swift",
    "scripts/lib/cargo-path.sh",
  ]) {
    assert.equal(macMatch(hit), true, `core_macos should match ${hit}`);
  }
  for (const miss of [
    "packages/core-rs/crates/ardia-update-core/src/lib.rs",
    "packages/core-rs/crates/ardia-update-ffi/src/lib.rs",
    "packages/core-rs/crates/ardia-update-verify/src/main.rs",
    "packages/core-rs/crates/ardia-shell-migration/src/lib.rs",
    "packages/core-rs/tests/boringssl/check.sh",
    "packages/core-rs/tests/linux-sync/test_linux_sync.py",
    "packages/core-rs/tests/linux-update/test_linux_update.py",
    "packages/core-rs/tests/windows-update/test_windows_update.py",
    "packages/core-rs/tests/cpp/smoke.cc",
    "packages/core-rs/tests/check_exports.py",
  ]) {
    assert.equal(macMatch(miss), false, `core_macos should skip ${miss}`);
  }
});


test("Verus and Kani use parallel checkouts and Verus caches tools with blobless sparse checkout", (t) => {
  const kani = YAML.parse(workflow("kani.yml"));
  assert.match(kani.jobs.plan.steps[0].run ?? "", /checkout\.workers 0/);
  const verus = YAML.parse(workflow("verus.yml"));
  const { steps } = verus.jobs["trust-gate"];
  assert.match(steps[0].run ?? "", /checkout\.workers 0/);
  const checkout = steps.find((s) => s.uses?.startsWith("actions/checkout@"));
  assert.equal(checkout.with.filter, "blob:none");
  assert.equal(checkout.with["fetch-depth"], 1);
  assert.equal(checkout.with["sparse-checkout-cone-mode"], false);
  const selected = sparseSelection(t, () => checkout.with);
  const required = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo/config.toml",
    "crates/ardia-sync-merge/Cargo.toml",
    "crates/ardia-sync-merge/src/lib.rs",
    "packages/core-rs/.cargo/config.toml",
    "packages/core-rs/Cargo.toml",
    "packages/core-rs/crates/ardia-sync-core/Cargo.toml",
    "third_party/gpui/gpui/Cargo.toml",
    ".github/pdd-kit/trust-gate.mjs",
    "scripts/ci/linux-node24.sh",
    "scripts/ci/rustup.sh",
  ];
  const excluded = [
    "apps/videos/probe.mp4",
    "apps/iphone/probe.yml",
    "engine/probe.cc",
    "extras/plugins/pdf-viewer/engine/Cargo.toml",
    "packages/core-rs/scripts/build-xcframework.sh",
    "spec/probe.md",
  ];
  assert.deepEqual(selected("verus", [...required, ...excluded]), required);
  const probe = steps.findIndex((s) => s.id === "node");
  const setup = steps.findIndex((s) => s.uses?.startsWith("actions/setup-node@"));
  assert.ok(probe >= 0 && setup === probe + 1);
  assert.equal(steps[setup].if, "steps.node.outputs.ready != 'true'");
  assert.equal(steps[setup].with["package-manager-cache"], false);
  for (const id of ["pdd-cache", "rustup-cache", "cargo-cache"]) {
    const restore = steps.find((s) => s.id === id);
    assert.ok(restore?.uses?.startsWith("actions/cache/restore@"), `verus restores ${id}`);
    const save = steps.find((s) => s.uses?.startsWith("actions/cache/save@") && s.with?.key === restore.with.key);
    assert.ok(save, `verus saves ${id}`);
    assert.match(save.if, /github\.event_name == 'push' && github\.ref == 'refs\/heads\/main'/);
  }
  const install = steps.find((s) => s.name === "Install PDD Kit and its pinned Verus");
  const rustupStart = install.run.indexOf('scripts/ci/rustup.sh toolchain install "$VERUS_RUST_TOOLCHAIN"');
  const pddInstall = install.run.indexOf('"$HOME/.local/bin/pdd-kit" tool verus install');
  const rustupWait = install.run.lastIndexOf('wait "$rustup_pid"');
  const rustupExit = install.run.indexOf('exit "$rustup_rc"', rustupWait);
  assert.ok(rustupStart >= 0 && pddInstall >= 0 && rustupWait >= 0 && rustupExit > rustupWait);
  assert.ok(rustupStart < pddInstall && pddInstall < rustupWait);
  const verify = steps.find((s) => s.name === "Verify every Verus crate and require a justified trust account");
  assert.match(verify.run, /manifests="\$\(git grep --cached -l '\^\\\[package\\\.metadata\\\.verus\\\]'/);
  assert.match(verify.run, /\[ ! -f "\$manifest" \]/);
});

test("a job that checks out only listed files gets every module its scripts import", () => {
  const importsOf = (path) => [...repoFile(path).matchAll(/^(?:import|export) (?:[^;"'`]*? from )?"(\.{1,2}\/[^"]+)"/gm)].map((match) => posix.join(posix.dirname(path), match[1]));
  const missing = new Set();
  let checked = 0;
  for (const name of readdirSync(join(REPO, ".github/workflows")).filter((file) => file.endsWith(".yml"))) {
    for (const [job, { steps = [] }] of Object.entries(YAML.parse(workflow(name), { merge: true }).jobs ?? {})) {
      const checkouts = steps.filter((step) => step.uses?.startsWith("actions/checkout@"));
      const lists = checkouts.map((step) => step.with?.["sparse-checkout"]).filter(Boolean);
      if (!lists.length || lists.length < checkouts.length || checkouts.some((step) => step.with["sparse-checkout-cone-mode"] !== false)) continue;
      const entries = lists.join("\n").split("\n").map((line) => line.trim().replace(/^\//, "")).filter(Boolean);
      const has = (path) => entries.some((entry) => globToRegExp(entry.endsWith("/") ? `${entry}**` : entry).test(path));
      const run = steps.map((step) => step.run ?? "").join("\n");
      const started = [...run.matchAll(/\bnode (?:--test )?(scripts\/[\w./-]+\.mjs)/g)].map((match) => match[1]);
      const scripts = new Set([...entries.filter((entry) => /^[\w./-]+(?<!\.test)\.mjs$/.test(entry)), ...started].filter((path) => has(path) && existsSync(join(REPO, path))));
      const seen = new Set();
      const follow = (path) => {
        if (seen.has(path) || !statSync(join(REPO, path), { throwIfNoEntry: false })?.isFile()) return;
        seen.add(path);
        for (const next of importsOf(path)) {
          if (!has(next)) missing.add(`${name} ${job}: ${path} imports ${next}`);
          follow(next);
        }
      };
      for (const path of scripts) follow(path);
      checked += scripts.size;
    }
  }
  assert.ok(checked > 10, `only ${checked} scripts were followed`);
  assert.deepEqual([...missing].sort(), []);
});
