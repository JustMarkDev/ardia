import test from "node:test";
import assert from "node:assert/strict";
import { frameSummary } from "./session.mjs";

test("scroll stats count skipped callbacks and time only browser main tasks", () => {
  const task = { name: "ThreadControllerImpl::RunTask", pid: 11, tid: 4, ph: "X", dur: 9900 };
  const events = [{ name: "thread_name", pid: 11, tid: 4, args: { name: "CrBrowserMain" } }, task,
    { ...task, pid: 12, dur: 50000 }, { ...task, tid: 6, dur: 50000 }];
  const s = frameSummary({ events, ticks: [0, 50, 58.33], refreshMs: 1000 / 120 });
  assert.equal(s.mainP99Ms, 9.9);
  assert.equal(s.worstGapMs, 50);
  assert.equal(s.droppedFrames, 5);
  assert.equal(frameSummary({ events: [], ticks: [0, 16], refreshMs: 16 }).mainP99Ms, null);
  assert.throws(() => frameSummary({ events, ticks: [], refreshMs: 10 }));
});
