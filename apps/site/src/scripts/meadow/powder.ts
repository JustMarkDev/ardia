import { driftBase, driftWidth } from "./drift.ts";
import { lakeDistance, type Lake } from "./lake.ts";
import { transformPoint, type Mat4, type Vec3 } from "./matrix.ts";
import { meadowHeight, MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, type Mobs } from "./mobs.ts";

export const powderLimit = 128;
export interface SnowView {
  width: number;
  height: number;
  scale: number;
  view: Mat4;
  inverse: Mat4;
  eye: Vec3;
  project: (x: number, y: number, z: number) => { x: number; y: number } | null;
  lake: Lake | null;
  bay: Lake | null;
}
type Surface = "adult" | "chick" | "walker" | "deer" | "seal" | "floe" | "gift" | `fir${number}` | "hat" | `bank${number}`;

interface Load {
  part: number;
  x: number;
  y: number;
  z: number;
  radius: number;
  mass: number;
  shake: number;
}

interface Clump {
  x: number;
  y: number;
  z: number;
  vx: number;
  vy: number;
  vz: number;
  gravity: number;
  size: number;
  spin: number;
  life: number;
  loose: boolean;
}

function crown(d: Float32Array, s: Load) {
  const i = s.part * MOB_FLOATS;
  const yaw = d[i + 2];
  const pan = yaw + d[i + 7];
  const pitch = d[i + 11];
  const roll = d[i + 15];
  const top = d[i + 9] + d[i + 13] / 2;
  const x = Math.cos(roll) * d[i + 8] - Math.sin(roll) * top;
  const y = Math.sin(roll) * d[i + 8] + Math.cos(roll) * top;
  const z = Math.sin(pitch) * y + Math.cos(pitch) * d[i + 10];
  s.x = d[i] + MOB_PX * (Math.cos(yaw) * d[i + 4] + Math.sin(yaw) * d[i + 6] + Math.cos(pan) * x + Math.sin(pan) * z);
  s.z = d[i + 1] + MOB_PX * (Math.cos(yaw) * d[i + 6] - Math.sin(yaw) * d[i + 4] + Math.cos(pan) * z - Math.sin(pan) * x);
  s.y = meadowHeight(d[i], d[i + 1]) - 0.02 + d[i + 3] + MOB_PX * (d[i + 5] + Math.cos(pitch) * y - Math.sin(pitch) * d[i + 10]);
  s.radius = MOB_PX * Math.min(d[i + 12], d[i + 14]) * 0.58;
}

function shake(s?: Load) {
  if (!s || s.shake < 0 || s.shake >= 0.78) return 0;
  const t = s.shake / 0.78;
  return Math.sin(t * Math.PI * 6) * Math.sin(t * Math.PI);
}

export class Powder {
  private readonly loads = new Map<Surface, Load>();
  private readonly pieces: Clump[] = [];
  private readonly random: () => number;
  private dt = 0;
  spill = "";

  constructor(random: () => number) {
    this.random = random;
  }

  begin(mobs: Mobs, dt: number) {
    this.dt = dt;
    for (const s of this.loads.values()) {
      s.part = -1;
      s.shake += dt;
    }
    mobs.setSnowShake(shake(this.loads.get("adult")), shake(this.loads.get("chick")), shake(this.loads.get("walker")));
  }

  surface(key: Surface, part: number, shed = false) {
    if (part < 0) return;
    let s = this.loads.get(key);
    if (!s) {
      s = { part, x: 0, y: 0, z: 0, radius: 0, mass: 0, shake: Infinity };
      this.loads.set(key, s);
    }
    if (shed) {
      if (s.mass > 0.08) this.scatter(s);
      s.mass = 0;
      return;
    }
    s.part = part;
  }

  coat(mobs: Mobs, cursor: number, intensity: number) {
    const d = mobs.data;
    const parts = cursor;
    for (const [key, s] of this.loads) {
      if (s.part < 0 || s.part >= parts) {
        this.loads.delete(key);
        continue;
      }
      crown(d, s);
      const bird = key === "adult" || key === "chick" || key === "walker";
      if (s.shake > 1) {
        const rate = key === "chick" ? 0.007 : key === "adult" ? 0.005 : 0.003;
        s.mass = Math.min(1, s.mass + this.dt * intensity * rate);
        if (bird && s.mass >= 1) s.shake = -0.44;
      }
      if (s.shake >= 0.17 && s.shake < 1 && s.mass > 0) {
        this.scatter(s);
        s.mass = 0;
      }
      if (s.mass < 0.045) continue;
      const i = s.part * MOB_FLOATS;
      const height = Math.min(0.048, s.radius * (bird ? 0.68 : 0.28)) * s.mass / MOB_PX;
      for (let layer = 0; layer < (bird ? 2 : 1) && cursor < MOB_PART_LIMIT; layer++) {
        const j = cursor++ * MOB_FLOATS;
        d.copyWithin(j, i, i + MOB_FLOATS);
        d[j + 8] += layer * 0.12 * d[i + 12];
        d[j + 9] += d[i + 13] / 2 + (layer ? 0.8 : 0.29) * height;
        d[j + 12] *= layer ? 0.58 : 1.04;
        d[j + 13] = height * (layer ? 0.49 : 0.74);
        d[j + 14] *= layer ? 0.73 : 1.03;
        d[j + 16] = layer ? 1 : 0.86;
        d[j + 17] = layer ? 0.98 : 0.91;
        d[j + 18] = 1;
        d[j + 20] = d[j + 22] = d[j + 23] = 0;
      }
    }
    return cursor;
  }

  catch(x: number, z: number, from: number, to: number, size: number, heavy: boolean) {
    if (from <= to) return false;
    let hit: Load | undefined;
    for (const s of this.loads.values()) {
      if (s.shake < 1 || to > s.y || from < s.y || (hit && hit.y > s.y)) continue;
      if ((x - s.x) ** 2 + (z - s.z) ** 2 <= (s.radius + size / 2) ** 2) hit = s;
    }
    if (!hit) return false;
    hit.mass = Math.min(1, hit.mass + (heavy ? 1 : Math.min(0.13, size * 0.4 / hit.radius)));
    return true;
  }

  drop(x: number, y: number, amount: number, focal: number, camera: SnowView) {
    const { width, height, eye, inverse, project } = camera;
    let receiver: Load | undefined;
    let distance = 48;
    for (const s of this.loads.values()) {
      const p = project(s.x, s.y, s.z);
      if (!p || p.y <= y || s.shake < 1) continue;
      const gap = Math.abs(p.x - x);
      if (gap < distance) {
        receiver = s;
        distance = gap;
      }
    }
    const ray = transformPoint(inverse, 2 * x / width - 1, 1 - 2 * y / height, -1);
    for (let i = 0; i < amount && this.pieces.length < powderLimit; i++) {
      const near = i === 0 ? receiver : undefined;
      const z = near ? near.z : 1.7 + this.random() * 3;
      const t = (z - eye[2]) / (ray[2] - eye[2]);
      const unit = (z - eye[2]) / focal;
      const start = eye[0] + t * (ray[0] - eye[0]);
      const top = eye[1] + t * (ray[1] - eye[1]);
      const gravity = 810 * unit;
      const flight = near ? Math.sqrt(Math.max(0.02, 2 * (top - near.y) / gravity)) : 0;
      this.pieces.push({
        x: start, y: top, z,
        vx: near ? (near.x - start) / flight : (this.random() - 0.42) * 98 * unit,
        vy: near ? 0 : this.random() * 48 * unit,
        vz: 0, gravity, size: unit * (i === 0 ? 15 : 4 + this.random() * 7),
        spin: this.random() * 6, life: 2, loose: false,
      });
    }
  }

  private scatter(s: Pick<Load, "x" | "y" | "z" | "radius">, count = 10) {
    const unit = s.radius;
    for (let i = 0; i < count && this.pieces.length < powderLimit; i++) {
      const side = i % 2 ? 1 : -1;
      this.pieces.push({
        x: s.x + side * unit * this.random(), y: s.y, z: s.z,
        vx: side * unit * (2 + this.random() * 4), vy: unit * (2 + this.random() * 5),
        vz: unit * (this.random() - 0.7) * 5, gravity: unit * 41,
        size: unit * (0.21 + this.random() * 0.52), spin: this.random() * 6, life: 0.86, loose: true,
      });
    }
  }

  step(dt: number, data: Float32Array, cursor: number, focal: number, camera: SnowView, left: number, top: number, span: number, trayHeight: number) {
    const { lake, bay, project, scale } = camera;
    this.spill = "";
    for (let i = this.pieces.length - 1; i >= 0; i--) {
      const p = this.pieces[i];
      const from = p.y;
      p.life -= dt;
      p.x += dt * p.vx;
      p.z += dt * p.vz;
      p.y += dt * (p.vy - dt * p.gravity / 2);
      p.vy -= dt * p.gravity;
      if (!p.loose && this.catch(p.x, p.z, from, p.y, p.size, true)) p.life = 0;
      if (p.life <= 0 || p.z < 0.25) {
        this.pieces[i] = this.pieces[this.pieces.length - 1];
        this.pieces.pop();
        continue;
      }
      const ice = lake && lakeDistance(lake, p.x, p.z) < 1;
      const water = bay && lakeDistance(bay, p.x, p.z) < 1;
      const floor = ice ? lake.y + Math.max(0, p.z - lake.z - lake.rz / 2) * (lake.incline ?? 0) : water ? bay.y : meadowHeight(p.x, p.z);
      if (p.y < floor + p.size * 0.25 && p.vy < 0) {
        p.y = floor + p.size * 0.25;
        if (!p.loose && p.size * focal / p.z > 10) {
          this.scatter({ x: p.x, y: p.y, z: p.z, radius: p.size * 0.55 }, water ? 3 : 5);
        }
        p.life = Math.min(p.life, water ? 0.09 : 0.32);
        p.vx *= Math.exp(-dt * (ice ? 4 : 66));
        p.vy *= p.loose ? 0 : -0.16;
        p.loose = true;
      }
      p.spin += dt * (p.vx > 0 ? 5 : -5);
      const diameter = Math.min(26, p.size * focal / p.z);
      if (!p.loose && span > 0) {
        const at = project(p.x, p.y, p.z);
        if (at && at.y <= top + trayHeight) {
          const x = Math.round((at.x - left) * driftWidth / span);
          const y = Math.round(at.y - top + driftBase);
          const r = Math.round(diameter * 0.37);
          const h = Math.max(1, Math.round(r * (0.7 + 0.18 * Math.sin(p.spin))));
          this.spill += `M${x - r} ${y}q0 ${-h} ${r} ${-h}q${r} -1 ${r} ${h}q0 ${h} ${-r} ${h}q${-r} 1 ${-r} ${-h}Z`;
          continue;
        }
      }
      data[cursor++] = p.x;
      data[cursor++] = p.y;
      data[cursor++] = p.z;
      data[cursor++] = diameter * scale;
      data[cursor++] = p.spin;
      data[cursor++] = 0;
      data[cursor++] = 0;
      data[cursor++] = Math.min(1, p.life * 5);
      data[cursor++] = 4;
    }
    return cursor;
  }
}
