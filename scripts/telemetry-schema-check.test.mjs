import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { checkEmitters, checkQuery, checkRepository, parseSchema } from "./telemetry-schema-check.mjs";

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url), "utf8");
const manifest = read("telemetry/schema.toml");
const schema = parseSchema(manifest);
const ops = ".agents/skills/ardia-ops/scripts/prod-telemetry.mjs";

test("the checked-in emitters and ClickHouse consumers agree in both directions", () => {
  const { reads } = checkRepository();
  assert.ok(reads > 0);
  assert.equal(schema.get("app_freeze").get("signature"), "HashedBucket");
  assert.equal(schema.get("daily_active").has("$session_id"), false);
  assert.equal(schema.get("app_crashed").get("reason"), "SafeEnum");
  assert.equal(schema.get("$exception").get("$exception_list"), "Diagnostic");
});

test("the production p95 query has both the slot and metric in the key", () => {
  const query = "SELECT quantile(0.95)(toFloat64OrZero(properties['frame_main_frame_p95_ms'])) FROM telemetry.events WHERE event = 'perf_gpui'";
  assert.equal(checkQuery(schema, ops, query), 1);
  assert.throws(() => checkQuery(schema, ops, query.replace("main_frame", "main")), /prod-telemetry.mjs:1 .*frame_main_p95_ms/);
  assert.throws(() => checkQuery(schema, ops, query.replace("perf_gpui", "perf_launch")), /frame_main_frame_p95_ms/);
  assert.throws(() => checkQuery(schema, ops, query.replace("frame_main_frame_p95_ms", "p95_ms")), /p95_ms/);
});

test("SQL, OTel, map helpers and template substitutions cannot silently read missing fields", () => {
  for (const access of [
    "LogAttributes [ 'bogus' ]", 'e.properties["bogus"]', "properties.bogus", "e.properties.bogus",
    "e.`properties`['bogus']", 'e."LogAttributes"[\'bogus\']', "properties.`bogus`",
    "mapContains(LogAttributes, 'bogus')", "arrayElementOrNull(e.properties, 'bogus')",
    "mapGetOrDefault(properties, 'bogus', 0)", "JSON_VALUE(properties, '$.bogus')",
    "JSONExtractString(properties, 'bogus')", "properties['${field}']", "LogAttributes[key]",
  ]) {
    assert.throws(() => checkQuery(schema, "infra/test.sql", `SELECT\n${access} FROM telemetry.events`), /infra\/test.sql:2/);
  }
  assert.equal(checkQuery(schema, ops, "SELECT JSON_VALUE(properties, '$.launch_ms'), e.properties.`launch_ms` WHERE e.event = 'perf_launch'"), 2);
  assert.equal(checkQuery(schema, ops, "const field = 'launch_ms'; SELECT properties['${field}'] WHERE event = 'perf_launch'"), 1);
  assert.throws(() => checkQuery(schema, ops, "SELECT LogAttributes['$session_id'] WHERE Event = 'daily_active'"), /session_id/);
  assert.equal(checkQuery(schema, "scripts/symbols/job.mjs", read("scripts/symbols/job.mjs")), 6);
});

test("renaming a real emitter cannot leave a plausible but stale manifest", () => {
  for (const [path, key, next, expected] of [
    ["profile/src/names.rs", 'Frame => "frame"', 'Frame => "render"', "perf_gpui.frame_main_frame_p95_ms"],
    ["profile/src/report.rs", "{prefix}_p95_ms", "{prefix}_p96_ms", "perf_gpui.frame_main_frame_p95_ms"],
    ["profile/src/report.rs", '"freeze_ms"', '"duration_ms"', "app_freeze.freeze_ms"],
    ["telemetry/src/daily.rs", '"weekly"', '"weekly_v2"', "daily_active.weekly"],
    ["app/src/telemetry_events/memory.rs", '"browser_mb"', '"browser_kb"', "perf_memory.browser_mb"],
    ["app/src/telemetry_events/launch.rs", '"main_ms"', '"main_time_ms"', "perf_launch.main_ms"],
  ]) {
    assert.throws(() => checkEmitters(schema, (file) => file === `crates/ardia-${path}` ? read(file).replace(key, next) : read(file)),
      (error) => error.message.includes(`No emitter for ${expected}`) && error.message.includes("Undeclared emission"));
  }
});

test("adding the typo to the contract alone cannot bless a zero", () => {
  const bogus = parseSchema(manifest.replace('"frame_main_frame_p95_ms"', '"frame_main_frame_p95_ms", "frame_main_p95_ms"'));
  assert.throws(() => checkEmitters(bogus), /No emitter for perf_gpui.frame_main_p95_ms/);
});

test("the manifest rejects duplicate properties, unit drift and unknown classes", () => {
  assert.throws(() => parseSchema('[app_freeze]\nSafeCount = ["foo", "foo"]'), /Duplicate property/);
  assert.throws(() => parseSchema('[app_freeze]\nSafeCount = ["freeze_ms"]'), /Check units/);
  assert.throws(() => parseSchema('[app_freeze]\nFreeText = ["url"]'), /Unknown privacy/);
});

test("each Android crash branch must emit its declared event and shared properties", () => {
  for (const event of ["app_crashed", "app_background_evicted"]) {
    assert.throws(() => checkEmitters(schema, (path) => path.endsWith("TelemetryRecord.kt")
      ? read(path).replace(`"${event}"`, '"renamed"') : read(path)), new RegExp(`Missing schema or emitter for ${event}`));
    assert.throws(() => checkEmitters(schema, (path) => path.endsWith("TelemetryRecord.kt")
      ? read(path).replace('"reason" to FieldValue', '"new_reason" to FieldValue') : read(path)), new RegExp(`${event}[.]new_reason`));
  }
});

test("phone and desktop crash schemas cannot substitute for one another", () => {
  for (const [event, field] of [["app_crashed", "reason"], ["$exception", "crash_thread"]]) {
    const query = `SELECT LogAttributes['${field}'] FROM telemetry.otel_logs WHERE Event = '${event}'`;
    assert.equal(checkQuery(schema, ops, query), 1);
    const other = event === "app_crashed" ? "$exception" : "app_crashed";
    assert.throws(() => checkQuery(schema, ops, query.replace(event, other)), /undeclared/);
  }
});
