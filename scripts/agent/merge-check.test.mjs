import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { requirePackage } from "../lib/packages.cjs";
import { PACKAGE_INPUTS, mergeCheck, parse, testEnvironment, testsToRun } from "./merge-check.mjs";

const YAML = requirePackage("yaml");
const RULE = 'execFileSync("git", ["ls-files"])';

function repository(t, { forkedDaysAgo = 0 } = {}) {
  const root = mkdtempSync(join(tmpdir(), "merge-check-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const repo = join(root, "repo");
  const scratch = join(root, "scratch");
  mkdirSync(repo);
  mkdirSync(scratch);
  const forked = `${Math.floor(Date.now() / 1000) - forkedDaysAgo * 86400} +0000`;
  const dates = { GIT_AUTHOR_DATE: forked, GIT_COMMITTER_DATE: forked };
  const git = (...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "core.hooksPath=/dev/null", ...args], { cwd: repo, encoding: "utf8", env: { ...process.env, ...dates } }).trim();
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
  for (const name of Object.keys(dates)) delete dates[name];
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

test("CI tests a branch that left main 40 days ago, with the packages of the merged code", async (t) => {
  const { git, branch, scratch } = repository(t, { forkedDaysAgo: 40 });
  const pull = branch("pull", { "pull.txt": "x\n" });
  branch("main", { [PACKAGE_INPUTS[1]]: "newer\n" });
  for (const name of ["allowFilter", "allowAnySHA1InWant"]) git("config", `uploadpack.${name}`, "true");
  const checkout = join(scratch, "ci");
  git("clone", "-q", "--depth=1", "--filter=blob:none", "--branch=pull", `file://${git("rev-parse", "--show-toplevel")}`, checkout);
  const { steps } = YAML.parse(readFileSync(new URL("../../.github/workflows/merge-check.yml", import.meta.url), "utf8")).jobs.merged;
  const merge = steps.findIndex((step) => step.name === "Merge into the current main");
  assert.ok(merge > 0 && merge < steps.findIndex((step) => step.id === "root-deps"));
  execFileSync("bash", ["-c", steps[merge].run], { cwd: checkout, env: { ...process.env, HEAD_SHA: pull }, stdio: "pipe" });
  const main = /--main (\S+)/.exec(steps.at(-1).run)[1];
  let ran = 0;
  assert.equal(await mergeCheck({ repo: checkout, commit: pull, main, scratchRoot: scratch, log: () => {}, runTests: () => { ran += 1; return 0; } }), 0);
  assert.equal(ran, 1);
});

test("CI leaves out no file that Checks downloads for the repository tests", () => {
  const leftOut = (workflow, job) => {
    const { steps } = YAML.parse(readFileSync(new URL(`../../.github/workflows/${workflow}`, import.meta.url), "utf8")).jobs[job];
    const { "sparse-checkout": paths } = steps.find((step) => step.uses?.startsWith("actions/checkout@") && step.with["sparse-checkout"]).with;
    return paths.split("\n").filter((path) => path.startsWith("!"));
  };
  const everyShard = leftOut("checks.yml", "repo");
  assert.ok(everyShard.length);
  assert.deepEqual(leftOut("merge-check.yml", "merged").filter((path) => !everyShard.includes(path)), []);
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

for (const signal of ["SIGTERM", "SIGHUP"]) test(`the check fetches main itself and cleans up when ${signal} interrupts it`, { timeout: 60_000 }, async (t) => {
  const { git, branch, scratch } = repository(t);
  const repo = git("rev-parse", "--show-toplevel");
  const source = join(import.meta.dirname, "..");
  const server = createServer().listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  const files = { "scripts/ci/hang.test.mjs": `import { connect } from "node:net"; connect(${server.address().port}, "127.0.0.1").on("close", () => process.exit());` };
  for (const file of ["agent/merge-check.mjs", "ci/select-root-tests.mjs", "lint-pipefail-readers.mjs"]) files[`scripts/${file}`] = "";
  const pull = branch("pull", files);
  for (const file of ["agent/merge-check.mjs", "ci/select-root-tests.mjs", "lint-pipefail-readers.mjs"]) copyFileSync(join(source, file), join(repo, "scripts", file));
  git("remote", "add", "origin", repo);
  git("config", "remote.origin.fetch", "+refs/heads/other:refs/remotes/origin/other");
  const connected = once(server, "connection");
  const child = spawn(process.execPath, ["scripts/agent/merge-check.mjs", pull], { cwd: repo, env: { PATH: process.env.PATH, HOME: scratch, TMPDIR: scratch }, stdio: "ignore" });
  const ended = once(child, "exit");
  const [hanging] = await Promise.race([connected, ended]);
  assert.ok(hanging?.remoteAddress, "the check ended before its tests started");
  t.after(() => hanging.destroy());
  const gone = once(hanging.on("error", () => {}).resume(), "close");
  assert.equal(git("rev-parse", "refs/remotes/origin/main"), git("rev-parse", "main"));
  child.kill(signal);
  assert.notEqual((await ended)[0], 0);
  await gone;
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
