import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const read = (path) => readFileSync(fileURLToPath(new URL(`../../../../${path}`, import.meta.url)), "utf8");
const engine = read("scripts/windows/engine/src/ardia/win/page_links_peek.cc");
const app = read("crates/ardia-app/src/peek_links.rs");

const between = (start, end) => {
  const from = engine.indexOf(start);
  assert.notEqual(from, -1, `page_links_peek.cc has ${start}`);
  const to = engine.indexOf(end, from);
  assert.notEqual(to, -1, `page_links_peek.cc has ${end}`);
  return engine.slice(from, to);
};

test("a peek's click point reaches the app in window pixels at any page scale", { skip: process.platform === "win32" }, () => {
  const program = `
#include <algorithm>
#include <cassert>
#include <map>
#include <string>
namespace gfx {
struct PointF { float left = 0, top = 0; PointF() = default; PointF(double x, double y) : left(x), top(y) {} float x() const { return left; } float y() const { return top; } };
PointF ScalePoint(PointF point, float scale) { return PointF(point.x() * scale, point.y() * scale); }
}
namespace content { struct RenderWidgetHostView { float scale; float GetDeviceScaleFactor() { return scale; } }; }
namespace base { using DictValue = std::map<std::string, double>; }
struct Payload { std::map<std::string, gfx::PointF> points; void Set(const std::string& key, gfx::PointF point) { points[key] = point; } void Set(const std::string&, bool) {} void Set(const std::string&, const char*) {} };
gfx::PointF PointValue(gfx::PointF point) { return point; }
bool Finite(const base::DictValue& data, const char* key, double* out) { auto at = data.find(key); if (at == data.end()) return false; *out = at->second; return true; }
struct Contents { content::RenderWidgetHostView* view; content::RenderWidgetHostView* GetRenderWidgetHostView() { return view; } } contents;
Contents& GetWebContents() { return contents; }
gfx::PointF ClampedToPage(gfx::PointF point) { return gfx::PointF(std::clamp(point.x(), 0.0f, 400.0f), std::clamp(point.y(), 0.0f, 300.0f)); }
${between("float PixelScale(", "\n}\n")}
}
std::map<std::string, gfx::PointF> Send(const base::DictValue& data, bool main, gfx::PointF mouse_up) {
  struct { gfx::PointF point; } up{mouse_up};
${between("  const float scale = PixelScale(", "  base::DictValue payload;\n  payload.Set(\"url\"").replace(/\s+$/, "\n")}
  Payload payload;
${between('  payload.Set("point"', "  OpenWindow(")}
  return payload.points;
}
bool At(gfx::PointF point, float x, float y) { return point.x() == x && point.y() == y; }
int main() {
  for (float scale : {1.0f, 1.5f, 2.0f}) {
    content::RenderWidgetHostView view{scale};
    contents.view = &view;
    auto sent = Send({{"x", 120 * scale}, {"y", 48 * scale}}, true, {1, 1});
    assert(At(sent["pixelPoint"], 120 * scale, 48 * scale) && At(sent["point"], 120, 48));
    sent = Send({{"x", 7}, {"y", 7}}, false, {200, 100});
    assert(At(sent["pixelPoint"], 200 * scale, 100 * scale));
    sent = Send({{"x", 9000}, {"y", 9000}}, true, {1, 1});
    assert(At(sent["pixelPoint"], 400 * scale, 300 * scale));
  }
  contents.view = nullptr;
  assert(At(Send({{"x", 12}, {"y", 8}}, true, {1, 1})["pixelPoint"], 12, 8));
}
`;
  const scratch = mkdtempSync(join(tmpdir(), "ardia-peek-point-"));
  try {
    writeFileSync(join(scratch, "point.cc"), program);
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-Wall", "-Wextra", "-Werror", join(scratch, "point.cc"), "-o", join(scratch, "point")]);
    execFileSync(join(scratch, "point"));
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});

test("the app reads the field the engine sends", () => {
  assert.match(engine, /payload\.Set\("pixelPoint",/);
  assert.match(app, /data\.get\("pixelPoint"\)/);
});
