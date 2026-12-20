import assert from "node:assert/strict";
import { test } from "node:test";
import { CAMERA_HEIGHT, winterFraming } from "./meadow/layout.ts";
import { invert, lookFrom, multiply, perspective, transformPoint, type Vec3 } from "./meadow/matrix.ts";
import { MOB_FLOATS, MOB_PART_LIMIT, Mobs } from "./meadow/mobs.ts";
import { Powder, powderLimit, type SnowView } from "./meadow/powder.ts";
import { Snowfall } from "./meadow/snow.ts";

function winter(width: number, height: number) {
  const aspect = width / height;
  const framing = winterFraming(aspect);
  const eye: Vec3 = [0, CAMERA_HEIGHT, 0];
  const view = multiply(perspective(framing.verticalFov, aspect, 0.2, 40000), lookFrom(eye, framing.yaw, framing.pitch));
  const camera: SnowView = {
    width, height, scale: 1, view, inverse: invert(view), eye, lake: null, bay: null,
    project(x, y, z) {
      const [px, py] = transformPoint(view, x, y, z);
      return { x: (1 + px) * width / 2, y: (1 - py) * height / 2 };
    },
  };
  return { camera, framing, focal: height / (2 * Math.tan(framing.verticalFov / 2)) };
}

test("world snow keeps perspective, fills and breaks the ledge within a bounded particle budget", () => {
  for (const [width, height] of [[390, 844], [914, 802], [2880, 1800]]) {
    const { camera, framing } = winter(width, height);
    let seed = 60;
    const snow = new Snowfall(() => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 2 ** 32));
    snow.ledge(30, height / 3, Math.min(width - 60, 416), 60);
    assert.equal(snow.step(0, framing, camera), 0);
    snow.intensity = 10;
    let crossing = false;
    let inFlight = false;
    for (let frame = 0; frame < 30 * 40; frame++) {
      const count = snow.step(1 / 30, framing, camera);
      assert.ok(count > 0 && count * 9 <= snow.data.length);
      if (!frame) {
        let near = 0;
        let far = 0;
        for (let i = 0; i < count * 9; i += 9) {
          if (snow.data[i + 2] < 2) near = Math.max(near, snow.data[i + 3]);
          if (snow.data[i + 2] > 16) far = Math.max(far, snow.data[i + 3]);
        }
        assert.ok(near > far && far > 0);
      }
      crossing ||= !!snow.powder.spill;
      inFlight ||= snow.data[count * 9 - 1] === 4;
      if (crossing && inFlight) break;
    }
    assert.ok(crossing && inFlight);
    assert.ok(snow.data.every(Number.isFinite));
  }
});

test("a falling clump settles on the upper surface, rides the head, then shakes free and dissipates", () => {
  const { camera, focal } = winter(914, 802);
  for (const fps of [15, 24, 60, 120]) {
    const powder = new Powder(() => 0.5);
    const mobs = new Mobs(false, true);
    const data = new Float32Array(powderLimit * 9);
    const dt = 1 / fps;
    const step = () => {
      powder.begin(mobs, dt);
      mobs.data.set([0, 2.4, 0, 0.02, 0, 6, 0, 0, 0, 0, 0, 0, 4, 2, 4, 0]);
      powder.surface("adult", 0);
      const count = powder.coat(mobs, 1, 0);
      const powderCount = powder.step(dt, data, 0, focal, camera, 249, 200, 416, 60);
      return { count, powderCount };
    };
    step();
    assert.equal(powder.catch(0, 4, 1, -1, 0.02, true), false);
    assert.equal(powder.catch(0, 2.4, -1, 1, 0.02, true), false);
    powder.drop(457, 190, 1, focal, camera);
    let coated = 0;
    let shake = 0;
    let ejected = 0;
    for (let i = 0; i < fps * 4; i++) {
      const { count, powderCount } = step();
      if (count > 1) {
        assert.equal(mobs.data[MOB_FLOATS + 1], mobs.data[1]);
        assert.ok(mobs.data[MOB_FLOATS + 9] > mobs.data[9]);
        coated++;
      }
      shake = Math.max(shake, Math.abs(mobs.adultParts.shake));
      ejected = Math.max(ejected, powderCount / 9);
    }
    assert.ok(coated / fps >= 0.5 && coated / fps < 0.8);
    assert.ok(shake > 0.75 && ejected >= 8);
    assert.deepEqual(step(), { count: 1, powderCount: 0 });
    assert.equal(mobs.adultParts.shake, 0);
    assert.equal(mobs.chickParts.shake, 0);
  }
});

test("tilting a loaded floe releases powder once and never overwrites the model buffer", () => {
  const { camera, focal } = winter(390, 844);
  const powder = new Powder(() => 0.5);
  const mobs = new Mobs(false, true);
  const data = new Float32Array(powderLimit * 9);
  mobs.data.set([0, 3, 0, 0.02, 0, 6, 0, 0, 0, 0, 0, 0, 4, 2, 4, 0]);
  powder.begin(mobs, 0.05);
  powder.surface("floe", 0);
  powder.coat(mobs, 1, 10);
  assert.ok(powder.catch(0, 3, 1, -1, 0.04, true));
  assert.equal(powder.coat(mobs, MOB_PART_LIMIT, 10), MOB_PART_LIMIT);
  for (let i = 0; i < 3; i++) {
    powder.begin(mobs, 0.02);
    powder.surface("floe", 0, true);
    assert.equal(powder.coat(mobs, 1, 10), 1);
    assert.equal(powder.step(0.02, data, 0, focal, camera, 0, 0, 0, 0), 90);
  }
});
