import assert from "node:assert/strict";
import { test } from "node:test";
import { MOB_CONTACTS, MOB_FLOATS, MOB_PART_LIMIT, Mobs, meadowHeight } from "./meadow/mobs.ts";
import { drawSkater, skatePosition, skateTrail } from "./meadow/skater.ts";

const lake = { x: -0.7, z: 6, rx: 1.3, rz: 1.6, y: -0.03, unit: 0.005 };

test("each phrase varies while the body, blade tracks and shadow follow the same smooth path", () => {
  const mobs = new Mobs(false, true);
  const trail = new Float32Array(24);
  let previous = 0;
  let airborne = 0;
  let turning = 0;
  const stops = new Set<number>();
  for (let frame = 0; frame < 60 * 12 * 8; frame++) {
    const t = frame / 60;
    const [u, v] = skatePosition(t, lake);
    skateTrail(t, lake, trail);
    assert.deepEqual([...trail.slice(0, 2)], [Math.fround(u), Math.fround(v)]);
    for (let i = 0; i < 6; i++) {
      const [a, b] = skatePosition(Math.max(0, t - 0.2 * (i + 1)), lake);
      const j = 4 * i;
      const gap = trail[j] === trail[j + 2] && trail[j + 1] === trail[j + 3];
      if (!gap) assert.ok(Math.hypot(trail[j + 2] - a, trail[j + 3] - b) < 1e-6);
    }
    assert.ok(Math.hypot(u, v) < 0.7);
    mobs.contactCount = 0;
    const end = drawSkater(mobs, 0, lake, t);
    assert.ok(end > 0 && end <= 65);
    const [x, z, yaw, lift] = mobs.data;
    assert.ok(Math.abs(x - lake.x - u * lake.rx) < 1e-6);
    assert.ok(Math.abs(z - lake.z - v * lake.rz) < 1e-6);
    assert.ok(Math.abs(meadowHeight(x, z) + lift - 0.02 - lake.y) < 1e-6);
    const [nextU, nextV] = skatePosition(t + 1 / 60, lake);
    const speed = Math.hypot(nextU - u, nextV - v) * 60;
    const delta = Math.atan2(Math.sin(yaw - previous), Math.cos(yaw - previous));
    if (frame) assert.ok(Math.abs(delta) < 0.21);
    previous = yaw;
    assert.ok(speed < 1);
    if (speed > 0.045) assert.ok(Math.sin(yaw) * (nextU - u) * lake.rx + Math.cos(yaw) * (nextV - v) * lake.rz > 0);
    if (speed === 0 && Math.abs(delta) > 0.08) {
      turning++;
      stops.add(Math.round(u * 100));
    }
    assert.deepEqual(mobs.contacts.slice(0, 2), mobs.data.slice(0, 2));
    assert.ok(mobs.data.subarray(0, end * MOB_FLOATS).every(Number.isFinite));
    let floor = Infinity;
    for (let i = 0; i < end; i++) {
      const offset = i * MOB_FLOATS;
      if (mobs.data[offset + 11] !== 0 || mobs.data[offset + 15] !== 0) continue;
      floor = Math.min(floor, mobs.data[offset + 5] + mobs.data[offset + 9] - mobs.data[offset + 13] / 2);
    }
    assert.ok(floor >= -1e-6);
    if (floor > 1e-6) {
      airborne++;
      assert.equal(trail[0], trail[2]);
      assert.equal(trail[1], trail[3]);
    }
  }
  assert.ok(stops.size >= 5);
  assert.ok(airborne > 240 && airborne < 360);
  assert.ok(turning > 180);
});

test("a tapped jump never doubles the height of the opening leap", () => {
  const mobs = new Mobs(false, true);
  const time = 4.5;
  drawSkater(mobs, 0, lake, time);
  const hip = mobs.data[5];
  drawSkater(mobs, 0, lake, time, 1);
  assert.ok(mobs.data[5] >= hip && mobs.data[5] - hip < 0.01);
});

test("frozen poses are deterministic and a full instance buffer never draws a partial animal", () => {
  const mobs = new Mobs(true, true);
  mobs.data.fill(-1);
  mobs.contactCount = MOB_CONTACTS;
  const end = drawSkater(mobs, 12, lake, 0);
  assert.equal(mobs.contactCount, MOB_CONTACTS);
  assert.ok(mobs.data.slice(0, 12 * MOB_FLOATS).every((n) => n === -1));
  const still = mobs.data.slice();
  assert.equal(drawSkater(mobs, 12, lake, 0), end);
  assert.equal(drawSkater(mobs, MOB_PART_LIMIT - 1, lake, 1), MOB_PART_LIMIT - 1);
  assert.deepEqual(mobs.data, still);
});

test("the opening sweeps left, takes off to the right and holds a counterclockwise spin", () => {
  const mobs = new Mobs(false, true);
  const x = (time: number) => skatePosition(time, lake)[0];
  assert.ok(x(2.5) < -0.4 && x(4.15) < 0 && x(4.85) > 0 && x(6.5) > 0.45);
  assert.ok(x(8) > x(9.5));
  let previous = 0;
  let rotation = 0;
  for (let frame = 600; frame <= 1200; frame++) {
    const t = frame / 60;
    assert.deepEqual(skatePosition(t, lake), [0, 0]);
    mobs.contactCount = 0;
    drawSkater(mobs, 0, lake, t);
    const yaw = mobs.data[2];
    if (frame > 600) {
      const delta = Math.atan2(Math.sin(yaw - previous), Math.cos(yaw - previous));
      assert.ok(delta <= 0 && delta > -0.21);
      rotation += delta;
    }
    previous = yaw;
  }
  assert.ok(rotation < -14 * Math.PI * 2);
  assert.deepEqual(skatePosition(24, lake), [0, 0]);
});

test("the body banks into each fast turn while skating across the lake", () => {
  const mobs = new Mobs(false, true);
  for (const skew of [-0.4, 0]) {
    const rink = { ...lake, skew };
    let turns = 0;
    let inward = 0;
    let previous = 0;
    for (let frame = 0; frame < 60 * 48; frame++) {
      const t = frame / 60;
      mobs.contactCount = 0;
      drawSkater(mobs, 0, rink, t);
      const [x, z, yaw] = mobs.data;
      const [u, v] = skatePosition(t + 1 / 60, rink);
      const speed = Math.hypot(rink.x + u * rink.rx + skew * v * rink.rz - x, rink.z + v * rink.rz - z) * 60;
      const delta = Math.atan2(Math.sin(yaw - previous), Math.cos(yaw - previous));
      if (frame && speed > 0.12 && Math.abs(delta) > 0.02) {
        turns++;
        if (mobs.data[15] * delta < 0) inward++;
      }
      previous = yaw;
    }
    assert.ok(turns > 200 && inward > 0.9 * turns);
  }
});
