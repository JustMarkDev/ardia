import type { CohortOutcomeId, CorrelationMetricId, SegmentId } from "../../lib/correlations";
import { RANGE_LABEL, windowFor, type RangeKey } from "../../lib/range";
import { compareVersions } from "../../lib/versions";
import { num, query, recentQueryStats, str } from "../clickhouse";
import { floorDay } from "../series";
import { OTEL_APP_SOURCE, OTEL_MAC, OTEL_SITE, otelDateSpan, otelLogs } from "../sql";
import { correlateCohorts } from "./correlations";
import { freezesBySignature } from "./freezes";
import { funnelsRetention, funnelsSite } from "./funnels";
import { healthVersions } from "./health";
import { performanceAll } from "./performance";
import { usersActive } from "./users";

const MIN_GROUP_SAMPLES = 30;
const MIN_GROUP_PEOPLE = 10;
const MIN_FREEZE_PEOPLE = 3;

export type InsightTone = "positive" | "warning" | "critical" | "discovery";

export type InsightCardData = {
  id: string;
  category: "Growth" | "Retention" | "Performance" | "Stability" | "Conversion";
  tone: InsightTone;
  headline: string;
  metric: string;
  detail: string;
  evidence: string;
  to: string;
  correlate?: {
    mode: "scatter" | "cohorts" | "timeseries";
    x?: CorrelationMetricId;
    y?: CorrelationMetricId;
    segment?: SegmentId;
    outcome?: CohortOutcomeId;
    range?: RangeKey;
  };
};

export type ReferrerEfficiencyRow = {
  referrer: string;
  macVisitors: number;
  downloads: number;
  conversionRate: number;
  liftVsAverage: number;
};

async function referrerEfficiency(startMs: number, signal?: AbortSignal): Promise<ReferrerEfficiencyRow[]> {
  const rows = await query(
    `SELECT
       if(ref IN ('', '$direct'), 'Direct', if(ref = 't.co', 'X (t.co)', if(ref = 'www.google.com', 'Google', ref))) AS label,
       countIf(mac_view = 1) AS mac_visitors,
       countIf(mac_view = 1 AND downloaded = 1) AS downloads
     FROM (
       SELECT
         DistinctId,
         argMinIf(toString(ReferringDomain), Timestamp, Event = '$pageview') AS ref,
         max(Event = '$pageview' AND ${OTEL_MAC}) AS mac_view,
         max(Event = 'download_clicked' AND ${OTEL_MAC}) AS downloaded
       FROM ${otelLogs(startMs)}
       WHERE Event IN ('$pageview', 'download_clicked') AND ${OTEL_SITE} AND ${otelDateSpan(startMs)} AND DistinctId != ''
       GROUP BY DistinctId
       HAVING mac_view = 1
     )
     GROUP BY GROUPING SETS ((label), ())
     HAVING mac_visitors >= 20
     ORDER BY mac_visitors DESC
     LIMIT 13`,
    signal,
  );
  const overall = rows.find((r) => str(r[0]) === "");
  const parsed = rows
    .filter((r) => str(r[0]) !== "")
    .slice(0, 12)
    .map((r) => ({
      referrer: str(r[0]),
      macVisitors: num(r[1]),
      downloads: num(r[2]),
    }));
  const totalVisitors = num(overall?.[1]);
  const totalDownloads = num(overall?.[2]);
  const avgRate = totalVisitors > 0 ? totalDownloads / totalVisitors : 0;
  return parsed.map((r) => {
    const rate = r.macVisitors > 0 ? r.downloads / r.macVisitors : 0;
    return {
      ...r,
      conversionRate: rate,
      liftVsAverage: avgRate > 0 ? rate / avgRate : 1,
    };
  });
}

async function tabMemoryScaling(startMs: number, signal?: AbortSignal) {
  const [row] = await query(
    `SELECT
       corr(toFloat64OrZero(LogAttributes['tabs']), toFloat64OrZero(LogAttributes['total_mb'])),
       quantileIf(0.5)(toFloat64OrZero(LogAttributes['total_mb']), toUInt32OrZero(LogAttributes['tabs']) BETWEEN 1 AND 5),
       quantileIf(0.5)(toFloat64OrZero(LogAttributes['total_mb']), toUInt32OrZero(LogAttributes['tabs']) >= 21),
       count(),
       countIf(toUInt32OrZero(LogAttributes['tabs']) BETWEEN 1 AND 5),
       countIf(toUInt32OrZero(LogAttributes['tabs']) >= 21),
       uniqIf(DistinctId, toUInt32OrZero(LogAttributes['tabs']) BETWEEN 1 AND 5),
       uniqIf(DistinctId, toUInt32OrZero(LogAttributes['tabs']) >= 21)
     FROM ${otelLogs(startMs)}
     WHERE Event = 'perf_memory' AND ${OTEL_APP_SOURCE} AND ${otelDateSpan(startMs)}
       AND toFloat64OrZero(LogAttributes['total_mb']) > 0 AND toUInt32OrZero(LogAttributes['tabs']) > 0 AND toUInt32OrZero(LogAttributes['tabs']) <= 500`,
    signal,
  );
  const rawR = row?.[0];
  return {
    r: rawR !== null && rawR !== undefined && Number.isFinite(Number(rawR)) ? Number(rawR) : null,
    lowTabsMb: num(row?.[1]),
    highTabsMb: num(row?.[2]),
    samples: num(row?.[3]),
    lowSamples: num(row?.[4]),
    highSamples: num(row?.[5]),
    lowPeople: num(row?.[6]),
    highPeople: num(row?.[7]),
  };
}

export async function executiveInsights(range: RangeKey, signal?: AbortSignal) {
  const w = windowFor(range);
  const [usersRes, healthRes, perfRes, siteRes, retentionRes, freezesRes, cohortsRes, refRes, scalingRes] = await Promise.allSettled([
    usersActive(range, signal),
    healthVersions(range, signal),
    performanceAll(range, signal),
    funnelsSite(range, signal),
    funnelsRetention(range, signal),
    freezesBySignature(signal),
    correlateCohorts({ range, outcome: "retained_2d" }, signal),
    referrerEfficiency(w.start, signal),
    tabMemoryScaling(w.start, signal),
  ]);

  const users = usersRes.status === "fulfilled" ? usersRes.value : null;
  const health = healthRes.status === "fulfilled" ? healthRes.value : null;
  const perf = perfRes.status === "fulfilled" ? perfRes.value : null;
  const site = siteRes.status === "fulfilled" ? siteRes.value : null;
  const retention = retentionRes.status === "fulfilled" ? retentionRes.value : null;
  const freezes = freezesRes.status === "fulfilled" ? freezesRes.value : null;
  const cohorts = cohortsRes.status === "fulfilled" ? cohortsRes.value : null;
  const referrers = refRes.status === "fulfilled" ? refRes.value : [];
  const scaling = scalingRes.status === "fulfilled" ? scalingRes.value : null;
  const sources = { users: usersRes, health: healthRes, performance: perfRes, site: siteRes, retention: retentionRes, freezes: freezesRes, cohorts: cohortsRes, referrers: refRes, scaling: scalingRes };
  const unavailable = Object.entries(sources)
    .filter(([, result]) => result.status === "rejected")
    .map(([name]) => name);
  for (const [name, result] of Object.entries(sources)) {
    if (result.status === "rejected") console.warn(`[insights] ${name} unavailable:`, result.reason instanceof Error ? result.reason.message : result.reason);
  }

  const insights: InsightCardData[] = [];

  if (cohorts && cohorts.factors.length > 0) {
    const nonTrivial = cohorts.factors.filter((f) => f.key !== "power_launches" && f.key !== "updated");
    const topRetention = nonTrivial.find((f) => f.significant && f.lift !== null && f.lift >= 1.25);
    if (topRetention && topRetention.lift) {
      insights.push({
        id: `retention-driver-${topRetention.key}`,
        category: "Retention",
        tone: "positive",
        headline: `${topRetention.label} on the first active day goes with ${topRetention.lift.toFixed(1)}× the return rate`,
        metric: `${Math.round(topRetention.withRate * 100)}% vs ${Math.round(topRetention.withoutRate * 100)}%`,
        detail: `${Math.round(topRetention.adoption * 100)}% of opted-in users did this on their first active day in the range and came back within the same fixed follow-up window more often than those who didn't.`,
        evidence: `${topRetention.withCount.toLocaleString("en-US")} users · adj p = ${topRetention.adjustedP < 0.001 ? "<0.001" : topRetention.adjustedP.toFixed(3)}`,
        to: "/correlations",
        correlate: { mode: "cohorts", outcome: "retained_2d" },
      });
    }
  }

  if (referrers.length >= 2) {
    const best = [...referrers].filter((r) => r.macVisitors >= 40 && r.downloads >= 10).sort((a, b) => b.conversionRate - a.conversionRate)[0];
    if (best && best.liftVsAverage >= 1.2) {
      insights.push({
        id: `referrer-winner-${best.referrer}`,
        category: "Conversion",
        tone: "discovery",
        headline: `${best.referrer} converts Mac visitors at ${(best.conversionRate * 100).toFixed(1)}%`,
        metric: `${best.liftVsAverage.toFixed(1)}× site avg`,
        detail: `${best.downloads.toLocaleString("en-US")} downloads from ${best.macVisitors.toLocaleString("en-US")} Mac visitors arriving via ${best.referrer}.`,
        evidence: `Compared across ${referrers.length} top referrers ${range === "all" ? "since tracking began" : `in the last ${RANGE_LABEL[range]}`}`,
        to: "/site",
      });
    }
  }

  if (
    scaling &&
    scaling.r !== null &&
    scaling.lowSamples >= MIN_GROUP_SAMPLES &&
    scaling.highSamples >= MIN_GROUP_SAMPLES &&
    scaling.lowPeople >= MIN_GROUP_PEOPLE &&
    scaling.highPeople >= MIN_GROUP_PEOPLE &&
    scaling.lowTabsMb > 0 &&
    scaling.highTabsMb > 0
  ) {
    const ratio = scaling.highTabsMb / scaling.lowTabsMb;
    insights.push({
      id: "tabs-memory-scaling",
      category: "Performance",
      tone: ratio >= 2.2 ? "warning" : "discovery",
      headline: `21+ open tabs use ${ratio.toFixed(1)}× the RAM of 1–5 tabs`,
      metric: `${(scaling.highTabsMb / 1024).toFixed(1)} GB vs ${(scaling.lowTabsMb / 1024).toFixed(1)} GB`,
      detail: `Memory correlates at r = ${scaling.r.toFixed(2)} with open tab count across ${scaling.samples.toLocaleString("en-US")} real memory samples.`,
      evidence: `${scaling.highPeople.toLocaleString("en-US")} people with 21+ tabs, ${scaling.lowPeople.toLocaleString("en-US")} with 1–5 · Pearson r on perf_memory samples`,
      to: "/correlations",
      correlate: { mode: "scatter", x: "tabs", y: "total_mb", segment: "channel" },
    });
  }

  if (health && health.versions.length > 0) {
    const stableVersions = health.versions.filter((v) => !v.nightly && /^0\.\d+\.\d+$/.test(v.version) && v.launches >= 30).sort((a, b) => compareVersions(b.version, a.version));
    const latest = stableVersions[0];
    const prev = stableVersions[1];
    if (latest && latest.uncleanRate !== null) {
      const cleanSession = Math.max(0, 1 - latest.uncleanRate);
      const crashesPer100 = latest.totalLaunches > 0 ? (100 * latest.crashes) / latest.totalLaunches : 0;
      const diff = prev?.uncleanRate != null ? (latest.uncleanRate - prev.uncleanRate) * 100 : null;
      const worse = diff !== null && diff >= 1.5;
      insights.push({
        id: `stability-${latest.version}`,
        category: "Stability",
        tone: worse ? "critical" : cleanSession >= 0.99 ? "positive" : "warning",
        headline: worse ? `Unclean exits climbed +${diff.toFixed(1)} pts on ${latest.version}` : `${latest.version} has ${(cleanSession * 100).toFixed(1)}% clean sessions`,
        metric: `${crashesPer100.toFixed(2)} crashes / 100 launches`,
        detail: `${latest.crashes.toLocaleString("en-US")} native crash reports across ${latest.totalLaunches.toLocaleString("en-US")} recorded launches (${(latest.uncleanRate * 100).toFixed(1)}% unclean across ${latest.launches.toLocaleString("en-US")} measured exits${prev && prev.uncleanRate !== null ? `; prev ${prev.version}: ${(prev.uncleanRate * 100).toFixed(1)}%` : ""}).`,
        evidence: `${latest.users.toLocaleString("en-US")} opted-in users on ${latest.version}`,
        to: "/health",
      });
    }
  }

  const topFreeze = freezes?.signatures[0];
  if (freezes && topFreeze && topFreeze.people >= MIN_FREEZE_PEOPLE) {
    const top = topFreeze;
    const topMin = Math.round(top.frozenMs / 60_000);
    insights.push({
      id: `freeze-top-${top.signature.slice(0, 16)}`,
      category: "Performance",
      tone: freezes.freezes >= 500 ? "warning" : "discovery",
      headline: `Top freeze hits ${top.people.toLocaleString("en-US")} users (${top.cause || top.activity || "main"})`,
      metric: `${topMin.toLocaleString("en-US")} min frozen`,
      detail: `${freezes.freezes.toLocaleString("en-US")} freezes in the last 7 days; the top signature accounts for ${top.freezes.toLocaleString("en-US")} of them${top.latestVersion ? ` (newest affected version ${top.latestVersion})` : ""}.`,
      evidence: top.topFrames[0] ?? top.signature,
      to: "/performance",
      correlate: { mode: "scatter", x: "tabs", y: "freezes", segment: "channel", range: "7d" },
    });
  }

  if (users && users.yesterday && users.stickiness) {
    const sticky = users.stickiness;
    insights.push({
      id: "dau-wau-stickiness",
      category: "Growth",
      tone: sticky.value >= 0.45 ? "positive" : "discovery",
      headline: `DAU / WAU stickiness was ${Math.round(sticky.value * 100)}% last week`,
      metric: `${Math.round(sticky.averageDau).toLocaleString("en-US")} / ${sticky.wau.toLocaleString("en-US")}`,
      detail: `Average daily actives over the last complete week against that week's weekly actives. ${users.yesterday.dau.toLocaleString("en-US")} counted yesterday (est. ${users.yesterday.totalLow.toLocaleString("en-US")}–${users.yesterday.totalHigh.toLocaleString("en-US")} total copies running) with ${users.nightlyShare != null ? `${Math.round(users.nightlyShare * 100)}% on Nightly` : "stable majority"}.`,
      evidence: `Daily count coverage: ${Math.round(users.yesterday.coverageLow * 100)}–${Math.round(users.yesterday.coverageHigh * 100)}%`,
      to: "/users",
    });
  }

  const todayUtc = floorDay(Date.now());
  const dauSpark = (users?.days ?? [])
    .map((day, index) => ({ day, dau: users?.measured[index] ?? null }))
    .filter((point): point is { day: number; dau: number } => point.day < todayUtc && point.dau !== null)
    .slice(-14);
  const warm = perf?.launch.find((g) => g.group === "warm") ?? null;
  const first = perf?.launch.find((g) => g.group === "first") ?? null;
  const d1Ready = retention ? retention.cohorts.filter((c) => c.d1 !== null) : [];
  const d1Size = d1Ready.reduce((s, c) => s + c.size, 0);
  const d1Rate = d1Size ? d1Ready.reduce((s, c) => s + c.d1!, 0) / d1Size : null;
  const d7InRange = retention ? retention.cohorts.filter((c) => c.d7 !== null) : [];
  const d7Historical = d7InRange.length === 0;
  const d7Pool = d7Historical ? (retention ? retention.allCohorts.filter((c) => c.d7 !== null).slice(-14) : []) : d7InRange;
  const d7Size = d7Pool.reduce((s, c) => s + c.size, 0);
  const d7Rate = d7Size ? d7Pool.reduce((s, c) => s + c.d7!, 0) / d7Size : null;

  const latestStable = health?.versions.filter((v) => !v.nightly && /^0\.\d+\.\d+$/.test(v.version) && v.launches >= 30).sort((a, b) => compareVersions(b.version, a.version))[0] ?? null;
  const prevStable = health?.versions.filter((v) => !v.nightly && /^0\.\d+\.\d+$/.test(v.version) && v.launches >= 30).sort((a, b) => compareVersions(b.version, a.version))[1] ?? null;
  const cleanExitRate = latestStable && latestStable.uncleanRate !== null ? Math.max(0, 1 - latestStable.uncleanRate) : null;
  const prevCleanExitRate = prevStable && prevStable.uncleanRate !== null ? Math.max(0, 1 - prevStable.uncleanRate) : null;
  const crashesPer100Launches = latestStable && latestStable.totalLaunches > 0 ? (100 * latestStable.crashes) / latestStable.totalLaunches : null;

  const recent = recentQueryStats();

  return {
    range,
    generatedAt: Date.now(),
    unavailable,
    pulse: {
      dau: users?.yesterday?.dau ?? null,
      todayDau: users?.today?.dau ?? null,
      estLow: users?.yesterday?.totalLow ?? null,
      estHigh: users?.yesterday?.totalHigh ?? null,
      wau: users?.wau.value ?? null,
      mau: users?.mau.value ?? null,
      stickiness: users?.stickiness?.value ?? null,
      dauSpark: dauSpark.map((point) => point.dau),
      daysSpark: dauSpark.map((point) => point.day),
      newInstalls: users?.installs.newInstalls.value ?? null,
      newInstallsCompleteDays: users?.installs.completeDays.value ?? null,
      prevNewInstallsCompleteDays: users?.installs.completeDays.previous ?? null,
      prevNewInstalls: users?.installs.comparable ? users.installs.newInstalls.previous : null,
      firstLaunches: users?.installs.firstLaunches.value ?? null,
      installsSpark: (users?.firstLaunches ?? []).slice(-14),
      macVisitors: site?.current.macVisitors ?? null,
      macDownloads: site?.current.macClickers ?? null,
      macConversion: site?.current.macVisitors ? site.current.macClickers / site.current.macVisitors : null,
      prevMacConversion: site?.previous?.macVisitors ? site.previous.macClickers / site.previous.macVisitors : null,
      d1Retention: d1Rate,
      d7Retention: d7Rate,
      d7Historical: d7Rate !== null && d7Historical,
      d1People: retention ? d1Size : null,
      warmLaunchMs: warm?.p50 ?? null,
      warmLaunchP90: warm?.p90 ?? null,
      firstLaunchMs: first?.p50 ?? null,
      memoryMb: perf?.overall.memory?.p50 ?? null,
      memoryP90: perf?.overall.memory?.p90 ?? null,
      cleanExitRate,
      prevCleanExitRate,
      crashesPer100Launches,
      latestVersion: latestStable?.version ?? null,
      prevStableVersion: prevStable?.version ?? null,
      uncleanRate: latestStable?.uncleanRate ?? null,
      prevUncleanRate: prevStable?.uncleanRate ?? null,
      freezes7d: freezes?.freezes ?? null,
      frozenMinutes7d: freezes ? Math.round(freezes.frozenMs / 60_000) : null,
    },
    insights,
    referrers: referrers.slice(0, 8),
    topRetentionFactors: (cohorts?.factors ?? []).filter((f) => f.key !== "power_launches" && f.key !== "updated").slice(0, 6),
    queryHealth: {
      cacheHits: recent.cacheHits,
      cacheMisses: recent.cacheMisses,
      medianServerMs: recent.recent.length
        ? [...recent.recent].map((r) => r.serverMs).sort((a, b) => a - b)[Math.floor(recent.recent.length / 2)]!
        : null,
    },
  };
}
