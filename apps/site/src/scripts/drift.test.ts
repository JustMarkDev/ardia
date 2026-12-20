import assert from "node:assert/strict";
import { test } from "node:test";
import { SnowDrift, driftBase, driftWidth } from "./meadow/drift.ts";

test("the bare tray collects only flakes crossing the top, where they land", () => {
  const drift = new SnowDrift();
  assert.equal(drift.height(42), 0);
  assert.equal(drift.land(0.5, -8, -4, 2), false);
  assert.equal(drift.land(0.5, -1, 3, 2), false);
  assert.equal(drift.land(0.5, 1, -5, 2), false);
  for (const x of [-1, 0, 1, 2]) assert.equal(drift.land(x, -7, 0, 2), false);
  assert.equal(drift.changed, false);
  assert.ok(drift.land(0.5, -3, -1, 2));
  assert.ok(drift.height(42) > drift.height(41));
  assert.ok(drift.height(41) > 0 && drift.height(38) === 0);
  assert.ok(drift.land(0.5, -4, -3, 2));
  assert.ok(drift.changed);
  assert.match(drift.path(), new RegExp(`L${driftWidth} ${driftBase}`));
  assert.equal(drift.changed, false);
});

test("sustained snowfall stays bounded and stops redrawing the full ridge", () => {
  const drift = new SnowDrift();
  function storm() {
    for (let i = 1; i < driftWidth; i++) drift.land(i / driftWidth, -20, 2, 3);
  }
  storm();
  const full = drift.path();
  storm();
  assert.equal(drift.changed, false);
  assert.equal(drift.path(), full);
  for (let i = 0; i <= 84; i++) assert.ok(drift.height(i) >= 0 && drift.height(i) < driftBase);
});

test("the loaded center slips first, sheds both shoulders and retains a local crust at every frame rate", () => {
  for (const fps of [24, 30, 60, 120]) {
    const drift = new SnowDrift();
    const drops: number[] = [];
    const shed = (fraction: number, height: number, amount: number) => {
      assert.ok(height > 0 && height < driftBase);
      assert.ok(Number.isInteger(amount) && amount >= 1 && amount <= 5);
      drops.push(Math.round(fraction * 84));
    };
    for (let cycle = 0; cycle < 3; cycle++) {
      for (let i = 38; i <= 46; i++) {
        for (let n = 0; n < 10; n++) drift.land(i / 84, -20, 1, 3);
      }
      drift.land(0.25, -20, 1, 1);
      const side = drift.height(21);
      const full = drift.height(42);
      const initial = drift.path();
      drift.step(0, shed);
      assert.equal(drift.path(), initial);
      drift.step(0.18, shed);
      assert.equal(drops.length, 1);
      assert.ok(drift.height(42) < full);
      assert.notEqual(drift.path(), initial);
      for (let frame = 0; frame < fps * 2; frame++) drift.step(1 / fps, shed);
      const [center] = drops;
      assert.deepEqual(drops, [center, center - 4, center + 4]);
      assert.ok(drift.height(center) > 0 && drift.height(center) < 2);
      assert.equal(drift.height(21), side);
      drops.length = 0;
      drift.path();
      drift.step(3, shed);
      assert.equal(drift.changed, false);
    }
  }
});

test("intermittent snow and heavy snow both eventually dislodge and reload the drift", () => {
  for (const rate of [2, 20]) {
    const drift = new SnowDrift();
    let seed = 60;
    let first = Infinity;
    let last = 0;
    for (let frame = 0; frame < 600 * 60 / rate; frame++) {
      if (frame % (60 / rate) === 0) {
        seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
        drift.land(seed / 2 ** 32, -20, 1, 2);
      }
      drift.step(1 / 60, () => {
        first = Math.min(first, frame / 60);
        last = frame / 60;
      });
    }
    assert.ok(first >= 120 / rate && first <= 240 / rate);
    assert.ok(last > first + 5);
    for (let i = 0; i <= 84; i++) assert.ok(drift.height(i) >= 0 && drift.height(i) < driftBase);
  }
});
