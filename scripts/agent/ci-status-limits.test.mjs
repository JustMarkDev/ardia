import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { cacheOf, writeJson, pr, fixture } from "./ci-status-fixtures.mjs";

test("while GitHub's API limit is spent, a wait keeps waiting instead of falling back, and a plain read says when to retry", (t) => {
  const { run, calls } = fixture(t);
  const waited = run(["--run", "900", "--wait", "--deadline", "0.8"], { FAKE_GH_DOWN: "1" });
  assert.equal(waited.status, 124, `a wait rides out the limit to its deadline, not exit 2: ${waited.stderr}`);
  const plain = run(["7"], { FAKE_GH_DOWN: "1" });
  assert.equal(plain.status, 2);
  assert.match(plain.stderr, /API limit is spent until \d\d:\d\d/);
  const graphql = calls().filter((line) => line.startsWith("api graphql")).length;
  assert.ok(graphql <= 2, `the poller paused instead of polling into the limit (${graphql} GraphQL calls)`);
});

test("a spent GraphQL limit leaves REST polling running: a run wait still sees its run finish", (t) => {
  const { run, setRuns, calls } = fixture(t);
  setRuns({ id: 900, path: ".github/workflows/agent-check.yml", status: "in_progress", conclusion: null, display_title: "x" });
  const first = run(["--run", "900"], { FAKE_GH_GRAPHQL_DOWN: "1" });
  assert.equal(first.status, 0, first.stderr);
  setRuns({ id: 900, path: ".github/workflows/agent-check.yml", status: "completed", conclusion: "success", display_title: "x" });
  const done = run(["--run", "900", "--wait", "--deadline", "30"], { FAKE_GH_GRAPHQL_DOWN: "1" });
  assert.equal(done.status, 0, done.stderr);
  assert.match(done.stdout, /run 900 success/);
  const graphql = calls().filter((line) => line.startsWith("api graphql")).length;
  assert.ok(graphql <= 1, `GraphQL is left alone once its limit is known spent (${graphql} calls)`);
  const pr = run(["7"], { FAKE_GH_GRAPHQL_DOWN: "1" });
  assert.equal(pr.status, 2);
  assert.match(pr.stderr, /API limit is spent until/);
});

test("a REST limit hit on one older run's lookup is ridden out, not answered with 2", (t) => {
  const { run } = fixture(t);
  const waited = run(["--run", "123", "--wait", "--deadline", "0.8"], { FAKE_GH_RUN_LIMIT: "1" });
  assert.equal(waited.status, 124, `a wait rides out the limit to its deadline, not exit 2: ${waited.stderr}`);
});

test("an answer to a request sent before the wait began doesn't count as fetched after it", async (t) => {
  const { env, run } = fixture(t);
  const cache = cacheOf(env);
  mkdirSync(cache, { recursive: true });
  const holder = spawn("python3", ["-c", "import fcntl, sys, time; f = open(sys.argv[1], 'a'); fcntl.flock(f, fcntl.LOCK_EX); print('held', flush=True); time.sleep(30)", join(cache, "poller.lock")], { stdio: ["ignore", "pipe", "ignore"] });
  t.after(() => holder.kill("SIGKILL"));
  await new Promise((resolve) => holder.stdout.once("data", resolve));
  const later = Date.now() / 1000 + 1;
  const old = { number: 7, branch: "branch-7", cross_repo: false, head: pr(7).headRefOid, rollup: "SUCCESS", counts: { success: 1 }, checks: [{ workflow: "CI", name: "build", state: "SUCCESS", at: "" }], head_seen_at: later - 600, requested_at: later - 600, detailed_at: later, fetched_at: later };
  writeJson(join(cache, "status.json"), { repo: "example/repo", fetched_at: later, errors: [], failed: [], poll: 1, runs: {}, prs: { 7: old } });
  const result = run(["--wait", "7", "--until", "green", "--deadline", "0.5"], { AC_CI_POLL: "600" });
  assert.equal(result.status, 124, "the answer to an old request isn't fresh for this wait");
});
