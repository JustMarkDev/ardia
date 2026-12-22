import { DATA_START_MS, windowFor, type RangeKey } from "../../lib/range";
import { UTC } from "../../lib/zone";
import { num, query, str } from "../clickhouse";
import { buildVersions } from "../build-versions";
import { frameNames } from "../frame-symbols";
import { versionThatRan } from "../../lib/crash-version";
import { frameName } from "../../lib/native-frames";
import { frameLines, framesOf } from "./error-frames";
import { memoryCauses } from "./memory-causes";
import { classifyNoise } from "../noise";
import { OTEL_APP_SOURCE, OTEL_SITE, otelDateSpan, otelLogs } from "../sql";
import { windowInfo } from "../series";

const CLI = `(ServiceName = 'ardia-cli' AND ServiceVersion != '0.0.0-selftest')`;
const CLI_FAILED = `(Event = 'cli_command' AND ${CLI} AND LogAttributes['exit_code'] NOT IN ('', '0'))`;
const WHERE = `multiIf(${OTEL_SITE}, 'site', ${CLI}, 'cli', 'app')`;
const TYPE = `if(Event = 'cli_command', concat('exit ', LogAttributes['exit_code']), coalesce(nullIf(JSONExtractString(LogAttributes['$exception_types'], 1), ''), nullIf(JSONExtractString(LogAttributes['$exception_list'], 1, 'type'), ''), 'Error'))`;
const MESSAGE = `if(Event = 'cli_command', trimRight(concat('ardia ', LogAttributes['command'], ' ', LogAttributes['subcommand'])), substring(coalesce(nullIf(JSONExtractString(LogAttributes['$exception_values'], 1), ''), JSONExtractString(LogAttributes['$exception_list'], 1, 'value')), 1, 300))`;
const FILTER = `((Event = '$exception' AND (${OTEL_SITE} OR ${OTEL_APP_SOURCE} OR ${CLI})) OR ${CLI_FAILED})`;

type Where = "site" | "app" | "cli";

function bucketIndex(buckets: number[], at: number) {
  let i = -1;
  for (let lo = 0, hi = buckets.length - 1; lo <= hi; ) {
    const mid = (lo + hi) >> 1;
    if (buckets[mid]! <= at) (i = mid), (lo = mid + 1);
    else hi = mid - 1;
  }
  return i;
}

function hashId(text: string) {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619);
  return (h >>> 0).toString(36);
}

export async function errorsExceptions(range: RangeKey, signal?: AbortSignal, zone = UTC) {
  const w = windowFor(range, zone);
  const [{ builds, problem: buildsProblem }, recent, history] = await Promise.all([
    buildVersions(),
    query(
      `SELECT Uuid, toUnixTimestamp64Milli(Timestamp), ${WHERE}, DistinctId, ${TYPE}, ${MESSAGE},
         multiIf(${OTEL_SITE}, LogAttributes['release_version'], ${CLI}, LogAttributes['cli_version'], LogAttributes['crashed_version'] != '', LogAttributes['crashed_version'], toString(AppVersion)),
         if(LogAttributes['crash_images'] != '', LogAttributes['$exception_list'], substring(LogAttributes['$exception_list'], 1, 12000)), LogAttributes['$raw_user_agent'], LogAttributes['$current_url'],
         if(${OTEL_SITE}, concat(toString(Browser), ' ', LogAttributes['$browser_version'], ' · ', toString(Os)), concat('macOS ', LogAttributes['$os_version'], ' · ', LogAttributes['arch'])),
         LogAttributes['$exception_level'], LogAttributes['crash_signal'], LogAttributes['crash_images']
       FROM ${otelLogs(w.start)}
       WHERE ${FILTER} AND ${otelDateSpan(w.start)}
       ORDER BY Timestamp DESC
       LIMIT 3000`,
      signal,
    ),
    query(
      `SELECT ${WHERE} AS place, ${TYPE} AS type, ${MESSAGE} AS message, count(), min(toUnixTimestamp64Milli(Timestamp)), max(toUnixTimestamp64Milli(Timestamp))
       FROM ${otelLogs(DATA_START_MS)}
       WHERE ${FILTER} AND ${otelDateSpan(DATA_START_MS)}
       GROUP BY place, type, message`,
      signal,
    ),
  ]);

  const historyByKey = new Map(history.map((r) => [`${str(r[0])}|${str(r[1])}|${str(r[2])}`, { total: num(r[3]), firstSeen: num(r[4]), lastSeen: num(r[5]) }]));
  type Row = { id: string; at: number; where: Where; person: string; type: string; message: string; version: string; reported: string; list: string; ua: string; url: string; platform: string; level: string; crashSignal: string; images: string };
  const rows: Row[] = recent.map((r) => ({
    id: str(r[0]),
    at: num(r[1]),
    where: str(r[2]) === "site" ? "site" : str(r[2]) === "cli" ? "cli" : "app",
    person: str(r[3]),
    type: str(r[4]),
    message: str(r[5]),
    ...versionThatRan(builds, str(r[13]), str(r[6])),
    list: str(r[7]),
    ua: str(r[8]),
    url: str(r[9]),
    platform: str(r[10]).trim(),
    level: str(r[11]),
    crashSignal: str(r[12]),
    images: str(r[13]),
  }));

  const stacks = new Map(rows.filter((row) => row.images).map((row) => [row.id, framesOf(row.list, row.images)]));
  const causes = await memoryCauses(stacks, (frames) => frameNames(frames, signal));

  const groups = new Map<string, Row[]>();
  const kindOf = (row: Row) => `${row.where}|${row.type}|${row.message}`;
  for (const row of rows) {
    const cause = causes.get(row.id);
    const key = cause ? `${kindOf(row)}|${cause}` : kindOf(row);
    groups.set(key, [...(groups.get(key) ?? []), row]);
  }

  const series = { app: w.buckets.map(() => 0), cli: w.buckets.map(() => 0), site: w.buckets.map(() => 0), noise: w.buckets.map(() => 0) };
  const out = [...groups].map(([key, list]) => {
    const head = list[0]!;
    const noise = head.where === "cli" ? null : classifyNoise(head.where, head.message, head.list, head.ua);
    for (const r of list) {
      const i = bucketIndex(w.buckets, r.at);
      if (i >= 0) (noise ? series.noise : series[r.where])[i]!++;
    }
    const versions = new Map<string, number>();
    for (const r of list) versions.set(r.version || "unknown", (versions.get(r.version || "unknown") ?? 0) + 1);
    const past = historyByKey.get(kindOf(head));
    const cause = causes.get(head.id) ?? "";
    return {
      id: hashId(key),
      where: head.where,
      type: head.type,
      message: cause ? `Out of memory in ${cause}` : head.message,
      cause,
      noise,
      count: list.length,
      people: new Set(list.map((r) => r.person)).size,
      total: past?.total ?? list.length,
      firstSeen: past?.firstSeen ?? Math.min(...list.map((r) => r.at)),
      lastSeen: past?.lastSeen ?? head.at,
      versions: [...versions].map(([version, count]) => ({ version, count })).sort((a, b) => b.count - a.count),
      recent: list.slice(0, 8).map((r) => ({ id: r.id, at: r.at, person: r.person, version: r.version, reported: r.reported, url: r.url, platform: r.platform, level: r.level, crashSignal: r.crashSignal, stack: stacks.get(r.id) ?? framesOf(r.list, r.images) })),
    };
  });
  const names = await frameNames(out.flatMap((g) => g.recent.flatMap((o) => o.stack.flatMap((f) => (f.native ? [f.native] : [])))), signal);
  const named = out.map(({ recent, ...group }) => ({
    ...group,
    recent: recent.map(({ stack, ...o }) => ({ ...o, frames: frameLines(stack, names), namedFrames: stack.filter((f) => f.native && frameName(f.native, names)).length })),
  }));

  return {
    window: windowInfo(w),
    buildsProblem,
    groups: named.sort((a, b) => b.count - a.count || b.lastSeen - a.lastSeen),
    series: [
      { key: "app", label: "App", values: series.app },
      { key: "cli", label: "CLI", values: series.cli },
      { key: "site", label: "Site", values: series.site },
      { key: "noise", label: "Noise", values: series.noise },
    ],
  };
}

export async function errorsLogs(range: RangeKey, signal?: AbortSignal) {
  const w = windowFor(range);
  const rows = await query(
    `SELECT toString(ServiceName), toString(SeverityText), substring(Body, 1, 240) AS text, count(), max(toUnixTimestamp64Milli(Timestamp))
     FROM telemetry.otel_logs
     WHERE Event = '' AND ServiceName NOT IN ('ardia-selftest', 'netnyahoo-selftest') AND ServiceVersion != '0.0.0-selftest' AND ${otelDateSpan(w.start)}
     GROUP BY ServiceName, SeverityText, text
     ORDER BY 4 DESC, 5 DESC, 1, 2, text
     LIMIT 60`,
    signal,
  );
  return rows.map((r) => ({ source: str(r[0]), level: str(r[1]), message: str(r[2]), count: num(r[3]), lastSeen: num(r[4]) }));
}
