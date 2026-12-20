import assert from "node:assert/strict";
import { test } from "node:test";
import { drawIceberg } from "./meadow/iceberg.ts";
import { lakeContact, lakeDistance, placeBay, placeLake } from "./meadow/lake.ts";
import { CAMERA_HEIGHT, winterFraming } from "./meadow/layout.ts";
import { invert, lookFrom, multiply, perspective, transformPoint, type Vec3 } from "./meadow/matrix.ts";
import { MOB_PART_LIMIT, Mobs } from "./meadow/mobs.ts";
import { Wanderer } from "./meadow/wanderer.ts";
import { PolarLandscape } from "./meadow/polar-landscape.ts";
import { drawSkater, skatePosition } from "./meadow/skater.ts";

test("winter wildlife fits the foreground with room for both Christmas controls", () => {
  for (const [width, height] of [[390, 844], [744, 1024], [1240, 820], [1920, 1080]]) {
    for (const holiday of [false, true]) {
      const mobs = new Mobs(true, true);
      const aspect = width / height;
      const framing = winterFraming(aspect);
      mobs.layout(framing, aspect, width, height);
      const bay = placeBay(mobs, width, height);
      assert.ok(bay && bay.skew);
      mobs.setBay(bay);
      const lake = placeLake(mobs, width, height, holiday);
      assert.ok(lake);
      assert.ok(lake.z - lake.rz > 1 && lake.z + lake.rz < 60);
      const eye: Vec3 = [0, CAMERA_HEIGHT, 0];
      assert.equal(lakeContact(lake, eye, [0, 1, 1]), null);
      assert.equal(lakeContact(lake, eye, [lake.x - 1.1 * lake.rx, lake.y, lake.z]), null);
      assert.deepEqual(lakeContact(lake, eye, [lake.x, lake.y, lake.z]), { x: 0, z: 0 });
      const dz = bay.rz / 2;
      const point = lakeContact(bay, eye, [bay.x + bay.skew * dz, bay.y, bay.z + dz]);
      assert.ok(point && Math.abs(point.x) < 1e-6 && Math.abs(point.z - 0.5) < 1e-6);
      assert.equal(lakeContact(bay, eye, [lake.x, lake.y, lake.z]), null);
      const landscape = new PolarLandscape(mobs, width, height, framing);
      mobs.setLake(lake);
      mobs.step(0, 0);
      const walker = new Wanderer(mobs, width, height, 0, holiday);
      for (let i = 0; i <= 360; i++) {
        const z = walker.start + (walker.end - walker.start) * i / 360;
        const x = walker.xAt(z);
        assert.ok(lakeDistance(lake, x, z) > 1.05);
      }
      walker.step(mobs, 2);
      const birds = mobs.fill([0, 1, 0], 1);
      const deer = drawSkater(mobs, birds, lake, 0);
      const marine = drawIceberg(mobs, deer, bay, 8.8);
      const total = landscape.draw(mobs, marine, 0);
      assert.ok(deer > birds && marine > deer && total > marine && total + 80 <= MOB_PART_LIMIT);
    }
  }
});

test("winter sun clears phone copy with the wider lens", () => {
  for (const aspect of [390 / 844, 744 / 1024]) {
    for (const clear of [0.21, 0.29, 0.31, 0.36, 0.4, 0.45]) {
      const frame = winterFraming(aspect, clear, 0.69);
      const top = 0.5 - Math.tan(frame.sunCeiling + frame.sunRadius - frame.pitch) / (2 * Math.tan(frame.verticalFov / 2));
      assert.ok(top >= clear);
      assert.ok(frame.sunSweep < 1);
    }
  }
});

test("the skating pond sits under the download buttons with clearance for a jump throughout the lap", () => {
  for (const [width, height, bottom] of [[940, 805, 522], [1240, 820, 519], [1450, 860, 542], [1920, 1080, 610], [1024, 768, 535]]) {
    const aspect = width / height;
    const frame = winterFraming(aspect);
    const mobs = new Mobs(true, true);
    mobs.layout(frame, aspect, width, height);
    const left = Math.max(width * 0.032, (width - 1440) / 2);
    const buttons = [
      { left, right: left + 283, top: bottom - 120, bottom: bottom - 66 },
      { left, right: left + 193, top: bottom - 54, bottom },
    ];
    const lake = placeLake(mobs, width, height, false, buttons);
    assert.ok(lake);
    const view = multiply(perspective(frame.verticalFov, aspect, 0.2, 40000), lookFrom([0, CAMERA_HEIGHT, 0], 0, frame.pitch));
    const [u] = transformPoint(view, lake.x, lake.y, lake.z);
    const center = (u + 1) * width / 2;
    assert.ok(center > left && center < left + 283 && center < width * 0.22);
    const [leftEdge] = transformPoint(view, lake.x - lake.rx, lake.y, lake.z);
    const [rightEdge] = transformPoint(view, lake.x + lake.rx, lake.y, lake.z);
    assert.ok(leftEdge <= -1 && (rightEdge + 1) / 2 >= 0.37);
    assert.equal(lakeContact(lake, [0, CAMERA_HEIGHT, 0], [lake.x + lake.rx * 1.1, lake.y, lake.z]), null);
    mobs.setLake(lake);
    mobs.step(0, 0);
    const family = mobs.footprints();
    assert.equal(family.length, 2);
    assert.ok(family.every(bird => bird.x < width * 0.26 && bird.y > height * 0.86));
    for (let i = 0; i < 120; i++) {
      const [x, z] = skatePosition(i * 10.8 / 120, lake);
      assert.ok(lake.skaterHeight);
      const worldX = lake.x + x * lake.rx + (lake.skew ?? 0) * z * lake.rz;
      const worldZ = lake.z + z * lake.rz;
      const point = lakeContact(lake, [0, CAMERA_HEIGHT, 0], [worldX, lake.y, worldZ]);
      assert.ok(point && Math.abs(point.x - x) < 1e-6 && Math.abs(point.z - z) < 1e-6);
      const [edge, v] = transformPoint(view, worldX - 0.55 * lake.skaterHeight, lake.y + 1.2 * lake.skaterHeight, worldZ);
      assert.ok(edge > -1);
      assert.ok((1 - v) * height / 2 > bottom + 8, `antler clearance at ${width} × ${height}`);
    }
  }
});

test("the frozen lake spans the left field between the distant bank and the penguin family", () => {
  for (const [width, height] of [[914, 802], [1240, 820], [1920, 1080]]) {
    const aspect = width / height;
    const frame = winterFraming(aspect);
    const mobs = new Mobs(true, true);
    mobs.layout(frame, aspect, width, height);
    const lake = placeLake(mobs, width, height, false);
    assert.ok(lake);
    const eye: Vec3 = [0, CAMERA_HEIGHT, 0];
    const inverse = invert(multiply(perspective(frame.verticalFov, aspect, 0.2, 40000), lookFrom(eye, 0, frame.pitch)));
    const contact = (x: number, y: number) => lakeContact(lake, eye, transformPoint(inverse, x * 2 - 1, 1 - y * 2, -1));
    for (const y of [0.55, 0.57, 0.60, 0.64, 0.70, 0.76]) {
      for (const x of [0.01, 0.12, 0.22, 0.36, 0.40]) assert.ok(contact(x, y), `${width} at ${x}, ${y}`);
      assert.equal(contact(0.5, y), null);
    }
    assert.equal(contact(0.16, 0.52), null);
    assert.equal(contact(0.16, 0.88), null);
  }
});
