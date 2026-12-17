import assert from "node:assert/strict";
import test from "node:test";
import { compareRounds, describeComparison, pairedBootstrap } from "./stats.mjs";

test("paired resampling preserves a constant improvement through shared load spikes for n=1..20", () => {
  for (let n = 1; n <= 20; n++) {
    const control = Array.from({ length: n }, (_, i) => (i + 1) * 100);
    const candidate = control.map((v) => v - 10);
    const c = pairedBootstrap(control, candidate);
    assert.deepEqual(c.ci95, [-10, -10]);
    assert.equal(c.verdict, n === 1 ? "NOISE" : "FASTER");
    assert.equal(c.outcome, n === 1 ? "NOISE" : "WIN");
    assert.equal(c.flags.includes("ranges overlap"), n > 1);
    assert.equal(c.percent, -1000 / ((n + 1) * 50));
    assert.match(describeComparison(c), /95% CI/);
  }
});

test("seeded intervals are repeatable and include zero for mixed changes", () => {
  const run = () => pairedBootstrap([10, 10, 10, 10, 10], [5, 13, 9, 15, 8]);
  const c = run();
  assert.deepEqual(c, run());
  assert.equal(c.delta, -1);
  assert.deepEqual(c.ci95, [-5, 5]);
  assert.equal(c.verdict, "NOISE");
  assert.equal(pairedBootstrap([1, 1], [2, 2]).verdict, "SLOWER");
  assert.equal(pairedBootstrap([1, 1], [2, 2], { lowerIsBetter: false }).outcome, "WIN");
  assert.equal(pairedBootstrap([0], [0]).percent, null);
  assert.equal(pairedBootstrap([], []), null);
  assert.throws(() => pairedBootstrap([0], []), /unpaired/);
});

test("align runs before filtering failures so a missing pair cannot win", () => {
  const { b } = compareRounds({ a: new Map([[1, 4], [2, 10], [3, 100]]), b: new Map([[3, 99], [1, 3]]) });
  assert.equal(b.delta, -1);
  assert.equal(b.n, 2);
  assert.equal(b.outcome, "NOISE");
  assert.ok(b.flags.includes("incomplete pairs"));
});
