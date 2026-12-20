import assert from "node:assert/strict";
import test from "node:test";
import { nextCaptureMs, stats, summarize, withPagePressure } from "./cpu-pressure.mjs";

test("nearest ranks include the slowest frame and keep missing inputs distinct from zero", () => {
  assert.deepEqual(stats([]), { n: 0, p50: null, p95: null, p99: null, max: null });
  assert.deepEqual(stats(Array.from({ length: 100 }, (_, i) => 100 - i)), { n: 100, p50: 50, p95: 95, p99: 99, max: 100 });
});

test("only submitted draws inside the measurement range count as frames", () => {
  const frame = (ts, dur, tid = 1) => ({ name: "frame.main", tid, pid: 123, ts, dur });
  const pair = (ts, dur) => [frame(ts, dur), { ...frame(ts, dur - 1000), name: "frame.main.draw" }];
  const summary = summarize([
    ...pair(9999, 700000),
    ...pair(10000, 8100),
    frame(10000, 420000, 2),
    frame(19000, 360000),
    ...pair(20000, 17000),
    { ...frame(20000, 18250), name: "frame.main.input" },
    ...pair(40000, 50000),
  ], [{ start: 10, end: 40, dropped: 4 }]);
  assert.deepEqual(summary.submitMs, stats([8.1, 17]));
  assert.equal(summary.drawMs.n, 2);
  assert.equal(summary.overBudget, 1);
  assert.equal(summary.missed120HzSlots, 2);
  assert.equal(summary.reportedDrops, 4);
  assert.equal(summary.inputToSubmitMs.p50, 18.25);
  assert.equal(summary.scrollToPresentMs.n, 0);
});

test("coalesced requests can share a presentation and incomplete requests stay uncounted", () => {
  assert.deepEqual(nextCaptureMs([10, 13, 15, 19, 23], [8, 15, 20]), stats([5, 2, 0, 1]));
});

test("ordinary page trials launch no workers and a mismatched pressure host skips gestures", async () => {
  let attempts = 0;
  const gestures = async () => ++attempts;
  assert.deepEqual(await withPagePressure(undefined, gestures), { done: 1 });
  await assert.rejects(withPagePressure("", gestures), /hostname/);
  assert.equal(attempts, 1);
});
