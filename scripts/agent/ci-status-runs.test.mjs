import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { join } from "node:path";
import test from "node:test";
import { ciStatus, writeJson, fixture } from "./ci-status-fixtures.mjs";

test("readers queued behind other watched runs wait for their turn instead of giving up", async (t) => {
  const { env, dir } = fixture(t);
  const ids = Array.from({ length: 12 }, (_, i) => 301 + i);
  for (const id of ids) {
    writeJson(join(dir, `run-${id}.json`), { id, path: ".github/workflows/agent-check.yml", status: "completed", conclusion: "success", display_title: `old ${id}` });
  }
  const waits = ids.map(
    (id) =>
      new Promise((resolve) => {
        const child = spawn(ciStatus, ["--run", String(id), "--wait", "--deadline", "60"], { env: { ...env, AC_CI_POLL: "0.05", AC_CI_OLD_RUNS_PER_POLL: "1" }, stdio: "ignore" });
        child.on("exit", resolve);
      }),
  );
  assert.deepEqual(await Promise.all(waits), ids.map(() => 0), "every queued reader got its answer, none gave up with 2");
});

test("one --deadline covers the first read too", (t) => {
  const { run } = fixture(t);
  const started = Date.now();
  const late = run(["--wait", "7", "--until", "green", "--deadline", "0.5"], { FAKE_GH_SLOW: "3" });
  assert.equal(late.status, 124, late.stderr);
  assert.ok(Date.now() - started < 5000, `returned after ${Date.now() - started} ms`);
});

test("a run is read from the cache, and an older one is fetched once it's watched", (t) => {
  const { dir, run, calls } = fixture(t);
  const recent = run(["--run", "900"]);
  assert.equal(recent.status, 0, recent.stderr);
  assert.match(recent.stdout, /run 900 success \.github\/workflows\/agent-check\.yml/);
  writeJson(join(dir, "run-123.json"), { id: 123, name: "Agent check", path: ".github/workflows/agent-check.yml", status: "in_progress", conclusion: null, display_title: "old" });
  const older = run(["--run", "123"]);
  assert.equal(older.status, 0, older.stderr);
  assert.match(older.stdout, /run 123 in_progress/);
  writeJson(join(dir, "run-123.json"), { id: 123, path: ".github/workflows/agent-check.yml", status: "completed", conclusion: "failure", display_title: "old" });
  const done = run(["--run", "123", "--wait", "--deadline", "30"]);
  assert.equal(done.status, 1, "a run that didn't succeed ends the wait with 1");
  assert.match(done.stdout, /run 123 failure/);
  assert.ok(calls().some((line) => line.endsWith("actions/runs/123")));
});

test("a wait gives up with 124 at its deadline, and an unreachable GitHub answers 2", (t) => {
  const { run } = fixture(t);
  const late = run(["--wait", "7", "--until", "green", "--deadline", "0.5"]);
  assert.equal(late.status, 124, late.stderr);
  const down = fixture(t);
  const failed = down.run(["7"], { FAKE_GH_DOWN: "1", FAKE_GH_DOWN_MESSAGE: "dial tcp: connection refused" });
  assert.equal(failed.status, 2);
  assert.match(failed.stderr, /no fresh answer for #7 \(graphql: dial tcp: connection refused; runs: dial tcp: connection refused/);
});
