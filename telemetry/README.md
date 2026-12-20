# Telemetry contract

Run `node scripts/telemetry-schema-check.mjs` to compare the manifest to the desktop Rust emitters, Android phone events and ClickHouse reads in scripts and infrastructure. Conventions CI runs `node --test scripts/telemetry-schema-check.test.mjs` on a full checkout. The checker automatically includes the optional Ardia Ops production telemetry script when installed under the repository skills. Pass additional SQL or script paths on the command line to check an external copy without executing it.

## Adding a property

Add the exact wire name to the event in [schema.toml](schema.toml) alongside the emitter. Each TOML table groups its keys into arrays of quoted names. Keep each property in exactly one group.

| Group | Meaning |
| --- | --- |
| SafeCount | Numeric measures such as counts, rates, sizes or explicitly named non-millisecond units |
| SafeMs | Milliseconds with an `_ms` suffix |
| SafeEnum | Closed labels, booleans, version values and buckets |
| HashedBucket | A derived grouping signature |
| Diagnostic | Existing restricted metadata or diagnostic payloads, including stack frames and session IDs |

The schema describes names. It grants no permission to capture data. Keep existing consent checks, sanitizers and raw diagnostic handling. The desktop crash event is `$exception`. Android sends `app_background_evicted` for background low-memory exits and `app_crashed` for other crashes. The independent `daily_active` payload has no session context. The `query_only` table lists other data sources read by shared queries, including site and feedback fields. It cannot supply properties to a query scoped to a core event.

Use literal map lookups in SQL. The checker recognizes `properties`, `LogAttributes`, the shared stats placeholder, map helpers and JSON extraction. Simple event filters narrow the allowed keys. Mixed or unscoped statements use the union of declared keys. Unresolved dynamic lookups fail. When changing emitter construction or SQL syntax, update the corresponding extractor and add a negative fixture. For example, the main frame time is `perf_gpui.frame_main_frame_p95_ms`. The first `frame` names the family and the second names its metric.

## Local flight recorder

The desktop control socket's `profile` result includes `flight` and, when a stall is available, `before_stall`. Every locally recorded stall wakes the reporter, including stalls below the upload threshold and those beyond the upload cap. The reporter retains the latest observed stall's tail so subsequent frames can reuse the ring. The iPhone and Android Rust core exposes `recent_flight_events()` for actions, navigation and memory trim signals. These are in-memory diagnostics. No new fields are uploaded, written to disk or recovered from a previous process.

The shared ring holds 2,048 records. Each local report takes up to 256 events from the last five seconds ending at the requested monotonic timestamp. A high event rate can shorten the available history. For a crash handler with a small stack, supply a preallocated slice to `snapshot_into` or `recent_before`. The convenience `snapshot_recent` owns a full fixed-capacity array.

Writers reserve a sequence number, claim its slot, store atomic payload words and publish the generation. A writer delayed by a full lap cannot replace a newer generation. A conflicting claim returns false immediately. Readers pin a sequence boundary and validate each generation on both sides of its payload. Incomplete or overwritten records are skipped. Reservation order defines the returned order across counter wrap and across producers whose timestamps may overlap.

Only record monotonic nanoseconds, enum codes, clipped timings and short process-local operation counters. Never encode identifiers or user content in numeric fields. The desktop IPC pair uses the low 16 bits of the request counter. Gate span codes come from the profiler's gate enum. The mobile sample kind and action code use the shared Rust enum discriminants.

Run `cargo kani -p ardia-flight-recorder` for the symbolic bounds, representation and overwrite checks. The overwrite model explicitly schedules four reader loads against four writer steps. Rust tests also exercise live producers. Run `cargo test --release -p ardia-flight-recorder million_writes -- --nocapture` separately for the one-million-write measurement.
