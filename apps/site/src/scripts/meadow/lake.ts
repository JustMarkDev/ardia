import type { KeepOut, Mobs } from "./mobs.ts";
import type { Vec3 } from "./matrix.ts";

export const farBankDepth = 6;

export interface Lake {
  x: number;
  y: number;
  z: number;
  unit: number;
  rx: number;
  rz: number;
  skew?: number;
  incline?: number;
  openWater?: boolean;
  skaterHeight?: number;
  lane?: [xRadius: number, zRadius: number, centerZ: number];
}

export function deliveryBaseline(width: number, height: number, downloads: KeepOut[]) {
  if (width > 820) return 0.797;
  const top = downloads.reduce((edge, box) => Math.min(edge, box.top), height);
  return Math.min(0.771, (top - 29) / height);
}

export function placeLake(mobs: Mobs, width: number, height: number, christmas: boolean, downloads: KeepOut[] = []): Lake | null {
  if (width <= 820) {
    const y = christmas ? deliveryBaseline(width, height, downloads) - 0.076 : 0.695;
    const anchor = mobs.groundPoint(width * (christmas ? 0.53 : 0.508), height * y);
    if (!anchor) return null;
    const rx = anchor.unit * Math.min(width * 0.157, height * 0.186);
    return { ...anchor, rx, rz: Math.min(rx * 1.85, anchor.z * 0.19) };
  }
  const bottom = downloads.reduce((edge, button) => Math.max(edge, button.bottom), 0);
  const y = Math.min(height * 0.754, Math.max(height * 0.707, bottom + height * 0.074));
  const anchor = mobs.groundPoint(width * 0.176, y);
  if (!anchor) return null;
  const centerZ = Math.max(-0.49, Math.min(-0.24, (y - bottom) / height * 3 - 0.625));
  return {
    ...anchor,
    rx: anchor.unit * width * 0.266,
    rz: anchor.z * (0.819 - y / height) / 0.249,
    skew: anchor.x / anchor.z,
    incline: 0.063 * height * anchor.unit / anchor.z,
    skaterHeight: anchor.unit * Math.max(0.034 * height, Math.min(0.079 * height, (y - bottom - 11) * 0.88)),
    lane: [Math.min(0.42, 0.315 + width / height * 0.061), 0.685 + centerZ, centerZ],
  };
}

export function placeBay(mobs: Mobs, width: number, height: number): Lake | null {
  const portrait = width / height < 0.9;
  const anchor = mobs.groundPoint(width * (portrait ? 0.815 : 0.831), height * (portrait ? 0.75 : 0.854));
  if (!anchor) return null;
  const rx = anchor.unit * Math.min(width * (portrait ? 0.201 : 0.18), height * 0.34);
  return { ...anchor, openWater: true, rx, rz: anchor.z * (portrait ? 0.235 : 0.344), skew: anchor.x / anchor.z };
}

export function lakeDistance(lake: Lake, worldX: number, worldZ: number) {
  const dz = worldZ - lake.z;
  const x = (worldX - lake.x - (lake.skew ?? 0) * dz) / lake.rx;
  const z = dz / lake.rz;
  if (lake.openWater) return Math.hypot(Math.min(0, x), z);
  if (!lake.skew) return Math.hypot(x, z);
  const u = x / Math.max(0.01, worldZ / lake.z);
  const v = dz > 0 ? dz / (lake.z * farBankDepth) : z;
  return Math.sqrt(Math.hypot(u * u, v * v));
}

export function lakeContact(lake: Lake, eye: Vec3, near: Vec3) {
  const dy = near[1] - eye[1];
  const dzRay = near[2] - eye[2];
  let t = dy < 0 ? (lake.y - eye[1]) / dy : Infinity;
  if (lake.incline && dzRay > 0) {
    const slope = lake.incline * dzRay - dy;
    if (slope > 0) {
      const rise = lake.z + lake.rz * 0.5 - eye[2];
      t = Math.min(t, (eye[1] - lake.y + lake.incline * rise) / slope);
    }
  }
  if (!Number.isFinite(t) || t < 0) return null;
  const worldX = eye[0] + (near[0] - eye[0]) * t;
  const worldZ = eye[2] + (near[2] - eye[2]) * t;
  if (lakeDistance(lake, worldX, worldZ) > 1) return null;
  const dz = worldZ - lake.z;
  return { x: (worldX - lake.x - (lake.skew ?? 0) * dz) / lake.rx, z: dz / lake.rz };
}
