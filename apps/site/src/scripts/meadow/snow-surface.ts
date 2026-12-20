import { bindTexture, createTexture, type Program } from "./gl";
import { transformPoint, type Mat4, type Vec3 } from "./matrix";
import type { Mobs } from "./mobs";
import { SnowTracks, trackRadius } from "./snow-tracks";

const TRACK_UNIT = 4;
const COVERAGE = 0.8;

export class SnowSurface {
  private map?: SnowTracks;
  private projection = new Float32Array(16);
  private texture?: WebGLTexture;

  press(x: number, y: number, width: number, height: number, eye: Vec3, view: Mat4, inverse: Mat4, terrain: Mobs, now: number) {
    const ray = transformPoint(inverse, 2 * x / width - 1, 1 - 2 * y / height, -1);
    const point = terrain.snowPoint(eye, ray);
    if (!point) return this.lift();
    if (!this.map) {
      const scale = Math.min(1, 1024 / Math.max(width, height));
      this.map = new SnowTracks(4 * Math.ceil(width * scale / 4), Math.ceil(height * scale));
    }
    const map = this.map;
    if (!map.strength(now)) this.projection.set(view);
    const [u, v] = transformPoint(this.projection, ...point);
    const col = (0.5 + 0.5 * COVERAGE * u) * map.width;
    const row = (0.5 - 0.5 * COVERAGE * v) * map.height;
    if (!(col >= 0 && col < map.width && row >= 0 && row < map.height)) return this.lift();
    const radius = trackRadius(this.projection, point, map.width * COVERAGE);
    if (!radius) return this.lift();
    map.press(col, row, radius, now);
  }

  crosses(x: number, y: number, z: number, now: number) {
    if (!this.map || !this.map.strength(now)) return false;
    const [u, v] = transformPoint(this.projection, x, y, z);
    return this.map.crosses(0.5 + 0.5 * COVERAGE * u, 0.5 - 0.5 * COVERAGE * v, now);
  }

  lift() {
    this.map?.lift();
  }

  bind(gl: WebGL2RenderingContext, program: Program, now: number) {
    const map = this.map;
    const strength = map?.strength(now) ?? 0;
    program.float("uTrackStrength", strength);
    if (!map || !strength) return;
    if (!this.texture) {
      gl.activeTexture(gl.TEXTURE0 + TRACK_UNIT);
      this.texture = createTexture(gl, map.width, map.height, gl.RG8, gl.RG);
    }
    bindTexture(gl, TRACK_UNIT, this.texture);
    if (map.dirtyEnd > map.dirtyStart) {
      const rows = map.dirtyEnd - map.dirtyStart;
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, map.dirtyStart, map.width, rows, gl.RG, gl.UNSIGNED_BYTE, map.field, 2 * map.width * map.dirtyStart);
      map.dirtyStart = map.height;
      map.dirtyEnd = 0;
    }
    program.int("uTracks", TRACK_UNIT).mat4("uTrackView", this.projection).float("uTrackCoverage", COVERAGE);
  }

  dispose(gl: WebGL2RenderingContext) {
    if (this.texture) gl.deleteTexture(this.texture);
    this.texture = undefined;
    this.map = undefined;
  }
}
