#!/usr/bin/env node
import { hash } from "node:crypto";
import { closeSync, constants, existsSync, fstatSync, openSync, readSync, realpathSync, watch } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { clickhouse } from "./symbols/job.mjs";
import { telemetryEnv } from "./telemetry-env.mjs";

export const visible = { missedRefreshes: 4, workMs: 33 };

const usage = `node scripts/fps-drops.mjs [--data-dir DIR]
Follow local FPS drops, slow frames and suspected dead clicks with usage sharing enabled.
Defaults to ARDIA_DATA_DIR or the installed app. Press Ctrl+C to stop.
Newer versions record only visible stutters: ${visible.missedRefreshes} or more missed refreshes in one burst, or a frame with ${visible.workMs} ms or more of work.
At most 6 of each a minute, up to 10 seconds late. Older versions have neither limit, so a log from one can show smaller and more frequent reports.
A quiet screen here doesn't mean every frame was on time:
run ardia call profile --json for totals that count every missed refresh.

node scripts/fps-drops.mjs --prod
Show one aggregate production report covering the past hour. Small stutters from older versions are left out too,
but only newer versions keep to 6 of each a minute, so older ones can weigh more.`;

const events = ["app_fps_drop", "app_slow_frame", "app_suspected_dead_click"];
const activities = ["profile_swipe", "tab_drag", "scroll", "animation", "keyboard", "click", "pointer", "gesture", "drag", "redraw"];
const components = [
  "sidebar", "window", "settings", "omnibox", "onboarding", "plugins", "primitives", "bookmarks_bar",
  "ntp", "media", "import", "alert", "little_search", "ui",
];
const controls = [
  "control", "button", "tab", "menu_item", "toggle", "link", "icon_button", "tab_close", "new_tab", "profile_switch",
  "group_toggle", "pinned_fold", "settings_toggle", "sidebar_toggle", "find_close", "downloads", "site_controls", "extensions",
];
const reasons = ["no_dispatch", "unchanged"];
const windows = ["main", "settings", "onboarding", "little"];
const sources = ["displayed", "submitted"];
const clickWindows = [...windows, "import", "inspector", "private"];
const integer = (value, min, max) => Number.isSafeInteger(value) && value >= min && value <= max;
const validHz = (value) => Number.isFinite(value) && value >= 10 && value <= 1000;
const knownClick = (window, control, reason) => clickWindows.includes(window) && controls.includes(control) && reasons.includes(reason);
const ms = (us) => (us / 1000).toFixed(2);
const day = (at) => new Date(at).toISOString().slice(0, 10);
const localBytes = 8 * 1024 * 1024;
const maxIdentities = localBytes / 64;
const localKeepDays = 7;

function dataDir() {
  if (process.env.ARDIA_DATA_DIR) return process.env.ARDIA_DATA_DIR;
  if (process.platform === "darwin") return join(homedir(), "Library/Application Support/com.ardia.browser");
  if (process.platform === "win32") return join(process.env.LOCALAPPDATA || join(homedir(), "AppData/Local"), "Ardia");
  return join(process.env.XDG_DATA_HOME || join(homedir(), ".local/share"), "ardia-gpui");
}

function describe(event, props) {
  const { window_kind, activity, target_hz, work_us, component, request_line, skipped_reports } = props;
  if (event === "app_suspected_dead_click") {
    const { control, reason, attempts, wait_ms } = props;
    if (!knownClick(window_kind, control, reason) || !integer(attempts, 1, 255) || !integer(wait_ms, 1, 60000)) return;
    return `suspected dead click  ${window_kind} ${control} ${reason}  attempts ${attempts}  waited ${wait_ms} ms`;
  }
  if (!windows.includes(window_kind) || !activities.includes(activity) || !validHz(target_hz) || !integer(work_us, 0, 3600000000)) return;
  let site = "";
  if (component !== undefined || request_line !== undefined) {
    if (!components.includes(component) || !integer(request_line, 1, 1000000)) return;
    site = `  ${component} line ${request_line}`;
  }
  if (integer(skipped_reports, 1, 1000000)) site += `  after ${skipped_reports} left out`;
  if (event === "app_slow_frame") {
    if (!work_us) return;
    return `slow frame  ${activity} ${window_kind}  work ${ms(work_us)} ms / ${(1000 / target_hz).toFixed(2)} ms at ${target_hz} Hz${site}`;
  }
  const { fps_source, fps, frame_gap_us, missed_refreshes, pre_draw_wait_us, between_frames_us } = props;
  if (!sources.includes(fps_source) || !Number.isFinite(fps) || fps <= 0 || fps > 1000
    || !integer(frame_gap_us, 1, 2000000) || !integer(missed_refreshes, 1, 1000000)) return;
  const waited = integer(pre_draw_wait_us, 0, frame_gap_us) && integer(between_frames_us, 0, pre_draw_wait_us)
    ? `  wait ${ms(pre_draw_wait_us)} ms (between frames ${ms(between_frames_us)} ms)` : "";
  return `${activity} ${window_kind} ${fps_source}  ${fps.toFixed(1)} FPS / ${target_hz} Hz  gap ${ms(frame_gap_us)} ms  work ${ms(work_us)} ms${waited}  missed ${missed_refreshes}${site}`;
}

function diagnostic(line) {
  if (line.length > 256000 || !line.includes('"app_')) return;
  let row;
  try { row = JSON.parse(line); } catch { return; }
  if (!events.includes(row?.event) || !Number.isSafeInteger(row.at)) return;
  const text = describe(row.event, row.properties ?? {});
  if (text) return { at: row.at, text };
}

export function localReader(dir, emit, clock = Date.now) {
  const start = clock();
  const files = new Map();
  let latestDay;
  function scan() {
    const now = clock();
    const today = day(now);
    for (const name of [day(now - 86400000), today]) {
      const prev = files.get(name);
      files.delete(name);
      files.set(name, prev ?? {});
      const seedHistory = !prev && latestDay !== undefined && name <= latestDay;
      let fd;
      try {
        fd = openSync(join(dir, `${name}.jsonl`), constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
        const stat = fstatSync(fd);
        if (!stat.isFile()) continue;
        const { ino, dev, size, mtimeMs } = stat;
        const same = prev?.ino === ino && prev.dev === dev;
        if (same && size === prev.size && mtimeMs === prev.mtimeMs) continue;
        const append = same && size > prev.size;
        const offset = append ? prev.offset : 0;
        const replay = append ? undefined : prev?.seen;
        const seen = append ? prev.seen : new Map();
        const from = Math.max(offset, size - localBytes);
        const bytes = Buffer.allocUnsafe(size - from);
        const end = bytes.subarray(0, readSync(fd, bytes, 0, bytes.length, from)).lastIndexOf(10) + 1;
        const midnight = Date.parse(name);
        const readAt = clock();
        for (const line of bytes.toString("utf8", 0, end).split("\n")) {
          const record = diagnostic(line);
          if (!record || record.at < midnight || record.at >= midnight + 86400000) continue;
          const key = hash("sha256", line);
          if (seen.size < maxIdentities || seen.has(key)) seen.set(key, (seen.get(key) ?? 0) + 1);
          if (seedHistory || (!latestDay && (record.at <= start || record.at > readAt))) continue;
          const retained = replay?.get(key);
          if (retained) {
            replay.set(key, retained - 1);
            continue;
          }
          emit(`${new Date(record.at).toISOString().slice(11, 23)}Z  ${record.text}`);
        }
        files.set(name, { ino, dev, size, mtimeMs, offset: from + end, seen });
      } catch (error) {
        if (error.code !== "ENOENT") throw error;
      } finally {
        if (fd !== undefined) closeSync(fd);
      }
    }
    if (!latestDay || today > latestDay) latestDay = today;
    let identities = 0;
    for (const cursor of files.values()) identities += cursor.seen?.size ?? 0;
    for (const [name, cursor] of files) {
      if (files.size <= localKeepDays + 2 && identities <= 2 * maxIdentities) break;
      identities -= cursor.seen?.size ?? 0;
      files.delete(name);
    }
  }
  scan();
  return scan;
}

function follow(root) {
  const dir = join(root, "Telemetry/local");
  const scan = localReader(dir, console.log);
  let watcher;
  function tick() {
    try {
      scan();
      watcher ??= watch(dir, tick).on("error", () => { watcher = undefined; });
    } catch (error) {
      if (error.code !== "ENOENT") {
        console.error("Could not read local telemetry. Check the data directory and permissions.");
        process.exit(1);
      }
    }
  }
  tick();
  setInterval(tick, 1000);
  console.error(`Following local FPS drops, slow frames and suspected dead clicks. Newer versions record only FPS drops of ${visible.missedRefreshes}+ missed refreshes and slow frames of ${visible.workMs}+ ms of work, at most 6 of each a minute; older versions have neither limit, so a log from one can show smaller and more frequent reports. Requires usage sharing and a supported build. Ctrl+C stops.`);
}

async function queryProduction(sql) {
  const { CLICKHOUSE_URL: url, CLICKHOUSE_USER: user, CLICKHOUSE_PASSWORD: password } = telemetryEnv();
  const read = clickhouse({ url, user, password, fetch: (target, options) => fetch(target, { ...options, redirect: "error" }) });
  if (!read) throw new Error("Missing ClickHouse configuration");
  return JSON.parse(await read(`${sql}\nFORMAT JSONCompact`)).data;
}

export async function production(query = queryProduction) {
  const rows = await query(`SELECT event, properties['window_kind'] AS surface,
    if(event = 'app_suspected_dead_click', properties['control'], properties['activity']) AS category,
    multiIf(event = 'app_suspected_dead_click', properties['reason'], event = 'app_slow_frame', '', properties['fps_source']) AS detail,
    if(event = 'app_suspected_dead_click', 0, round(toFloat64OrNull(properties['target_hz']))) AS hz, count(),
    median(toFloat64OrNull(properties['fps'])), quantile(0.95)(toFloat64OrNull(properties['frame_gap_us'])),
    quantile(0.95)(toFloat64OrNull(properties['work_us'])),
    if(event != 'app_suspected_dead_click' AND properties['component'] IN ('${components.join("','")}'), properties['component'], '') AS area,
    quantile(0.95)(toFloat64OrNull(properties['pre_draw_wait_us']))
    FROM telemetry.events WHERE event IN ('${events.join("','")}') AND timestamp >= now() - INTERVAL 1 HOUR AND timestamp < now()
    AND source = 'ardia-app' AND properties['$environment'] = 'production'
    AND ((event = 'app_suspected_dead_click' AND surface IN ('${clickWindows.join("','")}')
      AND category IN ('${controls.join("','")}') AND detail IN ('${reasons.join("','")}'))
      OR (event IN ('app_fps_drop','app_slow_frame') AND surface IN ('${windows.join("','")}')
      AND category IN ('${activities.join("','")}') AND hz BETWEEN 10 AND 1000
      AND ((event = 'app_slow_frame' AND toFloat64OrZero(properties['work_us']) >= ${visible.workMs * 1000})
        OR (event = 'app_fps_drop' AND toFloat64OrZero(properties['missed_refreshes']) >= ${visible.missedRefreshes} AND detail IN ('${sources.join("','")}')))))
    GROUP BY event, surface, category, detail, hz, area ORDER BY count() DESC LIMIT 20 BY event`);
  const lines = [];
  for (const [event, window, category, detail, hz, count, fps, gap, work, area = "", wait = null] of rows) {
    const n = Number(count);
    if (!Number.isSafeInteger(n) || n <= 0) continue;
    if (event === "app_suspected_dead_click") {
      if (knownClick(window, category, detail)) lines.push(`${window} ${category} ${detail}  ${n} suspected dead clicks`);
      continue;
    }
    if (!windows.includes(window) || !activities.includes(category) || !validHz(hz) || !Number.isFinite(work)) continue;
    if (area !== "" && !components.includes(area)) continue;
    const site = area ? `  ${area}` : "";
    if (event === "app_slow_frame") {
      lines.push(`${category} ${window} ${hz} Hz  ${n} slow frames  p95 work ${ms(work)} ms${site}`);
    } else if (event === "app_fps_drop" && sources.includes(detail) && [fps, gap].every(Number.isFinite)) {
      const waited = Number.isFinite(wait) && wait >= 0 ? `  p95 wait ${ms(wait)} ms` : "";
      lines.push(`${category} ${window} ${detail} ${hz} Hz  ${n} bursts  median ${fps.toFixed(1)} FPS  p95 gap ${ms(gap)} ms  p95 work ${ms(work)} ms${waited}${site}`);
    }
  }
  return lines.length ? ["Recorded production events over the last hour (visible stutters only; older versions have no limit per minute, so they can weigh more)", ...lines].join("\n") : `No production FPS drops (${visible.missedRefreshes}+ missed refreshes), slow frames (${visible.workMs}+ ms of work) or suspected dead clicks found in the last hour. Smaller stutters are left out of this report.`;
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === import.meta.filename) {
  const args = process.argv.slice(2);
  try {
    if (!args.length) follow(dataDir());
    else if (args.length === 2 && args[0] === "--data-dir" && args[1] && !args[1].startsWith("-")) follow(args[1]);
    else if (args.length === 1 && args[0] === "--prod") console.log(await production());
    else if (args.length === 1 && ["--help", "-h"].includes(args[0])) console.log(usage);
    else { console.error(usage); process.exitCode = 2; }
  } catch {
    console.error(args[0] === "--prod" ? "Could not read production telemetry. Check telemetry.env and connectivity." : "Could not read local telemetry. Check the data directory and permissions.");
    process.exitCode = 1;
  }
}
