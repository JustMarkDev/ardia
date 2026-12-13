import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { TYPED_TEXT, parseArgs, runSmoke } from "./smoke-gpui.mjs";
import { test } from "node:test";
import { makeTempDir, alive, fakeSway, fakeSwaymsg, fakeWtype, waylandApp, waylandOptions, failingWaylandSmoke } from "./smoke-gpui-fixtures.mjs";

test("a nearest engine's input gap with no web page open is a warning, and the smoke goes on to the page", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot);
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const res = await runSmoke({ ...waylandOptions(dir, out, procRoot, { wtype: fakeWtype(dir, { deafChrome: true }) }), allowChromeInputGap: true });
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.ok(res.results.some((line) => /^WARN  chrome input: .* \(allowed by --allow-chrome-input-gap\)$/.test(line)), res.results.join("\n"));
  assert.ok(res.results.some((line) => line.startsWith("PASS  keyboard: wtype typed")), res.results.join("\n"));
});

test("parseArgs takes --allow-chrome-input-gap", () => {
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out"]).allowChromeInputGap, false);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--allow-chrome-input-gap"]).allowChromeInputGap, true);
});

test("one click that reaches the page twice fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ swaymsg: fakeSwaymsg(dir, { clicks: 2 }) }), /pointer: one swaymsg click at \(480,180\) reached the page 2 times/);
});

test("a duplicate click that reaches the page late, during the keyboard stage, fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { lateClick: true }) }), /pointer: one swaymsg click at \(480,180\) reached the page 2 times by the end of the keyboard stage/);
});

test("sway is stopped and its runtime folder removed even when sway.log can't be written", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot);
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  mkdirSync(join(out, "sway.log"), { recursive: true });
  const res = await runSmoke(waylandOptions(dir, out, procRoot));
  const sway = JSON.parse(readFileSync(join(dir, "sway.json"), "utf8"));
  t.after(() => {
    if (alive(sway.pid)) process.kill(sway.pid, "SIGKILL");
  });
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.ok(res.results.some((line) => line.startsWith("INFO  could not write sway.log: ")), res.results.join("\n"));
  const stopped = Date.now() + 5_000;
  while (alive(sway.pid) && Date.now() < stopped) await new Promise((done) => setTimeout(done, 20));
  assert.equal(alive(sway.pid), false);
  assert.equal(existsSync(sway.env.XDG_RUNTIME_DIR), false);
  assert.ok(existsSync(join(out, "results.json")));
});

test("a click that never reaches the page fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ swaymsg: fakeSwaymsg(dir, { clicks: 0 }) }), /timed out after \d+ ms waiting for the page to count a click/);
});

test("a missing keyboard suffix still fails and releases the virtual keyboard", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { dropTail: 2 }) }), /keyboard: timed out .*it holds 'ardiawayland'/);
});

test("text the page sees twice fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { times: 2 }) }), new RegExp(`keyboard: wtype typed '${TYPED_TEXT}' once, but the field holds '${TYPED_TEXT}${TYPED_TEXT}'`));
});

test("a browser process that also maps the system libwayland fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, () => ({}), /the browser process \d+ maps \/.*libwayland-client\.so\.0, \/usr\/lib\/x86_64-linux-gnu\/libwayland-client\.so\.0\.22\.0, not only the packaged/, { strayLibrary: true });
});

test("a compositor without a virtual pointer fails the Wayland smoke before clicking", async (t) => {
  const { dir } = await failingWaylandSmoke(t, (dir) => ({ sway: fakeSway(dir, { globals: ["wl_seat"] }) }), /could not give the seat a pointer: the compositor offers no zwlr_virtual_pointer_manager_v1/);
  assert.equal(existsSync(join(dir, "swaymsg.log")), false);
});
