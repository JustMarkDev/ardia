import assert from "node:assert/strict";
import { test } from "node:test";
import { Clock, hlcWall } from "./hlc.ts";

const stamp = (wall: number, counter: number, device: string) =>
  `${wall.toString(36).padStart(9, "0")}.${counter.toString(36).padStart(4, "0")}.${device}`;

test("a clock held back by a peer far ahead keeps its stamps in order past the counter's last digit", () => {
  const wall = 1_790_000_000_000;
  const last = 36 ** 4 - 1;
  const seen = stamp(wall, last - 1, "b");
  const clock = new Clock("a", seen, () => wall - 86_400_000);
  const stamps = [seen, clock.tick(), clock.tick(), clock.tick(), clock.tick()];
  for (let i = 1; i < stamps.length; i++) assert.ok(stamps[i - 1]! < stamps[i]!, `${stamps[i - 1]} < ${stamps[i]}`);
  for (const h of stamps) assert.equal(h.split(".")[1]!.length, 4, h);
  assert.equal(hlcWall(stamps.at(-1)!), wall + 1);
});

test("a counter past the last digit from an older peer is still beaten by the next tick", () => {
  const wall = 1_790_000_000_000;
  const seen = stamp(wall, 36 ** 4 + 5, "b");
  const clock = new Clock("a", seen, () => wall);
  const next = clock.tick();
  assert.ok(seen < next, `${seen} < ${next}`);
  assert.equal(next.split(".")[1]!.length, 4, next);
});

const shaped = /^[0-9a-z]{9}\.[0-9a-z]{4}\./;

test("a clock reading fractions of a millisecond never repeats or reverses a stamp", () => {
  let t = 1_790_000_000_000.4;
  const clock = new Clock("a", null, () => t);
  const first = clock.tick();
  t = 1_790_000_000_000.9;
  const second = clock.tick();
  assert.ok(first < second, `${first} < ${second}`);
  assert.match(second, shaped);
});

test("a clock past the last wall keeps writing nine-digit walls that sort after what it saw", () => {
  const last = 36 ** 9 - 1;
  const full = stamp(last, 36 ** 4 - 1, "D");
  const clock = new Clock("D", full, () => last + 5);
  const stamps = [clock.tick(), clock.tick(), clock.last];
  for (const h of stamps) {
    assert.match(h, shaped);
    assert.ok(h >= full, `${h} >= ${full}`);
  }
  assert.match(clock.at(last + 5), shaped);
  const ahead = new Clock("E", null, () => last + 5);
  assert.match(ahead.tick(), shaped);
});

test("a stamp that isn't one is ignored, like hlc.rs", () => {
  const clock = new Clock("a", null, () => 1_790_000_000_000);
  clock.tick();
  const before = clock.last;
  for (const bad of ["garbage", "", "0mwwsalis.000.d", "0mwwsalis.0000000000000.d", "0mwwsali.0000.d", "0MWWSALIS.0000.d", "0mwwsalis.0000", "zzzzzzzzzzzzzzzzzzzz.0000.d", "+mwwsalis.0000.d"]) {
    clock.observe(bad);
    assert.equal(clock.last, before, bad);
  }
  for (const good of ["zzzzzzzzz.0000.dev", "0mwwsalis.0000.", "0mwwsalis.0000.a.b"]) assert.match(new Clock("b", good, () => 0).last, shaped, good);
});

test("a counter past the last digit reads as the next wall, like hlc.rs", () => {
  const wall = 1_790_000_000_000;
  assert.equal(new Clock("a", stamp(wall, 36 ** 4 + 5, "b"), () => wall).last, stamp(wall + 1, 0, "a"));
  const last = 36 ** 9 - 1;
  assert.equal(new Clock("a", stamp(last, 36 ** 4 + 5, "b"), () => last).last, stamp(last, 36 ** 4 - 1, "a"));
});

test("an edit time that isn't a finite wall still stamps a readable HLC", () => {
  const clock = new Clock("a", null, () => 1_790_000_000_000);
  for (const time of [Number.NaN, Number.POSITIVE_INFINITY, Number.NEGATIVE_INFINITY, 36 ** 9 + 5, 1_000.7]) assert.match(clock.at(time), shaped, String(time));
  assert.equal(clock.at(1_000.7), stamp(1_000, 0, "a"));
  assert.equal(new Clock("a", null, () => 36 ** 9 + 5).at(36 ** 9 + 5), stamp(36 ** 9 - 1, 0, "a"));
});

test("a stamp beyond the lead cannot pin a restored clock", () => {
  const now = 1_790_000_000_000;
  const edge = now + 30 * 86_400_000;
  const clock = new Clock("A", stamp(edge + 1, 0, "B"), () => now);
  assert.equal(clock.tick(), stamp(now, 0, "A"));
  clock.observe(stamp(edge, 0, "B"));
  assert.equal(clock.tick(), stamp(edge, 1, "A"));
});
