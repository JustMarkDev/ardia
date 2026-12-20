import type { GiftButtons } from "./gift-buttons.ts";
import { LakePose, piece } from "./lake-pose.ts";
import { deliveryBaseline, type Lake } from "./lake.ts";
import { type KeepOut, meadowHeight, MOB_CONTACTS, MOB_FLOATS, MOB_PX, type Mobs } from "./mobs.ts";

const velvet = "#c31d31";
const coat = "#ed3030";
const snow = "#fff6df";
const gold = "#ffb53a";
const leather = "#412031";
const chestnut = "#96512b";
const sleigh = [
  piece([21, 5, 11], [-14, -3, 0], velvet, 0.14),
  piece([23, 1.3, 11.6], [-14, -0.4, 0], gold, 0.34),
  piece([3, 9, 11], [-24, 0, 0], velvet, 0.12),
  piece([4, 1.4, 11.6], [-24, 4.5, 0], gold, 0.34),
  piece([3, 5, 11], [-3, -0.6, 0], velvet, 0.12),
  piece([4, 1.4, 11.6], [-3, 2, 0], gold, 0.34),
  piece([7, 6, 8], [-20, 3, 0], "#11755f", 0.12),
  piece([1.8, 7, 8.3], [-20, 3, 0], gold, 0.2),
  piece([10, 9, 9], [-11, 4, 0], coat, 0.17),
  piece([10.5, 2, 9.4], [-11, 2, 0], leather),
  piece([8, 7, 8], [-10, 10, 0], "#ffae79", 0.13),
  piece([4.2, 6.4, 9.5], [-7, 7.9, 0], snow, 0.18),
  piece([3.5, 4.2, 7], [-5, 5.9, 0], snow, 0.18),
  piece([2.6, 2.3, 3], [-5, 10, 0], "#f69564", 0.16),
  piece([10.5, 1.8, 10], [-10, 13.6, 0], snow, 0.2),
  piece([9.2, 3.4, 9], [-10.8, 16, 0], coat, 0.18),
  piece([6.5, 3.6, 6], [-13.9, 18.2, 0], coat, 0.18),
  piece([3.8, 3.8, 3.8], [-17.9, 17.1, 0], snow, 0.2),
];
const reindeer = [
  piece([13, 6.8, 6], [0, 0, 0], chestnut, 0.07),
  piece([3, 3, 3], [-7, 1.8, 0], snow, 0.07),
  piece([4.8, 8, 5.6], [5, 3, 0], chestnut, 0.07),
  piece([6, 1.7, 6.4], [5, 4, 0], coat, 0.26),
  piece([2.3, 2.3, 2.3], [8, 3, 0], gold, 0.6),
  piece([7, 6, 6], [7, 8, 0], "#b36433", 0.07),
  piece([4.6, 3, 4.5], [11, 7, 0], "#edab74", 0.07),
  piece([3, 3, 3], [13.5, 7.5, 0], "#ff1625", 1.4),
];
for (const side of [-1, 1]) {
  sleigh.push(
    piece([26, 1.4, 1.5], [-13, -8.3, side * 4], gold, 0.36),
    piece([2, 4.6, 1.5], [-21, -6.5, side * 4], gold, 0.3),
    piece([2, 4.6, 1.5], [-7, -6.5, side * 4], gold, 0.3),
    piece([1.6, 3.5, 1.5], [0, -7.3, side * 4], gold, 0.36),
    piece([1.5, 1.4, 1], [-7.7, 11.4, side * 4], leather),
  );
  reindeer.push(
    piece([1.5, 1.6, 1.2], [8.8, 8.9, side * 3], leather),
    piece([1.6, 5, 1.6], [5, 12, side * 1.9], leather),
    piece([6, 1.7, 1.6], [3, 14, side * 2.6], leather),
    piece([1.6, 4.2, 1.6], [0.7, 15.4, side * 2.6], leather),
    piece([1.5, 3, 1.6], [4, 15.3, side * 2.6], leather),
  );
}
const arm = [
  piece([6, 3, 3], [3, 0, 0], coat, 0.16),
  piece([2, 3.6, 3.4], [6.2, 0, 0], snow, 0.13),
  piece([2.6, 2.8, 2.8], [8.2, 0, 0], leather),
];
const hoof = [
  piece([1.9, 6, 1.9], [0, -3, 0], chestnut, 0.05),
  piece([2.3, 2.1, 2.2], [0, -6.6, 0], leather),
];
const reins = [piece([0.9, 1, 0.9], [0, 0, 0], gold, 0.26)];
const powder = [piece([1.8, 1.4, 1.8], [0, 0, 0], snow, 0.17)];
const sprayCount = 8;
const penguin = [
  piece([6, 8, 5], [0, 4, 0], "#212337"),
  piece([4.5, 5, 1], [0, 3, -2.5], snow, 0.2),
  piece([2, 1.3, 2], [0, 6, -3], gold, 0.28),
];
for (const side of [-1, 1]) {
  penguin.push(piece([1, 1, 1], [side * 1.6, 7, -2.5], snow, 0.3));
  penguin.push(piece([1.5, 4, 2], [side * 3.5, 3.8, 0], "#212337"));
}
const tree = [
  piece([2, 2, 2], [0, 1, 0], chestnut),
  piece([9, 2.6, 6], [0, 3, 0], "#116558", 0.2),
  piece([7, 2.5, 5], [0, 5, 0], "#188469", 0.25),
  piece([4, 2.5, 3], [0, 7, 0], "#279978", 0.25),
  piece([1.6, 4, 1.6], [0, 10, 0], gold, 0.85),
  piece([4, 1.6, 1.6], [0, 10, 0], gold, 0.85),
];
const cane = [
  piece([2.5, 9, 2.5], [0, 4.5, 0], snow, 0.2),
  piece([2.6, 2, 2.6], [0, 2, 0], coat, 0.3),
  piece([2.6, 2, 2.6], [0, 6, 0], coat, 0.3),
  piece([5, 2.5, 2.5], [2, 9, 0], coat, 0.3),
  piece([2.5, 3, 2.5], [4.5, 7.5, 0], snow, 0.2),
];
const gifts = [
  { name: "green", toy: tree, color: "#168663", ribbon: gold, size: 8.5, x: 38, z: 2 },
  { name: "red", toy: penguin, color: "#d52639", ribbon: snow, size: 7, x: 22, z: -12 },
  { name: "gold", toy: cane, color: "#f19a21", ribbon: velvet, size: 5.8, x: 54, z: -3 },
].map(({ color, ribbon, size, ...gift }) => {
  const base = [
    piece([size, size, size], [0, 0, 0], color, 0.18),
    piece([1.7, size + 0.6, size + 1], [0, 0.2, 0], ribbon, 0.27),
    piece([size + 1, size + 0.6, 1.7], [0, 0.2, 0], ribbon, 0.27),
  ];
  const lid = [
    piece([size + 0.8, 1.7, size + 0.8], [0, 0, -size / 2], color, 0.24),
    piece([3.4, 1.8, 2.5], [0, 1.8, -size / 2], ribbon, 0.3),
  ];
  return { ...gift, size, base, lid };
});

function smooth(t: number) {
  const u = Math.max(0, Math.min(1, t));
  return u * u * (3 - 2 * u);
}

function shadow(mobs: Mobs, x: number, z: number, radius: number, opacity: number) {
  if (opacity <= 0 || mobs.contactCount === MOB_CONTACTS) return;
  mobs.contacts.set([x, z, radius, opacity], mobs.contactCount++ * 4);
}

export class SantaDelivery {
  readonly capacity = sleigh.length + reindeer.length + 4 * hoof.length + 2 * (reins.length + arm.length)
    + gifts.reduce((sum, gift) => sum + gift.base.length + gift.lid.length + gift.toy.length, sprayCount);
  private readonly landing: Lake;
  private readonly span: number;
  private readonly approach: number;
  private readonly departure: number;
  private readonly stop: number;
  private readonly compact: boolean;

  constructor(mobs: Mobs, width: number, height: number, downloads: KeepOut[] = []) {
    const compact = width <= 820;
    this.compact = compact;
    this.stop = compact ? 0.378 : 0.558;
    const baseline = deliveryBaseline(width, height, downloads);
    const anchor = mobs.groundPoint(width * this.stop, height * baseline);
    const pixels = Math.min(height / 335, width / (compact ? 248 : 395));
    const unit = (anchor?.unit ?? 3 / height) * pixels;
    const z = anchor?.z ?? 3;
    const x = anchor?.x ?? (this.stop - 0.5) * width * unit / pixels;
    this.landing = { x, z, y: meadowHeight(x, z), unit, rx: unit, rz: unit };
    this.span = width / pixels;
    this.approach = height * (baseline - (compact ? 0.34 : 0.3)) / pixels;
    this.departure = height * (baseline - (compact ? 0.41 : 0.59)) / pixels;
  }

  draw(mobs: Mobs, cursor: number, time: number, reduced: boolean, buttons?: Pick<GiftButtons, "place">) {
    const t = reduced ? 9.8 : time % 21;
    const ground = this.landing;
    const { unit } = ground;
    const pose = new LakePose(mobs, cursor, ground, unit / MOB_PX);
    const floor = (x: number, z = 0) => (meadowHeight(ground.x + x * unit, ground.z + z * unit) - ground.y) / unit;
    const arrive = Math.max(0, 1 - t / 7);
    const depart = Math.max(0, (t - 10.3) / 5.8);
    const x = this.span * ((1.19 - this.stop) * arrive ** (this.compact ? 2 : 1.55) - (this.stop + 0.27) * depart ** 1.6);
    if (t < 16.1) {
      const descent = 1 - smooth((t - (this.compact ? 2.3 : 1.6)) / (this.compact ? 3.1 : 3.8));
      const ascent = smooth((t - 11.35) / 3.6);
      const air = ascent + descent;
      const stride = t * Math.PI * 2.4;
      const lift = this.approach * descent + this.departure * ascent + air * (1.6 * Math.sin(2 * t) + 0.35 * Math.sin(stride));
      const running = 1 - smooth((t - 5.4) / 1.6) + smooth((t - 10.3) / 0.85);
      const pitch = 0.22 * (Math.sin(ascent * Math.PI) - Math.sin(descent * Math.PI));
      const rise = floor(x + 14) + 9 + lift;
      const tow = floor(x - 15) + 9.7 + lift + 18 * pitch + air * (1.6 + Math.sin(stride));
      pose.at(x, 0, Math.PI);
      pose.draw(sleigh, 0, rise + 14 * Math.sin(pitch), 0, 0, 0, pitch);
      pose.draw(reindeer, 15, tow, 0);
      const toss = smooth((t - 6.48) / 0.54) - smooth((t - 8.63) / 0.6);
      const hand = toss * (2.48 - 0.42 * Math.sin((t - 7.08) * Math.PI * 2 / 0.66));
      for (const side of [-1, 1]) {
        pose.draw(arm, -11, rise + 5 + 3 * Math.sin(pitch), side * 4.4, 0, 0, pitch + (side > 0 ? hand : 0));
        for (const pair of [-1, 1]) {
          const reach = running * (0.52 * air + 0.65 * Math.cos(stride + side * 0.65 + pair * 0.45));
          pose.draw(hoof, 15 + pair * 4.5, tow - 2.1, side * 2, 0, 0, pair * reach);
        }
        const dy = tow - rise - 1 - 11 * Math.sin(pitch);
        pose.draw(reins, 8.6, tow + 4 - dy / 2, side * 3.6, 0, 0, Math.atan2(dy, 22) - Math.PI / 2, Math.hypot(22, dy));
      }
      const contact = 1 - smooth(lift / 38);
      shadow(mobs, pose.x + 14 * unit, pose.z, 21 * unit, contact);
      shadow(mobs, pose.x - 15 * unit, pose.z, 12 * unit, contact);
      const spray = t < 9 ? t - 5.32 : t - 10.98;
      for (let i = 0; i < sprayCount; i++) {
        const age = (spray - i * 0.047) / 0.64;
        if (age < 0 || age > 1) continue;
        const offset = 22 + age * (13 + i);
        pose.draw(powder, -offset, floor(x + offset) + (25 + 12 * Math.sin(i * 4)) * age * (1 - age), 5 - i * 1.6, 0, 0, age * i);
      }
    }
    for (let i = 0; i < gifts.length; i++) {
      const age = t - 7.08 - i * 0.66;
      if (age < 0) break;
      const gift = gifts[i];
      const flight = Math.min(1, age / 0.84);
      const u = 20 + flight * (gift.x - 20);
      const v = flight * gift.z;
      const hop = Math.max(0, 1 - ((age - 0.98) / 0.14) ** 2);
      const lift = (1 - flight) * (13 + (64 + 6 * i) * flight) + hop * 1.65;
      const fade = 1 - smooth((t - 19 - i * 0.15) / 1.5);
      if (!fade) continue;
      const start = pose.cursor;
      const yaw = i === 0 ? -0.38 : i === 1 ? 0.35 : -0.24;
      const roll = (i % 2 ? 1 : -1) * (flight * (1 - flight) * 3.8 + 0.13 * hop);
      const half = gift.size / 2;
      const y = floor(u, v) + half + lift;
      pose.at(u, v, yaw);
      const open = age >= 1.12 ? buttons?.place(gift.name, pose.x, ground.y + y * unit, pose.z) ?? 0 : 0;
      pose.draw(gift.base, 0, y, 0, 0, 0, roll);
      const hinge = half * 0.8;
      pose.draw(gift.lid, -hinge * Math.sin(roll), y + hinge * Math.cos(roll), half, 0, 2.3 * smooth(open / 0.55), roll);
      if (open > 0.28) {
        const pop = smooth((open - 0.28) / 0.72);
        const rise = pop + 0.5 * Math.sin(Math.PI * pop);
        pose.draw(gift.toy, 0, y + half, 0, -yaw, 0, 0, rise);
      }
      shadow(mobs, pose.x, pose.z, gift.size * 1.4 * unit, fade * (1 - smooth(lift / 12)));
      if (fade < 1) {
        for (let j = start; j < pose.cursor; j++) mobs.data[j * MOB_FLOATS + 19] = fade;
      }
    }
    return pose.cursor;
  }
}
