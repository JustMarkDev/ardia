import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { localReader, production, visible } from "./fps-drops.mjs";

const start = Date.UTC(2026, 11, 18, 23, 59, 59);
const script = fileURLToPath(new URL("./fps-drops.mjs", import.meta.url));
function record(at, props = {}) {
  return JSON.stringify({
    at, event: "app_fps_drop", uuid: "secret-id", distinct_id: "private",
    properties: {
      activity: "profile_swipe", window_kind: "main", fps_source: "displayed", fps: 60, target_hz: 120,
      frame_gap_us: 16667, work_us: 4567, missed_refreshes: 1, title: "secret", url: "https://private.example", ...props,
    },
  }) + "\n";
}

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "ardia-fps-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, "local");
  const lines = [];
  let now = start;
  return {
    dir, file: join(dir, "2026-12-18.jsonl"), lines,
    reader: () => localReader(dir, (line) => lines.push(line), () => now),
    advance: (ms) => { now += ms; },
  };
}

test("invoking the reporter directly prints help and rejects unknown options", () => {
  const run = (arg) => spawnSync(process.execPath, [script, arg], { encoding: "utf8", timeout: 5000 });
  const help = run("--help");
  assert.equal(help.status, 0);
  assert.match(help.stdout, /node scripts\/fps-drops\.mjs --prod/);
  assert.match(help.stdout, /4 or more missed refreshes.*33 ms or more of work/);
  assert.match(help.stdout, /At most 6 of each a minute.*ardia call profile --json/s);
  const bad = run("--unknown");
  assert.equal(bad.status, 2);
  assert.equal(bad.stderr, help.stdout);
});

test("--prod rejects insecure remote endpoints before sending a query", (t) => {
  const { dir } = fixture(t);
  const config = join(dir, ".config", "ardia");
  mkdirSync(config, { recursive: true });
  const stub = join(dir, "offline.mjs");
  writeFileSync(stub, `globalThis.fetch = () => { console.log("request"); return Response.json({ data: [] }); };`);
  const run = (url) => {
    writeFileSync(join(config, "telemetry.env"), `CLICKHOUSE_URL=${url}\nCLICKHOUSE_USER=reader\nCLICKHOUSE_PASSWORD=secret\n`);
    return spawnSync(process.execPath, ["--import", pathToFileURL(stub).href, script, "--prod"], {
      env: { ...process.env, HOME: dir, USERPROFILE: dir }, encoding: "utf8", timeout: 5000,
    });
  };
  for (const url of ["http://telemetry.invalid", "http://localhost.invalid", "ftp://localhost"]) {
    const result = run(url);
    assert.equal(result.stdout, "");
    assert.equal(result.status, 1);
    assert.doesNotMatch(result.stderr, /secret|reader|telemetry\.invalid/);
  }
  for (const url of ["https://telemetry.invalid", "http://localhost:8123", "http://127.0.0.1", "http://[::1]"]) {
    const result = run(url);
    assert.equal(result.status, 0);
    assert.match(result.stdout, /^request\r?\nNo production FPS/);
  }
});

test("a missing directory is never created and an incomplete first event waits for its newline", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  const scan = reader();
  assert.equal(existsSync(dir), false);
  mkdirSync(dir);
  const line = record(start);
  writeFileSync(file, line.slice(0, -1));
  scan();
  assert.deepEqual(lines, []);
  appendFileSync(file, "\n");
  scan();
  scan();
  assert.deepEqual(lines, ["23:59:59.000Z  profile_swipe main displayed  60.0 FPS / 120 Hz  gap 16.67 ms  work 4.57 ms  missed 1"]);
  assert.equal(readFileSync(file, "utf8"), line);
});

test("the initial scan delivers events written after startup without replaying them on retention", (t) => {
  const { dir, file, lines } = fixture(t);
  mkdirSync(dir);
  const history = record(start - 1) + record(start);
  const fresh = record(start + 1, { activity: "tab_drag" });
  writeFileSync(file, history);
  let ticks = 0;
  const scan = localReader(dir, (line) => lines.push(line), () => {
    if (++ticks === 1) return start;
    if (ticks === 2) appendFileSync(file, fresh);
    return start + 1;
  });
  assert.equal(lines.length, 1);
  assert.match(lines[0], /^23:59:59\.001Z  tab_drag/);
  writeFileSync(file + ".tmp", history + fresh + record(start + 1, { activity: "scroll" }));
  renameSync(file + ".tmp", file);
  scan();
  assert.equal(lines.length, 2);
  assert.match(lines[1], /^23:59:59\.001Z  scroll/);
  assert.doesNotMatch(lines.join(" "), /secret|private|https/);
});

test("a trailing partial record at startup is read once after its newline arrives", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  mkdirSync(dir);
  const pending = record(start, { activity: "gesture" });
  writeFileSync(file, record(start) + pending.slice(0, -10));
  const scan = reader();
  appendFileSync(file, pending.slice(-10, -1));
  scan();
  assert.deepEqual(lines, []);
  appendFileSync(file, "\n");
  scan();
  scan();
  assert.equal(lines.length, 1);
  assert.match(lines[0], /^23:59:59\.000Z  gesture/);
});

test("local reads skip history, malformed rows and arbitrary context while keeping same-time drops", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  mkdirSync(dir);
  writeFileSync(file, record(start));
  const scan = reader();
  appendFileSync(file, 'null\n{"event":"app_fps_drop"\n' + record(start).replace("app_fps_drop", "app_freeze"));
  for (const props of [
    { activity: "secret" }, { fps_source: "secret" }, { window_kind: "secret" }, { fps: "secret" },
    { target_hz: null }, { work_us: -2 }, { frame_gap_us: 1.2 }, { missed_refreshes: 0 },
  ]) appendFileSync(file, record(start, props));
  appendFileSync(file, record(start, { activity: "tab_drag", fps_source: "submitted" }) + record(start, { activity: "scroll" }));
  scan();
  assert.equal(lines.length, 2);
  assert.match(lines[0], /tab_drag main submitted/);
  assert.match(lines[1], /scroll main displayed/);
  assert.doesNotMatch(lines.join(" "), /secret|private|https/);
});

test("drops show the wait before the draw only when it fits inside the gap", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  mkdirSync(dir);
  const scan = reader();
  writeFileSync(file, record(start + 1, { frame_gap_us: 25000, work_us: 9440, pre_draw_wait_us: 15560, between_frames_us: 14000 })
    + record(start + 1, { activity: "scroll", pre_draw_wait_us: 99999, between_frames_us: 1 })
    + record(start + 1, { activity: "drag", pre_draw_wait_us: 100, between_frames_us: 200 }));
  scan();
  assert.equal(lines.length, 3);
  assert.match(lines[0], /gap 25\.00 ms  work 9\.44 ms  wait 15\.56 ms \(between frames 14\.00 ms\)  missed 1/);
  assert.doesNotMatch(lines[1], /wait/);
  assert.doesNotMatch(lines[2], /wait/);
});

test("retention delivers only fresh records at the last millisecond, including identical diagnostics", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  mkdirSync(dir);
  const first = record(start);
  const history = first.replace("secret-id", "secret-history");
  const second = first.replace("secret-id", "secret-other");
  writeFileSync(file, history);
  const scan = reader();
  appendFileSync(file, first);
  scan();
  const replace = (rows) => {
    writeFileSync(file + ".tmp", rows);
    renameSync(file + ".tmp", file);
    scan();
  };
  replace(history + first + slow() + dead());
  assert.equal(lines.length, 3);
  assert.match(lines[1], /slow frame/);
  assert.match(lines[2], /suspected dead click/);
  replace(slow() + dead() + second);
  assert.equal(lines.length, 4);
  assert.equal(lines[3], lines[0]);
  replace(slow() + dead() + second + second);
  replace(slow() + dead() + second + second);
  assert.equal(lines.length, 5);
  assert.doesNotMatch(lines.join(" "), /secret|private|https/);
});

test("retention delivers a late earlier timestamp once even after seeing a newer one", (t) => {
  const { dir, file, reader, lines, advance } = fixture(t);
  const scan = reader();
  mkdirSync(dir);
  advance(2);
  const newer = record(start + 2);
  const delayed = record(start + 1, { activity: "scroll" });
  writeFileSync(file, record(start) + newer);
  scan();
  for (const rows of [newer + delayed, newer + delayed, delayed + delayed]) {
    writeFileSync(file + ".tmp", rows);
    renameSync(file + ".tmp", file);
    scan();
  }
  assert.deepEqual(lines.map((s) => s.slice(0, 13)), ["23:59:59.000Z", "23:59:59.002Z", "23:59:59.001Z", "23:59:59.001Z"]);
});

test("clock rollback delivers earlier appends and replacements without replaying startup rows", (t) => {
  const { dir, file, reader, lines, advance } = fixture(t);
  mkdirSync(dir);
  const history = record(start - 2000) + record(start);
  const fresh = record(start - 1000, { activity: "gesture" });
  writeFileSync(file, history);
  const scan = reader();
  advance(-1000);
  appendFileSync(file, record(Number.MIN_SAFE_INTEGER) + record(Number.MAX_SAFE_INTEGER) + fresh);
  scan();
  assert.equal(lines.length, 1);
  writeFileSync(file + ".tmp", history + fresh + record(start - 1500, { activity: "scroll" }));
  renameSync(file + ".tmp", file);
  scan();
  advance(1000);
  writeFileSync(file + ".tmp", readFileSync(file));
  renameSync(file + ".tmp", file);
  scan();
  assert.deepEqual(lines.map((s) => s.slice(0, 13)), ["23:59:58.000Z", "23:59:57.500Z"]);
});

test("crossing UTC midnight backwards follows yesterday without replaying either day", (t) => {
  const { dir, file, reader, lines, advance } = fixture(t);
  mkdirSync(dir);
  const next = join(dir, "2026-12-19.jsonl");
  writeFileSync(join(dir, "2026-12-17.jsonl"), record(start - 86400000));
  writeFileSync(file, record(start - 1));
  writeFileSync(next, record(start + 1000));
  advance(1000);
  const scan = reader();
  advance(-1000);
  appendFileSync(file, record(start));
  scan();
  assert.equal(lines.length, 1);
  advance(1001);
  appendFileSync(next, record(start + 1001));
  scan();
  assert.deepEqual(lines.map((s) => s.slice(0, 13)), ["23:59:59.000Z", "00:00:00.001Z"]);
});

test("revisiting days after a clock correction preserves cursors and retained record identities", (t) => {
  const { dir, reader, lines, advance } = fixture(t);
  mkdirSync(dir);
  const twoDays = 2 * 86400000;
  const now = start + 5000;
  const current = join(dir, "2026-12-19.jsonl");
  const older = join(dir, "2026-12-17.jsonl");
  const history = record(now - 1);
  const pending = record(now, { activity: "keyboard" });
  writeFileSync(current, history + pending.slice(0, -1));
  writeFileSync(older, record(now - twoDays));
  advance(5000);
  const scan = reader();
  advance(-twoDays);
  scan();
  advance(twoDays);
  scan();
  assert.deepEqual(lines, []);
  appendFileSync(current, "\n");
  scan();
  appendFileSync(older, record(now - twoDays - 1, { activity: "scroll" }));
  advance(-twoDays);
  scan();
  writeFileSync(current + ".tmp", history + pending + record(now - 2, { activity: "drag" }));
  renameSync(current + ".tmp", current);
  advance(twoDays);
  scan();
  scan();
  assert.deepEqual(lines.map((line) => line.split("  ")[1].split(" ")[0]), ["keyboard", "scroll", "drag"]);
});

test("an evicted log becomes the baseline on return and accepts subsequent earlier records", (t) => {
  const { dir, file, reader, lines, advance } = fixture(t);
  mkdirSync(dir);
  writeFileSync(file, record(start));
  const scan = reader();
  for (let i = 0; i < 10; i++) {
    advance(-86400000);
    scan();
  }
  advance(10 * 86400000);
  scan();
  assert.deepEqual(lines, []);
  appendFileSync(file, record(start - 1, { activity: "pointer" }));
  scan();
  assert.equal(lines.length, 1);
  assert.match(lines[0], /pointer/);
});

test("a record completed across a clock correction is delivered once", (t) => {
  const { dir, file, reader, lines, advance } = fixture(t);
  mkdirSync(dir);
  const pending = record(start, { activity: "keyboard" });
  writeFileSync(file, pending.slice(0, -1));
  const scan = reader();
  advance(-2500);
  appendFileSync(file, "\n");
  scan();
  assert.equal(lines.length, 1);
  advance(2500);
  writeFileSync(file + ".tmp", pending);
  renameSync(file + ".tmp", file);
  scan();
  assert.equal(lines.length, 1);
  assert.match(lines[0], /^23:59:59\.000Z  keyboard/);
});

test("atomic retention, in-place truncation and a UTC rollover deliver new drops once", (t) => {
  const { dir, file, reader, lines, advance } = fixture(t);
  const scan = reader();
  mkdirSync(dir);
  writeFileSync(file, record(start));
  scan();
  advance(1);
  writeFileSync(file + ".tmp", record(start) + record(start + 1));
  renameSync(file + ".tmp", file);
  scan();
  advance(1);
  writeFileSync(file, record(start + 2));
  scan();
  advance(998);
  appendFileSync(file, record(start + 3));
  writeFileSync(join(dir, "2026-12-19.jsonl"), record(start + 1000));
  scan();
  scan();
  assert.deepEqual(lines.map((s) => s.slice(0, 13)), ["23:59:59.000Z", "23:59:59.001Z", "23:59:59.002Z", "23:59:59.003Z", "00:00:00.000Z"]);
});

function slow(props = {}) {
  return JSON.stringify({
    event: "app_slow_frame", at: start,
    properties: { window_kind: "main", activity: "keyboard", target_hz: 120, work_us: 14800, ...props },
  }) + "\n";
}

function dead(props = {}) {
  return JSON.stringify({
    event: "app_suspected_dead_click", at: start,
    properties: { window_kind: "main", control: "profile_switch", reason: "unchanged", attempts: 1, wait_ms: 1500, ...props },
  }) + "\n";
}

test("all frame activities and component labels are accepted without inventing FPS for a slow frame", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  const scan = reader();
  mkdirSync(dir);
  const activities = ["profile_swipe", "tab_drag", "scroll", "animation", "keyboard", "click", "pointer", "gesture", "drag", "redraw"];
  const sites = [
    "sidebar", "window", "settings", "omnibox", "onboarding", "plugins", "primitives", "bookmarks_bar",
    "ntp", "media", "import", "alert", "little_search", "ui",
  ];
  writeFileSync(file, slow());
  for (const [index, component] of sites.entries()) {
    const props = { activity: activities[index % activities.length], component, request_line: 321 };
    appendFileSync(file, record(start, props) + slow(props));
  }
  scan();
  assert.equal(lines.length, 1 + 2 * sites.length);
  assert.match(lines[0], /slow frame  keyboard main  work 14.80 ms \/ 8.33 ms at 120 Hz$/);
  for (const [index, site] of sites.entries()) {
    assert.ok(lines[2 * index + 1].endsWith(site + " line 321"));
    assert.ok(lines[2 * index + 2].endsWith(site + " line 321"));
    assert.doesNotMatch(lines[2 * index + 2], /FPS|missed|displayed|submitted/);
  }
});

test("dead click output accepts only the bounded control, window, reason and counters", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  const scan = reader();
  mkdirSync(dir);
  const controls = [
    "control", "button", "tab", "menu_item", "toggle", "link", "icon_button", "tab_close", "new_tab", "profile_switch",
    "group_toggle", "pinned_fold", "settings_toggle", "sidebar_toggle", "find_close", "downloads", "site_controls", "extensions",
  ];
  const surfaces = ["main", "settings", "little", "onboarding", "import", "inspector"];
  for (const [index, control] of controls.entries()) {
    appendFileSync(file, dead({ control, window_kind: surfaces[index % surfaces.length], reason: "no_dispatch", attempts: 2, title: "secret" }));
  }
  appendFileSync(file, dead({ url: "https://secret.example", coordinates: [879, 951], id: "private" }));
  scan();
  assert.equal(lines.length, controls.length + 1);
  appendFileSync(file, dead({ window_kind: "private", control: "find_close", url: "https://secret.example" }));
  scan();
  assert.match(lines.at(-1), /suspected dead click {2}private find_close/);
  assert.doesNotMatch(lines.at(-1), /secret|https/);
  lines.pop();
  assert.equal(lines.at(-1), "23:59:59.000Z  suspected dead click  main profile_switch unchanged  attempts 1  waited 1500 ms");
  assert.doesNotMatch(lines.join(" "), /secret|private|https|879|951/);
});

test("untrusted labels, misleading numeric strings and terminal escapes cannot reach the reporter", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  const scan = reader();
  mkdirSync(dir);
  const secret = "\u001b[31msecret\nhttps://private.example";
  for (const props of [
    { component: secret, request_line: 1 }, { component: "sidebar", request_line: secret },
    { component: "sidebar", request_line: 123456789 }, { component: "settings" }, { request_line: 45 },
    { activity: ["click"] }, { window_kind: "incognito" }, { work_us: "45000" }, { target_hz: secret },
  ]) appendFileSync(file, slow(props) + record(start, props));
  for (const props of [
    { control: secret }, { window_kind: secret }, { reason: secret }, { attempts: 0 }, { attempts: 256 },
    { attempts: "1" }, { wait_ms: 0 }, { wait_ms: "1500" }, { wait_ms: 1.5 }, { window_kind: "incognito" },
  ]) appendFileSync(file, dead(props));
  appendFileSync(file, slow({ arbitrary: secret }));
  scan();
  assert.equal(lines.length, 1);
  assert.doesNotMatch(lines[0], /secret|https|private|\u001b|\n/);
});

test("the limits named in the help are the ones the app reports by", () => {
  const limits = readFileSync(new URL("../crates/ardia-profile/src/record/cadence/limits.rs", import.meta.url), "utf8");
  const constant = (name) => Number(limits.match(new RegExp(`const ${name}: \\w+ = ([\\d_]+);`))?.[1].replaceAll("_", ""));
  assert.deepEqual(visible, {
    missedRefreshes: constant("VISIBLE_STUTTER_MISSED_REFRESHES"),
    workMs: constant("VISIBLE_SLOW_FRAME_WORK_NS") / 1e6,
  });
  assert.equal(constant("PER_WINDOW"), 6);
});

test("a report says how many the per-minute limit left out before it", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  mkdirSync(dir);
  const scan = reader();
  writeFileSync(file, record(start + 1, { skipped_reports: 4 }) + slow({ skipped_reports: 2 })
    + record(start + 1, { activity: "drag", skipped_reports: "secret" }));
  scan();
  assert.equal(lines.length, 3);
  assert.match(lines[0], /missed 1  after 4 left out$/);
  assert.match(lines[1], /120 Hz  after 2 left out$/);
  assert.doesNotMatch(lines[2], /left out|secret/);
});

test("a long burst's running count is shown in full", (t) => {
  const { dir, file, reader, lines } = fixture(t);
  mkdirSync(dir);
  const scan = reader();
  writeFileSync(file, record(start + 1, { missed_refreshes: 2002 }));
  scan();
  assert.equal(lines.length, 1);
  assert.match(lines[0], /missed 2002$/);
});

test("production uses one bounded aggregate query and displays only validated metrics", async () => {
  let calls = 0;
  const output = await production(async (sql) => {
    calls++;
    assert.match(sql, /^SELECT /);
    assert.match(sql, /event IN .*app_fps_drop.*app_slow_frame.*app_suspected_dead_click.*INTERVAL 1 HOUR/);
    assert.match(sql, /LIMIT 20 BY event/);
    assert.match(sql, /properties\['component'\] IN/);
    assert.match(sql, /GROUP BY event, surface, category, detail, hz, area/);
    assert.match(sql, /source = 'ardia-app'.*'production'/);
    assert.match(sql, /properties\['work_us'\]\) >= 33000\)/);
    assert.match(sql, /properties\['missed_refreshes'\]\) >= 4 /);
    assert.doesNotMatch(sql, /distinct_id|uuid|url|title/i);
    return [
      ["app_fps_drop", "settings", "animation", "submitted", 60, "15", 30, 33333, 5100, "settings"],
      ["app_fps_drop", "main", "animation", "displayed", 120, "3", 60, 16667, 1000, "secret"],
      ["app_fps_drop", "main", "profile_swipe", "displayed", 120, "21", 54.2, 25000, 11110, "media", 13890],
      ["app_slow_frame", "main", "keyboard", "", 120, "12", null, null, 18200, "omnibox"],
      ["app_suspected_dead_click", "import", "button", "no_dispatch", 0, "2", null, null, null],
      ["app_fps_drop", "main", "secret", "displayed", 120, "10", 60, 16667, 1234],
      ["app_fps_drop", "main", "scroll", "displayed", 120, "secret", 60, 16667, 1234],
      ["app_slow_frame", "secret", "keyboard", "", 120, "13", null, null, 44100],
      ["app_suspected_dead_click", "main", "button", "secret", 0, "1", null, null, null],
    ];
  });
  assert.equal(calls, 1);
  assert.match(output, /animation settings submitted 60 Hz  15 bursts  median 30.0 FPS  p95 gap 33.33 ms  p95 work 5.10 ms  settings/);
  assert.match(output, /keyboard main 120 Hz  12 slow frames  p95 work 18.20 ms  omnibox/);
  assert.match(output, /profile_swipe main displayed 120 Hz  21 bursts  median 54.2 FPS  p95 gap 25.00 ms  p95 work 11.11 ms  p95 wait 13.89 ms  media/);
  assert.match(output, /import button no_dispatch  2 suspected dead clicks/);
  assert.match(output, /older versions have no limit per minute/);
  assert.equal(output.split("\n").length, 5);
  assert.doesNotMatch(output, /secret/);
  assert.match(await production(async () => []), /No production FPS drops/);
});
