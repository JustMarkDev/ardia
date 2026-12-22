import { newerFirst, pickBuilds } from "../telemetry-causes.mjs";

export const MIN_PEOPLE = 25;
export const MIN_RATIO = 1.25;
export const MIN_Z = 3;
const NIGHTLY = /^\d+\.\d+\.\d+-nightly\.\d+$/;
const BUILD = /^\d+\.\d+\.\d+(-nightly\.\d+)?$/;
const LOOKBACK = "timestamp > now() - INTERVAL 14 DAY";
const VERSION = "properties['$app_version']";
export const CRASHED_VERSION = `multiIf(properties['crashed_version'] != '', properties['crashed_version'], properties['source'] = 'native_crash', 'unknown', ${VERSION})`;

export const nightliesSql = (filter) =>
  `SELECT ${VERSION} AS v, uniqExact(distinct_id) FROM telemetry.events WHERE event = 'app_launched' AND ${filter} AND ${LOOKBACK} AND match(v, '^[0-9.]+-nightly[.][0-9]+$') GROUP BY v`;

export function previousNightly(rows, version) {
  if (!NIGHTLY.test(version)) throw new Error("--against previous needs a nightly; name the version to compare with instead");
  const { before } = pickBuilds(rows, version);
  if (!before) throw new Error(`no earlier nightly with at least ${MIN_PEOPLE} people in the last 14 days`);
  return before;
}

export function comparisonSql(version, against, hours, filter) {
  for (const build of [version, against]) if (!BUILD.test(build)) throw new Error(`not a version: ${build}`);
  if (newerFirst(version, against) >= 0) throw new Error("--against must name an earlier version than --version");
  const builds = `('${version}', '${against}')`;
  return `WITH starts AS (
  SELECT build, arraySort(groupArray(first)) AS firsts,
    arrayFirst((from, to) -> dateDiff('second', from, to) <= 3600, arraySlice(firsts, 1, length(firsts) - ${MIN_PEOPLE - 1}), arraySlice(firsts, ${MIN_PEOPLE})) AS began
  FROM (
    SELECT ${VERSION} AS build, distinct_id AS person, min(timestamp) AS first
    FROM telemetry.events WHERE event = 'app_launched' AND ${filter} AND build IN ${builds} GROUP BY build, person
  ) GROUP BY build HAVING length(firsts) >= ${MIN_PEOPLE} AND toYear(began) > 1970
), span AS (SELECT least(${hours} * 3600, min(dateDiff('second', began, now64(6)))) AS seconds FROM starts)
SELECT build, os, count() AS people, countIf(froze) AS frozen, countIf(crashed) AS hit, any((SELECT seconds FROM span)) AS seconds
FROM (
  SELECT e.build AS build, e.os AS os, e.person AS person, countIf(e.event = 'app_launched') > 0 AS launched,
    countIf(e.event = 'app_freeze') > 0 AS froze, countIf(e.event = '$exception') > 0 AS crashed
  FROM (
    SELECT event, distinct_id AS person, properties['$os'] AS os, timestamp, if(event = '$exception', ${CRASHED_VERSION}, ${VERSION}) AS build
    FROM telemetry.events
    WHERE event IN ('app_launched', 'app_freeze', '$exception') AND ${filter}
      AND timestamp >= (SELECT min(began) FROM starts) AND build IN ${builds}
  ) AS e INNER JOIN starts AS s ON s.build = e.build
  WHERE e.timestamp >= s.began AND e.timestamp < s.began + toIntervalSecond((SELECT seconds FROM span))
  GROUP BY build, os, person HAVING launched
) GROUP BY build, os ORDER BY os, build`;
}

const zScore = (hit, people, hitBefore, before) => {
  const pooled = (hit + hitBefore) / (people + before);
  const spread = Math.sqrt(pooled * (1 - pooled) * (1 / people + 1 / before));
  return spread ? (hit / people - hitBefore / before) / spread : 0;
};

const count = (value) => {
  const number = Number(value);
  if (!Number.isSafeInteger(number) || number < 0) throw new Error("unexpected count in the comparison result");
  return number;
};

export function compareBuilds(rows, { version, against }) {
  const byOs = new Map();
  let seconds = 0;
  for (const [build, os, people, froze, crashed, span] of rows) {
    if (build !== version && build !== against) throw new Error("unexpected build in the comparison result");
    if (!byOs.has(os)) byOs.set(os, {});
    byOs.get(os)[build === version ? "now" : "was"] = { people: count(people), freezes: count(froze), crashes: count(crashed) };
    if (count(froze) > count(people) || count(crashed) > count(people)) throw new Error("more people affected than launched in the comparison result");
    seconds = count(span);
  }
  const none = { people: 0, freezes: 0, crashes: 0 };
  const systems = [...byOs].map(([os, { now = none, was = none }]) => ({ os, now, was, judged: now.people >= MIN_PEOPLE && was.people >= MIN_PEOPLE }));
  const worse = [];
  for (const { os, now, was } of systems.filter((system) => system.judged)) {
    for (const kind of ["freezes", "crashes"]) {
      const [hit, hitBefore] = [now[kind], was[kind]];
      const ratio = hit / now.people / (hitBefore / was.people);
      if (hit && ratio >= MIN_RATIO && zScore(hit, now.people, hitBefore, was.people) >= MIN_Z) worse.push({ os, kind, now: hit, people: now.people, was: hitBefore, before: was.people });
    }
  }
  const verdict = worse.length ? "ALERT" : systems.some((system) => system.judged) ? "HEALTHY" : "INSUFFICIENT_DATA";
  return { version, against, hours: Math.round(seconds / 360) / 10, verdict, systems, worse };
}

const share = (hit, people) => (people ? `${((100 * hit) / people).toFixed(1)}%` : "n/a");

export function formatComparison({ version, against, hours, verdict, systems, worse }) {
  const lines = [`${version} against ${against}: people affected in the first ${hours} hours of each build`, `Verdict: ${verdict}`];
  for (const { os, now, was, judged } of systems) {
    lines.push(`  ${os}: froze ${share(now.freezes, now.people)} (was ${share(was.freezes, was.people)}), crashed ${share(now.crashes, now.people)} (was ${share(was.crashes, was.people)}), ${now.people} people (was ${was.people})${judged ? "" : `  [fewer than ${MIN_PEOPLE} people, not judged]`}`);
  }
  for (const { os, kind, now, people, was, before } of worse) {
    const caution = was ? "" : `. ${against} reported none here, so check that it could`;
    lines.push(`  WORSE: ${os} ${kind}, ${now} of ${people} people against ${was} of ${before}${caution}`);
  }
  return lines.join("\n");
}
