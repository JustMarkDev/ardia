#!/usr/bin/env node
import { existsSync, realpathSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const HELP = `Ranks what froze, crashed or failed by how many people it reached, and compares a build with the one before it.

  node scripts/telemetry-causes.mjs [--build <version>] [--against <version>] [--hours <n>] [--top <n>] [--names] [--json]

Without --build it takes the newest nightly with at least 25 people in the window, and the nightly before it. Each row
is one cause: how many people hit it, how many per 1,000 people on that build, the same rate on the build before, and
whether it is new. A cause is actionable when it names a kind of work, a function or a place to look; each heading says
what share of the events are. An offset means something else in every build, so a cause that is only an offset is never
compared or called new.

Reads ClickHouse with ~/.config/ardia/telemetry.env and writes nothing. --names downloads that build's published symbols
once (kept in dist/frame-symbols) and shows function names instead of offsets. Exits 3 when a query fails.`;

const NIGHTLY = /^\d+\.\d+\.\d+-nightly\.\d+$/;
const BUILD = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;
const MIN_PEOPLE = 25;
const COMPACT = /^[ACso][0-9a-f]{1,13}( [ACso][0-9a-f]{1,13})*$/;
const IMAGES = { A: "Ardia", C: "Chromium Framework", s: "system", o: "other" };
const THROW = "objc_exception_throw";
const MACHINERY = /^(__exceptionPreprocess|objc_exception_(throw|rethrow)|[-+]\[NSException |-\[NSAssertionHandler |[-+]\[NSApplication (_crashOnException:|reportException:)|_*pthread_kill|raise$|gsignal$|_*abort|__assert_rtn|_objc_terminate|__cxa_|std::|demangling_)/;
const EVENT_LOOP = /nextEventMatchingMask|MessagePump|RunLoop|NSApplication run\]|sendEvent:\]|route_send_event|routed_send_event|runWithArgc:|ardia_bridge_run|TaskAnnotator|ThreadController|CallWithEHFrame|MainMessageLoop|BrowserMain|ContentMain|ChromeMain|ArdiaCoreMain|\bCallVoid\b|^(main|_start)$/;
const HELPER = /^(partition_alloc|gwp_asan|ipcz|__alloc_token\w*|allocator_shim|logging|base::(WaitableEvent|ConditionVariable|Lock|internal|Bind|OnceCallback|RepeatingCallback)|std|core|alloc|mojo|smallvec|hashbrown|parking_lot|memchr|miniz_oxide|flate2|sha2|serde|serde_json|objc2\w*|block2|ZombieDealloc|operator (new|delete))\b/;
const RAW_OFFSET = / \+ 0x[0-9a-f]+$/;
const PLACEHOLDER = /^(<.*>|_*OUTLINED_FUNCTION_\d+|\?+|unknown)$/;
const VAGUE = new Set(["", "none", "unattributed", "system_other", "unknown", "other"]);

const parsed = (text) => {
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
};

export function buildOrder(version) {
  const [, major, minor, patch, , nightly] = /^(\d+)\.(\d+)\.(\d+)(-nightly\.(\d+))?$/.exec(version) ?? [];
  return [major, minor, patch, nightly ?? Infinity].map(Number);
}

export function newerFirst(a, b) {
  const [left, right] = [buildOrder(a), buildOrder(b)];
  for (let i = 0; i < left.length; i++) if (left[i] !== right[i]) return right[i] > left[i] ? 1 : -1;
  return 0;
}

export function pickBuilds(rows, build, against) {
  const known = rows.filter(([version]) => BUILD.test(version)).sort((a, b) => newerFirst(a[0], b[0]));
  const nightlies = known.filter(([version, people]) => NIGHTLY.test(version) && Number(people) >= MIN_PEOPLE).map(([version]) => version);
  const chosen = build ?? nightlies[0];
  if (!chosen) return { chosen: null, before: null };
  const before = against ?? nightlies.find((version) => newerFirst(chosen, version) < 0) ?? null;
  return { chosen, before };
}

export function freezeStack(text) {
  if (COMPACT.test(text)) return text.split(" ").map((word) => ({ image: IMAGES[word[0]], offset: `0x${word.slice(1)}` }));
  const list = parsed(text);
  return Array.isArray(list) ? list.map((f) => ({ image: String(f?.module ?? ""), offset: String(f?.image_offset ?? "") })).reverse() : [];
}

export function rustPath(symbol) {
  const names = [];
  let rest = symbol.replace(/^_*R/, "");
  while (rest) {
    const skipped = /^[sB][0-9A-Za-z]*_/.exec(rest);
    const sized = /^(\d+)_?/.exec(rest);
    if (skipped) rest = rest.slice(skipped[0].length);
    else if (sized && /^[A-Za-z_]\w*$/.test(rest.slice(sized[0].length, sized[0].length + Number(sized[1])))) {
      names.push(rest.slice(sized[0].length, sized[0].length + Number(sized[1])));
      rest = rest.slice(sized[0].length + Number(sized[1]));
    } else rest = rest.slice(1);
  }
  return names.join("::");
}

export function shortName(symbol) {
  if (/^_*R[A-Z]/.test(symbol)) return rustPath(symbol) || symbol;
  let text = symbol.replace(/^invocation function for block in /, "").replace(/ \(identical code folded\)$/, "").replaceAll("(anonymous namespace)::", "").replace(/^decltype\((?:[^()]|\([^()]*\))*\)\s*/, "");
  if (/^_*(\d+)?[-+]\[/.test(text)) return text;
  for (let before = ""; before !== text; ) {
    before = text;
    text = text.replace(/<[^<>]*>/g, "");
  }
  return text.replace(/\(.*$/, "").replace(/\[abi:\w+\]/g, "").replace(/^(?:[\w:]+[&*]*\s+)+(?=[\w:~]+$)/, "").trim() || symbol;
}

const own = (image) => image === "Ardia" || image === "Chromium Framework";

export function freezeCause(row, name = () => null) {
  const stack = freezeStack(row.late_frames || row.frames);
  const ours = stack.filter((f) => own(f.image));
  const names = ours.map((f) => name(row.images, f)).map((found) => found && shortName(found));
  const place = names.find((found) => found && !PLACEHOLDER.test(found) && !EVENT_LOOP.test(found) && !HELPER.test(found));
  const frame = ours[0];
  const inOwnCode = ["app_code", "engine_code", "app_wait", "engine_wait"].includes(row.cause);
  const kind = VAGUE.has(row.cause) ? "" : row.cause;
  if (kind && !inOwnCode) return { label: [kind, row.wait].filter(Boolean).join(" · "), actionable: true };
  if (place) return { label: [kind, row.wait, place].filter(Boolean).join(" · "), actionable: true };
  if (!VAGUE.has(row.activity) && !row.activity.startsWith("frame_")) return { label: `during ${row.activity}`, actionable: true };
  const vague = [kind || row.wait || "no cause", row.activity].filter(Boolean).join(" · ");
  if (names.some(Boolean)) return { label: `${vague} · in the event loop`, actionable: false };
  return { label: frame ? `${vague} · ${frame.image} + ${frame.offset}` : vague, actionable: false };
}

const NOT_THE_CRASH = new Set(["PostedTask", "StalledCompositor"]);
const framesOf = (entry) => (Array.isArray(entry?.stacktrace?.frames) ? entry.stacktrace.frames.slice().reverse() : []);

export function crashStack(listText) {
  const list = parsed(listText);
  const [first, second] = Array.isArray(list) ? list : [];
  const thrownFrames = framesOf(first);
  const frames = thrownFrames.length || NOT_THE_CRASH.has(second?.type) ? thrownFrames : framesOf(second);
  const thrown = frames.findLastIndex((f) => f?.function === THROW);
  return { type: String(first?.type ?? "Crash"), frames: frames.slice(thrown + 1).filter((f) => !MACHINERY.test(String(f?.function ?? ""))) };
}

export function crashReason(row, type) {
  if (row.fatal_at) return `engine check ${row.fatal_at}`;
  if (row.layout_exception) return row.layout_exception;
  if (row.objc_exception) return row.objc_exception;
  if (type === "NSException") return "uncaught exception";
  if (row.compositor_hang === "true") return "compositor hang";
  if (row.near_null === "true") return "null pointer";
  if (/STACK_OVERFLOW/.test(row.signal)) return "stack overflow";
  if (/HEAP_CORRUPTION|STACK_BUFFER_OVERRUN/.test(row.signal)) return "memory corruption or failed check";
  if (type === "EXC_BREAKPOINT" || /SIGTRAP|SIGILL|BREAKPOINT|FAIL_FAST/.test(row.signal)) return "failed check";
  if (/SIGABRT/.test(row.signal)) return "abort";
  if (type === "EXC_BAD_ACCESS" || /SIGSEGV|SIGBUS|ACCESS_VIOLATION/.test(row.signal)) return "bad memory access";
  return row.signal || type;
}

export function crashCause(row, name = () => null) {
  const { type, frames } = crashStack(row.list);
  const ours = frames.find((f) => f?.in_app);
  const above = ours ? frames.slice(0, frames.indexOf(ours)) : frames;
  const system = above.filter((f) => f?.resolved).slice(-2).map((f) => f.function).join(" < ");
  const symbol = ours && (name(row.images, { image: ours.module, offset: ours.image_offset }) || (ours.resolved ? ours.function : null));
  const place = symbol && !PLACEHOLDER.test(symbol) ? shortName(symbol) : "";
  const known = Boolean(row.fatal_at || row.layout_exception || system || place);
  const calls = [system, place || (known || !ours ? "" : ours.function)].filter(Boolean).join(" < ");
  const label = [row.process || "browser", crashReason(row, type), calls].filter(Boolean).join(" · ");
  return { label, actionable: known, detail: place || !known || !ours ? "" : ours.function };
}

const ONLY_HOW_IT_ENDED = new Set(["crashed", "killed"]);

export function failureCause(row) {
  const reason = VAGUE.has(row.reason) ? "" : row.reason;
  return { label: `${row.event} · ${reason || "no reason"}`, actionable: Boolean(reason) && !ONLY_HOW_IT_ENDED.has(reason) };
}

export function rank(rows, cause, { chosen, before, people }) {
  const groups = new Map();
  let [events, actionable] = [0, 0];
  for (const row of rows) {
    const { label, actionable: useful, detail = "" } = cause(row);
    const key = `${row.os}\t${label}`;
    const group = groups.get(key) ?? { os: row.os, label, actionable: useful, now: new Set(), was: new Set(), events: 0, detail: "" };
    groups.set(key, group);
    if (row.version === chosen) {
      group.now.add(row.person);
      group.events += 1;
      group.detail ||= detail;
      events += 1;
      actionable += useful ? 1 : 0;
    } else group.was.add(row.person);
  }
  const rate = (hit, version, os) => {
    const total = people.get(`${version}\t${os}`) ?? 0;
    return total ? (1000 * hit) / total : null;
  };
  const causes = [...groups.values()]
    .filter((g) => g.now.size)
    .map((g) => ({
      os: g.os,
      cause: g.label,
      detail: g.detail,
      actionable: g.actionable,
      people: g.now.size,
      events: g.events,
      per_1000: rate(g.now.size, chosen, g.os),
      before_per_1000: before && !RAW_OFFSET.test(g.label) ? rate(g.was.size, before, g.os) : null,
      is_new: Boolean(before) && !RAW_OFFSET.test(g.label) && !g.was.size,
    }))
    .sort((a, b) => b.people - a.people || b.events - a.events || a.cause.localeCompare(b.cause));
  return { causes, events, actionable };
}

const quoted = (versions) => versions.map((version) => `'${version}'`).join(", ");
const since = (hours) => `timestamp >= now() - INTERVAL ${hours} HOUR`;

export const buildsSql = (hours) => `SELECT app_version, uniqExact(distinct_id) FROM telemetry.events
WHERE ${since(hours)} AND app_version != '' GROUP BY app_version`;

export const freezesSql = (versions, hours) => `SELECT app_version, os, distinct_id, properties['cause'], properties['wait'],
  properties['activity'], properties['freeze_frames'], properties['freeze_late_frames'], properties['freeze_images']
FROM telemetry.events
WHERE event = 'app_freeze' AND ${since(hours)} AND app_version IN (${quoted(versions)})`;

const CRASHED = "multiIf(properties['crashed_version'] != '', properties['crashed_version'], properties['source'] = 'native_crash', 'unknown', app_version)";

const crashedOn = (versions, hours) => `event = '$exception' AND properties['source'] IN ('native_crash', 'helper_crash') AND ${since(hours)}
  AND ${CRASHED} IN (${quoted(versions)})`;

export const peopleSql = (versions, hours) => `SELECT build, os, uniqExact(person) FROM (
  SELECT app_version AS build, os, distinct_id AS person FROM telemetry.events WHERE ${since(hours)} AND app_version IN (${quoted(versions)})
  UNION ALL
  SELECT ${CRASHED} AS build, os, distinct_id AS person FROM telemetry.events WHERE ${crashedOn(versions, hours)}
) GROUP BY build, os`;

export const crashesSql = (versions, hours) => `SELECT ${CRASHED}, os, distinct_id, properties['crash_process'], properties['crash_signal'],
  properties['crash_fatal_at'], properties['crash_layout_exception'], properties['objc_exception'],
  properties['crash_fault_near_null'], properties['crash_gpu_compositor_hang'], properties['$exception_list'], properties['crash_images']
FROM telemetry.events
WHERE ${crashedOn(versions, hours)}`;

export const failuresSql = (versions, hours) => `SELECT app_version, os, distinct_id, event, properties['reason']
FROM telemetry.events
WHERE event = 'page_process_gone' AND ${since(hours)} AND app_version IN (${quoted(versions)})`;

const FIELDS = {
  freezes: ["version", "os", "person", "cause", "wait", "activity", "frames", "late_frames", "images"],
  crashes: ["version", "os", "person", "process", "signal", "fatal_at", "layout_exception", "objc_exception", "near_null", "compositor_hang", "list", "images"],
  failures: ["version", "os", "person", "event", "reason"],
};
const records = (kind, rows) => rows.map((row) => Object.fromEntries(FIELDS[kind].map((field, i) => [field, String(row[i] ?? "")])));

export async function topCauses({ query, hours = 24, build, against, namer = async () => () => null }) {
  for (const version of [build, against]) if (version && !BUILD.test(version)) throw new Error(`not a version: ${version}`);
  if (!Number.isInteger(hours) || hours < 1 || hours > 720) throw new Error("--hours takes a whole number from 1 to 720");
  const { chosen, before } = pickBuilds(await query(buildsSql(hours)), build, against);
  if (!chosen) return { chosen, before, sections: {} };
  const versions = [chosen, before].filter(Boolean);
  const [people, freezes, crashes, failures] = await Promise.all([
    query(peopleSql(versions, hours)),
    query(freezesSql(versions, hours)),
    query(crashesSql(versions, hours)),
    query(failuresSql(versions, hours)),
  ]);
  const context = { chosen, before, people: new Map(people.map(([version, os, count]) => [`${version}\t${os}`, Number(count)])) };
  const rows = { freezes: records("freezes", freezes), crashes: records("crashes", crashes), failures: records("failures", failures) };
  const name = await namer([...rows.freezes, ...rows.crashes]);
  return {
    chosen,
    before,
    sections: {
      freezes: rank(rows.freezes, (row) => freezeCause(row, name), context),
      crashes: rank(rows.crashes, (row) => crashCause(row, name), context),
      failures: rank(rows.failures, failureCause, context),
    },
  };
}

const rateText = (value) => (value == null ? "–" : value.toFixed(1));

export function report({ chosen, before, sections }, top = 12) {
  if (!chosen) return "No nightly had enough people in this window (--build <version> picks one).";
  const lines = [`${chosen} against ${before ?? "nothing earlier"}: people hit, then people per 1,000 on the build (and on the one before)`];
  for (const [kind, { causes, events, actionable }] of Object.entries(sections)) {
    const share = events ? `${Math.round((100 * actionable) / events)}% of ${events} have an actionable cause` : "none";
    lines.push("", `== ${kind}: ${share}`);
    for (const c of causes.slice(0, top)) {
      lines.push(`${String(c.people).padStart(4)}  ${rateText(c.per_1000).padStart(6)} (${rateText(c.before_per_1000)})  ${c.is_new ? "NEW " : ""}${c.os}  ${c.cause}${c.detail ? ` (at ${c.detail})` : ""}${c.actionable ? "" : "  [no cause]"}`);
    }
    if (causes.length > top) lines.push(`      … ${causes.length - top} more`);
  }
  return lines.join("\n");
}

export async function symbolNamer(rows, { root, token, log }) {
  const [{ SymbolStore }, { imageUuids, frameOffset }, { lookup }, { REPO }] = await Promise.all([
    import("./symbols/releases.mjs"),
    import("./symbols/frames.mjs"),
    import("./symbols/symbol-map.mjs"),
    import("./lib/repo.mjs"),
  ]);
  const wanted = new Set(rows.flatMap((row) => [...imageUuids(row.images).values()]));
  const store = new SymbolStore({ cache: resolve(root, "dist/frame-symbols"), repo: REPO, token, log });
  const maps = await store.maps([...wanted]);
  return (images, frame) => {
    const map = maps.get(imageUuids(images).get(frame.image));
    const offset = frameOffset({ image_offset: frame.offset });
    return (map && offset != null && lookup(map, offset)?.name) || null;
  };
}

async function main() {
  const { values } = parseArgs({
    options: {
      build: { type: "string" },
      against: { type: "string" },
      hours: { type: "string", default: "24" },
      top: { type: "string", default: "12" },
      names: { type: "boolean", default: false },
      json: { type: "boolean", default: false },
      help: { type: "boolean", short: "h", default: false },
    },
  });
  if (values.help) return console.log(HELP);
  const { clickhouse } = await import("./telemetry-env.mjs");
  const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
  const namer = values.names ? (rows) => symbolNamer(rows, { root, token: process.env.GITHUB_TOKEN, log: (line) => console.error(line) }) : undefined;
  const found = await topCauses({ query: clickhouse, hours: Number(values.hours), build: values.build, against: values.against, namer });
  console.log(values.json ? JSON.stringify(found, null, 2) : report(found, Number(values.top) || 12));
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main().catch((error) => {
    console.error(`QUERY FAILED, not empty: ${error.message}`);
    process.exit(3);
  });
}
