import assert from "node:assert/strict";
import { test } from "node:test";
import { CAMERA_HEIGHT, framingFor, TERRAIN_FAR, TERRAIN_NEAR, TERRAIN_SLOPE, TERRAIN_WIDTH, winterFraming } from "./meadow/layout.ts";
import { invert, lookFrom, multiply, perspective, transformPoint, type Vec3 } from "./meadow/matrix.ts";
import { terrainIndices, terrainInset } from "./meadow/terrain.ts";

test("phone terrain keeps the full camera footprint through scrolling, tilting and rotation", () => {
  for (const frame of [winterFraming, framingFor]) {
    for (const aspect of [0.36, 390 / 844, 0.72, 0.9, 1.4, 2.18]) {
      const framing = frame(aspect, 0.32, 0.69);
      const projection = perspective(framing.verticalFov, aspect, 0.2, 40000);
      for (const scroll of [0, 0.5, 1]) {
        for (const look of [-1, 0, 1]) {
          const eye: Vec3 = [look * 0.22, CAMERA_HEIGHT + scroll * 0.85, -scroll * 0.6];
          const view = lookFrom(eye, look * 0.015, framing.pitch - scroll * 0.07 + look * 0.01);
          const inverse = invert(multiply(projection, view));
          const inset = terrainInset(300, inverse, eye);
          if (aspect === 390 / 844 && frame === winterFraming) assert.ok(inset >= 75);
          if (!inset) continue;
          for (const x of [-1, 0, 1]) {
            for (const y of [-1, 0, 1]) {
              const ray = transformPoint(inverse, x, y, -1);
              for (const z of [TERRAIN_NEAR, 8, 60, 500, TERRAIN_FAR]) {
                const worldX = eye[0] + (z - eye[2]) * (ray[0] - eye[0]) / (ray[2] - eye[2]);
                const column = (1 + worldX / (TERRAIN_WIDTH + z * TERRAIN_SLOPE)) * 150;
                assert.ok(column >= inset && column <= 300 - inset);
              }
            }
          }
        }
      }
    }
  }
});

test("each culled row retains the original triangles, winding and strip restart", () => {
  const full = terrainIndices(300, 380, 0);
  const stride = 603;
  assert.equal(full.length, 380 * stride);
  for (const inset of [1, 40, 85, 120, 149]) {
    const cropped = terrainIndices(300, 380, inset);
    const width = stride - inset * 4;
    assert.equal(cropped.length, 380 * width);
    for (let row = 0; row < 380; row++) {
      const from = row * stride + inset * 2;
      assert.deepEqual(cropped.subarray(row * width, (row + 1) * width - 1), full.subarray(from, from + width - 1));
      assert.equal(cropped[(row + 1) * width - 1], 0xffffffff);
    }
  }
});
