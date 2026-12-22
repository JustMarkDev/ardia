import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const host = readFileSync(fileURLToPath(new URL("../src/ardia/win/host.cc", import.meta.url)), "utf8");

const definition = (signature) => {
  const start = host.indexOf(signature);
  assert.notEqual(start, -1, `host.cc defines ${signature}`);
  return host.slice(start, host.indexOf("\n}\n", start) + 3);
};

const MODEL = `
#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <functional>
#include <vector>

using LONG_PTR = long;
using UINT = unsigned;
struct Window { bool topmost; bool visible; bool page; };
using HWND = Window*;
constexpr UINT SWP_NOSIZE = 1, SWP_NOMOVE = 2, SWP_NOACTIVATE = 16, SWP_NOOWNERZORDER = 512;
constexpr int GWL_EXSTYLE = -20, WS_EX_TOPMOST = 8, GW_HWNDPREV = 3;
Window top_marker, topmost_marker, normal_marker;
const HWND HWND_TOP = &top_marker, HWND_TOPMOST = &topmost_marker, HWND_NOTOPMOST = &normal_marker;
std::vector<HWND> order;
int moves = 0;

void Check(bool ok, const char* what) {
  if (!ok) {
    std::fprintf(stderr, "%s\\n", what);
    std::exit(1);
  }
}
long Place(HWND window) { return std::find(order.begin(), order.end(), window) - order.begin(); }
LONG_PTR GetWindowLongPtrW(HWND window, int) { return window->topmost ? WS_EX_TOPMOST : 0; }
bool IsWindowVisible(HWND window) { return window->visible; }
HWND GetWindow(HWND window, int) { return Place(window) ? order[Place(window) - 1] : nullptr; }
bool SetWindowPos(HWND window, HWND after, int, int, int, int, UINT flags) {
  ++moves;
  Check(flags == (SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOOWNERZORDER), "only the page's order changes");
  Check(after != window, "a window can't follow itself");
  order.erase(order.begin() + Place(window));
  if (after == HWND_TOPMOST) window->topmost = true;
  if (after == HWND_NOTOPMOST) window->topmost = false;
  if (after == HWND_TOP || after == HWND_TOPMOST || after == HWND_NOTOPMOST) {
    auto at = order.begin();
    while (!window->topmost && at != order.end() && (*at)->topmost) ++at;
    order.insert(at, window);
    return true;
  }
  Check(after->topmost == window->topmost, "the page never follows a window from the other band");
  order.insert(order.begin() + Place(after) + 1, window);
  return true;
}
namespace base {
template <class T> using FunctionRef = std::function<T>;
}
`;

const SCENARIOS = `
enum { kOwner, kPage, kOtherPane, kPopover, kHidden, kOtherWindow, kTaskbar, kCount };

bool SitsOnOwner(HWND page, HWND owner) {
  if (page->topmost != owner->topmost || Place(page) > Place(owner)) return false;
  for (long at = Place(page) + 1; at < Place(owner); ++at) {
    if (order[at]->visible && !order[at]->page) return false;
  }
  return true;
}

int main() {
  long walked = 0;
  for (int bands = 0; bands < 1 << kTaskbar; ++bands) {
    int ranks[kCount];
    for (int i = 0; i < kCount; ++i) ranks[i] = i;
    do {
      Window windows[kCount];
      for (int i = 0; i < kCount; ++i) {
        windows[i] = {i == kTaskbar || (bands >> i & 1) != 0, i != kHidden, i == kPage || i == kOtherPane};
      }
      order.clear();
      for (int rank : ranks) order.push_back(&windows[rank]);
      if (!std::is_partitioned(order.begin(), order.end(), [](HWND w) { return w->topmost; })) continue;
      ++walked;
      HWND owner = &windows[kOwner], page = &windows[kPage], pane = &windows[kOtherPane];
      auto is_page = [](HWND w) { return w->page; };
      auto others = [&] {
        std::vector<HWND> rest = order;
        std::erase(rest, page);
        return rest;
      };
      const auto before = others();
      StackAboveOwner(page, owner, is_page);
      Check(SitsOnOwner(page, owner), "the page sits right on its owner, in its owner's band");
      Check(others() == before, "no other window moves");
      StackAboveOwner(pane, owner, is_page);
      Check(SitsOnOwner(page, owner) && SitsOnOwner(pane, owner), "both panes sit on their owner");
      moves = 0;
      StackAboveOwner(page, owner, is_page);
      StackAboveOwner(pane, owner, is_page);
      Check(moves == 0, "placing settled pages again moves nothing");
    } while (std::next_permutation(ranks, ranks + kCount));
  }
  std::printf("%ld", walked);
}
`;

test("a page sits right above its window from every starting order", { skip: process.platform === "win32" }, () => {
  const scratch = mkdtempSync(join(tmpdir(), "ardia-page-stacking-"));
  try {
    const source = join(scratch, "stacking.cc");
    const binary = join(scratch, "stacking");
    writeFileSync(
      source,
      [MODEL, definition("bool IsKeptOnTop(HWND window) {"), definition("void StackAboveOwner("), SCENARIOS].join("\n"),
    );
    execFileSync(process.env.CXX ?? "c++", ["-std=c++20", "-O1", "-Wall", "-Wextra", "-Werror", source, "-o", binary]);
    assert.ok(Number(execFileSync(binary, { encoding: "utf8" })) > 5000);
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
});

test("every placement restacks the page, after showing it and when its window changes", () => {
  const place = definition("void Host::Place(");
  assert.ok(place.indexOf("StackAboveOwner(window, hosted.parent,") > place.indexOf("::SetWindowPos("));
  assert.match(host, /browser->GetWindow\(\)->ShowInactive\(\);\n\s+Place\(window, hosted\);/);
  assert.match(host, /message == WM_WINDOWPOSCHANGED\) \{\n\s+Host::Get\(\)->ParentMoved\(window\);/);
  assert.match(definition("void Host::ParentMoved("), /Place\(window, hosted\);/);
});
