use std::sync::Arc;
use std::time::Duration;

use ardia_engine::mock_gate::HeldKind;
use parking_lot::Mutex;

use super::{Lab, LabOptions};

type Seen = Arc<Mutex<Vec<Option<ardia_telemetry::Consent>>>>;
type Delivered = Arc<Mutex<Vec<(bool, Option<ardia_telemetry::Consent>)>>>;

fn sharing_off_lab() -> Lab {
    let lab = Lab::new(LabOptions {
        telemetry: true,
        ..LabOptions::default()
    });
    lab.sharing(false);
    lab
}

#[test]
fn carried_consent_a_plain_post_and_spawn_keep_the_consent_they_began_under() {
    let lab = sharing_off_lab();
    assert!(crate::counted::token().is_none());
    let seen: Seen = Arc::default();
    let (go, wait) = futures::channel::oneshot::channel::<()>();
    let spawned = seen.clone();
    lab.app.spawn(async move {
        let _ = wait.await;
        spawned.lock().push(crate::counted::token());
    });
    let posted = seen.clone();
    lab.app
        .post(move |_| posted.lock().push(crate::counted::token()));
    lab.sharing(true);
    assert!(crate::counted::token().is_some());
    let _ = go.send(());
    lab.settle_until("the post and the task ran", |_| seen.lock().len() == 2);
    assert!(
        seen.lock().iter().all(Option::is_none),
        "a plain post or spawn picked up the consent from after sharing turned on"
    );
}

#[test]
fn carried_consent_a_page_reply_continues_under_the_consent_its_call_began_under() {
    let lab = sharing_off_lab();
    let tab = lab.open(&format!("{}/", lab.origin("reply")));
    let engine_tab = lab.app.engine_tab(&tab).expect("an engine tab");
    lab.engine.gate().hold(|kind| match kind {
        HeldKind::Evaluate { code, .. } => code.contains("carried_consent_probe"),
        _ => false,
    });
    let seen: Seen = Arc::default();
    let reply = lab.app.evaluate_engine_tab(
        engine_tab,
        r#"carried_consent_probe(); post("result", "1")"#,
        None,
    );
    let after = seen.clone();
    lab.app.spawn(async move {
        let _ = reply.await;
        after.lock().push(crate::counted::token());
    });
    lab.settle_until("the page call is held", |lab| {
        !lab.held_replies().is_empty()
    });
    lab.sharing(true);
    lab.engine.gate().release_all();
    lab.engine.gate().stop_holding();
    lab.settle_until("the reply arrived", |_| seen.lock().len() == 1);
    assert_eq!(
        seen.lock().as_slice(),
        &[None],
        "the reply's continuation picked up the consent from after sharing turned on"
    );
}

#[test]
fn carried_consent_a_webkit_services_timer_keeps_the_consent_it_was_set_under() {
    let lab = sharing_off_lab();
    let seen: Seen = Arc::default();
    let later = seen.clone();
    crate::webkit::services::later(&lab.app, Duration::from_millis(30), move |_| {
        later.lock().push(crate::counted::token())
    });
    lab.sharing(true);
    lab.settle_until("the timer fired", |_| seen.lock().len() == 1);
    assert_eq!(
        seen.lock().as_slice(),
        &[None],
        "the timer's job picked up the consent from after sharing turned on"
    );
}

#[test]
fn carried_consent_a_thread_and_a_reply_block_keep_the_consent_they_began_under() {
    let lab = sharing_off_lab();
    let seen: Seen = Arc::default();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let carried = crate::counted::carried();
    let threaded = seen.clone();
    let worker = std::thread::spawn(move || {
        let _counting = carried.enter();
        let _ = wait.recv();
        threaded.lock().push(crate::counted::token());
    });
    let carried = crate::counted::carried();
    let replied = seen.clone();
    let reply = move || {
        let _counting = carried.enter();
        replied.lock().push(crate::counted::token());
    };
    lab.sharing(true);
    let _ = go.send(());
    worker.join().expect("the worker finished");
    reply();
    reply();
    assert_eq!(
        seen.lock().as_slice(),
        &[None, None, None],
        "a carried continuation picked up the consent from after sharing turned on"
    );
    assert!(
        crate::counted::token().is_some(),
        "the carried consent ended with its continuation"
    );
}

#[test]
fn carried_consent_a_queued_icon_fetch_starts_under_the_consent_it_was_queued_with() {
    let lab = sharing_off_lab();
    let mut icons = crate::favicons::IconCache::default();
    let mut claimed = 0;
    while icons.claim_fetch("p".into(), format!("https://queued/{claimed}")) {
        claimed += 1;
    }
    lab.sharing(true);
    let next = icons.release_fetch().expect("a queued fetch");
    let started_under = next.run(|_| crate::counted::token());
    assert_eq!(
        started_under, None,
        "the queued fetch started under the consent of whoever released it"
    );
    assert!(crate::counted::token().is_some());
}

#[test]
fn carried_consent_a_timer_whose_coordinator_is_gone_runs_its_fallback() {
    let lab = sharing_off_lab();
    let ran: Arc<Mutex<Vec<&'static str>>> = Arc::default();
    let (job, gone) = (ran.clone(), ran.clone());
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("carried"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    assert!(app.later_or_else_under(
        "race-gone",
        crate::counted::token(),
        Duration::from_millis(20),
        move |_| job.lock().push("job"),
        move || gone.lock().push("gone"),
    ));
    drop(app);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while ran.lock().is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ran.lock().as_slice(), &["gone"]);
    drop(lab);
}

fn counted_now(field: &str) -> u64 {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
        .get(field)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

#[test]
fn carried_consent_an_engine_event_counts_under_the_consent_it_was_published_under() {
    let lab = sharing_off_lab();
    lab.engine
        .emit(ardia_engine::EngineEvent::ExtensionInstallPrompt {
            profile: None,
            tab: None,
            prompt: ardia_engine::ExtensionInstallPrompt::default(),
        });
    lab.sharing(true);
    let _ = counted_now("extension_install_prompts");
    lab.settle();
    assert_eq!(
        counted_now("extension_install_prompts"),
        0,
        "the prompt was published while sharing was off"
    );
}

#[test]
#[cfg(unix)]
fn carried_consent_a_cli_call_counts_under_the_consent_it_arrived_under() {
    let lab = sharing_off_lab();
    let weak = lab.app.weak();
    let line = serde_json::json!({ "id": 1, "method": "tabs.list" }).to_string();
    let call = std::thread::spawn(move || crate::ipc::socket::answer_line(line.as_bytes(), &weak));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while lab.app.queued_jobs() == 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        lab.app.queued_jobs() > 0,
        "the call is waiting on the main thread"
    );
    lab.sharing(true);
    let _ = counted_now("cli_socket_calls_tabs");
    lab.settle_until("the call answered", |_| call.is_finished());
    let answer = call.join().expect("the call finished");
    assert_eq!(answer["id"], 1);
    assert_eq!(
        counted_now("cli_socket_calls_tabs"),
        0,
        "the call arrived while sharing was off"
    );
}

#[test]
fn carried_consent_capture_honours_the_pinned_consent() {
    let lab = sharing_off_lab();
    let pinned = crate::counted::carried();
    lab.sharing(true);
    let _counting = pinned.enter();
    assert!(
        !ardia_telemetry::capture("carried_consent_probe", serde_json::Map::new()),
        "an event captured under a pinned sharing-off consent went out"
    );
}

#[test]
fn carried_consent_a_store_update_drained_by_another_thread_keeps_its_dispatch_consent() {
    let lab = sharing_off_lab();
    let seen: Delivered = Arc::default();
    let (holding_tx, holding) = std::sync::mpsc::channel::<()>();
    let (go, go_rx) = std::sync::mpsc::channel::<()>();
    let parked = Mutex::new(Some((holding_tx, go_rx)));
    let log = seen.clone();
    let _subscription = lab.app.store().subscribe(
        ardia_state::Interest::Topics(ardia_state::Topics::SETTINGS),
        move |update| {
            if let Some((holding_tx, go_rx)) = parked.lock().take() {
                let _ = holding_tx.send(());
                let _ = go_rx.recv();
            }
            log.lock()
                .push((update.state.settings.cli_control, crate::counted::token()));
        },
    );
    let set = |on: bool| ardia_state::Action::UpdateSettings {
        patch: ardia_state::settings::SettingsPatch::new().set("cliControl", on),
        from_sync: false,
    };
    let store = lab.app.store().clone();
    let off_action = set(true);
    let first = std::thread::spawn(move || {
        let _counting = ardia_telemetry::counts::counting_scope(None);
        let _ = store.dispatch(off_action);
    });
    holding.recv().expect("the first delivery is held");
    lab.sharing(true);
    let now = crate::counted::token();
    assert!(now.is_some());
    let _ = lab.app.store().dispatch(set(false));
    let _ = go.send(());
    first.join().expect("the first dispatch finished");
    assert_eq!(
        *seen.lock(),
        vec![(true, None), (false, now)],
        "the second update was delivered under the consent of the thread that drained it"
    );
}

#[test]
fn carried_consent_a_prompt_recovered_by_a_resync_counts_under_the_consent_it_was_asked_under() {
    let lab = sharing_off_lab();
    lab.engine
        .emit(ardia_engine::EngineEvent::ExtensionInstallPrompt {
            profile: None,
            tab: None,
            prompt: ardia_engine::ExtensionInstallPrompt {
                request_id: "install-carried".into(),
                ..ardia_engine::ExtensionInstallPrompt::default()
            },
        });
    lab.settle();
    assert_eq!(
        ardia_engine::BrowserEngine::open_prompts_stamped(lab.engine.as_ref()).len(),
        1,
        "the install prompt is still waiting for an answer"
    );
    lab.sharing(true);
    let _ = counted_now("extension_install_prompts");
    lab.app.resync();
    lab.settle();
    assert_eq!(
        counted_now("extension_install_prompts"),
        0,
        "the recovered prompt was asked while sharing was off"
    );
}
