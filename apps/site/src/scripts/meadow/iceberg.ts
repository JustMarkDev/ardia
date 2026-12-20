import type { Powder } from "./powder.ts";
import type { Lake } from "./lake.ts";
import { LakePose, piece } from "./lake-pose.ts";
import { MOB_PART_LIMIT, MOB_PX, type Mobs } from "./mobs.ts";

const snow = "#fffcf4";
const ice = "#bbe7f9";
const ink = "#172139";
const pearl = "#f5f6eb";

const floe = [
  piece([43, 4, 19], [0, 0.2, 0], "#549cc4"),
  piece([36, 4, 24], [-1, 1.1, 0], "#80c2e0"),
  piece([30, 5.5, 22], [-3, 1.8, 0], ice),
  piece([38, 2.5, 18], [0, 4.2, -1], "#dcf3ff"),
  piece([28, 1.3, 19], [-3, 5.3, -1], snow),
  piece([11, 2.7, 5], [6, 2.4, -10], "#a9dfed"),
  piece([7, 1, 5], [5, 4, -10], "#effbff"),
  piece([6, 4, 10], [-20, 1.4, 1], "#85c6e9"),
  piece([8, 1, 8], [-19, 3.8, 1], ice),
  piece([13, 9, 12], [13, 6, 4], "#94cce8"),
  piece([9, 12, 9], [14, 7.4, 4], "#b5ddf6"),
  piece([5, 15, 7], [15, 8.1, 5], "#d6f3fd"),
  piece([5.5, 1.4, 7.4], [15, 15.9, 5], snow),
  piece([4, 5, 6], [19, 6, 1], "#d2ebfc"),
  piece([4.5, 1, 6], [19, 8.8, 1], snow),
  piece([5, 1.8, 4], [-23, 0.1, -8], "#bee5fa"),
  piece([3, 1.2, 2], [13, 0.2, -14], "#e8f9ff"),
];

const seal = [
  piece([14, 6.8, 8], [-1, 0, 0], "#8e98ac"),
  piece([10, 3, 8.3], [-2, -1.7, 0], "#dcdde1"),
  piece([6, 5, 6], [6, -0.6, 0], "#8593a6"),
  piece([6, 6, 7], [-6, 1.9, 0], "#a1acbc"),
  piece([4, 5, 7.3], [-7, 1.6, 0], "#cdd2db"),
  piece([1.5, 1.3, 1.8], [0.5, 3, -1], "#657894"),
];
for (const side of [-1, 1]) {
  seal.push(
    piece([2, 1.4, 1], [0, 1.1, side * 3.8], "#6e7e98"),
    piece([1.4, 1, 1], [3.5, 2, side * 3.6], "#748098"),
  );
}
const hind = [piece([7, 2, 3], [3, 0, 0], "#68768c")];
const flipper = [piece([6, 1.6, 2.4], [2.7, 0, 0], "#596980")];
const face = [
  piece([8.5, 7.5, 7.5], [0, 1.4, 0], "#a9b3c3"),
  piece([7, 2, 6], [0, 4.6, -0.3], "#b6c2cd"),
  piece([7.5, 5, 3], [0, 0.5, -3], "#cbd2da"),
  piece([2, 1.5, 1.6], [0, 0.6, -5.4], ink),
];
for (const side of [-1, 1]) {
  face.push(
    piece([1.8, 2, 1.2], [side * 2.6, 2.2, -4.2], ink),
    piece([0.6, 0.6, 0.5], [side * 2.6 - 0.2, 2.65, -4.8], snow),
    piece([2.8, 2.7, 1.5], [side * 1.2, -0.1, -4.9], "#f9edde"),
    piece([3.3, 0.35, 0.45], [side * 3.6, 0.2, -5.2], snow),
    piece([3, 0.3, 0.4], [side * 3.3, -0.7, -5.2], pearl),
  );
}

const orca = [
  piece([19, 8.8, 8.8], [0, 0, 0], ink),
  piece([14, 2.8, 8], [0, 4.1, 0], "#1f2d45"),
  piece([6, 7.6, 7.7], [9, -0.5, 0], ink),
  piece([4, 5, 6], [11.8, -1, 0], ink),
  piece([19, 2.4, 8.2], [1, -4.4, 0], pearl),
  piece([9, 1.8, 7.8], [8, -3.7, 0], pearl),
  piece([4.7, 1.2, 6], [11.7, -3.1, 0], pearl),
  piece([6, 6, 6], [-10.5, -0.5, 0], ink),
  piece([5, 4.2, 4.2], [-14, -0.8, 0], ink),
  piece([6, 3.8, 2.2], [-2, 6, 0], "#142139"),
  piece([4, 4, 1.7], [-3, 8.5, 0], "#182439"),
  piece([2.1, 3.2, 1.4], [-4.1, 11.5, 0], ink),
];
const flukes = [piece([5, 2.8, 3.4], [-2, 0, 0], ink)];
for (const side of [-1, 1]) {
  orca.push(
    piece([5, 2.8, 1.2], [6, 1.1, side * 4.1], snow),
    piece([2.6, 1.8, 1.1], [8, 1.6, side * 4.1], snow),
    piece([4, 2.4, 1], [-6, -3.1, side * 4.1], pearl),
    piece([5, 1.8, 4.4], [0, -2.9, side * 5.3], ink),
    piece([4, 1.6, 3], [-2, -3.6, side * 7.4], ink),
  );
  flukes.push(piece([4, 1.6, 6], [-4.5, 0, side * 3], ink), piece([3, 1, 4], [-6.5, 0, side * 6], ink));
}

const count = floe.length + seal.length + 2 * (flipper.length + hind.length) + face.length + orca.length + flukes.length;
const period = 12;
type Stop = [time: number, x: number, z: number];
type Point = [number, number];

const sealPath: Stop[] = [
  [0, 0.03, -0.32],
  [0.85, 0.325, -0.19],
  [1.48, 0.36, 0.035],
  [2.12, 0.21, 0.336],
  [2.6, 0.148, 0.42],
  [5.35, 0.148, 0.42],
  [5.88, 0.065, 0.408],
  [6.55, -0.19, 0.32],
  [7.51, -0.32, 0.2],
  [8.63, -0.47, 0.09],
  [9.4, -0.58, -0.015],
  [10.35, -0.43, -0.225],
  [11.2, -0.225, -0.31],
];
const orcaPath: Stop[] = [
  [0, -0.455, -0.33],
  [0.95, -0.088, -0.31],
  [1.84, 0.227, -0.131],
  [2.58, 0.483, 0.064],
  [3.9, 0.767, 0.26],
  [4.72, 0.738, 0.43],
  [5.53, 0.52, 0.405],
  [6.22, 0.38, 0.2],
  [7.25, 0.14, 0.12],
  [8.62, -0.29, 0.09],
  [9.4, -0.46, 0.014],
  [10.45, -0.675, -0.04],
  [11.25, -0.663, -0.166],
];

function curve(p: Point, velocity: Point, axis: number, u: number, duration: number, delta: number, start: number, end: number) {
  const quadratic = 3 * delta - 2 * start - end;
  const cubic = start + end - 2 * delta;
  p[axis] += u * (start + u * (quadratic + u * cubic));
  velocity[axis] = (start + u * (2 * quadratic + 3 * u * cubic)) / duration;
}

function sample(path: Stop[], t: number) {
  const n = path.length;
  let i = 0;
  while (i + 1 < n && path[i + 1][0] <= t) i++;
  const a = path[(i + n - 1) % n];
  const b = path[i];
  const c = path[(i + 1) % n];
  const d = path[(i + 2) % n];
  const duration = c[0] - b[0] + (i + 1 === n ? period : 0);
  const u = (t - b[0]) / duration;
  const p: Point = [b[1], b[2]];
  const velocity: Point = [0, 0];
  for (const axis of [1, 2]) {
    const distance = c[axis] - b[axis];
    const start = b[axis] === a[axis] || !distance ? 0 : duration * (c[axis] - a[axis]) / (c[0] - a[0] + (c[0] < a[0] ? period : 0));
    const end = c[axis] === d[axis] || !distance ? 0 : duration * (d[axis] - b[axis]) / (d[0] - b[0] + (d[0] < b[0] ? period : 0));
    curve(p, velocity, axis - 1, u, duration, distance, start, end);
  }
  return { p, velocity };
}

function smooth(a: number, b: number, t: number) {
  const u = Math.max(0, Math.min(1, (t - a) / (b - a)));
  return u * u * (3 - 2 * u);
}

const strike = 5.15;
const submerge = 8.63;

const splashdown = 6.1;
const intercept = sample(orcaPath, submerge);

function pursue(whale: ReturnType<typeof sample>, t: number) {
  const duration = submerge - splashdown;
  const u = (t - splashdown) / duration;
  for (const axis of [0, 1]) {
    const delta = intercept.p[axis] - whale.p[axis];
    const start = whale.velocity[axis] * duration;
    const end = intercept.velocity[axis] * duration;
    curve(whale.p, whale.velocity, axis, u, duration, delta, start, end);
  }
}

export class BayHunt {
  time = 0;
  private fallAt = Infinity;
  private fallPhase = 0;

  get tipped() {
    return this.fallAt !== Infinity;
  }

  tip() {
    if (this.tipped) return;
    const phase = this.time % period;
    const arrival = phase >= 11.12 ? phase - period : phase;
    this.fallPhase = Math.max(2.6, arrival);
    this.fallAt = this.time + (this.fallPhase - arrival);
  }

  advance(dt: number) {
    this.time += dt;
    const elapsed = this.time - this.fallAt;
    if (elapsed < 0) return huntAt(this.time);
    const phase = Math.max(this.fallPhase, strike) + elapsed;
    const hunt = huntAt(phase, submerge);
    const roll = smooth(0.18, 1.46, elapsed);
    hunt.tilt += (Math.PI - hunt.tilt) * roll;
    if (elapsed > 1.46 && elapsed < 5) {
      const rock = elapsed - 1.46;
      hunt.tilt += 0.23 * Math.sin(rock * 6) * Math.exp(-rock * 2);
    }
    hunt.inverted = roll;
    if (this.fallPhase < strike && phase < submerge) {
      const source = this.fallPhase + Math.min(phase, splashdown) - strike;
      const whale = sample(orcaPath, source);
      if (phase > splashdown) pursue(whale, phase);
      hunt.orca = whale.p;
      hunt.orcaVelocity = whale.velocity;
      hunt.breach = 0;
      hunt.cruise = this.fallPhase + elapsed;
      const surface = surfacingAt(source);
      hunt.surfacing = surface + (1 - surface) * smooth(splashdown, 7.26, phase);
    }
    return hunt;
  }
}

function surfacingAt(t: number) {
  return 1 - smooth(2.1, 3.1, t) + smooth(4.32, 5.42, t) - smooth(5.55, 6.42, t)
    + smooth(7.28, 8.39, t) - smooth(8.78, 9.83, t) + smooth(10.96, 12, t);
}

export function huntAt(time: number, sunkAt = Infinity) {
  const t = time - period * Math.floor(time / period);
  const whale = sample(orcaPath, t);
  const pup = sample(sealPath, t);
  const plumeAge = Math.max(0, time - sunkAt);
  const concentration = smooth(0, 0.65, plumeAge) * (1 - smooth(12, 30, plumeAge));
  const reach = concentration > 0 ? 0.26 * Math.sqrt(plumeAge) + 0.071 * plumeAge : 0;
  const gone = plumeAge >= 0.5;
  const impact = gone ? 0 : smooth(strike, 5.65, t) * (1 - smooth(5.65, 6.55, t));
  const tilt = gone ? 0 : 0.93 * impact - 0.26 * smooth(6.1, 6.7, t) * (1 - smooth(6.7, 7.5, t)) + 0.08 * smooth(7, 7.6, t) * (1 - smooth(7.6, 8.3, t));
  const caught = gone ? 1 : smooth(8.54, 9.12, t) - smooth(11.12, 11.95, t);
  const swimming = gone ? 0 : 1 - smooth(1.18, 1.72, t) + smooth(5.9, 6.46, t) - caught;
  const surfacing = surfacingAt(t);
  return { gone, plumeAge, concentration, reach, inverted: 0, breach: impact, cruise: t, orca: whale.p, seal: pup.p, orcaVelocity: whale.velocity, sealVelocity: pup.velocity, swimming, surfacing, tilt, impact, caught, t };
}

const spray = [piece([1.7, 2.4, 1.7], [0, 0, 0], "#e5faff")];
const droplets = 10;

export function drawIceberg(mobs: Mobs, cursor: number, lake: Lake, time: number, hunt = huntAt(time), powder?: Powder) {
  if (cursor + count + droplets > MOB_PART_LIMIT) return cursor;
  const { swimming, surfacing, tilt, impact, breach, cruise, caught, sealVelocity, orcaVelocity, t } = hunt;
  const phase = (2 * Math.PI * (time % period)) / period;
  const scale = (lake.rx * 0.014) / MOB_PX;
  const pose = new LakePose(mobs, cursor, lake, scale);
  const bob = Math.sin(phase * 3) * 0.43;
  pose.at(0.28, 0.42);
  const sliding = Math.abs(tilt) > 0.38;
  powder?.surface("floe", pose.cursor + 4, sliding);
  pose.draw(floe, 0, bob + 6 * impact + 3.4 * hunt.inverted, 0, 0, 0, tilt);

  const skew = (lake.skew ?? 0) * lake.rz;
  if (!hunt.gone) {
    const stride = Math.sin(phase * 11);
    const breath = Math.sin(phase * 5);
    const board = smooth(1.13, 2.5, t);
    const launch = smooth(5.51, 6.23, t);
    const air = 4 * board * (1 - board);
    const resting = board - launch;
    const height = resting * (9.56 + bob + 6 * impact - 11 * Math.sin(tilt) + 0.12 * breath) + 8 * air + swimming * (0.6 + 1.1 * stride) - 22 * caught;
    const turn = 1 - smooth(1.98, 2.6, t) + smooth(5.65, 6.48, t);
    const bearing = Math.atan2(sealVelocity[1] * lake.rz, -sealVelocity[0] * lake.rx - sealVelocity[1] * skew);
    const bank = swimming * 0.115 * stride + air * (0.48 * board - 0.28) + resting * tilt + 0.58 * Math.sin(Math.PI * launch);
    const c = Math.cos(bank);
    const s = Math.sin(bank);
    pose.at(...hunt.seal, turn * bearing);
    powder?.surface("seal", pose.cursor, sliding || swimming > 0.1 || caught > 0);
    pose.draw(seal, 0, height, 0, 0, 0, bank);
    const look = 0.23 + swimming * 1.16 + (1 - swimming) * 0.51 * Math.sin(phase * 2);
    pose.draw(face, -8.2 * c - 4.4 * s, height + 4.4 * c - 8.2 * s, -0.7, look, -0.12 * breath, bank * 0.45);
    for (const side of [-1, 1]) {
      pose.draw(hind, 7.6 * c + 1.3 * s, height + 7.6 * s - 1.3 * c, side * 1.3, -side * 0.17, 0, bank + 0.35 * stride * swimming);
      pose.draw(flipper, -3.6 * c, height - 3.6 * s, side * 4, -side * (0.36 + 0.35 * swimming * stride), 0, bank - 0.42 + 0.29 * stride * swimming);
    }
  }

  const yaw = Math.atan2(-orcaVelocity[1] * lake.rz, orcaVelocity[0] * lake.rx + orcaVelocity[1] * skew);
  const lunge = smooth(1.12, 1.82, cruise) * (1 - smooth(1.82, 2.56, cruise));
  const bite = hunt.gone ? 0 : smooth(8.11, 8.58, t) * (1 - smooth(8.58, 9.18, t));
  const rise = 2.6 + 4.8 * breach + 2.2 * bite + 1.55 * Math.cos(phase * 5) + 3.1 * lunge - 24 * (1 - surfacing);
  const roll = 0.62 * breach - 0.36 * bite - 0.15 * Math.sin(phase * 5) + 0.27 * lunge - 0.55 * smooth(1.9, 2.85, cruise) * (1 - smooth(2.85, 4, cruise));
  pose.at(...hunt.orca, yaw);
  pose.draw(orca, 0, rise, 0, 0, 0, roll);
  pose.draw(flukes, -14.8 * Math.cos(roll), rise - 0.8 - 14.8 * Math.sin(roll), 0, 0, 0, roll + 0.46 * Math.sin(phase * 8));
  const splash = t < 6.05 ? 5.31 : t < 8 ? splashdown : 8.61;
  const age = (t - splash) / 0.72;
  if (age >= 0 && age < 1 && (!hunt.gone || hunt.plumeAge < 1)) {
    if (splash === 5.31) pose.at(breach ? 0.56 : 0.08, 0.36);
    else if (splash === splashdown) pose.at(-0.12, 0.34);
    else pose.at(-0.48, 0.09);
    for (let i = 0; i < droplets; i++) {
      const angle = 2.4 * i;
      const spread = (5 + i * 2) * age;
      const height = age * ((56 + 4 * i) * (splash === splashdown ? 0.72 : 1) - 96 * age);
      pose.draw(spray, spread * Math.cos(angle), height, spread * Math.sin(angle), 0, angle, age * angle);
    }
  }
  return pose.cursor;
}
