import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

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

for (const name of ["build", "intel-build", "sign-package", "appcast-deltas", "intel-sign-package", "intel-appcast-deltas"]) {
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

for (const name of ["build", "intel-build"]) {
  test(`${name} prunes only transient target files and leaves both checkouts clean`, (t) => {
    const workspace = mkdtempSync(join(tmpdir(), "release-cache-"));
    t.after(() => rmSync(workspace, { recursive: true, force: true }));
    repo(workspace);
    const tree = join(workspace, "gpui");
    repo(tree);
    const target = join(workspace, ".gpui-target");
    const profile = jobs[name].env.METAL_PROFILE;
    const drop = ["ardia", "libardia_app.rlib", "doc/index.html", "incremental/state", "deps/test.d", "build/helper/out/helper.dSYM/file", "test.rcgu.o"];
    const keep = ["build/ardia-app/hash/out/ardia", "build/ardia-app/hash/out/libardia_app-hash.rlib", "build/ardia/hash/out/ardia.dSYM/file", ".fingerprint/hash/dep-bin-ardia", ".fingerprint/hash/keep.d", "deps/libtest.rlib"];
    for (const file of [...drop, ...keep]) {
      const path = join(target, profile, file);
      mkdirSync(join(path, ".."), { recursive: true });
      writeFileSync(path, "data");
    }
    const uboSeed = join(target, "gpui-ubo/ubo/ext/manifest.json");
    mkdirSync(join(uboSeed, ".."), { recursive: true });
    writeFileSync(uboSeed, "{}");
    const ubolKeep = join(target, "gpui-ubol-webkit/keep.d");
    mkdirSync(join(ubolKeep, ".."), { recursive: true });
    writeFileSync(ubolKeep, "data");
    const script = jobs[name].steps.find((step) => step.id === "prepare-cache").run;
    const result = spawnSync("bash", ["-ec", 'PORT_SHA=$(git -C "$GPUI_TREE" rev-parse HEAD)\n' + script], {
      env: { ...scrubbedGitEnv(), GPUI_TREE: tree, GPUI_TARGET_DIR: target, METAL_PROFILE: profile, GITHUB_WORKSPACE: process.cwd(), XCODE: "27A" },
      encoding: "utf8",
    });
    assert.equal(result.status, 0, result.stderr);
    for (const file of drop) assert.ok(!existsSync(join(target, profile, file)), file);
    for (const file of keep) assert.ok(existsSync(join(target, profile, file)), file);
    assert.ok(!existsSync(join(target, "gpui-ubo/ubo")));
    assert.ok(existsSync(ubolKeep));
    assert.ok(existsSync(join(target, "gpui-source-times.json")));
    const clean = spawnSync("bash", ["-ec", checkFor(name)], { cwd: workspace, env: scrubbedGitEnv(), encoding: "utf8" });
    assert.equal(clean.status, 0, clean.stdout + clean.stderr);
  });
}
