export const FRAME_TOLERANCE_MS = 1;

export class FramePacer {
  slot = Number.NEGATIVE_INFINITY;

  due(now: number, interval: number) {
    return now - this.slot >= interval - FRAME_TOLERANCE_MS;
  }

  rendered(now: number, interval: number) {
    this.slot = now - this.slot >= interval * 2 ? now : Math.min(now, this.slot + interval);
  }
}

export interface RestState {
  reducedMotion: boolean;
  windowFocused: boolean;
  scrollPending: boolean;
}

export const restsWhenIdle = ({ reducedMotion, windowFocused, scrollPending }: RestState) =>
  reducedMotion || (!windowFocused && !scrollPending);
