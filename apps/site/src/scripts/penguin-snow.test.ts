import assert from "node:assert/strict";
import { test } from "node:test";
import { placeLake } from "./meadow/lake.ts";
import { winterFraming } from "./meadow/layout.ts";
import { MOB_FLOATS, Mobs } from "./meadow/mobs.ts";

function family(reduced = false) {
  const group = new Mobs(reduced, true);
  const aspect = 914 / 802;
  group.layout(winterFraming(aspect, 0, 0.69), aspect, 914, 802);
  group.setLake(placeLake(group, 914, 802, false));
  for (let i = 0; i < 40; i++) {
    group.setDaylight(0.08, 0, i * 0.05);
    group.step(0.05, 0);
  }
  return group;
}

function pose(group: Mobs, adult: number, chick: number, walker?: number) {
  group.setSnowShake(adult, chick, walker);
  return group.data.slice(0, group.fill([0, 1, 0], 1) * MOB_FLOATS);
}

test("each penguin shakes snow from its crown and lifts both wings without sliding its feet or moving the other birds", () => {
  const group = family();
  group.setWalker(1, -2, 0, 0.35, 1);
  const rest = pose(group, 0, 0);
  assert.equal(rest.length, 54 * MOB_FLOATS);
  for (const bird of [group.adultParts, group.chickParts, group.walkerParts]) {
    const { start, crown, end } = bird;
    const shake = (amount: number) => {
      if (bird === group.walkerParts) return pose(group, 0, 0, amount);
      return bird === group.adultParts ? pose(group, amount, 0) : pose(group, 0, amount);
    };
    assert.equal(crown, start + 5);
    assert.equal(end - start, 18);
    const right = shake(1);
    assert.ok(group.familyMoving);
    const left = shake(-1);
    const head = crown * MOB_FLOATS;
    assert.ok(right[head + 7] > rest[head + 7] && left[head + 7] < rest[head + 7]);
    assert.ok(right[head + 15] < 0 && left[head + 15] > 0);
    for (const frame of [left, right]) {
      assert.deepEqual(frame.subarray(0, start * MOB_FLOATS), rest.subarray(0, start * MOB_FLOATS));
      assert.deepEqual(frame.subarray(end * MOB_FLOATS), rest.subarray(end * MOB_FLOATS));
      for (const foot of [start + 8, start + 13]) {
        const offset = foot * MOB_FLOATS;
        const wing = offset + MOB_FLOATS;
        assert.deepEqual(frame.subarray(offset, wing), rest.subarray(offset, wing));
        assert.ok(frame[wing + 5] > rest[wing + 5]);
        assert.ok(Math.abs(frame[wing + 15]) > Math.abs(rest[wing + 15]));
      }
    }
    assert.deepEqual(shake(2), right);
    assert.deepEqual(shake(0), rest);
  }
});

test("a fish follows the shaking beak and shifts the chick's crown index only while carried", () => {
  const group = family();
  group.setDaylight(0.34, 0, 2);
  pose(group, 1, 0);
  assert.equal(group.adultParts.end, 22);
  assert.equal(group.chickParts.crown, 27);
  for (let p = 18; p < 22; p++) {
    for (const axis of [7, 11, 15]) {
      assert.equal(group.data[p * MOB_FLOATS + axis], group.data[group.adultParts.crown * MOB_FLOATS + axis]);
    }
  }
  group.setDaylight(0.5, 0, 3);
  pose(group, 0, 0);
  assert.equal(group.adultParts.end, 18);
  assert.equal(group.chickParts.crown, 23);
});

test("snow cannot move a reduced-motion family or register the lone walker as a parent", () => {
  const group = family(true);
  const rest = pose(group, 0, 0);
  assert.deepEqual(pose(group, 1, -1), rest);
  assert.equal(group.familyMoving, false);
  const lone = new Mobs(false, true);
  lone.setWalker(1, -2, 0, 0.35, 1);
  assert.equal(pose(lone, 0, 0).length, 18 * MOB_FLOATS);
  assert.equal(lone.walkerParts.crown, 5);
  lone.setWalker(1, -2, 0, 0.35, 0);
  assert.equal(pose(lone, 0, 0).length, 0);
  for (const bird of [lone.adultParts, lone.chickParts, lone.walkerParts]) {
    assert.deepEqual([bird.start, bird.crown, bird.end], [-1, -1, -1]);
  }
});
