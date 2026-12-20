import assert from "node:assert/strict";
import { test } from "node:test";
import { placeLake } from "./meadow/lake.ts";
import { framingFor, winterFraming } from "./meadow/layout.ts";
import { MOB_FLOATS, MOB_KINDS, Mobs } from "./meadow/mobs.ts";

function colony(width: number, height: number, reduced: boolean) {
  const mobs = new Mobs(reduced, true);
  const aspect = width / height;
  const phone = width < 700;
  mobs.layout(winterFraming(aspect, phone ? 0.36 : 0, 0.65), aspect, width, height);
  const text = { left: 0, top: 0, right: phone ? width : 0.48 * width, bottom: (phone ? 0.36 : 0.67) * height };
  const controls = { left: 0, top: 0.8 * height, right: width, bottom: height };
  mobs.setKeepOut(phone ? [text, controls] : [text], { ...text, bottom: height });
  return mobs;
}

test("winter has an emperor penguin and chick through the night, with no change to the regular cast", () => {
  assert.ok(MOB_KINDS.includes("sheep"));
  assert.ok(!MOB_KINDS.includes("penguin"));
  for (const [width, height] of [[1240, 820], [1440, 900], [390, 844]]) {
    const mobs = colony(width, height, true);
    mobs.step(0, 0);
    const group = mobs.footprints();
    assert.deepEqual(group.map((item) => item.kind), ["penguin", "chick"]);
    assert.ok(group[0].y - group[0].top > group[1].y - group[1].top);
    assert.ok(group.every((bird) => bird.top > height * 0.36 && bird.y < height * (width < 700 ? 0.8 : 0.96)));
    const count = mobs.fill([0, 1, 0], 1);
    assert.ok(count > 0 && count <= 80);
    const pose = mobs.data.slice(0, count * MOB_FLOATS);
    mobs.step(0, 1);
    assert.equal(mobs.fill([0, 1, 0], 1), count);
    assert.deepEqual(mobs.data.slice(0, count * MOB_FLOATS), pose);
  }
});

test("waddling birds stay on the snow as the shoreline moves", () => {
  for (const [width, height] of [[1240, 820], [390, 844]]) {
    const mobs = colony(width, height, false);
    const lake = placeLake(mobs, width, height, false);
    assert.ok(lake);
    const { rx, rz } = lake;
    let { x, z } = lake;
    mobs.setLake({ ...lake, x, z });
    let waddled = false;
    for (let step = 0; step < 900; step++) {
      if (step === 450) {
        x = mobs.contacts[0];
        z = mobs.contacts[1];
        mobs.setLake({ ...lake, x, z });
      }
      mobs.step(0.1, step / 900);
      const count = mobs.fill([1, 1, 0], 1);
      assert.ok(count <= 80);
      if (step === 40) assert.equal(mobs.contactCount, 2);
      if (count && Math.abs(mobs.data[15]) > 0.05) waddled = true;
      for (let i = 0; i < mobs.contactCount; i++) {
        const u = (mobs.contacts[4 * i] - x - (mobs.contacts[4 * i + 1] - z) * (lake.skew ?? 0)) / rx;
        const v = (mobs.contacts[4 * i + 1] - z) / rz;
        assert.ok(u * u + v * v > 1);
      }
    }
    assert.ok(waddled);
  }
});

test("a moving walker falls onto its belly with planted feet, then recovers and waits for fresh snow contact", () => {
  const mobs = colony(1240, 820, false);
  let trail = false;
  mobs.setSnowProbe((x, z) => trail && x > 2 && Math.abs(z - 4) < 0.01);
  let x = 2;
  const update = () => {
    mobs.step(0.05, 0);
    if (!mobs.walkerStopped) x += 0.008;
    mobs.setWalker(x, 4, Math.PI / 2, 0.5, 1);
    const parts = mobs.fill([0, 1, 0], 1);
    return mobs.data.slice((parts - 18) * MOB_FLOATS, parts * MOB_FLOATS);
  };
  const upright = update();
  assert.equal(upright[11], 0);
  trail = true;
  update();
  assert.equal(mobs.walkerStopped, true);
  const planted = x;
  for (let i = 0; i < 10; i++) update();
  const down = update();
  assert.equal(x, planted);
  assert.ok(down[11] > 1.4);
  assert.ok(down[6] > upright[6]);
  assert.equal(Math.abs(down[8 * MOB_FLOATS + 11]), 0);
  assert.equal(down[8 * MOB_FLOATS + 5], upright[8 * MOB_FLOATS + 5]);
  for (let i = 0; i < 70; i++) update();
  assert.equal(mobs.walkerStopped, false);
  assert.ok(x > planted);
  trail = false;
  update();
  trail = true;
  update();
  assert.equal(mobs.walkerStopped, true);
});

test("both walking family members trip once on a continuous trail and resume their paths", () => {
  const mobs = colony(1240, 820, false);
  mobs.setSnowProbe(() => true);
  const falls = [0, 0];
  const down = [false, false];
  const resumed = [false, false];
  const stoppedAt = [0, 0];
  for (let frame = 0; frame < 600; frame++) {
    mobs.step(0.05, 0);
    const count = mobs.fill([1, 1, 0], 1);
    if (count < 36) continue;
    for (const bird of [0, 1]) {
      const index = bird * 18 * MOB_FLOATS;
      const prone = mobs.data[index + 11] > 1.45;
      const x = mobs.data[index];
      if (prone && !down[bird]) {
        falls[bird]++;
        stoppedAt[bird] = x;
      }
      if (prone) assert.equal(x, stoppedAt[bird]);
      if (falls[bird] && mobs.data[index + 11] === 0 && x !== stoppedAt[bird]) resumed[bird] = true;
      down[bird] = prone;
    }
  }
  assert.deepEqual(falls, [1, 1]);
  assert.deepEqual(resumed, [true, true]);
});

test("a skewed bay excludes both the inlet and its extension to the right", () => {
  const mobs = colony(1240, 820, false);
  const shore = mobs.groundPoint(1240 * 0.125, 820 * 0.89);
  assert.ok(shore);
  const bay = { ...shore, rx: 0.25, rz: 0.3, skew: 0.65 };
  mobs.setBay(bay);
  let seen = false;
  for (let frame = 0; frame < 450; frame++) {
    mobs.step(0.1, 0);
    mobs.fill([1, 1, 0], 1);
    for (let i = 0; i < mobs.contactCount; i++) {
      const z = mobs.contacts[4 * i + 1] - bay.z;
      const x = mobs.contacts[4 * i] - bay.x - z * bay.skew;
      assert.ok(Math.abs(z) >= bay.rz || x < -bay.rx);
      seen = true;
    }
  }
  assert.ok(seen);
});

test("reduced motion ignores snow contact and the regular meadow never adds a walker", () => {
  for (const winter of [false, true]) {
    const mobs = new Mobs(true, winter);
    mobs.layout(framingFor(1.5), 1.5, 1200, 800);
    mobs.setSnowProbe(() => assert.fail("static cast should not poll the snow"));
    mobs.step(0, 0);
    const count = mobs.fill([1, 1, 0], 1);
    mobs.setWalker(1, 4, 0, 0.5, 1);
    mobs.setWalker(1, 4.1, 0, 0.5, 1);
    assert.equal(mobs.walkerStopped, false);
    assert.equal(mobs.fill([1, 1, 0], 1), count + (winter ? 18 : 0));
  }
});
