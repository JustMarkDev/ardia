import assert from "node:assert/strict";
import { test } from "node:test";
import { CAMERA_HEIGHT, framingFor, winterFraming } from "./meadow/layout.ts";
import { invert, lookFrom, multiply, perspective, transformPoint, type Vec3 } from "./meadow/matrix.ts";
import { Mobs } from "./meadow/mobs.ts";
import { SnowTracks, trackRadius } from "./meadow/snow-tracks.ts";

test("a tap presses snow and a sparse drag cuts a continuous groove without connecting separate strokes", () => {
  const tracks = new SnowTracks(1000, 680);
  const at = (x: number, y: number) => tracks.field[2 * (y * tracks.width + x)];
  tracks.press(50, 200, 16, 0);
  assert.ok(at(50, 200) > at(61, 200));
  assert.equal(at(50, 220), 0);
  tracks.lift();
  tracks.press(150, 200, 16, 1);
  tracks.press(450, 100, 9, 2);
  assert.equal(at(100, 200), 0);
  for (let i = 0; i <= 300; i++) assert.ok(at(150 + i, Math.round(200 - i / 3)) > 200);
  assert.ok(at(150, 209) > at(450, 109));
});

test("snow slowly fills the track without bringing old tracks back on the next press", () => {
  const tracks = new SnowTracks(900, 600);
  tracks.press(140, 190, 15, 1000);
  assert.equal(tracks.strength(2000), 1);
  assert.ok(tracks.strength(14000) > 0 && tracks.strength(14000) < 1);
  assert.equal(tracks.strength(30000), 0);
  tracks.press(300, 170, 12, 31000);
  assert.equal(tracks.field[2 * (190 * tracks.width + 140)], 0);
});

test("every edge and direction stays bounded and repeated passes keep the deepest imprint", () => {
  for (const x of [0, 50, 99]) for (const y of [0, 40, 79]) {
    const tracks = new SnowTracks(100, 80);
    tracks.press(x, y, 10, 0);
    const initial = tracks.field.slice();
    tracks.press(50, 40, 12, 10);
    assert.ok(initial.some(Boolean));
    assert.ok(initial.every((depth, i) => tracks.field[i] >= depth));
    assert.ok(tracks.field.every((depth, i) => !depth || Math.abs(Math.floor(i / 2) % 100 - 50) <= Math.abs(x - 50) + 13));
  }
});

test("a new mark preserves the shape and remaining opacity of a fading track", () => {
  const tracks = new SnowTracks(100, 80);
  tracks.press(10, 30, 8, 0);
  const center = 2 * (30 * tracks.width + 10);
  assert.ok(tracks.dirtyStart > 0 && tracks.dirtyEnd < tracks.height);
  tracks.lift();
  tracks.press(80, 60, 8, 13500);
  assert.equal(tracks.field[center], 255);
  assert.equal(tracks.field[center + 1], 127);
  assert.equal(tracks.dirtyStart, 0);
  assert.equal(tracks.dirtyEnd, tracks.height);
  tracks.lift();
  tracks.press(10, 30, 8, 13600);
  assert.equal(tracks.field[center + 1], 255);
});

test("snow contact projects back under the pointer on slopes and misses the sky", () => {
  for (const aspect of [390 / 844, 1.5, 2]) {
    const terrain = new Mobs(false, true);
    const framing = framingFor(aspect);
    terrain.layout(framing, aspect, 800 * aspect, 800);
    for (const offset of [-0.22, 0, 0.22]) {
      const eye: Vec3 = [offset, CAMERA_HEIGHT, 0];
      const view = multiply(perspective(framing.verticalFov, aspect, 0.2, 40000), lookFrom(eye, framing.yaw, framing.pitch));
      const inverse = invert(view);
      assert.equal(terrain.snowPoint(eye, transformPoint(inverse, 0, 0.9, -1)), null);
      for (const x of [-0.8, 0, 0.8]) {
        const point = terrain.snowPoint(eye, transformPoint(inverse, x, -0.8, -1));
        assert.ok(point);
        const [u, v] = transformPoint(view, ...point);
        assert.ok(Math.abs(u - x) < 0.002 && Math.abs(v + 0.8) < 0.002);
      }
    }
  }
});

test("animals only trip over visible tracks inside the snow map", () => {
  const tracks = new SnowTracks(100, 80);
  tracks.press(0, 40, 8, 0);
  tracks.press(99, 40, 8, 0);
  for (const u of [0, 0.4, 0.999]) {
    assert.equal(tracks.crosses(u, 0.5, 100), true);
    assert.equal(tracks.crosses(u, 0.1, 100), false);
    assert.equal(tracks.crosses(u, 0.5, 20500), false);
  }
  for (const u of [-0.01, 1]) assert.equal(tracks.crosses(u, 0.5, 100), false);
});

test("one pointer position yields progressively finer tracks at projection depths from foreground to mountain", () => {
  for (const [width, height] of [[390, 844], [914, 802], [1440, 900], [2560, 1440]]) {
    const aspect = width / height;
    const camera = winterFraming(aspect, 0.23, 0.69);
    const eye: Vec3 = [0.12, CAMERA_HEIGHT, -0.24];
    const view = multiply(perspective(camera.verticalFov, aspect, 0.2, 40000), lookFrom(eye, 0.012, camera.pitch));
    const ray = transformPoint(invert(view), 0.36, -0.24, -1);
    const span = Math.min(1, 1024 / Math.max(width, height)) * width * 0.8;
    const radius = (z: number) => trackRadius(view, [
      eye[0] + (ray[0] - eye[0]) * z / 0.2,
      eye[1] + (ray[1] - eye[1]) * z / 0.2,
      eye[2] + (ray[2] - eye[2]) * z / 0.2,
    ], span);
    assert.equal(radius(-1), 0);
    assert.ok(radius(2.6) > 16);
    assert.ok(radius(640) < radius(2.6) * 0.25);
    assert.ok(radius(14000) > 2);
    for (const depth of [3, 5, 9, 18, 91, 640, 3000]) assert.ok(radius(depth * 2) < radius(depth));
  }
});

test("a sparse stroke stays continuous in both directions between thin and broad marks", () => {
  for (const reverse of [true, false]) {
    const tracks = new SnowTracks(1024, 768);
    tracks.press(35, 160, reverse ? 36 : 2.5, 0);
    tracks.press(985, 640, reverse ? 2.5 : 36, 16);
    for (let x = 35; x <= 985; x++) {
      const y = Math.round(160 + (x - 35) * 480 / 950);
      assert.ok(tracks.crosses(x / tracks.width, y / tracks.height, 16));
    }
  }
});
