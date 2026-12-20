import assert from "node:assert/strict";
import { test } from "node:test";
import { HolidayProp } from "./meadow/holiday.ts";
import { framingFor } from "./meadow/layout.ts";
import { MOB_FLOATS, MOB_PART_LIMIT, Mobs } from "./meadow/mobs.ts";

function meadow() {
  const mobs = new Mobs(false, true);
  mobs.layout(framingFor(1.5), 1.5, 1200, 800);
  return mobs;
}

function control(surprise: string) {
  const attributes = new Set<string>();
  return {
    dataset: { surprise },
    style: {},
    getAttribute: (name: string) => String(attributes.has(name)),
    hasAttribute: (name: string) => attributes.has(name),
    toggleAttribute: (name: string) => attributes.add(name),
  } as unknown as HTMLButtonElement;
}

const bounds = { left: 940, right: 1010, top: 620, bottom: 710 };
const project = () => ({ x: 955, y: 706 });

test("the parcel stays on the ground as it opens, including after remeasurement", () => {
  const mobs = meadow();
  const button = control("gift");
  const gift = new HolidayProp(button, bounds);
  const closed = gift.draw(mobs, 0, project, 0, false);
  assert.ok(closed > 0);
  assert.equal(button.style.translate, "-20px -4px");
  assert.deepEqual(mobs.contacts.slice(0, 2), mobs.data.slice(0, 2));
  button.toggleAttribute("aria-pressed", true);
  gift.draw(mobs, 0, project, 0.1, false);
  assert.equal(gift.moving, true);
  const opened = gift.draw(mobs, 0, project, 0.3, false);
  assert.ok(opened > closed);
  const resized = new HolidayProp(button, bounds);
  assert.equal(resized.draw(mobs, 0, project, 0, false), opened);
  assert.equal(resized.moving, false);
});

test("tree lights respond immediately under reduced motion without overwriting the flock", () => {
  const mobs = meadow();
  const tree = control("fir");
  const prop = new HolidayProp(tree, bounds);
  const start = 21;
  mobs.data.fill(-1, 0, start * MOB_FLOATS);
  const end = prop.draw(mobs, start, project, 0, true);
  const brightest = () => Math.max(...mobs.data.slice(start * MOB_FLOATS, end * MOB_FLOATS).filter((_, i) => i % MOB_FLOATS === 20));
  const before = brightest();
  tree.toggleAttribute("aria-pressed", true);
  assert.equal(prop.draw(mobs, start, project, 0, true), end);
  assert.ok(brightest() > before);
  assert.equal(prop.moving, false);
  assert.ok(mobs.data.slice(0, start * MOB_FLOATS).every((value) => value === -1));
  assert.equal(prop.draw(mobs, MOB_PART_LIMIT - 1, project, 0, true), MOB_PART_LIMIT - 1);
});
