import type { Powder } from "./powder.ts";
import { box, type KeepOut, MOB_CONTACTS, MOB_FLOATS, MOB_PART_LIMIT, MOB_PX, type Mobs } from "./mobs.ts";

const LID = 1;
const SNOWMAN = 2;
const LIGHT = 3;
const STAR = 4;
const snow = "#fff5e6";
const berry = "#bc4240";
const honey = "#f9bc55";
const amber = "#ffad54";
const spruce = "#28534b";
const coal = "#302133";

const parcel = [
  box([12, 9, 11], [0, 4.5, 0], [0, 0, 0], berry),
  box([2.4, 9.1, 11.2], [0, 4.5, 0], [0, 0, 0], honey),
  box([12.2, 9.1, 2.4], [0, 4.5, 0], [0, 0, 0], honey),
  box([13, 2.5, 12], [-6, 9, 0], [6, 1.2, 0], "#df5546", LID),
  box([2.6, 2.7, 12.2], [-6, 9, 0], [6, 1.2, 0], honey, LID),
  box([13.2, 2.7, 2.5], [-6, 9, 0], [6, 1.2, 0], honey, LID),
  box([3, 2, 3], [-6, 9, 0], [6, 3.6, 0], honey, LID),
  box([8, 6, 7], [0, 11, 0], [0, 0, 0], snow, SNOWMAN),
  box([8.5, 2, 7.5], [0, 13, 0], [0, 0, 0], spruce, SNOWMAN),
  box([7, 6, 6.5], [0, 17, 0], [0, 0, 0], snow, SNOWMAN),
  box([2, 1.6, 3], [0, 16, -4], [0, 0, 0], "#ef7926", SNOWMAN),
  box([8, 1.5, 7.5], [0, 20, 0], [0, 0, 0], berry, SNOWMAN),
  box([6, 2, 6], [-0.5, 21.6, 0], [0, 0, 0], berry, SNOWMAN),
  box([2.5, 2.5, 2.5], [-3.5, 22, 0], [0, 0, 0], snow, SNOWMAN),
];
for (const side of [-1, 1]) {
  parcel.push(box([1.2, 1.3, 1], [side * 2, 17.5, -3.2], [0, 0, 0], coal, SNOWMAN));
  parcel.push(box([3.5, 2.8, 2.8], [-6, 9, 0], [6 + side * 2.5, 4, 0], honey, LID));
}

const boughs: number[] = [];
const fir = [box([3, 9, 3], [0, 4, 0], [0, 0, 0], "#785042")];
for (let layer = 0; layer < 5; layer++) {
  const width = 19 - layer * 3.6;
  const y = 6 + layer * 4.5;
  const needles = ["#254c4a", "#346159", "#2e5c54", "#407060", "#568174"][layer];
  fir.push(box([width, 4, width], [0, y, 0], [0, 0, 0], needles));
  if (layer % 2 === 0) boughs.push(fir.length);
  fir.push(box([width + 0.6, 1.8, width + 0.6], [0, y + 2.1, 0], [0, 0, 0], snow));
  if (layer === 4) break;
  const sideBranch = layer % 2 ? -1 : 1;
  fir.push(box([width * 0.46, 1.7, 2.7], [sideBranch * width * 0.21, y + 1.5, -width / 2], [0, 0, 0], snow));
  for (const side of [-1, 1]) {
    fir.push(box([2.5, 2, 2.5], [side * (width / 2 - 1), y + 1, -width / 2], [0, 0, 0], snow));
    fir.push(box([1.35, 1.35, 1.35], [side * width * 0.28, y - side * 0.7, -width / 2], [0, 0, 0], amber, LIGHT));
    fir.push(box([1.35, 1.35, 1.35], [side * width / 2, y, 0], [0, 0, 0], amber, LIGHT));
  }
}
fir.push(box([3.5, 3.5, 1.6], [0, 29, 0], [0, 0, 0], honey, STAR));
fir.push(box([1.5, 6.5, 1.5], [0, 29, 0], [0, 0, 0], honey, LIGHT));
fir.push(box([6, 1.5, 1.5], [0, 29, 0], [0, 0, 0], honey, LIGHT));

type Project = (x: number, y: number, z: number) => { x: number; y: number } | null;

export class HolidayProp {
  private anchor?: ReturnType<Mobs["groundPoint"]>;
  private progress: number;
  private readonly data: Float32Array;
  private count = 0;
  private readonly tree: boolean;
  private readonly button: HTMLButtonElement;
  private readonly bounds: KeepOut;

  constructor(button: HTMLButtonElement, bounds: KeepOut) {
    this.button = button;
    this.bounds = bounds;
    this.tree = button.dataset.surprise === "fir";
    this.data = new Float32Array((this.tree ? fir : parcel).length * MOB_FLOATS);
    this.progress = this.target;
  }

  private get target() {
    return this.button.getAttribute("aria-pressed") === "true" ? 1 : 0;
  }

  get moving() {
    return this.progress !== this.target;
  }

  draw(mobs: Mobs, cursor: number, project: Project, dt: number, reduced: boolean, powder?: Powder) {
    const { left, right, bottom, top } = this.bounds;
    const center = (left + right) / 2;
    if (this.anchor === undefined) this.anchor = mobs.groundPoint(center, bottom);
    if (!this.anchor) return cursor;
    const { x, y, z, unit } = this.anchor;
    const foot = project(x, y, z);
    if (!foot) return cursor;
    const shift = Math.round(foot.x - center) + "px " + Math.round(foot.y - bottom) + "px";
    if (this.button.style.translate !== shift) this.button.style.translate = shift;
    if (!this.button.hasAttribute("data-painted")) this.button.toggleAttribute("data-painted", true);
    const scale = (bottom - top) * unit / (MOB_PX * (this.tree ? 32 : 24));
    if (!this.count || this.moving) {
      const delta = this.target - this.progress;
      this.progress = reduced || Math.abs(delta) <= dt * 2.6 ? this.target : this.progress + Math.sign(delta) * dt * 2.6;
      this.pose(x, z, scale);
    }
    if (cursor + this.count > MOB_PART_LIMIT) return cursor;
    mobs.data.set(this.data.subarray(0, this.count * MOB_FLOATS), cursor * MOB_FLOATS);
    if (mobs.contactCount < MOB_CONTACTS) {
      mobs.contacts.set([x, z, scale * MOB_PX * (this.tree ? 18 : 13), 1], mobs.contactCount++ * 4);
    }
    if (powder && this.tree) {
      for (const layer of boughs) powder.surface(`fir${layer}`, cursor + layer, this.moving);
    } else powder?.surface("gift", cursor + 3, this.progress > 0.04);
    return cursor + this.count;
  }

  private pose(x: number, z: number, scale: number) {
    this.count = 0;
    const parts = this.tree ? fir : parcel;
    const yaw = Math.atan2(x, z) + (this.tree ? 0.49 : -0.33);
    const lift = Math.max(0, (this.progress - 0.32) / 0.68);
    const lid = Math.min(1, this.progress / 0.6);
    const lit = this.progress * this.progress;
    for (const part of parts) {
      if (part.role === SNOWMAN && !lift) continue;
      const [px, py, pz] = part.pivot;
      const [ox, oy, oz] = part.offset;
      const [w, h, d] = part.size;
      const roll = part.role === LID ? lid * (2 - lid) * 1.88 : part.role === STAR ? Math.PI / 4 : 0;
      const rise = part.role === SNOWMAN ? -15 * (1 - lift) ** 2 : 0;
      const glow = part.role === STAR || part.role === LIGHT ? 0.16 + lit * 2.6 : 0;
      this.data.set([
        x, z, yaw, 0.02,
        px * scale, (py + rise) * scale, pz * scale, 0,
        ox * scale, oy * scale, oz * scale, 0,
        w * scale, h * scale, d * scale, roll,
        ...part.color, 1,
        glow, this.count * 1.37, 0, 0,
      ], this.count++ * MOB_FLOATS);
    }
  }
}
