export type HLC = string;

export const MOST_CLOCK_LEAD = 30 * 86_400_000;
const WALL_DIGITS = 9;
const WALL_MAX = 36 ** WALL_DIGITS - 1;
const COUNTER_DIGITS = 4;
const COUNTER_MAX = 36 ** COUNTER_DIGITS - 1;
const OLDEST_COUNTER_DIGITS = 12;

const clamp = (n: number, max: number) => Math.min(Math.max(0, Math.floor(n)), max);

const formatHLC = (wall: number, counter: number, device: string): HLC =>
  `${clamp(wall, WALL_MAX).toString(36).padStart(WALL_DIGITS, "0")}.${clamp(counter, COUNTER_MAX).toString(36).padStart(COUNTER_DIGITS, "0")}.${device}`;

const WALL_SHAPE = new RegExp(`^[0-9a-z]{${WALL_DIGITS}}$`);
const COUNTER_SHAPE = new RegExp(`^[0-9a-z]{${COUNTER_DIGITS},${OLDEST_COUNTER_DIGITS}}$`);

function parseHLC(h: HLC): { wall: number; counter: number } | null {
  const [wall = "", counter = "", ...device] = h.split(".");
  if (!device.length || !WALL_SHAPE.test(wall) || !COUNTER_SHAPE.test(counter)) return null;
  return { wall: parseInt(wall, 36), counter: parseInt(counter, 36) };
}

export const hlcWall = (h: HLC) => parseInt(h.slice(0, WALL_DIGITS), 36);

export class Clock {
  private wall = 0;
  private counter = 0;
  readonly device: string;
  private readonly now: () => number;

  constructor(device: string, last?: HLC | null, now: () => number = Date.now) {
    this.device = device;
    this.now = now;
    if (last) this.observe(last);
  }

  tick(): HLC {
    const t = clamp(this.now(), WALL_MAX);
    if (t > this.wall) {
      this.wall = t;
      this.counter = 0;
    } else if (this.counter >= COUNTER_MAX) {
      if (this.wall < WALL_MAX) {
        this.wall++;
        this.counter = 0;
      }
    } else {
      this.counter++;
    }
    return formatHLC(this.wall, this.counter, this.device);
  }

  at(time: number): HLC {
    const now = this.now();
    return formatHLC(Number.isNaN(time) ? now : Math.min(time, now), 0, this.device);
  }

  retryAt(h: HLC) {
    const parsed = parseHLC(h);
    if (!parsed) return Infinity;
    const at = parsed.wall - MOST_CLOCK_LEAD;
    return at > Math.max(0, this.now()) ? at : undefined;
  }

  observe(h: HLC) {
    const parsed = parseHLC(h);
    if (!parsed || parsed.wall > Math.max(0, this.now()) + MOST_CLOCK_LEAD) return;
    let { wall, counter } = parsed;
    if (counter > COUNTER_MAX) [wall, counter] = wall >= WALL_MAX ? [WALL_MAX, COUNTER_MAX] : [wall + 1, 0];
    if (wall > this.wall || (wall === this.wall && counter > this.counter)) {
      this.wall = wall;
      this.counter = counter;
    }
  }

  get last(): HLC {
    return formatHLC(this.wall, this.counter, this.device);
  }
}
