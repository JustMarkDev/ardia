import assert from "node:assert/strict";
import { test } from "node:test";
import { untilTomorrow, winterAt } from "./season.ts";

test("Rose Dawn is active only for the December 2026 campaign", () => {
  for (const date of [
    new Date(2025, 11, 25),
    new Date(2026, 10, 25),
    new Date(2026, 11, 18, 23, 59, 59, 999),
    new Date(2027, 0, 1),
    new Date(2027, 11, 25),
  ]) {
    assert.deepEqual(winterAt(date), { snow: 0, christmas: false });
  }
});

test("snow increases each local midnight through Christmas and tapers into January", () => {
  let previous = 0;
  for (let day = 19; day <= 31; day++) {
    const season = winterAt(new Date(2026, 11, day));
    assert.deepEqual(winterAt(new Date(2026, 11, day, 23, 59, 59, 999)), season);
    assert.equal(season.christmas, day === 25);
    assert.ok(season.snow > 0);
    assert.ok(day <= 25 ? season.snow > previous : season.snow < previous);
    previous = season.snow;
  }
});

test("the same instant triggers Christmas only where December 25 has started", () => {
  const original = process.env.TZ;
  try {
    const instant = new Date("2026-12-24T18:30:00Z");
    process.env.TZ = "Asia/Kolkata";
    assert.deepEqual(winterAt(instant), { snow: 10, christmas: true });
    assert.equal(untilTomorrow(instant), 24 * 60 * 60 * 1000);
    process.env.TZ = "America/Los_Angeles";
    assert.equal(winterAt(instant).christmas, false);
    assert.equal(untilTomorrow(instant), 13.5 * 60 * 60 * 1000);
    assert.equal(untilTomorrow(new Date(2026, 11, 31, 23, 59, 59, 999)), 1);
  } finally {
    if (original === undefined) delete process.env.TZ;
    else process.env.TZ = original;
  }
});
