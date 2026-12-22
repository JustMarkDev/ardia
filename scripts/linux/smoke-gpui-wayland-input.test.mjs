import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import net from "node:net";
import { availableParallelism } from "node:os";
import { join } from "node:path";
import { NEW_TAB_KEYS, PAGE_TYPING_KEYS, TYPED_TEXT, focusedSwayView, parseArgs, runSmoke, tryConnectUnix, typingProblem, verifyPagesAfterLeavePage, verifyWaylandChromeInput } from "./smoke-gpui.mjs";
import { describe, test } from "node:test";
import { WTYPE_MODIFIER_KEYS, wtypeKeycodes, makeTempDir, alive, fakeSway, fakeSwaymsg, fakeWtype, swayTree, waylandApp, waylandOptions, failingWaylandSmoke, deafChromeOptions, toolClock, script } from "./smoke-gpui-fixtures.mjs";

describe("isolated wayland input smoke scenarios", { concurrency: Math.min(4, availableParallelism()) }, () => {
test("a nearest engine's input gap with no web page open is a warning, and the smoke goes on to the page", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  const runtime = waylandApp(dir, procRoot);
  writeFileSync(join(runtime, "libwayland-client.so.0"), "so");
  const res = await runSmoke({ ...waylandOptions(dir, out, procRoot, deafChromeOptions(dir)), allowChromeInputGap: true });
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.ok(res.results.some((line) => /^WARN  chrome input: .* \(allowed by --allow-chrome-input-gap\)$/.test(line)), res.results.join("\n"));
  assert.ok(res.results.some((line) => line.startsWith("PASS  keyboard: wtype typed")), res.results.join("\n"));
});

test("parseArgs takes --allow-chrome-input-gap", () => {
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out"]).allowChromeInputGap, false);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--allow-chrome-input-gap"]).allowChromeInputGap, true);
});

function browserWithLeavePage({ blocked = [], staysOnKeptPage = false } = {}) {
  const server = { url: "http://smoke/", leaveUrl: "http://leave/", log: [], events: (type, page) => server.log.filter((entry) => entry.type === type && entry.page === page) };
  const tabs = [{ id: "kept", url: server.url }];
  let active = "kept";
  let armed = false;
  let dialog = false;
  let now = 0;
  const report = (type, page) => server.log.push({ type, page: page === "kept" ? "" : page });
  const reach = (type) => {
    if (!(dialog && blocked.includes(type))) report(type, staysOnKeptPage && active === "after" ? "kept" : active);
  };
  return {
    server,
    clock: () => (now += 50),
    exited: () => null,
    stageTimeoutMs: 400,
    locate: async () => ({ x: 1, y: 1 }),
    click: async () => reach("click"),
    wheel: async () => reach("wheel"),
    keys: async (args) => {
      if (args.includes("w")) {
        tabs.splice(tabs.findIndex((tab) => tab.id === active), 1);
        dialog = armed;
        return;
      }
      reach("input");
      if (active === "leaving") {
        armed = true;
        report("leaveArmed", active);
      }
    },
    control: async (method, params) => {
      if (method === "activate_tab") active = params.tab;
      if (method !== "new_tab") return [...tabs];
      active = new URL(params.url).searchParams.get("page");
      tabs.push({ id: active, url: params.url });
      report("ready", active);
      return { tab: active };
    },
  };
}

test("pages that still take a click, a key and a wheel event after a leave page closed pass", async () => {
  const results = [];
  await verifyPagesAfterLeavePage({ ...browserWithLeavePage(), results });
  assert.match(results.join("\n"), /^PASS  leave page: /);
});

for (const [type, what] of [["click", "a click"], ["input", "a key"], ["wheel", "a wheel event"]]) {
  test(`pages that lose ${what} once a leave page closed fail`, async () => {
    const results = [];
    await assert.rejects(verifyPagesAfterLeavePage({ ...browserWithLeavePage({ blocked: [type] }), results }), new RegExp(`the page open before it to take ${what} after a page with a leave handler closed`));
    assert.deepEqual(results, []);
  });
}

test("input that keeps reaching the older page doesn't count for the new one", async () => {
  await assert.rejects(verifyPagesAfterLeavePage({ ...browserWithLeavePage({ staysOnKeptPage: true }), results: [] }), /a page opened afterwards to take a click/);
});

test("parseArgs checks the leave page unless told not to", () => {
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out"]).leavePage, true);
  assert.equal(parseArgs(["--app", "/tmp/app", "--out", "/tmp/out", "--no-leave-page"]).leavePage, false);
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
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { dropTail: 2 }) }), /keyboard: timed out .*it holds 'ardiawayland'\)/);
});

test("a page wtype that never types fails the keyboard stage once its tool budget runs out, so a hung tool can't stall the smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { stallTyping: true }), toolBudgetMs: 3000 }), new RegExp(`keyboard: timed out after 2000 ms waiting for the page to see '${TYPED_TEXT}' typed \\(it holds ''\\)`));
});

test("the fixtures' stage clock leaves out a fake tool's start and work, counts its idle hold, caps what one run can leave out, and adds at most one step per read", async (t) => {
  const dir = makeTempDir(t);
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const run = async (body, budgetMs) => {
    const clock = toolClock(dir, { budgetMs, stepMs: Infinity });
    script(join(dir, "grim"), body);
    const before = clock();
    const wall = performance.now();
    const child = spawn(join(dir, "grim"), [], { stdio: "ignore" });
    let closed = null;
    child.once("close", () => {
      closed = { counted: clock() - before, wall: performance.now() - wall };
    });
    for (const deadline = Date.now() + 30_000; !closed && Date.now() < deadline; ) {
      clock();
      await sleep(50);
    }
    assert.ok(closed, "the fake tool exited");
    return closed;
  };
  const slowStart = await run("await new Promise((resolve) => setTimeout(resolve, 800));\n", 60_000);
  assert.ok(slowStart.wall >= 800 && slowStart.counted < 300, JSON.stringify(slowStart));
  const idleHold = await run(`import { mkdirSync, writeFileSync } from "node:fs";\nmkdirSync(${JSON.stringify(join(dir, "tool-idle"))}, { recursive: true });\nwriteFileSync(${JSON.stringify(join(dir, "tool-idle"))} + "/" + process.pid, String(Date.now()));\nawait new Promise((resolve) => setTimeout(resolve, 800));\n`, 60_000);
  assert.ok(idleHold.counted >= 700, JSON.stringify(idleHold));
  const hung = await run("await new Promise((resolve) => setTimeout(resolve, 800));\n", 100);
  assert.ok(hung.counted >= 600, JSON.stringify(hung));
  const clock = toolClock(dir, { stepMs: 250 });
  const before = clock();
  for (const deadline = Date.now() + 600; Date.now() < deadline; ) await sleep(50);
  assert.ok(clock() - before <= 250, "one read after a long starved gap counts one step at most");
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
  assert.equal(existsSync(join(dir, "idle-keyboard")), false);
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
  assert.deepEqual(NEW_TAB_KEYS, ["-M", "ctrl", "-k", "t", "-m", "ctrl"]);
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
    return { stageTimeoutMs: 400 };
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

test("sway focus on another app cannot authorize Ctrl+T", async (t) => {
  const dir = makeTempDir(t);
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  const tools = { swaymsg: fakeSwaymsg(dir, { appId: "other" }), wtype: fakeWtype(dir), stageTimeoutMs: 0 };
  await assert.rejects(verifyWaylandChromeInput({ sway, keyboardReady: () => true, listTabs: async () => [], exited: () => null, results: [], tools }), /focus is on pid 4242, app_id other/);
  assert.equal(existsSync(join(dir, "wtype.log")), false);
});

test("sway focus alone never authorizes Ctrl+T, even when the virtual keyboard is present", async (t) => {
  const dir = makeTempDir(t);
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  writeFileSync(join(dir, "idle-keyboard"), "present");
  let now = 0;
  const results = [];
  const tools = { swaymsg: fakeSwaymsg(dir), wtype: fakeWtype(dir), stageTimeoutMs: 2000, clock: () => now };
  const keyboardReady = () => {
    now += 2000;
    return false;
  };
  await assert.rejects(verifyWaylandChromeInput({ sway, keyboardReady, listTabs: async () => [{}], exited: () => null, results, tools }), /GPUI.*keyboard.*2000 ms/);
  assert.equal(existsSync(join(dir, "wtype.log")), false);
});

test("a virtual keyboard hold that starts slower than the readiness deadline still lets GPUI take the keyboard before Ctrl+T", async (t) => {
  const dir = makeTempDir(t);
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  const tools = { swaymsg: fakeSwaymsg(dir), wtype: fakeWtype(dir, { slowStartMs: 2100 }), stageTimeoutMs: 2000, clock: toolClock(dir) };
  const hold = spawn(tools.wtype, ["-"], { stdio: ["pipe", "ignore", "ignore"] });
  t.after(() => hold.stdin.end());
  const results = [];
  const listTabs = async () => (existsSync(join(dir, "chrome-keys")) ? [{}, {}] : [{}]);
  await verifyWaylandChromeInput({ sway, keyboardReady: () => existsSync(join(dir, "idle-keyboard")), listTabs, exited: () => null, results, tools });
  assert.ok(results.includes("PASS  chrome input: GPUI received modifiers on the focused Wayland keyboard"), results.join("\n"));
  assert.ok(results.includes("PASS  chrome input: with no web page open, wtype typed Ctrl+T into Ardia and it opened a tab (1 -> 2)"), results.join("\n"));
});

test("Ctrl+T waits for GPUI and shares one deadline across tab polls without retyping", async (t) => {
  const dir = makeTempDir(t);
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  let now = 0;
  let ready = false;
  const keyboardReady = () => {
    assert.equal(existsSync(join(dir, "wtype.log")), false);
    now += 1000;
    ready = now >= 2000;
    return ready;
  };
  writeFileSync(join(dir, "idle-keyboard"), "present");
  const budgets = [];
  const listTabs = async (budget) => {
    assert.ok(ready, "sample the baseline only after GPUI has keyboard focus");
    if (!existsSync(join(dir, "wtype.log"))) return [{}];
    budgets.push(budget);
    now += 1000;
    return budgets.length === 3 ? [{}, {}] : [{}];
  };
  const tools = { swaymsg: fakeSwaymsg(dir), wtype: fakeWtype(dir), stageTimeoutMs: 3000, clock: () => now };
  await verifyWaylandChromeInput({ sway, keyboardReady, listTabs, exited: () => null, results: [], tools });
  assert.deepEqual(budgets, [3000, 2000, 1000]);
  assert.equal(readFileSync(join(dir, "wtype.log"), "utf8").trim().split("\n").length, 1);
});

test("only the final list_tabs request's own deadline counts as a Ctrl+T input gap", async (t) => {
  const dir = makeTempDir(t);
  const path = join(dir, "control.sock");
  const server = net.createServer((socket) => socket.resume());
  await new Promise((resolve) => server.listen(path, resolve));
  t.after(() => server.close());
  const client = await tryConnectUnix(path);
  t.after(() => client.close());
  const sway = { name: "wayland-1", runtimeDir: dir, ipc: join(dir, "sway-ipc.sock") };
  writeFileSync(join(dir, "idle-keyboard"), "present");
  let id = 0;
  const check = async (allowGap, error) => {
    let now = 0;
    const results = [];
    const tools = { swaymsg: fakeSwaymsg(dir), wtype: fakeWtype(dir), stageTimeoutMs: 0.5, clock: () => now };
    const listTabs = async (budget) => {
      if (budget === undefined) return [{}];
      assert.equal(budget, 1);
      now += budget;
      if (error) throw error;
      return client.request(++id, "list_tabs", {}, budget);
    };
    await verifyWaylandChromeInput({ sway, keyboardReady: () => true, listTabs, exited: () => null, results, allowGap, tools });
    return results.at(-1);
  };
  assert.match(await check(true), /^WARN  chrome input: .*still has 1 tab.*--allow-chrome-input-gap/);
  await assert.rejects(check(false), /chrome input: .*still has 1 tab/);
  for (const code of ["closed", "timeout"]) {
    const error = Object.assign(new Error("control method list_tabs failed"), { code });
    await assert.rejects(check(true, error), (caught) => caught === error);
  }
});

test("keystrokes a slow software-rendered page folds into fewer input events still pass, since the field holds the text exactly once", async (t) => {
  const dir = makeTempDir(t);
  const out = join(dir, "out");
  const procRoot = join(dir, "proc");
  writeFileSync(join(waylandApp(dir, procRoot), "libwayland-client.so.0"), "so");
  const res = await runSmoke(waylandOptions(dir, out, procRoot, { wtype: fakeWtype(dir, { coalesce: 3 }) }));
  assert.equal(res.ok, true, res.results.join("\n"));
  assert.ok(res.results.includes(`PASS  keyboard: wtype typed '${TYPED_TEXT}' through a virtual keyboard and the focused field holds it exactly once (5 input events)`), res.results.join("\n"));
});

test("one keystroke that fires two input events fails the Wayland smoke", async (t) => {
  await failingWaylandSmoke(t, (dir) => ({ wtype: fakeWtype(dir, { echoAt: 4 }) }), new RegExp(`keyboard: wtype typed '${TYPED_TEXT}', but input event 6 of 15 held 'ardia' after 'ardia', with no new character`));
});

test("typingProblem accepts any strictly growing run of prefixes that ends on the typed text and names the first event that breaks it", () => {
  assert.equal(typingProblem(["a", "ab", "abc"], "abc"), null);
  assert.equal(typingProblem(["ab", "abc"], "abc"), null);
  assert.equal(typingProblem(["abc"], "abc"), null);
  assert.equal(typingProblem([], "abc"), "wtype typed 'abc', but the last input event held ''");
  assert.equal(typingProblem(["a", "ab"], "abc"), "wtype typed 'abc', but the last input event held 'ab'");
  assert.equal(typingProblem(["a", "a", "abc"], "abc"), "wtype typed 'abc', but input event 2 of 3 held 'a' after 'a', with no new character");
  assert.equal(typingProblem(["ab", "a", "abc"], "abc"), "wtype typed 'abc', but input event 2 of 3 held 'a' after 'ab', with no new character");
  assert.equal(typingProblem(["a", "aa", "abc"], "abc"), "wtype typed 'abc', but input event 2 of 3 held 'aa'");
});
});
