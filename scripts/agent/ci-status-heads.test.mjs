import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { ciStatus, cacheOf, writeJson, pr, fixture, until } from "./ci-status-fixtures.mjs";

test("a wait on the PR checked out here waits for this checkout's HEAD, never the previous head's result", async (t) => {
  const { env, dir, setPrs, run } = fixture(t);
  const checkout = join(dir, "checkout");
  mkdirSync(checkout);
  const git = (...args) => spawnSync("git", ["-C", checkout, "-c", "user.name=t", "-c", "user.email=t@t", ...args], { encoding: "utf8" }).stdout.trim();
  git("init", "-q", "-b", "branch-7");
  git("commit", "-q", "--allow-empty", "-m", "pushed");
  const pushed = git("rev-parse", "HEAD");
  setPrs(pr(7, { state: "SUCCESS", checks: [["build", "COMPLETED", "SUCCESS"]] }));
  const cached = run(["7"], {}, checkout);
  assert.equal(cached.status, 0, cached.stderr);
  const early = run(["--wait", "7", "--until", "green", "--deadline", "0.5"], {}, checkout);
  assert.equal(early.status, 124, "the old head's green result is not an answer");
  assert.match(early.stderr, /not the head waited for/);
  const waiter = spawn(ciStatus, ["--wait", "7", "--until", "green", "--deadline", "30"], { env, cwd: checkout, stdio: ["ignore", "pipe", "pipe"] });
  let out = "";
  waiter.stdout.on("data", (chunk) => (out += chunk));
  const exited = new Promise((resolve) => waiter.on("exit", resolve));
  setPrs(pr(7, { state: "PENDING", head: pushed, checks: [["build", "IN_PROGRESS", null]] }));
  await until(() => readFileSync(join(cacheOf(env), "status.json"), "utf8").includes(pushed), 15_000, "the poller to see the pushed head");
  setPrs(pr(7, { state: "SUCCESS", head: pushed, checks: [["build", "COMPLETED", "SUCCESS"]] }));
  assert.equal(await exited, 0);
  assert.match(out, new RegExp(`head ${pushed.slice(0, 12)}`));
});

test("a fork PR with the same branch name, or a checkout tracking a local branch, picks the right head", (t) => {
  const { dir, setPrs, run } = fixture(t);
  const checkout = join(dir, "checkout");
  mkdirSync(checkout);
  const git = (...args) => spawnSync("git", ["-C", checkout, "-c", "user.name=t", "-c", "user.email=t@t", ...args], { encoding: "utf8" }).stdout.trim();
  git("init", "-q", "-b", "main");
  git("commit", "-q", "--allow-empty", "-m", "local");
  setPrs(pr(7, { state: "SUCCESS", fork: true, branch: "main", checks: [["build", "COMPLETED", "SUCCESS"]] }));
  const fork = run(["--wait", "7", "--until", "green", "--deadline", "20"], {}, checkout);
  assert.equal(fork.status, 0, `a fork's main isn't this checkout's main: ${fork.stderr}`);
  git("branch", "feature/topic");
  git("switch", "-q", "-c", "work");
  git("config", "branch.work.remote", ".");
  git("config", "branch.work.merge", "refs/heads/feature/topic");
  setPrs(pr(8, { state: "SUCCESS", branch: "feature/topic", checks: [["build", "COMPLETED", "SUCCESS"]] }));
  const cached = run(["8"], {}, checkout);
  assert.equal(cached.status, 0, cached.stderr);
  const tracked = run(["--wait", "8", "--until", "green", "--deadline", "0.5"], {}, checkout);
  assert.equal(tracked.status, 124, "a checkout tracking the PR's branch waits for its own HEAD");
  assert.match(tracked.stderr, /not the head waited for/);
});

test("an older poller's records: first sight counts from the reader's first look, and a missing fork flag isn't 'not a fork'", async (t) => {
  const { env, dir, run } = fixture(t);
  const cache = cacheOf(env);
  mkdirSync(cache, { recursive: true });
  const checkout = join(dir, "checkout");
  mkdirSync(checkout);
  const git = (...args) => spawnSync("git", ["-C", checkout, "-c", "user.name=t", "-c", "user.email=t@t", ...args], { encoding: "utf8" }).stdout.trim();
  git("init", "-q", "-b", "branch-7");
  git("commit", "-q", "--allow-empty", "-m", "local");
  const holder = spawn(
    "python3",
    [
      "-c",
      `import fcntl, json, os, sys, time
cache = sys.argv[1]
lock = open(os.path.join(cache, "poller.lock"), "a")
fcntl.flock(lock, fcntl.LOCK_EX)
started = time.time()
while time.time() < started + 40:
    now = time.time()
    state = "SUCCESS" if now - started > 0.3 else "PENDING"
    entry = {"number": 7, "branch": "branch-7", "head": "7" * 40, "rollup": state, "counts": {state.lower(): 1}, "checks": [{"workflow": "CI", "name": "build", "state": state, "at": ""}], "detailed_at": now, "fetched_at": now}
    status = {"repo": "example/repo", "fetched_at": now, "errors": [], "failed": [], "poll": int((now - started) / 0.05) + 1, "runs": {}, "prs": {"7": entry}}
    open(os.path.join(cache, "s.tmp"), "w").write(json.dumps(status))
    os.replace(os.path.join(cache, "s.tmp"), os.path.join(cache, "status.json"))
    time.sleep(0.05)`,
      cache,
    ],
    { stdio: "ignore" },
  );
  t.after(() => holder.kill("SIGKILL"));
  await until(() => existsSync(join(cache, "status.json")), 10_000, "the older poller to write");
  const result = run(["--wait", "7", "--until", "green", "--deadline", "25"], { AC_CI_SETTLE: "0.5", AC_CI_POLL: "0.05" }, checkout);
  assert.equal(result.status, 0, `the head first read while pending settles from that read, and a record without the fork flag takes the fetched-after-start path: ${result.stderr}`);
});

test("a wait on a PR not checked out here trusts only checks fetched after it started", (t) => {
  const { env, setPrs, run } = fixture(t);
  const cache = cacheOf(env);
  mkdirSync(cache, { recursive: true });
  const now = Date.now() / 1000;
  writeJson(join(cache, "status.json"), { repo: "example/repo", fetched_at: now, errors: [], failed: [], poll: 1, runs: {}, prs: { 7: { number: 7, branch: "branch-7", head: pr(7).headRefOid, rollup: "SUCCESS", counts: { success: 1 }, checks: [{ workflow: "CI", name: "build", state: "SUCCESS", at: "" }], detailed_at: now - 1, fetched_at: now } } });
  setPrs(pr(7, { state: "FAILURE", checks: [["build", "COMPLETED", "FAILURE"]] }));
  const result = run(["--wait", "7", "--until", "green", "--deadline", "30"]);
  assert.equal(result.status, 1, result.stderr);
  assert.match(result.stdout, /, red, /);
});

test("a new head isn't green until its checks have had time to register", async (t) => {
  const { setPrs, run } = fixture(t);
  setPrs(pr(7, { state: "SUCCESS", checks: [["which checks run", "COMPLETED", "SKIPPED"]] }));
  const early = run(["--wait", "7", "--until", "green", "--deadline", "0.5"], { AC_CI_SETTLE: "60" });
  assert.equal(early.status, 124, "a head seen for seconds, with one skipped check, isn't green yet");
  const settled = run(["--wait", "7", "--until", "green", "--deadline", "20"], { AC_CI_SETTLE: "0.4" });
  assert.equal(settled.status, 0, settled.stderr);
});

test("checks fetched before the settle period ends, or from a poller that doesn't record first sight, aren't green yet", async (t) => {
  const { env, run } = fixture(t);
  const cache = cacheOf(env);
  mkdirSync(cache, { recursive: true });
  const now = Date.now() / 1000;
  const entry = (extra) => ({ number: 7, branch: "branch-7", head: pr(7).headRefOid, rollup: "SUCCESS", counts: { success: 1 }, checks: [{ workflow: "CI", name: "build", state: "SUCCESS", at: "" }], ...extra });
  const holder = spawn("python3", ["-c", "import fcntl, sys, time; f = open(sys.argv[1], 'a'); fcntl.flock(f, fcntl.LOCK_EX); print('held', flush=True); time.sleep(30)", join(cache, "poller.lock")], { stdio: ["ignore", "pipe", "ignore"] });
  t.after(() => holder.kill("SIGKILL"));
  await new Promise((resolve) => holder.stdout.once("data", resolve));
  for (const [label, prs] of [
    ["fetched 60 s after first sight", { 7: entry({ head_seen_at: now - 200, detailed_at: now - 140, fetched_at: now - 1 }) }],
    ["no first-sight record", { 7: entry({ detailed_at: now - 1, fetched_at: now - 1 }) }],
  ]) {
    writeJson(join(cache, "status.json"), { repo: "example/repo", fetched_at: now, errors: [], failed: [], poll: 1, runs: {}, prs });
    const result = run(["7"], { AC_CI_SETTLE: "120", AC_CI_POLL: "600" });
    assert.match(result.stdout, /, pending, /, label);
  }
});
