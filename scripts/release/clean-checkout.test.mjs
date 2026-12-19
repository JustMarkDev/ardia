import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import YAML from "yaml";

const { jobs } = YAML.parse(readFileSync(fileURLToPath(new URL("../../.github/workflows/release.yml", import.meta.url)), "utf8"));
const checkFor = (name) => {
  const found = jobs[name].steps.find((step) => step.name === "Checkout untouched");
  assert.ok(found, `${name} has no Checkout untouched step`);
  return found.run;
};

const scrubbedGitEnv = () => {
  const env = { ...process.env };
  for (const key of ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_PREFIX"]) {
    delete env[key];
  }
  return env;
};
const git = (cwd, ...args) => {
  const result = spawnSync("git", ["-c", "user.name=release", "-c", "user.email=release@example.invalid", "-c", "init.defaultBranch=main", ...args], { cwd, env: scrubbedGitEnv(), encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
};
const repo = (dir) => {
  mkdirSync(dir, { recursive: true });
  git(dir, "init", "-q");
  writeFileSync(join(dir, "Cargo.toml"), "[workspace]\n");
  git(dir, "add", ".");
  git(dir, "commit", "-q", "-m", "port");
};
const runCheck = (script, setup) => {
  const workspace = mkdtempSync(join(tmpdir(), "release-clean-checkout-"));
  try {
    repo(workspace);
    setup(workspace);
    return spawnSync("bash", ["--noprofile", "--norc", "-e", "-c", script], { cwd: workspace, env: scrubbedGitEnv(), encoding: "utf8" });
  } finally {
    rmSync(workspace, { recursive: true, force: true });
  }
};

for (const name of ["build", "intel-build", "sign-package", "appcast-deltas", "intel-sign-package"]) {
  test(`${name} passes the clean-tree check with an explicit gpui_ref checked out into gpui/`, () => {
    const result = runCheck(checkFor(name), (workspace) => {
      repo(join(workspace, "gpui"));
      mkdirSync(join(workspace, "dist"));
      writeFileSync(join(workspace, "dist", "Ardia.dmg"), "");
    });
    assert.equal(result.status, 0, result.stdout + result.stderr);
  });

  test(`${name} still fails when the release changes the port checkout`, () => {
    const result = runCheck(checkFor(name), (workspace) => {
      repo(join(workspace, "gpui"));
      writeFileSync(join(workspace, "gpui", "Cargo.toml"), "changed\n");
      writeFileSync(join(workspace, "gpui", "stray.txt"), "");
    });
    assert.notEqual(result.status, 0);
    assert.match(result.stdout, /release changed files in the checkout:/);
    assert.match(result.stdout, /gpui\/Cargo\.toml/);
    assert.match(result.stdout, /gpui\/stray\.txt/);
  });

  test(`${name} still fails on changes to the release checkout, including a gpui/ that is not a port checkout`, () => {
    const result = runCheck(checkFor(name), (workspace) => {
      writeFileSync(join(workspace, "Cargo.toml"), "changed\n");
      mkdirSync(join(workspace, "gpui"));
      writeFileSync(join(workspace, "gpui", "stray.txt"), "");
    });
    assert.notEqual(result.status, 0);
    assert.match(result.stdout, /Cargo\.toml/);
    assert.match(result.stdout, /gpui\/stray\.txt/);
  });
}
