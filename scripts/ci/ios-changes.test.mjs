import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const SCRIPT = join(REPO, "scripts/ci/ios-changes.sh");

function repo(t) {
  const dir = mkdtempSync(join(tmpdir(), "ios-changes-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const git = (...args) => execFileSync("git", ["-C", dir, ...args], { encoding: "utf8" }).trim();
  git("init", "-q");
  git("config", "user.email", "ci@example.invalid");
  git("config", "user.name", "ci");
  git("config", "commit.gpgsign", "false");
  const commit = (files) => {
    for (const [path, text] of Object.entries(files)) {
      mkdirSync(dirname(join(dir, path)), { recursive: true });
      writeFileSync(join(dir, path), text);
    }
    git("add", "-A");
    git("commit", "-q", "--allow-empty", "-m", "change");
    return git("rev-parse", "HEAD");
  };
  const base = commit({ "README.md": "base\n" });
  const plan = (files, env = {}) => {
    const head = commit(files);
    const run = spawnSync(SCRIPT, [base, head], { cwd: dir, encoding: "utf8", env: { ...process.env, ...env } });
    assert.equal(run.status, 0, run.stderr);
    git("reset", "-q", "--hard", base);
    return Object.fromEntries(run.stdout.trim().split("\n").map((line) => line.split("=")));
  };
  return { plan, base, dir };
}

test("shared TypeScript runs the Swift parity tests, not the simulator build", (t) => {
  const { plan } = repo(t);
  assert.deepEqual(plan({ "packages/core/src/probe.ts": "x\n" }), { app: "false", packages: "true" });
  assert.deepEqual(plan({ "packages/sync/src/probe.ts": "x\n" }), { app: "false", packages: "true" });
});

test("docs and TypeScript tests in the shared packages run nothing", (t) => {
  const { plan } = repo(t);
  assert.deepEqual(plan({ "packages/sync/probe.md": "x\n", "packages/core/src/probe.test.ts": "x\n" }), { app: "false", packages: "false" });
});

test("phone TypeScript the Debug simulator build never bundles runs nothing", (t) => {
  const { plan } = repo(t);
  assert.deepEqual(plan({ "apps/phone/src/probe.tsx": "x\n", "packages/phone/src/probe.ts": "x\n" }), { app: "false", packages: "false" });
});

test("native iPhone code and Pods inputs run the simulator build on every PR push", (t) => {
  const { plan } = repo(t);
  assert.deepEqual(plan({ "apps/phone/ios/Probe.lock": "x\n" }), { app: "true", packages: "false" });
  assert.deepEqual(plan({ "apps/phone/patches/probe.patch": "x\n" }), { app: "true", packages: "false" });
  assert.deepEqual(plan({ [join("apps", "phone", "package.json")]: "x\n" }), { app: "true", packages: "false" });
  assert.deepEqual(plan({ [join("apps", "iphone", "scripts", "check-privacy-keys")]: "x\n" }), { app: "true", packages: "false" });
  assert.deepEqual(plan({ "apps/phone/ios/Ardia/Probe.swift": "x\n" }), { app: "true", packages: "true" });
  assert.deepEqual(plan({ "packages/phone/ios/ArdiaKit/Sources/Probe.swift": "x\n" }), { app: "true", packages: "true" });
  assert.deepEqual(plan({ [join("packages", "phone", "package.json")]: "x\n" }), { app: "true", packages: "false" });
  assert.deepEqual(plan({ [join("packages", "phone", "expo-module.config.json")]: "x\n" }), { app: "true", packages: "false" });
});

test("pure core-rs xcframework and packages/sync changes defer the simulator build until IOS_LAND=true", (t) => {
  const { plan } = repo(t);
  const deferred = [
    "packages/core-rs/crates/ardia-sync-core/src/probe.rs",
    "packages/sync/ios/Core/Probe.swift",
    join("packages", "sync", "Package.swift"),
    ".github/actions/core-rs-xcframework/action.yml",
    "scripts/ci/rustup.sh",
  ];
  for (const file of deferred) {
    assert.deepEqual(plan({ [file]: "x\n" }), { app: "false", packages: "true" }, `${file} defers app on intermediate PR pushes`);
    assert.deepEqual(plan({ [file]: "x\n" }, { IOS_LAND: "false" }), { app: "false", packages: "true" }, `${file} defers app when IOS_LAND=false`);
    assert.deepEqual(plan({ [file]: "x\n" }, { IOS_LAND: "true" }), { app: "true", packages: "true" }, `${file} runs app on IOS_LAND=true`);
  }
  assert.deepEqual(plan({ "packages/core-rs/crates/ardia-sync-core/tests/probe.rs": "x\n" }, { IOS_LAND: "true" }), { app: "false", packages: "false" });
  assert.deepEqual(plan({ "packages/core-rs/tests/probe.json": "x\n" }, { IOS_LAND: "true" }), { app: "false", packages: "true" });
  assert.deepEqual(plan({ "packages/core-rs/probe.gn": "x\n" }, { IOS_LAND: "true" }), { app: "false", packages: "false" });
});

test("the workflow itself and a full run run both", (t) => {
  const { plan } = repo(t);
  assert.deepEqual(plan({ ".github/workflows/ios.yml": "x\n" }), { app: "true", packages: "true" });
  assert.deepEqual(plan({ "scripts/ci/ios-changes.sh": "x\n" }), { app: "true", packages: "true" });
  assert.deepEqual(plan({ "scripts/ci/pod-install.sh": "x\n" }), { app: "true", packages: "false" });
  assert.deepEqual(plan({ "README.md": "y\n" }, { IOS_FULL: "true" }), { app: "true", packages: "true" });
});

test("a base the checkout lacks runs both", (t) => {
  const { base, dir } = repo(t);
  for (const missing of ["0".repeat(40), "1".repeat(40), "HEAD^1"]) {
    const run = spawnSync(SCRIPT, [missing, base], { cwd: dir, encoding: "utf8" });
    assert.equal(run.status, 0, run.stderr);
    assert.equal(run.stdout, "app=true\npackages=true\n");
  }
});

test("the macOS jobs run unless the plan says they needn't, so a failed plan never skips them", () => {
  const text = readFileSync(join(REPO, ".github/workflows/ios.yml"), "utf8").replace(/\r\n/g, "\n");
  for (const job of ["app", "packages"]) {
    assert.ok(
      text.includes(`  ${job}:\n    needs: changes\n    if: \${{ !cancelled() && needs.changes.result != 'skipped' && (needs.changes.result != 'success' || needs.changes.outputs.${job} != 'false') }}\n`),
      `${job} falls back to running`,
    );
  }
  const step = text.match(/\n      - id: plan\n((?: {8}[^\n]*\n)+)/)?.[1] ?? "";
  assert.match(step, /\n          set -o pipefail\n/, "a failing plan fails the step");
  assert.match(step, /\n          full=false\n/, "main pushes and land PRs scope by diff unless full-ci is set");
  assert.match(step, /\n          land=true\n/, "main pushes run with IOS_LAND=true");
  assert.match(step, /\n            git rev-parse --verify HEAD\^2 >\/dev\/null\n/, "a pull request diffs its merge commit");
  assert.match(step, /\n            if \[ "\$GITHUB_RUN_ATTEMPT" != 1 \]; then\n              draft=\$\(gh api "repos\/\$GITHUB_REPOSITORY\/pulls\/\$PR" --jq \.draft\)\n              labels=\$\(gh api "repos\/\$GITHUB_REPOSITORY\/pulls\/\$PR" --jq '\[\.labels\[\]\.name\]'\)\n            fi\n/, "a rerun reads the draft state and labels the pull request has now");
  assert.match(step, /\n            land=false\n/, "intermediate PR pushes default to IOS_LAND=false");
  assert.ok(step.includes(`case "$labels" in *'"full-ci"'*) full=true ;; esac`), "only full-ci forces both jobs");
  assert.ok(step.includes(`case "$labels" in *'"full-ci"'* | *'"land"'*) land=true ;; esac`), "full-ci and land enable IOS_LAND");
  assert.ok(step.includes(`if [ "$draft" = true ]; then`), "draft pull requests skip macOS jobs unless labelled full-ci or land");
  assert.ok(step.includes(`*'"full-ci"'* | *'"land"'*) ;;`), "full-ci and land un-skip draft pull requests");
  assert.match(step, /\n          IOS_FULL=\$full IOS_LAND=\$land scripts\/ci\/ios-changes\.sh HEAD\^1 HEAD \| tee -a "\$GITHUB_OUTPUT"\n/);
  assert.ok(text.includes("cancel-in-progress: ${{ github.event_name == 'pull_request' || github.event_name == 'push' }}\n"), "superseded PR and main pushes cancel in progress");
});

test("the Swift tests that read another repository file run when it changes", (t) => {
  const { plan } = repo(t);
  const swift = (dir) => readdirSync(join(REPO, dir), { recursive: true }).filter((name) => name.endsWith(".swift")).map((name) => join(REPO, dir, name));
  const named = new Set();
  for (const file of swift("packages/phone/ios")) {
    for (const [, path] of readFileSync(file, "utf8").matchAll(/"(?:\.\.\/)*((?:apps|packages)\/[A-Za-z0-9_.\/-]+\.[a-z]+)"/g)) {
      if (existsSync(join(REPO, path))) named.add(path);
    }
  }
  assert.ok(named.size >= 4, "the scan finds the files the Swift tests read");
  for (const path of named) assert.equal(plan({ [path]: "probe\n" }).packages, "true", `a change to ${path} runs the Swift tests`);
});

test("the iOS workflow's trigger covers every path the plan reads", () => {
  const text = readFileSync(join(REPO, ".github/workflows/ios.yml"), "utf8").replace(/\r\n/g, "\n");
  const script = readFileSync(SCRIPT, "utf8");
  const triggers = [...text.matchAll(/^ {6}- "([^"]+)"$/gm)].map(([, path]) => path);
  const covered = (path) => triggers.some((pattern) => (pattern.endsWith("/**") ? path === pattern.slice(0, -3) || path.startsWith(pattern.slice(0, -2)) : path === pattern));
  const paths = [...script.matchAll(/^ {2}([a-z.][A-Za-z0-9_./-]+)$/gm)].map(([, path]) => path);
  assert.ok(paths.length > 20, "the scan finds the plan's paths");
  for (const path of paths) assert.ok(covered(path), `ios.yml's paths miss ${path}, which the plan reads`);
});
