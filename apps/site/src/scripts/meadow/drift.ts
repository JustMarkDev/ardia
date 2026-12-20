export const driftWidth = 420;
export const driftBase = 14;
const step = 5;
const segments = driftWidth / step;
const spread = 8;
const delay = 0.045;
const slip = 0.26;
const duration = spread * delay + slip;
const separation = 0.36;

function ridge(i: number) {
  return Math.sin(i * 0.31) * 1.8 + Math.cos(i * 0.73) * 1.1 + Math.sin(i * 1.61) * 0.6;
}

function progress(time: number, distance: number) {
  const u = Math.max(0, Math.min(1, (time - distance * delay) / slip));
  return u * u;
}

function taper(i: number) {
  return Math.min(1, i / 4, (segments - i) / 4);
}

export class SnowDrift {
  private readonly heights = new Float64Array(segments + 1);
  private readonly loose = new Float64Array(segments + 1);
  private center = 0;
  private elapsed = 0;
  private rest = 0;
  private loaded = false;

  height(i: number) {
    return this.heights[i] * taper(i);
  }

  changed = false;

  land(fraction: number, from: number, to: number, radius: number) {
    if (fraction <= 0 || fraction >= 1 || to <= from) return false;
    const index = Math.round(fraction * segments);
    const surface = -this.height(index) - radius;
    if (from > surface || to < surface) return false;
    for (let i = Math.max(1, index - 2); i <= Math.min(segments - 1, index + 2); i++) {
      const amount = radius * 0.5 * Math.exp(-0.52 * (i - index) ** 2);
      const next = Math.min(11 + 0.64 * ridge(i), this.heights[i] + amount);
      if (this.heights[i] === next) continue;
      this.changed = true;
      this.loaded = true;
      this.heights[i] = next;
    }
    return true;
  }

  private release() {
    this.loaded = false;
    let peak = 8.4;
    for (let i = 2; i <= segments - 2; i++) {
      const load = (this.height(i - 2) + 2 * this.height(i - 1) + 3 * this.height(i) + 2 * this.height(i + 1) + this.height(i + 2)) / 9;
      if (load > peak) {
        peak = load;
        this.center = i;
      }
    }
    if (!this.center) return;
    for (let i = Math.max(1, this.center - spread); i <= Math.min(segments - 1, this.center + spread); i++) {
      const weight = 1 - ((i - this.center) / (spread + 1)) ** 2;
      this.loose[i] = Math.max(0, this.heights[i] - 1.2 - 0.18 * ridge(i)) * weight;
    }
  }

  step(dt: number, shed: (fraction: number, height: number, amount: number) => void) {
    if (dt <= 0) return;
    this.rest = Math.max(0, this.rest - dt);
    if (!this.center && !this.rest && this.loaded) this.release();
    if (!this.center) return;
    const before = this.elapsed;
    this.elapsed += dt;
    for (let i = Math.max(1, this.center - spread); i <= Math.min(segments - 1, this.center + spread); i++) {
      const distance = Math.abs(i - this.center);
      const from = progress(before, distance);
      const to = progress(this.elapsed, distance);
      const amount = this.loose[i];
      if (!amount || from === to) continue;
      if ((distance === 0 || distance === spread / 2) && from < separation && to >= separation) {
        const height = (this.heights[i] - amount * (separation - from)) * taper(i);
        shed(i / segments, height, Math.ceil(amount * 0.4));
      }
      this.heights[i] -= amount * (to - from);
      this.changed = true;
    }
    if (this.elapsed >= duration) {
      this.center = 0;
      this.elapsed = 0;
      this.rest = 3.1;
      this.loaded = true;
    }
  }

  private overhang(i: number) {
    const height = this.height(i);
    const base = Math.min(height * 0.47, 2 + ridge(i) * 0.32);
    const distance = Math.abs(i - this.center);
    if (!this.center || distance > spread) return base;
    const slide = progress(this.elapsed, distance);
    return base + 0.35 * this.loose[i] * slide * (1 - slide);
  }

  path() {
    this.changed = false;
    let line = `M0 ${driftBase}`;
    for (const direction of [1, -1]) {
      const edge = (i: number) => direction > 0
        ? driftBase - this.height(i)
        : driftBase + this.overhang(i);
      for (let n = 1; n < segments; n++) {
        const i = direction > 0 ? n : segments - n;
        const y = edge(i);
        const mid = (y + edge(i + direction)) / 2;
        line += `Q${i * step} ${y.toFixed(1)} ${(i + direction / 2) * step} ${mid.toFixed(1)}`;
      }
      line += `L${direction > 0 ? driftWidth : 0} ${driftBase}`;
    }
    return line + "Z";
  }
}
