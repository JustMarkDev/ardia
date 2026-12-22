import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, watch, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { PACKAGE_INPUTS, mergeCheck, parse, testEnvironment, testsToRun } from "./merge-check.mjs";

const RULE = 'execFileSync("git", ["ls-files"])';

function repository(t) {
  const root = mkdtempSync(join(tmpdir(), "merge-check-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const repo = join(root, "repo");
  const scratch = join(root, "scratch");
  mkdirSync(repo);
  mkdirSync(scratch);
  const git = (...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "core.hooksPath=/dev/null", ...args], { cwd: repo, encoding: "utf8" }).trim();
  const commit = (files) => {
    for (const [file, text] of Object.entries(files)) {
      mkdirSync(dirname(join(repo, file)), { recursive: true });
      writeFileSync(join(repo, file), text);
    }
    git("add", "-A");
    git("commit", "-q", "-m", "change");
    return git("rev-parse", "HEAD");
  };
  git("init", "-q", "-b", "main");
  const fork = commit({ "package.json": JSON.stringify({ scripts: { "test:root": 'node --test "scripts/**/*.test.mjs"' } }), "shared.txt": "one\n" });
  const branch = (name, files) => {
    git("checkout", "-q", "-B", name, fork);
    return commit(files);
  };
  const check = (commitId, runTests) => mergeCheck({ repo, commit: commitId, main: "main", scratchRoot: scratch, log: () => {}, runTests });
  return { git, branch, check, scratch };
}

test("a rule test that landed on main runs against a green PR, whichever of the two landed first", async (t) => {
  const { git, branch, check, scratch } = repository(t);
  const rule = { "scripts/lib/rule.test.mjs": RULE };
  const file = { "scripts/ci/new.mjs": "breaks the rule" };
  for (const [landed, open] of [[rule, file], [file, rule]]) {
    branch("main", landed);
    const pull = branch("pull", open);
    const seen = [];
    const result = await check(pull, (cwd, files) => {
      seen.push(...files, ...readdirSync(join(cwd, "scripts/ci")), ...readdirSync(join(cwd, "scripts/lib")));
      return 1;
    });
    assert.equal(result, 1);
    assert.deepEqual(seen, ["scripts/lib/rule.test.mjs", "new.mjs", "rule.test.mjs"]);
    assert.equal(await check(pull, () => 0), 0);
  }
  assert.deepEqual(readdirSync(scratch), []);
  assert.equal(git("worktree", "list").split("\n").length, 1);
});

test("a conflict is reported without running tests, and a crash still removes the scratch checkout", async (t) => {
  const { git, branch, check, scratch } = repository(t);
  branch("main", { "shared.txt": "main\n" });
  assert.equal(await check(branch("pull", { "shared.txt": "pull\n" }), () => assert.fail("ran")), 3);
  await assert.rejects(check(branch("other", { "other.txt": "x\n" }), () => { throw new Error("stopped"); }), /stopped/);
  assert.deepEqual(readdirSync(scratch), []);
  assert.equal(git("worktree", "list").split("\n").length, 1);
});

test("changed tests and the tests beside changed scripts run, except slow ones that never scan the repository", () => {
  const picks = (changed, source = "one fixture") => testsToRun({ changed, globs: ["scripts/**/*.test.mjs", "apps/site/src/**/*.test.ts"], read: (file) => (file.includes("deleted") ? "" : file.includes("conventions") ? RULE : source) }).slice(1);
  assert.deepEqual(picks(["scripts/a.test.mjs", "scripts/deleted.test.mjs", "docs/a.md"]), ["scripts/a.test.mjs"]);
  assert.deepEqual(picks(["scripts/lint-pipefail-readers.mjs", "scripts/linux/apt.sh"]), ["scripts/lint-pipefail-readers.test.mjs", "scripts/linux/apt.test.mjs"]);
  assert.deepEqual(picks(["scripts/agent/pick-host", "apps/site/src/data/benchDates.ts"]), ["apps/site/src/data/benchDates.test.ts", "scripts/agent/pick-host.test.mjs"]);
  const slow = "scripts/ci/workflow-paths.test.mjs";
  assert.deepEqual([picks([slow]), picks([slow], RULE), picks([slow], "readdirSync(WORKFLOWS)")], [[], [slow], [slow]]);
});

for (const signal of ["SIGTERM", "SIGHUP"]) test(`the check fetches main itself and cleans up when ${signal} interrupts it`, async (t) => {
  const { git, branch, scratch } = repository(t);
  const repo = git("rev-parse", "--show-toplevel");
  const source = join(import.meta.dirname, "..");
  const files = { "scripts/ci/hang.test.mjs": 'import { renameSync, writeFileSync } from "node:fs"; writeFileSync(process.env.TMPDIR + "/starting", String(process.pid)); renameSync(process.env.TMPDIR + "/starting", process.env.TMPDIR + "/started"); setInterval(() => {}, 1000);' };
  for (const file of ["agent/merge-check.mjs", "ci/select-root-tests.mjs", "lint-pipefail-readers.mjs"]) files[`scripts/${file}`] = "";
  const pull = branch("pull", files);
  for (const file of ["agent/merge-check.mjs", "ci/select-root-tests.mjs", "lint-pipefail-readers.mjs"]) copyFileSync(join(source, file), join(repo, "scripts", file));
  git("remote", "add", "origin", repo);
  git("config", "remote.origin.fetch", "+refs/heads/other:refs/remotes/origin/other");
  const watcher = watch(scratch);
  t.after(() => watcher.close());
  const started = new Promise((resolve) => watcher.on("change", (event, name) => name === "started" && resolve("started")));
  const child = spawn(process.execPath, ["scripts/agent/merge-check.mjs", pull], { cwd: repo, env: { PATH: process.env.PATH, HOME: scratch, TMPDIR: scratch }, stdio: "ignore" });
  const ended = once(child, "exit");
  assert.equal(await Promise.race([started, ended]), "started");
  assert.equal(git("rev-parse", "refs/remotes/origin/main"), git("rev-parse", "main"));
  const hanging = Number(readFileSync(join(scratch, "started"), "utf8"));
  child.kill(signal);
  assert.notEqual((await ended)[0], 0);
  assert.throws(() => process.kill(hanging, 0), { code: "ESRCH" });
  assert.deepEqual(readdirSync(scratch).filter((name) => name.startsWith(".ardia-merge-check")), []);
  assert.equal(git("worktree", "list").split("\n").length, 1);
});

test("a merge that changes the packages stops before any test, whichever side changed them", async (t) => {
  const { git, branch, check, scratch } = repository(t);
  const other = { [PACKAGE_INPUTS[1]]: "other\n" };
  branch("main", { "main.txt": "x\n" });
  const changing = branch("pull", other);
  git("checkout", "-q", "main");
  assert.equal(await check(changing, () => assert.fail("ran")), 4);
  const pull = branch("pull", { "pull.txt": "x\n" });
  branch("main", other);
  git("checkout", "-q", pull);
  assert.equal(await check(pull, () => assert.fail("ran")), 4);
  assert.deepEqual(readdirSync(scratch), []);
});

test("a pull request's tests get no tokens and an empty home folder", async (t) => {
  assert.deepEqual(testEnvironment({ PATH: "/bin", GH_TOKEN: "x", SSH_AUTH_SOCK: "y", HOME: "/me" }, "/empty"), { PATH: "/bin", HOME: "/empty", RUSTUP_HOME: "/me/.rustup" });
  const { branch, check, scratch } = repository(t);
  const pull = branch("pull", { "pull.txt": "x\n" });
  assert.equal(await check(pull, (cwd, files, env) => { assert.ok(env.HOME.startsWith(scratch)); assert.deepEqual(readdirSync(env.HOME), []); return 0; }), 0);
});

test("a commit is required and unknown flags are refused", () => {
  assert.equal(parse(["abc", "--main", "x"]).main, "x");
  for (const bad of [[], ["--main"], ["abc", "--fast"], ["abc", "--jobs", "0"], ["abc", "def"]]) assert.equal(parse(bad), null, bad.join(" "));
});
