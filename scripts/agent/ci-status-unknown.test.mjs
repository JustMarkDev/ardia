import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { cacheOf, fixture, pr } from "./ci-status-fixtures.mjs";

const unknown = (number) => ({ type: "NOT_FOUND", path: ["repository", `w${number}`], message: `Could not resolve to a PullRequest with the number of ${number}.` });
const passing = pr(7, { state: "SUCCESS", checks: [["build", "COMPLETED", "SUCCESS"]] });

function watchedBySomeoneElse(env, number) {
  const watch = join(cacheOf(env), "watch");
  mkdirSync(watch, { recursive: true });
  const file = join(watch, `pr-${number}`);
  writeFileSync(file, "");
  return file;
}

test("a number GitHub doesn't know is dropped, and every other PR still gets its answer", (t) => {
  const { env, run, setPartialAnswer } = fixture(t);
  const wrong = watchedBySomeoneElse(env, 99999);
  setPartialAnswer([passing], [unknown(99999)]);
  const other = run(["--wait", "7", "--until", "green", "--deadline", "20"]);
  assert.equal(other.status, 0, other.stderr);
  assert.match(other.stdout, /#7 PR 7[\s\S]*green/);
  assert.ok(!existsSync(wrong), "the wrong number isn't asked for again");
});

test("whoever asks for an unknown number is told so, and pointed to --run", (t) => {
  const { run, setPartialAnswer } = fixture(t);
  setPartialAnswer([passing], [unknown(99999)]);
  for (const args of [["99999"], ["--wait", "99999", "--deadline", "20"]]) {
    const asked = run(args);
    assert.equal(asked.status, 2, `${args}: ${asked.stdout}`);
    assert.match(asked.stderr, /has no pull request #99999; for an Actions run use --run/);
  }
});

test("a partial answer with any other error is still a failed poll", (t) => {
  const { env, run, setPartialAnswer } = fixture(t);
  setPartialAnswer([passing], [unknown(99999), { type: "SERVICE_UNAVAILABLE", path: ["repository", "w7"], message: "Something went wrong" }]);
  const asked = run(["7"]);
  assert.equal(asked.status, 2, asked.stdout);
  const status = JSON.parse(readFileSync(join(cacheOf(env), "status.json"), "utf8"));
  assert.deepEqual(status.failed, ["graphql"]);
});

test("an Actions run number given as a PR is refused before anything is asked", (t) => {
  const { env, run, calls } = fixture(t);
  for (const args of [["51021767125"], ["--wait", "51021767125"]]) {
    const refused = run(args);
    assert.equal(refused.status, 2);
    assert.match(refused.stderr, /use --run 51021767125/);
  }
  assert.deepEqual(calls(), []);
  assert.ok(!existsSync(cacheOf(env)), "no poller was started");
});
