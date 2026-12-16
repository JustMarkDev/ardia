use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, MockBrowserEngine};
#[cfg(unix)]
use ardia_state::actions::Action;
#[cfg(unix)]
use ardia_state::settings::SettingsPatch;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::ipc::ControlError;

fn coordinator(setup: impl FnOnce(&MockBrowserEngine)) -> Arc<AppCoordinator> {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("clicounts"),
    ));
    let engine = Arc::new(MockBrowserEngine::started());
    setup(&engine);
    let shared: Arc<dyn BrowserEngine> = engine;
    let app = AppCoordinator::new(store, shared, CoordinatorConfig::default());
    app.set_waker(|| {});
    app.start();
    pump(&app);
    app
}

fn pump(app: &AppCoordinator) {
    for _ in 0..24 {
        if app.pump().rounds == 0 && app.poll_parked() == 0 {
            break;
        }
    }
}

fn count(counts: &Map<String, Value>, field: &str) -> u64 {
    counts.get(field).and_then(Value::as_u64).unwrap_or(0)
}

fn taken() -> Map<String, Value> {
    ardia_telemetry::counts::take(crate::counted::current_period().as_ref())
}

fn read(app: &AppCoordinator) -> Map<String, Value> {
    super::read_now();
    pump(app);
    taken()
}

fn engine_status(clicks: u64, dom: u64, hit_tests: u64, missed: u64) -> Value {
    json!({
        "state": "off",
        "connections": 0,
        "generation": 1,
        "windowlessPages": { "given": 1, "missed": missed },
        "tokenCommands": { "dom": dom, "other": dom / 2 },
        "pageSignals": {
            "hitTests": hit_tests,
            "occluded": hit_tests / 2,
            "networkReads": clicks,
            "pageDeltaReads": clicks
        },
        "networkRing": {
            "captured": clicks * 2,
            "evicted": 0,
            "reads": clicks,
            "rings": 1,
            "slow": clicks / 2,
            "failed": clicks
        },
        "engineCli": {
            "clicks": clicks,
            "settleMs": clicks * 40,
            "liveSessions": 3,
            "pageDeltas": clicks,
            "pageDeltasUnchanged": clicks / 2,
            "screenshotsSom": clicks,
            "screenshotsUnchanged": clicks / 2,
            "acts": clicks,
            "actsNotDelivered": 1
        },
    })
}

#[test]
fn engine_cli_totals_count_their_growth_between_reads_and_restart_from_the_next_periods_baseline() {
    let started = crate::telemetry::test_client::start(true);
    let _scope = crate::control_scope::ControlScope::isolated();
    let status = Arc::new(Mutex::new(engine_status(2, 3, 1, 0)));
    let answer = status.clone();
    let app = coordinator(move |engine| {
        engine.set_service_handler(super::STATUS_CALL, move |_, _| Ok(answer.lock().clone()));
    });
    super::watch(&app);
    read(&app);

    *status.lock() = engine_status(7, 10, 5, 3);
    let grown = read(&app);
    assert_eq!(count(&grown, "cli_engine_clicks"), 5);
    assert_eq!(count(&grown, "cli_engine_settle_ms"), 200);
    assert_eq!(count(&grown, "cli_cdp_commands_dom"), 7);
    assert_eq!(count(&grown, "cli_cdp_commands_other"), 4);
    assert_eq!(count(&grown, "cli_page_signal_hit_tests"), 4);
    assert_eq!(count(&grown, "cli_page_signal_occluded"), 2);
    assert_eq!(count(&grown, "cli_page_signal_network_reads"), 5);
    assert_eq!(count(&grown, "cli_page_signal_page_delta_reads"), 5);
    assert_eq!(count(&grown, "cli_network_ring_captured"), 10);
    assert_eq!(count(&grown, "cli_network_ring_reads"), 5);
    assert_eq!(count(&grown, "cli_network_ring_failed"), 5);
    assert_eq!(count(&grown, "cli_engine_page_deltas"), 5);
    assert_eq!(count(&grown, "cli_engine_screenshots_som"), 5);
    assert_eq!(count(&grown, "cli_engine_acts"), 5);
    assert_eq!(count(&grown, "windowless_pages_missing_geometry"), 3);
    assert_eq!(count(&grown, "windowless_pages_given_geometry"), 0);
    assert!(!grown.contains_key("cli_engine_live_sessions"));

    let again = read(&app);
    assert_eq!(count(&again, "cli_engine_clicks"), 0);
    assert_eq!(count(&again, "cli_cdp_commands_dom"), 0);

    let before = ardia_telemetry::consent_now();
    ardia_telemetry::reset_anonymous_id(&started.client);
    let deadline = Instant::now() + Duration::from_secs(3);
    while ardia_telemetry::consent_now() == before || !super::SEEN.lock().stale.iter().all(|s| *s) {
        assert!(Instant::now() < deadline, "the new consent period");
        std::thread::sleep(Duration::from_millis(1));
    }
    taken();
    *status.lock() = engine_status(9, 12, 6, 4);
    let new_period = read(&app);
    assert_eq!(count(&new_period, "cli_engine_clicks"), 0);
    assert_eq!(count(&new_period, "cli_cdp_commands_dom"), 0);
    assert_eq!(count(&new_period, "windowless_pages_missing_geometry"), 0);

    *status.lock() = engine_status(12, 12, 6, 4);
    let after = read(&app);
    assert_eq!(count(&after, "cli_engine_clicks"), 3);
    assert_eq!(count(&after, "cli_engine_settle_ms"), 120);
    app.begin_shutdown();
}

#[cfg(unix)]
fn write_token_file(path: &std::path::Path, generation: u64) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(
        path,
        json!({ "port": 9333, "generation": generation, "pid": std::process::id(), "token": "t".repeat(40) })
            .to_string(),
    )
    .expect("token file");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("mode");
}

#[cfg(unix)]
fn ask_for_the_endpoint(app: &Arc<AppCoordinator>) -> Value {
    let weak = Arc::downgrade(app);
    let asking = std::thread::spawn(move || {
        crate::ipc::socket::answer_line_from(
            0,
            br#"{"id":1,"method":"control.devtoolsEndpoint"}"#,
            &weak,
        )
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while !asking.is_finished() && Instant::now() < deadline {
        pump(app);
        std::thread::sleep(Duration::from_millis(2));
    }
    asking.join().expect("the request")
}

#[cfg(unix)]
#[test]
fn each_devtools_endpoint_answer_counts_its_old_outcome_once() {
    let _started = crate::telemetry::test_client::start_shared(true);
    let _scope = crate::control_scope::ControlScope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    let file = dir.path().join("ArdiaControl.json");
    write_token_file(&file, 2);
    let shown = file.to_string_lossy().into_owned();
    let app = coordinator(move |engine| {
        engine.set_service_handler(super::STATUS_CALL, move |_, args| {
            Ok(if args.get("on").and_then(Value::as_bool) == Some(false) {
                json!({ "state": "off", "connections": 0, "generation": 2 })
            } else {
                json!({ "state": "on", "port": 9333, "generation": 2, "file": shown, "connections": 0 })
            })
        });
    });
    app.stop_program_control_now();
    pump(&app);
    taken();

    let refused = ask_for_the_endpoint(&app);
    assert_eq!(
        refused["error"]["message"],
        crate::control_protocol::CONTROL_OFF
    );
    let off = taken();
    assert_eq!(count(&off, "cli_socket_devtools_endpoint_control_off"), 1);
    assert_eq!(count(&off, "cli_socket_devtools_endpoint_given"), 0);

    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    })
    .expect("control on");
    pump(&app);
    taken();
    let given = ask_for_the_endpoint(&app);
    assert_eq!(given["result"]["port"], 9333);
    let on = taken();
    assert_eq!(count(&on, "cli_socket_devtools_endpoint_given"), 1);
    assert_eq!(count(&on, "cli_socket_devtools_endpoint_control_off"), 0);

    write_token_file(&file, 3);
    let restarted = ask_for_the_endpoint(&app);
    assert_eq!(restarted["error"]["message"], crate::control_methods::STALE);
    assert_eq!(count(&taken(), "cli_socket_devtools_endpoint_stale"), 1);

    std::fs::remove_file(&file).expect("gone");
    let unreadable = ask_for_the_endpoint(&app);
    assert_eq!(
        unreadable["error"]["message"],
        crate::control_methods::UNREADABLE
    );
    assert_eq!(
        count(&taken(), "cli_socket_devtools_endpoint_unreadable"),
        1
    );
    app.begin_shutdown();
}

#[test]
fn refusals_the_old_app_never_counted_stay_uncounted() {
    let failed = |message: &str| Err::<Value, _>(ControlError::new("failed", message));
    assert_eq!(
        super::devtools_endpoint_field(&failed(crate::control_methods::LEFT)),
        Some("cli_socket_devtools_endpoint_left")
    );
    assert_eq!(
        super::devtools_endpoint_field(&failed(crate::ipc::LEFT_BEFORE_ANSWER)),
        Some("cli_socket_devtools_endpoint_left")
    );
    assert_eq!(
        super::devtools_endpoint_field(&failed(crate::control_methods::SERVER_OFF)),
        Some("cli_socket_devtools_endpoint_server_off")
    );
    assert_eq!(
        super::devtools_endpoint_field(&Err(ControlError::new(
            "bad_request",
            "control.devtoolsEndpoint takes no params."
        ))),
        None
    );
}
