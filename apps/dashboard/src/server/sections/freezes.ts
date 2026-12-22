import { num, query, str } from "../clickhouse";
import { frameNames } from "../frame-symbols";
import { OTEL_APP_SOURCE, otelRecentDays, otelLogs } from "../sql";
import { topOwnFrames } from "../../lib/freeze-frames";
import { frameLabel, frameName } from "../../lib/native-frames";
import { newestVersion } from "../../lib/versions";

export type FreezeSignature = {
  signature: string;
  people: number;
  freezes: number;
  frozenMs: number;
  cause: string;
  wait: string;
  activity: string;
  latestVersion: string;
  topFrames: string[];
  rawFrames: string[];
  named: boolean;
};

export async function freezesBySignature(signal?: AbortSignal) {
  const from = otelLogs(Date.now() - 7 * 86_400_000);
  const span = otelRecentDays(7);
  const [rows, totals] = await Promise.all([
    query(
      `SELECT LogAttributes['signature'] AS signature,
         uniqExact(DistinctId) AS people,
         count() AS freezes,
         sum(toUInt64OrZero(LogAttributes['freeze_ms'])) AS frozen_ms,
         topKIf(1)(LogAttributes['cause'], LogAttributes['cause'] != '')[1] AS cause,
         topKIf(1)(LogAttributes['wait'], LogAttributes['wait'] != '')[1] AS wait,
         topK(1)(LogAttributes['activity'])[1] AS activity,
         groupUniqArray(64)(toString(AppVersion)) AS versions,
         argMax(LogAttributes['freeze_frames'], Timestamp) AS frames,
         argMax(LogAttributes['freeze_images'], Timestamp) AS images
       FROM ${from}
       WHERE Event = 'app_freeze' AND ${span} AND ${OTEL_APP_SOURCE} AND LogAttributes['signature'] != ''
       GROUP BY signature
       ORDER BY people DESC, frozen_ms DESC
       LIMIT 50`,
      signal,
    ),
    query(
      `SELECT uniqExact(DistinctId), count(), sum(toUInt64OrZero(LogAttributes['freeze_ms']))
       FROM ${from}
       WHERE Event = 'app_freeze' AND ${span} AND ${OTEL_APP_SOURCE} AND LogAttributes['signature'] != ''`,
      signal,
    ),
  ]);
  const tops = rows.map((r) => topOwnFrames(str(r[8]), str(r[9])));
  const names = await frameNames(tops.flat(), signal);
  const signatures: FreezeSignature[] = rows.map((r, i) => ({
    signature: str(r[0]),
    people: num(r[1]),
    freezes: num(r[2]),
    frozenMs: num(r[3]),
    cause: str(r[4]),
    wait: str(r[5]),
    activity: str(r[6]),
    latestVersion: newestVersion(r[7]),
    topFrames: tops[i]!.map((f) => frameLabel(f, names)),
    rawFrames: tops[i]!.map((f) => f.raw),
    named: tops[i]!.some((f) => frameName(f, names)),
  }));
  const total = totals[0];
  return {
    signatures,
    people: total ? num(total[0]) : 0,
    freezes: total ? num(total[1]) : 0,
    frozenMs: total ? num(total[2]) : 0,
    namedPlaces: signatures.filter((s) => s.named).length,
  };
}
