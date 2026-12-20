import assert from "node:assert/strict";
import { test } from "node:test";
import { CAMERA_HEIGHT, winterFraming } from "./meadow/layout.ts";
import { lookFrom, multiply, perspective, transformPoint } from "./meadow/matrix.ts";
import { meadowHeight, MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, Mobs } from "./meadow/mobs.ts";
import { PolarLandscape } from "./meadow/polar-landscape.ts";

function setup(aspect: number) {
  const width = Math.round(800 * aspect);
  const framing = winterFraming(aspect, 0.42, 0.55);
  const mobs = new Mobs(true, true);
  mobs.layout(framing, aspect, width, 800);
  const landscape = new PolarLandscape(mobs, width, 800, framing);
  const view = multiply(perspective(framing.verticalFov, aspect, 0.2, 40000), lookFrom([0, CAMERA_HEIGHT, 0], framing.yaw, framing.pitch));
  return { mobs, landscape, view };
}

test("the skyline, rocks and flying petrels leave the valley and header clear", () => {
  for (const aspect of [0.45, 1, 1.5, 2.3]) {
    const { mobs, landscape, view } = setup(aspect);
    for (let frame = 0; frame < 120; frame++) {
      const end = landscape.draw(mobs, 0, frame * 0.25);
      assert.ok(end <= 94);
      let snowman = 0;
      let rocks = 0;
      let ice = 0;
      const birds = new Set<number>();
      for (let i = 0; i < end * MOB_FLOATS; i += MOB_FLOATS) {
        const x = mobs.data[i];
        const z = mobs.data[i + 1];
        const y = meadowHeight(x, z) - 0.02 + mobs.data[i + 3] + mobs.data[i + 5] * MOB_PX;
        const [u, v] = transformPoint(view, x, y, z);
        assert.ok(z > 0 && z < 55);
        if (v > 0) {
          assert.ok(u > 0 && u < 0.96 && v < 0.58);
          birds.add(x);
        } else if (Math.abs(u - (aspect < 0.9 ? 0.08 : 0.36)) < 0.01) {
          assert.ok(v > -0.42 && v < -0.07);
          snowman++;
        } else if (u < 0) {
          assert.ok(u < -0.65 && v < -0.8);
          rocks++;
        } else {
          assert.ok(u > 0.5 && v > -0.35);
          ice++;
        }
      }
      assert.equal(snowman, 13);
      assert.equal(birds.size, 3);
      assert.equal(rocks > 0, aspect >= 0.9);
      assert.ok(ice > 0);
    }
  }
});

test("still scenery is deterministic and respects the room left by the wildlife", () => {
  const { landscape, mobs } = setup(1.5);
  mobs.data.fill(-1);
  const end = landscape.draw(mobs, 7, 0);
  const first = mobs.data.slice();
  assert.ok(first.subarray(0, 7 * MOB_FLOATS).every((value) => value === -1));
  assert.equal(landscape.draw(mobs, 7, 1), end);
  assert.notDeepEqual(mobs.data, first);
  landscape.draw(mobs, 7, 0);
  assert.equal(landscape.draw(mobs, MOB_PART_LIMIT - 1, 0), MOB_PART_LIMIT - 1);
  assert.deepEqual(mobs.data, first);
});
