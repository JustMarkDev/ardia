import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { execute, ciStatus, cacheOf, writeJson, pr, fixture, until, graphqlCalls } from "./ci-status-fixtures.mjs";

test("ten readers at once start one poller, and readers never call GitHub themselves", { timeout: 60_000 }, async (t) => {
  const { env, dir, calls } = fixture(t);
  const parentLog = join(dir, "gh-parents.log");
  const readerPids = new Set();
  const githubParents = () => {
    if (!existsSync(parentLog)) return new Set();
    return new Set(readFileSync(parentLog, "utf8").trim().split(/\s+/).map(Number).filter((pid) => Number.isSafeInteger(pid) && pid > 1));
  };
  t.after(() => {
    for (const pid of githubParents()) {
      if (readerPids.has(pid)) continue;
      try {
        process.kill(pid);
      } catch (error) {
        if (error.code !== "ESRCH") throw error;
      }
    }
  });
  const read = async () => {
    const result = execute(ciStatus, ["7"], {
      env: { ...env, AC_CI_POLL: "120", AC_CI_IDLE_EXIT: "120", FAKE_GH_PARENT_LOG: parentLog },
      signal: t.signal,
    });
    readerPids.add(result.child.pid);
    const { stdout } = await result;
    assert.match(stdout, /^#7 PR 7/);
  };
  await Promise.all(Array.from({ length: 10 }, read));
  const afterReaders = calls();
  assert.equal(graphqlCalls(afterReaders), 1, "one poller makes the initial GraphQL call");
  const parents = githubParents();
  assert.equal(parents.size, 1, "one process makes all initial GitHub calls");
  assert.ok([...parents].every((pid) => !readerPids.has(pid)), "GitHub calls come from the poller");
  for (let i = 0; i < 5; i++) await read();
  assert.deepEqual(calls(), afterReaders, "a fresh cache answers without a GitHub call");
});

test("--wait returns when the PR turns green, and exits 1 when it turns red instead", async (t) => {
  const { env, setPrs, calls } = fixture(t);
  const waiter = spawn(ciStatus, ["--wait", "7", "--until", "green", "--deadline", "30"], { env, stdio: ["ignore", "pipe", "pipe"] });
  const exited = new Promise((resolve) => waiter.on("exit", resolve));
  await until(() => graphqlCalls(calls()) >= 2, 20_000, "the poller to see the pending PR twice");
  setPrs(pr(7, { state: "SUCCESS", checks: [["build", "COMPLETED", "SUCCESS"]] }));
  assert.equal(await exited, 0);
  setPrs(pr(8, { state: "FAILURE", checks: [["build", "COMPLETED", "FAILURE"]] }));
  const red = spawnSync(ciStatus, ["--wait", "8", "--until", "green", "--deadline", "30"], { env, encoding: "utf8", timeout: 60_000 });
  assert.equal(red.status, 1, red.stderr);
  assert.match(red.stdout, /failure\s+CI \/ build/);
});

test("a cancelled duplicate of a check that also passed isn't a failure; a real failure is", (t) => {
  const { setPrs, run } = fixture(t);
  setPrs(
    pr(7, { state: "FAILURE", checks: [["linked-issue", "COMPLETED", "CANCELLED"], ["linked-issue", "COMPLETED", "SUCCESS"], ["build", "COMPLETED", "SUCCESS"]], threads: [false, true] }),
    pr(8, { state: "FAILURE", checks: [["linked-issue", "COMPLETED", "SUCCESS"], ["clippy", "COMPLETED", "FAILURE"]] }),
  );
  const green = run(["7"]);
  assert.match(green.stdout, /, green, /);
  assert.match(green.stdout, /unresolved threads: 1/);
  assert.match(run(["8"]).stdout, /, red, /);
});

test("each check counts by its latest result per workflow: a later failure isn't hidden by an earlier pass", (t) => {
  const { setPrs, run } = fixture(t);
  setPrs(
    pr(7, { state: "FAILURE", checks: [["build", "COMPLETED", "SUCCESS", "2026-11-30T20:00:00Z"], ["build", "COMPLETED", "FAILURE", "2026-11-30T20:05:00Z"]] }),
    pr(8, { state: "SUCCESS", checks: [["build", "COMPLETED", "FAILURE", "2026-11-30T20:00:00Z"], ["build", "COMPLETED", "SUCCESS", "2026-11-30T20:05:00Z"]] }),
    pr(9, { state: "FAILURE", checks: [["gate", "COMPLETED", "SUCCESS", "2026-11-30T20:05:00Z", "GPUI"], ["gate", "COMPLETED", "FAILURE", "2026-11-30T20:00:00Z", "iOS"]] }),
    pr(10, { state: "FAILURE", checks: [["build", "COMPLETED", "CANCELLED"]] }),
    ...[["CANCELLED", "SUCCESS"], ["CANCELLED"], [null, "SUCCESS"], ["SUCCESS", "FAILURE"]].map(([job, verdict], index) =>
      pr(11 + index, { state: "FAILURE", checks: [["judge", job ? "COMPLETED" : "IN_PROGRESS", job, "2026-11-30T20:00:00Z", "Land"], ...(verdict ? [["Land gate", "COMPLETED", verdict]] : []), ["build", "COMPLETED", "SUCCESS"]] })),
  );
  assert.match(run(["7"]).stdout, /, red, /, "a failure after a pass");
  assert.match(run(["8"]).stdout, /, green, /, "a pass after a failure");
  assert.match(run(["9"]).stdout, /, red, /, "same job name in two workflows stays apart");
  assert.match(run(["10"]).stdout, /, red, /, "a lone cancelled check");
  assert.match(run(["11"]).stdout, /, green, /, "a replaced Land job beside a green gate");
  assert.match(run(["12"]).stdout, /, pending, /, "a replaced Land job before the gate wrote anything");
  assert.match(run(["13"]).stdout, /, green, /, "a Land job still serving other PRs");
  assert.match(run(["14"]).stdout, /, red, /, "a gate that failed");
});

test("a PR with more checks or threads than one page is never green from the partial list", (t) => {
  const { setPrs, run } = fixture(t);
  setPrs(pr(7, { state: "PENDING", checks: [["build", "COMPLETED", "SUCCESS"]], more: true, threads: [true], moreThreads: true }));
  const shown = run(["7"]).stdout;
  assert.match(shown, /, pending, /);
  assert.match(shown, /unresolved threads: 0\+/);
});

test("clones of different repositories keep separate caches", (t) => {
  const { setPrs, setPrsIn, env, run } = fixture(t);
  setPrs(pr(7, { title: "ours" }));
  setPrsIn(env.FAKE_GRAPHQL_OTHER, [pr(7, { title: "theirs" })]);
  assert.match(run(["7"]).stdout, /^#7 ours/);
  assert.match(run(["7"], { AC_CI_REPO: "other/repo" }).stdout, /^#7 theirs/);
  assert.match(run(["7"]).stdout, /^#7 ours/);
});

test("a cache left behind by a poller that died is refreshed, never read as current", (t) => {
  const { env, setPrs, run } = fixture(t);
  const stale = cacheOf(env);
  mkdirSync(stale, { recursive: true });
  const old = Date.now() / 1000 - 3600;
  writeJson(join(stale, "status.json"), { repo: "example/repo", fetched_at: old, errors: [], runs: {}, prs: { 7: { number: 7, head: "x", rollup: "SUCCESS", counts: {}, checks: [], detailed_at: old, fetched_at: old } } });
  setPrs(pr(7, { state: "FAILURE", checks: [["build", "COMPLETED", "FAILURE"]] }));
  const result = run(["--wait", "7", "--until", "green", "--deadline", "30"]);
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stdout, /, red, /);
});

test("a poller still running from other code never answers this copy's readers", async (t) => {
  const { env, setPrs, run } = fixture(t);
  const now = Date.now() / 1000;
  const fresh = { repo: "example/repo", fetched_at: now, errors: [], runs: {}, prs: { 7: { number: 7, head: pr(7).headRefOid, rollup: "SUCCESS", counts: { success: 1 }, checks: [], detailed_at: now, fetched_at: now } } };
  const others = [join(env.AC_CI_CACHE, "example--repo"), join(env.AC_CI_CACHE, "example--repo@000000000000")];
  const holders = others.map((other) => {
    mkdirSync(other, { recursive: true });
    writeJson(join(other, "status.json"), fresh);
    const lock = join(other, "poller.lock");
    writeFileSync(lock, "");
    return spawn("python3", ["-c", "import fcntl, sys, time; f = open(sys.argv[1]); fcntl.flock(f, fcntl.LOCK_EX); print('held', flush=True); time.sleep(60)", lock], { stdio: ["ignore", "pipe", "ignore"] });
  });
  t.after(() => holders.forEach((holder) => holder.kill()));
  await Promise.all(holders.map((holder) => new Promise((resolve) => holder.stdout.once("data", resolve))));
  setPrs(pr(7, { state: "FAILURE", checks: [["build", "COMPLETED", "FAILURE"]] }));
  const result = run(["--wait", "7", "--until", "green", "--deadline", "30"]);
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stdout, /, red, /);
});

test("check details that are no longer current don't override a fresh summary", (t) => {
  const { env, setPrs, run } = fixture(t);
  const cache = cacheOf(env);
  mkdirSync(cache, { recursive: true });
  const now = Date.now() / 1000;
  setPrs(pr(5, { state: "FAILURE", checks: [["build", "COMPLETED", "FAILURE"]] }));
  writeJson(join(cache, "status.json"), { repo: "example/repo", fetched_at: now, errors: [], runs: {}, prs: { 5: { number: 5, head: pr(5).headRefOid, rollup: "FAILURE", counts: { failure: 1 }, checks: [{ workflow: "CI", name: "build", state: "SUCCESS", at: "" }], detailed_at: now - 3600, fetched_at: now } } });
  const listed = run([], { AC_CI_POLL: "600" });
  assert.match(listed.stdout, /#5\s+red/);
});

test("a STALE check is never green", (t) => {
  const { setPrs, run } = fixture(t);
  setPrs(pr(7, { state: "SUCCESS", checks: [["build", "COMPLETED", "SUCCESS"], ["lint", "COMPLETED", "STALE"]] }));
  assert.match(run(["7"]).stdout, /, red, /);
});

test("a watched old run survives the 400-run cap, and one failed lookup doesn't stop another reader", async (t) => {
  const { env, dir, setRuns } = fixture(t);
  setRuns(...Array.from({ length: 401 }, (_, i) => ({ id: 10_000 + i, path: ".github/workflows/gpui.yml", status: "completed", conclusion: "success" })));
  writeJson(join(dir, "run-5.json"), { id: 5, path: ".github/workflows/agent-check.yml", status: "completed", conclusion: "success", display_title: "old" });
  const ask = (id) =>
    new Promise((resolve) => {
      const child = spawn(ciStatus, ["--run", String(id), "--wait", "--deadline", "40"], { env: { ...env, AC_CI_POLL: "0.05", AC_CI_OLD_RUNS_PER_POLL: "1" }, stdio: "ignore" });
      child.on("exit", resolve);
    });
  const [missing, kept] = await Promise.all([ask(4), ask(5)]);
  assert.equal(kept, 0, "the run that exists is answered although run 4's lookup keeps failing and sorts first");
  assert.equal(missing, 2, "the run whose lookup failed gets no answer");
});

for (const counted of [false, true]) test(`a wait whose run a running poller never refreshes falls back with 2 instead of hanging to its deadline${counted ? " (a poller that counts its polls, from a cold cache)" : ""}`, async (t) => {
  const { env } = fixture(t);
  const cache = cacheOf(env);
  mkdirSync(cache, { recursive: true });
  const stuckPoller = spawn(
    "python3",
    [
      "-c",
      `import fcntl, json, os, sys, time
cache = sys.argv[1]
lock = open(os.path.join(cache, "poller.lock"), "a")
fcntl.flock(lock, fcntl.LOCK_EX)
deadline = time.time() + 40
count = 0
while time.time() < deadline:
    count += 1
    if sys.argv[2] == "counted" and count <= 4:
        time.sleep(0.05)
        continue
    status = {"repo": "example/repo", "fetched_at": time.time(), "errors": [], "failed": [], "prs": {}, "runs": {}}
    if sys.argv[2] == "counted":
        status["poll"] = count - 4
    open(os.path.join(cache, "status.json.tmp"), "w").write(json.dumps(status))
    os.replace(os.path.join(cache, "status.json.tmp"), os.path.join(cache, "status.json"))
    time.sleep(0.05)`,
      cache,
      counted ? "counted" : "plain",
    ],
    { stdio: "ignore" },
  );
  t.after(() => stuckPoller.kill("SIGKILL"));
  await until(() => existsSync(join(cache, counted ? "poller.lock" : "status.json")), 10_000, "the stuck poller to start");
  const started = Date.now();
  const result = spawnSync(ciStatus, ["--run", "777", "--wait", "--deadline", "120"], { env: { ...env, AC_CI_POLL: "0.05" }, encoding: "utf8", timeout: 60_000 });
  assert.equal(result.status, 2, result.stderr);
  assert.match(result.stderr, /never refreshed run 777; ask GitHub instead/);
  assert.ok(Date.now() - started < 30_000, `took ${Date.now() - started} ms`);
});
