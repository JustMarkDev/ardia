type Point = { x: number; y: number };
type Project = (x: number, y: number, z: number) => Point | null;

export class GiftButtons {
  private readonly targets;
  private readonly project: Project;
  private elapsed = 0;
  private step = 0;

  constructor(buttons: HTMLButtonElement[], project: Project) {
    this.targets = buttons.map(button => ({ button, point: null as Point | null, progress: 0 }));
    this.project = project;
  }

  hold() {
    this.elapsed = Math.min(17, this.elapsed);
  }

  advance(dt: number, reduced: boolean) {
    this.step = reduced ? 1 : dt / 0.48;
    if (this.elapsed >= 18 && this.targets.some(({ button }) => button.matches(":focus-visible"))) {
      this.elapsed = 18;
    } else {
      this.elapsed = (this.elapsed + dt) % 21;
    }
    return this.elapsed;
  }

  place(color: string, x: number, y: number, z: number) {
    const target = this.targets.find(({ button }) => button.dataset.delivery === color);
    if (!target) return 0;
    target.point = this.project(x, y, z);
    const open = target.button.getAttribute("aria-pressed") === "true";
    target.progress = Math.max(0, Math.min(1, target.progress + (open ? this.step : -this.step)));
    return target.progress;
  }

  sync() {
    const middle = this.targets[1]?.point;
    const divider = (outer: Point | null, sign: number) => {
      if (!middle || !outer) return sign * Infinity;
      return Math.round(middle.x + sign * Math.max(12, Math.abs(outer.x - middle.x) / 2));
    };
    const edges = [-Infinity, divider(this.targets[0]?.point, -1), divider(this.targets[2]?.point, 1), Infinity];
    for (let i = 0; i < this.targets.length; i++) {
      const target = this.targets[i];
      const { point, button } = target;
      target.point = null;
      if (!point) {
        if (!button.hidden) {
          button.hidden = true;
          button.setAttribute("aria-pressed", "false");
        }
        target.progress = 0;
        continue;
      }
      const left = Math.max(Math.round(point.x) - 22, edges[i]);
      const right = Math.min(Math.round(point.x) + 22, edges[i + 1]);
      const transform = `translate(${left}px, ${Math.round(point.y) - 30}px)`;
      const width = `${right - left}px`;
      if (button.style.transform !== transform) button.style.transform = transform;
      if (button.style.width !== width) button.style.width = width;
      if (button.hidden) button.hidden = false;
    }
  }
}
