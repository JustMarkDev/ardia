use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_ui::UiHost;
use ardia_ui::site::model::{ContentBlockerCommand, ReloadBlocker};
use serde_json::{Value, json};

use crate::common::{fresh_store, pump_until};

fn scratch_extension() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("extension directory");
    let ext = extension_path(&root);
    std::fs::create_dir_all(&ext).expect("scratch dir");
    std::fs::write(ext.join("manifest.json"), r#"{"version": "1.77.0"}"#).expect("manifest");
    root
}

fn extension_path(root: &tempfile::TempDir) -> std::path::PathBuf {
    root.path().join("Extensions").join("ublock")
}

fn harness() -> (
    Arc<MockBrowserEngine>,
    Arc<AppCoordinator>,
    tempfile::TempDir,
) {
    harness_with(|_| {})
}

fn harness_with(
    prepare: impl FnOnce(&AppCoordinator),
) -> (
    Arc<MockBrowserEngine>,
    Arc<AppCoordinator>,
    tempfile::TempDir,
) {
    let engine = Arc::new(MockBrowserEngine::started());
    let allowed = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&allowed);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("fetch('/assets/assets.json')") {
            return Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                "version": "1.78.0", "networkFilters": 10, "cosmeticFilters": 2, "enabled": true,
                "allowedHosts": seen.lock().clone()
            }})));
        }
        if code.contains("const [allowed, host] = [true, \"news.example\"]") {
            seen.lock().push("news.example".into());
        }
        Ok(Some(json!({"value": Value::Null})))
    });
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        Arc::new(fresh_store("blocker")),
        shared,
        CoordinatorConfig::default(),
    );
    let extension = scratch_extension();
    app.set_content_blocker_extension(Some(extension_path(&extension)));
    prepare(&app);
    app.start();
    app.pump();
    (engine, app, extension)
}

#[test]
fn the_blocker_reads_state_through_its_hidden_extension_page() {
    let (engine, app, _extension) = harness();
    app.refresh_content_blocker();
    pump_until(&app, |app| app.content_blocker().is_some());
    let view = app.content_blocker().expect("a state");
    assert!(view.enabled && view.stats.ready);
    assert_eq!(view.version, "1.78.0");
    assert_eq!(view.lists[0].title, "EasyList");
    assert!(engine.calls().iter().any(|call| matches!(
        call,
        MockCall::Evaluate(_, code) if code.contains("withDeadline(ready(), 'uBlock Origin')")
    )));
}

#[test]
fn allowing_a_site_writes_the_whitelist_and_refreshes_the_state() {
    let (_engine, app, _extension) = harness();
    let asked = app.content_blocker_command(ContentBlockerCommand::SetAllowed {
        host: "News.Example".into(),
        allowed: true,
    });
    pump_until(&app, |app| {
        app.content_blocker()
            .is_some_and(|view| view.allows("news.example"))
    });
    drop(asked);
    let view = app.content_blocker();
    assert_eq!(
        ReloadBlocker::of(view.as_ref(), "www.news.example"),
        ReloadBlocker::Off
    );
    assert_eq!(
        ReloadBlocker::of(view.as_ref(), "other.org"),
        ReloadBlocker::On
    );
}

#[test]
fn the_hidden_blocker_window_closes_once_its_page_goes_idle() {
    let (engine, app, _extension) =
        harness_with(|app| app.set_content_blocker_idle(Duration::from_millis(20)));
    app.refresh_content_blocker();
    pump_until(&app, |app| app.content_blocker().is_some());
    let made: Vec<_> = engine
        .calls()
        .iter()
        .filter_map(|call| match call {
            MockCall::Window(window, ardia_engine::WindowCommand::SetInternal { on: true }) => {
                Some(*window)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        made.len(),
        1,
        "the blocker opens one hidden window for its page"
    );
    let window = made[0];
    pump_until(&app, |app| {
        app.poll_parked();
        engine.window_info(window).is_err()
    });
    assert!(engine.calls().iter().any(|call| matches!(
        call,
        MockCall::Window(w, ardia_engine::WindowCommand::Close) if *w == window
    )));
}

fn settle(
    app: &AppCoordinator,
    mut reply: ardia_ui::settings::data::CallReply,
) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(Some(result)) = reply.try_recv() {
            return result;
        }
        assert!(Instant::now() < deadline, "timed out waiting");
        app.pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn settings_reads_my_filters_and_saves_them_only_over_what_it_read() {
    use ardia_ui::settings::data::{SettingsCall, USER_FILTERS_CHANGED};
    let engine = Arc::new(MockBrowserEngine::started());
    let saves = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let seen = Arc::clone(&saves);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("return storedUserFilters(); })()") {
            return Ok(Some(
                json!({"value": "news.com##div.ad\ngumtree.com##+js(nostif, /x/)"}),
            ));
        }
        if code.contains("ublock.saveUserFilters(text)") {
            seen.lock().push(code.to_owned());
        }
        Ok(Some(json!({"value": Value::Null})))
    });
    let shared: Arc<dyn BrowserEngine> = engine;
    let app = AppCoordinator::new(
        Arc::new(fresh_store("blocker")),
        shared,
        CoordinatorConfig::default(),
    );
    let extension = scratch_extension();
    app.set_content_blocker_extension(Some(extension_path(&extension)));
    app.start();
    let profile =
        ardia_state::ProfileId::from(app.store().snapshot().settings.default_profile_id.clone());
    pump_until(&app, |app| app.engine_profile(&profile).is_some());

    let read = settle(
        &app,
        app.settings_call(SettingsCall::ReadUserFilters(profile.clone())),
    );
    assert_eq!(
        read,
        Ok(json!("news.com##div.ad\ngumtree.com##+js(nostif, /x/)"))
    );

    let saved = settle(
        &app,
        app.settings_call(SettingsCall::SaveUserFilters {
            profile,
            expected: "news.com##div.ad".into(),
            text: "news.com##div.ad\nexample.com##\"quoted\"".into(),
        }),
    );
    assert!(saved.is_ok(), "{saved:?}");
    let saves = saves.lock().clone();
    assert_eq!(saves.len(), 1);
    assert!(saves[0].contains(
        "Promise.resolve([\"news.com##div.ad\", \"news.com##div.ad\\nexample.com##\\\"quoted\\\"\", "
    ));
    assert!(saves[0].contains(&format!("\"{USER_FILTERS_CHANGED}\"")));
    assert!(saves[0].contains("const savedHidingRule"));
}

use ardia_app::content_blocker::{LAUNCH_READ_FOR, LAUNCH_READ_LONGEST_WAIT, LAUNCH_RECOVERY_FOR};

struct SlowLaunch {
    extension: Option<tempfile::TempDir>,
    app: Arc<AppCoordinator>,
    reads: Arc<std::sync::atomic::AtomicUsize>,
    answers_from: Arc<std::sync::atomic::AtomicUsize>,
    now: Arc<parking_lot::Mutex<Instant>>,
    started: Instant,
}

impl SlowLaunch {
    fn start(answers_from: usize) -> SlowLaunch {
        SlowLaunch::with_extension(answers_from, Some(scratch_extension()))
    }

    fn with_extension(answers_from: usize, extension: Option<tempfile::TempDir>) -> SlowLaunch {
        SlowLaunch::build(answers_from, extension, false, None)
    }

    fn waking_after(after: Duration) -> SlowLaunch {
        SlowLaunch::build(0, Some(scratch_extension()), false, Some(after))
    }

    fn warming_through_the_launch_window(waking_after: Duration) -> SlowLaunch {
        SlowLaunch::build(0, Some(scratch_extension()), true, Some(waking_after))
    }

    fn build(
        answers_from: usize,
        extension: Option<tempfile::TempDir>,
        warm_spends_window: bool,
        wakes_after: Option<Duration>,
    ) -> SlowLaunch {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let engine = Arc::new(MockBrowserEngine::started());
        let reads = Arc::new(AtomicUsize::new(0));
        let answers_from = Arc::new(AtomicUsize::new(answers_from));
        let (counted, threshold) = (Arc::clone(&reads), Arc::clone(&answers_from));
        let started = Instant::now();
        let now = Arc::new(parking_lot::Mutex::new(started));
        let wakes = wakes_after.map(|after| started + after);
        let clock = Arc::clone(&now);
        engine.set_evaluator(move |_, code| {
            if !code.contains("chrome-extension://") {
                return Ok(None);
            }
            if !code.contains("fetch('/assets/assets.json')") {
                if warm_spends_window && code.contains("listsSettled") {
                    let mut now = clock.lock();
                    *now = (*now).max(started + LAUNCH_READ_FOR);
                    return Ok(Some(json!({"error": "uBlock Origin: timed out"})));
                }
                return Ok(Some(json!({"value": Value::Null})));
            }
            let read = counted.fetch_add(1, Ordering::SeqCst) + 1;
            if read == 1 {
                assert!(code.contains("selectedFilterLists.includes(ublock.userFiltersPath)"));
                assert!(code.contains("userFilters: text"));
            }
            let asleep = wakes.is_some_and(|at| *clock.lock() < at);
            if read < threshold.load(Ordering::SeqCst) || asleep {
                return Ok(Some(
                    json!({"error": format!("uBlock Origin: timed out ({read})")}),
                ));
            }
            Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                "networkFilters": 10, "cosmeticFilters": 2, "enabled": true, "allowedHosts": []
            }})))
        });
        let shared: Arc<dyn BrowserEngine> = engine;
        let app = AppCoordinator::new(
            Arc::new(fresh_store("blocker")),
            shared,
            CoordinatorConfig::default(),
        );
        let launch = SlowLaunch {
            extension,
            app,
            reads,
            answers_from,
            now,
            started,
        };
        launch.hold_clock();
        launch
            .app
            .set_content_blocker_extension(launch.extension.as_ref().map(extension_path));
        launch.app.start();
        launch
    }

    fn hold_clock(&self) {
        let reading = Arc::clone(&self.now);
        self.app.set_clock(move || *reading.lock());
    }

    fn advance(&self, by: Duration) {
        *self.now.lock() += by;
        self.hold_clock();
    }

    fn elapsed(&self) -> Duration {
        self.now.lock().saturating_duration_since(self.started)
    }

    fn wait_for_next_launch_read(&self) -> Option<Instant> {
        pump_until(&self.app, |app| {
            app.poll_parked();
            self.next_launch_read().is_some() || !app.content_blocker_launch_reading()
        });
        self.next_launch_read()
    }

    fn next_launch_read(&self) -> Option<Instant> {
        let now = *self.now.lock();
        self.app
            .content_blocker_launch_read_due()
            .filter(|due| *due > now)
    }

    fn run_launch_read(&self) -> Vec<(Duration, bool)> {
        let mut timeline = Vec::new();
        self.wait(|view| view.stats.error.is_some() || view.stats.ready);
        loop {
            let ready = self
                .app
                .content_blocker()
                .is_some_and(|view| view.stats.ready && view.stats.error.is_none());
            timeline.push((self.elapsed(), ready));
            let Some(due) = self.wait_for_next_launch_read() else {
                return timeline;
            };
            let read = self.reads();
            *self.now.lock() = due;
            self.hold_clock();
            pump_until(&self.app, |app| {
                app.poll_parked();
                self.reads() > read || !app.content_blocker_launch_reading()
            });
            self.wait(|view| {
                view.stats.ready
                    || view.stats.error.as_deref()
                        == Some(format!("uBlock Origin: timed out ({})", self.reads()).as_str())
            });
        }
    }

    fn settings_available(&self) -> bool {
        let view = self.app.content_blocker();
        ardia_app::control_ops::features::blocker_row(view.as_ref())["settingsAvailable"] == true
    }

    fn features_status(&self) -> Value {
        let method = ardia_app::control_ops::table::find("features.status").expect("listed");
        ardia_app::control_ops::table::answer_now(&self.app, 0, method, &json!({}))
            .expect("features.status answers")
    }

    fn reads(&self) -> usize {
        self.reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn wait_for_failed_read(&self, read: usize) {
        let error = format!("uBlock Origin: timed out ({read})");
        self.wait(|view| view.stats.error.as_deref() == Some(error.as_str()));
    }

    fn wait_until_ready(&self) {
        self.wait(|view| view.stats.ready && view.stats.error.is_none());
    }

    fn wait_for_launch_read_to_end(&self) {
        pump_until(&self.app, |app| {
            app.poll_parked();
            !app.content_blocker_launch_reading()
        });
    }

    fn wait(&self, done: impl Fn(&ardia_ui::site::model::ContentBlockerView) -> bool) {
        pump_until(&self.app, |app| {
            app.poll_parked();
            app.content_blocker().is_some_and(|view| done(&view))
        });
    }
}

#[test]
fn settings_shows_a_blocker_that_answers_only_after_the_launch_read_timed_out() {
    let launch = SlowLaunch::start(2);
    launch.wait_for_failed_read(1);
    assert_eq!(launch.reads(), 1);

    launch.advance(Duration::from_secs(1));
    launch.wait_until_ready();
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), 2);
}

#[test]
fn waking_past_the_recovery_window_skips_a_queued_read() {
    let launch = SlowLaunch::start(usize::MAX);
    launch.wait_for_failed_read(1);
    assert!(launch.wait_for_next_launch_read().is_some());
    launch.advance(LAUNCH_RECOVERY_FOR + Duration::from_secs(14));
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), 1);
}

#[test]
fn a_blocker_that_wakes_after_the_launch_window_reaches_settings_without_a_refresh() {
    let wake_after = LAUNCH_READ_FOR + Duration::from_secs(14);
    let launch = SlowLaunch::waking_after(wake_after);
    let timeline = launch.run_launch_read();
    let (last, ready) = *timeline.last().expect("read at least once");
    assert!(ready, "{timeline:?}");
    assert!(last >= wake_after && last < wake_after + LAUNCH_READ_LONGEST_WAIT);
    assert!(
        timeline
            .iter()
            .any(|(at, ready)| *at >= LAUNCH_READ_FOR && !ready),
        "{timeline:?}"
    );
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), timeline.len());
    assert!(launch.settings_available());
    assert_eq!(
        launch.features_status()["adBlocker"]["settingsAvailable"],
        true
    );
}

#[test]
fn a_warm_up_that_spends_the_launch_window_still_reads_the_blocker_once_it_answers() {
    let wake_after = LAUNCH_READ_FOR + Duration::from_secs(5);
    let launch = SlowLaunch::warming_through_the_launch_window(wake_after);
    launch.wait(|view| {
        view.stats.error.as_deref() == Some("the launch read timed out")
            || view.stats.error.as_deref() == Some("uBlock Origin: timed out (1)")
    });
    let timeline = launch.run_launch_read();
    let (last, ready) = *timeline.last().expect("read at least once");
    assert!(ready, "{timeline:?}");
    assert!(last >= wake_after && last < wake_after + LAUNCH_READ_LONGEST_WAIT);
    launch.wait_for_launch_read_to_end();
    assert!(launch.reads() > 0);
    let status = launch.features_status();
    assert_eq!(status["adBlocker"]["ready"], true);
    assert_eq!(status["adBlocker"]["settingsAvailable"], true);
    assert_eq!(status["adBlocker"]["error"], Value::Null);
}

#[test]
fn settings_recovers_a_slow_blocker_after_background_reads_have_stopped() {
    let wake_after = LAUNCH_RECOVERY_FOR + Duration::from_secs(44);
    let launch = SlowLaunch::waking_after(wake_after);
    let timeline = launch.run_launch_read();
    assert!(
        timeline
            .iter()
            .all(|(at, ready)| *at < LAUNCH_RECOVERY_FOR && !ready)
    );
    launch.wait_for_launch_read_to_end();
    launch.advance(wake_after);
    assert_eq!(launch.reads(), timeline.len());
    launch.app.refresh_content_blocker();
    launch.wait_until_ready();
    assert!(launch.settings_available());
    assert_eq!(
        launch.features_status()["adBlocker"]["settingsAvailable"],
        true
    );
    launch.wait_for_launch_read_to_end();
}

#[test]
fn the_launch_read_stops_asking_a_blocker_that_never_answers() {
    let launch = SlowLaunch::start(usize::MAX);
    let timeline = launch.run_launch_read();
    let (last, ready) = *timeline.last().expect("read at least once");
    assert!(!ready);
    assert!(last < LAUNCH_RECOVERY_FOR);
    assert!(
        last + LAUNCH_READ_LONGEST_WAIT >= LAUNCH_RECOVERY_FOR,
        "gave up at {}s",
        last.as_secs()
    );
    launch.wait_for_launch_read_to_end();
    let reads = launch.reads();
    assert_eq!(reads, timeline.len());
    let max_reads =
        (LAUNCH_RECOVERY_FOR.as_secs() / LAUNCH_READ_LONGEST_WAIT.as_secs() + 4) as usize;
    assert!(reads <= max_reads, "{reads} reads in {}s", last.as_secs());
    assert_eq!(
        launch.features_status()["adBlocker"]["error"],
        "unavailable"
    );
    assert_eq!(launch.reads(), reads, "features.status only reports");

    launch
        .answers_from
        .store(0, std::sync::atomic::Ordering::SeqCst);
    launch.app.refresh_content_blocker();
    launch.wait_until_ready();
    assert_eq!(launch.reads(), reads + 1);
}

#[test]
fn a_launch_deadline_spent_warming_still_marks_the_blocker_unavailable() {
    let engine = Arc::new(MockBrowserEngine::started());
    let started = Instant::now();
    let now = Arc::new(parking_lot::Mutex::new(started));
    let clock = Arc::clone(&now);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        *clock.lock() = started + LAUNCH_READ_FOR;
        Ok(Some(json!({"value": Value::Null})))
    });
    let shared: Arc<dyn BrowserEngine> = engine;
    let app = AppCoordinator::new(
        Arc::new(fresh_store("blocker-warm-timeout")),
        shared,
        CoordinatorConfig::default(),
    );
    let reading = Arc::clone(&now);
    app.set_clock(move || *reading.lock());
    let extension = scratch_extension();
    app.set_content_blocker_extension(Some(extension_path(&extension)));
    app.start();
    pump_until(&app, |app| {
        app.poll_parked();
        app.content_blocker()
            .is_some_and(|view| view.stats.error.is_some())
    });
    let method = ardia_app::control_ops::table::find("features.status").expect("listed");
    let status = ardia_app::control_ops::table::answer_now(&app, 0, method, &json!({}))
        .expect("features.status answers");
    assert_eq!(status["adBlocker"]["loaded"], true);
    assert_eq!(status["adBlocker"]["error"], "unavailable");
}

#[test]
fn a_build_without_ublock_still_tells_settings_why_at_launch() {
    let launch = SlowLaunch::with_extension(0, None);
    launch.wait(|view| view.stats.error.as_deref() == Some("not loaded"));
    launch.advance(Duration::from_secs(60));
    launch.wait_for_launch_read_to_end();
    assert_eq!(launch.reads(), 0);
}

#[test]
fn a_dropped_blank_page_evaluation_retries_on_a_fresh_tab_before_timing_out() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let engine = Arc::new(MockBrowserEngine::started());
    let state_calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&state_calls);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("fetch('/assets/assets.json')") {
            let attempt = seen.fetch_add(1, Ordering::SeqCst);
            if attempt == 0 {
                return Ok(None);
            }
            return Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                "networkFilters": 10, "cosmeticFilters": 2, "enabled": true,
                "allowedHosts": []
            }})));
        }
        Ok(Some(json!({"value": Value::Null})))
    });
    let shared: Arc<dyn BrowserEngine> = engine;
    let app = AppCoordinator::new(
        Arc::new(fresh_store("blocker-drop")),
        shared,
        CoordinatorConfig::default(),
    );
    let extension = scratch_extension();
    app.set_content_blocker_extension(Some(extension_path(&extension)));
    app.start();
    app.pump();

    app.refresh_content_blocker();
    pump_until(&app, |app| {
        app.poll_parked();
        app.content_blocker().is_some()
    });
    let view = app.content_blocker().expect("a state");
    assert!(
        view.stats.ready && view.stats.error.is_none(),
        "dropped evaluation should retry and recover instead of failing immediately: {view:?}"
    );
    assert!(state_calls.load(Ordering::SeqCst) >= 2);
}

#[test]
fn a_stale_hidden_blocker_window_recovers_on_try_again() {
    let (engine, app, _extension) = harness();
    app.refresh_content_blocker();
    pump_until(&app, |app| app.content_blocker().is_some());

    let window = engine
        .calls()
        .iter()
        .find_map(|call| match call {
            MockCall::Window(window, ardia_engine::WindowCommand::SetInternal { on: true }) => {
                Some(*window)
            }
            _ => None,
        })
        .expect("a hidden blocker window");
    engine
        .close_window(window)
        .expect("engine drops the hidden window before events are pumped");
    engine.set_evaluator(|_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("fetch('/assets/assets.json')") {
            return Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList Refreshed", "group": "ads", "enabled": true, "filters": 25}],
                "networkFilters": 25, "cosmeticFilters": 4, "enabled": true,
                "allowedHosts": []
            }})));
        }
        Ok(Some(json!({"value": Value::Null})))
    });

    app.refresh_content_blocker();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        app.poll_parked();
        let windows = engine
            .calls()
            .iter()
            .filter(|call| {
                matches!(
                    call,
                    MockCall::Window(_, ardia_engine::WindowCommand::SetInternal { on: true })
                )
            })
            .count();
        if windows >= 2
            && app.content_blocker().is_some_and(|view| {
                view.stats.ready
                    && view.stats.error.is_none()
                    && view
                        .lists
                        .first()
                        .is_some_and(|list| list.title == "EasyList Refreshed")
            })
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "stale hidden blocker window did not recover without WindowClosed: {:?}",
            app.content_blocker()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let view = app.content_blocker().expect("recovered state");
    assert!(view.stats.ready && view.stats.error.is_none(), "{view:?}");
    assert_eq!(view.lists[0].title, "EasyList Refreshed");
}

#[test]
fn a_slow_webkit_user_filters_read_does_not_delay_settings_state() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let engine = Arc::new(MockBrowserEngine::started());
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(
        Arc::new(fresh_store("blocker-webkit")),
        shared,
        CoordinatorConfig::default(),
    );
    let extension = scratch_extension();
    app.set_content_blocker_extension(Some(extension_path(&extension)));

    let saw_ready_before_user_filters = Arc::new(AtomicBool::new(false));
    let saw_user_filters = Arc::new(AtomicBool::new(false));
    let flag_ready = Arc::clone(&saw_ready_before_user_filters);
    let flag_called = Arc::clone(&saw_user_filters);
    let weak = Arc::downgrade(&app);
    engine.set_evaluator(move |_, code| {
        if !code.contains("chrome-extension://") {
            return Ok(None);
        }
        if code.contains("fetch('/assets/assets.json')") {
            return Ok(Some(json!({"value": {
                "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                "networkFilters": 10, "cosmeticFilters": 2, "enabled": true,
                "allowedHosts": []
            }})));
        }
        if code.contains("selectedFilterLists.includes(ublock.userFiltersPath)") {
            flag_called.store(true, Ordering::SeqCst);
            if weak
                .upgrade()
                .and_then(|app| app.content_blocker())
                .is_some_and(|view| view.stats.ready && view.stats.error.is_none())
            {
                flag_ready.store(true, Ordering::SeqCst);
            }
            return Ok(Some(json!({"value": ""})));
        }
        Ok(Some(json!({"value": Value::Null})))
    });
    app.start();
    app.pump();

    app.refresh_content_blocker();
    pump_until(&app, |app| {
        app.poll_parked();
        saw_user_filters.load(Ordering::SeqCst)
    });
    assert!(
        saw_ready_before_user_filters.load(Ordering::SeqCst),
        "settings view must publish before the WebKit user filters read runs"
    );
}

const RESTORED: &str = "https://news.example/article";
const OPENED_LATER: &str = "https://news.example/home";

struct RestoredLaunch {
    engine: Arc<MockBrowserEngine>,
    app: Arc<AppCoordinator>,
    _extension: tempfile::TempDir,
    awake: Arc<std::sync::atomic::AtomicBool>,
    reloading: Arc<std::sync::atomic::AtomicBool>,
    reloading_after_copy: Arc<std::sync::atomic::AtomicBool>,
}

impl RestoredLaunch {
    fn start(
        store: ardia_state::BrowserStore,
        clock: Option<Arc<parking_lot::Mutex<Instant>>>,
    ) -> RestoredLaunch {
        RestoredLaunch::start_with(store, clock, |_| {})
    }

    fn start_with(
        store: ardia_state::BrowserStore,
        clock: Option<Arc<parking_lot::Mutex<Instant>>>,
        prepare: impl FnOnce(&MockBrowserEngine),
    ) -> RestoredLaunch {
        use std::sync::atomic::{AtomicBool, Ordering};
        let engine = Arc::new(MockBrowserEngine::started());
        let awake = Arc::new(AtomicBool::new(false));
        let reloading = Arc::new(AtomicBool::new(false));
        let reloading_after_copy = Arc::new(AtomicBool::new(false));
        let copied = Arc::new(AtomicBool::new(false));
        let (ready, reloads, reloads_after_copy) = (
            Arc::clone(&awake),
            Arc::clone(&reloading),
            Arc::clone(&reloading_after_copy),
        );
        engine.set_evaluator(move |_, code| {
            if !code.contains("chrome-extension://") {
                return Ok(None);
            }
            if ready.load(Ordering::SeqCst) && code.contains("const want = ") {
                copied.store(true, Ordering::SeqCst);
            }
            let reload_pending = reloads.load(Ordering::SeqCst)
                || (reloads_after_copy.load(Ordering::SeqCst) && copied.load(Ordering::SeqCst));
            if !ready.load(Ordering::SeqCst) || (code.contains("listsSettled") && reload_pending) {
                return Ok(Some(json!({"error": "uBlock Origin: no reply"})));
            }
            if code.contains("fetch('/assets/assets.json')") {
                return Ok(Some(json!({"value": {
                    "lists": [{"id": "easylist", "title": "EasyList", "group": "ads", "enabled": true, "filters": 10}],
                    "networkFilters": 10, "cosmeticFilters": 2, "enabled": true, "allowedHosts": []
                }})));
            }
            if code.contains("whitelist: [...t.whitelist].sort()") {
                return Ok(Some(json!({"value": {"lists": ["easylist"], "whitelist": []}})));
            }
            Ok(Some(json!({"value": Value::Null})))
        });
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(Arc::new(store), shared, CoordinatorConfig::default());
        if let Some(now) = clock {
            app.set_clock(move || *now.lock());
        }
        let extension = scratch_extension();
        app.set_content_blocker_extension(Some(extension_path(&extension)));
        prepare(&engine);
        app.start();
        RestoredLaunch {
            engine,
            app,
            _extension: extension,
            awake,
            reloading,
            reloading_after_copy,
        }
    }

    fn restored_request(&self) -> ardia_engine::mock::navigation::MockRequest {
        self.request_for(RESTORED)
    }

    fn request_for(&self, url: &str) -> ardia_engine::mock::navigation::MockRequest {
        pump_until(&self.app, |app| {
            app.poll_parked();
            self.engine
                .requests()
                .iter()
                .any(|request| request.url == url)
        });
        self.engine
            .requests()
            .into_iter()
            .find(|request| request.url == url)
            .expect("the page asked for its address")
    }

    fn evaluated_in(&self, marker: &str, profile: ardia_engine::EngineProfileId) -> bool {
        self.engine.calls().iter().any(|call| {
            matches!(call, MockCall::Evaluate(tab, code)
                if code.contains(marker)
                    && self.engine.tab_info(*tab).is_ok_and(|info| info.profile == Some(profile)))
        })
    }

    fn evaluated(&self, marker: &str) -> bool {
        self.engine
            .calls()
            .iter()
            .any(|call| matches!(call, MockCall::Evaluate(_, code) if code.contains(marker)))
    }

    fn releases(
        &self,
        profile: ardia_engine::EngineProfileId,
    ) -> Vec<ardia_engine::ProfileCommand> {
        self.engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Profile(
                    id,
                    command @ (ardia_engine::ProfileCommand::ReleaseNavigationHold { .. }
                    | ardia_engine::ProfileCommand::ReleaseNavigationHoldReady),
                ) if id == profile => Some(command),
                _ => None,
            })
            .collect()
    }

    fn still_held_while_asleep(&self, profile: ardia_engine::EngineProfileId) {
        let until = Instant::now() + Duration::from_millis(600);
        while Instant::now() < until {
            self.app.pump();
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            self.engine.holds_navigations(profile),
            "the hold ended before uBlock Origin answered: {:?}",
            self.releases(profile)
        );
        assert!(self.releases(profile).is_empty());
    }

    fn wake_and_wait_for_ready(&self, profile: ardia_engine::EngineProfileId) {
        self.awake.store(true, std::sync::atomic::Ordering::SeqCst);
        pump_until(&self.app, |app| {
            app.poll_parked();
            !self.engine.holds_navigations(profile)
                && app
                    .content_blocker()
                    .is_some_and(|view| view.stats.ready && view.stats.error.is_none())
        });
        assert_eq!(
            self.releases(profile),
            vec![ardia_engine::ProfileCommand::ReleaseNavigationHoldReady]
        );
    }
}

fn store_restoring_in(
    launch: &str,
    secondary: bool,
) -> (ardia_state::BrowserStore, ardia_state::ProfileId) {
    use ardia_state::actions::Action;
    use ardia_state::windows::WindowKind;
    let store = fresh_store(launch);
    let profile = if secondary {
        store
            .dispatch(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("a second profile")
            .profile
            .expect("its id")
    } else {
        ardia_state::ProfileId::from(store.snapshot().settings.default_profile_id.clone())
    };
    store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(profile.clone()),
            url: Some(RESTORED.into()),
            frame: None,
        })
        .expect("the window to restore");
    (store, profile)
}

#[test]
fn a_page_restored_at_launch_asks_for_its_address_only_after_ublock_origin_is_ready() {
    let (store, profile) = store_restoring_in("blocker-restore", false);
    let launch = RestoredLaunch::start(store, None);
    let request = launch.restored_request();
    assert_eq!(launch.app.engine_profile(&profile), Some(request.profile));
    assert!(
        request.held,
        "the restored page asked for {RESTORED} before uBlock Origin was ready"
    );
    launch.still_held_while_asleep(request.profile);
    launch.wake_and_wait_for_ready(request.profile);
}

#[test]
fn a_secondary_profile_restored_alone_waits_for_ublock_origin_and_the_blocker_reports_ready() {
    let (store, work) = store_restoring_in("blocker-secondary", true);
    assert!(store.snapshot().settings.load_profiles_when_opened);
    let home = ardia_state::ProfileId::from(store.snapshot().settings.default_profile_id.clone());
    let launch = RestoredLaunch::start(store, None);
    let request = launch.restored_request();
    assert_eq!(launch.app.engine_profile(&work), Some(request.profile));
    assert_eq!(
        launch.app.engine_profile(&home),
        None,
        "only the secondary profile opens"
    );
    assert!(
        request.held,
        "the secondary profile asked for {RESTORED} before uBlock Origin was ready"
    );
    launch.still_held_while_asleep(request.profile);
    launch.wake_and_wait_for_ready(request.profile);
}

#[test]
fn a_ublock_origin_that_never_answers_lets_the_restored_page_go_after_the_hold_limit() {
    use ardia_app::content_blocker::NAVIGATION_HOLD_FOR;
    let (store, _) = store_restoring_in("blocker-stuck", false);
    let started = Instant::now();
    let now = Arc::new(parking_lot::Mutex::new(started));
    let launch = RestoredLaunch::start(store, Some(Arc::clone(&now)));
    let request = launch.restored_request();
    assert!(request.held);
    let advance = |to: Duration| {
        *now.lock() = started + to;
        let reading = Arc::clone(&now);
        launch.app.set_clock(move || *reading.lock());
        for _ in 0..20 {
            launch.app.pump();
            launch.app.poll_parked();
        }
    };
    advance(NAVIGATION_HOLD_FOR - Duration::from_millis(1));
    assert!(launch.engine.holds_navigations(request.profile));
    advance(NAVIGATION_HOLD_FOR);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        !launch.engine.holds_navigations(request.profile)
    });
    assert!(matches!(
        launch.releases(request.profile).as_slice(),
        [ardia_engine::ProfileCommand::ReleaseNavigationHold { .. }]
    ));
}

#[test]
fn the_default_profile_opened_while_its_ublock_origin_warms_for_a_secondary_one_waits_too() {
    use ardia_state::actions::Action;
    use ardia_state::windows::WindowKind;
    let (store, work) = store_restoring_in("blocker-default-later", true);
    let home = ardia_state::ProfileId::from(store.snapshot().settings.default_profile_id.clone());
    let launch = RestoredLaunch::start(store, None);
    let restored = launch.restored_request();
    assert_eq!(launch.app.engine_profile(&work), Some(restored.profile));
    pump_until(&launch.app, |app| {
        app.poll_parked();
        launch.evaluated("listsSettled")
    });
    launch
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(home.clone()),
            url: Some(OPENED_LATER.into()),
            frame: None,
        })
        .expect("the default profile's window");
    let opened = launch.request_for(OPENED_LATER);
    assert_eq!(launch.app.engine_profile(&home), Some(opened.profile));
    assert_ne!(opened.profile, restored.profile);
    assert!(
        opened.held,
        "the default profile asked for {OPENED_LATER} while its uBlock Origin was still warming"
    );
    launch.still_held_while_asleep(opened.profile);
    launch.wake_and_wait_for_ready(opened.profile);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        !launch.engine.holds_navigations(restored.profile)
    });
    assert_eq!(
        launch.releases(restored.profile),
        vec![ardia_engine::ProfileCommand::ReleaseNavigationHoldReady]
    );
}

#[test]
fn a_secondary_profile_waits_for_the_lists_it_copied_to_finish_reloading() {
    use std::sync::atomic::Ordering;
    let (store, work) = store_restoring_in("blocker-reloading", true);
    let launch = RestoredLaunch::start(store, None);
    launch.reloading_after_copy.store(true, Ordering::SeqCst);
    let restored = launch.restored_request();
    assert_eq!(launch.app.engine_profile(&work), Some(restored.profile));
    assert!(restored.held);
    launch.awake.store(true, Ordering::SeqCst);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        launch.evaluated("const want = ") && launch.evaluated("listsSettled")
    });
    launch.still_held_while_asleep(restored.profile);
    launch.reloading_after_copy.store(false, Ordering::SeqCst);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        !launch.engine.holds_navigations(restored.profile)
    });
    assert_eq!(
        launch.releases(restored.profile),
        vec![ardia_engine::ProfileCommand::ReleaseNavigationHoldReady]
    );
}

#[test]
fn a_secondary_profile_that_stood_in_for_the_default_takes_its_settings_once_the_default_opens() {
    use ardia_state::actions::Action;
    use ardia_state::windows::WindowKind;
    use std::sync::atomic::Ordering;
    const FOLLOW: &str = "const want = ";
    const READ: &str = "whitelist: [...t.whitelist].sort()";
    let (store, work) = store_restoring_in("blocker-stand-in", true);
    let home = ardia_state::ProfileId::from(store.snapshot().settings.default_profile_id.clone());
    let launch = RestoredLaunch::start_with(store, None, |engine| {
        let default = engine
            .default_profile()
            .expect("the engine's default profile");
        engine
            .release_profile(default)
            .expect("the engine starts without a live default");
    });
    launch.awake.store(true, Ordering::SeqCst);
    let restored = launch.restored_request();
    assert_eq!(launch.app.engine_profile(&work), Some(restored.profile));
    assert!(restored.held);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        !launch.engine.holds_navigations(restored.profile)
            && app
                .content_blocker()
                .is_some_and(|view| view.stats.ready && view.stats.error.is_none())
    });
    launch
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(home.clone()),
            url: Some(OPENED_LATER.into()),
            frame: None,
        })
        .expect("the default profile's window");
    let opened = launch.request_for(OPENED_LATER);
    assert_eq!(launch.app.engine_profile(&home), Some(opened.profile));
    pump_until(&launch.app, |app| {
        app.poll_parked();
        launch.evaluated_in(FOLLOW, restored.profile) || launch.evaluated_in(FOLLOW, opened.profile)
    });
    assert!(
        !launch.evaluated_in(FOLLOW, opened.profile),
        "the default profile took the secondary profile's settings"
    );
    assert!(launch.evaluated_in(READ, opened.profile));
    pump_until(&launch.app, |app| {
        app.poll_parked();
        launch.evaluated_in("fetch('/assets/assets.json')", opened.profile)
    });
    assert_eq!(
        launch.releases(opened.profile),
        vec![ardia_engine::ProfileCommand::ReleaseNavigationHoldReady]
    );
}

#[test]
fn a_warm_up_that_resumes_a_pending_reload_keeps_the_page_held_until_the_lists_settle() {
    use std::sync::atomic::Ordering;
    let (store, profile) = store_restoring_in("blocker-warm-reload", false);
    let launch = RestoredLaunch::start(store, None);
    launch.reloading.store(true, Ordering::SeqCst);
    let restored = launch.restored_request();
    assert_eq!(launch.app.engine_profile(&profile), Some(restored.profile));
    assert!(restored.held);
    launch.awake.store(true, Ordering::SeqCst);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        launch.evaluated("listsSettled")
    });
    launch.still_held_while_asleep(restored.profile);
    launch.reloading.store(false, Ordering::SeqCst);
    pump_until(&launch.app, |app| {
        app.poll_parked();
        !launch.engine.holds_navigations(restored.profile)
    });
    assert_eq!(
        launch.releases(restored.profile),
        vec![ardia_engine::ProfileCommand::ReleaseNavigationHoldReady]
    );
}
