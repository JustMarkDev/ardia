import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import { blankFrame, checkNativeForwarding, isGpuiBundle, mainWindow, runScenario, sidebarAddressControls, sidebarHeaderButtons, steady, transition, visibleNamed } from "./gpui-ux-invariants.mjs";

const onMac = { skip: process.platform !== "darwin" && "macOS only" };

test("a queued cursor update alone cannot pass the promoted page check", async () => {
  const status = { activeTab: "fixture-page", cursorUpdates: 0 };
  const replies = [status, { queued: 1 }, status, { ...status, cursorUpdates: 1 }];
  const calls = [];
  await checkNativeForwarding(async (method, params) => {
    calls.push([method, params]);
    return replies.shift();
  });
  assert.deepEqual(calls, [
    ["status", undefined],
    ["input", { window: "fixture-window", type: "cursorUpdate" }],
    ["status", undefined],
    ["status", undefined],
  ]);
});

test("isGpuiBundle accepts local ardia builds and packaged GPUI release bundles only", onMac, () => {
  const dir = mkdtempSync(join(tmpdir(), "ac-gpui-bundle-"));
  const writePlist = (name, entries) => {
    const file = join(dir, name);
    const body = Object.entries(entries).map(([k, v]) => `<key>${k}</key><string>${v}</string>`).join("");
    writeFileSync(file, `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>${body}</dict></plist>`);
    return file;
  };
  try {
    assert.equal(isGpuiBundle(writePlist("local.plist", { CFBundleExecutable: "ardia" })), true);
    assert.equal(isGpuiBundle(writePlist("release.plist", { CFBundleExecutable: "Ardia", ArdiaMacApp: "gpui" })), true);
    assert.equal(isGpuiBundle(writePlist("legacy.plist", { CFBundleExecutable: "Ardia" })), false);
    assert.equal(isGpuiBundle(writePlist("rn.plist", { CFBundleExecutable: "Ardia", ArdiaMacApp: "react-native" })), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a sidebar row is found by name even when the window carries the active tab's title", () => {
  const nodes = [
    { role: "AXWindow", title: "Fixture pin", label: "", value: "", x: 0, y: 0, w: 980, h: 680 },
    { role: "AXButton", title: "Fixture pin", label: "", value: "", x: 9, y: 160, w: 0, h: 0 },
    { role: "AXButton", title: "Fixture drag", label: "", value: "", x: 9, y: 333, w: 172, h: 34 },
    { role: "AXButton", title: "Fixture pin", label: "", value: "", x: 9, y: 176, w: 172, h: 34 },
  ];
  assert.deepEqual(visibleNamed(nodes, "Fixture pin"), nodes[3]);
  assert.deepEqual(visibleNamed(nodes, "Fixture drag"), nodes[2]);
  assert.equal(visibleNamed(nodes.slice(0, 1), "Fixture pin"), undefined);
  assert.equal(visibleNamed(undefined, "Fixture pin"), undefined);
});

test("one white, black or transparent compositor frame counts as a flash", () => {
  const fixture = { total: 10_000, white: 110, black: 340, transparent: 0 };
  assert.equal(blankFrame(fixture), undefined);
  for (const color of ["white", "black", "transparent"]) {
    assert.equal(blankFrame({ ...fixture, [color]: 9_700 }), color);
    assert.equal(blankFrame({ ...fixture, [color]: 9_699 }), undefined);
  }
  assert.equal(blankFrame({ blank: "capture returned no window content" }), "capture returned no window content");
  assert.equal(blankFrame({ ready: true }), undefined);
});

test("a white frame fails a transition even if the destination paints", async () => {
  const capture = { rows: [] };
  await assert.rejects(
    transition(capture, "open a local site", () => {
      capture.rows.push({ total: 100, white: 100 }, { total: 100, green: 100 });
    }, (frames) => frames.some((frame) => frame.green === 100)),
    /open a local site: a blank frame was visible/,
  );
});

test("mainWindow identifies the fixture browser window on narrow displays and ignores Settings or AXApplication stubs", () => {
  const browser800 = { role: "AXWindow", title: "Fixture page", width: 800, height: 600, nodes: [] };
  const settings = { role: "AXWindow", title: "Settings", width: 920, height: 680, nodes: [{ role: "AXWindow", title: "Settings" }] };
  const stub = { role: "AXApplication", title: "Ardia", width: 0, height: 0, nodes: [] };
  const little = { role: "AXWindow", title: "Fixture float", width: 520, height: 420, nodes: [] };
  assert.equal(mainWindow([stub, settings, browser800], [0, 0, 800, 600]), browser800);
  assert.equal(mainWindow([stub, settings, browser800]), browser800);
  assert.equal(mainWindow([little, browser800], [40, 90, 800, 600]), browser800);
  assert.equal(mainWindow([stub, settings]), undefined);
});

test("a pending launch can finish after cancellation without starting checks or the next launch", async (t) => {
  const controller = new AbortController();
  const { promise, resolve } = Promise.withResolvers();
  const launch = t.mock.fn(() => promise);
  const check = t.mock.fn();
  const running = runScenario(controller.signal, launch, check);
  assert.equal(launch.mock.callCount(), 1);
  controller.abort();
  resolve({});
  await running;
  await runScenario(controller.signal, launch, check);
  assert.equal(check.mock.callCount(), 0);
  assert.equal(launch.mock.callCount(), 1);
});

function fakeClock() {
  let at = 0;
  return { now: () => at, pause: async (ms) => { at += ms; } };
}

test("steady waits out a row the accessibility tree still shows at its old place before the reflow", async () => {
  const clock = fakeClock();
  const before = { x: 9, y: 225, w: 172, h: 34 };
  const after = { x: 9, y: 262, w: 172, h: 34 };
  const reads = [before, before, after];
  const node = await steady("Fixture Top App drag", async () => reads.shift() ?? after, clock);
  assert.deepEqual(node, after);
});

test("steady only answers once the bounds have held for the quiet time, and a missing node starts it over", async () => {
  const clock = fakeClock();
  const spot = { x: 98, y: 86, w: 83, h: 41 };
  const reads = [spot, null, spot, spot, spot, spot];
  let calls = 0;
  const node = await steady("second Top App", async () => { calls += 1; return reads.length ? reads.shift() : spot; }, { ...clock, quietMs: 240 });
  assert.deepEqual(node, spot);
  assert.equal(calls, 6);
  assert.equal(clock.now(), 400);
});

test("steady gives up when the bounds never hold still", async () => {
  const clock = fakeClock();
  let y = 0;
  await assert.rejects(
    steady("a sliding row", async () => ({ x: 0, y: (y += 1), w: 10, h: 10 }), { ...clock, timeout: 1_000 }),
    /timed out waiting for a sliding row to hold still/,
  );
});

test("steady never waits past its timeout or starts a read once it has run out", async () => {
  const clock = fakeClock();
  const starts = [];
  let y = 0;
  await assert.rejects(
    steady("a sliding row", async () => {
      starts.push(clock.now());
      return { x: 0, y: (y += 10), w: 10, h: 10 };
    }, { ...clock, timeout: 250 }),
    /timed out waiting for a sliding row to hold still/,
  );
  assert.equal(clock.now(), 250);
  assert.deepEqual(starts, [0, 80, 160, 240]);
});

test("steady refuses bounds whose read finished after the timeout", async () => {
  const clock = fakeClock();
  const spot = { x: 98, y: 86, w: 83, h: 41 };
  const slowRead = async () => {
    if (clock.now() >= 240) await clock.pause(300);
    return spot;
  };
  await assert.rejects(steady("second Top App", slowRead, { ...clock, timeout: 250 }), /to hold still/);
});

test("steady absorbs sub-point accessibility jitter around a resting node", async () => {
  const clock = fakeClock();
  const ys = [100, 100.125, 101, 100, 100.5];
  let read = 0;
  const node = await steady("jittery tile", async () => ({ x: 98, y: ys[read++ % ys.length], w: 83, h: 41 }), { ...clock, timeout: 2_000 });
  assert.ok(node);
  assert.equal(clock.now(), 320);
});

test("steady restarts its quiet time once small steps add up to real movement", async () => {
  const clock = fakeClock();
  let y = 100;
  await assert.rejects(
    steady("creeping row", async () => ({ x: 9, y: (y += 0.5), w: 172, h: 34 }), { ...clock, timeout: 1_000 }),
    /to hold still/,
  );
});

test("steady waits for a drag's source and target to rest in the same snapshot", async () => {
  const clock = fakeClock();
  const source = { x: 9, y: 262, w: 172, h: 34 };
  const targets = [{ x: 98, y: 60, w: 83, h: 41 }, { x: 98, y: 74, w: 83, h: 41 }, { x: 98, y: 86, w: 83, h: 41 }];
  let read = 0;
  const [from, onto] = await steady("source and target", async () => [source, targets[Math.min(read++, targets.length - 1)]], clock);
  assert.deepEqual(from, source);
  assert.deepEqual(onto, targets.at(-1));
  assert.ok(clock.now() >= 160 + 250);
});

test("sidebarHeaderButtons keeps narrow-sidebar address controls below a traffic-light caption row and excludes Top Apps", () => {
  const nodes = [
    { role: "AXButton", title: "Toggle Sidebar", x: 10, y: 38, w: 30, h: 30 },
    { role: "AXButton", title: "Site Controls", x: 14, y: 84, w: 22, h: 22 },
    { role: "AXButton", title: "Bookmark This Page", x: 126, y: 84, w: 22, h: 22 },
    { role: "AXButton", title: "Fixture tile", x: 10, y: 122, w: 72, h: 40 },
    { role: "AXButton", title: "Toolbar Action", x: 240, y: 18, w: 28, h: 28 },
  ];
  const titles = sidebarHeaderButtons(nodes, 160, 122).map((node) => node.title);
  assert.deepEqual(titles, ["Toggle Sidebar", "Site Controls", "Bookmark This Page"]);
});

test("sidebarAddressControls finds the leading site control and every configured trailing page action", () => {
  const site = { role: "AXButton", title: "Connection is not secure", x: 14, y: 84, w: 22, h: 22 };
  const secureSite = { role: "AXButton", title: "Site Controls", x: 14, y: 84, w: 22, h: 22 };
  const unrelated = [
    { role: "AXButton", title: "Toggle Sidebar", x: 10, y: 38, w: 30, h: 30 },
    { role: "AXButton", title: "Go Back", x: 44, y: 38, w: 24, h: 24 },
    { role: "AXButton", title: "Edit Address", x: 36, y: 84, w: 90, h: 22 },
    { role: "AXButton", title: "Copy URL as Markdown (⇧⌥⌘C)", x: 126, y: 84, w: 22, h: 22 },
  ];
  for (const title of [
    "Copy URL (⇧⌘C)",
    "Copy URL",
    "Bookmark This Page",
    "Bookmark This Page (⌘D)",
    "Edit Bookmark",
    "Edit Bookmark (⌘D)",
    "Remove Bookmark",
    "Share…",
    "Find on Page",
    "Find on Page (⌘F)",
  ]) {
    const trailing = { role: "AXButton", title, x: 126, y: 84, w: 22, h: 22 };
    assert.deepEqual(sidebarAddressControls([...unrelated, site, trailing]), { site, trailing });
  }
  const copyUrl = { role: "AXButton", title: "Copy URL (⇧⌘C)", x: 126, y: 84, w: 22, h: 22 };
  assert.deepEqual(sidebarAddressControls([...unrelated, secureSite, copyUrl]), { site: secureSite, trailing: copyUrl });
  assert.deepEqual(sidebarAddressControls([...unrelated, site]), { site, trailing: undefined });
  assert.deepEqual(sidebarAddressControls(unrelated), { site: undefined, trailing: undefined });
});
