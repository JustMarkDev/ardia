import { driftBase, SnowDrift } from "./drift.ts";
import { CAMERA_HEIGHT, type Framing } from "./layout.ts";
import { Powder, powderLimit, type SnowView } from "./powder.ts";
import { PARTICLE_STRIDE } from "./particles.ts";

interface Flake {
  x: number;
  y: number;
  z: number;
  vx: number;
  vy: number;
  phase: number;
  size: number;
  speed: number;
  screenX: number;
  screenY: number;
  pixel: number;
}

const maxIntensity = 10;
const maxDensity = 120;

export class Snowfall {
  readonly data = new Float32Array((maxDensity * maxIntensity + powderLimit) * PARTICLE_STRIDE / 4);
  readonly drift = new SnowDrift();
  private readonly field: Flake[] = [];
  private time = 0;
  private lastX = 0;
  private lastY = 0;
  private lastMove = -Infinity;
  private left = 0;
  private top = 0;
  private span = 0;
  private trayHeight = 0;
  intensity = 0;

  readonly powder: Powder;
  private readonly random: () => number;

  constructor(random = Math.random) {
    this.random = random;
    this.powder = new Powder(random);
  }

  ledge(left: number, top: number, width: number, trayHeight: number) {
    this.trayHeight = trayHeight;
    this.left = left;
    this.top = top + driftBase;
    this.span = width;
  }

  stir(x: number, y: number, now: number) {
    const dx = x - this.lastX;
    const dy = y - this.lastY;
    const gap = now - this.lastMove;
    this.lastX = x;
    this.lastY = y;
    this.lastMove = now;
    if (gap >= 100) return;
    const distance = Math.hypot(dx, dy);
    const carry = Math.min(9, 320 / Math.max(distance, 1));
    for (const f of this.field) {
      const px = f.screenX - x;
      const py = f.screenY - y;
      const r = Math.hypot(px, py);
      if (r >= 105) continue;
      const force = (1 - r / 105) ** 2 * Math.min(1, 4 / f.z);
      const push = Math.min(150, distance * 6) / Math.max(r, 1);
      f.vx += ((px * push + dx * carry) * f.pixel - f.vx * 0.45) * force;
      f.vy += ((py * push + dy * carry) * f.pixel - f.vy * 0.45) * force;
    }
  }

  step(dt: number, framing: Framing, camera: SnowView) {
    const { view, width, height, scale } = camera;
    const count = Math.round(Math.min(maxDensity, Math.max(22, width * height / 14500)) * Math.min(maxIntensity, Math.max(0, this.intensity)));
    if (count < this.field.length) this.field.length = count;
    const half = framing.verticalFov / 2;
    const slope = Math.tan(half) * width / height * 1.21;
    const rise = Math.tan(framing.pitch + half) + 0.06;
    const focal = 0.5 * height / Math.tan(half);
    while (this.field.length < count) {
      const z = 1.35 * 22 ** this.random();
      this.field.push({
        x: (this.random() * 2 - 1) * (slope * z + 0.24),
        y: this.random() * (CAMERA_HEIGHT + rise * z + 0.3) - 0.3,
        z, vx: 0, vy: 0, phase: this.random() * Math.PI * 2,
        size: 0.008 + 0.012 * this.random(),
        speed: 0.26 + this.random() * 0.21,
        screenX: 0, screenY: Infinity, pixel: 0,
      });
    }
    this.time += dt;
    const damping = Math.exp(-3.2 * dt);
    const wind = 0.07 + 0.095 * Math.sin(this.time * 0.62);
    let cursor = 0;
    for (const f of this.field) {
      const span = slope * f.z + 0.24;
      const gust = Math.sin(this.time * 1.3 + 0.7 * f.x + f.z * 0.4);
      const flutter = f.phase + this.time * (1.1 + f.speed * 2);
      f.vx *= damping;
      f.vy *= damping;
      f.x += dt * (wind + 0.064 * gust + 0.052 * Math.sin(flutter) + f.vx);
      const previousY = f.y;
      f.y -= dt * (f.speed * (0.76 + this.intensity * 0.035) + 0.03 * Math.cos(flutter) + f.vy);
      if (f.x < -span || f.x > span) f.x = ((f.x / span + 3) % 2 - 1) * span;
      const depth = view[3] * f.x + view[7] * f.y + view[11] * f.z + view[15];
      const from = f.screenY;
      f.pixel = depth / focal;
      f.screenX = width * (0.5 + 0.5 * (view[0] * f.x + view[4] * f.y + view[8] * f.z + view[12]) / depth);
      f.screenY = height * (0.5 - 0.5 * (view[1] * f.x + view[5] * f.y + view[9] * f.z + view[13]) / depth);
      const diameter = Math.min(11, 2.4 + f.size / f.pixel);
      const landed = this.span > 0 && f.z < 5 && this.drift.land((f.screenX - this.left) / this.span, from - this.top, f.screenY - this.top, diameter * 0.32);
      const caught = !landed && f.y < 1.1 && this.powder.catch(f.x, f.z, previousY, f.y, f.size, false);
      if (landed || caught || f.y < -0.3 || f.screenY > height + 12) {
        f.y = CAMERA_HEIGHT + rise * f.z;
        f.x = (this.random() * 2 - 1) * span;
        f.screenY = Infinity;
        f.vx = f.vy = 0;
        continue;
      }
      if (f.screenY < -12 || f.screenX < -12 || f.screenX > width + 12) continue;
      this.data[cursor++] = f.x;
      this.data[cursor++] = f.y;
      this.data[cursor++] = f.z;
      this.data[cursor++] = Math.max(2, diameter * scale);
      this.data[cursor++] = flutter;
      this.data[cursor++] = gust;
      this.data[cursor++] = Math.min(1, 1.6 / f.z);
      this.data[cursor++] = (0.84 + 0.12 * Math.cos(flutter)) / (1 + 0.045 * f.z);
      this.data[cursor++] = 3;
    }
    this.drift.step(dt, (fraction, rise, amount) => {
      this.powder.drop(this.left + this.span * fraction, this.top - rise, amount, focal, camera);
    });
    cursor = this.powder.step(dt, this.data, cursor, focal, camera, this.left, this.top, this.span, this.trayHeight);
    return cursor * 4 / PARTICLE_STRIDE;
  }
}
