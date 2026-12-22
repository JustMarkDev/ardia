import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { requirePackage } from "../lib/packages.cjs";

const YAML = requirePackage("yaml");

const here = dirname(fileURLToPath(import.meta.url));
const workflow = YAML.parse(readFileSync(join(here, "../../.github/workflows/agent-check.yml"), "utf8"));
const job = workflow.jobs.run;
const step = (name) => job.steps.find((candidate) => candidate.name === name);
const download = step("Download artifacts of other runs");
const notWindows = { skip: process.platform === "win32" && "drives bash scripts" };
const scratch = realpathSync(mkdtempSync(join(tmpdir(), "agent-run-download-")));
test.after(() => rmSync(scratch, { recursive: true, force: true }));

const bin = join(scratch, "bin");
const ghLog = join(scratch, "gh.log");
mkdirSync(bin);
writeFileSync(
  join(bin, "gh"),
  `#!/bin/bash
echo "$*" >> "${ghLog}"
case "$*" in
  "auth status" | "run download"*) ;;
  *dispatches*) echo '{"workflow_run_id": 5150, "html_url": "https://example.invalid/runs/5150"}' ;;
  *"actions/runs/5150 --jq .html_url") echo https://example.invalid/runs/5150 ;;
  *"actions/runs/5150 --jq"*) echo "completed success" ;;
  *"actions/runs/5150/jobs"*) ;;
  *) exit 1 ;;
esac
`,
);
chmodSync(join(bin, "gh"), 0o755);
const env = (extra) => ({ ...process.env, PATH: `${bin}:${process.env.PATH}`, ...extra });

test("only the download step holds a token, which can read and never write, and it runs before any of the branch's code", () => {
  assert.deepEqual(workflow.permissions, { contents: "read" });
  assert.deepEqual(job.permissions, { actions: "read", contents: "read" });
  const holdsToken = (value) => /github\.token|GITHUB_TOKEN|GH_TOKEN|secrets\./.test(JSON.stringify(value));
  assert.equal(holdsToken(job.env), false, "the job's environment reaches every step");
  assert.deepEqual(job.steps.filter(holdsToken), [download]);
  assert.equal(step("Run").env.AGENT_DOWNLOADS, "${{ runner.temp }}/agent-downloads");
  const checkouts = job.steps.filter((candidate) => candidate.uses?.startsWith("actions/checkout@"));
  assert.equal(checkouts.length, 2);
  for (const checkout of checkouts) {
    assert.equal(checkout.with["persist-credentials"], false);
    assert.ok(job.steps.indexOf(download) < job.steps.indexOf(checkout));
  }
  assert.ok(job.steps.indexOf(step("Inputs")) < job.steps.indexOf(download), "the list is checked first");
});

test("the workflow takes only run ids with plain artifact names", notWindows, () => {
  const check = (list) =>
    spawnSync("bash", ["-eo", "pipefail", "-c", step("Inputs").run], {
      encoding: "utf8",
      env: env({ AGENT_SHA: "f".repeat(40), AGENT_NONCE: "n", AGENT_ARTIFACT: "", AGENT_DOWNLOAD_LIST: list }),
    });
  for (const list of ["", "5/a", "50951110938/linux-ci-bins-x64 50948729909/linux-ci-bins-x64"]) {
    const { status, stderr } = check(list);
    assert.equal(status, 0, `${list}: ${stderr}`);
  }
  for (const list of ["a/b", "5/", "5/../x", "5/a/b", "5/a  6/b", " 5/a", "5/a\n6/b", "5/$(id)", "5/*", "5/-D", "-R/x"]) {
    const { status, stdout } = check(list);
    assert.equal(status, 1, JSON.stringify(list));
    assert.match(stdout, /::error::downloads must be/);
  }
});

test("each artifact goes to its own folder, from this repository", notWindows, () => {
  rmSync(ghLog, { force: true });
  const { status, stderr } = spawnSync("bash", ["-eo", "pipefail", "-c", download.run], {
    encoding: "utf8",
    env: env({ AGENT_DOWNLOAD_LIST: "11/bins 22/bins", GITHUB_REPOSITORY: "o/r", RUNNER_TEMP: "/runner" }),
  });
  assert.equal(status, 0, stderr);
  assert.deepEqual(readFileSync(ghLog, "utf8").trim().split("\n"), [
    "run download 11 -R o/r -n bins -D /runner/agent-downloads/11/bins",
    "run download 22 -R o/r -n bins -D /runner/agent-downloads/22/bins",
  ]);
});

const repo = join(scratch, "repo");
const git = (...args) => execFileSync("git", ["-C", repo, "-c", "user.name=t", "-c", "user.email=t@t", ...args], { stdio: "ignore" });
if (process.platform !== "win32") {
  mkdirSync(join(repo, "scripts", "agent"), { recursive: true });
  mkdirSync(join(repo, "scripts", "lib"), { recursive: true });
  copyFileSync(join(here, "run"), join(repo, "scripts", "agent", "run"));
  copyFileSync(join(here, "../lib/current-copy.sh"), join(repo, "scripts", "lib", "current-copy.sh"));
  execFileSync("git", ["init", "-q", "--bare", "-b", "main", join(scratch, "origin.git")]);
  git("init", "-q", "-b", "main");
  git("add", ".");
  git("commit", "-q", "-m", "init");
  git("remote", "add", "origin", join(scratch, "origin.git"));
  git("push", "-q", "-u", "origin", "main");
}

function agentRun(...args) {
  rmSync(ghLog, { force: true });
  const result = spawnSync(join(repo, "scripts", "agent", "run"), args, {
    cwd: repo,
    encoding: "utf8",
    timeout: 60_000,
    env: env({ AC_RUN_FIRST_POLL: "0", AC_RUN_POLL: "0", AC_RUN_HOSTS: "", AC_RUN_MIN_FREE_GB: "0" }),
  });
  const calls = existsSync(ghLog) ? readFileSync(ghLog, "utf8").split("\n") : [];
  return { ...result, dispatch: calls.find((line) => line.includes("dispatches")) };
}

test("--download sends every artifact to CI, and a run without it still suits a workflow that has no such input", notWindows, () => {
  const both = agentRun("--runner", "ubuntu", "--download", "11/bins", "--download", "22/bins", "--", "true");
  assert.equal(both.status, 0, both.stderr);
  assert.match(both.dispatch, /inputs\[downloads\]=11\/bins 22\/bins /);
  const auto = agentRun("--download", "11/bins", "--", "echo", "RAN_HERE");
  assert.equal(auto.status, 0, auto.stderr);
  assert.doesNotMatch(auto.stdout, /RAN_HERE/);
  assert.match(auto.dispatch, /inputs\[downloads\]=11\/bins /);
  const without = agentRun("--runner", "ubuntu", "--", "true");
  assert.equal(without.status, 0, without.stderr);
  assert.doesNotMatch(without.dispatch, /downloads/);
});

test("--download refuses other places to run and anything but RUN_ID/NAME", notWindows, () => {
  for (const args of [["--local", "--download", "1/a"], ["--host", "mini2", "--download", "1/a"], ["--download", "a"], ["--download", "1/a 2/b"], ["--download", "1/../a"]]) {
    const { status, stderr, dispatch } = agentRun(...args, "--", "true");
    assert.equal(status, 64, `${args}: ${stderr}`);
    assert.match(stderr, /--download/);
    assert.equal(dispatch, undefined);
  }
});
