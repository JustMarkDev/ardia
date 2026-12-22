import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const script = join(root, "scripts/release/promote-source.sh");
const workflowText = readFileSync(join(root, ".github/workflows/release.yml"), "utf8");
const workflow = YAML.parse(workflowText);
const { jobs } = workflow;

const SOURCE = "a".repeat(40);
const HEAD = "b".repeat(40);
const macArtifacts = ["release", "release-zip", "release-dmg", "release-symbols"];
const passedJobs = ["preflight", "build", "gpui-smoke", "gpui-update-smoke", "publish"];

const sandbox = mkdtempSync(join(tmpdir(), "promote-source-"));
process.on("exit", () => rmSync(sandbox, { recursive: true, force: true }));
const bin = join(sandbox, "bin");
mkdirSync(bin);
writeFileSync(
  join(bin, "gh"),
  [
    "#!/usr/bin/env bash",
    'echo "$*" >> "$GH_LOG"',
    'case "$*" in',
    '  *"/compare/"*) printf "%s\\n" "$STUB_COMPARE"; exit "${STUB_COMPARE_RC:-0}" ;;',
    '  *"/contents/version.env"*) printf "%s\\n" "$STUB_VERSION_ENV" ;;',
    '  *"/artifacts"*) printf "%s" "$STUB_ARTIFACTS" ;;',
    '  *"/jobs"*) printf "%s" "$STUB_JOBS" ;;',
    '  *"/actions/runs/"*) printf "%s\\n" "$STUB_RUN"; exit "${STUB_RUN_RC:-0}" ;;',
    '  *) echo "unexpected gh $*" >&2; exit 9 ;;',
    "esac",
    "",
  ].join("\n"),
);
chmodSync(join(bin, "gh"), 0o755);

let counter = 0;
const promote = ({
  fromRun = "4242",
  dryRun = "false",
  version = "0.2.52-nightly.4",
  head = HEAD,
  linux = "false",
  windows = "false",
  run = {},
  compare = "ahead",
  versionEnv,
  artifacts = macArtifacts,
  jobsPassed = passedJobs,
  jobsFailed = [],
} = {}) => {
  const fields = {
    path: ".github/workflows/release.yml",
    event: "workflow_dispatch",
    status: "completed",
    conclusion: "success",
    sha: SOURCE,
    repo: "ardia-browser/ardia",
    title: "macOS release dry run",
    ...run,
  };
  const dir = join(sandbox, `case-${counter++}`);
  mkdirSync(dir);
  const out = join(dir, "values");
  const log = join(dir, "gh.log");
  writeFileSync(log, "");
  const result = spawnSync("bash", [script, out], {
    encoding: "utf8",
    env: {
      PATH: `${bin}:${process.env.PATH}`,
      GH_LOG: log,
      FROM_RUN: fromRun,
      DRY_RUN: dryRun,
      VERSION: version,
      GITHUB_REPOSITORY: "ardia-browser/ardia",
      GITHUB_SHA: head,
      LINUX_REQUESTED: linux,
      WINDOWS_REQUESTED: windows,
      STUB_RUN: [fields.path, fields.event, fields.status, fields.conclusion, fields.sha, fields.repo, fields.title].join("\u001f"),
      STUB_COMPARE: compare,
      STUB_VERSION_ENV: versionEnv ?? `ARDIA_VERSION=${version}\nARDIA_BUILD=159\nARDIA_MIN_MACOS=14.0`,
      STUB_ARTIFACTS: artifacts.map((name) => `${name}\n`).join(""),
      STUB_JOBS: [...jobsPassed.map((name) => `${name}\tsuccess\n`), ...jobsFailed.map((name) => `${name}\tfailure\n`)].join(""),
    },
  });
  const values = existsSync(out)
    ? Object.fromEntries(
        readFileSync(out, "utf8")
          .trim()
          .split("\n")
          .map((line) => line.split(/=(.*)/s).slice(0, 2)),
      )
    : null;
  return { ...result, values, calls: readFileSync(log, "utf8") };
};

const refused = (options, pattern) => {
  const result = promote(options);
  assert.notEqual(result.status, 0, result.stdout + result.stderr);
  assert.match(result.stdout, pattern);
  assert.equal(result.values, null, "a refused promotion writes no values");
  return result;
};

test("a passing dry run on an earlier commit of the same version is promoted and tagged on the commit it built", () => {
  const result = promote();
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.deepEqual(result.values, {
    promoted: "true",
    source_run_id: "4242",
    tag_sha: SOURCE,
    source_has_symbols: "true",
    source_has_intel: "false",
    source_has_intel_zip: "false",
    source_has_intel_dmg: "false",
    source_has_intel_symbols: "false",
    source_has_linux: "false",
    source_has_linux_rpm: "false",
    source_has_linux_arm64: "false",
    source_has_linux_arm64_flatpak: "false",
    source_has_windows: "false",
  });
  assert.match(result.calls, new RegExp(`compare/${SOURCE}\\.\\.\\.${HEAD}`));
  assert.match(result.calls, new RegExp(`contents/version\\.env\\?ref=${SOURCE}`));
  assert.match(result.calls, /--paginate repos\/ardia-browser\/ardia\/actions\/runs\/4242\/artifacts\?per_page=100/);
});

test("a dry run on the dispatched commit itself needs no ancestry lookup", () => {
  const result = promote({ head: SOURCE });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(result.values.tag_sha, SOURCE);
  assert.doesNotMatch(result.calls, /compare\//);
});

test("from_run is refused with dry_run=true or a non-numeric ID before GitHub is asked", () => {
  assert.equal(refused({ dryRun: "true" }, /dry_run=false/).calls, "");
  assert.equal(refused({ fromRun: "12a" }, /numeric workflow run ID/).calls, "");
  assert.equal(refused({ fromRun: "../runs/1" }, /numeric workflow run ID/).calls, "");
});

test("the source run must be a completed, successful release.yml dry run dispatched in this repository", () => {
  refused({ run: { path: ".github/workflows/gpui.yml" } }, /not \.github\/workflows\/release\.yml/);
  refused({ run: { event: "push" } }, /not workflow_dispatch/);
  refused({ run: { status: "in_progress", conclusion: "" } }, /ended in_progress\/, not completed\/success/);
  refused({ run: { conclusion: "failure" } }, /not completed\/success/);
  refused({ run: { repo: "someone/fork" } }, /not ardia-browser\/ardia/);
  refused({ run: { title: "Publish macOS release 0.2.52-nightly.4" } }, /not a dry run/);
  refused({ run: { sha: "" } }, /no commit SHA/);
});

test("the source commit must be the dispatched commit or an ancestor carrying the same version", () => {
  refused({ compare: "behind" }, /isn't this commit .* or one before it \(behind\)/);
  refused({ compare: "diverged" }, /isn't this commit .* or one before it \(diverged\)/);
  refused({ versionEnv: "ARDIA_VERSION=0.2.52-nightly.3\nARDIA_BUILD=158" }, /ARDIA_VERSION '0\.2\.52-nightly\.3' in version\.env, not 0\.2\.52-nightly\.4/);
  assert.equal(promote({ versionEnv: 'ARDIA_VERSION="0.2.52-nightly.4"' }).status, 0);
});

test("the macOS candidate and a passed dry-run publish job are required", () => {
  for (const name of ["release", "release-zip", "release-dmg"]) {
    refused({ artifacts: macArtifacts.filter((artifact) => artifact !== name) }, new RegExp(`lacks an unexpired ${name} artifact`));
  }
  refused({ jobsPassed: passedJobs.filter((name) => name !== "publish"), jobsFailed: ["publish"] }, /publish job didn't pass/);
  const noSymbols = promote({ artifacts: ["release", "release-zip", "release-dmg"] });
  assert.equal(noSymbols.status, 0, noSymbols.stdout);
  assert.equal(noSymbols.values.source_has_symbols, "false");
});

test("Intel ships only when its artifacts are there and its launch check passed", () => {
  const intel = promote({ artifacts: [...macArtifacts, "intel-release", "intel-release-zip", "intel-release-dmg", "intel-release-symbols"], jobsPassed: [...passedJobs, "intel-launch"] });
  assert.equal(intel.status, 0, intel.stdout);
  assert.equal(intel.values.source_has_intel, "true");
  assert.equal(intel.values.source_has_intel_zip, "true");
  assert.equal(intel.values.source_has_intel_dmg, "true");
  assert.equal(intel.values.source_has_intel_symbols, "true");
  refused({ artifacts: [...macArtifacts, "intel-release"], jobsFailed: ["intel-launch"] }, /intel-launch job didn't pass/);
});

test("requested Linux and Windows packages must come from the source run, signed", () => {
  const linuxArtifacts = [...macArtifacts, "linux", "linux-update", "linux-rpm", "linux-arm64-signed", "linux-arm64-flatpak"];
  const linux = promote({ linux: "true", artifacts: linuxArtifacts, jobsPassed: [...passedJobs, "linux-sign"] });
  assert.equal(linux.status, 0, linux.stdout);
  assert.equal(linux.values.source_has_linux, "true");
  assert.equal(linux.values.source_has_linux_rpm, "true");
  assert.equal(linux.values.source_has_linux_arm64, "true");
  assert.equal(linux.values.source_has_linux_arm64_flatpak, "true");
  refused({ linux: "true", artifacts: linuxArtifacts.filter((a) => a !== "linux-arm64-flatpak"), jobsPassed: [...passedJobs, "linux-sign", "linux-arm64-flatpak"] }, /lacks an unexpired linux-arm64-flatpak artifact/);
  assert.equal(promote({ artifacts: linuxArtifacts, jobsPassed: [...passedJobs, "linux-sign"] }).values.source_has_linux, "false");
  refused({ linux: "true", artifacts: [...macArtifacts, "linux"], jobsPassed: [...passedJobs, "linux-sign"] }, /lacks an unexpired linux-update artifact/);
  refused({ linux: "true", artifacts: linuxArtifacts, jobsFailed: ["linux-sign"] }, /linux-sign job didn't pass/);

  const windowsArtifacts = [...macArtifacts, "windows-release-x64", "windows-release-arm64", "windows-release-source", "windows-update"];
  const windows = promote({ windows: "true", artifacts: windowsArtifacts, jobsPassed: [...passedJobs, "windows-sign"] });
  assert.equal(windows.status, 0, windows.stdout);
  assert.equal(windows.values.source_has_windows, "true");
  for (const name of windowsArtifacts.slice(macArtifacts.length)) {
    refused({ windows: "true", artifacts: windowsArtifacts.filter((artifact) => artifact !== name), jobsPassed: [...passedJobs, "windows-sign"] }, new RegExp(`lacks an unexpired ${name} artifact`));
  }
  refused({ windows: "true", artifacts: windowsArtifacts, jobsFailed: ["windows-sign"] }, /windows-sign job didn't pass/);
});

test("expired artifacts don't count", () => {
  assert.match(readFileSync(script, "utf8"), /--jq '\.artifacts\[\] \| select\(\.expired == false\) \| \.name'/);
});

const statusFunctions = /\b(always|cancelled|failure|success)\(\)/;
const evaluate = (name, context) => {
  const job = jobs[name];
  const needs = [job.needs ?? []].flat();
  const raw = job.if === undefined ? "" : String(job.if).replace(/^\$\{\{\s*/, "").replace(/\s*\}\}$/, "");
  const implicitSuccess = !statusFunctions.test(raw);
  if (implicitSuccess && !needs.every((need) => context.results[need] === "success")) return false;
  if (!raw) return true;
  const js = raw
    .replace(/needs\.([a-z0-9-]+)\.result/g, (_, need) => JSON.stringify(context.results[need] ?? ""))
    .replace(/needs\.([a-z0-9-]+)\.outputs\.([a-z_]+)/g, (_, need, output) => JSON.stringify(context.outputs[need]?.[output] ?? ""))
    .replace(/inputs\.([a-z_]+)/g, (_, input) => JSON.stringify(context.inputs[input]))
    .replace(/!cancelled\(\)/g, "true");
  return Boolean(new Function("contains", `return (${js});`)((haystack, needle) => String(haystack).includes(needle)));
};
const simulate = (inputs, preflightOutputs, engine = "true") => {
  const pending = new Set(Object.keys(jobs));
  const results = {};
  const outputs = { preflight: preflightOutputs, "intel-build": { engine }, "intel-sign-package": { engine } };
  while (pending.size) {
    const ready = [...pending].find((name) => [jobs[name].needs ?? []].flat().every((need) => need in results));
    assert.ok(ready, "release.yml's needs graph has a cycle");
    pending.delete(ready);
    results[ready] = evaluate(ready, { inputs, results, outputs }) ? "success" : "skipped";
    if (ready === "publish") outputs.publish = { primary_outcome: results.publish };
  }
  return results;
};
const promotedOutputs = {
  promoted: "true",
  source_run_id: "4242",
  tag_sha: SOURCE,
  source_has_symbols: "true",
  source_has_intel: "true",
  source_has_linux: "true",
  source_has_linux_arm64: "true",
  source_has_linux_arm64_flatpak: "true",
  source_has_windows: "true",
};
const promotedInputs = { version: "0.2.52", dry_run: false, linux: true, windows: true, iphone: true, from_run: "4242" };

test("release.yml takes an optional from_run string", () => {
  const input = workflow.on.workflow_dispatch.inputs.from_run;
  assert.equal(input.type, "string");
  assert.equal(input.default, "");
  assert.equal(workflow.on.workflow_dispatch.inputs.dry_run.default, true);
});

test("promoting skips every build, sign and smoke job and still runs publish, arch, aur, iphone and site-downloads", () => {
  const results = simulate(promotedInputs, promotedOutputs);
  const ran = Object.keys(results).filter((name) => results[name] === "success").sort();
  assert.deepEqual(ran, ["arch", "aur", "iphone", "preflight", "publish", "site-downloads"]);
  for (const name of ["checks", "checks-macos", "build", "sign-package", "appcast-deltas", "gpui-invariants", "gpui-smoke", "gpui-update-smoke", "intel-build", "intel-sign-package", "intel-appcast-deltas", "intel-launch", "linux", "linux-arm64", "linux-arm64-flatpak", "linux-arm64-sign", "linux-sign", "linux-rpm-sign", "windows", "windows-sign"]) {
    assert.equal(results[name], "skipped", name);
  }
  const nightly = simulate({ ...promotedInputs, version: "0.2.52-nightly.4" }, promotedOutputs);
  assert.equal(nightly.aur, "skipped");
  assert.equal(nightly.arch, "success");
  assert.equal(nightly["site-downloads"], "success");
  const noLinux = simulate({ ...promotedInputs, linux: false }, { ...promotedOutputs, source_has_linux: "false" });
  assert.equal(noLinux.arch, "skipped");
  assert.equal(noLinux.aur, "skipped");
  assert.equal(noLinux["site-downloads"], "success");
  const noWindows = simulate({ ...promotedInputs, windows: false }, { ...promotedOutputs, source_has_windows: "false" });
  assert.equal(noWindows["site-downloads"], "success");
  const macOnly = simulate(
    { ...promotedInputs, linux: false, windows: false },
    { ...promotedOutputs, source_has_linux: "false", source_has_windows: "false" },
  );
  assert.equal(macOnly.publish, "success");
  assert.equal(macOnly["site-downloads"], "skipped");
});

test("site downloads follow the primary publication even if Intel later fails", () => {
  const site = jobs["site-downloads"];
  assert.equal(jobs.publish.outputs?.primary_outcome, "${{ steps.publish-arm64.outcome }}");
  assert.match(site.if, /!cancelled\(\)/);
  for (const os of ["windows", "linux"]) {
    assert.ok(site.if.includes(`needs.${os}.result == 'success'`));
    assert.ok(site.if.includes(`needs.preflight.outputs.source_has_${os} == 'true'`));
  }
  assert.equal(site.steps[0].run, "gh workflow run deploy.yml --ref main -f service=site");
  const refresh = (primary_outcome) => evaluate("site-downloads", {
    inputs: promotedInputs,
    results: { publish: "failure", linux: "skipped", windows: "skipped" },
    outputs: { preflight: promotedOutputs, publish: { primary_outcome } },
  });
  assert.equal(refresh("success"), true);
  assert.equal(refresh("failure"), false);
  assert.equal(refresh("skipped"), false);
});

test("without from_run every build, sign and smoke job runs and publish waits for them", () => {
  const plain = { promoted: "false", source_run_id: "", tag_sha: HEAD };
  const results = simulate({ ...promotedInputs, from_run: "" }, plain);
  for (const name of ["checks", "checks-macos", "build", "sign-package", "appcast-deltas", "gpui-invariants", "gpui-smoke", "gpui-update-smoke", "intel-build", "intel-sign-package", "intel-appcast-deltas", "intel-launch", "linux", "linux-arm64-flatpak", "linux-sign", "windows", "windows-sign", "publish", "arch", "aur"]) {
    assert.equal(results[name], "success", name);
  }
  const dry = simulate({ ...promotedInputs, from_run: "", dry_run: true }, plain);
  assert.equal(results["site-downloads"], "success");
  assert.equal(dry["site-downloads"], "skipped");
  const armOnly = simulate({ ...promotedInputs, from_run: "" }, plain, "false");
  assert.equal(armOnly["intel-sign-package"], "skipped");
  assert.equal(armOnly["intel-appcast-deltas"], "skipped");
  assert.equal(armOnly["intel-launch"], "skipped");
  assert.equal(armOnly.publish, "success");
  assert.equal(dry.publish, "success");
  assert.equal(dry.arch, "skipped");
});

test("preflight resolves the promotion before the port's checks and hands on tag_sha", () => {
  assert.equal(jobs.preflight.outputs.tag_sha, "${{ steps.plan.outputs.tag_sha }}");
  assert.equal(jobs.preflight.permissions.actions, "read");
  const plan = jobs.preflight.steps.find((step) => step.id === "plan");
  assert.equal(plan.env.FROM_RUN, "${{ inputs.from_run }}");
  const call = plan.run.indexOf('scripts/release/promote-source.sh "$promotion"');
  assert.ok(call >= 0 && call < plan.run.indexOf('GPUI_REF="${GPUI_REF:-$tag_sha}"'));
  assert.ok(plan.run.indexOf('GPUI_REF="${GPUI_REF:-$tag_sha}"') < plan.run.indexOf("gh api"));
  assert.match(plan.run, /if \[ -n "\$\{FROM_RUN:-\}" \]; then\n\s+scripts\/release\/promote-source\.sh/);
  assert.match(plan.run, /tag_sha="\$\{tag_sha:-\$GITHUB_SHA\}"/);
  assert.match(plan.run, /echo "tag_sha=\$tag_sha"/);
  assert.match(plan.run, /printf '%s\\n' promoted=false /);
});

test("publish downloads the promoted run's artifacts and tags the commit the dry run built", () => {
  const { publish, aur } = jobs;
  assert.equal(publish.permissions.actions, "read");
  assert.equal(aur.permissions.actions, "read");
  const download = publish.steps.find((step) => step.id === "download");
  assert.equal(download.env.SOURCE_RUN_ID, "${{ needs.preflight.outputs.source_run_id || github.run_id }}");
  assert.match(download.run, /gh run download "\$SOURCE_RUN_ID"/);
  for (const step of aur.steps.filter((candidate) => candidate.uses?.startsWith("actions/download-artifact@"))) {
    assert.equal(step.with["run-id"], "${{ needs.preflight.outputs.source_run_id || github.run_id }}");
    assert.equal(step.with["github-token"], "${{ github.token }}");
  }
  const verify = publish.steps.find((step) => step.name === "Verify promoted dry-run artifacts");
  assert.equal(verify.if, "needs.preflight.outputs.promoted == 'true'");
  assert.equal(verify.env.TAG_SHA, "${{ needs.preflight.outputs.tag_sha }}");
  assert.match(verify.run, /grep -Fxq "commit \$TAG_SHA" "\$dist\/provenance\.txt"/);
  assert.match(verify.run, /notarized by Apple/);
  const intel = publish.steps.find((step) => step.id === "linux-assets");
  assert.equal(intel.env.TAG_SHA, "${{ needs.preflight.outputs.tag_sha }}");
  assert.match(intel.run, /grep -Fxq "commit \$TAG_SHA"/);
  const tag = publish.steps.find((step) => step.name === "Tag");
  assert.equal(tag.if, "${{ !inputs.dry_run }}");
  assert.equal(tag.env.TAG_SHA, "${{ needs.preflight.outputs.tag_sha || github.sha }}");
  assert.match(tag.run, /git tag "v\$VERSION" "\$TAG_SHA"/);
  assert.doesNotMatch(tag.run, /GITHUB_SHA/);
});

test("the tag step tags a promoted commit the shallow checkout lacks", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "promote-tag-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const git = (cwd, ...args) => {
    const result = spawnSync("git", args, { cwd, encoding: "utf8", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" } });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout.trim();
  };
  const origin = join(dir, "origin");
  mkdirSync(origin);
  git(origin, "init", "-q", "-b", "main");
  git(origin, "config", "uploadpack.allowReachableSHA1InWant", "true");
  git(origin, "commit", "-q", "--allow-empty", "-m", "dry run");
  const built = git(origin, "rev-parse", "HEAD");
  git(origin, "commit", "-q", "--allow-empty", "-m", "later");
  const clone = join(dir, "clone");
  git(dir, "clone", "-q", "--depth", "1", `file://${origin}`, clone);
  const tag = jobs.publish.steps.find((step) => step.name === "Tag");
  const result = spawnSync("bash", ["-c", tag.run], { cwd: clone, encoding: "utf8", env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", VERSION: "0.2.52", TAG_SHA: built } });
  assert.equal(result.status, 0, result.stderr);
  assert.equal(git(origin, "rev-parse", "v0.2.52^{commit}"), built);
});
