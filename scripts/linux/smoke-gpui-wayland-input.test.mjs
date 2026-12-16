import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { NEW_TAB_KEYS, PAGE_TYPING_KEYS, TYPED_TEXT, focusedSwayView, parseArgs, runSmoke, verifyWaylandChromeInput } from "./smoke-gpui.mjs";
import { test } from "node:test";
import { WTYPE_MODIFIER_KEYS, wtypeKeycodes, makeTempDir, alive, fakeSway, fakeSwaymsg, fakeWtype, swayTree, waylandApp, waylandOptions, failingWaylandSmoke, typingDoneClock } from "./smoke-gpui-fixtures.mjs";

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
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { dropTail: 2 }), keyboardClock: typingDoneClock(dir) }), /keyboard: timed out .*it holds 'ardiawayland'\)/);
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

test("focusedSwayView finds only a focused window with a pid in a sway tree", () => {
  assert.deepEqual(focusedSwayView(swayTree({ mapped: true, pid: 77 })), { pid: 77, appId: "ardia", name: "Ardia" });
  assert.equal(focusedSwayView(swayTree({ mapped: false })), null, "a focused empty workspace is not a window");
  const split = swayTree({ mapped: true });
  const workspace = split.nodes[1].nodes[0];
  workspace.nodes = [{ type: "con", name: null, focused: true, layout: "splith", nodes: [{ ...workspace.nodes[0], focused: false }], floating_nodes: [] }];
  assert.equal(focusedSwayView(split), null, "a focused split container has no pid of its own");
  const floating = swayTree({ mapped: false });
  floating.nodes[1].nodes[0].focused = false;
  floating.nodes[1].nodes[0].floating_nodes = [{ type: "floating_con", name: "Ardia", focused: true, pid: 9, window_properties: { class: "Ardia" }, nodes: [], floating_nodes: [] }];
  assert.deepEqual(focusedSwayView(floating), { pid: 9, appId: "Ardia", name: "Ardia" });
  assert.equal(focusedSwayView(null), null);
});

test("Ctrl+T with no web page open waits for sway to focus Ardia's window before typing", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  writeFileSync(join(waylandApp(dir, procRoot), "libwayland-client.so.0"), "so");
  const res = await runSmoke(waylandOptions(dir, out, procRoot, { swaymsg: fakeSwaymsg(dir, { mapAfter: 2 }) }));
  assert.equal(res.ok, true, res.results.join("\n"));
  const polls = readFileSync(join(dir, "swaymsg-tree.log"), "utf8").trim().split("\n").map((line) => JSON.parse(line));
  assert.equal(polls.length, 3);
  assert.ok(polls.every((poll) => poll.args.join(" ") === `-s ${poll.swaysock} -t get_tree -r` && poll.wayland === "wayland-1"));
  assert.ok(res.results.includes("PASS  chrome input: sway focused Ardia's window (pid 4242, app_id ardia) before any key was typed"), res.results.join("\n"));
  assert.ok(res.results.includes("PASS  chrome input: with no web page open, wtype typed Ctrl+T into Ardia and it opened a tab (0 -> 1)"), res.results.join("\n"));
});

test("wtypeKeycodes numbers keys the way wtype builds its keymap, in first-use order from 1", () => {
  assert.deepEqual(wtypeKeycodes(["-s", "1000", "-M", "ctrl", "-k", "t", "-m", "ctrl"]), [{ name: "t", code: 1 }]);
  assert.deepEqual(wtypeKeycodes(["-k", "Shift_L", "-d", "30", "aba", "-"]), [{ name: "Shift_L", code: 1 }, { name: "a", code: 2 }, { name: "b", code: 3 }, { name: "a", code: 2 }]);
  assert.deepEqual(wtypeKeycodes(["-k", "t", "t"]), [{ name: "t", code: 1 }, { name: "t", code: 2 }]);
});

test("a key Ardia claims from the Ctrl+T wtype can only alias a modifier the page's wtype presses first, since wtype sends every key at time 0", () => {
  const modifiers = new Set(WTYPE_MODIFIER_KEYS);
  const claimed = wtypeKeycodes(NEW_TAB_KEYS).filter((key) => !modifiers.has(key.name));
  assert.deepEqual(claimed, [{ name: "t", code: 1 }]);
  const page = wtypeKeycodes(PAGE_TYPING_KEYS);
  for (const key of claimed) {
    const aliased = page.find((pressed) => pressed.code === key.code);
    assert.ok(!aliased || modifiers.has(aliased.name), `Ctrl+T's '${key.name}' (keycode ${key.code}) would swallow the page's first '${aliased?.name}'`);
  }
  assert.deepEqual(page.map((key) => key.name).join(""), `Shift_L${TYPED_TEXT}`);
});

test("a key Ardia still holds a claim on swallows the first page letter wtype types at that keycode, as on CI", async (t) => {
  await failingWaylandSmoke(t, (dir) => {
    writeFileSync(join(dir, "claimed-keycodes"), JSON.stringify([wtypeKeycodes(PAGE_TYPING_KEYS)[1].code]));
    return { stageTimeoutMs: 400, keyboardClock: typingDoneClock(dir) };
  }, new RegExp(`keyboard: timed out after 400 ms waiting for the page to see '${TYPED_TEXT}' typed \\(it holds '${TYPED_TEXT.slice(1)}'\\)`));
});

test("the Ctrl+T check leaves Ardia a claim only on the keycode the page's wtype spends on Shift", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  writeFileSync(join(waylandApp(dir, procRoot), "libwayland-client.so.0"), "so");
  const res = await runSmoke(waylandOptions(dir, out, procRoot));
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.ok(res.results.includes(`PASS  keyboard: wtype typed '${TYPED_TEXT}' through a virtual keyboard and the focused field holds it exactly once (${TYPED_TEXT.length} input events)`), res.results.join("\n"));
  assert.deepEqual(JSON.parse(readFileSync(join(dir, "claimed-keycodes"), "utf8")), []);
});

test("a window sway never focuses fails the Wayland smoke before wtype types Ctrl+T", async (t) => {
  const { dir } = await failingWaylandSmoke(t, (dir) => ({ swaymsg: fakeSwaymsg(dir, { mapAfter: Infinity }), stageTimeoutMs: 400 }), /chrome input: sway focused no Ardia window within 400 ms \(focus is on the workspace '1', not on a window\), so wtype has no window to type Ctrl\+T into/);
  assert.equal(existsSync(join(dir, "wtype.log")), false);
  assert.equal(existsSync(join(dir, "page-origin")), false);
});

test("a window sway never focuses is a warning under --allow-chrome-input-gap, and no key is typed", async (t) => {
  const dir = makeTempDir(t);
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  const results = [];
  let listed = 0;
  await verifyWaylandChromeInput({ sway, listTabs: async () => { listed += 1; return []; }, exited: () => null, results, allowGap: true, tools: { swaymsg: fakeSwaymsg(dir, { mapAfter: Infinity }), wtype: fakeWtype(dir), stageTimeoutMs: 400 } });
  assert.deepEqual(results, ["WARN  chrome input: sway focused no Ardia window within 400 ms (focus is on the workspace '1', not on a window), so wtype has no window to type Ctrl+T into (allowed by --allow-chrome-input-gap)"]);
  assert.equal(listed, 0);
  assert.equal(existsSync(join(dir, "wtype.log")), false);
});

test("Ardia exiting while sway has not focused its window fails the chrome input stage at once", async (t) => {
  const dir = makeTempDir(t);
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  let polls = 0;
  const exited = () => (polls++ >= 1 ? { code: 3, signal: null } : null);
  await assert.rejects(verifyWaylandChromeInput({ sway, listTabs: async () => [], exited, results: [], allowGap: true, tools: { swaymsg: fakeSwaymsg(dir, { mapAfter: Infinity }), wtype: fakeWtype(dir), stageTimeoutMs: 30_000 } }), /Ardia exited early \(code=3, signal=null\) while waiting for sway to focus its window/);
  assert.equal(existsSync(join(dir, "wtype.log")), false);
});
