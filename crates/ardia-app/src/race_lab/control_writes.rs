use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_engine::{EngineEvent, ServiceEvent};
use ardia_state::actions::Action;
use ardia_state::settings::SettingsPatch;
use serde_json::{Value, json};

use super::{
    Broken, Invariant, Lab, LabOptions, Scenario, Step, assert_holds, expect_only, explore,
};

const LISTEN: &str = "Couldn't listen on 127.0.0.1.";

fn person(lab: &Lab, on: bool) {
    let _ = lab.app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", on),
        from_sync: false,
    });
}

fn fail_first_start(lab: &Lab) -> Arc<AtomicU64> {
    let starts = Arc::new(AtomicU64::new(0));
    let counter = starts.clone();
    lab.engine.set_service_handler("ac_cli_control", move |_, args| {
        let generation = counter.load(Ordering::SeqCst) + 1;
        if args.get("on").and_then(Value::as_bool) != Some(true) {
            return Ok(json!({ "state": "off", "connections": 0, "generation": generation }));
        }
        let first = counter.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(if first {
            json!({ "state": "off", "connections": 0, "generation": generation, "reason": LISTEN })
        } else {
            json!({ "state": "starting", "connections": 0, "generation": generation })
        })
    });
    starts
}

pub(super) struct ToggleRun {
    toggled: Cell<bool>,
    first_reply: u64,
}

fn toggle_start() -> (Lab, ToggleRun) {
    let lab = Lab::new(LabOptions::default());
    fail_first_start(&lab);
    lab.engine.gate().hold_services(&["ac_cli_control"]);
    person(&lab, true);
    lab.settle();
    let held = lab.held_replies();
    assert_eq!(held.len(), 1, "the person's first start is held");
    let first_reply = held[0].id;
    (
        lab,
        ToggleRun {
            toggled: Cell::new(false),
            first_reply,
        },
    )
}

fn toggle_check(lab: &Lab, run: &ToggleRun, at_end: bool) -> Vec<Broken> {
    if !at_end || !run.toggled.get() {
        return Vec::new();
    }
    if lab.state().settings.cli_control {
        return Vec::new();
    }
    vec![Broken::new(
        Invariant::UserSettingKept,
        "a failure answering a start the person had already replaced turned their latest On off",
    )]
}

fn toggle_scenario() -> Scenario<ToggleRun> {
    Scenario {
        name: "program_control.rs the person toggles while a start is out",
        start: toggle_start,
        injections: vec![(
            "the person turns control off and on, and the first answer lands before the next pump",
            |lab, run| {
                run.toggled.set(true);
                person(lab, false);
                person(lab, true);
                lab.engine.gate().release(run.first_reply);
                lab.app.poll_parked();
            },
        )],
        max_injections: 1,
        cancels: false,
        check: toggle_check,
    }
}

#[test]
fn class6_a_stale_start_failure_never_overrides_the_persons_latest_on() {
    let report = explore(&toggle_scenario());
    expect_only(&report, &[]);
}

#[test]
fn class6_the_toggle_with_the_first_answer_landing_early() {
    assert_holds(
        &toggle_scenario(),
        &[Step::Inject(
            "the person turns control off and on, and the first answer lands before the next pump",
        )],
        Invariant::UserSettingKept,
    );
}

fn emit(lab: &Lab, state: &str, generation: u64, reason: Option<&str>) {
    let mut payload = json!({ "state": state, "connections": 0, "generation": generation });
    if let Some(reason) = reason {
        payload["reason"] = json!(reason);
    }
    lab.engine.emit(EngineEvent::Service(ServiceEvent {
        topic: "cliControl".to_owned(),
        profile: None,
        off_the_record: false,
        payload,
    }));
}

const DELIVERS: &str = "a worker delivers the store's held updates";

fn hold_delivery(lab: &Lab) {
    let (holding_tx, holding) = std::sync::mpsc::channel::<()>();
    let (go, go_rx) = std::sync::mpsc::channel::<()>();
    let worker_id = Arc::new(parking_lot::Mutex::new(None::<std::thread::ThreadId>));
    let held_by = worker_id.clone();
    let parked = parking_lot::Mutex::new(Some((holding_tx, go_rx)));
    let blocker = lab.app.store().subscribe(
        ardia_state::Interest::Topics(ardia_state::Topics::ALL),
        move |_| {
            if *held_by.lock() != Some(std::thread::current().id()) {
                return;
            }
            let Some((holding, go)) = parked.lock().take() else {
                return;
            };
            let _ = holding.send(());
            let _ = go.recv();
        },
    );
    let store = lab.app.store().clone();
    let dark = lab.state().settings.get("appearance") != Some(json!("dark"));
    let worker = lab.thread(move || {
        *worker_id.lock() = Some(std::thread::current().id());
        let _ = store.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", if dark { "dark" } else { "light" }),
            from_sync: false,
        });
    });
    holding
        .recv()
        .expect("the worker holds the store's delivery");
    lab.add_worker(DELIVERS, move |_| {
        let _ = go.send(());
        let _ = worker.join();
        drop(blocker);
    });
}

fn held_toggle_start() -> (Lab, ToggleRun) {
    let (lab, run) = toggle_start();
    hold_delivery(&lab);
    (lab, run)
}

fn held_toggle_scenario() -> Scenario<ToggleRun> {
    Scenario {
        name: "program_control.rs the person toggles while the store's delivery is held",
        start: held_toggle_start,
        injections: vec![("the person turns control off and on", |lab, run| {
            run.toggled.set(true);
            person(lab, false);
            person(lab, true);
        })],
        max_injections: 1,
        cancels: false,
        check: toggle_check,
    }
}

#[test]
fn class6_a_write_counts_from_its_commit_not_its_delivery() {
    let report = explore(&held_toggle_scenario());
    expect_only(&report, &[]);
}

#[test]
fn class6_a_stale_failure_released_before_the_held_delivery() {
    assert_holds(
        &held_toggle_scenario(),
        &[
            Step::Inject("the person turns control off and on"),
            super::release("#1 ac_cli_control"),
            super::release(DELIVERS),
        ],
        Invariant::UserSettingKept,
    );
}

#[test]
fn class6_a_settings_write_takes_the_consent_of_its_commit() {
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    lab.engine.set_service_handler("ac_cli_control", |_, args| {
        Ok(if args.get("on").and_then(Value::as_bool) == Some(true) {
            json!({ "state": "off", "connections": 0, "generation": 5, "reason": LISTEN })
        } else {
            json!({ "state": "off", "connections": 0, "generation": 5 })
        })
    });
    lab.settle();
    hold_delivery(&lab);
    lab.sharing(false);
    person(&lab, true);
    lab.sharing(true);
    lab.drain();
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(
        counts
            .get("cli_control_self_stop_listen")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        0,
        "the On was written while sharing was off, so its failure isn't counted"
    );
}

#[test]
fn class6_a_failure_during_a_cancelled_quit_still_stops_control() {
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    fail_first_start(&lab);
    lab.engine.gate().hold_services(&["ac_cli_control"]);
    person(&lab, true);
    lab.settle();
    let start = lab.held_replies();
    assert_eq!(start.len(), 1);
    let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    lab.engine.emit(EngineEvent::WillShutDown);
    lab.settle();
    assert!(lab.app.is_shutting_down());
    lab.engine.gate().release(start[0].id);
    lab.settle();
    assert!(
        lab.state().settings.cli_control,
        "nothing is written while the quit may still go ahead"
    );
    lab.engine.emit(EngineEvent::QuitCancelled);
    lab.settle();
    lab.drain();
    assert!(!lab.app.is_shutting_down());
    assert!(
        !lab.state().settings.cli_control,
        "once the quit is cancelled the failure turns control off"
    );
    assert!(
        lab.state()
            .settings_meta
            .inferred
            .iter()
            .any(|key| key == "cliControl")
    );
    let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    assert_eq!(
        counts
            .get("cli_control_self_stop_listen")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        1
    );
}

const QUIT_BEGINS: &str = "quit begins";
const QUIT_CANCELLED: &str = "the quit is cancelled";
const CANCEL_THEN_QUIT: &str = "the quit is cancelled and another begins before the next pump";
const WORKER_TOGGLES: &str = "a worker commits Off then On between the next settle and its write";
const BROADCAST: &str = "the engine broadcasts the failure again";

fn worker_toggles(store: Arc<ardia_state::BrowserStore>) {
    std::thread::spawn(move || {
        for on in [false, true] {
            let _ = store.dispatch(Action::UpdateSettings {
                patch: SettingsPatch::new().set("cliControl", on),
                from_sync: false,
            });
        }
    })
    .join()
    .expect("the worker's commits");
}

pub(super) struct SettleRun {
    first_reply: u64,
    toggled: std::rc::Rc<Cell<bool>>,
    quit_open: Cell<bool>,
    landed_during_quit: Cell<Option<bool>>,
    deferred_applied: Cell<bool>,
}

fn observe(lab: &Lab, run: &SettleRun) {
    if run.landed_during_quit.get().is_none() && reply_seen(lab, run.first_reply) {
        run.landed_during_quit.set(Some(run.quit_open.get()));
    }
}

fn quit_begins(lab: &Lab, run: &mut SettleRun) {
    observe(lab, run);
    run.quit_open.set(true);
    lab.engine.emit(EngineEvent::WillShutDown);
}

fn quit_cancelled(lab: &Lab, run: &mut SettleRun) {
    observe(lab, run);
    if run.quit_open.replace(false) && run.landed_during_quit.get() == Some(true) {
        run.deferred_applied.set(true);
    }
    lab.engine.emit(EngineEvent::QuitCancelled);
}

fn reply_seen(lab: &Lab, reply: u64) -> bool {
    !lab.held_replies().iter().any(|held| held.id == reply)
}

fn settle_start() -> (Lab, SettleRun) {
    crate::race_lab::forget_control_settles();
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    fail_first_start(&lab);
    lab.engine.gate().hold_services(&["ac_cli_control"]);
    person(&lab, true);
    lab.settle();
    let held = lab.held_replies();
    assert_eq!(held.len(), 1, "the person's start is held");
    let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    let run = SettleRun {
        first_reply: held[0].id,
        toggled: std::rc::Rc::new(Cell::new(false)),
        quit_open: Cell::new(false),
        landed_during_quit: Cell::new(None),
        deferred_applied: Cell::new(false),
    };
    (lab, run)
}

fn self_stops() -> u64 {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
        .get("cli_control_self_stop_listen")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

fn settle_check(lab: &Lab, run: &SettleRun, at_end: bool) -> Vec<Broken> {
    if !at_end {
        return Vec::new();
    }
    crate::race_lab::forget_control_settles();
    observe(lab, run);
    let applied = match run.landed_during_quit.get() {
        Some(false) => true,
        Some(true) => run.deferred_applied.get(),
        None => false,
    };
    let stays_on = run.toggled.get() || !applied;
    let on = lab.state().settings.cli_control;
    let stops = self_stops();
    let mut broken = Vec::new();
    if on != stays_on {
        broken.push(Broken::new(
            Invariant::UserSettingKept,
            format!(
                "control ended {} but the person's latest write and the quit say {}",
                if on { "on" } else { "off" },
                if stays_on { "on" } else { "off" }
            ),
        ));
    }
    if stops != u64::from(!stays_on) {
        broken.push(Broken::new(
            Invariant::CountStaysInItsConsentEpoch,
            format!("the self-stop was counted {stops} times"),
        ));
    }
    broken
}

fn settle_scenario() -> Scenario<SettleRun> {
    Scenario {
        name: "program_control.rs a failure, a worker's commits, quits and broadcasts",
        start: settle_start,
        injections: vec![
            (QUIT_BEGINS, quit_begins),
            (QUIT_CANCELLED, quit_cancelled),
            (CANCEL_THEN_QUIT, |lab, run| {
                observe(lab, run);
                run.quit_open.set(true);
                lab.engine.emit(EngineEvent::QuitCancelled);
                lab.engine.emit(EngineEvent::WillShutDown);
            }),
            (WORKER_TOGGLES, |lab, run| {
                let (toggled, store) = (run.toggled.clone(), lab.app.store().clone());
                crate::race_lab::after_control_settles(move || {
                    toggled.set(true);
                    worker_toggles(store);
                });
            }),
            (BROADCAST, |lab, _| emit(lab, "off", 1, Some(LISTEN))),
        ],
        max_injections: 5,
        cancels: false,
        check: settle_check,
    }
}

#[test]
fn class6_a_reply_only_writes_while_its_request_is_still_the_latest() {
    let report = explore(&settle_scenario());
    assert!(
        report.runs > 200,
        "the lab explored only {} orderings",
        report.runs
    );
    expect_only(&report, &[]);
}

#[test]
fn class6_a_worker_commit_between_settle_and_write_keeps_the_persons_on() {
    assert_holds(
        &settle_scenario(),
        &[
            Step::Inject(WORKER_TOGGLES),
            super::release("#1 ac_cli_control"),
        ],
        Invariant::UserSettingKept,
    );
}

#[test]
fn class6_a_deferred_failure_keeps_its_own_request_through_a_worker_commit() {
    assert_holds(
        &settle_scenario(),
        &[
            Step::Inject(QUIT_BEGINS),
            Step::Inject(WORKER_TOGGLES),
            super::release("#1 ac_cli_control"),
            Step::Inject(QUIT_CANCELLED),
        ],
        Invariant::UserSettingKept,
    );
}

#[test]
fn class6_an_older_cancellation_never_ends_a_newer_quit() {
    assert_holds(
        &settle_scenario(),
        &[
            Step::Inject(QUIT_BEGINS),
            super::release("#1 ac_cli_control"),
            Step::Inject(CANCEL_THEN_QUIT),
        ],
        Invariant::UserSettingKept,
    );
    let (lab, run) = settle_start();
    lab.engine.emit(EngineEvent::WillShutDown);
    lab.settle();
    lab.engine.gate().release(run.first_reply);
    lab.settle();
    lab.engine.emit(EngineEvent::QuitCancelled);
    lab.engine.emit(EngineEvent::WillShutDown);
    lab.settle();
    assert!(
        lab.app.is_shutting_down(),
        "the newer quit is still under way"
    );
    assert!(lab.state().settings.cli_control);
}

#[test]
fn class6_a_repeated_broadcast_keeps_the_deferred_failures_consent() {
    let (lab, run) = settle_start();
    lab.engine.emit(EngineEvent::WillShutDown);
    lab.settle();
    lab.engine.gate().release(run.first_reply);
    lab.settle();
    lab.reset_anonymous_id();
    let later = ardia_telemetry::consent_now();
    emit(&lab, "off", 1, Some(LISTEN));
    lab.settle();
    lab.engine.emit(EngineEvent::QuitCancelled);
    lab.settle();
    lab.drain();
    assert!(!lab.state().settings.cli_control);
    let counts = ardia_telemetry::counts::take(later.as_ref());
    assert_eq!(
        counts
            .get("cli_control_self_stop_listen")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        0,
        "the failure belongs to the period its reply arrived in"
    );
}
