import type { Lake } from "./lake.ts";
import type { Vec3 } from "./matrix.ts";
import { box, meadowHeight, MOB_FLOATS, type Mobs } from "./mobs.ts";

export const piece = (size: Vec3, offset: Vec3, color: string, glow = 0) => box(size, [0, 0, 0], offset, color, 0, glow);

export class LakePose {
  cursor: number;
  x = 0;
  z = 0;
  private yaw = 0;
  private lift = 0;
  private readonly data: Float32Array;
  private readonly lake: Lake;
  private readonly scale: number;

  constructor(mobs: Mobs, cursor: number, lake: Lake, scale: number) {
    this.data = mobs.data;
    this.cursor = cursor;
    this.lake = lake;
    this.scale = scale;
  }

  at(u: number, v: number, yaw = 0) {
    this.x = this.lake.x + u * this.lake.rx + (this.lake.skew ?? 0) * v * this.lake.rz;
    this.z = this.lake.z + v * this.lake.rz;
    this.yaw = yaw;
    this.lift = this.lake.y + 0.02 - meadowHeight(this.x, this.z);
    return this;
  }

  draw(parts: ReturnType<typeof piece>[], px: number, py: number, pz: number, pan = 0, pitch = 0, roll = 0, length = 1) {
    const { data, scale } = this;
    for (const part of parts) {
      const i = this.cursor++ * MOB_FLOATS;
      data[i] = this.x;
      data[i + 1] = this.z;
      data[i + 2] = this.yaw;
      data[i + 3] = this.lift;
      data[i + 4] = px * scale;
      data[i + 5] = py * scale;
      data[i + 6] = pz * scale;
      data[i + 7] = pan;
      data[i + 8] = part.offset[0] * scale;
      data[i + 9] = part.offset[1] * length * scale;
      data[i + 10] = part.offset[2] * scale;
      data[i + 11] = pitch;
      data[i + 12] = part.size[0] * scale;
      data[i + 13] = part.size[1] * length * scale;
      data[i + 14] = part.size[2] * scale;
      data[i + 15] = roll;
      data.set(part.color, i + 16);
      data[i + 19] = 1;
      data[i + 20] = part.glow;
      data[i + 21] = this.cursor * 1.37;
      data[i + 22] = 0;
      data[i + 23] = 0;
    }
  }
}
