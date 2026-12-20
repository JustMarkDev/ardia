import { TERRAIN_SLOPE, TERRAIN_WIDTH } from "./layout.ts";
import type { Mat4, Vec3 } from "./matrix.ts";

export function terrainInset(columns: number, inverse: Mat4, eye: Vec3) {
  let slope = 0;
  for (let x = -1; x <= 1; x += 2) {
    for (let y = -1; y <= 1; y += 2) {
      const w = inverse[3] * x + inverse[7] * y + inverse[15];
      const dx = inverse[0] * x + inverse[4] * y + inverse[12] - eye[0] * w;
      const dz = inverse[2] * x + inverse[6] * y + inverse[14] - eye[2] * w;
      if (dz <= 0) return 0;
      slope = Math.max(slope, Math.abs(dx) / dz);
    }
  }
  const offset = Math.abs(eye[0]) + slope * Math.abs(eye[2]);
  const share = Math.max(offset / TERRAIN_WIDTH, slope / TERRAIN_SLOPE);
  return Math.max(0, Math.floor((1 - share) * columns / 2) - 1);
}

export function terrainIndices(columns: number, rows: number, inset: number) {
  const indices = new Uint32Array(rows * ((columns + 1 - 2 * inset) * 2 + 1));
  let cursor = 0;
  for (let row = 0; row < rows; row++) {
    for (let col = inset; col <= columns - inset; col++) {
      indices[cursor++] = (row + 1) * (columns + 1) + col;
      indices[cursor++] = row * (columns + 1) + col;
    }
    indices[cursor++] = 0xffffffff;
  }
  return indices;
}
