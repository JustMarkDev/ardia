import assert from "node:assert/strict";
import { test } from "node:test";
import { BayHunt, drawIceberg, huntAt } from "./meadow/iceberg.ts";
import { MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, Mobs, meadowHeight } from "./meadow/mobs.ts";

const lake = { x: 0.4, z: 4, rx: 1.2, rz: 1.8, y: 0.15, unit: 0.005 };

test("the chase follows a continuous circuit within the bay and closes to biting distance", () => {
  const mobs = new Mobs(false, true);
  const distance = (a: number[], b: number[]) => Math.hypot(a[0] - b[0], ((a[1] - b[1]) * lake.rz) / lake.rx);
  let closest = Infinity;
  let previous = huntAt(-1 / 60);
  for (let frame = 0; frame <= 720; frame++) {
    const time = frame / 60;
    const hunt = huntAt(time);
    const next = huntAt(time + 12);
    for (const animal of ["seal", "orca"] as const) {
      assert.ok(Math.hypot(...hunt[animal]) < 0.9);
      assert.ok(distance(previous[animal], hunt[animal]) < 0.014);
      assert.ok(distance(hunt[animal], next[animal]) < 1e-10);
    }
    assert.ok(Math.abs(previous.swimming - hunt.swimming) < 0.06);
    assert.ok(Math.abs(previous.surfacing - hunt.surfacing) < 0.03);
    if (hunt.swimming > 0) closest = Math.min(closest, distance(hunt.orca, hunt.seal));
    const end = drawIceberg(mobs, 0, lake, time, hunt);
    assert.ok(end > 0 && end <= 90);
    assert.ok(mobs.data.subarray(0, end * MOB_FLOATS).every(Number.isFinite));
    previous = hunt;
  }
  assert.ok(closest > 0.14 && closest < 0.19);
});

test("the orca upends the floe, knocks the seal into the water and takes it below the surface", () => {
  const start = huntAt(0);
  assert.equal(start.swimming, 1);
  assert.equal(start.surfacing, 1);
  assert.ok(start.seal[0] > start.orca[0] && start.orcaVelocity[0] > start.sealVelocity[0]);
  const safe = huntAt(4);
  assert.equal(safe.swimming, 0);
  assert.equal(safe.surfacing, 0);
  assert.deepEqual(safe.seal, huntAt(5).seal);
  assert.deepEqual(safe.sealVelocity, [0, 0]);
  assert.equal(safe.tilt, 0);
  const strike = huntAt(5.65);
  assert.ok(strike.tilt > 0.9 && strike.surfacing > 0.9);
  assert.ok(strike.sealVelocity[0] < 0);
  assert.ok(huntAt(6.7).tilt < 0);
  assert.equal(huntAt(9.5).tilt, 0);
  assert.equal(huntAt(9.5).caught, 1);
  assert.equal(huntAt(9.5).swimming, 0);
  assert.equal(huntAt(8).swimming, 1);
  const mobs = new Mobs(false, true);
  function verticalBounds(time: number, animal: "seal" | "orca") {
    const hunt = huntAt(time);
    const end = drawIceberg(mobs, 0, lake, time, hunt);
    let low = Infinity;
    let high = -Infinity;
    const data = mobs.data;
    for (let i = 0; i < end * MOB_FLOATS; i += MOB_FLOATS) {
      if (Math.abs(data[i] - lake.x - hunt[animal][0] * lake.rx) > 1e-5) continue;
      if (Math.abs(data[i + 1] - lake.z - hunt[animal][1] * lake.rz) > 1e-5) continue;
      const water = meadowHeight(data[i], data[i + 1]) + data[i + 3] - 0.02;
      assert.ok(Math.abs(water - lake.y) < 1e-6);
      const center = data[i + 5] + data[i + 9];
      low = Math.min(low, (center - data[i + 13] / 2) * MOB_PX);
      high = Math.max(high, (center + data[i + 13] / 2) * MOB_PX);
    }
    assert.ok(low < high);
    return { low, high };
  }
  assert.ok(verticalBounds(0, "orca").high > 0.18 * lake.rx);
  assert.ok(verticalBounds(0, "seal").low < 0);
  assert.ok(verticalBounds(1.82, "seal").low > verticalBounds(4, "seal").low);
  assert.ok(verticalBounds(4, "seal").low > 0);
  assert.ok(verticalBounds(4, "orca").high < 0);
  assert.ok(verticalBounds(8.5, "seal").low < 0);
  assert.ok(verticalBounds(9.5, "seal").high < 0);
  assert.ok(verticalBounds(10, "orca").high < 0);
  assert.ok(verticalBounds(10, "seal").high < 0);
});

test("the frozen iceberg scene is stable and cannot overwrite other animals or overflow its budget", () => {
  const mobs = new Mobs(true, true);
  mobs.data.fill(-1);
  const start = 30;
  const end = drawIceberg(mobs, start, lake, 0);
  const still = mobs.data.slice();
  assert.ok(still.subarray(0, start * MOB_FLOATS).every((value) => value === -1));
  assert.ok(still.subarray(end * MOB_FLOATS).every((value) => value === -1));
  assert.equal(drawIceberg(mobs, start, lake, 0), end);
  assert.equal(drawIceberg(mobs, start, lake, 12), end);
  assert.equal(drawIceberg(mobs, MOB_PART_LIMIT - 1, lake, 2), MOB_PART_LIMIT - 1);
  assert.deepEqual(mobs.data, still);
});

test("only tipping the floe makes the catch permanent, regardless of the phase when tapped", () => {
  const mobs = new Mobs(false, true);
  const loop = new BayHunt();
  for (let i = 0; i < 1500; i++) {
    const hunt = loop.advance(1 / 60);
    assert.equal(hunt.plumeAge, 0);
    assert.equal(hunt.gone, false);
  }
  for (let frame = 0; frame < 360; frame++) {
    const chase = new BayHunt();
    chase.advance(frame / 30);
    chase.tip();
    let previous = 0;
    let tilted = false;
    for (let i = 0; i < 370; i++) {
      const hunt = chase.advance(0.1);
      if (i === 100) chase.tip();
      if (hunt.tilt > 0.8) tilted = true;
      assert.ok(hunt.plumeAge >= previous);
      previous = hunt.plumeAge;
      if (i >= 75) assert.ok(hunt.gone);
      if (hunt.gone) {
        assert.equal(hunt.swimming, 0);
        if (i >= 85) assert.equal(hunt.tilt, Math.PI);
        assert.equal(hunt.caught, 1);
      }
    }
    assert.ok(tilted);
    assert.ok(previous >= 30);
    const last = chase.advance(0);
    assert.equal(last.concentration, 0);
    assert.equal(last.reach, 0);
    const end = drawIceberg(mobs, 0, lake, chase.time, last);
    assert.ok(end < drawIceberg(mobs, 0, lake, chase.time));
  }
  assert.equal(new BayHunt().advance(3).gone, false);
});

test("the plume keeps spreading as it thins, then clears without resetting the hunt", () => {
  const chase = new BayHunt();
  chase.advance(4);
  chase.tip();
  let peak = chase.advance(0);
  while (peak.plumeAge < 12) peak = chase.advance(1 / 60);
  assert.ok(peak.concentration > 0.99);
  const diffuse = chase.advance(9);
  assert.ok(diffuse.reach > peak.reach);
  assert.ok(Math.abs(diffuse.concentration - 0.5) < 0.01);
  for (const dt of [9, 12, 120]) {
    const clear = chase.advance(dt);
    assert.equal(clear.concentration, 0);
    assert.equal(clear.gone, true);
  }
});

test("the floe overturns on a tap while the orca reacts to the splash from its own course", () => {
  const gap = (a: number[], b: number[]) => Math.hypot(a[0] - b[0], a[1] - b[1]);
  for (const start of [0, 1.48, 2.6, 3.6, 4.85, 5.14, 16.3]) {
    const chase = new BayHunt();
    let previous = chase.advance(start);
    chase.tip();
    const wait = Math.max(0, 2.6 - start % 12);
    let noticed = false;
    let caught = false;
    for (let frame = 1; frame <= 420; frame++) {
      const hunt = chase.advance(1 / 60);
      const age = frame / 60 - wait;
      assert.ok(Math.abs(chase.time - start - frame / 60) < 1e-10);
      assert.ok(gap(hunt.orca, previous.orca) < 0.012);
      assert.ok(gap(hunt.orcaVelocity, previous.orcaVelocity) < 0.035);
      assert.ok(gap(hunt.seal, previous.seal) < 0.014);
      assert.ok(Math.hypot(...hunt.orca) < 0.9);
      if (age < 0.95) assert.ok(gap(hunt.orca, huntAt(chase.time).orca) < 1e-10);
      if (age > 0.55 && age < 0.65) assert.ok(hunt.tilt > 1 && hunt.breach === 0);
      if (age > 1.5 && age < 3.4) {
        assert.ok(hunt.tilt > 2.8);
        assert.ok(hunt.swimming > 0.99);
        if (hunt.surfacing > 0.85 && gap(hunt.orca, hunt.seal) < gap(previous.orca, previous.seal)) noticed = true;
      }
      if (hunt.plumeAge > 0 && !caught) {
        assert.ok(noticed);
        assert.ok(gap(hunt.orca, hunt.seal) < 0.19);
        caught = true;
      }
      previous = hunt;
    }
    assert.ok(caught);
  }
});
