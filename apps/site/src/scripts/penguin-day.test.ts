import assert from "node:assert/strict";
import { test } from "node:test";
import { lakeDistance, placeLake } from "./meadow/lake.ts";
import { winterFraming } from "./meadow/layout.ts";
import { MOB_FLOATS, Mobs } from "./meadow/mobs.ts";

function family(width: number, height: number, reduced = false) {
  const group = new Mobs(reduced, true);
  const aspect = width / height;
  group.layout(winterFraming(aspect, width < 700 ? 0.23 : 0, 0.69), aspect, width, height);
  const lake = placeLake(group, width, height, false);
  assert.ok(lake);
  group.setLake(lake);
  let time = 0;
  function step(p: number, night = 0, dt = 0.05) {
    time += dt;
    group.setDaylight(p, night, time);
    group.step(dt, night);
    return group.fill([0, 1, 0], 1);
  }
  return { group, lake, step };
}

test("the chick follows on dry land, shares a dusk meal and huddles with its mother at night", () => {
  for (const [width, height] of [[914, 802], [1440, 900], [390, 844], [744, 1024]]) {
    const { group, lake, step } = family(width, height);
    const { contacts, data } = group;
    const distance = () => Math.hypot(contacts[4] - contacts[0], contacts[5] - contacts[1]);
    const adultHead = 4 * MOB_FLOATS + 11;
    const chickHead = 22 * MOB_FLOATS + 11;
    const eye = 12 * MOB_FLOATS + 13;
    for (let i = 0; i < 40; i++) step(0.08);
    const initial = [contacts[0], contacts[1], contacts[4], contacts[5]];
    const openEye = data[eye];
    for (let i = 0; i < 180; i++) {
      step(0.12 + i * 0.00095);
      assert.ok(lakeDistance(lake, contacts[4], contacts[5]) > 1);
    }
    assert.ok(Math.hypot(contacts[0] - initial[0], contacts[1] - initial[1]) > 0.12);
    assert.ok(Math.hypot(contacts[4] - initial[2], contacts[5] - initial[3]) > 0.08);
    assert.ok(data[adultHead] > 1.35);
    for (let i = 0; i < 20; i++) step(0.32);
    assert.equal(step(0.34), 40);
    assert.ok(data[adultHead] < 0);
    for (let i = 0; i < 350; i++) step(0.36 + 0.0014 * i);
    assert.equal(step(0.86), 36);
    assert.ok(data[adultHead] > 0.49 && data[chickHead] < -0.5);
    const feedingGap = distance();
    for (let i = 0; i < 140; i++) step(1, 1);
    assert.ok(distance() < feedingGap * 0.76);
    assert.ok(data[eye] < openEye * 0.2);
    assert.ok(Math.abs(data[adultHead - 4]) > 1.5 && Math.abs(data[chickHead - 4]) > 1.5);
  }
});

test("sun position cannot animate a reduced-motion family", () => {
  const { step, group } = family(914, 802, true);
  const count = step(0.08);
  const pose = group.data.slice(0, count * MOB_FLOATS);
  for (const p of [0.29, 0.33, 0.86, 1]) {
    assert.equal(step(p, p === 1 ? 1 : 0), count);
    assert.equal(group.familyMoving, false);
    assert.deepEqual(group.data.slice(0, count * MOB_FLOATS), pose);
  }
});

test("moving shore targets never flip a penguin's turn between successive frames", () => {
  for (const [width, height] of [[914, 802], [1440, 900], [390, 844], [744, 1024]]) {
    for (const fps of [24, 30, 60, 120]) {
      const { group, lake, step } = family(width, height);
      for (let i = 0; i < 80; i++) step(0.08);
      const yaw = [group.data[2], group.data[18 * MOB_FLOATS + 2]];
      const turns = [0, 0];
      for (let i = 0; i < 50 * fps; i++) {
        if (i % fps === 0) group.setLake(lake);
        const p = Math.min(1, 0.08 + i / (52 * fps));
        const count = step(p, Math.max(0, (p - 0.92) / 0.08), 1 / fps);
        for (const bird of [0, 1]) {
          const next = group.data[(bird ? count - 18 : 0) * MOB_FLOATS + 2];
          const turn = (next - yaw[bird]) * fps;
          assert.ok(Math.abs(turn) <= 3.81);
          assert.ok(Math.abs(turn - turns[bird]) < 6);
          yaw[bird] = next;
          turns[bird] = turn;
        }
      }
    }
  }
});

test("active family poses request smooth frames and release them when settled", () => {
  const { group, step } = family(914, 802);
  for (let i = 0; i < 80; i++) step(0.08);
  assert.equal(group.familyMoving, false);
  step(0.2);
  assert.equal(group.familyMoving, true);
  for (let i = 0; i < 120; i++) step(0.2);
  assert.equal(group.familyMoving, false);
  step(0.28);
  assert.equal(group.familyMoving, true);
  group.setSnowProbe(() => true);
  for (let i = 0; i < 20; i++) step(0.43);
  assert.ok(group.data[11] > 1.4);
  assert.equal(group.familyMoving, true);
  for (let i = 0; i < 180; i++) step(0.86);
  assert.equal(group.familyMoving, true);
  for (let i = 0; i < 120; i++) step(1, 1);
  assert.equal(group.familyMoving, false);
});

test("the phone family stays within walking distance of home with the Christmas controls and downloads visible", () => {
  for (const [width, height] of [[360, 748], [390, 844], [430, 932]]) {
    const { group, step } = family(width, height);
    const bottom = height * 0.645;
    group.setKeepOut([
      { left: width * 0.96 - 112, right: width * 0.96, top: bottom - 92, bottom },
      { left: 16, right: width - 16, top: height - 160, bottom: height - 50 },
    ], null);
    const shore = placeLake(group, width, height, true);
    assert.ok(shore);
    group.setLake(shore);
    for (let i = 0; i < 180; i++) step(0.25);
    assert.equal(group.familyMoving, false);
    for (let i = 0; i < 200; i++) {
      if (i % 20 === 0) group.setLake(shore);
      step(1, 1);
    }
    const [mother, chick] = group.footprints();
    assert.ok(mother.x < width * 0.16 && Math.abs(mother.y - height * 0.752) < 3);
    assert.ok(Math.hypot(mother.x - chick.x, mother.y - chick.y) < width * 0.09);
    assert.ok(mother.y < height - 160);
  }
});
