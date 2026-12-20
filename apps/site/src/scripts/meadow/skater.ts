import type { Powder } from "./powder.ts";
import type { Lake } from "./lake.ts";
import { LakePose, piece } from "./lake-pose.ts";
import { MOB_CONTACTS, MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, type Mobs } from "./mobs.ts";

const fur = "#af5c32";
const cinnamon = "#d28449";
const cream = "#fff0ce";
const velvet = "#653531";
const berry = "#dc2738";
const gold = "#ffbe48";
const body = [
  piece([9, 8.5, 17], [0, 2, 0], fur),
  piece([7.6, 2, 13], [0, -1.8, 0], cream),
  piece([8.5, 9, 7], [0, 4.8, 6.3], cinnamon),
  piece([6.6, 7, 3.2], [0, 3.6, 9.3], cream),
  piece([9.6, 3.2, 8.8], [0, 8, 7], berry, 0.08),
  piece([9.8, 0.8, 9], [0, 7.5, 7], gold),
  piece([3, 2.7, 2], [0, 6, 11.2], gold),
];
const scarf = [
  piece([2, 3.2, 13], [0, 0, -6], berry, 0.08),
  piece([2.2, 3.3, 1.3], [0, 0, -10.4], gold),
  piece([1.8, 2.1, 4.7], [0, 0.5, -13.4], berry, 0.08),
];
const tail = [piece([3.3, 3.6, 5], [0, 0, -1.8], cream)];
const head = [
  piece([9, 8.2, 8.5], [0, 2.4, 1.5], cinnamon),
  piece([7.2, 4.8, 5], [0, 1.1, 7], cream),
  piece([4.6, 3.6, 3.2], [0, 2.4, 10], "#ff2033", 0.55),
];
for (const side of [-1, 1]) {
  head.push(
    piece([1.6, 2.4, 2], [side * 4, 3, 5.2], "#291827"),
    piece([3.8, 2.7, 2.7], [side * 5.6, 4.5, -1.4], fur),
    piece([2.6, 1.3, 1.2], [side * 5.8, 4.5, -0.4], cream),
    piece([2, 5.3, 2], [side * 2.8, 8.3, -0.4], velvet),
    piece([4.5, 2, 7.6], [side * 4.1, 10.1, -2.3], velvet),
    piece([2, 4.2, 2], [side * 5.4, 12.4, -5.1], velvet),
    piece([1.8, 3.2, 1.8], [side * 3, 12.1, 0.6], velvet),
    piece([3.8, 1.8, 1.8], [side * 6.3, 12.6, -5.1], velvet),
    piece([1.8, 3.3, 1.8], [side * 7.4, 13.8, -5.1], velvet),
  );
}
const veil = [
  piece([3.4, 0.8, 0.7], [0, 11.8, -4.6], cream, 0.28),
  piece([0.8, 3.2, 0.7], [0, 10.2, -4.6], "#d1e7ff", 0.18),
];
const bulbs = [piece([2.2, 2.3, 2.2], [0, 11.4, -4.6], gold, 1.6)];
const bell = [
  piece([0.9, 1.9, 0.9], [0, -0.9, 0], gold, 0.35),
  piece([2.6, 2.2, 2.6], [0, -2.3, 0], "#ffac31", 0.58),
  piece([3.4, 0.9, 3.4], [0, -3.4, 0], "#ffdb77", 0.8),
  piece([1.4, 1.3, 1.4], [0, -4.1, 0], "#c26315", 0.24),
];
for (const side of [-1, 1]) {
  for (let i = 1; i <= 2; i++) {
    const x = side * i * 2.75;
    const y = 11.8 + 0.53 * i * i;
    veil.push(
      piece([3.1, 0.9, 0.7], [x, y, -4.6], cream, 0.28),
      piece([0.85, 2.7, 0.7], [x, y - 1.25, -4.6], "#d1e7ff", 0.18),
    );
  }
  bulbs.push(
    piece([2, 2.1, 2], [side * 4.5, 12.9, -4.6], "#ff5049", 1.3),
    piece([2.2, 2.3, 2.2], [side * 3, 13.5, 0.8], "#ffcf76", 1.5),
  );
}
const ornamentCount = veil.length + bulbs.length + 2 * bell.length;
const leg = [piece([2.7, 1, 2.8], [0, -0.5, 0], fur)];
const skate = [
  piece([3.5, 3, 3.7], [0, 2.6, 0], "#42263a"),
  piece([3.5, 2, 5.7], [0, 2, 1], "#42263a"),
  piece([3.6, 1.2, 3.9], [0, 4.1, 0], cream),
  piece([1.1, 1.2, 7.2], [0, 0.6, 1], "#b6eaff", 0.25),
];
const partCount = body.length + head.length + tail.length + scarf.length + 4 * (leg.length + skate.length);
const phrase = 12;
const fullTurn = Math.PI * 2;
const defaultLane = [0.64, 0.55, 0] as const;

export function skatingLane(lake: Lake) {
  return lake.lane ?? defaultLane;
}

function smooth(t: number) {
  const u = Math.max(0, Math.min(1, t));
  return u * u * (3 - 2 * u);
}

function glide(seconds: number) {
  if (seconds < 4.5) return seconds;
  if (seconds > 7.5) return seconds - 2.4;
  const u = Math.max(0, (Math.abs(seconds - 6) - 0.9) / 0.6);
  return 4.8 + Math.sign(seconds - 6) * 0.3 * u ** 3 * (2 - u);
}

function routine(time: number) {
  const lap = Math.floor(time / phrase);
  const seconds = time - lap * phrase;
  const seed = Math.imul(lap + 1, 0x9e3779b1);
  const shift = (seed & 255) / 127.5 - 1;
  const edge = ((seed >>> 8) & 255) / 127.5 - 1;
  const bend = ((seed >>> 16) & 255) / 127.5 - 1;
  const pause = ((seed >>> 24) - 158) / 164;
  const phase = fullTurn * (glide(seconds - pause) + pause) / 9.6;
  const angle = phase + 0.18 * shift * (1 - Math.cos(phase));
  const late = seed > 0;
  const flight = (seconds - (late ? 9 : 1.16) - 0.24 * edge) / 0.33;
  const spins = (edge > 0 ? 1 : -1) * (bend > 0 ? 1 : 2);
  return { beatTime: seconds - pause, angle, edge, bend, late, spins, leap: Math.max(0, 1 - flight * flight) };
}

function lobe(angle: number, edge: number, bend: number, lake: Lake): [number, number] {
  const [rx, rz, center] = skatingLane(lake);
  const x = Math.sin(angle);
  const z = Math.cos(angle);
  const width = 0.85 + 0.1 * edge * x;
  const depth = -1.55 * x * z / (1 + 0.5 * z * z) + 0.35 * bend * x * x;
  return [rx * x * width / (1 + 0.32 * z * z), center + rz * depth];
}

const entry = [
  [0.17, 0.2], [0, 0.23], [-0.17, 0.27], [-0.34, 0.32], [-0.5, 0.3], [-0.65, 0.28],
  [-0.73, 0.19], [-0.71, 0.01], [-0.55, -0.22], [-0.29, -0.49], [0.03, -0.52],
  [0.36, -0.52], [0.65, -0.44], [0.84, -0.3], [0.88, -0.15], [0.75, -0.04],
  [0.56, 0.01], [0.36, 0.03], [0.17, 0], [0.03, 0], [0, 0], [0, 0], [0, 0],
];
const exit = [
  [0, 0], [0, 0], [0, 0], [-0.07, -0.21], [-0.17, -0.23], [-0.42, -0.15],
  [-0.52, 0.19], [-0.21, 0.338], [0, 0], [0.21, -0.338],
];
const openingLength = 24;

function openingPosition(time: number, lake: Lake): [number, number] {
  const [rx, rz, center] = skatingLane(lake);
  if (time >= 10 && time < 20.5) return [0, center];
  const path = time < 10 ? entry : exit;
  const t = 2 * Math.max(0, time < 10 ? time : time - 20.5);
  const i = Math.floor(t);
  const f = t - i;
  const result: [number, number] = [0, 0];
  for (let axis = 0; axis < 2; axis++) {
    result[axis] = ((1 - f) ** 3 * path[i][axis] + (4 - 6 * f * f + 3 * f ** 3) * path[i + 1][axis]
      + (1 + 3 * f + 3 * f * f - 3 * f ** 3) * path[i + 2][axis] + f ** 3 * path[i + 3][axis]) / 6;
  }
  return [result[0] * rx, center + result[1] * rz];
}

export function skatePosition(time: number, lake: Lake): [number, number] {
  if (time < openingLength) return openingPosition(time, lake);
  const { angle, edge, bend } = routine(time - openingLength);
  return lobe(angle, edge, bend, lake);
}

function jumpHeight(time: number) {
  if (time >= openingLength) return routine(time - openingLength).leap;
  return Math.max(0, 1 - ((time - 4.5) / 0.34) ** 2);
}

export function skateTrail(time: number, lake: Lake, out: Float32Array, jump = 0) {
  let [x, z] = skatePosition(time, lake);
  let lifted = jumpHeight(time) > 0 || jump > 0;
  for (let i = 0; i < 6; i++) {
    const then = Math.max(0, time - (i + 1) * 0.2);
    const [u, v] = skatePosition(then, lake);
    const leap = jumpHeight(then);
    const airborne = lifted || leap > 0;
    lifted = leap > 0;
    out[4 * i] = x;
    out[4 * i + 1] = z;
    out[4 * i + 2] = airborne ? x : u;
    out[4 * i + 3] = airborne ? z : v;
    x = u;
    z = v;
  }
}

function skateDirection(time: number, lake: Lake, u: number, v: number, angle: number, edge: number, bend: number) {
  let vx = 0;
  let vz = 0;
  let ax = 0;
  let az = 0;
  for (const sample of [-2, -1, 1, 2]) {
    const [x, z] = skatePosition(time + sample * 0.12, lake);
    const dz = (z - v) * lake.rz;
    const dx = (x - u) * lake.rx + (lake.skew ?? 0) * dz;
    const weight = Math.exp(-0.5 * sample * sample);
    vx += weight * sample * dx;
    vz += weight * sample * dz;
    ax += weight * dx;
    az += weight * dz;
  }
  const speed = Math.hypot(vx, vz);
  if (speed < 1e-6) {
    if (time < openingLength) {
      const dz = exit[3][1] * lake.rz;
      const end = Math.atan2(exit[3][0] * lake.rx + (lake.skew ?? 0) * dz, dz);
      const turn = (end > 0 ? end - fullTurn : end) + Math.PI / 2;
      return { travel: -Math.PI / 2 + turn * smooth((time - 19) / 1.25), bank: 0 };
    }
    const [x, z] = lobe(angle + 0.001, edge, bend, lake);
    vz = (z - v) * lake.rz;
    vx = (x - u) * lake.rx + (lake.skew ?? 0) * vz;
  }
  const bank = Math.atan2(2 * (ax * vz - az * vx), speed * speed + (0.022 * lake.rx) ** 2);
  return { travel: Math.atan2(vx, vz), bank: Math.tanh(3 * bank) };
}

export function drawSkater(mobs: Mobs, cursor: number, lake: Lake, time: number, jump = 0, night = 0, powder?: Powder, falling = false) {
  if (cursor + partCount > MOB_PART_LIMIT) return cursor;
  const opening = time < openingLength;
  const { beatTime, angle, edge, bend, late, spins } = routine(time - openingLength);
  const leap = jumpHeight(time);
  const [u, v] = skatePosition(time, lake);
  const { travel, bank } = skateDirection(time, lake, u, v, angle, edge, bend);
  const scale = (lake.skaterHeight ?? lake.rx * 0.64) / (37 * MOB_PX);
  const spin = smooth((beatTime - 5.38) / 1.6);
  const hold = (a: number, b: number) => smooth((time - a) / 0.5) * (1 - smooth((time - b) / 0.5));
  const curl = opening ? hold(11.4, 13.4) + hold(16.5, 19.9) : Math.sin(Math.PI * spin);
  const wink = opening ? hold(0.3, 1.3) : smooth((beatTime - 4.45) / 0.4) * (1 - smooth((beatTime - 5.2) / 0.35));
  const extension = beatTime - (late ? 1.2 : 8.3);
  const stretch = opening ? hold(9.1, 11.4) + hold(14, 16.5) : smooth(extension / 0.7) * (1 - smooth((extension - 1.3) / 0.8));
  const beat = Math.sin(4 * Math.PI * (opening ? time : beatTime));
  const turns = opening ? -6 * smooth((time - 8.95) / 5.35) - 4 * smooth((time - 12.9) / 4.35)
    - 6 * smooth((time - 16.2) / 4.85) : spins * spin;
  const yaw = travel + fullTurn * turns + wink * beat * 0.32;
  const slide = opening ? 1 - smooth(time / 1.05) + hold(20.6, 22.7) : 0;
  const lift = Math.max(jump, leap);
  const push = (opening ? 1 - hold(8.8, 21) : 1) * Math.sin(6 * angle) * (1 - wink) * (1 - curl) * (1 - stretch);
  const hip = 11.4 - 3.4 * slide + 6 * lift + 0.75 * push * push - 2 * wink * beat * beat - 2.5 * curl;
  const lean = -0.29 * bank + 0.06 * push + 0.21 * wink * beat + 0.28 * curl;
  const pitch = 0.24 * slide + 0.32 * stretch - 0.28 * curl;
  const pose = new LakePose(mobs, cursor, lake, scale).at(u, v, yaw);
  powder?.surface("deer", pose.cursor, falling || lift > 0.4 || Math.abs(lean) > 0.42);
  pose.draw(body, 0, hip, 0, 0, pitch, lean);
  const headX = -10 * Math.sin(lean);
  const headY = hip + 10 * Math.cos(lean) - 8.3 * Math.sin(pitch);
  const headZ = 8.3 + 10 * Math.sin(pitch);
  const pan = 0.48 * bank + 0.07 * Math.cos(angle) + 0.63 * wink - 0.72 * curl;
  const nod = 0.08 * Math.cos(12 * angle) + 0.26 * wink * beat - 0.32 * curl;
  const tilt = lean * 0.5;
  pose.draw(head, headX, headY, headZ, pan, nod, tilt);
  pose.draw(tail, 0, hip + 4.7 + 8 * Math.sin(pitch), -8, 0.35 * push, 0.45 + 0.25 * Math.sin(13 * angle));
  pose.draw(scarf, -8 * Math.sin(lean), hip + 8.4 - 4 * Math.sin(pitch), 4 + 8 * Math.sin(pitch), 0.14 * Math.cos(7 * angle) - 0.42 * bank + 0.72 * curl, pitch + 0.21 + 0.15 * Math.sin(14 * angle), lean);
  for (const side of [-1, 1]) {
    for (const front of [-1, 1]) {
      const step = side * front * push;
      const free = Math.max(0, -step);
      const reach = front < 0 ? stretch : 0;
      const tuck = front < 0 && side > 0 ? curl : 0;
      const tap = front > 0 ? wink * Math.max(0, side * beat) : 0;
      const kick = free * free * (1 - lift) + tap;
      const dx = side * (3.5 * kick - 2 * lift - 1.85 * curl + 5 * tuck) - 5.5 * free * Math.sin(angle);
      const boot = 2.6 * kick + 7.8 * lift + 9 * reach + 12 * tuck;
      const dy = hip - 3.8 - boot - front * 6 * Math.sin(pitch);
      const dz = 3.5 * step - 9 * reach + 3 * tuck + front * (8 * leap + 4 * slide);
      const sx = side * 3;
      const sz = front * 6;
      pose.draw(leg, sx, dy + boot + 3.8, sz, 0, -Math.atan2(dz, dy), Math.atan2(dx, Math.hypot(dy, dz)), Math.hypot(dx, dy, dz));
      pose.draw(skate, sx + dx, boot, sz + dz, side * kick * 0.48, -0.85 * reach - 1.18 * tuck);
    }
  }
  if (night > 0.15 && pose.cursor + ornamentCount <= MOB_PART_LIMIT) {
    const start = pose.cursor;
    pose.draw(veil, headX, headY, headZ, pan, nod, tilt);
    pose.draw(bulbs, headX, headY, headZ, pan, nod, tilt);
    for (const side of [-1, 1]) {
      const sway = 0.32 * Math.sin(6 * angle - 0.7 + 0.24 * side) - tilt + 0.14 * Math.sin(angle);
      const sin = Math.sin(sway);
      const cos = Math.cos(sway);
      const hingeX = 8.1 * side;
      const hingeY = 12.7;
      const first = pose.cursor;
      pose.draw(bell, headX, headY, headZ, pan, nod, tilt + sway);
      for (let part = first; part < pose.cursor; part++) {
        const offset = part * MOB_FLOATS + 8;
        mobs.data[offset] += (hingeX * cos + hingeY * sin) * scale;
        mobs.data[offset + 1] += (hingeY * cos - hingeX * sin) * scale;
        mobs.data[offset + 2] -= 5.1 * scale;
      }
    }
    const fade = Math.min(1, (night - 0.15) / 0.85);
    for (let part = start; part < pose.cursor; part++) {
      const offset = part * MOB_FLOATS;
      mobs.data[offset + 19] = fade * (part < start + veil.length ? 0.72 : 1);
      mobs.data[offset + 20] *= fade;
    }
  }
  if (mobs.contactCount < MOB_CONTACTS) {
    mobs.contacts.set([pose.x, pose.z, 15 * scale * MOB_PX, 0.85], mobs.contactCount++ * 4);
  }
  return pose.cursor;
}
