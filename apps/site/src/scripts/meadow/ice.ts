import type { Powder } from "./powder.ts";
import type { Lake } from "./lake.ts";
import { LakePose, piece } from "./lake-pose.ts";
import { MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, type Mobs } from "./mobs.ts";
import { drawSkater, skatePosition } from "./skater.ts";

const spray = [piece([1.4, 2.4, 1.4], [0, 0, 0], "#ddfaff")];

function smooth(start: number, end: number, value: number) {
  const t = Math.max(0, Math.min(1, (value - start) / (end - start)));
  return t * t * (3 - 2 * t);
}

const freezeTime = 5.8;

export class LakeIce {
  x = 0;
  z = 0;
  skateTime = 0;
  hits = 0;
  private lastTap = -Infinity;
  private jumpAt = -Infinity;
  private brokenAt = -Infinity;
  private time = 0;

  get age() {
    return this.time - this.brokenAt;
  }

  get opening() {
    return smooth(0.08, 0.85, this.age) * (1 - smooth(3.8, 5.15, this.age));
  }

  get stress() {
    if (this.age < freezeTime) return 1 - smooth(5, freezeTime, this.age);
    return Math.max(0, this.hits - 1) * 0.25 * (1 - smooth(0.75, 1.8, this.time - this.lastTap));
  }

  get jump() {
    const t = Math.min(1, (this.time - this.jumpAt) / 0.68);
    return 4 * t * (1 - t) * (1 - this.opening);
  }

  tap(x: number, z: number) {
    if (this.age < freezeTime) return;
    if (this.time - this.lastTap > 0.55 || this.hits === 5) {
      this.hits = 0;
      this.x = x;
      this.z = z;
      this.jumpAt = this.time;
    }
    this.lastTap = this.time;
    if (++this.hits === 5) this.brokenAt = this.time;
  }

  draw(mobs: Mobs, cursor: number, lake: Lake, night: number, powder?: Powder) {
    const age = this.age;
    const end = drawSkater(mobs, cursor, lake, this.skateTime, this.jump, night, powder, this.opening > 0.12);
    if (age >= freezeTime || end === cursor) return end;
    const height = lake.skaterHeight ?? lake.rx * 0.64;
    const fall = Math.min(1, Math.max(0, (age - 0.35) / 0.58));
    const rise = smooth(1.06, 1.65, age) * 0.53 + smooth(3.08, 4.18, age) * 0.47;
    const kick = smooth(3.45, 4, age) * (1 - smooth(4, 4.57, age));
    const lift = rise - fall * fall + kick * 0.25 + 0.045 * Math.sin(age * 7) * this.opening * (1 - smooth(3, 3.8, age));
    const tilt = 0.58 * smooth(0.1, 0.82, age) * (1 - smooth(0.82, 1.52, age)) - kick * 0.23;
    const c = Math.cos(tilt);
    const s = Math.sin(tilt);
    for (let i = cursor * MOB_FLOATS; i < end * MOB_FLOATS; i += MOB_FLOATS) {
      const x = mobs.data[i + 4];
      const y = mobs.data[i + 5];
      mobs.data[i + 3] += lift * height;
      mobs.data[i + 4] = c * x - s * y;
      mobs.data[i + 5] = s * x + c * y;
      mobs.data[i + 15] += tilt;
    }
    const t = (age - (age < 3 ? 0.61 : 3.54)) / 0.72;
    if (t < 0 || t > 1 || end + 12 > MOB_PART_LIMIT) return end;
    const pose = new LakePose(mobs, end, lake, height / (37 * MOB_PX)).at(...skatePosition(this.skateTime, lake));
    for (let i = 0; i < 12; i++) {
      const angle = i * 2.4;
      const r = 4 + t * (14 + i);
      pose.draw(spray, r * Math.cos(angle), t * (49 + 2 * i - 72 * t), r * Math.sin(angle), angle, t * 3);
    }
    return pose.cursor;
  }

  advance(dt: number) {
    this.time += dt;
    this.skateTime += dt * (1 - smooth(0, 0.36, this.age) + smooth(4.7, freezeTime, this.age));
  }
}
