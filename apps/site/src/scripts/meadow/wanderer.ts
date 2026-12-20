import { MOB_PX, type Mobs } from "./mobs.ts";

export class Wanderer {
  readonly start: number;
  readonly end: number;
  readonly from: number;
  readonly to: number;
  readonly stride: number;
  readonly curve: number;
  private readonly scale: number;
  private seconds: number;
  z: number;
  fade = 1;

  constructor(mobs: Mobs, width: number, height: number, elapsed = 2, christmas = false) {
    this.seconds = elapsed;
    const portrait = width <= 820;
    this.curve = portrait ? 0.12 : 0.31;
    const startX = portrait ? (christmas ? 0.332 : 0.28) : 0.445;
    const startY = portrait ? (christmas ? 0.67 : 0.733) : 0.862;
    const anchor = mobs.groundPoint(width * startX, height * startY);
    const pass = mobs.groundPoint(width * (portrait ? 0.52 : 0.682), height * (portrait ? 0.654 : 0.644));
    this.start = anchor?.z ?? 3;
    this.end = this.start * (portrait ? 3.6 : 4.8);
    this.from = (anchor?.x ?? -0.4) / this.start;
    this.to = pass ? pass.x / pass.z : 0.12;
    this.scale = (anchor?.unit ?? 0.004) * height * (portrait ? 0.062 : 0.105) / (23.35 * MOB_PX);
    this.stride = this.scale * 0.1 / 0.53;
    this.z = this.start;
  }

  get elapsed() {
    return this.seconds;
  }

  xAt(z: number) {
    const t = (z - this.start) / (this.end - this.start);
    return z * (this.from + (this.to - this.from) * (t + this.curve * Math.sin(Math.PI * t)));
  }

  step(mobs: Mobs, dt: number) {
    if (!mobs.walkerStopped) this.seconds += dt;
    if (this.seconds >= 72) {
      this.seconds %= 72;
      mobs.setWalker(0, this.start, 0, this.scale, 0);
    }
    const walk = this.seconds / 72;
    this.z = this.start + walk * (this.end - this.start);
    this.fade = Math.min(1, walk * 36, (1 - walk) * 12);
    const x = this.xAt(this.z);
    const yaw = Math.atan2(this.xAt(this.z + 0.01) - x, 0.01);
    mobs.setWalker(x, this.z, yaw, this.scale, this.fade);
  }
}
