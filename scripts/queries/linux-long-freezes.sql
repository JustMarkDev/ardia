SELECT
  wait,
  uniqExact(person) AS people,
  countIf(NOT ongoing) AS ended,
  countIf(ongoing) AS still_frozen_at_10_s,
  round(quantileIf(0.5)(freeze_ms, NOT ongoing) / 1000, 1) AS median_s,
  round(max(freeze_ms) / 1000, 1) AS longest_s,
  round(quantileIf(0.5)(gap_s, gap_s > 0) / 60, 1) AS median_minutes_since_the_last,
  round(avgIf(main_cpu_pct, has_load)) AS main_cpu_pct,
  round(avgIf(machine_cpu_pct, has_load)) AS machine_cpu_pct,
  topK(2)(activity) AS activities,
  topK(2)(last_action) AS last_actions,
  groupUniqArray(4)(version) AS versions
FROM
(
  SELECT
    distinct_id AS person,
    app_version AS version,
    if(properties['wait'] = '', 'not sent (older build)', properties['wait']) AS wait,
    toFloat64OrZero(properties['freeze_ms']) AS freeze_ms,
    properties['freeze_ongoing'] = 'true' AS ongoing,
    properties['main_cpu_pct'] != '' AS has_load,
    toFloat64OrZero(properties['main_cpu_pct']) AS main_cpu_pct,
    toFloat64OrZero(properties['machine_cpu_pct']) AS machine_cpu_pct,
    properties['activity'] AS activity,
    properties['last_action'] AS last_action,
    if(ongoing, 0, dateDiff('second', lagInFrame(timestamp, 1, timestamp) OVER (PARTITION BY distinct_id, session_id, properties['freeze_ongoing'] ORDER BY timestamp ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW), timestamp)) AS gap_s
  FROM telemetry.events
  WHERE event = 'app_freeze' AND os = 'Linux' AND timestamp >= now() - INTERVAL 7 DAY
    AND toFloat64OrZero(properties['freeze_ms']) >= 5000
)
GROUP BY wait
ORDER BY people DESC, ended DESC
