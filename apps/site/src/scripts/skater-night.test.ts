import assert from "node:assert/strict";
import { test } from "node:test";
import { drawIceberg } from "./meadow/iceberg.ts";
import { placeBay, placeLake } from "./meadow/lake.ts";
import { winterFraming } from "./meadow/layout.ts";
import { MOB_FLOATS, MOB_PART_LIMIT, Mobs } from "./meadow/mobs.ts";
import { PolarLandscape } from "./meadow/polar-landscape.ts";
import { drawSkater } from "./meadow/skater.ts";
import { Wanderer } from "./meadow/wanderer.ts";

test("antler ornaments fade in at night without changing the skater's pose", () => {
  const mobs = new Mobs(true, true);
  mobs.layout(winterFraming(1.5), 1.5, 1200, 800);
  const lake = placeLake(mobs, 1200, 800, false);
  assert.ok(lake);
  const day = drawSkater(mobs, 0, lake, 0);
  const original = mobs.data.slice(0, day * MOB_FLOATS);
  const lights = (night: number) => {
    const end = drawSkater(mobs, 0, lake, 0, 0, night);
    assert.deepEqual(mobs.data.slice(0, day * MOB_FLOATS), original);
    return mobs.data.slice(day * MOB_FLOATS, end * MOB_FLOATS);
  };
  const dusk = lights(0.55);
  const night = lights(1);
  assert.ok(night.length > 0 && dusk.length === night.length);
  assert.deepEqual(lights(1), night);
  assert.equal(lights(0).length, 0);
  assert.ok(night.some((v, i) => i % MOB_FLOATS === 20 && v > 1));
  for (let i = 0; i < night.length; i += MOB_FLOATS) {
    assert.ok(night[i + 19] > dusk[i + 19] && night[i + 19] <= 1);
    assert.ok(night[i + 20] > dusk[i + 20]);
  }
  assert.equal(drawSkater(mobs, MOB_PART_LIMIT - day, lake, 0, 0, 1), MOB_PART_LIMIT);
  const sway = new Set<number>();
  for (let frame = 0; frame < 108; frame++) {
    const end = drawSkater(mobs, 0, lake, frame / 10, 1, 1);
    const hinge = (end - 4) * MOB_FLOATS;
    const angle = mobs.data[hinge + 15] - mobs.data[day * MOB_FLOATS + 15];
    sway.add(angle);
    const scale = mobs.data[hinge + 12] / 0.9;
    const x = mobs.data[hinge + 8] / scale;
    const y = mobs.data[hinge + 9] / scale + 0.9;
    assert.ok(Math.abs(x * Math.cos(angle) - y * Math.sin(angle) - 8.1) < 0.00001);
    assert.ok(Math.abs(x * Math.sin(angle) + y * Math.cos(angle) - 12.7) < 0.00001);
  }
  assert.ok(Math.max(...sway) > 0.1 && Math.min(...sway) < -0.1);
});

test("the lit skater leaves room for the delivery, shore, spray and both Christmas surprises", () => {
  const decorations = 60;
  const snowCaps = 27;
  const iceSpray = 12;
  const fish = 4;
  for (const [width, height] of [[390, 844], [914, 802], [1920, 1080]]) {
    const mobs = new Mobs(true, true);
    const aspect = width / height;
    const frame = winterFraming(aspect);
    mobs.layout(frame, aspect, width, height);
    const lake = placeLake(mobs, width, height, true);
    const bay = placeBay(mobs, width, height);
    assert.ok(lake && bay);
    mobs.setLake(lake);
    mobs.setBay(bay);
    const landscape = new PolarLandscape(mobs, width, height, frame, true);
    mobs.step(0, 1);
    new Wanderer(mobs, width, height, 2, true).step(mobs, 0);
    const birds = mobs.fill([0, 1, 0], 1);
    for (let tick = 0; tick < 210; tick++) {
      const time = tick / 10;
      const skater = drawSkater(mobs, birds, lake, time, 1, 1);
      const marine = drawIceberg(mobs, skater, bay, time);
      const total = landscape.draw(mobs, marine, time, undefined, false, { place: () => 1 });
      assert.ok(skater > birds && marine > skater && total > marine && total + decorations + snowCaps + iceSpray + fish <= MOB_PART_LIMIT);
    }
  }
});
