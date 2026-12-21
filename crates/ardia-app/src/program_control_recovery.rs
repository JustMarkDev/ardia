use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_engine::{BrowserEngine, EngineError, EngineEvent, MockBrowserEngine, ServiceEvent};
use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::settings::SettingsPatch;
use serde_json::{Value, json};

use crate::coordinator::{AppCoordinator, CoordinatorConfig};

const DEADLINE: &str = "The control server didn't start.";
const WINDOWS_STUB: &str = "the ardia command is not on Windows yet";

struct Launch {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    generation: Arc<AtomicU64>,
    data: PathBuf,
    _telemetry: Option<crate::telemetry::test_client::Started>,
}

impl Drop for Launch {
    fn drop(&mut self) {
        self.app.begin_shutdown();
    }
}

fn launch(data: &Path, telemetry: bool) -> Launch {
    let telemetry = telemetry.then(|| crate::telemetry::test_client::start_isolated(true));
    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
        "ctlrec",
    )));
    let engine = Arc::new(MockBrowserEngine::started());
    let generation = Arc::new(AtomicU64::new(1));
    let counter = generation.clone();
    engine.set_service_handler("ac_cli_control", move |_, args| {
        let generation = if args.get("on").and_then(Value::as_bool) == Some(true) {
            counter.fetch_add(1, Ordering::SeqCst) + 1
        } else {
            counter.load(Ordering::SeqCst)
        };
        Ok(match args.get("on").and_then(Value::as_bool) {
            Some(true) => {
                json!({ "state": "starting", "connections": 0, "generation": generation })
            }
            _ => json!({ "state": "off", "connections": 0, "generation": generation }),
        })
    });
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        store,
        shared,
        CoordinatorConfig {
            data_dir: Some(data.to_path_buf()),
            scratch: true,
            ..CoordinatorConfig::default()
        },
    );
    app.set_waker(|| {});
    app.start();
    let run = Launch {
        app,
        engine,
        generation,
        data: data.to_path_buf(),
        _telemetry: telemetry,
    };
    run.pump();
    run.app.start_plugins(&run.data, true, None);
    run.pump();
    run
}

impl Launch {
    fn pump(&self) {
        for _ in 0..24 {
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn control_on(&self) -> bool {
        self.app.store().snapshot().settings.cli_control
    }

    fn inferred(&self) -> bool {
        self.app
            .store()
            .snapshot()
            .settings_meta
            .inferred
            .iter()
            .any(|k| k == "cliControl")
    }

    fn engine_says(&self, state: &str, reason: Option<&str>) {
        let generation = self.generation.load(Ordering::SeqCst);
        let mut payload = json!({ "state": state, "connections": 0, "generation": generation });
        if let Some(reason) = reason {
            payload["reason"] = json!(reason);
        }
        self.engine.emit(EngineEvent::Service(ServiceEvent {
            topic: "cliControl".to_owned(),
            profile: None,
            off_the_record: false,
            payload,
        }));
        self.pump();
    }

    fn self_stopped(&self) {
        person(&self.app, true);
        self.pump();
        self.engine_says("on", None);
        self.misses_every_start();
        assert!(stopped_itself(&self.app));
    }

    fn misses_every_start(&self) {
        for _ in 0..=super::stops::SLOW_START_RETRIES {
            self.engine_says("off", Some(DEADLINE));
        }
    }

    fn starts_asked(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn counts(&self) -> serde_json::Map<String, Value> {
        ardia_telemetry::counts::take(crate::counted::current_period().as_ref())
    }
}

fn count(counts: &serde_json::Map<String, Value>, field: &str) -> u64 {
    counts.get(field).and_then(Value::as_u64).unwrap_or(0)
}

fn stopped_itself(app: &AppCoordinator) -> bool {
    let state = app.store().snapshot();
    !state.settings.cli_control
        && state
            .settings_meta
            .inferred
            .iter()
            .any(|key| key == super::CONTROL_KEY)
}

fn turned_off_by_person(app: &AppCoordinator) -> bool {
    let state = app.store().snapshot();
    !state.settings.cli_control && state.settings_meta.chosen_here(super::CONTROL_KEY)
}

fn person(app: &AppCoordinator, on: bool) {
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", on),
        from_sync: false,
    })
    .expect("settings");
}

#[test]
fn the_engine_stopping_control_itself_is_not_the_persons_off_and_is_counted_by_cause() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), true);
    person(&run.app, true);
    run.pump();
    run.engine_says("on", None);
    run.counts();
    run.misses_every_start();
    run.engine_says("off", Some(DEADLINE));
    assert!(!run.control_on(), "the setting follows the engine");
    assert!(run.inferred(), "the Off is the app's own");
    assert!(!turned_off_by_person(&run.app));
    let counts = run.counts();
    let stops: Vec<(&String, &Value)> = counts
        .iter()
        .filter(|(k, v)| k.starts_with("cli_control_self_stop_") && v.as_u64() != Some(0))
        .collect();
    assert_eq!(
        stops,
        vec![(&"cli_control_self_stop_deadline".to_owned(), &json!(1))]
    );
    person(&run.app, true);
    run.pump();
    run.app.stop_program_control_now();
    run.pump();
    assert!(
        turned_off_by_person(&run.app),
        "the pill's Stop is the person's Off"
    );
    assert!(!run.inferred());
    assert_eq!(
        count(&run.counts(), "cli_control_self_stop_listen"),
        0,
        "Stop from the pill is never a self-stop"
    );
}

#[test]
fn a_slow_start_asks_the_engine_again_instead_of_turning_control_off() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), true);
    person(&run.app, true);
    run.pump();
    run.counts();
    for round in 0..3 {
        for retry in 0..super::stops::SLOW_START_RETRIES {
            let asked = run.starts_asked();
            run.engine_says("off", Some(DEADLINE));
            assert!(
                run.control_on(),
                "round {round}, retry {retry}: a slow start turned control off"
            );
            assert!(!run.inferred(), "round {round}, retry {retry}");
            assert_eq!(
                run.starts_asked(),
                asked + 1,
                "round {round}, retry {retry}: the engine is asked to start again"
            );
        }
        run.engine_says("on", None);
        assert!(run.control_on(), "round {round}");
    }
    let counts = run.counts();
    assert_eq!(
        count(&counts, "cli_control_slow_start_retries"),
        3 * u64::from(super::stops::SLOW_START_RETRIES)
    );
    assert_eq!(count(&counts, "cli_control_self_stop_deadline"), 0);
    assert_eq!(count(&counts, "cli_control_failures"), 0);
}

#[test]
fn a_server_that_never_starts_still_stops_control_after_its_retries() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), true);
    person(&run.app, true);
    run.pump();
    run.counts();
    let asked = run.starts_asked();
    run.misses_every_start();
    assert!(stopped_itself(&run.app));
    assert_eq!(
        run.starts_asked(),
        asked + u64::from(super::stops::SLOW_START_RETRIES)
    );
    let counts = run.counts();
    assert_eq!(count(&counts, "cli_control_self_stop_deadline"), 1);
    person(&run.app, true);
    run.pump();
    let asked = run.starts_asked();
    run.engine_says("off", Some(DEADLINE));
    assert!(
        run.control_on(),
        "the person's next On gets its own retries"
    );
    assert_eq!(run.starts_asked(), asked + 1);
}

#[test]
fn turning_control_off_and_on_again_starts_a_fresh_retry_budget() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), false);
    person(&run.app, true);
    run.pump();
    for _ in 0..super::stops::SLOW_START_RETRIES {
        run.engine_says("off", Some(DEADLINE));
    }
    assert!(run.control_on(), "every retry so far kept control on");
    person(&run.app, false);
    run.pump();
    person(&run.app, true);
    run.pump();
    let asked = run.starts_asked();
    run.engine_says("off", Some(DEADLINE));
    assert!(
        run.control_on(),
        "the person's new On gets its own retries before the engine ever reported on"
    );
    assert!(!run.inferred());
    assert_eq!(run.starts_asked(), asked + 1);
}

#[test]
fn a_change_committed_before_the_retry_is_queued_wins_over_it() {
    for (later, sent_after) in [
        (vec![false], vec![false]),
        (vec![false, true], vec![false, true]),
    ] {
        let mut book = super::ProgramControlBook::default();
        book.want(true, None);
        let first = book.next_send().expect("the first On");
        book.settle(
            first.request,
            &json!({ "state": "starting", "generation": 1 }),
        );
        let applied =
            book.server_changed(&json!({ "state": "off", "generation": 1, "reason": DEADLINE }));
        let stop = applied.stop.expect("a missed start deadline");
        for on in &later {
            assert!(book.want(*on, None), "{later:?} lands first");
        }
        assert!(
            !book.retries_slow_start(&stop, None),
            "{later:?}: a deadline from an earlier request never queues an On"
        );
        let sent: Vec<bool> = std::iter::from_fn(|| book.next_send())
            .map(|send| send.on)
            .collect();
        assert_eq!(
            sent, sent_after,
            "{later:?}: the engine hears only the person"
        );
    }
}

#[test]
fn only_a_missed_start_deadline_is_retried() {
    for reason in [
        "Couldn't listen on 127.0.0.1.",
        "The control server stopped.",
        "Remote debugging is turned off by your administrator.",
        "Couldn't write ArdiaControl.json.",
    ] {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("data");
        let run = launch(dir.path(), false);
        person(&run.app, true);
        run.pump();
        let asked = run.starts_asked();
        run.engine_says("off", Some(reason));
        assert!(stopped_itself(&run.app), "{reason:?} is a real failure");
        assert_eq!(run.starts_asked(), asked, "{reason:?} was retried");
    }
}

#[test]
fn an_engine_without_a_control_server_leaves_control_on() {
    for message in [WINDOWS_STUB, ardia_engine::engine_api::UNSUPPORTED_REPLY] {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("data");
        let run = launch(dir.path(), false);
        person(&run.app, false);
        run.pump();
        let asked = Arc::new(AtomicU64::new(0));
        let counted = asked.clone();
        run.engine
            .set_service_handler("ac_cli_control", move |_, _| {
                counted.fetch_add(1, Ordering::SeqCst);
                Err(EngineError::Service {
                    service: "ac_cli_control".to_owned(),
                    message: message.to_owned(),
                })
            });
        person(&run.app, true);
        run.pump();
        assert!(
            asked.load(Ordering::SeqCst) > 0,
            "{message:?} was never asked for"
        );
        assert!(run.control_on(), "{message:?} turned control off");
        assert!(
            !stopped_itself(&run.app),
            "{message:?} read as a failed control server"
        );
    }
}

#[test]
fn an_app_write_keeps_the_persons_choice_apart() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), false);
    let app = &run.app;
    app.set_control_by_app(true);
    app.set_control_by_app(false);
    assert!(stopped_itself(app));
    assert!(!turned_off_by_person(app));
    app.set_control_by_user(false);
    assert!(!stopped_itself(app));
    assert!(turned_off_by_person(app));
    app.set_control_by_user(true);
    app.set_control_by_app(false);
    assert!(
        !turned_off_by_person(app),
        "an Off the app writes after the person's On is still the app's"
    );
}

const WRITERS: &[(&str, &str)] = &[
    ("ardia-state/src/settings.rs", "the setting's own spec"),
    (
        "ardia-app/src/program_control.rs",
        "set_control_by_user and set_control_by_app",
    ),
    (
        "ardia-ui/src/settings/rows.rs",
        "the Settings switch, the person's own choice",
    ),
    (
        "ardia-app/src/config_settings/excluded.rs",
        "names cliControl only to refuse it from config.json",
    ),
];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "tests" | "race_lab" | "target") {
                sources(&path, out);
            }
        } else if name.ends_with(".rs")
            && !name.ends_with("tests.rs")
            && name != "regressions.rs"
            && name != "program_control_recovery.rs"
        {
            out.push(path);
        }
    }
}

#[test]
fn cli_control_is_written_only_through_a_setter_that_says_whose_choice_it_is() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates");
    let mut files = Vec::new();
    for krate in ["ardia-app", "ardia-ui", "ardia-state"] {
        sources(&crates.join(krate).join("src"), &mut files);
    }
    let mut strays: Vec<String> = files
        .iter()
        .filter_map(|path| {
            let text = std::fs::read_to_string(path).ok()?;
            let shipped = text.split("#[cfg(test)]").next().unwrap_or_default();
            let relative = path
                .strip_prefix(crates)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            (shipped.contains("\"cliControl\"")
                && !WRITERS.iter().any(|(file, _)| *file == relative))
            .then_some(relative)
        })
        .collect();
    strays.sort();
    assert!(
        strays.is_empty(),
        "write cliControl with set_control_by_user (Settings, the pill's Stop) or set_control_by_app (anything the app decides by itself): {strays:?}"
    );
}

#[test]
fn a_reason_is_classified_exactly_as_the_engine_sent_it() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), true);
    for reason in [" Couldn't listen on 127.0.0.1.", " "] {
        person(&run.app, true);
        run.pump();
        run.engine_says("on", None);
        run.counts();
        run.engine_says("off", Some(reason));
        assert!(
            !run.control_on(),
            "{reason:?} is a reason, so the engine stopped itself"
        );
        let counts = run.counts();
        assert_eq!(
            [
                count(&counts, "cli_control_self_stop_listen"),
                count(&counts, "cli_control_self_stop_other"),
            ],
            [0, 1],
            "{reason:?}"
        );
    }
}

#[test]
fn a_request_takes_the_consent_of_its_write_even_when_another_thread_delivers_it() {
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("data");
    let run = launch(dir.path(), true);
    run.self_stopped();
    let before = ardia_telemetry::consent_now();
    let client = run._telemetry.as_ref().expect("telemetry").client.clone();
    ardia_telemetry::reset_anonymous_id(&client);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while ardia_telemetry::consent_now() == before {
        assert!(
            std::time::Instant::now() < deadline,
            "the new consent period"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let now = ardia_telemetry::consent_now();
    run.engine.set_service_handler("ac_cli_control", |_, args| {
        Ok(if args.get("on").and_then(Value::as_bool) == Some(true) {
            json!({ "state": "off", "connections": 0, "generation": 50, "reason": "Couldn't listen on 127.0.0.1." })
        } else {
            json!({ "state": "off", "connections": 0, "generation": 50 })
        })
    });
    let (holding_tx, holding) = std::sync::mpsc::channel();
    let (go, go_rx) = std::sync::mpsc::channel::<()>();
    let go_rx = parking_lot::Mutex::new(Some(go_rx));
    let worker_thread = parking_lot::Mutex::new(None::<std::thread::ThreadId>);
    let worker_thread = Arc::new(worker_thread);
    let held_by = worker_thread.clone();
    let holding_tx = parking_lot::Mutex::new(Some(holding_tx));
    let _blocker = run.app.store().subscribe(
        ardia_state::Interest::Topics(ardia_state::Topics::ALL),
        move |_| {
            if *held_by.lock() != Some(std::thread::current().id()) {
                return;
            }
            let Some(go) = go_rx.lock().take() else {
                return;
            };
            if let Some(holding) = holding_tx.lock().take() {
                let _ = holding.send(());
            }
            let _ = go.recv();
        },
    );
    let store = run.app.store().clone();
    let stale = before;
    let worker = std::thread::spawn(move || {
        *worker_thread.lock() = Some(std::thread::current().id());
        ardia_telemetry::counts::counting_under(stale, || {
            store
                .dispatch(Action::UpdateSettings {
                    patch: SettingsPatch::new().set("appearance", "dark"),
                    from_sync: false,
                })
                .expect("the worker's write");
        });
    });
    holding
        .recv()
        .expect("the worker holds the store's delivery");
    ardia_telemetry::counts::counting_under(now.clone(), || {
        run.app.set_control_by_app(true);
    });
    go.send(()).expect("let the worker go");
    worker.join().expect("the worker");
    run.counts();
    run.pump();
    let counts = ardia_telemetry::counts::take(now.as_ref());
    assert_eq!(
        count(&counts, "cli_control_self_stop_listen"),
        1,
        "the failed start is counted in the period it was asked in"
    );
}

#[derive(Clone, Copy, Debug)]
enum Heard {
    On,
    Starting,
    Deadline,
    Listen,
}

#[test]
fn every_status_sequence_retries_a_slow_start_at_most_its_budget_and_nothing_else() {
    const STEPS: u32 = 8;
    let alphabet = [Heard::On, Heard::Starting, Heard::Deadline, Heard::Listen];
    let mut walked = 0u64;
    for code in 0..alphabet.len().pow(STEPS) {
        let mut book = super::ProgramControlBook::default();
        book.want(true, None);
        let first = book.next_send().expect("the first On");
        book.settle(
            first.request,
            &json!({ "state": "starting", "generation": 1 }),
        );
        let mut generation = 1u64;
        let mut misses_in_a_row = 0u8;
        let mut history = Vec::new();
        let mut rest = code;
        for _ in 0..STEPS {
            let heard = alphabet[rest % alphabet.len()];
            rest /= alphabet.len();
            history.push(heard);
            let payload = match heard {
                Heard::On => json!({ "state": "on", "generation": generation }),
                Heard::Starting => json!({ "state": "starting", "generation": generation }),
                Heard::Deadline => {
                    json!({ "state": "off", "generation": generation, "reason": "The control server didn't start." })
                }
                Heard::Listen => {
                    json!({ "state": "off", "generation": generation, "reason": "Couldn't listen on 127.0.0.1." })
                }
            };
            let applied = book.server_changed(&payload);
            if matches!(heard, Heard::On) {
                misses_in_a_row = 0;
            }
            let Some(stop) = applied.stop else {
                continue;
            };
            let retried = book.retries_slow_start(&stop, None);
            let expected = matches!(heard, Heard::Deadline)
                && misses_in_a_row < super::stops::SLOW_START_RETRIES;
            assert_eq!(retried, expected, "{history:?}");
            if retried {
                misses_in_a_row += 1;
                let again = book.next_send().expect("the retry is queued");
                assert!(again.on, "{history:?}");
                generation += 1;
                book.settle(
                    again.request,
                    &json!({ "state": "starting", "generation": generation }),
                );
            } else {
                misses_in_a_row = 0;
                assert!(book.next_send().is_none(), "{history:?}");
            }
            assert!(
                misses_in_a_row <= super::stops::SLOW_START_RETRIES,
                "{history:?}"
            );
        }
        walked += 1;
    }
    assert_eq!(walked, 4u64.pow(STEPS));
}
