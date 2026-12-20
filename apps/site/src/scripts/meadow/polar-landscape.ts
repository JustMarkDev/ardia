import type { GiftButtons } from "./gift-buttons.ts";
import { SantaDelivery } from "./sleigh.ts";
import type { Powder } from "./powder.ts";
import { LakePose, piece } from "./lake-pose.ts";
import type { Lake } from "./lake.ts";
import { CAMERA_HEIGHT, type Framing } from "./layout.ts";
import { type KeepOut, MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, type Mobs } from "./mobs.ts";

const snow = "#fff7f1";
const fronts = ["#87b4d1", "#a2d2e6", "#90c5de", "#afd8e9"];
const spurs = [
  [0.784, 0.042, 0.016, -0.22],
  [0.817, 0.046, 0.024, 0.13],
  [0.845, 0.029, 0.038, -0.32],
  [0.87, 0.041, 0.033, 0.14],
  [0.902, 0.045, 0.052, -0.19],
  [0.929, 0.023, 0.045, 0.16],
  [0.952, 0.04, 0.071, -0.21],
  [0.978, 0.033, 0.059, 0.22],
  [1.009, 0.049, 0.082, -0.17],
];
const rocks = [
  [0.002, 0.969, 0.092, 0.079, -0.18],
  [0.041, 0.961, 0.069, 0.055, 0.27],
  [0.066, 0.973, 0.055, 0.032, -0.34],
  [0.102, 0.96, 0.032, 0.019, 0.21],
];
const knitted = "#ac3142";
const snowman = [
  piece([11, 9, 10], [0, 4, 0], "#e4effd"),
  piece([9, 11, 8], [0, 4, 0], snow),
  piece([8, 7, 8], [0, 12, 0], snow),
  piece([9, 2, 9], [0, 8.9, 0], "#237985"),
  piece([2, 5, 1], [2, 7, -4.9], "#318893"),
  piece([1.6, 1.4, 3.4], [0, 11.4, -5], "#f08c2a"),
  piece([1.2, 1.5, 0.6], [2, 13, -4], "#28314c"),
  piece([1.2, 1.5, 0.6], [-2, 13, -4], "#28314c"),
];
const cap = [
  piece([9, 2, 9], [0, 0, 0], knitted),
  piece([7, 3, 7], [0, 2, 0], "#d2424a"),
  piece([3, 3, 3], [0, 4.5, 0], snow),
];
const twig = [piece([1, 6.5, 1], [0, 0, 0], "#593f38")];

const plumage = "#394661";
const body = [piece([2.6, 2, 8], [0, 0, 0], plumage)];
const wings = [-1, 1].map((sign) => ({
  sign,
  arm: [piece([7, 1.6, 3.3], [sign * 3.5, 0, 0], plumage)],
  tip: [piece([6.5, 1.2, 2.2], [sign * 3.1, 0, 0.45], "#27344d")],
}));

const altitudes = [0, 17, -11];
const birdParts = wings.reduce((total, wing) => total + wing.arm.length + wing.tip.length, body.length);

type Outcrop = { root: Lake; yaw: number; pitch: number; roll: number; parts: ReturnType<typeof piece>[] };

export class PolarLandscape {
  private readonly ledges: number[] = [];
  private hat = -1;
  private readonly outcrops: Outcrop[] = [];
  private readonly flock: Lake;
  private readonly delivery?: SantaDelivery;
  private readonly bank?: Lake;
  private readonly count: number;
  private terrain?: Float32Array;

  constructor(mobs: Mobs, width: number, height: number, framing: Framing, christmas = false, downloads: KeepOut[] = []) {
    if (christmas) this.delivery = new SantaDelivery(mobs, width, height, downloads);
    const phone = width / height < 0.9 || width < 700;
    const tangent = Math.tan(framing.verticalFov / 2);
    const horizon = 0.5 + Math.tan(framing.pitch) / (2 * tangent);
    for (const [i, [x, span, rise, yaw]] of spurs.entries()) {
      const foot = horizon + 0.03 + 0.0026 * i;
      const anchor = mobs.groundPoint(x * width, foot * height);
      if (!anchor || anchor.z >= 55) continue;
      const w = span * width;
      const h = rise * height * (phone ? 0.63 : 1);
      const d = Math.min(w, h * 1.5);
      const notch = i % 2 ? -1 : 1;
      this.outcrops.push({
        root: { ...anchor, rx: 0, rz: 0 },
        yaw,
        pitch: yaw * 0.38,
        roll: -0.08 + notch * 0.11,
        parts: [
          piece([w * 1.22, h * 0.83, d], [0, h * 0.19, 0], "#699abd"),
          piece([w, h * 0.95, d * 0.94], [0, h * 0.42, 0], fronts[i % 4]),
          piece([w * 1.03, h * 0.15, d], [0, h * 0.92, 0], snow),
          piece([w * 0.49, h * 0.79, d * 0.53], [notch * w * 0.29, h * 0.24, -d * 0.43], fronts[(i + 1) % 4]),
          piece([w * 0.52, h * 0.1, d * 0.56], [notch * w * 0.29, h * 0.65, -d * 0.43], "#e8f3ff"),
        ],
      });
    }
    if (!phone) {
      for (const [x, y, span, rise, yaw] of rocks) {
        const anchor = mobs.groundPoint(x * width, y * height);
        if (!anchor) continue;
        const w = span * height;
        const h = rise * height;
        this.outcrops.push({
          root: { ...anchor, rx: 0, rz: 0 },
          yaw,
          pitch: 0.07,
          roll: yaw * 0.55,
          parts: [
            piece([w, h, w * 0.79], [0, h * 0.19, 0], "#4a5877"),
            piece([w * 0.81, h * 0.65, w * 0.68], [0, h * 0.51, 0], "#69789a"),
            piece([w * 0.91, h * 0.24, w * 0.77], [0, h * 0.87, 0], snow),
            piece([w * 0.43, h * 0.18, w * 0.22], [w * 0.22, h * 0.75, -w * 0.34], "#e3eaff"),
          ],
        });
      }
    }
    const bank = mobs.groundPoint(width * (phone ? 0.54 : 0.68), (horizon + 0.052) * height);
    if (bank) {
      this.bank = { ...bank, rx: 0, rz: 0, unit: bank.unit * Math.min(height / 590, width / 340) };
    }
    const depth = 13;
    const unit = (2 * tangent * depth) / height;
    const altitude = (0.5 - (phone ? 0.44 : 0.37)) * unit * height;
    this.flock = {
      x: width * 0.23 * unit,
      y: CAMERA_HEIGHT + depth * Math.sin(framing.pitch) + altitude * Math.cos(framing.pitch),
      z: depth * Math.cos(framing.pitch) - altitude * Math.sin(framing.pitch),
      rx: width * 0.14 * unit,
      rz: depth * 0.09,
      unit: unit * Math.min(height / 600, width / 420),
    };
    this.count = this.outcrops.reduce((count, group) => count + group.parts.length, this.delivery?.capacity ?? altitudes.length * birdParts)
      + (this.bank ? snowman.length + cap.length + 2 * twig.length : 0);
  }

  draw(mobs: Mobs, cursor: number, time: number, powder?: Powder, reduced = false, gifts?: Pick<GiftButtons, "place">) {
    if (cursor + this.count > MOB_PART_LIMIT) return cursor;
    const base = cursor;
    if (this.terrain) {
      mobs.data.set(this.terrain, cursor * MOB_FLOATS);
      cursor += this.terrain.length / MOB_FLOATS;
    } else {
      const start = cursor;
      for (const { root, yaw, pitch, roll, parts } of this.outcrops) {
        const pose = new LakePose(mobs, cursor, root, root.unit / MOB_PX);
        this.ledges.push(cursor - base + 2);
        pose.at(0, 0, yaw).draw(parts, 0, 0, 0, 0, pitch, roll);
        cursor = pose.cursor;
      }
      if (this.bank) {
        const pose = new LakePose(mobs, cursor, this.bank, this.bank.unit / MOB_PX).at(0, 0, 0.38);
        pose.draw(snowman, 0, 0, 0);
        this.hat = pose.cursor - base + 1;
        pose.draw(cap, 0, 15.5, 0, 0, 0, -0.18);
        pose.draw(twig, 7, 8, 0, 0, 0, -0.72);
        pose.draw(twig, -7, 7, 0, 0, 0, 1.12);
        cursor = pose.cursor;
      }
      this.terrain = mobs.data.slice(start * MOB_FLOATS, cursor * MOB_FLOATS);
      this.outcrops.length = 0;
    }
    if (powder) {
      for (let i = 0; i < this.ledges.length; i++) powder.surface(`bank${i}`, base + this.ledges[i]);
      if (this.hat >= 0) powder.surface("hat", base + this.hat);
    }
    if (this.delivery) return this.delivery.draw(mobs, cursor, time, reduced, gifts);
    for (let i = 0; i < altitudes.length; i++) {
      const phase = 0.24 * time - 0.32 * i;
      const flap = Math.sin(time * 5.8 - i) * Math.max(0, Math.cos(time * 0.95 - i)) ** 4;
      const bank = 0.36 * Math.sin(phase);
      const rise = altitudes[i] + 7 * Math.sin(phase * 2 + i);
      const pose = new LakePose(mobs, cursor, this.flock, (this.flock.unit * (1 - 0.15 * i)) / MOB_PX);
      pose.at(Math.sin(phase), Math.cos(phase), -0.78 * Math.cos(phase));
      pose.draw(body, 0, rise, 0, 0, 0, bank);
      for (const { sign, arm, tip } of wings) {
        const roll = bank + sign * (0.29 + 0.48 * flap);
        pose.draw(arm, 0, rise, 0, 0, 0, roll);
        pose.draw(tip, sign * 7 * Math.cos(roll), rise + sign * 7 * Math.sin(roll), 0, 0, 0, roll - sign * 0.45);
      }
      cursor = pose.cursor;
    }
    return cursor;
  }
}
