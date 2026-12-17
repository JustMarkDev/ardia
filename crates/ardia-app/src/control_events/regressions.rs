use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine};
use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::{BrowserState, TabId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{Writer, closed, connected, connected_with, send_line, with_book};
use crate::control_scope::ControlScope;
use crate::coordinator::{AppCoordinator, CoordinatorConfig};

static NEXT: AtomicU64 = AtomicU64::new(7_100_000);

struct Lines(Arc<Mutex<Vec<u8>>>);

impl Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Gated {
    out: Arc<Mutex<Vec<u8>>>,
    gate: Arc<Mutex<()>>,
}

impl Write for Gated {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let _open = self.gate.lock();
        self.out.lock().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

const HOOKS: &str = r#"{"hooks": [
    {"name": "Ask", "on": "tab.opening", "match": ["*://ask.test/*"], "run": ["/bin/cat"]},
    {"name": "Block", "on": "tab.opening", "match": ["*://blocked.test/*"], "cancel": true},
    {"name": "Camera", "on": "permission.requested", "kinds": ["camera"], "run": ["/bin/cat"]}
]}"#;

struct Fixture {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    data: PathBuf,
    buffer: Arc<Mutex<Vec<u8>>>,
    connection: u64,
    hooks: Value,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let hooks: Value = serde_json::from_str(HOOKS).expect("hooks");
        let data = std::env::temp_dir().join(format!(
            "fcli-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(data.join("config")).expect("config dir");
        std::fs::write(data.join("config/hooks.json"), hooks.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            data.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
        let mut session = SessionData::fresh(LoadOptions::default());
        session.settings.cli_control = false;
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            IdGen::with_launch("fcli"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let dyn_engine: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            dyn_engine,
            CoordinatorConfig {
                data_dir: Some(data.clone()),
                scratch: true,
                ..CoordinatorConfig::default()
            },
        );
        app.set_waker(|| {});
        app.start();
        let fixture = Self {
            app,
            engine,
            data,
            buffer: Arc::new(Mutex::new(Vec::new())),
            connection: NEXT.fetch_add(1, Ordering::Relaxed),
            hooks,
        };
        fixture.pump();
        let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(fixture.buffer.clone()))));
        connected(fixture.connection, writer);
        fixture
    }

    fn pump(&self) {
        for _ in 0..12 {
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    fn hold_clock(&self) {
        let now = Instant::now();
        self.app.set_clock(move || now);
    }

    fn subscribe(&self, events: Value) {
        self.app
            .control_subscribe(
                self.connection,
                &json!({"events": events, "hooks": self.hooks["hooks"]}),
            )
            .expect("subscribed");
    }

    fn lines(&self) -> Vec<Value> {
        String::from_utf8_lossy(&self.buffer.lock())
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    fn wait_for(&self, within: Duration, found: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        let until = Instant::now() + within;
        loop {
            self.pump();
            let lines = self.lines();
            if found(&lines) || Instant::now() > until {
                return lines;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn decides(&self) -> Vec<Value> {
        self.lines()
            .into_iter()
            .filter(|l| l.get("decide").is_some() && l.get("event").is_some())
            .collect()
    }

    fn active_tab(&self) -> TabId {
        let state = self.app.store().snapshot();
        let window = state.window_order[0].clone();
        state.active_tab(window.as_str()).expect("a tab").id.clone()
    }

    fn settings(&self, patch: SettingsPatch) {
        self.app
            .dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .expect("settings");
        self.pump();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        closed(self.connection);
        let _ = std::fs::remove_dir_all(&self.data);
    }
}

#[test]
#[cfg(unix)]
fn turning_program_control_off_retires_subscriptions_responders_and_holds() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s2");
    f.engine.set_service_handler("ac_cli_control", |_, args| {
        let on = args.get("on").and_then(Value::as_bool).unwrap_or(false);
        Ok(json!({ "state": if on { "on" } else { "off" }, "connections": 0 }))
    });
    f.settings(SettingsPatch::new().set("cliControl", true));
    f.app.sync_control_server();
    f.pump();
    assert!(
        f.app.program_control_on(),
        "control stays on while its server runs"
    );
    let (stream, _program) = std::os::unix::net::UnixStream::pair().expect("pair");
    let stop = AtomicBool::new(false);
    f.app
        .admit_control_peer(f.connection, &stream, &stop)
        .expect("admitted");
    f.subscribe(json!(["*"]));
    let tab = f.active_tab();
    f.app
        .control_tabs_method(
            f.connection,
            "tabs.hold",
            &json!({"session": "s2", "tabs": [tab.as_str()], "seconds": 300}),
        )
        .expect("held");
    let loaded = f.app.loaded_hooks();
    let ask = loaded.iter().find(|h| h.name == "Ask").expect("ask hook");
    assert!(crate::control_decide::serving_connection(ask).is_some());
    assert!(crate::control_tabs::held_by_cli(&tab));
    assert!(with_book(|book| book.subs.contains_key(&f.connection)));
    f.app.stop_program_control_now();
    assert!(
        !with_book(|book| book.subs.contains_key(&f.connection)),
        "no subscription outlives Program Control"
    );
    assert!(crate::control_decide::serving_connection(ask).is_none());
    assert!(!crate::control_tabs::held_by_cli(&tab));
    let refused = f
        .app
        .answer_control_from(f.connection, "subscribe", &json!({"events": ["*"]}))
        .expect_err("control is off");
    assert_eq!(refused.code, "failed");
    f.app.control_closed(f.connection);
}

#[test]
fn starting_a_coordinator_with_control_off_leaves_other_programs_alone() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s2-start");
    f.subscribe(json!(["*"]));
    let other = Fixture::new("s2-other");
    other.app.sync_control_server();
    other.pump();
    assert!(with_book(|book| book.subs.contains_key(&f.connection)));
}

#[test]
fn a_closed_connection_drops_the_lines_still_queued_for_it() {
    let _scope = ControlScope::isolated();
    let connection = NEXT.fetch_add(1, Ordering::Relaxed);
    let out = Arc::new(Mutex::new(Vec::new()));
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock();
    let writer: Writer = Arc::new(Mutex::new(Box::new(Gated {
        out: out.clone(),
        gate: gate.clone(),
    })));
    connected(connection, writer);
    assert!(send_line(connection, "first".into()));
    std::thread::sleep(Duration::from_millis(50));
    assert!(send_line(connection, "second".into()));
    assert!(send_line(connection, "third".into()));
    closed(connection);
    drop(held);
    std::thread::sleep(Duration::from_millis(200));
    let written = String::from_utf8_lossy(&out.lock()).into_owned();
    assert!(!written.contains("second"), "{written:?}");
    assert!(!written.contains("third"), "{written:?}");
}

#[test]
fn a_connection_whose_grant_lapsed_gets_no_more_lines() {
    let _scope = ControlScope::isolated();
    let connection = NEXT.fetch_add(1, Ordering::Relaxed);
    let out = Arc::new(Mutex::new(Vec::new()));
    let granted = Arc::new(AtomicBool::new(true));
    let still = granted.clone();
    let writer: Writer = Arc::new(Mutex::new(Box::new(Lines(out.clone()))));
    connected_with(
        connection,
        writer.clone(),
        Arc::new(move || still.load(Ordering::Acquire)),
    );
    assert!(send_line(connection, "while-approved".into()));
    let until = Instant::now() + Duration::from_secs(2);
    while !String::from_utf8_lossy(&out.lock()).contains("while-approved") && Instant::now() < until
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    granted.store(false, Ordering::Release);
    let _ = send_line(connection, "after-expiry".into());
    assert!(!super::write_permitted(&writer, &|| false, "a-reply"));
    std::thread::sleep(Duration::from_millis(100));
    let written = String::from_utf8_lossy(&out.lock()).into_owned();
    assert!(written.contains("while-approved"));
    assert!(!written.contains("after-expiry"), "{written:?}");
    assert!(!written.contains("a-reply"), "{written:?}");
    closed(connection);
}

#[test]
fn legacy_eval_command_meets_the_run_policy() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s4");
    let before = format!("{:?}", f.app.store().snapshot().settings);
    let refused = f
        .app
        .answer_control(
            "eval_command",
            &json!({"command": "toggleJavaScriptFromAppleEvents"}),
        )
        .expect_err("refused");
    assert_eq!(refused.code, "refused");
    f.pump();
    assert_eq!(format!("{:?}", f.app.store().snapshot().settings), before);
    assert!(
        f.app
            .answer_control("eval_command", &json!({"command": "reload"}))
            .is_ok()
    );
}

fn link_from_active(f: &Fixture) -> (ardia_engine::EngineTabId, TabId) {
    let opener = f.active_tab();
    let state = f.app.store().snapshot();
    let window = state.tab(opener.as_str()).expect("tab").window_id.clone();
    let engine_window = f.app.engine_window(&window).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    let link = f
        .engine
        .simulate_link_tab(engine_window, engine_opener, "background_tab")
        .expect("link tab");
    (link, opener)
}

#[test]
fn a_blank_link_tab_is_listed_once_its_wait_runs_out() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s5");
    let (link, _) = link_from_active(&f);
    f.pump();
    assert!(
        f.app.state_tab(link).is_none(),
        "a blank link waits for its address"
    );
    let until = Instant::now() + Duration::from_secs(3);
    while f.app.state_tab(link).is_none() && Instant::now() < until {
        f.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        f.app.state_tab(link).is_some(),
        "a link tab that stays blank still shows up"
    );
}

#[test]
fn a_held_link_keeps_its_first_navigation() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s7");
    f.subscribe(json!(["tab.navigated"]));
    let (link, _) = link_from_active(&f);
    f.pump();
    f.engine
        .set_page(link, "https://example.com/first", false)
        .expect("page");
    f.engine.emit(EngineEvent::DocumentCommitted { tab: link });
    let lines = f.wait_for(Duration::from_secs(3), |lines| {
        lines.iter().any(|l| {
            l["event"] == "tab.navigated" && l["data"]["url"] == "https://example.com/first"
        })
    });
    let state_tab = f.app.state_tab(link).expect("listed");
    let navigated: Vec<&Value> = lines
        .iter()
        .filter(|l| l["event"] == "tab.navigated")
        .collect();
    assert_eq!(navigated.len(), 1, "{lines:?}");
    assert_eq!(navigated[0]["data"]["tabId"], json!(state_tab.as_str()));
    assert_eq!(
        navigated[0]["data"]["url"],
        json!("https://example.com/first")
    );
}

#[test]
fn a_newer_typed_navigation_is_never_overwritten_by_an_older_answer() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s9");
    f.hold_clock();
    f.subscribe(json!(["tab.navigated"]));
    let tab = f.active_tab();
    let _ = f.app.dispatch_action(Action::Navigate {
        tab: tab.clone(),
        input: "https://ask.test/older".into(),
    });
    let _ = f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    let asked = f.decides().first().cloned().expect("asked");
    let _ = f.app.dispatch_action(Action::Navigate {
        tab: tab.clone(),
        input: "https://example.com/newer".into(),
    });
    f.pump();
    let _ = crate::control_decide::answer(
        f.connection,
        &json!({"decide": asked["decide"], "answer": null}),
    );
    let _ = f.wait_for(Duration::from_millis(300), |_| false);
    let url = f
        .app
        .store()
        .snapshot()
        .tab(tab.as_str())
        .map(|t| t.url.clone())
        .unwrap_or_default();
    assert!(!url.contains("ask.test"), "{url}");
}

#[test]
fn a_decide_request_that_cannot_be_sent_settles_at_once() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s10");
    f.subscribe(json!([]));
    let hook = f
        .app
        .loaded_hooks()
        .into_iter()
        .find(|h| h.name == "Ask")
        .expect("ask hook");
    closed(f.connection);
    let raws = f.hooks["hooks"].clone();
    crate::control_decide::serve_hooks(f.connection, Some(&raws), &f.app.loaded_hooks())
        .expect("served");
    assert!(
        crate::control_decide::request(
            &f.app.clock(),
            &hook,
            "tab.opening",
            json!({"url": "https://ask.test/"})
        )
        .is_none(),
        "nobody can hear it, so Ardia uses its default now"
    );
    crate::control_decide::drop_responder(f.connection);
}

#[test]
fn an_event_overflow_never_asks_a_permission_hook_twice_for_one_request() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s31");
    f.hold_clock();
    f.subscribe(json!([]));
    let tab = f.active_tab();
    let page = f.app.engine_tab(&tab).expect("a page");
    f.engine.emit(EngineEvent::PermissionRequested {
        tab: Some(page),
        request: ardia_engine::PermissionRequest {
            id: "cam-1".into(),
            origin: "https://cam.test".into(),
            permissions: vec!["camera".into()],
            ..Default::default()
        },
    });
    f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    assert_eq!(f.decides().len(), 1, "the hook is asked once");
    let shown = || {
        f.app
            .site_page_for(&tab)
            .and_then(|page| page.permission)
            .is_some()
    };
    let overflow = || {
        for n in 0..(ardia_engine::DEFAULT_EVENT_CAPACITY as u64 * 4 + 1) {
            f.engine.emit(EngineEvent::TabWillClose {
                tab: ardia_engine::EngineTabId::from_raw(20_000_000 + n).expect("an id"),
            });
        }
        f.wait_for(Duration::from_secs(1), |_| f.decides().len() > 1);
    };
    overflow();
    assert_eq!(
        f.decides().len(),
        1,
        "asked again while the hook still decides"
    );
    let asked = f.decides()[0]["decide"].clone();
    crate::control_decide::answer(f.connection, &json!({"decide": asked, "answer": null}))
        .expect("answered");
    f.wait_for(Duration::from_secs(3), |_| shown());
    assert!(shown(), "the hook's Ask shows the prompt");
    overflow();
    assert_eq!(f.decides().len(), 1, "asked again after the hook answered");
    assert!(shown(), "the prompt survives the overflow");
}

#[test]
fn a_custom_home_page_in_a_new_window_meets_tab_opening() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s14");
    f.subscribe(json!([]));
    f.settings(SettingsPatch::new().set("newTabUrl", "https://blocked.test/home"));
    let home = ardia_state::new_tab_home::home_url(&f.app.store().snapshot().settings)
        .expect("a home page");
    assert!(home.contains("blocked.test"));
    let opened = f
        .app
        .dispatch_action(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: Some(home),
            frame: None,
        })
        .expect("opened");
    f.pump();
    let state = f.app.store().snapshot();
    let window = opened.window.expect("a window still opens");
    let first = state
        .window(window.as_str())
        .and_then(|w| w.tab_ids.first().cloned())
        .expect("a first tab");
    let url = state
        .tab(first.as_str())
        .map(|t| t.url.clone())
        .unwrap_or_default();
    assert!(!url.contains("blocked.test"), "{url}");
}

#[test]
fn a_container_window_keeps_the_tab_opening_gate_on_its_first_page() {
    let _scope = ControlScope::isolated();
    let _quiet = crate::telemetry::test_client::quiet_unless_counting();
    let f = Fixture::new("container-gate");
    f.subscribe(json!([]));
    f.settings(SettingsPatch::new().set("newTabUrl", "https://blocked.test/home"));
    let home = ardia_state::new_tab_home::home_url(&f.app.store().snapshot().settings)
        .expect("a home page");
    let opened = f
        .app
        .answer_control(
            "windows.create",
            &json!({ "url": home, "container": "Work" }),
        )
        .expect("a window still opens");
    f.pump();
    let state = f.app.store().snapshot();
    let window = opened["id"].as_str().expect("an id");
    let first = state
        .window(window)
        .and_then(|w| w.tab_ids.first().cloned())
        .and_then(|tab| state.tab(tab.as_str()).cloned())
        .expect("a first tab");
    assert!(!first.url.contains("blocked.test"), "{}", first.url);
    assert!(
        first
            .container_id
            .as_ref()
            .is_some_and(|c| c.as_str().ends_with("-work")),
        "{:?}",
        first.container_id
    );
}

#[test]
fn a_container_window_asks_tab_opening_as_a_new_window_s_home_page_does() {
    let _scope = ControlScope::isolated();
    let _quiet = crate::telemetry::test_client::quiet_unless_counting();
    let f = Fixture::new("container-ask");
    f.hold_clock();
    f.subscribe(json!([]));
    f.settings(SettingsPatch::new().set("newTabUrl", "https://ask.test/home"));
    let home = ardia_state::new_tab_home::home_url(&f.app.store().snapshot().settings)
        .expect("a home page");
    let opened = f
        .app
        .answer_control(
            "windows.create",
            &json!({ "url": home, "container": "Work" }),
        )
        .expect("a window opens while the hook decides");
    let _ = f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    let asked = f.decides().first().cloned().expect("asked");
    assert_eq!(asked["event"], "tab.opening", "{asked}");
    assert_eq!(asked["data"]["via"], "newTab", "{asked}");
    assert!(asked["data"]["windowId"].is_null(), "{asked}");
    assert!(asked["data"]["tabId"].is_null(), "{asked}");
    crate::control_decide::answer(
        f.connection,
        &json!({"decide": asked["decide"], "answer": {"cancel": true}}),
    )
    .expect("answered");
    f.pump();
    let state = f.app.store().snapshot();
    let first = state
        .window(opened["id"].as_str().expect("an id"))
        .and_then(|w| w.tab_ids.first().cloned())
        .and_then(|tab| state.tab(tab.as_str()).cloned())
        .expect("a first tab");
    assert!(!first.url.contains("ask.test"), "{}", first.url);
    assert!(first.container_id.is_some(), "the tab keeps its container");
}

fn share_a_group(f: &Fixture) -> (ardia_state::GroupId, TabId) {
    let store = f.app.store();
    let state = store.snapshot();
    let window = state.window_order[0].clone();
    let (next, group) =
        crate::shared_folders::with_shared_group(&state, &window, "Team", store.ids(), 1)
            .expect("a shared group");
    store.replace(next);
    let member = store.snapshot().groups[&group].tab_ids[0].clone();
    let until = Instant::now() + Duration::from_secs(5);
    let folders = loop {
        f.pump();
        if let Some(installed) = crate::sync_engine::ui_bridge::shared_folders(&f.app) {
            break installed;
        }
        assert!(
            Instant::now() < until,
            "sync never started its shared folders"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let key = store.snapshot().groups[&group].pin_key().to_owned();
    let place = f.data.join("Team");
    std::fs::create_dir_all(&place).expect("folder");
    folders.bind(
        &ardia_state::ProfileId::new(state.windows[&window].profile_id.as_str()),
        &key,
        &place.to_string_lossy(),
        None,
    );
    (group, member)
}

#[test]
fn closing_a_shared_folder_tab_or_group_from_the_ardia_command_is_refused() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s13");
    f.settings(SettingsPatch::new().set("cliControl", true));
    let (group, member) = share_a_group(&f);
    f.app
        .dispatch_action(Action::ActivateTab {
            tab: member.clone(),
        })
        .expect("active");
    f.pump();
    let window = f.app.store().snapshot().tabs[&member].window_id.clone();
    for params in [
        json!({"command": "closeTab", "tab": member.as_str()}),
        json!({"command": "closeTabGroup", "window": window.as_str()}),
    ] {
        let refused = f.app.answer_control("run", &params).expect_err("refused");
        assert_eq!(refused.code, "refused", "{params}");
        assert!(
            refused.message.contains("shared folder"),
            "{}",
            refused.message
        );
    }
    let refused = f
        .app
        .answer_control("eval_command", &json!({"command": "closeTabGroup"}))
        .expect_err("eval_command meets the same guard");
    assert_eq!(refused.code, "refused");
    f.pump();
    let state = f.app.store().snapshot();
    assert!(state.tab(member.as_str()).is_some());
    assert!(state.groups.contains_key(&group));
}

mod app_link_openings;
mod home_openings;

#[test]
fn a_blank_first_commit_keeps_a_link_tab_waiting_for_its_address() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s20");
    let (link, _) = link_from_active(&f);
    f.pump();
    f.engine.emit(EngineEvent::DocumentCommitted { tab: link });
    f.pump();
    assert!(
        f.app.state_tab(link).is_none(),
        "the blank document isn't the link's address"
    );
    f.engine
        .set_page(link, "https://example.com/landed", false)
        .expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: "https://example.com/landed".into(),
    });
    f.pump();
    let listed = f
        .app
        .state_tab(link)
        .expect("listed once it has an address");
    let url = f
        .app
        .store()
        .snapshot()
        .tab(listed.as_str())
        .map(|t| t.url.clone())
        .unwrap_or_default();
    assert_eq!(url, "https://example.com/landed");
}

#[test]
fn commits_before_a_held_link_is_listed_keep_their_own_address() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s7b");
    f.hold_clock();
    f.subscribe(json!(["tab.navigated"]));
    let (link, _) = link_from_active(&f);
    f.pump();
    f.engine
        .set_page(link, "https://ask.test/first", false)
        .expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: "https://ask.test/first".into(),
    });
    let _ = f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    let asked = f.decides().first().cloned().expect("asked");
    f.engine.emit(EngineEvent::DocumentCommitted { tab: link });
    f.pump();
    f.engine
        .set_page(link, "https://example.com/second", false)
        .expect("page");
    f.engine.emit(EngineEvent::DocumentCommitted { tab: link });
    f.pump();
    assert!(
        f.app.state_tab(link).is_none(),
        "still waiting for its answer"
    );
    crate::control_decide::answer(
        f.connection,
        &json!({"decide": asked["decide"], "answer": null}),
    )
    .expect("answered");
    let lines = f.wait_for(Duration::from_secs(3), |lines| {
        lines
            .iter()
            .filter(|l| l["event"] == "tab.navigated")
            .count()
            >= 2
    });
    let urls: Vec<&Value> = lines
        .iter()
        .filter(|l| l["event"] == "tab.navigated")
        .map(|l| &l["data"]["url"])
        .collect();
    assert_eq!(
        urls,
        vec![
            &json!("https://ask.test/first"),
            &json!("https://example.com/second")
        ],
        "{lines:?}"
    );
}

#[test]
fn a_link_little_ardia_opens_in_place_skips_tab_opening_like_the_old_app() {
    let _scope = ControlScope::isolated();
    let f = Fixture::new("s8");
    f.subscribe(json!([]));
    f.settings(SettingsPatch::new().set("littleArdiaOpensNewTabLinks", true));
    let opened = f
        .app
        .dispatch_action(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::LittleArdia,
            profile: None,
            url: Some("https://example.com/".into()),
            frame: None,
        })
        .expect("little");
    f.pump();
    let window = opened.window.expect("window");
    let opener = opened.tab.expect("tab");
    let engine_window = f.app.engine_window(&window).expect("engine window");
    let engine_opener = f.app.engine_tab(&opener).expect("engine tab");
    let link = f
        .engine
        .simulate_link_tab(engine_window, engine_opener, "foreground_tab")
        .expect("link tab");
    f.pump();
    crate::peek_links::note_mouse_up(0, Instant::now());
    f.engine
        .simulate_page_message(
            engine_opener,
            "newTabLink",
            &json!({ "url": "https://ask.test/inplace" }).to_string(),
            "",
            true,
        )
        .expect("the page notes the clicked link");
    f.engine
        .set_page(link, "https://ask.test/inplace", false)
        .expect("page");
    f.engine.emit(EngineEvent::UrlChanged {
        tab: link,
        url: "https://ask.test/inplace".into(),
    });
    let lines = f.wait_for(Duration::from_millis(400), |_| !f.decides().is_empty());
    assert!(
        f.decides().is_empty(),
        "an in-place link isn't a new tab: {lines:?}"
    );
    assert!(f.app.state_tab(link).is_none());
}

fn away_tile(f: &Fixture, home: &str, current: &str) -> TabId {
    f.hold_clock();
    let window = f.app.store().snapshot().window_order[0].clone();
    let tile = f
        .app
        .dispatch_action(Action::NewTab {
            window,
            tab: ardia_state::NewTab {
                pin: Some(ardia_state::model::TabPin::TILE),
                pinned_url: Some(home.into()),
                url: Some(current.into()),
                ..Default::default()
            },
        })
        .expect("create tile")
        .tab
        .expect("tile");
    f.pump();
    f.subscribe(json!([]));
    tile
}

#[test]
fn top_app_popout_honors_a_rewritten_destination() {
    use ardia_ui::UiHost;

    let _scope = ControlScope::isolated();
    let f = Fixture::new("top-app-rewrite");
    let home = "https://ask.test/home";
    let tile = away_tile(&f, home, "https://ask.test/album");
    let target = "https://ask.test/other";
    f.app
        .pop_out_top_app(f.app.store().snapshot().tabs[&tile].clone());
    f.wait_for(Duration::from_secs(3), |_| !f.decides().is_empty());
    crate::control_decide::answer(
        f.connection,
        &json!({"decide": f.decides()[0]["decide"], "answer": {"url": target}}),
    )
    .expect("answer");
    f.pump();
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs[&f.active_tab()].url, target);
    assert_eq!(state.tabs[&tile].page.navigation(), Some(home));
    assert_eq!(f.decides().len(), 1);
}

#[test]
fn top_app_popout_asks_once_even_when_the_hook_matches_both_urls() {
    use ardia_engine::TabCommand;
    use ardia_engine::mock::MockCall;
    use ardia_ui::UiHost;

    let _scope = ControlScope::isolated();
    let f = Fixture::new("top-app-popout");
    let home = "https://ask.test/home";
    let current = "https://ask.test/album";
    let tile = away_tile(&f, home, current);
    let start = f.app.store().snapshot();
    let source = &start.tabs[&tile];
    let page = f.app.engine_tab(&tile).expect("live page");
    f.engine.take_calls();
    assert_eq!(source.url, current);
    let still_away = || {
        let state = f.app.store().snapshot();
        assert_eq!(state.tabs[&tile].url, current);
        assert_eq!(
            state.tabs[&tile].page.navigation_seq(),
            source.page.navigation_seq()
        );
    };
    for (i, cancel) in [true, false].into_iter().enumerate() {
        f.app.pop_out_top_app(source.clone());
        f.wait_for(Duration::from_secs(3), |_| f.decides().len() > i);
        let asked = &f.decides()[i];
        assert_eq!(asked["event"], "tab.opening");
        assert_eq!(asked["data"]["url"], current);
        still_away();
        assert_eq!(f.app.store().snapshot().tabs.len(), start.tabs.len());
        crate::control_decide::answer(
            f.connection,
            &json!({"decide": asked["decide"], "answer": {"cancel": cancel}}),
        )
        .expect("answer");
        f.pump();
        if cancel {
            still_away();
            assert_eq!(f.app.store().snapshot().tabs.len(), start.tabs.len());
            assert_eq!(f.active_tab(), tile);
        }
    }
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs.len(), start.tabs.len() + 1);
    let opened = state
        .active_tab(source.window_id.as_str())
        .expect("foreground tab");
    assert_eq!(opened.url, current);
    assert!(!opened.is_pinned());
    assert_eq!(opened.id, tile);
    assert_eq!(f.app.engine_tab(&opened.id), Some(page));
    assert_eq!(opened.page.navigation_seq(), source.page.navigation_seq());
    assert!(!f.engine.calls().iter().any(|call| matches!(
        call,
        MockCall::Tab(
            id,
            TabCommand::LoadUrl { .. }
                | TabCommand::Reload
                | TabCommand::ReloadIgnoringCache
        ) if *id == page
    )));
    let reset = state
        .tabs
        .values()
        .find(|t| t.pinned_url.as_deref() == Some(home))
        .expect("reset tile");
    assert_eq!(reset.page.navigation(), Some(home));
    let replacement = f.app.engine_tab(&reset.id).expect("new home page");
    assert_ne!(replacement, page);
    assert_eq!(f.engine.tab_info(replacement).unwrap().url, home);
    assert_eq!(f.decides().len(), 2, "one decision per pop-out attempt");
}

#[test]
fn deferred_pinned_new_tab_cancel_removes_placeholder_and_preserves_edited() {
    use ardia_state::model::TabPin;
    use ardia_state::windows::WindowKind;
    use ardia_state::{NewTab, WindowId};
    use ardia_ui::UiHost;

    let _scope = ControlScope::isolated();
    let f = Fixture::new("pinned-cancel");
    f.hold_clock();
    f.subscribe(json!([]));
    let window_a = f.app.store().snapshot().window_order[0].clone();
    let window_b = f
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("second window")
        .window
        .expect("window id");
    f.pump();
    let open_pin = |window: &WindowId, url: &str| {
        f.app
            .dispatch_new_tab(
                window.clone(),
                NewTab {
                    url: Some(url.into()),
                    pin: Some(TabPin::TILE),
                    background: true,
                    ..Default::default()
                },
            )
            .expect("placeholder")
    };
    let settle = |idx: usize, reply: Value| {
        f.wait_for(Duration::from_secs(3), |_| f.decides().len() > idx);
        crate::control_decide::answer(
            f.connection,
            &json!({"decide": f.decides()[idx]["decide"], "answer": reply}),
        )
        .expect("answer");
        f.pump();
    };
    let mirror_in = |window: &WindowId, key: &TabId| {
        let state = f.app.store().snapshot();
        state.windows[window]
            .tab_ids
            .iter()
            .find(|id| state.tabs[*id].pin_key() == key.as_str())
            .cloned()
            .expect("mirrored placeholder")
    };

    let first = open_pin(&window_a, "https://ask.test/mail");
    assert!(first.is_pending());
    let mirror_first = mirror_in(&window_b, &first.tab);
    assert_eq!(f.app.store().snapshot().tabs[&first.tab].url, "");
    settle(0, json!({"cancel": true}));
    assert!(!first.is_pending());
    let state = f.app.store().snapshot();
    assert!(!state.tabs.contains_key(&first.tab) && !state.tabs.contains_key(&mirror_first));

    let second = open_pin(&window_a, "https://ask.test/mail");
    assert!(second.is_pending());
    let mirror_second = mirror_in(&window_b, &second.tab);
    f.wait_for(Duration::from_secs(3), |_| f.decides().len() == 2);
    f.app
        .dispatch_action(Action::CloseWindow { window: window_a })
        .expect("close first window");
    f.pump();
    assert!(f.app.store().snapshot().tabs.contains_key(&mirror_second));
    settle(1, json!({"cancel": true}));
    assert!(!second.is_pending());
    assert!(!f.app.store().snapshot().tabs.contains_key(&mirror_second));

    let third = open_pin(&window_b, "https://ask.test/mail");
    assert!(third.is_pending());
    settle(2, Value::Null);
    assert!(!third.is_pending());
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs[&third.tab].pin, Some(TabPin::TILE));
    assert_eq!(
        state.tabs[&third.tab].pinned_url.as_deref(),
        Some("https://ask.test/mail")
    );

    for (idx, (name, reply)) in [
        ("Keep Me", json!({"cancel": true})),
        ("Keep Allow", Value::Null),
    ]
    .into_iter()
    .enumerate()
    {
        let edited = open_pin(&window_b, "https://ask.test/edited");
        assert!(edited.is_pending());
        f.wait_for(Duration::from_secs(3), |_| f.decides().len() > 3 + idx);
        f.app
            .dispatch_action(Action::RenameTab {
                tab: edited.tab.clone(),
                title: Some(name.into()),
            })
            .expect("rename");
        f.pump();
        assert!(edited.is_pending());
        settle(3 + idx, reply);
        assert!(!edited.is_pending());
        let state = f.app.store().snapshot();
        assert_eq!(state.tabs[&edited.tab].pin, Some(TabPin::TILE));
        assert_eq!(state.tabs[&edited.tab].url, "");
        assert_eq!(state.tabs[&edited.tab].custom_title.as_deref(), Some(name));
    }
}

#[test]
fn an_older_pin_cancel_keeps_a_placeholder_with_a_newer_typed_opening() {
    use ardia_state::NewTab;
    use ardia_state::model::TabPin;
    use ardia_ui::UiHost;

    let _scope = ControlScope::isolated();
    let f = Fixture::new("pinned-typed-wait");
    f.hold_clock();
    f.subscribe(json!([]));
    let window = f.app.store().snapshot().window_order[0].clone();
    let opened = f
        .app
        .dispatch_new_tab(
            window,
            NewTab {
                url: Some("https://ask.test/mail".into()),
                pin: Some(TabPin::TILE),
                background: true,
                ..Default::default()
            },
        )
        .expect("placeholder");
    f.wait_for(Duration::from_secs(3), |_| f.decides().len() == 1);
    f.app
        .dispatch_action(Action::Navigate {
            tab: opened.tab.clone(),
            input: "https://ask.test/typed".into(),
        })
        .expect("typed");
    f.wait_for(Duration::from_secs(3), |_| f.decides().len() == 2);
    assert_eq!(f.decides()[1]["data"]["via"], "typed");
    assert!(crate::control_decide::typed_opening_waits(&opened.tab));
    crate::control_decide::answer(
        f.connection,
        &json!({"decide": f.decides()[0]["decide"], "answer": {"cancel": true}}),
    )
    .expect("cancel");
    f.pump();
    assert!(f.app.store().snapshot().tabs.contains_key(&opened.tab));
}

#[test]
fn deferred_control_open_with_pin_or_group_settles_on_allow_and_cancel() {
    use ardia_state::model::TabPin;

    let _scope = ControlScope::isolated();
    let f = Fixture::new("control-open-placed");
    f.hold_clock();
    f.subscribe(json!([]));
    let window = f.app.store().snapshot().window_order[0].clone();
    let anchor = f.app.store().snapshot().windows[&window].tab_ids[0].clone();
    let group = f
        .app
        .dispatch_action(Action::CreateGroup {
            tabs: vec![anchor],
            name: "Work".into(),
        })
        .expect("group")
        .group
        .expect("group id");
    f.pump();
    let open = |url: &str| {
        f.app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some(url.into()),
                    background: true,
                    ..Default::default()
                },
            })
            .expect("placeholder")
            .tab
            .expect("tab id")
    };
    let settle = |idx: usize, reply: Value| {
        f.wait_for(Duration::from_secs(3), |_| f.decides().len() > idx);
        crate::control_decide::answer(
            f.connection,
            &json!({"decide": f.decides()[idx]["decide"], "answer": reply}),
        )
        .expect("answer");
        f.pump();
    };

    let pin_allow = open("https://ask.test/row-allow");
    f.app
        .dispatch_action(Action::PinTabs {
            tabs: vec![pin_allow.clone()],
            pin: Some(TabPin::Row),
        })
        .expect("pin row");
    settle(0, Value::Null);
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs[&pin_allow].pin, Some(TabPin::Row));
    assert_eq!(
        state.tabs[&pin_allow].pinned_url.as_deref(),
        Some("https://ask.test/row-allow")
    );

    let pin_cancel = open("https://ask.test/row-cancel");
    f.app
        .dispatch_action(Action::PinTabs {
            tabs: vec![pin_cancel.clone()],
            pin: Some(TabPin::Row),
        })
        .expect("pin row");
    settle(1, json!({"cancel": true}));
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs[&pin_cancel].pin, Some(TabPin::Row));
    assert!(ardia_state::tabs::is_blank_address(
        &state.tabs[&pin_cancel].url
    ));

    let group_allow = open("https://ask.test/group-allow");
    f.app
        .dispatch_action(Action::AddToGroup {
            group: group.clone(),
            tabs: vec![group_allow.clone()],
        })
        .expect("add to group");
    settle(2, Value::Null);
    let state = f.app.store().snapshot();
    assert_eq!(state.tabs[&group_allow].url, "https://ask.test/group-allow");
    assert_eq!(
        state.group_of(group_allow.as_str()).map(|g| &g.id),
        Some(&group)
    );

    let group_cancel = open("https://ask.test/group-cancel");
    f.app
        .dispatch_action(Action::AddToGroup {
            group,
            tabs: vec![group_cancel.clone()],
        })
        .expect("add to group");
    settle(3, json!({"cancel": true}));
    assert!(!f.app.store().snapshot().tabs.contains_key(&group_cancel));
}
