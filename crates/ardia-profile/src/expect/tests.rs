use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::frustration::{Frustration, read_exit_marker};
use super::gates::Gates;
use super::registry::{Began, COOLDOWN_NS, Registry, SESSION_CAP, SLOTS};
use super::*;

mod walk;

const MS: u64 = 1_000_000;
const T0: u64 = 1_000 * MS;
const ON: Delivery<'static> = Delivery::On("epoch");

const STUCK_FIELDS: [&str; 19] = [
    "kind",
    "stage",
    "held_bucket_ms",
    "window_kind",
    "health_known",
    "platform_key",
    "platform_main",
    "gpui_active",
    "ardia_focused",
    "visible",
    "display_link_attached",
    "drawables_parked",
    "pending_presents",
    "first_frame_drawn",
    "frame_count",
    "last_frame_age_ms",
    "queued_keys",
    "stall_recoveries",
    "stalled_with",
];

fn sharing() -> Watchdog {
    let mut watchdog = Watchdog::new();
    watchdog.drain(1, ON);
    watchdog
}

fn surface(category: Category, window: u64) -> Surface {
    Surface { category, window }
}

fn named<'a>(
    events: &'a [(&'static str, Map<String, Value>)],
    name: &str,
) -> Vec<&'a Map<String, Value>> {
    events
        .iter()
        .filter(|(event, _)| *event == name)
        .map(|(_, fields)| fields)
        .collect()
}

fn only_allowed_fields(fields: &Map<String, Value>) {
    let allowed: BTreeSet<&str> = STUCK_FIELDS.into_iter().collect();
    for (name, value) in fields {
        assert!(allowed.contains(name.as_str()), "{name} is not allowed");
        assert!(
            value.is_boolean() || value.is_number() || value.is_null() || name_is_enum(name, value),
            "{name} carries free text: {value}"
        );
    }
}

fn name_is_enum(name: &str, value: &Value) -> bool {
    let allowed: &[&str] = match name {
        "kind" => &["window_first_frame", "focus_follow", "submit_navigate"],
        "stage" => &["started", "queued", "provider"],
        "window_kind" => &[
            "main",
            "little",
            "private",
            "settings",
            "onboarding",
            "import",
            "intro",
            "inspector",
        ],
        _ => &[],
    };
    value.as_str().is_some_and(|text| allowed.contains(&text))
}

#[test]
fn a_private_window_that_draws_in_time_reports_nothing() {
    let mut watchdog = sharing();
    watchdog.window_opened(7, Category::Private, T0);
    watchdog.presented(7, T0 + 1_900 * MS);
    assert!(watchdog.drain(T0 + 10_000 * MS, ON).is_empty());
    assert_eq!(watchdog.registry.tally().fulfilled, 1);
}

#[test]
fn a_private_window_with_no_first_frame_is_reported_once_at_two_seconds() {
    let mut watchdog = sharing();
    watchdog.window_opened(7, Category::Private, T0);
    watchdog.health.update(7, |health| {
        health.platform.key = true;
        health.focus.gpui_active = true;
        health.queued_keys = 3;
    });
    assert!(watchdog.drain(T0 + 1_999 * MS, ON).is_empty());
    let events = watchdog.drain(T0 + 2_000 * MS, ON);
    let stuck = named(&events, STUCK_EVENT);
    assert_eq!(stuck.len(), 1);
    only_allowed_fields(stuck[0]);
    assert_eq!(stuck[0]["kind"], "window_first_frame");
    assert_eq!(stuck[0]["window_kind"], "private");
    assert_eq!(stuck[0]["held_bucket_ms"], 2_000);
    assert_eq!(stuck[0]["first_frame_drawn"], false);
    assert_eq!(stuck[0]["platform_key"], true);
    assert_eq!(stuck[0]["ardia_focused"], false);
    assert_eq!(stuck[0]["queued_keys"], 3);
    assert_eq!(stuck[0]["last_frame_age_ms"], Value::Null);
    assert!(watchdog.drain(T0 + 60_000 * MS, ON).is_empty());
}

#[test]
fn focus_follow_is_fulfilled_by_ardia_focus_or_reported_after_half_a_second() {
    let mut watchdog = sharing();
    let main = surface(Category::Main, 3);
    watchdog.expect(Kind::FocusFollow, main, T0);
    watchdog
        .registry
        .fulfil_where(Kind::FocusFollow, |surface| surface.window == 3);
    assert!(watchdog.drain(T0 + 600 * MS, ON).is_empty());

    watchdog.expect(Kind::FocusFollow, main, T0 + 1_000 * MS);
    assert!(watchdog.drain(T0 + 1_499 * MS, ON).is_empty());
    let events = watchdog.drain(T0 + 1_500 * MS, ON);
    let stuck = named(&events, STUCK_EVENT);
    assert_eq!(stuck.len(), 1);
    assert_eq!(stuck[0]["kind"], "focus_follow");
    assert_eq!(stuck[0]["window_kind"], "main");
    assert_eq!(stuck[0]["health_known"], false);
    assert_eq!(stuck[0]["held_bucket_ms"], 500);
}

#[test]
fn submit_navigate_is_fulfilled_at_the_coordinator_or_reported_with_its_stage() {
    let mut watchdog = sharing();
    let private = surface(Category::Private, 9);
    let token = watchdog
        .expect(Kind::SubmitNavigate, private, T0)
        .expect("token");
    assert!(watchdog.registry.fulfil(token));
    assert!(!watchdog.registry.fulfil(token));
    assert!(watchdog.drain(T0 + 5_000 * MS, ON).is_empty());

    let token = watchdog
        .expect(Kind::SubmitNavigate, private, T0 + 6_000 * MS)
        .expect("token");
    watchdog.registry.advance(token, Stage::Queued);
    assert_eq!(
        watchdog.expect(Kind::SubmitNavigate, private, T0 + 6_400 * MS),
        Some(token)
    );
    assert!(named(&watchdog.drain(T0 + 6_999 * MS, ON), STUCK_EVENT).is_empty());
    let events = watchdog.drain(T0 + 7_000 * MS, ON);
    let stuck = named(&events, STUCK_EVENT);
    assert_eq!(stuck.len(), 1);
    assert_eq!(stuck[0]["kind"], "submit_navigate");
    assert_eq!(stuck[0]["stage"], "queued");
    assert_eq!(stuck[0]["window_kind"], "private");
    assert!(!watchdog.registry.fulfil(token));
}

#[test]
fn a_second_enter_before_the_first_lands_is_a_frustration_tagged_with_the_expectation() {
    let mut watchdog = sharing();
    let main = surface(Category::Main, 1);
    watchdog.expect(Kind::SubmitNavigate, main, T0);
    watchdog.expect(Kind::SubmitNavigate, main, T0 + 100 * MS);
    let events = watchdog.drain(T0 + 200 * MS, ON);
    assert_eq!(
        named(&events, FRUSTRATION_EVENT),
        [&Map::from_iter([
            ("signal".into(), json!("enter_repeat")),
            ("during".into(), json!("submit_navigate")),
        ])]
    );
}

#[test]
fn reports_cool_down_per_kind_and_stop_at_the_session_cap() {
    let mut registry = Registry::new();
    let mut reported = 0;
    let mut now = T0;
    for window in 0..40 {
        registry.expect(Kind::FocusFollow, surface(Category::Main, window), now);
        now += Kind::FocusFollow.deadline_ns();
        registry.tick(now, true, |stuck| reported += usize::from(stuck.reported));
    }
    assert_eq!(reported, 1);
    for round in 0..(u64::from(SESSION_CAP) * 2) {
        now += COOLDOWN_NS;
        let kind = Kind::ALL[(round % 3) as usize];
        registry.expect(kind, surface(Category::Little, 100 + round), now);
        registry.tick(now + kind.deadline_ns(), true, |stuck| {
            reported += usize::from(stuck.reported)
        });
    }
    assert_eq!(reported, usize::from(SESSION_CAP));
    assert_eq!(registry.live(), 0);
}

#[test]
fn a_full_registry_refuses_instead_of_growing() {
    let mut registry = Registry::new();
    for window in 0..SLOTS as u64 {
        assert!(matches!(
            registry.expect(Kind::WindowFirstFrame, surface(Category::Main, window), T0),
            Began::New(_)
        ));
    }
    assert_eq!(
        registry.expect(Kind::WindowFirstFrame, surface(Category::Main, 99), T0),
        Began::Full
    );
    assert_eq!(registry.tally().refused, 1);
    assert_eq!(registry.window_closed(3), 1);
    assert_eq!(registry.consent_changed(), SLOTS - 1);
    assert_eq!(registry.live(), 0);
}

#[test]
fn a_gate_reports_its_oldest_waiter_once_with_depth() {
    let mut gates = Gates::new();
    let first = gates.enter(Gate::OmniboxIndex, T0);
    gates.enter(Gate::OmniboxIndex, T0 + 500 * MS);
    let mut sent = Vec::new();
    gates.tick(T0 + 1_999 * MS, true, |fields| sent.push(fields));
    assert!(sent.is_empty());
    assert_eq!(gates.next_due(), Some(T0 + gate::STUCK_AFTER_NS));
    gates.tick(T0 + 2_000 * MS, true, |fields| sent.push(fields));
    assert_eq!(
        Value::Array(sent.drain(..).map(Value::Object).collect()),
        json!([{"gate": "omnibox_pending_index", "oldest_ms": 2000, "depth": 2}])
    );
    gates.tick(T0 + 9_000 * MS, true, |fields| sent.push(fields));
    assert!(sent.is_empty());
    gates.leave(Gate::OmniboxIndex, first);
    assert_eq!(gates.depth(Gate::OmniboxIndex), 1);
    gates.tick(T0 + 9_000 * MS, true, |fields| sent.push(fields));
    assert!(sent.is_empty(), "the next waiter is inside the cooldown");
    for _ in 0..gates::TRACKED + 4 {
        gates.enter(Gate::SwitchHold, T0);
    }
    assert_eq!(gates.depth(Gate::SwitchHold), gates::TRACKED as u32 + 4);
}

#[test]
fn closing_a_window_soon_after_opening_it_and_quitting_after_a_stuck_window_are_noted() {
    let mut watchdog = sharing();
    watchdog.window_opened(5, Category::Main, T0);
    watchdog.presented(5, T0 + 10 * MS);
    watchdog.window_closed(5, T0 + 4_000 * MS);
    watchdog.window_opened(6, Category::Little, T0);
    watchdog.window_closed(6, T0 + 6_000 * MS);
    let events = watchdog.drain(T0 + 6_000 * MS, ON);
    let noted = named(&events, FRUSTRATION_EVENT);
    assert_eq!(noted.len(), 1);
    assert_eq!(noted[0]["signal"], "close_soon_after_open");
    assert!(named(&events, STUCK_EVENT).is_empty());

    assert!(!watchdog.stuck_recently(T0));
    watchdog.window_opened(8, Category::Main, T0);
    watchdog.drain(T0 + 2_000 * MS, ON);
    assert!(watchdog.stuck_recently(T0 + 11_999 * MS));
    assert!(!watchdog.stuck_recently(T0 + 12_000 * MS));

    let marker = frustration::exit_marker(50_000, true, "epoch").unwrap();
    let carried = |now| read_exit_marker(&marker, now).map(|carried| carried.signals);
    assert_eq!(
        carried(59_999),
        Some([
            Some(Signal::QuitAfterStuck),
            Some(Signal::RelaunchAfterQuit)
        ])
    );
    assert_eq!(carried(60_000), Some([Some(Signal::QuitAfterStuck), None]));
    assert_eq!(read_exit_marker("garbage", 0), None);
    assert_eq!(read_exit_marker("50000 1", 50_001), None);
    assert_eq!(frustration::exit_marker(50_000, false, ""), None);
    assert_eq!(frustration::exit_marker(50_000, false, "two words"), None);
    assert_eq!(
        read_exit_marker(
            &frustration::exit_marker(50_000, false, "e").unwrap(),
            40_000
        )
        .map(|carried| carried.signals),
        Some([None, None])
    );
}

#[test]
fn a_consent_change_drops_gate_waiters_entered_before_it() {
    let mut gates = Gates::new();
    let earlier = gates.enter(Gate::PageFirst, T0);
    for _ in 0..gates::TRACKED {
        gates.enter(Gate::SwitchHold, T0);
    }
    let untracked_earlier = gates.enter(Gate::SwitchHold, T0);
    gates.consent_changed();
    assert_eq!(gates.depth(Gate::PageFirst), 0);
    assert_eq!(gates.depth(Gate::SwitchHold), 0);
    assert_eq!(gates.next_due(), None);
    let mut sent = Vec::new();
    gates.tick(T0 + 10_000 * MS, true, |fields| sent.push(fields));
    assert!(
        sent.is_empty(),
        "work seen before consent is never reported"
    );
    let later = gates.enter(Gate::PageFirst, T0 + 10_000 * MS);
    gates.leave(Gate::PageFirst, earlier);
    gates.leave(Gate::SwitchHold, untracked_earlier);
    assert_eq!(gates.depth(Gate::PageFirst), 1);
    gates.tick(T0 + 12_000 * MS, true, |fields| sent.push(fields));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["gate"], "page_first");
    assert_eq!(sent[0]["depth"], 1);
    gates.leave(Gate::PageFirst, later);
    assert_eq!(gates.depth(Gate::PageFirst), 0);
}

#[test]
fn a_consent_change_drops_frustration_and_stuck_history_seen_before_it() {
    let mut watchdog = Watchdog::new();
    watchdog.note(Signal::DockWhileActive);
    watchdog.window_opened(4, Category::Main, T0);
    watchdog.drain(T0 + 2_000 * MS, Delivery::Off);
    assert!(watchdog.stuck_recently(T0 + 3_000 * MS));
    watchdog.consent_changed();
    assert!(!watchdog.stuck_recently(T0 + 3_000 * MS));
    watchdog.window_closed(4, T0 + 3_000 * MS);
    assert!(watchdog.drain(T0 + 3_000 * MS, ON).is_empty());

    watchdog.window_opened(5, Category::Private, T0 + 4_000 * MS);
    watchdog.note(Signal::DeadClickRepeat);
    watchdog.consent_changed();
    watchdog.window_closed(5, T0 + 5_000 * MS);
    assert!(watchdog.drain(T0 + 9_000 * MS, ON).is_empty());
}

#[test]
fn quit_and_relaunch_signals_wait_for_the_sink_and_reach_only_their_consent_period() {
    let marker = frustration::exit_marker(50_000, true, "a").unwrap();
    let carried = || read_exit_marker(&marker, 55_000);
    let mut watchdog = Watchdog::new();
    watchdog.carry(carried(), T0);
    assert_eq!(watchdog.due(), Some(T0));
    assert!(watchdog.drain(T0, Delivery::Unwired).is_empty());
    assert!(watchdog.carried.is_some(), "kept until the sink is wired");
    assert_eq!(watchdog.due(), Some(T0 + CARRIED_RETRY_NS));
    assert!(watchdog.drain(T0 + 5_000 * MS, Delivery::Off).is_empty());
    assert!(
        watchdog.carried.is_some(),
        "kept while consent isn't known yet"
    );
    let events = watchdog.drain(T0 + 10_000 * MS, Delivery::On("a"));
    let signals: Vec<_> = named(&events, FRUSTRATION_EVENT)
        .iter()
        .map(|fields| fields["signal"].clone())
        .collect();
    assert_eq!(
        signals,
        [json!("quit_after_stuck"), json!("relaunch_after_quit")]
    );
    assert_eq!(watchdog.due(), None);

    let mut other_period = Watchdog::new();
    other_period.carry(carried(), T0);
    assert!(other_period.drain(T0, Delivery::On("b")).is_empty());
    assert!(other_period.carried.is_none());
    assert!(other_period.drain(T0, Delivery::On("a")).is_empty());

    let mut never_shared = Watchdog::new();
    never_shared.carry(carried(), T0);
    assert!(
        never_shared
            .drain(T0 + CARRIED_GIVE_UP_NS, Delivery::Off)
            .is_empty()
    );
    assert!(never_shared.carried.is_none());
    assert_eq!(never_shared.due(), None);
}

#[test]
fn debug_windows_keeps_a_row_for_every_open_window_past_any_fixed_limit() {
    let mut table = health::Table::new();
    for window in 1..=100 {
        table.opened(window, Category::Main);
    }
    assert_eq!(table.len(), 100);
    assert_eq!(table.all(T0).len(), 100);
    for window in 1..=100 {
        table.closed(window);
    }
    assert_eq!(table.len(), 0);
}

#[test]
fn a_cancelled_queued_submit_never_reports_after_its_deadline() {
    let mut watchdog = sharing();
    let main = surface(Category::Main, 21);
    watchdog.expect(Kind::SubmitNavigate, main, T0);
    watchdog
        .registry
        .advance_where(Kind::SubmitNavigate, Stage::Queued, |s| s.window == 21);
    assert_eq!(
        watchdog
            .registry
            .cancel_where(Kind::SubmitNavigate, |s| s.window == 21),
        1
    );
    assert!(watchdog.drain(T0 + 1_500 * MS, ON).is_empty());
}

#[test]
fn releasing_a_reported_gate_waiter_exposes_the_next_overdue_one() {
    let mut gates = Gates::new();
    let first = gates.enter(Gate::OmniboxIndex, T0);
    gates.enter(Gate::OmniboxIndex, T0 + 100 * MS);
    let mut sent = Vec::new();
    gates.tick(T0 + 2_000 * MS, true, |fields| sent.push(fields));
    assert_eq!(sent.len(), 1);
    assert_eq!(gates.next_due(), None, "the reported waiter hides the rest");
    gates.leave(Gate::OmniboxIndex, first);
    assert_eq!(gates.next_due(), Some(T0 + 100 * MS + gate::STUCK_AFTER_NS));
}

#[test]
fn dropping_a_reported_gate_waiter_wakes_the_reporter_for_the_next_one() {
    let _guard = crate::tests::GLOBALS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::record::reset_for_tests();
    reset_for_tests();
    let clock = crate::record::freeze_clock(T0);
    drain(crate::now_ns(), ON);
    let first = gate::hold(Gate::ContentRules);
    clock.advance(std::time::Duration::from_millis(100));
    let second = gate::hold(Gate::ContentRules);
    clock.advance(std::time::Duration::from_millis(2_000));
    assert_eq!(named(&drain(crate::now_ns(), ON), GATE_EVENT).len(), 1);
    assert_eq!(due_in_ns(crate::now_ns()), None);
    let woken = || crate::report_wake().1.lock().unwrap().try_recv().is_ok();
    while woken() {}
    drop(first);
    assert!(
        woken(),
        "the reporter wakes for the waiter the drop exposed"
    );
    assert_eq!(due_in_ns(crate::now_ns()), Some(0));
    drop(second);
    reset_for_tests();
}

#[test]
fn frustration_counts_stay_bounded_per_signal() {
    let mut frustration = Frustration::new();
    let mut sent = 0;
    for _ in 0..100 {
        frustration.note(Signal::DockWhileActive, None);
        frustration.drain(true, |_| sent += 1);
    }
    assert_eq!(sent, 20);
}

#[test]
fn health_rows_list_every_window_by_category_without_ids() {
    let mut table = health::Table::new();
    table.opened(11, Category::Settings);
    table.opened(12, Category::Private);
    table.opened(13, Category::Main);
    table.presented(13, T0);
    table.presented(13, T0 + 16 * MS);
    table.closed(11);
    let rows = table.all(T0 + 116 * MS);
    let categories: Vec<_> = rows.iter().map(|row| row["category"].clone()).collect();
    assert_eq!(categories, [json!("main"), json!("private")]);
    assert_eq!(rows[0]["frame_count"], 2);
    assert_eq!(rows[0]["last_frame_age_ms"], 100);
    let text = serde_json::to_string(&rows).unwrap();
    for id in ["11", "12", "13"] {
        assert!(!text.contains(&format!(":{id}")), "{text}");
    }
}

#[test]
fn the_reporter_thread_sends_app_stuck_through_the_consented_sink() {
    let _guard = crate::tests::GLOBALS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    crate::record::reset_for_tests();
    reset_for_tests();
    let clock = crate::record::freeze_clock(T0);
    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&sent);
    crate::set_telemetry(
        std::sync::Arc::new(|| Some("epoch".to_owned())),
        std::sync::Arc::new(move |name, fields, _| seen.lock().unwrap().push((name, fields))),
    );
    drain(T0, Delivery::On("epoch"));
    window_opened(42, Category::Private);
    let started = std::time::Instant::now();
    let reporter = std::thread::spawn(move || {
        crate::run_report_loop(crate::Mode::On, started, crate::TELEMETRY_INTERVAL)
    });
    clock.advance(std::time::Duration::from_millis(2_000));
    crate::wake_reporter();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline
        && !sent
            .lock()
            .unwrap()
            .iter()
            .any(|(name, _)| *name == STUCK_EVENT)
    {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    crate::STOPPING.store(true, std::sync::atomic::Ordering::Release);
    crate::wake_reporter();
    reporter.join().expect("the reporter exits");
    crate::reset_telemetry_for_tests();
    reset_for_tests();
    let sent = sent.lock().unwrap();
    let stuck: Vec<_> = sent
        .iter()
        .filter(|(name, _)| *name == STUCK_EVENT)
        .collect();
    assert_eq!(stuck.len(), 1);
    assert_eq!(stuck[0].1["window_kind"], "private");
    assert_eq!(stuck[0].1["kind"], "window_first_frame");
}

#[test]
fn a_new_consent_epoch_seen_at_drain_drops_earlier_observations_atomically() {
    let mut watchdog = sharing();
    watchdog.gates.enter(Gate::PageFirst, T0);
    watchdog.expect(Kind::FocusFollow, surface(Category::Private, 2), T0);
    watchdog.note(Signal::DockWhileActive);
    assert!(
        watchdog
            .drain(T0 + 5_000 * MS, Delivery::On("next"))
            .is_empty(),
        "everything seen before the reporter learned the new epoch is dropped with it"
    );
    watchdog.gates.enter(Gate::PageFirst, T0 + 5_000 * MS);
    let events = watchdog.drain(T0 + 7_000 * MS, Delivery::On("next"));
    assert_eq!(named(&events, GATE_EVENT).len(), 1);
}

#[test]
fn misses_while_sharing_is_off_spend_no_report_budget() {
    let mut registry = Registry::new();
    let mut now = T0;
    for window in 0..u64::from(SESSION_CAP) * 2 {
        registry.expect(Kind::FocusFollow, surface(Category::Main, window), now);
        now += COOLDOWN_NS;
        registry.tick(now, false, |stuck| assert!(!stuck.reported));
    }
    registry.expect(Kind::FocusFollow, surface(Category::Main, 99), now);
    let mut reported = 0;
    registry.tick(now + COOLDOWN_NS, true, |stuck| {
        reported += usize::from(stuck.reported)
    });
    assert_eq!(reported, 1);

    let mut watchdog = Watchdog::new();
    watchdog.note(Signal::DockWhileActive);
    assert!(watchdog.drain(T0, Delivery::Off).is_empty());
    assert!(!watchdog.frustration.has_pending());
}

#[test]
fn a_consent_change_frees_the_gate_slots_its_earlier_waiters_held() {
    let mut gates = Gates::new();
    for _ in 0..gates::TRACKED {
        gates.enter(Gate::SwitchHold, T0);
    }
    gates.consent_changed();
    let fresh: Vec<_> = (0..gates::TRACKED)
        .map(|_| gates.enter(Gate::SwitchHold, T0 + 1_000 * MS))
        .collect();
    assert_eq!(gates.depth(Gate::SwitchHold), gates::TRACKED as u32);
    let mut sent = Vec::new();
    gates.tick(T0 + 3_000 * MS, true, |fields| sent.push(fields));
    assert_eq!(sent[0]["oldest_ms"], 2_000);
    for entry in fresh {
        gates.leave(Gate::SwitchHold, entry);
    }
    assert_eq!(gates.depth(Gate::SwitchHold), 0);
}

#[test]
fn a_launch_window_that_drew_before_it_was_registered_is_not_reported() {
    let mut watchdog = sharing();
    watchdog.presented(9, T0);
    watchdog.window_opened(9, Category::Main, T0 + MS);
    assert!(watchdog.drain(T0 + 5_000 * MS, ON).is_empty());
    let row = watchdog.health.snapshot(9, T0 + 5_000 * MS).unwrap();
    assert_eq!(row["frame_count"], 1);
    assert_eq!(row["first_frame_drawn"], true);
    assert!(watchdog.health.snapshot(10, T0).is_none());
    watchdog.presented(10, T0);
    assert!(
        watchdog.health.all(T0).len() == 1,
        "a window seen only through its frames isn't listed until it is registered"
    );
}

#[test]
fn launch_marker_signals_never_borrow_a_new_window_expectation() {
    let marker = frustration::exit_marker(50_000, true, "epoch").unwrap();
    let mut watchdog = sharing();
    watchdog.window_opened(3, Category::Main, T0);
    watchdog.carry(read_exit_marker(&marker, 55_000), T0);
    let events = watchdog.drain(T0 + MS, ON);
    let noted = named(&events, FRUSTRATION_EVENT);
    assert_eq!(noted.len(), 2);
    assert!(noted.iter().all(|fields| fields["during"] == "none"));
}

#[test]
fn a_repeated_enter_on_a_silent_provider_is_still_reported() {
    let mut watchdog = sharing();
    let main = surface(Category::Main, 31);
    watchdog.expect(Kind::SubmitNavigate, main, T0);
    watchdog
        .registry
        .advance_where(Kind::SubmitNavigate, Stage::Provider, |s| s.window == 31);
    watchdog.expect(Kind::SubmitNavigate, main, T0 + 400 * MS);
    let events = watchdog.drain(T0 + 1_000 * MS, ON);
    let stuck = named(&events, STUCK_EVENT);
    assert_eq!(stuck.len(), 1);
    assert_eq!(stuck[0]["stage"], "provider");
    assert_eq!(named(&events, FRUSTRATION_EVENT).len(), 1);
}

#[test]
fn a_quit_right_after_sharing_turns_on_never_carries_a_miss_seen_before_it() {
    let mut watchdog = Watchdog::new();
    watchdog.window_opened(4, Category::Private, T0);
    assert!(watchdog.drain(T0 + 2_000 * MS, Delivery::Off).is_empty());
    assert!(watchdog.stuck_recently(T0 + 3_000 * MS));
    assert_eq!(
        watchdog.exit_marker(T0 + 3_000 * MS, 50_000, Some("epoch")),
        frustration::exit_marker(50_000, false, "epoch")
    );

    let mut sharing = sharing();
    sharing.window_opened(5, Category::Main, T0);
    sharing.drain(T0 + 2_000 * MS, ON);
    assert_eq!(
        sharing.exit_marker(T0 + 3_000 * MS, 50_000, Some("epoch")),
        frustration::exit_marker(50_000, true, "epoch")
    );
    assert_eq!(sharing.exit_marker(T0 + 3_000 * MS, 50_000, None), None);
}

#[test]
fn renderer_detail_reaches_debug_windows_but_never_the_app_stuck_event() {
    let mut watchdog = sharing();
    watchdog.window_opened(4, Category::Private, T0);
    assert!(watchdog.health.all(T0)[0]["renderer"].is_null());
    watchdog.health.update(4, |health| {
        health.presenting.renderer = Some(Renderer {
            presentation: "animated_display_link",
            handoff: Handoff {
                chrome_surfaces_bound: true,
                uses_chrome_surfaces: true,
                observing_commit: true,
            },
            deferred_presents_pending: 2,
            link_frames_deferred: 9,
            ..Renderer::default()
        });
    });
    let row = &watchdog.health.all(T0)[0];
    assert_eq!(row["category"], "private");
    let renderer = &row["renderer"];
    assert_eq!(renderer["presentation"], "animated_display_link");
    assert_eq!(renderer["chrome_surfaces_bound"], true);
    assert_eq!(renderer["uses_chrome_surfaces"], true);
    assert_eq!(renderer["observing_commit"], true);
    assert_eq!(renderer["deferred_presents_pending"], 2);
    assert_eq!(renderer["link_frames_deferred"], 9);
    assert_eq!(renderer["gesture_mode"], false);
    assert_eq!(renderer.as_object().map(Map::len), Some(16));
    assert!(
        renderer
            .as_object()
            .unwrap()
            .values()
            .all(|value| value.is_boolean() || value.is_u64() || value == "animated_display_link"),
        "renderer detail carries only flags, counts and the fixed presentation name"
    );
    let stuck = watchdog.health.snapshot(4, T0).unwrap();
    assert!(
        !stuck.contains_key("renderer"),
        "app_stuck keeps its existing fields"
    );
}

#[test]
fn a_stall_reports_its_flags_as_a_number_that_every_flag_fits_in() {
    let mut watchdog = sharing();
    watchdog.window_opened(5, Category::Main, T0);
    for (bits, names) in [
        (
            0b10_0000_0110,
            vec![
                "display_link_paused",
                "frame_demand_pending",
                "deferred_presents_pending",
            ],
        ),
        (StalledWith::ALL.0, STALL_FLAG_NAMES.to_vec()),
        (0, vec![]),
    ] {
        watchdog.health.update(5, |health| {
            health.presenting.stall_recoveries = 2;
            health.presenting.stalled_with = StalledWith::from_bits(bits);
        });
        let row = watchdog.health.snapshot(5, T0).unwrap();
        let mut sent = row.clone();
        sent.remove("category");
        only_allowed_fields(&sent);
        assert_eq!(row["stall_recoveries"], 2);
        assert_eq!(
            row["stalled_with"], bits,
            "the whole set survives as one number"
        );
        assert_eq!(
            StalledWith::from_bits(bits).names().collect::<Vec<_>>(),
            names
        );
        assert_eq!(watchdog.health.all(T0)[0]["stalled_with"], bits);
    }
    assert_eq!(StalledWith::ALL.0, 0b11_1111_1111);
    assert_eq!(
        StalledWith::from_bits(u16::MAX),
        StalledWith::ALL,
        "unknown bits are dropped"
    );
}
