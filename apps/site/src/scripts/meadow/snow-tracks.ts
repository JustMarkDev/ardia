import type { Mat4, Vec3 } from "./matrix.ts";

export function trackRadius(view: Mat4, [x, y, z]: Vec3, width: number) {
  const depth = view[3] * x + view[7] * y + view[11] * z + view[15];
  if (depth <= 0) return 0;
  const focal = width * 0.5 * Math.hypot(view[0], view[4], view[8]);
  const projected = 0.11 * focal / depth;
  const ridge = 4.5 * projected ** 0.16;
  return Math.min(48, Math.hypot(projected, ridge, 1.5));
}

export class SnowTracks {
  readonly width: number;
  readonly height: number;
  readonly field: Uint8Array;
  dirtyStart: number;
  dirtyEnd = 0;
  private last: { x: number; y: number; radius: number } | null = null;
  private pressedAt = -Infinity;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
    this.field = new Uint8Array(2 * width * height);
    this.dirtyStart = height;
  }

  strength(now: number) {
    const t = Math.max(0, Math.min(1, (now - this.pressedAt - 6500) / 14000));
    return 1 - t * t * (3 - 2 * t);
  }

  crosses(u: number, v: number, now: number) {
    if (u < 0 || u >= 1 || v < 0 || v >= 1) return false;
    const index = 2 * (Math.floor(v * this.height) * this.width + Math.floor(u * this.width));
    return this.field[index] * this.field[index + 1] * this.strength(now) > 0.32 * 255 * 255;
  }

  lift() {
    this.last = null;
  }

  press(x: number, y: number, radius: number, now: number) {
    const remaining = this.strength(now);
    if (remaining === 0) {
      this.field.fill(0);
      this.lift();
    } else if (remaining < 1) {
      for (let i = 1; i < this.field.length; i += 2) this.field[i] *= remaining;
    }
    if (remaining < 1 && Number.isFinite(this.pressedAt)) {
      this.dirtyStart = 0;
      this.dirtyEnd = this.height;
    }
    const from = this.last ?? { x, y, radius };
    const dx = x - from.x;
    const dy = y - from.y;
    const dr = radius - from.radius;
    const span = Math.max(Math.hypot(dx, dy), Math.abs(dr), 1);
    for (let t = 0; t < 1;) {
      t = Math.min(1, t + 0.24 * Math.max(1, from.radius + dr * t) / span);
      this.stamp(from.x + dx * t, from.y + dy * t, from.radius + dr * t);
    }
    this.last = { x, y, radius };
    this.pressedAt = now;
  }

  private stamp(x: number, y: number, radius: number) {
    const left = Math.max(0, Math.floor(x - radius));
    const right = Math.min(this.width - 1, Math.ceil(x + radius));
    const top = Math.max(0, Math.floor(y - radius));
    const bottom = Math.min(this.height - 1, Math.ceil(y + radius));
    this.dirtyStart = Math.min(this.dirtyStart, top);
    this.dirtyEnd = Math.max(this.dirtyEnd, bottom + 1);
    for (let row = top; row <= bottom; row++) {
      const dy = ((row - y) * 1.48) / radius;
      for (let col = left; col <= right; col++) {
        const dx = (col - x) / radius;
        const depth = Math.round(255 * (1 - Math.sqrt(dx * dx + dy * dy)));
        const i = 2 * (row * this.width + col);
        if (depth * 255 > this.field[i] * this.field[i + 1]) {
          this.field[i] = depth;
          this.field[i + 1] = 255;
        }
      }
    }
  }
}
