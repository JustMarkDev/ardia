use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::names::{FrameSlot, Span};
use crate::tests::{GLOBALS, drawn};
use crate::{
    TELEMETRY_INTERVAL, freeze, host_main_loop_hooks, keystroke_began, keystroke_handled,
    main_loop_waiting, main_loop_woke, mark_main_thread, now_ns, record, report, runloop,
};

const FREEZE_FIELDS: [&str; 10] = [
    "action_in_flight",
    "activity",
    "freeze_ms",
    "freeze_ongoing",
    "input_ago_ms",
    "last_action",
    "last_action_ago_ms",
    "last_activity",
    "unmeasured_ms",
    "uptime",
];
const OMNIBOX_FIELDS: [&str; 4] = ["max_ms", "p50_ms", "p95_ms", "samples"];
const PERF_FIELDS: [&str; 9] = [
    "interval_s",
    "frame_main_frames",
    "frame_main_frame_p95_ms",
    "frame_main_draw_p95_ms",
    "action_key_p95_ms",
    "main_busy_p95_ms",
    "main_stall_250_500ms",
    "main_stall_500ms_1s",
    "main_stall_longest_ms",
];

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn keys(fields: &Map<String, Value>) -> Vec<&str> {
    let mut keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

fn main_loop() -> (fn(), fn()) {
    match host_main_loop_hooks() {
        Some(hooks) => {
            assert!(
                runloop::install(),
                "a host-driven main loop counts as watched"
            );
            (hooks.woke, hooks.waiting)
        }
        None => (main_loop_woke, main_loop_waiting),
    }
}

#[test]
fn a_freeze_reported_by_any_main_loop_sends_the_same_freeze_perf_and_omnibox_events() {
    let _guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    record::reset_for_tests();
    freeze::reset_for_tests();
    mark_main_thread();
    let (woke, waiting) = main_loop();
    let clock = record::freeze_clock(1_000_000_000);
    let started = clock.now();
    let mut telemetry = report::Telemetry::new(started);
    assert!(
        telemetry
            .tick(Some("a"), started, TELEMETRY_INTERVAL)
            .is_empty()
    );
    clock.advance(ms(5));
    keystroke_began();
    clock.advance(ms(5));
    keystroke_handled(Some("omnibox::Confirm"));
    let frame_start = clock.advance(ms(5));
    record::record_frame(FrameSlot::Main, 7, &drawn(frame_start, [2, 3, 4], 1), 0);
    clock.advance(ms(5));
    woke();
    clock.advance(ms(100));
    crate::record(Span::OmniboxQuery, ms(100));
    clock.advance(ms(400));
    waiting();

    let events = telemetry.tick(Some("a"), started + TELEMETRY_INTERVAL, TELEMETRY_INTERVAL);
    let names: Vec<&str> = events.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["app_freeze", "perf_gpui", "perf_omnibox"]);
    let field = |name: &str| &events.iter().find(|(n, _)| *n == name).unwrap().1;

    let freeze = field("app_freeze");
    assert_eq!(keys(freeze), FREEZE_FIELDS);
    for (key, want) in [
        ("freeze_ms", json!(500)),
        ("freeze_ongoing", json!(false)),
        ("activity", json!("omnibox_query")),
        ("last_activity", json!("omnibox_query")),
        ("unmeasured_ms", json!(400)),
        ("last_action", json!("omnibox::Confirm")),
        ("last_action_ago_ms", json!(10)),
        ("input_ago_ms", json!(15)),
    ] {
        assert_eq!(freeze[key], want, "{key}");
    }

    let perf = field("perf_gpui");
    for key in PERF_FIELDS {
        assert!(perf.contains_key(key), "perf_gpui lacks {key}");
    }
    assert!(
        perf["frame_main_frame_p95_ms"].as_f64().unwrap() > 0.0,
        "a drawn frame reaches the frame p95 that dashboards read"
    );
    assert!(!perf.contains_key("frame_main_p95_ms"));
    assert_eq!(perf["main_stall_500ms_1s"], json!(1));
    assert_eq!(perf["main_stall_longest_ms"], json!(500));

    let omnibox = field("perf_omnibox");
    assert_eq!(keys(omnibox), OMNIBOX_FIELDS);
    assert_eq!(omnibox["samples"], json!(1));
}

#[test]
fn a_freeze_still_running_after_ten_seconds_sends_the_same_fields_with_its_samples() {
    let _guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    record::reset_for_tests();
    freeze::reset_for_tests();
    mark_main_thread();
    let (woke, waiting) = main_loop();
    let clock = record::freeze_clock(1_000_000_000);
    let started = clock.now();
    let mut telemetry = report::Telemetry::new(started);
    assert!(
        telemetry
            .tick(Some("a"), started, TELEMETRY_INTERVAL)
            .is_empty()
    );
    clock.advance(ms(5));
    woke();
    let since = now_ns();
    clock.advance(Duration::from_secs(10));
    record::main_still_busy(
        since,
        now_ns(),
        freeze::Captured {
            app_active: None,
            samples: Some(1),
            stack: freeze::Stack::EMPTY,
            late_stack: freeze::Stack::EMPTY,
            wait: Some(freeze::cause::WaitKind::Lock),
            leaf_samples: Some(1),
            load: freeze::load::Load {
                main_cpu_pct: Some(3),
                machine_cpu_pct: Some(40),
                page_ins: Some(0),
            },
        },
    );
    let events = telemetry.tick(Some("a"), started + ms(1), TELEMETRY_INTERVAL);
    assert_eq!(events.len(), 1);
    let (name, fields) = &events[0];
    assert_eq!(*name, "app_freeze");
    let mut want: Vec<&str> = FREEZE_FIELDS
        .into_iter()
        .chain([
            "samples",
            "wait",
            "cause",
            "main_cpu_pct",
            "machine_cpu_pct",
        ])
        .collect();
    want.sort_unstable();
    assert_eq!(keys(fields), want);
    assert_eq!(fields["freeze_ongoing"], json!(true));
    assert_eq!(fields["wait"], json!("lock"));
    assert_eq!(fields["main_cpu_pct"], json!(3));
    assert_eq!(fields["machine_cpu_pct"], json!(40));
    assert_eq!(fields["last_activity"], json!("none"));
    assert_eq!(fields["unmeasured_ms"], json!(10_000));
    assert_eq!(fields["input_ago_ms"], Value::Null);
    waiting();
}

#[test]
fn work_and_input_from_before_sharing_turned_on_never_attribute_a_later_freeze() {
    let _guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    record::reset_for_tests();
    freeze::reset_for_tests();
    mark_main_thread();
    let (woke, waiting) = main_loop();
    let clock = record::freeze_clock(1_000_000_000);
    keystroke_began();
    clock.advance(ms(5));
    keystroke_handled(Some("omnibox::Confirm"));
    crate::record(Span::SessionSave, ms(20));
    let crossing = crate::span(Span::OmniboxQuery);
    let started = clock.advance(ms(5));
    let mut telemetry = report::Telemetry::new(started);
    assert!(
        telemetry
            .tick(Some("a"), started, TELEMETRY_INTERVAL)
            .is_empty()
    );
    clock.advance(ms(30));
    drop(crossing);
    clock.advance(ms(5));
    woke();
    clock.advance(ms(450));
    waiting();
    let events = telemetry.tick(Some("a"), started + ms(1), TELEMETRY_INTERVAL);
    let (name, freeze) = &events[0];
    assert_eq!(*name, "app_freeze");
    for (key, want) in [
        ("last_activity", json!("none")),
        ("last_action", json!("none")),
        ("last_action_ago_ms", Value::Null),
        ("input_ago_ms", Value::Null),
        ("unmeasured_ms", json!(450)),
    ] {
        assert_eq!(freeze[key], want, "{key}");
    }
}

#[test]
fn a_span_that_freezes_the_main_thread_is_its_own_last_activity() {
    let _guard = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
    record::reset_for_tests();
    freeze::reset_for_tests();
    mark_main_thread();
    crate::record(Span::SyncSave, ms(20));
    crate::span(Span::SessionSave).end_after(ms(410));
    let hang = crate::recent_hangs()[0];
    assert_eq!(hang.culprit, "session.save");
    assert_eq!(hang.last_activity, "session.save");
    assert_eq!(hang.unmeasured_ms, 0);
}
