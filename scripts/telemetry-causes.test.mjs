import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { getDefaultAutoSelectFamilyAttemptTimeout, setDefaultAutoSelectFamilyAttemptTimeout } from "node:net";
import { test } from "node:test";
import { checkQuery, parseSchema } from "./telemetry-schema-check.mjs";
import { buildsSql, crashCause, crashesSql, failureCause, failuresSql, freezeCause, freezeStack, freezesSql, newerFirst, peopleSql, pickBuilds, report, topCauses } from "./telemetry-causes.mjs";
import { shortName } from "../apps/dashboard/src/lib/memory-stop.ts";

const freeze = (fields) => ({ cause: "", wait: "", activity: "unattributed", frames: "", late_frames: "", images: "", ...fields });
const frame = (name, { resolved = true, in_app = false, module = "AppKit", image_offset = "0x1" } = {}) => ({ function: name, resolved, in_app, module, image_offset });
const ours = (offset) => frame(`Ardia + ${offset}`, { resolved: false, in_app: true, module: "Ardia", image_offset: offset });
const crash = (type, innermostFirst, fields = {}) => ({
  process: "browser", signal: "SIGTRAP", fatal_at: "", layout_exception: "", objc_exception: "", near_null: "", compositor_hang: "", images: "",
  list: JSON.stringify([{ type, stacktrace: { frames: innermostFirst.slice().reverse() } }]), ...fields,
});

test("builds sort by version, a release after its own nightlies", () => {
  assert.deepEqual(["0.2.52", "0.2.53-nightly.2", "0.2.53", "0.2.53-nightly.10"].sort(newerFirst), ["0.2.53", "0.2.53-nightly.10", "0.2.53-nightly.2", "0.2.52"]);
  const rows = [["0.2.53-nightly.3", "9"], ["0.2.53-nightly.2", "80"], ["0.2.52", "900"], ["0.2.53-nightly.1", "70"], ["158.0.8127.88", "40"]];
  assert.deepEqual(pickBuilds(rows), { chosen: "0.2.53-nightly.2", before: "0.2.53-nightly.1" });
  assert.deepEqual(pickBuilds(rows, "0.2.53-nightly.3"), { chosen: "0.2.53-nightly.3", before: "0.2.53-nightly.2" });
  assert.deepEqual(pickBuilds([]), { chosen: null, before: null });
});

test("both freeze frame formats read innermost first", () => {
  const older = JSON.stringify([{ module: "Ardia", image_offset: "0x2" }, { module: "system", image_offset: "0x1" }]);
  assert.deepEqual(freezeStack(older), freezeStack("s1 A2"));
  assert.deepEqual(freezeStack("not frames"), []);
});

test("a freeze is actionable when it names work, a function or a measured activity", () => {
  assert.deepEqual(freezeCause(freeze({ cause: "sheet_slide", wait: "run_loop" })), { label: "sheet_slide · run_loop", actionable: true });
  assert.deepEqual(freezeCause(freeze({ activity: "window_open_main" })), { label: "during window_open_main", actionable: true });
  const inApp = freeze({ cause: "app_code", wait: "cpu", frames: "s1 A2" });
  assert.deepEqual(freezeCause(inApp), { label: "app_code · unattributed · Ardia + 0x2", actionable: false });
  assert.deepEqual(freezeCause(inApp, () => "ardia_ui::layout"), { label: "app_code · cpu · ardia_ui::layout", actionable: true });
  assert.equal(freezeCause(freeze({ cause: "system_other" })).actionable, false);
  assert.equal(freezeCause(freeze({ activity: "frame_main" })).actionable, false);
});

test("a freeze seen only in the event loop has no cause, however well its frames are named", () => {
  const names = { "0x1": "__64-[CrApplication nextEventMatchingMask:untilDate:inMode:dequeue:]_block_invoke", "0x2": "base::MessagePumpNSApplication::DoRun(base::MessagePump::Delegate*)", "0x3": "ardia_ui::sidebar::layout", "0x4": "base::apple::CallWithEHFrame(void () block_pointer)" };
  const name = (_, frame) => names[frame.offset];
  assert.deepEqual(freezeCause(freeze({ frames: "s9 C4 C1 C2" }), name), { label: "no cause · unattributed · in the event loop", actionable: false });
  assert.deepEqual(freezeCause(freeze({ frames: "s9 C1 A3 C2" }), name), { label: "ardia_ui::sidebar::layout", actionable: true });
});

test("an allocator or lock is never the cause: the caller that used it is", () => {
  const names = { "0x1": "partition_alloc::PartitionRoot::Alloc(unsigned long)", "0x2": "_RNvMs1_NtCskzy3BtwVOo_11parking_lot9raw_mutexNtB5_8RawMutex9lock_slow", "0x3": "content::ContentMainRunnerImpl::Run()", "0x4": "tabs::Restore(int)" };
  const name = (_, frame) => names[frame.offset];
  assert.equal(freezeCause(freeze({ frames: "C1 A2 C4 C3" }), name).label, "tabs::Restore");
  assert.equal(freezeCause(freeze({ frames: "C1 A2 C3" }), name).actionable, false);
  names["0x1"] = "<redacted>";
  assert.equal(freezeCause(freeze({ frames: "C1 C4" }), name).label, "tabs::Restore");
  assert.equal(freezeCause(freeze({ frames: "C1 C3" }), name).actionable, false);
});

test("a function name loses its arguments and templates, never itself", () => {
  for (const [long, short] of [
    ["remote_cocoa::SelectFileDialogBridge::Show(remote_cocoa::mojom::SelectFileDialogType, std::__Cr::basic_string<char16_t, std::a<b>> const&)", "remote_cocoa::SelectFileDialogBridge::Show"],
    ["void v8::internal::MarkingVisitorBase<v8::internal::Concurrent>::ProcessObject<v8::Slot>(v8::Tagged<v8::Heap>)", "v8::internal::MarkingVisitorBase::ProcessObject"],
    ["-[NativeWidgetMacNSWindow _regularMinimizeToDock]", "-[NativeWidgetMacNSWindow _regularMinimizeToDock]"],
    ["invocation function for block in armed_panels::Hook(objc_class*)", "armed_panels::Hook"],
    ["PopoverHost.update(json:)", "PopoverHost.update"],
    ["<redacted>", "<redacted>"],
    ["(anonymous namespace)::Watcher::Notify((anonymous namespace)::Kind)", "Watcher::Notify"],
    ["decltype(auto) std::invoke<int (*)(int)>(int)", "std::invoke"],
    ["_RNvNtNtCs1ZcyiaAsg7h_11miniz_oxide7deflate4core14compress_inner", "miniz_oxide::deflate::core::compress_inner"],
    ["_RNCINvNtNtCsjU7aDwEVQY6_9ardia_app8platform12sync_actions12panel_answerNCNvB4_10save_panel0E0B8_", "ardia_app::platform::sync_actions::panel_answer::save_panel"],
  ]) assert.equal(shortName(long), short);
});

test("an uncaught exception is named by the system calls nearest our code, not by the exception machinery", () => {
  const thrown = crash("NSException", [
    frame("__exceptionPreprocess"), frame("Chromium Framework + 0x9", { resolved: false, in_app: true, module: "Chromium Framework" }), frame("objc_exception_throw"),
    frame("-[NSCalendarDate initWithCoder:]"), frame("-[NSPopover setAnchorEdge:]"), frame("_NSPopoverPositionOnScreen"), ours("0x33f09cc"), ours("0x5"),
  ]);
  assert.deepEqual(crashCause(thrown), { label: "browser · uncaught exception · -[NSPopover setAnchorEdge:] < _NSPopoverPositionOnScreen", actionable: true, detail: "Ardia + 0x33f09cc" });
  assert.match(crashCause(thrown, () => "popover::reposition").label, /< popover::reposition$/);
});

test("an exception with no stack of its own is placed by the crash stack behind it", () => {
  const entry = (type, frames) => ({ type, stacktrace: { frames: frames.slice().reverse() } });
  const row = (...entries) => ({ ...crash("x", []), list: JSON.stringify(entries) });
  const stack = [frame("__pthread_kill"), frame("abort"), frame("-[PopoverHost update:]", { in_app: true, module: "Ardia" })];
  assert.deepEqual(crashCause(row(entry("NSException", []), entry("EXC_CRASH", stack))), { label: "browser · uncaught exception · -[PopoverHost update:]", actionable: true, detail: "" });
  assert.match(crashCause(row(entry("NSException", [frame("-[Thrower go]", { in_app: true })]), entry("EXC_CRASH", stack))).label, /· -\[Thrower go\]$/);
  for (const other of ["PostedTask", "StalledCompositor"]) assert.equal(crashCause(row(entry("EXC_CRASH", []), entry(other, stack))).actionable, false);
});

test("a function the crash report already named needs no symbols", () => {
  const named = crash("EXC_BREAKPOINT", [frame("-[PopoverHost update:]", { in_app: true, module: "Ardia" })]);
  assert.deepEqual(crashCause(named), { label: "browser · failed check · -[PopoverHost update:]", actionable: true, detail: "" });
  assert.match(crashCause(named, () => "PopoverHost.update(json:)").label, /· PopoverHost\.update$/);
});

test("an out-of-memory crash is named by what asked for the memory, not by the stop they all share", () => {
  const names = { "0x1": "partition_alloc::internal::OnNoMemoryInternal(unsigned long)", "0x2": "partition_alloc::internal::OnNoMemory(unsigned long)", "0x3": "blink::StringImpl::CreateUninitialized(unsigned int)", "0x4": "rx::ContextMtl::setupDraw()" };
  const name = (_, frame) => names[frame.offset];
  assert.deepEqual(crashCause(crash("EXC_BREAKPOINT", [ours("0x1"), ours("0x2"), ours("0x3")], { process: "renderer" }), name), { label: "renderer · out of memory · blink::StringImpl::CreateUninitialized", actionable: true, detail: "" });
  assert.equal(crashCause(crash("EXC_BREAKPOINT", [ours("0x1"), ours("0x2"), ours("0x4")], { process: "gpu" }), name).label, "gpu · out of memory · rx::ContextMtl::setupDraw");
  assert.deepEqual(crashCause(crash("EXC_BREAKPOINT", [ours("0x1"), ours("0x2"), ours("0x9")]), name), { label: "browser · out of memory · Ardia + 0x9", actionable: false, detail: "" });
  assert.equal(crashCause(crash("EXC_BREAKPOINT", [ours("0x1"), ours("0x3")])).label, "browser · failed check · Ardia + 0x1");
});

test("only the innermost frame is where the code was; every other one is where a call returns to", () => {
  const asked = [];
  crashCause(crash("EXC_BREAKPOINT", [ours("0x1"), ours("0x2")]), (_, frame) => void asked.push([frame.offset, frame.returns]));
  assert.deepEqual(asked.slice(0, 2), [["0x1", false], ["0x2", true]]);
  assert.deepEqual(freezeStack("s1 A2").map((f) => f.returns), [false, true]);
});

test("crash reasons come from fixed fields, and an offset alone is not a cause", () => {
  assert.deepEqual(crashCause(crash("EXC_BREAKPOINT", [ours("0x7")])), { label: "browser · failed check · Ardia + 0x7", actionable: false, detail: "" });
  assert.equal(crashCause(crash("EXC_BAD_ACCESS", [ours("0x7")], { near_null: "true" })).label, "browser · null pointer · Ardia + 0x7");
  assert.equal(crashCause(crash("EXC_BREAKPOINT", [ours("0x7")], { fatal_at: "render_frame.cc:12" })).actionable, true);
  assert.equal(crashCause(crash("Crash", [], { signal: "EXCEPTION_ACCESS_VIOLATION", process: "gpu" })).label, "gpu · bad memory access");
  assert.equal(crashCause({ ...crash("x", []), list: "broken" }).actionable, false);
});

test("the same known crash at another offset is one cause, compared across builds", async () => {
  const [now, was] = ["0.2.53-nightly.3", "0.2.53-nightly.2"];
  const list = (offset) => JSON.stringify([{ type: "EXC_BREAKPOINT", stacktrace: { frames: [ours(offset)] } }]);
  const row = (version, person, offset, at) => [version, "macOS", person, "browser", "SIGTRAP", at, "", "", "", "", list(offset), ""];
  const answers = [
    [/GROUP BY app_version$/, [[now, "100"], [was, "100"]]],
    [/GROUP BY build, os$/, [[now, "macOS", "100"], [was, "macOS", "100"]]],
    [/crash_process/, [row(now, "a", "0x7", "render_frame.cc:12"), row(was, "b", "0x9", "render_frame.cc:12"), row(now, "a", "0x5", "")]],
    [/./, []],
  ];
  const { causes } = (await topCauses({ query: async (sql) => answers.find(([match]) => match.test(sql))[1] })).sections.crashes;
  assert.deepEqual(causes.map((c) => [c.cause, c.detail, c.before_per_1000, c.is_new]), [
    ["browser · engine check render_frame.cc:12", "Ardia + 0x7", 10, false],
    ["browser · failed check · Ardia + 0x5", "", null, false],
  ]);
});

test("a crash belongs to the version that crashed, and rates count everyone seen on a build", () => {
  const crashes = crashesSql(["0.2.53-nightly.3"], 24);
  assert.equal(crashes.split("multiIf(properties['crashed_version'] != '', properties['crashed_version'], properties['source'] = 'native_crash', 'unknown', app_version)").length, 3, "a browser crash with no version stays unknown, never the build that sent it");
  assert.doesNotMatch(buildsSql(24), /event\s*=/);
  const people = peopleSql(["0.2.53-nightly.3"], 24);
  const [everyone, crashed] = people.split("UNION ALL");
  assert.doesNotMatch(everyone, /event\s*=|properties/);
  const [, version] = /^SELECT (multiIf\(.*?\)), os/.exec(crashes);
  const [, rows] = crashes.split("WHERE ");
  assert.ok(crashed.includes(`SELECT ${version} AS build`) && crashed.includes(`WHERE ${rows}`), "whoever counts as crashed on a build is one of its people");
});

test("crashes and the people who had them are both picked and named by build ID", () => {
  const builds = new Map([["a12873d9-0b4f-311a-8f79-151809b3966a", "0.2.53-nightly.2"]]);
  for (const sql of [crashesSql, peopleSql]) {
    const byBuild = sql(["0.2.53-nightly.3"], 24, builds);
    assert.equal(byBuild.split("transform(").length, 3, "named and picked");
    assert.match(byBuild, /AND transform\(.*\) IN \('0\.2\.53-nightly\.3'\)/);
  }
});

test("a crash whose report names a newer version counts for the build that ran, and says so", async () => {
  const [now, was, id] = ["0.2.53-nightly.3", "0.2.53-nightly.2", "a12873d9-0b4f-311a-8f79-151809b3966a"];
  const asked = [];
  const answers = [
    [/GROUP BY app_version$/, [[now, "100"], [was, "100"]]],
    [/^SELECT DISTINCT app_version/, [[now], [was], ["0.2.52"]]],
    [/ AS ran, count/, [[now, was, "1", "1"], ["unknown", was, "2", "1"]]],
    [/./, []],
  ];
  const query = async (sql) => {
    asked.push(sql);
    return answers.find(([match]) => match.test(sql))[1];
  };
  const resolver = async (versions) => {
    assert.deepEqual(versions, [now, was, "0.2.52"]);
    return new Map([[id, was]]);
  };
  const found = await topCauses({ query, resolver });
  const byBuild = asked.filter((sql) => sql.includes(`['${id}'], ['${was}']`));
  assert.equal(byBuild.length, 3, "the crashes, the people and the mismatches all go by build ID");
  const text = report(found);
  assert.match(text, /1 crash from 0\.2\.53-nightly\.2 by build ID, though the report says 0\.2\.53-nightly\.3/);
  assert.match(text, /2 crashes from 0\.2\.53-nightly\.2 by build ID, though the report says unknown/);
  assert.match(report(await topCauses({ query })), /No published build IDs were read/);
});

test("how a page ended is not why it ended", () => {
  assert.equal(failureCause({ event: "page_process_gone", reason: "killed" }).actionable, false);
  assert.equal(failureCause({ event: "page_process_gone", reason: "launchFailed" }).actionable, true);
  assert.deepEqual(failureCause({ event: "page_process_gone", reason: "unknown" }), { label: "page_process_gone · no reason", actionable: false });
});

test("causes rank by people, compare rates, and never compare a bare offset across builds", async () => {
  const [now, was] = ["0.2.53-nightly.3", "0.2.53-nightly.2"];
  const row = (version, person, cause, frames = "") => [version, "macOS", person, cause, "run_loop", "unattributed", frames, "", ""];
  const answers = [
    [/GROUP BY app_version$/, [[now, "100"], [was, "50"]]],
    [/GROUP BY build, os$/, [[now, "macOS", "100"], [was, "macOS", "50"]]],
    [/'app_freeze'/, [
      row(now, "a", "sheet_slide"), row(now, "a", "sheet_slide"), row(now, "b", "sheet_slide"), row(was, "c", "sheet_slide"),
      row(now, "a", "file_panel"), row(now, "a", "", "A1"), row(was, "b", "dock_restore"),
    ]],
    [/./, []],
  ];
  const found = await topCauses({ query: async (sql) => answers.find(([match]) => match.test(sql))[1] });
  const { causes, events, actionable } = found.sections.freezes;
  assert.deepEqual([events, actionable], [5, 4]);
  assert.deepEqual(causes.map((c) => [c.cause, c.people, c.events, c.per_1000, c.before_per_1000, c.is_new]), [
    ["sheet_slide · run_loop", 2, 3, 20, 20, false],
    ["file_panel · run_loop", 1, 1, 10, 0, true],
    ["run_loop · unattributed · Ardia + 0x1", 1, 1, 10, null, false],
  ]);
  assert.match(report(found), /80% of 5 have an actionable cause/);
});

test("a failed query is an error, never an empty list", async () => {
  await assert.rejects(topCauses({ query: async () => { throw new Error("ClickHouse: 500"); } }), /500/);
  await assert.rejects(topCauses({ query: async () => [], build: "0.2.53' OR 1" }), /not a version/);
});

test("a slow connection gets seconds, not Node's 250 ms, before a query fails", async (t) => {
  const { clickhouse } = await import("./telemetry-env.mjs");
  const before = getDefaultAutoSelectFamilyAttemptTimeout();
  t.after(() => setDefaultAutoSelectFamilyAttemptTimeout(before));
  t.mock.method(globalThis, "fetch", async () => new Response('{"data":[]}'));
  await clickhouse("SELECT 1").catch(() => {});
  assert.ok(getDefaultAutoSelectFamilyAttemptTimeout() >= 5000);
});

test("every field the queries read is one the app sends", () => {
  const schema = parseSchema(readFileSync(new URL("../telemetry/schema.toml", import.meta.url), "utf8"));
  for (const sql of [crashesSql, failuresSql, freezesSql]) checkQuery(schema, "scripts/telemetry-causes.mjs", sql(["0.2.53-nightly.3"], 24));
});
