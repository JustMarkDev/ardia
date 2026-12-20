import assert from "node:assert/strict";
import { test } from "node:test";
import { LakeIce } from "./meadow/ice.ts";
import { MOB_FLOATS, MOB_PART_LIMIT, Mobs, meadowHeight } from "./meadow/mobs.ts";

test("single taps jump, rapid taps build cracks, pauses release stress", () => {
  for (let mask = 0; mask < 256; mask++) {
    const ice = new LakeIce();
    let burst = 0;
    for (let i = 0; i < 8; i++) {
      const quick = mask & (1 << i);
      ice.advance(quick ? 0.15 : 0.8);
      if (!quick) burst = 0;
      ice.tap(i, 1);
      burst++;
      assert.equal(ice.hits, burst);
      assert.equal(ice.stress, (burst - 1) * 0.25);
      assert.equal(ice.x, i - burst + 1);
      if (burst === 5) break;
    }
    if (burst < 5) {
      ice.advance(2);
      assert.equal(ice.stress, 0);
      assert.equal(ice.opening, 0);
      ice.tap(0, 0);
      ice.advance(0.34);
      assert.equal(ice.jump, 1);
    }
  }
});

test("an opening stops the skater, submerges it and refreezes without advancing a frozen clock", () => {
  const lake = { x: -0.7, z: 6, rx: 1.3, rz: 1.6, y: -0.03, unit: 0.005 };
  const mobs = new Mobs(false, true);
  for (const fps of [24, 30, 60, 120]) {
    const ice = new LakeIce();
    for (const start of [0, 1.2, 6, 9]) {
      ice.advance(start);
      for (let tap = 0; tap < 5; tap++) ice.tap(0, 0.2);
      let stopped = 0;
      for (let frame = 1; frame <= fps * 6; frame++) {
        ice.advance(1 / fps);
        const t = frame / fps;
        if (frame === fps) stopped = ice.skateTime;
        if (t >= 1 && t <= 3.8) {
          assert.equal(ice.opening, 1);
          assert.equal(ice.skateTime, stopped);
          ice.tap(1, 1);
          assert.equal(ice.x, 0);
        }
        mobs.contactCount = 0;
        const count = ice.draw(mobs, 0, lake, 1);
        assert.ok(count > 0 && count < MOB_PART_LIMIT);
        assert.ok(mobs.data.subarray(0, count * MOB_FLOATS).every(Number.isFinite));
        const [x, z, , lift] = mobs.data;
        const root = meadowHeight(x, z) - 0.02 + lift - lake.y;
        if (t === 1) assert.ok(root < -0.9 * lake.rx * 0.64);
        if (t > 5) assert.ok(Math.abs(root) < 1e-6);
        const time = ice.skateTime;
        ice.advance(0);
        assert.equal(ice.skateTime, time);
      }
      assert.equal(ice.stress, 0);
      assert.equal(ice.opening, 0);
      assert.ok(ice.skateTime > stopped);
    }
  }
});
