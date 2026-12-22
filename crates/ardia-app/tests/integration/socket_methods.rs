use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_app::control_ops::offscreen::CLOSE_AFTER;
use ardia_app::control_peer::Policy;
use ardia_app::control_scope::{ControlScope, Entered};
use ardia_app::hidden_windows::State as HiddenState;
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{
    BrowserEngine, EngineError, EngineEvent, EventBus, MockBrowserEngine, PasswordPrompt,
    PermissionRequest, ServiceEvent,
};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::IdGen;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore, TabId, WindowId};
use serde_json::{Value, json};

use crate::common::{fresh_state, pump};

mod cli_containers_private;
mod tab_clone;

struct Running {
    engine: Arc<MockBrowserEngine>,
    app: Arc<AppCoordinator>,
    path: std::path::PathBuf,
    clock: Arc<std::sync::Mutex<Instant>>,
    paused: Pause,
    server: Option<ardia_app::ipc::socket::ControlServer>,
    _dir: tempfile::TempDir,
    _scope: Entered,
}

#[derive(Clone, Default)]
struct Pause {
    asked: Arc<AtomicBool>,
    holding: Arc<AtomicBool>,
}

impl Pause {
    fn during<R>(&self, run: impl FnOnce() -> R) -> R {
        self.asked.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.holding.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the pump never paused");
            std::thread::yield_now();
        }
        let out = run();
        self.asked.store(false, Ordering::SeqCst);
        while self.holding.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the pump never resumed");
            std::thread::yield_now();
        }
        out
    }
}

fn running() -> Running {
    running_on(MockBrowserEngine::started())
}

fn running_in(config: CoordinatorConfig) -> Running {
    running_with(MockBrowserEngine::started(), config)
}

fn running_on(engine: MockBrowserEngine) -> Running {
    running_with(engine, CoordinatorConfig::default())
}

fn running_with(engine: MockBrowserEngine, config: CoordinatorConfig) -> Running {
    running_seeded(engine, config, fresh_state())
}

fn running_seeded(
    engine: MockBrowserEngine,
    config: CoordinatorConfig,
    state: BrowserState,
) -> Running {
    let scope = ControlScope::isolated();
    let store = Arc::new(BrowserStore::in_memory(state, IdGen::with_launch("sm")));
    let engine = Arc::new(engine);
    let shared: Arc<dyn BrowserEngine> = engine.clone();
    let app = AppCoordinator::new(store, shared, config);
    let clock = Arc::new(std::sync::Mutex::new(Instant::now()));
    let reading = clock.clone();
    app.set_clock(move || *reading.lock().unwrap());
    app.set_hidden_timers(false);
    app.start();
    pump(&app);
    app.set_control_policy(Policy {
        same_user_is_enough: true,
        ..Policy::default()
    });
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("cliControl", true),
        from_sync: false,
    })
    .unwrap();
    pump(&app);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ArdiaControl.sock");
    let server = ardia_app::ipc::socket::ControlServer::start(path.clone(), &app).unwrap();
    Running {
        engine,
        app,
        path,
        clock,
        paused: Pause::default(),
        server: Some(server),
        _dir: dir,
        _scope: scope,
    }
}

impl Running {
    fn advance(&self, by: Duration) -> Instant {
        let mut at = self.clock.lock().unwrap();
        *at += by;
        *at
    }

    fn later(&self) -> Instant {
        self.advance(ardia_app::hidden_windows::LONGEST_RETRY * 2)
    }

    fn idle_tick(&self, by: Duration) {
        let now = self.advance(by);
        self.app.tick_hidden_windows_at(now);
        pump(&self.app);
        self.app.poll_parked();
        pump(&self.app);
    }

    fn main_window(&self) -> WindowId {
        let state = self.app.store().snapshot();
        state
            .window_order
            .iter()
            .find(|id| {
                state
                    .window(id.as_str())
                    .is_some_and(|w| w.kind == WindowKind::Main)
            })
            .cloned()
            .expect("a main window")
    }

    fn open(&self, window: &WindowId, url: &str) -> TabId {
        let outcome = self
            .app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .unwrap();
        pump(&self.app);
        outcome.tab.unwrap()
    }

    fn talk<R: Send + 'static>(&self, script: impl FnOnce(&mut Client) -> R + Send + 'static) -> R {
        let path = self.path.clone();
        let client = std::thread::spawn(move || script(&mut Client::connect(&path)));
        let deadline = Instant::now() + Duration::from_secs(30);
        while !client.is_finished() && Instant::now() < deadline {
            let hold = self.paused.asked.load(Ordering::SeqCst);
            self.paused.holding.store(hold, Ordering::SeqCst);
            if hold {
                std::thread::yield_now();
                continue;
            }
            pump(&self.app);
            self.app.poll_parked();
            std::thread::sleep(Duration::from_millis(2));
        }
        client.join().unwrap()
    }
}

struct Client {
    writer: UnixStream,
    reader: BufReader<UnixStream>,
    id: u64,
    events: Vec<Value>,
}

impl Client {
    fn connect(path: &std::path::Path) -> Self {
        let stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let writer = stream.try_clone().unwrap();
        Client {
            writer,
            reader: BufReader::new(stream),
            id: 0,
            events: Vec::new(),
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let line = json!({ "id": self.id, "method": method, "params": params }).to_string();
        writeln!(self.writer, "{line}").unwrap();
        loop {
            let mut reply = String::new();
            self.reader.read_line(&mut reply).unwrap();
            let parsed: Value = serde_json::from_str(&reply).unwrap();
            if parsed.get("event").is_some() {
                self.events.push(parsed);
                continue;
            }
            assert_eq!(parsed["id"], self.id, "{parsed}");
            return parsed;
        }
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        self.id += 1;
        let line = json!({ "id": self.id, "method": method, "params": params }).to_string();
        writeln!(self.writer, "{line}").unwrap();
        self.id
    }

    fn reply_to(&mut self, id: u64) -> Value {
        loop {
            let mut reply = String::new();
            self.reader.read_line(&mut reply).unwrap();
            let parsed: Value = serde_json::from_str(&reply).unwrap();
            if parsed.get("event").is_some() {
                self.events.push(parsed);
                continue;
            }
            assert_eq!(parsed["id"], id, "{parsed}");
            return parsed;
        }
    }

    fn next_event(&mut self) -> Value {
        if !self.events.is_empty() {
            return self.events.remove(0);
        }
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    }
}

fn error(reply: &Value) -> (String, String) {
    (
        reply["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        reply["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

#[test]
fn windows_methods_answer_like_the_old_socket() {
    let r = running();
    let first = r.main_window();
    let tab = r.open(&first, "https://one.example");
    let first_id = first.to_string();
    let replies = r.talk(move |c| {
        let mut out = Vec::new();
        out.push(c.call("windows.get", json!({ "window": first_id })));
        out.push(c.call(
            "windows.create",
            json!({ "layout": "top", "url": "https://two.example" }),
        ));
        let made = out[1]["result"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        out.push(c.call(
            "windows.setLayout",
            json!({ "window": made, "tabsShown": false }),
        ));
        out.push(c.call("windows.setLayout", json!({ "window": made })));
        out.push(c.call("windows.get", json!({ "window": "nope" })));
        out.push(c.call("windows.get", json!({ "window": 5 })));
        out.push(c.call("windows.get", json!({ "window": first_id, "extra": true })));
        out.push(c.call("windows.create", json!({ "url": "javascript:alert(1)" })));
        out.push(c.call("windows.merge", json!({ "window": first_id })));
        out.push(c.call("windows.focus", json!({ "window": first_id })));
        out.push(c.call(
            "windows.switchProfile",
            json!({ "window": first_id, "profile": "nobody" }),
        ));
        out.push(c.call("littleArdia.toMain", json!({ "window": first_id })));
        out.push(c.call("windows.geometry", json!({ "window": first_id })));
        out.push(c.call("methods", json!({})));
        out
    });
    let row = &replies[0]["result"];
    assert_eq!(row["id"], json!(first.as_str()), "{}", replies[0]);
    assert_eq!(row["kind"], "normal");
    assert_eq!(row["layout"], "sidebar");
    assert_eq!(row["tabsShown"], true);
    assert!(row["tabs"].as_u64().unwrap() >= 1);
    let made = &replies[1]["result"];
    assert_eq!(made["layout"], "top", "{}", replies[1]);
    assert_eq!(made["kind"], "normal");
    assert_eq!(replies[2]["result"]["tabsShown"], false, "{}", replies[2]);
    assert_eq!(
        error(&replies[3]),
        (
            "bad_request".into(),
            "windows.setLayout needs layout or tabsShown.".into()
        )
    );
    assert_eq!(
        error(&replies[4]),
        (
            "no_window".into(),
            "There's no window nope the ardia command can use.".into()
        )
    );
    assert_eq!(
        error(&replies[5]),
        (
            "bad_request".into(),
            "windows.get: window must be a string.".into()
        )
    );
    assert_eq!(
        error(&replies[6]),
        (
            "bad_request".into(),
            "windows.get: This method takes no extra (it takes window).".into()
        )
    );
    assert_eq!(error(&replies[7]).0, "refused", "{}", replies[7]);
    let merged = &replies[8]["result"];
    assert_eq!(merged["id"], json!(first.as_str()));
    let state = r.app.store().snapshot();
    assert_eq!(
        state
            .window_order
            .iter()
            .filter(|w| state
                .window(w.as_str())
                .is_some_and(|w| w.kind == WindowKind::Main && !w.tab_ids.is_empty()))
            .count(),
        1,
        "merge moves every other window's tabs in"
    );
    assert!(
        state
            .tab(tab.as_str())
            .is_some_and(|t| t.window_id == first)
    );
    assert_eq!(replies[9]["result"]["ok"], true);
    assert_eq!(
        error(&replies[10]),
        ("no_window".into(), "There's no profile nobody.".into())
    );
    assert_eq!(
        error(&replies[11]).0,
        "no_window",
        "a main window isn't Little Ardia"
    );
    assert_eq!(
        error(&replies[12]),
        (
            "no_window".into(),
            format!("Window {first} isn't on screen.")
        ),
        "the mock has no native window"
    );
    let listed = replies[13]["result"].as_array().unwrap();
    for name in [
        "windows.get",
        "windows.close",
        "tabs.snapshot",
        "devtools.attach",
        "permissions.prompts",
    ] {
        assert!(
            listed.iter().any(|m| m["name"] == name),
            "methods lists {name}"
        );
    }
}

#[test]
fn a_window_closes_through_the_socket_and_little_ardia_opens_and_moves() {
    let r = running();
    let first = r.main_window();
    let replies = r.talk(move |c| {
        let made = c.call("windows.create", json!({}));
        let id = made["result"]["id"].as_str().unwrap_or_default().to_owned();
        let closed = c.call("windows.close", json!({ "window": id }));
        let little = c.call(
            "littleArdia.open",
            json!({ "url": "https://little.example" }),
        );
        let little_id = little["result"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let moved = c.call("littleArdia.toMain", json!({ "window": little_id }));
        let refused = c.call("littleArdia.close", json!({ "window": id }));
        vec![made, closed, little, moved, refused]
    });
    let made = replies[0]["result"]["id"].as_str().unwrap().to_owned();
    assert_eq!(replies[1]["result"]["ok"], true, "{}", replies[1]);
    assert!(r.app.store().snapshot().window(&made).is_none());
    assert_eq!(replies[2]["result"]["kind"], "little", "{}", replies[2]);
    let moved = &replies[3]["result"];
    assert!(moved["tab"].is_string(), "{}", replies[3]);
    let state = r.app.store().snapshot();
    let landed = moved["window"].as_str().unwrap();
    assert_eq!(state.window(landed).map(|w| w.kind), Some(WindowKind::Main));
    assert_eq!(error(&replies[4]).0, "no_window");
    let _ = first;
}

#[test]
fn missing_tab_services_signal_the_cli_fallback() {
    let r = running();
    let tab = r.open(&r.main_window(), "https://page.example").to_string();
    let replies = r.talk(move |c| {
        [
            c.call(
                "tabs.input",
                json!({ "tab": tab, "action": "click", "x": 3, "y": 4 }),
            ),
            c.call("tabs.diagnostics", json!({ "tab": tab })),
        ]
    });
    let missing = (
        "failed".to_owned(),
        "This Ardia's engine can't do that yet; update Ardia.".to_owned(),
    );
    assert_eq!(replies.each_ref().map(error), [missing.clone(), missing]);
}

#[test]
fn a_failed_click_after_priming_does_not_signal_a_retry() {
    let r = running();
    r.engine.set_service_handler("ac_tab_input", |_, args| {
        if args["prime"] == true {
            Ok(json!({ "painted": true, "token": 9 }))
        } else {
            Err(EngineError::Cancelled)
        }
    });
    let tab = r.open(&r.main_window(), "https://page.example").to_string();
    let reply = r.talk(move |c| {
        c.call(
            "tabs.input",
            json!({ "tab": tab, "action": "click", "x": 3, "y": 4 }),
        )
    });
    assert_eq!(
        error(&reply),
        ("failed".into(), EngineError::Cancelled.to_string())
    );
}

#[test]
fn tab_engine_methods_forward_to_the_engine_with_the_old_arguments() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://page.example");
    r.engine.set_service_handler("ac_cli_snapshot", |_, args| {
        Ok(json!({ "generation": 1, "refs": [], "echo": args }))
    });
    r.engine.set_service_handler("ac_cli_click", |_, _| {
        Ok(json!({ "clicked": true, "point": [1, 2] }))
    });
    r.engine.set_service_handler("ac_tab_diagnostics", |_, _| {
        Ok(json!({
            "nextSeq": 4,
            "clearedBefore": 1,
            "capacity": { "console": 500, "network": 500 },
            "console": [
                { "seq": 1, "time": 5, "level": "error", "message": "Uncaught TypeError: x", "source": "https://page.example/a.js?k=1", "line": 3, "frame": "main" },
                { "seq": 2, "time": 6, "level": "info", "message": "password=hunter2", "source": "", "line": 0, "frame": "sub" }
            ],
            "network": [
                { "seq": 3, "time": 7, "method": "GET", "url": "https://u:p@api.example/v1?token=abc", "status": 500, "type": "fetch", "frame": "main", "failed": true }
            ]
        }))
    });
    r.engine.set_service_handler("ac_tab_input", |_, args| {
        if args.get("prime") == Some(&Value::Bool(true)) {
            Ok(json!({ "painted": true, "token": 9 }))
        } else {
            Ok(json!({ "acked": true, "viewport": { "width": 800, "height": 600 }, "echo": args }))
        }
    });
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call("tabs.snapshot", json!({ "tab": tab_id, "maxRefs": 10, "interactiveOnly": true })),
            c.call("tabs.snapshot", json!({ "tab": tab_id, "maxRefs": 0 })),
            c.call("tabs.click", json!({ "tab": tab_id, "ref": "e1", "x": 1 })),
            c.call("tabs.click", json!({ "tab": tab_id, "x": 1 })),
            c.call("tabs.click", json!({ "tab": tab_id, "ref": "e12", "button": "left" })),
            c.call("tabs.diagnostics", json!({ "tab": tab_id })),
            c.call("tabs.diagnostics", json!({ "tab": tab_id, "onlyErrors": true, "kind": "console" })),
            c.call("tabs.input", json!({ "tab": tab_id, "action": "click", "x": 3, "y": 4, "button": "right" })),
            c.call("tabs.input", json!({ "tab": tab_id, "action": "key", "key": "Enter", "x": 1 })),
            c.call("tabs.input", json!({ "tab": tab_id, "action": "click", "x": 3, "y": 4, "modifiers": ["meta", "shift"] })),
            c.call("tabs.snapshot", json!({ "tab": "missing" })),
            c.call("tabs.screenshot", json!({ "tab": tab_id, "clip": { "x": 0, "y": 0, "width": 0, "height": 5 } })),
        ]
    });
    let shot = &replies[0]["result"];
    assert_eq!(shot["tab"], json!(tab.as_str()), "{}", replies[0]);
    assert_eq!(shot["echo"]["maxRefs"], 10);
    assert_eq!(shot["echo"]["interactiveOnly"], true);
    assert!(
        shot["echo"]["tab"].is_number(),
        "the engine gets its own tab id"
    );
    assert!(shot["echo"]["owner"].as_str().unwrap().starts_with('s'));
    assert_eq!(
        error(&replies[1]),
        (
            "bad_request".into(),
            "tabs.snapshot: maxRefs must be at least 1.".into()
        )
    );
    assert_eq!(
        error(&replies[2]),
        (
            "bad_request".into(),
            "Give a ref, or a point as x and y, not both.".into()
        )
    );
    assert_eq!(error(&replies[3]).0, "bad_request");
    assert_eq!(replies[4]["result"]["clicked"], true, "{}", replies[4]);
    let read = &replies[5]["result"];
    assert_eq!(read["nextSeq"], 4, "{}", replies[5]);
    assert_eq!(read["console"][0]["kind"], "exception");
    assert_eq!(read["console"][0]["source"], "https://page.example/a.js");
    assert_eq!(read["console"][1]["message"], "password=[redacted]");
    assert_eq!(read["network"][0]["url"], "https://api.example/v1");
    assert_eq!(read["network"][0]["failed"], true);
    assert_eq!(read["dropped"], 0);
    let errors = &replies[6]["result"];
    assert_eq!(errors["console"].as_array().unwrap().len(), 1);
    assert_eq!(errors["network"].as_array().unwrap().len(), 0);
    assert_eq!(
        error(&replies[7]),
        (
            "bad_request".into(),
            "tabs.input: button must be one of: left, middle.".into()
        )
    );
    assert_eq!(
        error(&replies[8]),
        (
            "bad_request".into(),
            "key takes key, code, modifiers, not x.".into()
        )
    );
    let typed = &replies[9]["result"];
    assert_eq!(typed["acked"], true, "{}", replies[9]);
    assert_eq!(typed["viewport"]["width"], 800);
    let input_calls: Vec<Value> = r
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. } if name == "ac_tab_input" => Some(args),
            _ => None,
        })
        .collect();
    assert_eq!(input_calls.len(), 2, "primed once, then sent");
    assert_eq!(input_calls[1]["token"], 9);
    assert_eq!(input_calls[1]["modifiers"], json!(["shift", "meta"]));
    assert_eq!(
        error(&replies[10]),
        (
            "no_window".into(),
            "There's no tab missing the ardia command can use.".into()
        )
    );
    assert_eq!(
        error(&replies[11]),
        (
            "bad_request".into(),
            "tabs.screenshot: clip.width must be at least 1.".into()
        )
    );
}

#[test]
fn devtools_sessions_belong_to_their_connection_and_carry_events() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 31, "targetId": "TARGET" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            Ok(json!({ "result": { "echo": args["method"] } }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    r.engine
        .set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let replies = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        let listed = c.call("devtools.sessions", json!({}));
        let sent = c.call("devtools.send", json!({ "session": 31, "method": "Runtime.evaluate", "params": { "expression": "1" } }));
        let bad = c.call("devtools.send", json!({ "session": 31, "method": "not a method" }));
        let batch = c.call("devtools.batch", json!({ "session": 31, "commands": [{ "method": "Page.enable" }, { "method": "DOM.enable", "params": {} }] }));
        let other = c.call("devtools.send", json!({ "session": 99, "method": "Page.enable" }));
        engine.emit(EngineEvent::Service(ServiceEvent {
            topic: "cliDevTools".into(),
            profile: None,
            off_the_record: false,
            payload: json!({ "session": 31, "method": "Page.loadEventFired", "params": { "timestamp": 1 } }),
        }));
        let event = c.next_event();
        let detached = c.call("devtools.detach", json!({ "session": 31 }));
        let after = c.call("devtools.sessions", json!({}));
        vec![attached, listed, sent, bad, batch, other, event, detached, after]
    });
    assert_eq!(
        replies[0]["result"],
        json!({ "session": 31, "targetId": "TARGET", "tab": tab.as_str() }),
        "{}",
        replies[0]
    );
    assert_eq!(
        replies[1]["result"],
        json!([{ "session": 31, "tab": tab.as_str(), "targetId": "TARGET" }])
    );
    assert_eq!(replies[2]["result"]["result"]["echo"], "Runtime.evaluate");
    assert_eq!(
        error(&replies[3]),
        (
            "bad_request".into(),
            "method must be a DevTools method name like Page.navigate.".into()
        )
    );
    assert_eq!(replies[4]["result"]["completed"], 2, "{}", replies[4]);
    assert_eq!(replies[4]["result"]["stopped"], false);
    assert_eq!(
        error(&replies[5]),
        (
            "no_window".into(),
            "There's no DevTools session 99 on this connection.".into()
        )
    );
    assert_eq!(replies[6]["event"], "devtools.event", "{}", replies[6]);
    assert_eq!(replies[6]["data"]["method"], "Page.loadEventFired");
    assert_eq!(replies[6]["data"]["session"], 31);
    assert_eq!(replies[7]["result"]["closed"], true);
    assert_eq!(replies[8]["result"], json!([]));
}

fn small_queue() -> MockBrowserEngine {
    let engine = MockBrowserEngine::with_bus(EventBus::with_capacity(32));
    engine.run_with_args(&[]).expect("the mock starts");
    engine
}

fn service(topic: &str, payload: Value) -> EngineEvent {
    EngineEvent::Service(ServiceEvent {
        topic: topic.into(),
        profile: None,
        off_the_record: false,
        payload,
    })
}

fn engine_said(problem: &str) -> EngineError {
    EngineError::Service {
        service: "ac_cli_devtools_send".into(),
        message: problem.into(),
    }
}

fn bury_behind_a_hard_overflow(engine: &MockBrowserEngine, page: ardia_engine::EngineTabId) {
    for _ in 0..160 {
        engine.emit(EngineEvent::Unresponsive { tab: page });
    }
    for n in 0..320 {
        engine.emit(EngineEvent::PageMessage {
            tab: page,
            message: ardia_engine::PageMessage {
                kind: "notification".into(),
                json: json!({ "id": format!("n{n}") }).to_string(),
                frame_id: "1:1".into(),
                main_frame: true,
                origin: Some("https://inspect.example".into()),
            },
        });
    }
}

fn numbered_sessions(engine: &MockBrowserEngine, first: i64) {
    let next = Arc::new(std::sync::atomic::AtomicI64::new(first));
    engine.set_service_handler("ac_cli_devtools_open", move |_, _| {
        Ok(json!({ "session": next.fetch_add(1, Ordering::SeqCst), "targetId": "TARGET" }))
    });
    engine.set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
}

#[test]
fn a_devtools_session_the_engine_closes_while_its_event_queue_is_full_still_ends() {
    let r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 31);
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (attached, detached, listed) = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        paused.during(|| {
            for n in 0..64 {
                engine.emit(service("page.noise", json!({ "n": n })));
            }
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 31, "closed": "tab-closed" }),
            ));
        });
        let detached = c.next_event();
        (attached, detached, c.call("devtools.sessions", json!({})))
    });
    assert_eq!(attached["result"]["session"], 31, "{attached}");
    assert_eq!(detached["event"], "devtools.detached", "{detached}");
    assert_eq!(
        detached["data"],
        json!({ "session": 31, "reason": "tab-closed" })
    );
    assert_eq!(listed["result"], json!([]), "{listed}");
}

#[test]
fn a_devtools_session_whose_close_was_lost_ends_once_the_engine_says_it_is_gone() {
    let r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    numbered_sessions(&r.engine, 41);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            match (args["session"].as_i64(), args["method"].as_str()) {
                (Some(41), _) => Err(engine_said("no such DevTools session")),
                (_, Some("")) => Err(engine_said("bad method")),
                _ => Ok(json!({ "result": {} })),
            }
        });
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (detached, listed, sent) = r.talk(move |c| {
        c.call("devtools.attach", json!({ "tab": tab_id }));
        c.call("devtools.attach", json!({ "tab": tab_id }));
        paused.during(|| {
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 41, "closed": "tab-closed" }),
            ));
            bury_behind_a_hard_overflow(&engine, page);
        });
        let detached = c.next_event();
        let listed = c.call("devtools.sessions", json!({}));
        let sent = c.call(
            "devtools.send",
            json!({ "session": 42, "method": "Page.enable" }),
        );
        (detached, listed, sent)
    });
    assert_eq!(detached["event"], "devtools.detached", "{detached}");
    assert_eq!(detached["data"], json!({ "session": 41, "reason": "lost" }));
    assert_eq!(
        listed["result"],
        json!([{ "session": 42, "tab": tab.as_str(), "targetId": "TARGET" }]),
        "a session the engine still has stays: {listed}"
    );
    assert!(sent.get("error").is_none(), "{sent}");
}

#[test]
fn a_control_server_ending_elsewhere_leaves_this_ones_devtools_owner_alone() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 31);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, _| Ok(json!({ "result": {} })));
    let tab_id = tab.to_string();
    let (attached, sent) = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        std::thread::spawn(|| drop(running())).join().unwrap();
        let sent = c.call(
            "devtools.send",
            json!({ "session": 31, "method": "Page.enable" }),
        );
        (attached, sent)
    });
    assert_eq!(attached["result"]["session"], 31, "{attached}");
    assert!(sent.get("error").is_none(), "{sent}");
    let owners: Vec<Value> = r
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. }
                if name == "ac_cli_devtools_open" || name == "ac_cli_devtools_send" =>
            {
                Some(args["owner"].clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(owners.len(), 2, "{owners:?}");
    assert_eq!(
        owners[0], owners[1],
        "another server's teardown changed the owner this connection's session was opened under"
    );
}

fn wait_for_call(engine: &MockBrowserEngine, wanted: impl Fn(&str, &Value) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !engine
        .calls()
        .iter()
        .any(|call| matches!(call, MockCall::Service { name, args, .. } if wanted(name, args)))
    {
        assert!(Instant::now() < deadline, "the engine never got the call");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn service_args(engine: &MockBrowserEngine, wanted: &str) -> Vec<Value> {
    engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Service { name, args, .. } if name == wanted => Some(args),
            _ => None,
        })
        .collect()
}

#[test]
fn a_devtools_session_the_engine_closes_before_its_attach_answers_is_never_listed() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 51);
    r.engine.gate().hold_services(&["ac_cli_devtools_open"]);
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let path = r.path.clone();
    let (attached, listed) = r.talk(move |c| {
        let attaching = c.send("devtools.attach", json!({ "tab": tab_id }));
        let deadline = Instant::now() + Duration::from_secs(10);
        while engine.gate().held().is_empty() {
            assert!(
                Instant::now() < deadline,
                "the open never reached the engine"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        engine.emit(service(
            "cliDevTools",
            json!({ "session": 51, "closed": "tab-closed" }),
        ));
        Client::connect(&path).call("devtools.sessions", json!({}));
        engine.gate().stop_holding();
        engine.gate().release_all();
        let attached = c.reply_to(attaching);
        (attached, c.call("devtools.sessions", json!({})))
    });
    assert_eq!(
        error(&attached),
        (
            "failed".into(),
            format!("The DevTools session on tab {tab} ended as it opened.")
        ),
        "{attached}"
    );
    assert_eq!(listed["result"], json!([]), "{listed}");
}

#[test]
fn a_control_server_stopping_cancels_its_sessions_under_the_owner_they_were_opened_with() {
    let mut r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    numbered_sessions(&r.engine, 61);
    let path = r.path.clone();
    let tab_id = tab.to_string();
    let (opened, attached) = std::sync::mpsc::channel();
    let client = std::thread::spawn(move || {
        let mut client = Client::connect(&path);
        opened
            .send(client.call("devtools.attach", json!({ "tab": tab_id })))
            .unwrap();
        let mut rest = String::new();
        while client.reader.read_line(&mut rest).is_ok_and(|n| n > 0) {
            rest.clear();
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let reply = loop {
        pump(&r.app);
        r.app.poll_parked();
        if let Ok(reply) = attached.try_recv() {
            break reply;
        }
        assert!(Instant::now() < deadline, "the attach never answered");
        std::thread::sleep(Duration::from_millis(2));
    };
    assert_eq!(reply["result"]["session"], 61, "{reply}");
    drop(r.server.take());
    client.join().unwrap();
    assert!(
        wait_pumping(
            &r,
            || !service_args(&r.engine, "ac_cli_cancel").is_empty(),
            Duration::from_secs(10)
        ),
        "the closed connection cancels its engine work"
    );
    let opened_as = service_args(&r.engine, "ac_cli_devtools_open")[0]["owner"].clone();
    let cancelled_as = service_args(&r.engine, "ac_cli_cancel")[0]["owner"].clone();
    assert_eq!(
        cancelled_as, opened_as,
        "the engine is told to end the sessions of the owner that opened them"
    );
}

#[test]
fn the_control_pill_catches_up_when_the_engine_dropped_its_last_status() {
    let engine = small_queue();
    engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let r = running_on(engine);
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    let host: &dyn ardia_ui::UiHost = r.app.as_ref();
    control_status(&r, 1);
    assert_eq!(
        host.program_control_note().as_deref(),
        Some("Connected now: 1 session.")
    );
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 0 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    assert!(
        wait_pumping(
            &r,
            || host.program_control_note().as_deref() == Some("On. Nothing is connected."),
            Duration::from_secs(5)
        ),
        "the pill still says {:?}",
        host.program_control_note()
    );
}

fn held_service(engine: &MockBrowserEngine, name: &str) -> Option<u64> {
    engine
        .gate()
        .held()
        .into_iter()
        .find(|held| held.kind.service_name() == Some(name))
        .map(|held| held.id)
}

#[test]
fn an_attach_that_outlives_its_control_server_never_lists_its_session() {
    let mut r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    numbered_sessions(&r.engine, 71);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, _| {
            Err(engine_said("bad method"))
        });
    r.engine
        .gate()
        .hold_services(&["ac_cli_devtools_open", "ac_cli_devtools_send"]);
    let path = r.path.clone();
    let tab_id = tab.to_string();
    let client = std::thread::spawn(move || {
        let mut client = Client::connect(&path);
        client.send("devtools.attach", json!({ "tab": tab_id }));
        let mut rest = String::new();
        while client.reader.read_line(&mut rest).is_ok_and(|n| n > 0) {
            rest.clear();
        }
    });
    assert!(wait_pumping(
        &r,
        || held_service(&r.engine, "ac_cli_devtools_open").is_some(),
        Duration::from_secs(10)
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    pump(&r.app);
    pump(&r.app);
    let open = held_service(&r.engine, "ac_cli_devtools_open").expect("the open is held");
    r.engine.gate().release(open);
    assert!(
        wait_pumping(
            &r,
            || held_service(&r.engine, "ac_cli_devtools_send").is_some(),
            Duration::from_secs(10)
        ),
        "an attach that spans a lost batch asks the engine whether its session still exists"
    );
    drop(r.server.take());
    client.join().unwrap();
    r.engine.gate().stop_holding();
    r.engine.gate().release_all();
    assert!(wait_pumping(
        &r,
        || !service_args(&r.engine, "ac_cli_devtools_close").is_empty(),
        Duration::from_secs(10)
    ));
    assert_eq!(
        ardia_app::control_ops::devtools::live_sessions(),
        0,
        "a session that answered after its server stopped is closed, not listed"
    );
}

#[test]
fn an_inspection_session_whose_close_was_lost_is_opened_again_for_the_next_logpoint() {
    let r = running_on(small_queue());
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    numbered_sessions(&r.engine, 77);
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            match (args["session"].as_i64(), args["method"].as_str()) {
                (Some(77), Some("")) => Err(engine_said("no such DevTools session")),
                (_, Some("")) => Err(engine_said("bad method")),
                (_, Some("Debugger.setBreakpointByUrl")) => {
                    Ok(json!({ "result": { "breakpointId": "bp" } }))
                }
                _ => Ok(json!({ "result": {} })),
            }
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    let tab_id = tab.to_string();
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (first, listed, second) = r.talk(move |c| {
        let logpoint = json!({ "tab": tab_id, "url": "https://inspect.example/app.js", "line": 1, "expression": "1" });
        let first = c.call("devtools.logpoint", logpoint.clone());
        paused.during(|| {
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 77, "closed": "tab-closed" }),
            ));
            bury_behind_a_hard_overflow(&engine, page);
        });
        wait_for_call(&engine, |name, args| {
            name == "ac_cli_devtools_send" && args["session"] == 77 && args["method"] == ""
        });
        let listed = c.call("devtools.logpoints", json!({}));
        (first, listed, c.call("devtools.logpoint", logpoint))
    });
    assert!(first.get("error").is_none(), "{first}");
    assert_eq!(listed["result"], json!([]), "{listed}");
    assert!(second.get("error").is_none(), "{second}");
    assert_eq!(
        service_args(&r.engine, "ac_cli_devtools_open").len(),
        2,
        "the logpoint opened a new inspection session instead of reusing the one the engine ended"
    );
}

fn logpoint_engine(engine: &MockBrowserEngine) {
    numbered_sessions(engine, 81);
    engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    engine.set_service_handler("ac_cli_devtools_send", |_, args| {
        if args["method"] == "Debugger.setBreakpointByUrl" {
            Ok(json!({ "result": { "breakpointId": "bp" } }))
        } else {
            Ok(json!({ "result": {} }))
        }
    });
    engine.set_service_handler("ac_cli_devtools_close", |_, _| {
        Ok(json!({ "closed": true }))
    });
}

#[test]
fn logpoints_end_with_their_inspection_and_free_the_connections_limit() {
    let r = running();
    let tab = r.open(&r.main_window(), "http://127.0.0.1/logpoints");
    logpoint_engine(&r.engine);
    let engine = r.engine.clone();
    let paused = r.paused.clone();
    let (listed, next) = r.talk(move |c| {
        let logpoint = json!({ "tab": tab.as_str(), "url": "http://127.0.0.1/app.js", "line": 1, "expression": "1" });
        for _ in 0..50 {
            let reply = c.call("devtools.logpoint", logpoint.clone());
            assert!(reply.get("error").is_none(), "{reply}");
        }
        let full = c.call("devtools.logpoints", json!({}));
        assert_eq!(full["result"].as_array().unwrap().len(), 50);
        let refused = c.call("devtools.logpoint", logpoint.clone());
        assert_eq!(refused["error"]["code"], "refused", "{refused}");
        paused.during(|| {
            engine.emit(service(
                "cliDevTools",
                json!({ "session": 81, "closed": "tab-closed" }),
            ));
        });
        let listed = c.call("devtools.logpoints", json!({}));
        (listed, c.call("devtools.logpoint", logpoint))
    });
    assert_eq!(listed["result"], json!([]), "{listed}");
    assert!(next.get("error").is_none(), "{next}");
    assert!(
        service_args(&r.engine, "ac_cli_devtools_close")
            .iter()
            .all(|args| args["session"] != 81)
    );
    assert!(
        service_args(&r.engine, "ac_cli_devtools_send")
            .iter()
            .all(|args| args["session"] != 81 || args["method"] != "Debugger.disable")
    );
}

#[test]
fn a_logpoint_reply_after_its_inspection_ends_fails_instead_of_claiming_success() {
    let r = running();
    let tab = r.open(&r.main_window(), "http://127.0.0.1/logpoints");
    logpoint_engine(&r.engine);
    let engine = r.engine.clone();
    let path = r.path.clone();
    let (late, listed) = r.talk(move |c| {
        let logpoint = json!({ "tab": tab.as_str(), "url": "http://127.0.0.1/app.js", "line": 1, "expression": "1" });
        let first = c.call("devtools.logpoint", logpoint.clone());
        assert!(first.get("error").is_none(), "{first}");
        engine.gate().hold_services(&["ac_cli_devtools_send"]);
        let setting = c.send("devtools.logpoint", logpoint);
        let deadline = Instant::now() + Duration::from_secs(10);
        while held_service(&engine, "ac_cli_devtools_send").is_none() {
            assert!(Instant::now() < deadline, "the breakpoint reply was never held");
            std::thread::sleep(Duration::from_millis(2));
        }
        engine.emit(service(
            "cliDevTools",
            json!({ "session": 81, "closed": "tab-closed" }),
        ));
        Client::connect(&path).call("devtools.sessions", json!({}));
        engine.gate().stop_holding();
        engine.gate().release_all();
        let late = c.reply_to(setting);
        (late, c.call("devtools.logpoints", json!({})))
    });
    assert_eq!(
        error(&late),
        (
            "failed".into(),
            "The inspection session ended before it finished.".into()
        ),
        "{late}"
    );
    assert_eq!(listed["result"], json!([]), "{listed}");
}

#[test]
fn devtools_parallel_batch_preserves_order_and_screenshot_forwards_fast_options() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://parallel.example");
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 32, "targetId": "TARGET2" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            let method = args["method"].as_str().unwrap_or_default().to_owned();
            if method == "Fail.step" {
                return Err(ardia_engine::EngineError::failed("no such method"));
            }
            Ok(json!({ "result": { "echo": method } }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    r.engine
        .set_service_handler("ac_cli_screenshot", |_, args| {
            Ok(json!({
                "data": "AA==",
                "format": "jpeg",
                "width": 640,
                "height": 360,
                "hidden": false,
                "freshFrame": args.get("freshFrame").cloned().unwrap_or(Value::Bool(true)),
                "seenMaxEdge": args.get("maxEdge").cloned().unwrap_or(Value::Null),
                "maxEdgeIsInt": args.get("maxEdge").is_some_and(Value::is_i64)
            }))
        });
    r.engine
        .set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        let batch = c.call(
            "devtools.batch",
            json!({
                "session": 32,
                "parallel": true,
                "commands": [
                    { "method": "DOM.enable" },
                    { "method": "Fail.step" },
                    { "method": "CSS.enable" }
                ]
            }),
        );
        let shot = c.call(
            "tabs.screenshot",
            json!({
                "tab": tab_id,
                "format": "jpeg",
                "quality": 75,
                "maxEdge": 640.0,
                "freshFrame": false
            }),
        );
        let detached = c.call("devtools.detach", json!({ "session": 32 }));
        vec![attached, batch, shot, detached]
    });
    assert_eq!(replies[0]["result"]["session"], 32, "{}", replies[0]);
    assert_eq!(replies[1]["result"]["completed"], 2, "{}", replies[1]);
    assert_eq!(replies[1]["result"]["stopped"], false);
    assert_eq!(
        replies[1]["result"]["results"][0]["result"]["echo"],
        "DOM.enable"
    );
    assert!(
        replies[1]["result"]["results"][1]["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("no such method")),
        "{}",
        replies[1]
    );
    assert_eq!(
        replies[1]["result"]["results"][2]["result"]["echo"],
        "CSS.enable"
    );
    assert_eq!(replies[2]["result"]["freshFrame"], false, "{}", replies[2]);
    assert_eq!(replies[2]["result"]["seenMaxEdge"], 640);
    assert_eq!(replies[2]["result"]["maxEdgeIsInt"], true);
    assert_eq!(replies[3]["result"]["closed"], true);
}

fn wait_for_held(engine: &MockBrowserEngine, count: usize) -> Vec<(u64, String)> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let held: Vec<(u64, String)> = engine
            .gate()
            .held()
            .into_iter()
            .map(|held| {
                let method = match held.kind {
                    ardia_engine::mock_gate::HeldKind::Service { args, .. } => {
                        args["method"].as_str().unwrap_or_default().to_owned()
                    }
                    other => other.label(),
                };
                (held.id, method)
            })
            .collect();
        if held.len() >= count {
            return held;
        }
        assert!(
            Instant::now() < deadline,
            "only {} of {count} engine calls were waiting",
            held.len()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_parallel_batch_runs_eight_commands_at_once_and_answers_in_request_order() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://overlap.example");
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 33, "targetId": "TARGET3" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            Ok(json!({ "result": { "echo": args["method"].clone() } }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    let engine = r.engine.clone();
    let tab_id = tab.to_string();
    let (batch, first_wave, peak, second_wave) = r.talk(move |c| {
        let attached = c.call("devtools.attach", json!({ "tab": tab_id }));
        assert_eq!(attached["result"]["session"], 33, "{attached}");
        engine.gate().hold_services(&["ac_cli_devtools_send"]);
        let commands: Vec<Value> = (0..10)
            .map(|step| json!({ "method": format!("Step.n{step}") }))
            .collect();
        let id = c.send(
            "devtools.batch",
            json!({ "session": 33, "parallel": true, "commands": commands }),
        );
        let first_wave = wait_for_held(&engine, 8);
        std::thread::sleep(Duration::from_millis(150));
        let peak = engine.gate().held().len();
        for (held, _) in first_wave.iter().rev() {
            assert!(engine.gate().release(*held));
        }
        let second_wave = wait_for_held(&engine, 2);
        engine.gate().stop_holding();
        for (held, _) in second_wave.iter().rev() {
            assert!(engine.gate().release(*held));
        }
        let batch = c.reply_to(id);
        c.call("devtools.detach", json!({ "session": 33 }));
        (batch, first_wave, peak, second_wave)
    });
    let started: Vec<&str> = first_wave.iter().map(|(_, m)| m.as_str()).collect();
    assert_eq!(
        started,
        (0..8)
            .map(|step| format!("Step.n{step}"))
            .collect::<Vec<_>>(),
        "the first eight commands start together"
    );
    assert_eq!(peak, 8, "no more than eight commands run at once");
    let rest: Vec<&str> = second_wave.iter().map(|(_, m)| m.as_str()).collect();
    assert_eq!(rest, ["Step.n8", "Step.n9"]);
    assert_eq!(batch["result"]["completed"], 10, "{batch}");
    assert_eq!(batch["result"]["stopped"], false, "{batch}");
    for step in 0..10 {
        assert_eq!(
            batch["result"]["results"][step]["result"]["echo"],
            format!("Step.n{step}"),
            "{batch}"
        );
    }
}

fn big_batch_engine(r: &Running, session: i64, bytes: usize) -> Arc<AtomicUsize> {
    let sent = Arc::new(AtomicUsize::new(0));
    let counted = sent.clone();
    r.engine
        .set_service_handler("ac_cli_devtools_open", move |_, _| {
            Ok(json!({ "session": session, "targetId": "TARGET_BIG" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", move |_, args| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "result": { "echo": args["method"].clone(), "blob": "x".repeat(bytes) } }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    sent
}

fn assert_batch_kept_its_indexes(batch: &Value, sent: usize, kept: usize) {
    let results = batch["result"]["results"].as_array().unwrap();
    assert_eq!(
        results.len(),
        sent,
        "every dispatched command keeps its slot"
    );
    let mut fitted = 0;
    for (index, entry) in results.iter().enumerate() {
        if entry.get("result").is_some() {
            assert_eq!(entry["result"]["echo"], format!("Step.n{index}"));
            fitted += 1;
        } else {
            assert_eq!(entry["error"]["code"], "over_budget", "{entry}");
        }
    }
    assert_eq!(fitted, kept);
    assert_eq!(batch["result"]["completed"], kept);
    assert_eq!(batch["result"]["overBudget"], true);
    assert_eq!(batch["result"]["stopped"], true);
    assert!(
        batch["result"].get("oversized").is_none(),
        "the reply was not shrunk"
    );
    assert!(batch.to_string().len() < ardia_app::control_protocol::LINE_BYTE_LIMIT);
}

#[test]
fn a_parallel_batch_stops_sending_once_its_reply_budget_runs_out_and_keeps_every_sent_index() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://budget.example");
    let sent = big_batch_engine(&r, 34, 190 * 1024);
    let tab_id = tab.to_string();
    let batch = r.talk(move |c| {
        c.call("devtools.attach", json!({ "tab": tab_id }));
        let commands: Vec<Value> = (0..40)
            .map(|step| json!({ "method": format!("Step.n{step}") }))
            .collect();
        let batch = c.call(
            "devtools.batch",
            json!({ "session": 34, "parallel": true, "commands": commands }),
        );
        c.call("devtools.detach", json!({ "session": 34 }));
        batch
    });
    let sent = sent.load(Ordering::SeqCst);
    assert!(
        sent < 40,
        "commands after the budget ran out were never sent: {sent}"
    );
    assert_batch_kept_its_indexes(&batch, sent, 5);
}

#[test]
fn a_serial_batch_stops_at_the_first_result_over_its_reply_budget() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://budget-serial.example");
    let sent = big_batch_engine(&r, 35, 300 * 1024);
    let tab_id = tab.to_string();
    let batch = r.talk(move |c| {
        c.call("devtools.attach", json!({ "tab": tab_id }));
        let commands: Vec<Value> = (0..10)
            .map(|step| json!({ "method": format!("Step.n{step}") }))
            .collect();
        let batch = c.call(
            "devtools.batch",
            json!({ "session": 35, "stopOnError": false, "commands": commands }),
        );
        c.call("devtools.detach", json!({ "session": 35 }));
        batch
    });
    assert_eq!(sent.load(Ordering::SeqCst), 4);
    assert_batch_kept_its_indexes(&batch, 4, 3);
}

fn refusing_batch_engine(r: &Running, session: i64, refused: &'static str) -> Arc<AtomicUsize> {
    let sent = Arc::new(AtomicUsize::new(0));
    let counted = sent.clone();
    r.engine
        .set_service_handler("ac_cli_devtools_open", move |_, _| {
            Ok(json!({ "session": session, "targetId": "TARGET_REFUSED" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", move |_, args| {
            counted.fetch_add(1, Ordering::SeqCst);
            if args["method"] == refused {
                return Ok(json!({
                    "refused": "reply_too_large",
                    "message": "the reply is over the most a socket line carries; ask for less"
                }));
            }
            Ok(json!({ "result": { "echo": args["method"].clone() } }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    sent
}

fn assert_refusal_stopped_the_batch(batch: &Value, sent: usize, refused_at: usize) {
    let results = batch["result"]["results"].as_array().unwrap();
    assert_eq!(results.len(), sent, "{batch}");
    for (index, entry) in results.iter().enumerate() {
        if index == refused_at {
            assert_eq!(entry["error"]["code"], "over_budget", "{entry}");
        } else {
            assert_eq!(entry["result"]["echo"], format!("Step.n{index}"), "{entry}");
        }
    }
    assert_eq!(batch["result"]["overBudget"], true, "{batch}");
    assert_eq!(batch["result"]["stopped"], true, "{batch}");
}

#[test]
fn an_engine_refusal_of_a_too_large_reply_stops_a_parallel_batch() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://refused.example");
    let sent = refusing_batch_engine(&r, 36, "Step.n0");
    let tab_id = tab.to_string();
    let (batch, single) = r.talk(move |c| {
        c.call("devtools.attach", json!({ "tab": tab_id }));
        let commands: Vec<Value> = (0..40)
            .map(|step| json!({ "method": format!("Step.n{step}") }))
            .collect();
        let batch = c.call(
            "devtools.batch",
            json!({ "session": 36, "parallel": true, "commands": commands }),
        );
        let single = c.call(
            "devtools.send",
            json!({ "session": 36, "method": "Step.n0" }),
        );
        c.call("devtools.detach", json!({ "session": 36 }));
        (batch, single)
    });
    let sent = sent.load(Ordering::SeqCst) - 1;
    assert!(
        sent < 40,
        "commands after the refusal were never sent: {sent}"
    );
    assert_refusal_stopped_the_batch(&batch, sent, 0);
    assert_eq!(single["error"]["code"], "reply_too_large", "{single}");
    assert!(single.get("result").is_none(), "{single}");
}

#[test]
fn an_engine_refusal_of_a_too_large_reply_stops_a_serial_batch_that_keeps_going_on_errors() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://refused-serial.example");
    let sent = refusing_batch_engine(&r, 37, "Step.n2");
    let tab_id = tab.to_string();
    let batch = r.talk(move |c| {
        c.call("devtools.attach", json!({ "tab": tab_id }));
        let commands: Vec<Value> = (0..10)
            .map(|step| json!({ "method": format!("Step.n{step}") }))
            .collect();
        let batch = c.call(
            "devtools.batch",
            json!({ "session": 37, "stopOnError": false, "commands": commands }),
        );
        c.call("devtools.detach", json!({ "session": 37 }));
        batch
    });
    assert_eq!(sent.load(Ordering::SeqCst), 3);
    assert_refusal_stopped_the_batch(&batch, 3, 2);
}

#[test]
fn a_too_long_line_is_refused_only_after_the_replies_already_in_flight() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://framing.example");
    r.engine.set_service_handler("ac_cli_screenshot", |_, _| {
        Ok(json!({
            "data": "AA==",
            "format": "jpeg",
            "width": 1,
            "height": 1,
            "hidden": false,
            "freshFrame": true
        }))
    });
    r.engine
        .set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
    let engine = r.engine.clone();
    let tab_id = tab.to_string();
    let (early, shot, refused, ended) = r.talk(move |c| {
        engine.gate().hold_services(&["ac_cli_screenshot"]);
        let id = c.send("tabs.screenshot", json!({ "tab": tab_id }));
        wait_for_held(&engine, 1);
        c.writer
            .write_all(&vec![b'a'; ardia_app::ipc::wire::MAX_LINE + 2])
            .unwrap();
        c.reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let mut early = String::new();
        let early_read = c.reader.read_line(&mut early);
        c.reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        engine.gate().stop_holding();
        assert_eq!(engine.gate().release_all(), 1);
        let shot = c.reply_to(id);
        let mut refused = String::new();
        c.reader.read_line(&mut refused).unwrap();
        let mut ended = String::new();
        let ended_bytes = c
            .reader
            .read_line(&mut ended)
            .expect("the connection closes instead of timing out");
        (
            early_read.err().map(|e| e.kind()),
            shot,
            serde_json::from_str::<Value>(&refused).unwrap(),
            ended_bytes,
        )
    });
    assert!(
        matches!(
            early,
            Some(std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
        ),
        "nothing is written while the screenshot is still in flight: {early:?}"
    );
    assert_eq!(shot["result"]["format"], "jpeg", "{shot}");
    assert_eq!(refused["error"]["code"], "bad_request", "{refused}");
    assert_eq!(refused["error"]["message"], "the request is too long");
    assert_eq!(ended, 0, "the connection closes after the refusal");
}

#[test]
fn prompt_methods_list_nothing_and_refuse_unknown_prompts() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://prompt.example");
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call("permissions.prompts", json!({})),
            c.call("passwords.prompts", json!({})),
            c.call("autofill.prompts", json!({})),
            c.call(
                "permissions.respond",
                json!({ "id": "p1", "decision": "allow" }),
            ),
            c.call(
                "permissions.respond",
                json!({ "id": "p1", "decision": "maybe" }),
            ),
            c.call(
                "passwords.respond",
                json!({ "tab": tab_id, "id": "pw1", "decision": "save" }),
            ),
            c.call(
                "autofill.respond",
                json!({ "tab": tab_id, "id": 3, "decision": "accept" }),
            ),
            c.call(
                "autofill.respond",
                json!({ "tab": tab_id, "id": 0, "decision": "accept" }),
            ),
        ]
    });
    for reply in &replies[..3] {
        assert_eq!(reply["result"], json!([]), "{reply}");
    }
    assert_eq!(
        error(&replies[3]),
        (
            "no_window".into(),
            "There's no permission prompt p1 on screen; permissions.prompts lists them.".into()
        )
    );
    assert_eq!(
        error(&replies[4]),
        (
            "bad_request".into(),
            "permissions.respond: decision must be one of: allow, allowOnce, block, dismiss."
                .into()
        )
    );
    let closed =
        "The prompt closed or changed before Ardia could answer it; list the prompts again.";
    assert_eq!(error(&replies[5]), ("no_window".into(), closed.into()));
    assert_eq!(error(&replies[6]), ("no_window".into(), closed.into()));
    assert_eq!(
        error(&replies[7]),
        (
            "bad_request".into(),
            "autofill.respond: id must be at least 1.".into()
        )
    );
}

#[test]
fn a_refused_prompt_answer_says_the_person_clicks_it_and_how_an_agent_can() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://prompt.example");
    let page = r.app.engine_tab(&tab).expect("a page");
    r.engine.emit(EngineEvent::PermissionRequested {
        tab: Some(page),
        request: PermissionRequest {
            id: "p1".into(),
            origin: "https://prompt.example".into(),
            permissions: vec!["webAppInstallation".into()],
            ..PermissionRequest::default()
        },
    });
    r.engine
        .simulate_password_prompt(
            page,
            PasswordPrompt {
                state: "save".into(),
                origin: "https://prompt.example".into(),
                username: "me".into(),
                ..PasswordPrompt::default()
            },
        )
        .unwrap();
    pump(&r.app);
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        let permissions = c.call("permissions.prompts", json!({}));
        let passwords = c.call("passwords.prompts", json!({}));
        let permission_id = permissions["result"][0]["id"].clone();
        let password_id = passwords["result"][0]["id"].clone();
        vec![
            c.call(
                "permissions.respond",
                json!({ "id": permission_id, "decision": "allow" }),
            ),
            c.call(
                "passwords.respond",
                json!({ "tab": tab_id, "id": password_id, "decision": "save" }),
            ),
        ]
    });
    for reply in &replies {
        let (code, message) = error(reply);
        assert_eq!(code, "refused", "{reply}");
        assert!(message.contains("the person answers it"), "{message}");
        assert!(message.contains("`ardia computer setup`"), "{message}");
    }
}

#[test]
fn hostile_params_never_reach_a_handler_unchecked() {
    let r = running();
    let names: Vec<&'static str> = vec![
        "windows.get",
        "windows.create",
        "windows.close",
        "windows.focus",
        "windows.setLayout",
        "windows.switchProfile",
        "windows.merge",
        "littleArdia.open",
        "littleArdia.close",
        "littleArdia.toMain",
        "windows.geometry",
        "windows.setFrame",
        "windows.setMaximized",
        "windows.setFullScreen",
        "tabs.snapshot",
        "tabs.waitSettled",
        "tabs.hitTest",
        "tabs.click",
        "tabs.screenshot",
        "tabs.diagnostics",
        "tabs.input",
        "devtools.attach",
        "devtools.send",
        "devtools.batch",
        "devtools.detach",
        "devtools.sessions",
        "permissions.prompts",
        "permissions.respond",
        "passwords.prompts",
        "passwords.respond",
        "autofill.prompts",
        "autofill.respond",
        "devtools.issues",
        "devtools.stackTrace",
        "devtools.causeChainFunction",
        "devtools.styles",
        "devtools.logpoint",
        "devtools.logpoints",
        "devtools.clearLogpoint",
        "devtools.perfTrace",
        "devtools.perfInsight",
        "offscreen",
        "open_queued",
        "open_urls",
        "open_window",
    ];
    let hostile = vec![
        json!({ "window": { "toString": 1 } }),
        json!({ "tab": ["a"], "window": null }),
        json!({ "__proto__": { "x": 1 } }),
        json!({ "frame": [1e308, -1e308, 0, 0], "window": "w" }),
        json!({ "tab": "x".repeat(5000) }),
        json!({ "session": -1, "method": "A.b" }),
        json!({ "commands": [[], {}, null], "session": 1 }),
        json!({ "action": "text", "text": "\u{0}", "tab": "t" }),
        json!({ "url": "file:///etc/passwd\u{0}" }),
        json!({ "record": "../../ardia.lock" }),
        json!({ "record": 1 }),
    ];
    let answers = r.talk(move |c| {
        let mut out = Vec::new();
        for name in &names {
            for params in &hostile {
                out.push((
                    name.to_string(),
                    params.clone(),
                    c.call(name, params.clone()),
                ));
            }
        }
        out
    });
    for (name, params, reply) in answers {
        let code = reply["error"]["code"].as_str().unwrap_or("ok");
        if ["open_queued", "open_urls", "open_window"].contains(&name.as_str()) {
            assert_eq!(code, "bad_request", "{name} {params}: {reply}");
        }
        assert!(
            ["bad_request", "no_window", "refused", "failed", "ok"].contains(&code),
            "{name}: {reply}"
        );
        assert_ne!(code, "unknown_method", "{name}");
    }
}

#[test]
fn devtools_inspect_methods_answer_through_the_socket() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": false, "shown": true }))
    });
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 77, "targetId": "T" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            Ok(match args["method"].as_str() {
                Some("DOM.getDocument") => json!({ "result": { "root": { "nodeId": 1 } } }),
                Some("DOM.querySelector") => json!({ "result": { "nodeId": 0 } }),
                _ => json!({ "result": {} }),
            })
        });
    r.engine
        .set_service_handler("ac_cli_devtools_close", |_, _| {
            Ok(json!({ "closed": true }))
        });
    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call("devtools.stackTrace", json!({ "error": { "name": "TypeError", "message": "x", "stack": "TypeError: x\n    at f (https://a.test/app.js:1:2)" } })),
            c.call("devtools.stackTrace", json!({ "error": {} })),
            c.call("devtools.causeChainFunction", json!({})),
            c.call("devtools.issues", json!({ "issues": [{ "code": "QuirksModeIssue" }] })),
            c.call("devtools.issues", json!({ "tab": tab_id, "issues": [] })),
            c.call("devtools.issues", json!({ "tab": tab_id, "waitMs": 0 })),
            c.call("devtools.styles", json!({ "tab": tab_id, "selector": "  " })),
            c.call("devtools.styles", json!({ "tab": tab_id, "selector": "#missing" })),
            c.call("devtools.logpoint", json!({ "tab": tab_id, "url": "https://a.test/app.js", "line": 1, "expression": "1" })),
            c.call("devtools.logpoints", json!({})),
            c.call("devtools.clearLogpoint", json!({ "id": "lp999" })),
            c.call("devtools.perfInsight", json!({ "trace": [] })),
            c.call("devtools.perfInsight", json!({ "trace": [{ "name": "RunTask", "ph": "X", "ts": 1, "dur": 90000, "pid": 1, "tid": 1 }] })),
        ]
    });
    let chain = &replies[0]["result"]["chain"][0];
    assert_eq!(chain["name"], "TypeError", "{}", replies[0]);
    assert_eq!(chain["frames"][0]["line"], 1);
    assert_eq!(
        replies[0]["result"]["sourceMaps"]["failed"][0]["reason"],
        "no-map"
    );
    assert_eq!(error(&replies[1]).0, "bad_request");
    assert!(
        replies[2]["result"]["functionDeclaration"]
            .as_str()
            .unwrap()
            .starts_with("function(){")
    );
    assert_eq!(
        replies[3]["result"]["issues"][0]["kind"], "quirks-mode",
        "{}",
        replies[3]
    );
    assert_eq!(replies[3]["result"]["tab"], Value::Null);
    assert_eq!(
        error(&replies[4]),
        ("bad_request".into(), "Give tab or issues, not both.".into())
    );
    assert_eq!(replies[5]["result"]["issues"], json!([]), "{}", replies[5]);
    assert_eq!(replies[5]["result"]["tab"], json!(tab.as_str()));
    assert_eq!(
        error(&replies[6]),
        (
            "bad_request".into(),
            "selector must be a CSS selector of at most 1024 characters.".into()
        )
    );
    assert_eq!(
        error(&replies[7]),
        (
            "failed".into(),
            "Nothing on the page matches #missing.".into()
        ),
        "{}",
        replies[7]
    );
    assert_eq!(
        error(&replies[8]),
        (
            "refused".into(),
            "Logpoints go only on a tab the ardia command opened.".into()
        )
    );
    assert_eq!(replies[9]["result"], json!([]));
    assert_eq!(
        error(&replies[10]),
        (
            "bad_request".into(),
            "There's no logpoint lp999 on this connection.".into()
        )
    );
    assert_eq!(error(&replies[11]).0, "bad_request");
    let analysed = &replies[12]["result"];
    assert_eq!(analysed["counts"]["longTasks"], 1, "{}", replies[12]);
    assert!(analysed["rating"].is_string());
    let disabled = r
        .engine
        .calls()
        .into_iter()
        .filter(|call| matches!(call, MockCall::Service { name, args, .. } if name == "ac_cli_devtools_send" && args["method"] == "CSS.disable"))
        .count();
    assert!(disabled >= 1, "the styles session turns CSS back off");
}

fn open_background(r: &Running, window: &WindowId, url: &str) -> TabId {
    let outcome = r
        .app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.into()),
                background: true,
                ..NewTab::default()
            },
        })
        .unwrap();
    pump(&r.app);
    outcome.tab.unwrap()
}

fn closes_of(engine: &MockBrowserEngine, tab: ardia_engine::EngineTabId) -> usize {
    engine
        .calls()
        .into_iter()
        .filter(|call| {
            matches!(call, MockCall::Tab(closed, ardia_engine::TabCommand::Close | ardia_engine::TabCommand::CloseNow) if *closed == tab)
        })
        .count()
}

#[test]
fn offscreen_takes_a_hidden_tab_the_command_opened_out_of_the_window_without_closing_its_page() {
    let r = running();
    let window = r.main_window();
    let shown = r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r
        .app
        .engine_tab(&hidden)
        .expect("the hidden tab has a page");
    let closed_before = r.app.store().snapshot().closed.tabs.len();
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"], json!({ "ok": true }), "{reply}");
    let state = r.app.store().snapshot();
    assert!(state.tab(hidden.as_str()).is_none());
    assert!(
        state
            .window(window.as_str())
            .is_some_and(|w| !w.tab_ids.contains(&hidden))
    );
    assert_eq!(
        state.closed.tabs.len(),
        closed_before,
        "no recently-closed entry"
    );
    assert_eq!(
        state.active_tab(window.as_str()).map(|t| t.id.clone()),
        Some(shown)
    );
    assert!(
        r.app.engine_tab(&hidden).is_none(),
        "the app let go of the page"
    );
    assert!(
        r.engine.live_tabs().contains(&page),
        "the page stays open off-screen"
    );
    assert_eq!(closes_of(&r.engine, page), 0);
    let marked: Vec<_> = r
        .engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Window(w, ardia_engine::WindowCommand::SetInternal { on: true }) => Some(w),
            MockCall::Window(w, ardia_engine::WindowCommand::SetAutomation { on: true }) => Some(w),
            _ => None,
        })
        .collect();
    assert_eq!(
        marked.len(),
        2,
        "the off-screen window is internal and for automation"
    );
    assert_eq!(marked[0], marked[1]);
}

#[test]
fn offscreen_refuses_like_the_old_app() {
    let r = running();
    let window = r.main_window();
    let shown = r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let owned = std::sync::Arc::new(std::sync::Mutex::new(
        json!({ "owned": true, "shown": false }),
    ));
    let answer = owned.clone();
    r.engine
        .set_service_handler("ac_cli_owns_tab", move |_, _| {
            Ok(answer.lock().unwrap().clone())
        });
    let (shown_id, hidden_id) = (shown.to_string(), hidden.to_string());
    let replies = r.talk(move |c| {
        let mut out = vec![c.call("offscreen", json!({ "tab": shown_id }))];
        *owned.lock().unwrap() = json!({ "owned": false, "shown": false });
        out.push(c.call("offscreen", json!({ "tab": hidden_id })));
        *owned.lock().unwrap() = json!({ "owned": true, "shown": true });
        out.push(c.call("offscreen", json!({ "tab": hidden_id })));
        out.push(c.call("offscreen", json!({ "tab": "tab-nope" })));
        out.push(c.call("offscreen", json!({ "tab": hidden_id, "window": "w" })));
        out
    });
    assert_eq!(
        error(&replies[0]),
        (
            "refused".into(),
            "That tab is shown in a window, so it can't go off-screen.".into()
        )
    );
    assert_eq!(
        error(&replies[1]),
        (
            "refused".into(),
            "The ardia command didn't open that tab.".into()
        )
    );
    assert_eq!(
        error(&replies[2]),
        (
            "refused".into(),
            "That tab has been shown in a window, so it can't go off-screen.".into()
        )
    );
    assert_eq!(
        error(&replies[3]),
        (
            "no_window".into(),
            "There's no such tab the ardia command can use.".into()
        )
    );
    assert_eq!(
        error(&replies[4]),
        (
            "bad_request".into(),
            "offscreen: This method takes no window (it takes tab).".into()
        )
    );
    assert!(r.app.store().snapshot().tab(hidden.as_str()).is_some());
}

fn control_status(r: &Running, connections: u64) {
    r.engine.emit(EngineEvent::Service(ServiceEvent {
        topic: "cliControl".into(),
        profile: None,
        off_the_record: false,
        payload: json!({ "state": "on", "connections": connections }),
    }));
    pump(&r.app);
}

fn closes_once_idle(r: &Running, page: ardia_engine::EngineTabId) -> bool {
    pump(&r.app);
    r.app.poll_parked();
    pump(&r.app);
    r.idle_tick(CLOSE_AFTER);
    closes_of(&r.engine, page) > 0
}

fn wait_pumping(r: &Running, done: impl Fn() -> bool, limit: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        pump(&r.app);
        r.app.poll_parked();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

#[test]
fn off_screen_tabs_close_5_s_after_the_last_devtools_connection_unless_one_comes_back() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let live = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let status = live.clone();
    r.engine.set_service_handler("ac_cli_control", move |_, _| {
        Ok(json!({ "state": "on", "connections": status.load(std::sync::atomic::Ordering::SeqCst) }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    control_status(&r, 0);
    live.store(1, std::sync::atomic::Ordering::SeqCst);
    r.idle_tick(CLOSE_AFTER);
    assert_eq!(
        closes_of(&r.engine, page),
        0,
        "a connection the engine still counts keeps the off-screen tab"
    );
    live.store(0, std::sync::atomic::Ordering::SeqCst);
    control_status(&r, 1);
    control_status(&r, 0);
    r.idle_tick(CLOSE_AFTER - Duration::from_millis(100));
    assert_eq!(closes_of(&r.engine, page), 0, "nothing closes before 5 s");
    r.idle_tick(Duration::from_millis(100));
    assert!(
        closes_of(&r.engine, page) > 0,
        "with no connection left, the off-screen tab closes"
    );
}

#[test]
fn off_screen_tabs_still_close_when_the_last_disconnect_was_lost() {
    let r = running_on(small_queue());
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    r.engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 0 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    assert!(
        closes_once_idle(&r, page),
        "the off-screen tab closes although the engine's last disconnect never reached the app"
    );
}

#[test]
fn off_screen_tabs_close_when_a_whole_connection_was_lost() {
    let engine = small_queue();
    engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let r = running_on(engine);
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 1 }),
    ));
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 0 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    assert!(
        closes_once_idle(&r, page),
        "the engine's status looks unchanged, yet the off-screen tab outlived a connection and closes"
    );
}

#[test]
fn off_screen_tabs_close_after_a_lost_connect_and_the_real_disconnect() {
    let engine = small_queue();
    let live = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let status = live.clone();
    engine.set_service_handler("ac_cli_control", move |_, _| {
        Ok(json!({ "state": "on", "connections": status.load(Ordering::SeqCst) }))
    });
    let r = running_on(engine);
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    live.store(1, Ordering::SeqCst);
    r.engine.emit(service(
        "cliControl",
        json!({ "state": "on", "connections": 2 }),
    ));
    bury_behind_a_hard_overflow(&r.engine, page);
    let host: &dyn ardia_ui::UiHost = r.app.as_ref();
    assert!(
        wait_pumping(
            &r,
            || host.program_control_note().as_deref() == Some("Connected now: 1 session."),
            Duration::from_secs(5)
        ),
        "the app takes the count the engine reports after the loss, not the lost 2: {:?}",
        host.program_control_note()
    );
    assert_eq!(closes_of(&r.engine, page), 0);
    live.store(0, Ordering::SeqCst);
    control_status(&r, 0);
    assert!(
        closes_once_idle(&r, page),
        "the disconnect after a recovered connect still closes the off-screen tab"
    );
}

#[test]
fn a_cleanup_armed_before_a_reconnect_never_cancels_the_one_armed_after_it() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    r.engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    control_status(&r, 0);
    r.idle_tick(Duration::from_millis(2_500));
    assert_eq!(closes_of(&r.engine, page), 0);
    control_status(&r, 1);
    control_status(&r, 0);
    r.idle_tick(Duration::from_millis(3_500));
    assert_eq!(
        closes_of(&r.engine, page),
        0,
        "the first deadline, set before the reconnect, closes nothing"
    );
    r.idle_tick(Duration::from_millis(1_500));
    assert!(
        closes_of(&r.engine, page) > 0,
        "the cleanup after the reconnect still closes the off-screen tab 5 s after it"
    );
}

fn queue_control_status(r: &Running, connections: u64) {
    r.engine.emit(EngineEvent::Service(ServiceEvent {
        topic: "cliControl".into(),
        profile: None,
        off_the_record: false,
        payload: json!({ "state": "on", "connections": connections }),
    }));
}

#[test]
fn an_old_timer_firing_before_a_queued_reconnect_is_drained_waits_out_5_s_of_idle() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    r.engine.set_service_handler("ac_cli_owns_tab", |_, _| {
        Ok(json!({ "owned": true, "shown": false }))
    });
    r.engine.set_service_handler("ac_cli_control", |_, _| {
        Ok(json!({ "state": "on", "connections": 0 }))
    });
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    control_status(&r, 1);
    control_status(&r, 0);
    r.idle_tick(Duration::from_millis(3_000));
    assert_eq!(closes_of(&r.engine, page), 0);
    queue_control_status(&r, 1);
    queue_control_status(&r, 0);
    let past_the_old_deadline = r.advance(Duration::from_millis(2_800));
    r.app.tick_hidden_windows_at(past_the_old_deadline);
    r.app.poll_parked();
    assert_eq!(
        closes_of(&r.engine, page),
        0,
        "the deadline set before the reconnect closes nothing while the reconnect is still queued"
    );
    pump(&r.app);
    r.idle_tick(Duration::from_millis(1_900));
    assert_eq!(
        closes_of(&r.engine, page),
        0,
        "nothing closes before 5 s of continuous idle"
    );
    r.idle_tick(Duration::from_millis(300));
    assert!(
        closes_of(&r.engine, page) > 0,
        "the off-screen tab still closes once the connection count has stayed at zero for 5 s"
    );
}

fn owns_from_shown_slots(r: &Running) {
    let engine = r.engine.clone();
    r.engine
        .set_service_handler("ac_cli_owns_tab", move |_, args| {
            let chrome = args.get("tab").and_then(Value::as_i64);
            let shown = engine.calls().into_iter().any(|call| match call {
                MockCall::Tab(tab, ardia_engine::TabCommand::NoteInShownSlot) => {
                    engine.tab_info(tab).ok().map(|info| i64::from(info.tab_id)) == chrome
                }
                _ => false,
            });
            Ok(json!({ "owned": true, "shown": shown }))
        });
}

fn offscreen_window_of(r: &Running) -> Option<ardia_engine::EngineWindowId> {
    hidden_windows_made(r).into_iter().next()
}

fn hidden_windows_made(r: &Running) -> Vec<ardia_engine::EngineWindowId> {
    r.engine
        .calls()
        .into_iter()
        .filter_map(|call| match call {
            MockCall::Window(w, ardia_engine::WindowCommand::SetInternal { on: true }) => Some(w),
            _ => None,
        })
        .collect()
}

fn hidden(r: &Running, window: ardia_engine::EngineWindowId) -> Option<HiddenState> {
    r.app.hidden_state(window)
}

fn page_open(r: &Running, page: ardia_engine::EngineTabId) -> bool {
    r.engine.tab_info(page).is_ok_and(|info| !info.closed)
}

fn moved_off_screen(r: &Running, url: &str) -> (TabId, ardia_engine::EngineTabId) {
    let window = r.main_window();
    let hidden = open_background(r, &window, url);
    let page = r.app.engine_tab(&hidden).expect("a page");
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    (hidden, page)
}

fn hold_second_ownership_check(r: &Running, page: ardia_engine::EngineTabId) {
    let chrome = r.engine.tab_info(page).expect("info").tab_id;
    let seen = std::sync::atomic::AtomicUsize::new(0);
    r.engine.gate().hold(move |kind| {
        let ardia_engine::mock_gate::HeldKind::Service { name, args, .. } = kind else {
            return false;
        };
        name == "ac_cli_owns_tab"
            && args["tab"].as_i64() == Some(i64::from(chrome))
            && seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1
    });
}

fn asking(path: std::path::PathBuf, tab: String) -> std::thread::JoinHandle<Value> {
    std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut client = Client {
            writer: stream.try_clone().unwrap(),
            reader: BufReader::new(stream),
            id: 0,
            events: Vec::new(),
        };
        client.call("offscreen", json!({ "tab": tab }))
    })
}

struct Staying {
    replies: std::sync::mpsc::Receiver<Value>,
    leave: std::sync::mpsc::Sender<()>,
    client: std::thread::JoinHandle<()>,
}

fn asking_and_staying(path: std::path::PathBuf, tab: String) -> Staying {
    calling_and_staying(path, "offscreen", json!({ "tab": tab }))
}

fn calling_and_staying(path: std::path::PathBuf, method: &'static str, params: Value) -> Staying {
    staying(path, move |client| client.call(method, params))
}

fn queued_and_staying(r: &Running, method: &'static str, params: Value) -> Staying {
    let (connected, on_connect) = std::sync::mpsc::channel();
    let (go, on_go) = std::sync::mpsc::channel::<()>();
    let staying = staying(r.path.clone(), move |client| {
        let _ = client.call("profile", json!({}));
        let _ = connected.send(());
        let _ = on_go.recv_timeout(Duration::from_secs(20));
        client.call(method, params)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while on_connect.try_recv().is_err() {
        assert!(Instant::now() < deadline, "the client never connected");
        pump(&r.app);
        std::thread::sleep(Duration::from_millis(2));
    }
    pump(&r.app);
    let before = r.app.queued_jobs();
    go.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while r.app.queued_jobs() <= before {
        assert!(
            Instant::now() < deadline,
            "the request never reached the queue"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    staying
}

fn staying(
    path: std::path::PathBuf,
    script: impl FnOnce(&mut Client) -> Value + Send + 'static,
) -> Staying {
    let (reply, replies) = std::sync::mpsc::channel();
    let (leave, stay) = std::sync::mpsc::channel::<()>();
    let client = std::thread::spawn(move || {
        let stream = UnixStream::connect(&path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        let mut client = Client {
            writer: stream.try_clone().unwrap(),
            reader: BufReader::new(stream),
            id: 0,
            events: Vec::new(),
        };
        let _ = reply.send(script(&mut client));
        let _ = stay.recv_timeout(Duration::from_secs(30));
    });
    Staying {
        replies,
        leave,
        client,
    }
}

impl Staying {
    fn reply_while_pumping(&self, r: &Running) -> Value {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            pump(&r.app);
            r.app.poll_parked();
            if let Ok(reply) = self.replies.try_recv() {
                return reply;
            }
            assert!(Instant::now() < deadline, "no reply");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn leave(self) {
        let _ = self.leave.send(());
        self.client.join().unwrap();
    }
}

fn flood_past_overflow(engine: &MockBrowserEngine, tab: ardia_engine::EngineTabId) {
    for _ in 0..160 {
        engine.emit(EngineEvent::Unresponsive { tab });
    }
}

#[test]
fn a_tab_that_cannot_be_adopted_leaves_no_empty_hidden_window() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden_tab = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden_tab).expect("a page");
    owns_from_shown_slots(&r);
    r.engine
        .force_adoption(page, Some(ardia_engine::Adoption::Refused));
    let hidden_id = hidden_tab.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    pump(&r.app);
    assert_eq!(
        error(&reply),
        (
            "refused".into(),
            "Ardia couldn't take that tab off-screen.".into()
        ),
        "{reply}"
    );
    let made = offscreen_window_of(&r).expect("an off-screen window was made");
    assert_eq!(
        hidden(&r, made),
        None,
        "the window made for a tab it couldn't take closed and its WindowClosed ended it"
    );
    assert!(page_open(&r, page), "the tab itself stays where it was");
}

#[test]
fn a_refused_request_never_closes_the_hidden_window_another_request_is_moving_into() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let waiting = open_background(&r, &window, "https://waiting.example");
    let refused = open_background(&r, &window, "https://refused.example");
    let waiting_page = r.app.engine_tab(&waiting).expect("a page");
    let refused_page = r.app.engine_tab(&refused).expect("a page");
    owns_from_shown_slots(&r);
    r.engine
        .force_adoption(refused_page, Some(ardia_engine::Adoption::Refused));
    hold_second_ownership_check(&r, waiting_page);
    let first = asking(r.path.clone(), waiting.to_string());
    assert!(wait_pumping(
        &r,
        || !r.engine.gate().held().is_empty(),
        Duration::from_secs(10)
    ));
    let second = asking(r.path.clone(), refused.to_string());
    assert!(wait_pumping(
        &r,
        || second.is_finished(),
        Duration::from_secs(10)
    ));
    let turned_down = second.join().unwrap();
    assert_eq!(
        error(&turned_down),
        (
            "refused".into(),
            "Ardia couldn't take that tab off-screen.".into()
        ),
        "{turned_down}"
    );
    r.engine.gate().stop_holding();
    r.engine.gate().release_all();
    assert!(wait_pumping(
        &r,
        || first.is_finished(),
        Duration::from_secs(10)
    ));
    let moved = first.join().unwrap();
    assert_eq!(moved["result"]["ok"], true, "{moved}");
    let offscreen = offscreen_window_of(&r).expect("the hidden window");
    assert_eq!(
        hidden(&r, offscreen),
        Some(HiddenState::Idle),
        "the window the first request moved its tab into stays"
    );
    assert!(page_open(&r, waiting_page));
}

#[test]
fn an_off_screen_tab_whose_close_is_held_back_is_asked_again_until_it_closes() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_closes(page, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(closes_of(&r.engine, page), 1);
    for asked in 2..=6 {
        r.app.tick_hidden_windows_at(r.later());
        pump(&r.app);
        assert_eq!(closes_of(&r.engine, page), asked, "there is no last try");
    }
    assert_eq!(hidden(&r, offscreen), Some(HiddenState::Closing));
    r.engine.hold_closes(page, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert!(!page_open(&r, page));
    assert_eq!(
        hidden(&r, offscreen),
        None,
        "once its tab is gone, the empty window closes and its WindowClosed ends it"
    );
}

#[test]
fn a_hidden_window_whose_close_is_held_back_is_asked_again_until_it_closes() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_window_closes(offscreen, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert!(!page_open(&r, page), "the tab closed");
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        hidden(&r, offscreen),
        Some(HiddenState::Closing),
        "a close request isn't a close"
    );
    r.engine.hold_window_closes(offscreen, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(hidden(&r, offscreen), None, "asked again, it closed");
}

#[test]
fn a_reconnect_while_a_window_is_closing_defers_its_closes_until_devtools_leaves_and_never_reuses_it()
 {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_first, page) = moved_off_screen(&r, "https://first.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_closes(page, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(closes_of(&r.engine, page), 1);
    control_status(&r, 1);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    control_status(&r, 2);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        1,
        "nothing is closed under a DevTools client that came back, however its count changes"
    );
    let (_next, next_page) = moved_off_screen(&r, "https://next.example");
    let made = hidden_windows_made(&r);
    assert_eq!(
        made.len(),
        2,
        "a closing window isn't handed to a new request"
    );
    assert!(page_open(&r, next_page));
    control_status(&r, 0);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        2,
        "once DevTools leaves, the closing window is asked again"
    );
    r.engine.hold_closes(page, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert!(!page_open(&r, page));
    assert_eq!(
        hidden(&r, offscreen),
        None,
        "the first window still finishes closing"
    );
}

#[test]
fn a_request_still_queued_when_the_socket_gives_up_moves_nothing() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let waiting = open_background(&r, &window, "https://waiting.example");
    owns_from_shown_slots(&r);
    let staying = queued_and_staying(&r, "offscreen", json!({ "tab": waiting.to_string() }));
    r.advance(Duration::from_secs(60));
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(
        error(&reply),
        (
            "failed".into(),
            ardia_app::control_protocol::NO_ANSWER_IN_TIME.into()
        ),
        "{reply}"
    );
    assert!(
        hidden_windows_made(&r).is_empty(),
        "the request that waited in the queue past its deadline never ran, though its connection is still open"
    );
    assert!(
        r.app.engine_tab(&waiting).is_some(),
        "the tab stays where it was"
    );
    staying.leave();
}

#[test]
fn a_request_outside_the_method_table_still_queued_when_the_socket_gives_up_never_reaches_the_engine()
 {
    let r = running();
    let staying = queued_and_staying(&r, ardia_app::control_methods::DEVTOOLS_ENDPOINT, json!({}));
    r.advance(Duration::from_secs(60));
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(error(&reply).0, "failed", "{reply}");
    let asked = r
        .engine
        .calls()
        .into_iter()
        .filter(|call| matches!(call, MockCall::Service { name, .. } if name == ardia_app::control_methods::DEVTOOLS_ENDPOINT_CALL))
        .count();
    assert_eq!(
        asked, 0,
        "the queued request ran under its expired ticket and was refused, though its connection is still open"
    );
    staying.leave();
}

#[test]
fn a_request_that_runs_out_of_time_moves_nothing_even_when_its_reply_comes_late() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let waiting = open_background(&r, &window, "https://waiting.example");
    let waiting_page = r.app.engine_tab(&waiting).expect("a page");
    owns_from_shown_slots(&r);
    hold_second_ownership_check(&r, waiting_page);
    let staying = asking_and_staying(r.path.clone(), waiting.to_string());
    assert!(wait_pumping(
        &r,
        || !r.engine.gate().held().is_empty(),
        Duration::from_secs(10)
    ));
    r.advance(Duration::from_secs(60));
    r.engine.gate().stop_holding();
    r.engine.gate().release_all();
    let reply = staying.reply_while_pumping(&r);
    assert!(reply.get("error").is_some(), "{reply}");
    pump(&r.app);
    let made = hidden_windows_made(&r);
    assert_eq!(made.len(), 1);
    assert!(
        r.app.engine_tab(&waiting).is_some(),
        "a reply after the deadline moves nothing, though the connection is still open"
    );
    assert!(page_open(&r, waiting_page));
    assert_eq!(
        hidden(&r, made[0]),
        None,
        "the window made for the request that ran out of time closed"
    );
    staying.leave();
}

fn question_shows(r: &Running) -> bool {
    r.app.held_confirmations() == 1
}

fn ask_then_hang_up(r: &Running, method: &str, params: Value) {
    r.app.hold_confirmations();
    let mut stream = UnixStream::connect(&r.path).unwrap();
    writeln!(
        stream,
        "{}",
        json!({ "id": 1, "method": method, "params": params })
    )
    .unwrap();
    assert!(
        wait_pumping(r, || question_shows(r), Duration::from_secs(10)),
        "{method} asks first"
    );
    drop(stream);
    assert!(
        wait_pumping(r, || !question_shows(r), Duration::from_secs(10)),
        "{method}'s question closes with the program that asked it"
    );
    r.app.answer_held_confirmations(true);
    for _ in 0..5 {
        pump(&r.app);
        r.app.poll_parked();
    }
}

fn work_profile(r: &Running) -> ardia_state::ProfileId {
    let work = r
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .expect("a profile");
    pump(&r.app);
    work
}

#[test]
fn a_profile_delete_question_closes_with_the_program_that_asked_it() {
    let r = running();
    let work = work_profile(&r);
    ask_then_hang_up(
        &r,
        "profiles.delete",
        json!({ "profile": work.to_string() }),
    );
    assert!(
        r.app.store().snapshot().profiles.contains_key(&work),
        "a yes for a program that left deletes nothing"
    );
}

const REMOVABLE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn with_a_removable_extension() -> Running {
    let engine = MockBrowserEngine::started();
    engine.set_service_handler("ac_extensions_list", |_, _| {
        Ok(json!({ "extensions": [
            { "id": REMOVABLE, "name": "Alpha", "enabled": true, "mayModify": true }
        ] }))
    });
    running_on(engine)
}

fn uninstalls(r: &Running) -> usize {
    r.engine
        .calls()
        .into_iter()
        .filter(|call| {
            matches!(call, ardia_engine::mock::MockCall::Service { name, .. } if name.contains("uninstall"))
        })
        .count()
}

#[test]
fn an_extension_uninstall_question_closes_with_the_program_that_asked_it() {
    let r = with_a_removable_extension();
    r.main_window();
    ask_then_hang_up(&r, "extensions.uninstall", json!({ "id": REMOVABLE }));
    assert_eq!(
        uninstalls(&r),
        0,
        "a yes for a program that left removes nothing"
    );
}

#[test]
fn an_extension_uninstall_confirmed_after_its_deadline_removes_nothing() {
    let r = with_a_removable_extension();
    r.main_window();
    r.app.hold_confirmations();
    let staying = calling_and_staying(
        r.path.clone(),
        "extensions.uninstall",
        json!({ "id": REMOVABLE }),
    );
    assert!(wait_pumping(
        &r,
        || question_shows(&r),
        Duration::from_secs(10)
    ));
    r.advance(Duration::from_secs(600));
    r.app.answer_held_confirmations(true);
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(
        error(&reply),
        (
            "failed".into(),
            ardia_app::control_protocol::NO_ANSWER_IN_TIME.into()
        ),
        "{reply}"
    );
    assert_eq!(
        uninstalls(&r),
        0,
        "a yes that comes after the socket gave up removes nothing"
    );
    staying.leave();
}

#[test]
fn a_profile_delete_confirmed_after_its_deadline_deletes_nothing() {
    let r = running();
    let work = r
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .expect("a profile");
    pump(&r.app);
    r.app.hold_confirmations();
    let staying = calling_and_staying(
        r.path.clone(),
        "profiles.delete",
        json!({ "profile": work.to_string() }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.held_confirmations() == 1,
        Duration::from_secs(10)
    ));
    r.advance(Duration::from_secs(600));
    r.app.answer_held_confirmations(true);
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(
        error(&reply),
        (
            "failed".into(),
            ardia_app::control_protocol::NO_ANSWER_IN_TIME.into()
        ),
        "{reply}"
    );
    assert!(
        r.app.store().snapshot().profiles.contains_key(&work),
        "a yes that comes after the socket gave up deletes nothing"
    );
    staying.leave();
}

#[test]
fn a_devtools_send_that_finishes_after_its_deadline_still_answers_its_result() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://inspect.example");
    r.engine
        .set_service_handler("ac_cli_devtools_open", |_, _| {
            Ok(json!({ "session": 31, "targetId": "TARGET" }))
        });
    r.engine
        .set_service_handler("ac_cli_devtools_send", |_, args| {
            Ok(json!({ "result": { "echo": args["method"] } }))
        });
    r.engine.gate().hold(|kind| {
        matches!(kind, ardia_engine::mock_gate::HeldKind::Service { name, .. } if name == "ac_cli_devtools_send")
    });
    let tab_id = tab.to_string();
    let staying = staying(r.path.clone(), move |client| {
        let attached = client.call("devtools.attach", json!({ "tab": tab_id }));
        assert_eq!(attached["result"]["session"], 31, "{attached}");
        client.call(
            "devtools.send",
            json!({ "session": 31, "method": "Runtime.evaluate", "params": { "expression": "1" } }),
        )
    });
    assert!(wait_pumping(
        &r,
        || !r.engine.gate().held().is_empty(),
        Duration::from_secs(10)
    ));
    r.advance(Duration::from_secs(600));
    r.engine.gate().stop_holding();
    r.engine.gate().release_all();
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(
        reply["result"]["result"]["echo"], "Runtime.evaluate",
        "a command that already ran answers what it did: {reply}"
    );
    staying.leave();
}

#[test]
fn a_tab_leaving_another_window_stays_in_its_hidden_window() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.emit(EngineEvent::TabRemoved {
        window: ardia_engine::EngineWindowId::from_raw(9_999).expect("an id"),
        tab: page,
    });
    pump(&r.app);
    r.engine.hold_closes(page, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        1,
        "the hidden window still knows its tab and asks it to close"
    );
    assert_eq!(hidden(&r, offscreen), Some(HiddenState::Closing));
}

#[test]
fn a_hidden_window_whose_last_tab_closes_on_its_own_closes_while_devtools_stays_connected() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    assert_eq!(hidden(&r, offscreen), Some(HiddenState::Idle));
    control_status(&r, 1);
    r.engine
        .tab_command(page, ardia_engine::TabCommand::CloseNow)
        .expect("the page closes");
    pump(&r.app);
    assert!(!page_open(&r, page), "the tab closed");
    assert_eq!(
        hidden(&r, offscreen),
        None,
        "an idle window left empty closes, so it never holds its profile"
    );
}

#[test]
fn a_cleanup_that_skips_a_reserved_window_closes_it_when_the_request_ends() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let waiting = open_background(&r, &window, "https://waiting.example");
    let waiting_page = r.app.engine_tab(&waiting).expect("a page");
    owns_from_shown_slots(&r);
    hold_second_ownership_check(&r, waiting_page);
    let client = asking(r.path.clone(), waiting.to_string());
    assert!(wait_pumping(
        &r,
        || !r.engine.gate().held().is_empty(),
        Duration::from_secs(10)
    ));
    let offscreen = offscreen_window_of(&r).expect("the reserved window");
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(
        hidden(&r, offscreen),
        Some(HiddenState::Reserved(1)),
        "cleanup leaves a reserved window alone"
    );
    r.engine.gate().stop_holding();
    r.engine.gate().release_all();
    assert!(wait_pumping(
        &r,
        || client.is_finished(),
        Duration::from_secs(10)
    ));
    let reply = client.join().unwrap();
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    pump(&r.app);
    assert!(
        !page_open(&r, waiting_page),
        "the cleanup the reservation held back runs when it ends"
    );
    assert_eq!(hidden(&r, offscreen), None);
}

#[test]
fn a_hidden_window_whose_close_event_was_lost_is_settled_from_the_engine_after_an_overflow() {
    let engine = MockBrowserEngine::with_bus(ardia_engine::EventBus::with_capacity(32));
    engine.run_with_args(&[]).expect("the mock starts");
    let r = running_on(engine);
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_window_closes(offscreen, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert!(!page_open(&r, page));
    assert_eq!(hidden(&r, offscreen), Some(HiddenState::Closing));
    r.engine.hold_window_closes(offscreen, false);
    r.app.tick_hidden_windows_at(r.later());
    flood_past_overflow(&r.engine, page);
    pump(&r.app);
    assert_eq!(
        hidden(&r, offscreen),
        None,
        "the engine says the window is gone, so the lost WindowClosed doesn't keep it"
    );
}

#[test]
fn a_quit_pauses_hidden_window_closes_and_a_cancelled_quit_resumes_them() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_closes(page, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(closes_of(&r.engine, page), 1);
    r.engine.emit(EngineEvent::WillShutDown);
    pump(&r.app);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        1,
        "nothing is asked while quitting"
    );
    r.engine.emit(EngineEvent::QuitCancelled);
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        2,
        "a cancelled quit asks again at once"
    );
    r.engine.hold_closes(page, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(hidden(&r, offscreen), None);
}

#[test]
fn a_quit_begun_and_cancelled_within_one_pump_still_resumes_the_closes() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_closes(page, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(closes_of(&r.engine, page), 1);
    r.engine.emit(EngineEvent::WillShutDown);
    r.engine.emit(EngineEvent::QuitCancelled);
    pump(&r.app);
    assert!(
        !r.app.is_shutting_down(),
        "replaying the quit after its cancellation doesn't quit again"
    );
    assert_eq!(closes_of(&r.engine, page), 2, "the cancellation asks again");
    r.engine.hold_closes(page, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(hidden(&r, offscreen), None);
}

#[test]
fn a_cancelled_quit_lost_in_an_overflow_still_resumes_the_closes() {
    let engine = MockBrowserEngine::with_bus(ardia_engine::EventBus::with_capacity(32));
    engine.run_with_args(&[]).expect("the mock starts");
    let r = running_on(engine);
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    r.engine.hold_closes(page, true);
    r.app.begin_offscreen_cleanup();
    pump(&r.app);
    assert_eq!(closes_of(&r.engine, page), 1);
    r.engine.emit(EngineEvent::WillShutDown);
    pump(&r.app);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        1,
        "nothing is asked while quitting"
    );
    r.engine.emit(EngineEvent::QuitCancelled);
    flood_past_overflow(&r.engine, page);
    pump(&r.app);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert!(
        closes_of(&r.engine, page) >= 2,
        "the owner reads the shutdown state itself, so a lost cancellation can't strand it"
    );
    r.engine.hold_closes(page, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(hidden(&r, offscreen), None);
}

#[test]
fn a_tab_whose_removal_was_lost_while_listing_failed_is_settled_once_the_listing_recovers() {
    let r = running();
    r.open(&r.main_window(), "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    control_status(&r, 1);
    r.engine.fail_tab_listing(offscreen, true);
    r.engine.remove_tab_losing_its_events(page);
    r.engine.emit(EngineEvent::EventsDropped {
        count: 1,
        resync: true,
    });
    pump(&r.app);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        hidden(&r, offscreen),
        Some(HiddenState::Idle),
        "a failed listing leaves an idle window until a retry can confirm it is empty"
    );
    r.engine.fail_tab_listing(offscreen, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert_eq!(
        hidden(&r, offscreen),
        None,
        "the next retry lists the window empty, closes it and sees it gone"
    );
}

#[test]
fn cleanup_never_closes_a_moved_tab_when_the_hidden_window_listing_fails() {
    let r = running();
    let shown = r.main_window();
    r.open(&shown, "https://shown.example");
    owns_from_shown_slots(&r);
    let (_hidden, page) = moved_off_screen(&r, "https://hidden.example");
    let offscreen = offscreen_window_of(&r).expect("an off-screen window");
    let shown = r.app.engine_window(&shown).unwrap();
    r.engine.fail_tab_listing(offscreen, true);
    r.engine.adopt_tab(shown, page).unwrap();

    r.app.begin_offscreen_cleanup();
    assert!(page_open(&r, page));
    assert_eq!(closes_of(&r.engine, page), 0);
    assert_eq!(hidden(&r, offscreen), Some(HiddenState::Closing));
    pump(&r.app);
    assert!(page_open(&r, page));
    assert_eq!(hidden(&r, offscreen), Some(HiddenState::Closing));

    r.engine.fail_tab_listing(offscreen, false);
    r.app.tick_hidden_windows_at(r.later());
    pump(&r.app);
    assert!(page_open(&r, page));
    assert_eq!(hidden(&r, offscreen), None);
}

#[test]
fn a_tab_the_user_has_seen_is_refused_off_screen_after_they_switch_away() {
    let r = running();
    let window = r.main_window();
    let seen = r.open(&window, "https://seen.example");
    r.open(&window, "https://now.example");
    assert_ne!(
        r.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|t| t.id.clone()),
        Some(seen.clone())
    );
    owns_from_shown_slots(&r);
    let seen_id = seen.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": seen_id })));
    assert_eq!(
        error(&reply),
        (
            "refused".into(),
            "That tab has been shown in a window, so it can't go off-screen.".into()
        ),
        "{reply}"
    );
    assert!(r.app.store().snapshot().tab(seen.as_str()).is_some());
}

#[test]
fn a_declined_quit_leaves_the_off_screen_window_and_its_tabs_alone() {
    let r = running();
    let window = r.main_window();
    r.open(&window, "https://shown.example");
    let hidden = open_background(&r, &window, "https://hidden.example");
    let page = r.app.engine_tab(&hidden).expect("a page");
    owns_from_shown_slots(&r);
    let hidden_id = hidden.to_string();
    let reply = r.talk(move |c| c.call("offscreen", json!({ "tab": hidden_id })));
    assert_eq!(reply["result"]["ok"], true, "{reply}");
    let offscreen = r
        .engine
        .calls()
        .into_iter()
        .find_map(|call| match call {
            MockCall::Window(w, ardia_engine::WindowCommand::SetInternal { on: true }) => Some(w),
            _ => None,
        })
        .expect("an off-screen window");
    r.engine
        .emit(EngineEvent::WindowCloseCancelled { window: offscreen });
    pump(&r.app);
    assert_eq!(
        closes_of(&r.engine, page),
        0,
        "the off-screen page stays open"
    );
    let window_closed = r.engine.calls().into_iter().any(|call| {
        matches!(call, MockCall::Window(w, ardia_engine::WindowCommand::Close) if w == offscreen)
    });
    assert!(!window_closed, "the off-screen window stays");
}

#[test]
fn tabs_handoff_raises_the_tab_and_answers_when_the_person_finishes() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://bank.example/login");
    let other = r.open(&window, "https://other.example/");
    r.app
        .dispatch_action(Action::ActivateTab { tab: other })
        .unwrap();
    pump(&r.app);
    let id = tab.to_string();
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({
            "tab": id,
            "reason": "  Solve\n the   CAPTCHA ",
            "doneHint": "when your account opens"
        }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let card = r.app.handoff_card(&tab).expect("a handoff card");
    assert_eq!(card.site, "bank.example");
    assert_eq!(card.reason, "Solve the CAPTCHA");
    assert_eq!(card.hint.as_deref(), Some("when your account opens"));
    let state = r.app.store().snapshot();
    assert_eq!(
        state
            .active_tab(window.as_str())
            .map(|shown| shown.id.clone()),
        Some(tab.clone()),
        "the tab the person must finish is the one shown"
    );
    press(&r, tab.clone(), card.id, true);
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    assert_eq!(reply["result"]["url"], "https://bank.example/login");
    assert!(reply["result"]["waitedMs"].as_u64().is_some());
    assert!(!r.app.handoff_held(&tab), "the card goes with the answer");
    staying.leave();
}

#[test]
fn a_handoff_cancelled_by_the_person_answers_cancelled() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://bank.example/");
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Sign in" }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let card = r.app.handoff_card(&tab).expect("a card");
    press(&r, tab, card.id, false);
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "cancelled", "{reply}");
    staying.leave();
}

#[test]
fn a_handoff_runs_out_of_time_and_a_background_instance_refuses_one_unless_a_test_shows_it() {
    let r = running();
    let tab = r.open(&r.main_window(), "https://slow.example/");
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Finish the check", "seconds": 1 }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "timeout", "{reply}");
    assert!(
        !r.app.handoff_held(&tab),
        "the card goes when time runs out"
    );
    staying.leave();

    let background = running_in(CoordinatorConfig {
        background: true,
        ..CoordinatorConfig::default()
    });
    let tab = background.open(&background.main_window(), "https://bank.example/");
    let id = tab.to_string();
    let reply = background.talk(move |client| {
        client.call(
            "tabs.handoff",
            json!({ "tab": id, "reason": "Solve the CAPTCHA" }),
        )
    });
    let (code, message) = error(&reply);
    assert_eq!(code, "refused", "{reply}");
    assert!(message.contains("background"), "{message}");

    background.app.set_control_policy(Policy {
        same_user_is_enough: true,
        handoff_in_background: true,
        ..Policy::default()
    });
    let shown = calling_and_staying(
        background.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Solve the CAPTCHA", "seconds": 1 }),
    );
    assert!(wait_pumping(
        &background,
        || background.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let reply = shown.reply_while_pumping(&background);
    assert_eq!(reply["result"]["outcome"], "timeout", "{reply}");
    shown.leave();
}

#[test]
fn a_handoff_ends_when_its_tab_closes_or_its_connection_leaves() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://bank.example/");
    let closing = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Solve the CAPTCHA" }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    r.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        })
        .unwrap();
    pump(&r.app);
    let reply = closing.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "closed", "{reply}");
    assert_eq!(reply["result"]["url"], Value::Null);
    closing.leave();

    let tab = r.open(&window, "https://second.example/");
    let id = tab.to_string();
    let leaving = staying(r.path.clone(), move |client: &mut Client| {
        client.send("tabs.handoff", json!({ "tab": id, "reason": "Sign in" }));
        Value::Null
    });
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let hung_up = Instant::now();
    leaving.leave();
    assert!(
        wait_pumping(&r, || !r.app.handoff_held(&tab), Duration::from_secs(2)),
        "a connection that hangs up takes the card away at once, not after the answer timeout"
    );
    assert!(
        hung_up.elapsed() < Duration::from_secs(1),
        "the card went {:?} after the hang-up",
        hung_up.elapsed()
    );
}

#[test]
fn a_handoff_whose_client_closes_only_its_writing_half_waits_for_the_person() {
    let r = running();
    let tab = r.open(&r.main_window(), "https://bank.example/");
    let id = tab.to_string();
    let half_closed = staying(r.path.clone(), move |client: &mut Client| {
        let asked = client.send("tabs.handoff", json!({ "tab": id, "reason": "Sign in" }));
        client
            .writer
            .shutdown(std::net::Shutdown::Write)
            .expect("close the writing half");
        client.reply_to(asked)
    });
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let _ = wait_pumping(
        &r,
        || !r.app.handoff_held(&tab),
        ardia_app::ipc::socket::ANSWER_TIMEOUT + Duration::from_secs(1),
    );
    let card = r
        .app
        .handoff_card(&tab)
        .expect("the card outlasts the answer timeout while the client still reads");
    press(&r, tab, card.id, true);
    let reply = half_closed.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    half_closed.leave();
}

#[test]
fn a_handoff_for_one_second_written_as_a_decimal_waits_one_second() {
    let r = running();
    let tab = r.open(&r.main_window(), "https://bank.example/");
    let started = Instant::now();
    let waiting = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Solve the CAPTCHA", "seconds": 1.0 }),
    );
    let reply = waiting.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "timeout", "{reply}");
    assert!(
        reply["result"]["waitedMs"].as_u64().unwrap_or_default() >= 950,
        "it waits the second it was given: {reply}"
    );
    assert!(started.elapsed() < Duration::from_secs(10), "{reply}");
    waiting.leave();
}

#[test]
fn a_tab_already_handed_over_is_refused_without_moving_the_person() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://bank.example/");
    let other = r.open(&window, "https://other.example/");
    let first = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Solve the CAPTCHA" }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    r.app
        .dispatch_action(Action::ActivateTab { tab: other.clone() })
        .unwrap();
    pump(&r.app);
    let id = tab.to_string();
    let reply = r.talk(move |client| {
        client.call(
            "tabs.handoff",
            json!({ "tab": id, "reason": "Solve it again" }),
        )
    });
    let (code, message) = error(&reply);
    assert_eq!(code, "refused", "{reply}");
    assert!(message.contains("already"), "{message}");
    assert_eq!(
        r.app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|shown| shown.id.clone()),
        Some(other),
        "a refused handoff leaves the person where they are"
    );
    let card = r.app.handoff_card(&tab).expect("the first card stays");
    assert_eq!(card.reason, "Solve the CAPTCHA");
    press(&r, tab, card.id, true);
    let reply = first.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    first.leave();
}

#[derive(Default)]
struct Notes {
    active: bool,
    denied: bool,
    posted: std::sync::Mutex<Vec<(String, String, String)>>,
    removed: std::sync::Mutex<Vec<String>>,
}

impl ardia_app::notifications::Notifier for Notes {
    fn post(&self, id: &str, title: &str, body: &str) {
        self.posted
            .lock()
            .unwrap()
            .push((id.into(), title.into(), body.into()));
    }

    fn remove(&self, ids: &[String]) {
        self.removed.lock().unwrap().extend_from_slice(ids);
    }

    fn app_active(&self) -> bool {
        self.active
    }

    fn allows_posts(&self, answer: Box<dyn FnOnce(bool) + Send>) {
        answer(!self.denied);
    }
}

fn noted(notes: Notes) -> (Running, Arc<Notes>) {
    let r = running();
    let notes = Arc::new(notes);
    assert!(r.app.use_notifier(notes.clone()));
    (r, notes)
}

fn linger(r: &Running) {
    let _ = wait_pumping(r, || false, Duration::from_millis(300));
}

fn handed(r: &Running, tab: &TabId, reason: &str) -> Staying {
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": reason }),
    );
    assert!(wait_pumping(
        r,
        || r.app.handoff_held(tab),
        Duration::from_secs(10)
    ));
    staying
}

fn finish(r: &Running, tab: &TabId, staying: Staying, done: bool) -> Value {
    let card = r.app.handoff_card(tab).expect("a card");
    press(r, tab.clone(), card.id, done);
    let reply = staying.reply_while_pumping(r);
    staying.leave();
    reply
}

#[test]
fn a_handoff_posts_no_notice_while_the_person_is_looking_at_ardia() {
    let (r, notes) = noted(Notes {
        active: true,
        ..Notes::default()
    });
    let window = r.main_window();
    r.app.follow_platform_focus(Some(&window));
    let tab = r.open(&window, "https://bank.example/");
    let staying = handed(&r, &tab, "Solve the CAPTCHA");
    linger(&r);
    assert!(notes.posted.lock().unwrap().is_empty());
    let reply = finish(&r, &tab, staying, true);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    assert!(notes.removed.lock().unwrap().is_empty());
}

#[test]
fn a_handoff_behind_another_app_posts_one_notice_and_the_next_replaces_it() {
    let (r, notes) = noted(Notes::default());
    let window = r.main_window();
    let first = r.open(&window, "https://bank.example/login");
    let second = r.open(&window, "https://mail.example/");
    let first_call = handed(&r, &first, "Solve the CAPTCHA");
    assert!(wait_pumping(
        &r,
        || notes.posted.lock().unwrap().len() == 1,
        Duration::from_secs(5)
    ));
    linger(&r);
    {
        let posted = notes.posted.lock().unwrap();
        assert_eq!(posted.len(), 1, "one notice per handoff: {posted:?}");
        assert_eq!(posted[0].0, "handoff:card");
        assert_eq!(posted[0].1, "Your turn in bank.example");
        assert_eq!(posted[0].2, "Solve the CAPTCHA");
    }
    let second_call = handed(&r, &second, "Enter the code");
    assert!(wait_pumping(
        &r,
        || notes.posted.lock().unwrap().len() == 2,
        Duration::from_secs(5)
    ));
    {
        let posted = notes.posted.lock().unwrap();
        assert_eq!(posted[1].0, posted[0].0, "the second replaces the first");
        assert_eq!(posted[1].1, "Your turn in mail.example");
    }
    let reply = finish(&r, &first, first_call, true);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    assert!(
        notes.removed.lock().unwrap().is_empty(),
        "the notice now speaks for the second handoff"
    );
    let reply = finish(&r, &second, second_call, false);
    assert_eq!(reply["result"]["outcome"], "cancelled", "{reply}");
    assert_eq!(*notes.removed.lock().unwrap(), ["handoff:card".to_owned()]);
}

#[test]
fn a_handoff_without_notification_permission_posts_nothing_and_still_answers() {
    let (r, notes) = noted(Notes {
        denied: true,
        ..Notes::default()
    });
    let tab = r.open(&r.main_window(), "https://bank.example/");
    let staying = handed(&r, &tab, "Solve the CAPTCHA");
    linger(&r);
    assert!(notes.posted.lock().unwrap().is_empty());
    let reply = finish(&r, &tab, staying, true);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
}

#[test]
fn a_handoff_that_becomes_active_before_the_permission_callback_posts_no_notice() {
    use std::sync::atomic::{AtomicBool, Ordering};
    type AllowCallback = Box<dyn FnOnce(bool) + Send>;
    struct DeferredNotes {
        active: AtomicBool,
        pending: std::sync::Mutex<Vec<AllowCallback>>,
        posted: std::sync::Mutex<Vec<(String, String, String)>>,
    }
    impl ardia_app::notifications::Notifier for DeferredNotes {
        fn post(&self, id: &str, title: &str, body: &str) {
            self.posted
                .lock()
                .unwrap()
                .push((id.into(), title.into(), body.into()));
        }
        fn remove(&self, _ids: &[String]) {}
        fn app_active(&self) -> bool {
            self.active.load(Ordering::SeqCst)
        }
        fn allows_posts(&self, answer: Box<dyn FnOnce(bool) + Send>) {
            self.pending.lock().unwrap().push(answer);
        }
    }
    let r = running();
    let notes = Arc::new(DeferredNotes {
        active: AtomicBool::new(false),
        pending: std::sync::Mutex::new(Vec::new()),
        posted: std::sync::Mutex::new(Vec::new()),
    });
    assert!(r.app.use_notifier(notes.clone()));
    let tab = r.open(&r.main_window(), "https://bank.example/");
    let staying = handed(&r, &tab, "Solve the CAPTCHA");
    assert!(wait_pumping(
        &r,
        || !notes.pending.lock().unwrap().is_empty(),
        Duration::from_secs(5)
    ));
    notes.active.store(true, Ordering::SeqCst);
    r.app.follow_platform_focus(Some(&r.main_window()));
    let answers = std::mem::take(&mut *notes.pending.lock().unwrap());
    for callback in answers {
        callback(true);
    }
    linger(&r);
    assert!(notes.posted.lock().unwrap().is_empty());
    let reply = finish(&r, &tab, staying, true);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
}

#[test]
fn an_agent_held_tab_is_marked_and_its_last_point_shows_for_two_seconds() {
    use ardia_ui::UiHost;
    let r = running();
    r.engine.set_service_handler("ac_cli_click", |_, args| {
        Ok(json!({ "clicked": true, "point": [args["x"], args["y"]] }))
    });
    let window = r.main_window();
    let held = r.open(&window, "https://shop.example/");
    let other = r.open(&window, "https://other.example/");
    assert!(!r.app.agent_holds(&held));
    let (id, other_id) = (held.to_string(), other.to_string());
    let staying = staying(r.path.clone(), move |client| {
        let hold = client.call(
            "tabs.hold",
            json!({ "session": "agent", "tabs": [id, other_id], "untilDisconnect": true }),
        );
        let _ = client.call("tabs.click", json!({ "tab": id, "x": 40, "y": 60 }));
        hold
    });
    let hold = staying.reply_while_pumping(&r);
    assert!(hold.get("error").is_none(), "{hold}");
    assert!(wait_pumping(
        &r,
        || r.app.page_overlay(&held).cursor.is_some(),
        Duration::from_secs(5)
    ));
    assert!(r.app.agent_holds(&held) && r.app.agent_holds(&other));
    let overlay = r.app.page_overlay(&held);
    assert!(overlay.agent);
    assert_eq!(overlay.cursor, Some((40, 60)));
    assert_eq!(
        r.app.page_overlay(&other).cursor,
        None,
        "only where it acted"
    );
    r.advance(Duration::from_millis(2100));
    assert_eq!(r.app.page_overlay(&held).cursor, None, "the point fades");
    assert!(r.app.page_overlay(&held).agent, "the mark stays while held");
    staying.leave();
    assert!(wait_pumping(
        &r,
        || !r.app.agent_holds(&held) && !r.app.agent_holds(&other),
        Duration::from_secs(5)
    ));
    assert!(!r.app.page_overlay(&held).agent);
}

#[test]
fn a_ref_click_draws_its_resolved_point_and_refused_input_draws_nothing() {
    use ardia_ui::UiHost;
    let r = running();
    r.engine.set_service_handler("ac_cli_click", |_, args| {
        if args.get("ref") == Some(&json!("e6")) {
            Ok(json!({ "clicked": true, "point": [120.4, 88.6] }))
        } else {
            Ok(json!({ "clicked": false, "blocked": true }))
        }
    });
    r.engine.set_service_handler("ac_tab_input", |_, _| {
        Ok(json!({ "ok": false, "code": "not_inspectable", "reason": "blocked" }))
    });
    let tab = r.open(&r.main_window(), "https://shop.example/");
    let id = tab.to_string();
    let staying = staying(r.path.clone(), move |client| {
        client.call(
            "tabs.hold",
            json!({ "session": "agent", "tabs": [id], "untilDisconnect": true }),
        );
        let refused_click = client.call("tabs.click", json!({ "tab": id, "x": 15, "y": 25 }));
        let refused_input = client.call(
            "tabs.input",
            json!({ "tab": id, "action": "click", "x": 35, "y": 45 }),
        );
        json!({ "click": refused_click, "input": refused_input })
    });
    let replies = staying.reply_while_pumping(&r);
    assert_eq!(replies["click"]["result"]["clicked"], false, "{replies}");
    assert!(replies["input"].get("error").is_some(), "{replies}");
    assert_eq!(r.app.page_overlay(&tab).cursor, None);
    let ref_call = staying_ref_click(r.path.clone(), tab.to_string());
    let reply = ref_call.reply_while_pumping(&r);
    assert_eq!(reply["result"]["clicked"], true, "{reply}");
    assert!(wait_pumping(
        &r,
        || r.app.page_overlay(&tab).cursor == Some((120, 89)),
        Duration::from_secs(5)
    ));
    ref_call.leave();
    staying.leave();
}

fn staying_ref_click(path: std::path::PathBuf, id: String) -> Staying {
    staying(path, move |client| {
        client.call("tabs.click", json!({ "tab": id, "ref": "e6" }))
    })
}

#[test]
fn a_disconnect_clears_the_agents_point_at_once() {
    use ardia_ui::UiHost;
    let r = running();
    r.engine.set_service_handler("ac_tab_input", |_, args| {
        if args.get("prime") == Some(&Value::Bool(true)) {
            Ok(json!({ "painted": true, "token": 1 }))
        } else {
            Ok(json!({ "acked": true, "viewport": { "width": 800, "height": 600 } }))
        }
    });
    let tab = r.open(&r.main_window(), "https://shop.example/");
    let id = tab.to_string();
    let staying = staying(r.path.clone(), move |client| {
        client.call(
            "tabs.hold",
            json!({ "session": "agent", "tabs": [id], "untilDisconnect": true }),
        );
        client.call(
            "tabs.input",
            json!({ "tab": id, "action": "click", "x": 5, "y": 6 }),
        )
    });
    let _ = staying.reply_while_pumping(&r);
    assert!(wait_pumping(
        &r,
        || r.app.page_overlay(&tab).cursor == Some((5, 6)),
        Duration::from_secs(5)
    ));
    staying.leave();
    assert!(wait_pumping(
        &r,
        || {
            let overlay = r.app.page_overlay(&tab);
            !overlay.agent && overlay.cursor.is_none()
        },
        Duration::from_secs(5)
    ));
}

#[test]
fn a_private_tab_is_never_marked_for_the_agent() {
    use ardia_ui::UiHost;
    let r = running();
    let before = r.app.store().snapshot().window_order.clone();
    r.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: Some("https://private.example/".into()),
            frame: None,
        })
        .unwrap();
    pump(&r.app);
    let state = r.app.store().snapshot();
    let private = state
        .window_order
        .iter()
        .find(|w| !before.contains(w))
        .and_then(|w| state.window(w.as_str()))
        .map(|w| w.tab_ids[0].clone())
        .expect("a private tab");
    let id = private.to_string();
    let _ = r.talk(move |client| {
        client.call(
            "tabs.hold",
            json!({ "session": "agent", "tabs": [id], "untilDisconnect": true }),
        )
    });
    assert!(!r.app.agent_holds(&private));
    assert!(!r.app.page_overlay(&private).agent);
}

fn press(r: &Running, tab: TabId, id: String, done: bool) {
    ardia_ui::UiHost::answer_handoff(&*r.app, tab, id, done);
}

#[test]
fn a_handoff_on_a_frozen_pinned_copy_puts_the_card_on_the_page_the_person_sees() {
    let (state, _, second) = super::pin_handoff::shared_pin_state();
    let r = running_seeded(
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        state,
    );
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": "pin-b", "reason": "Approve the sign-in" }),
    );
    let live = TabId::new("pin-a");
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&live),
        Duration::from_secs(10)
    ));
    let state = r.app.store().snapshot();
    assert_eq!(
        state
            .active_tab(second.as_str())
            .map(|shown| shown.id.clone()),
        Some(live.clone()),
        "the live page moved into the window the person was sent to"
    );
    assert!(!r.app.handoff_held(&TabId::new("pin-b")));
    let card = r
        .app
        .handoff_card(&live)
        .expect("the card is on the shown page");
    assert_eq!(card.site, "mail.example.com");
    press(&r, live, card.id, true);
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    assert_eq!(reply["result"]["tab"], "pin-a", "{reply}");
    staying.leave();
}

type Queue = std::rc::Rc<std::cell::RefCell<Vec<ardia_app::coordinator::LocalTask>>>;

fn queued_runner(r: &Running) -> Queue {
    let queue: Queue = Default::default();
    let sink = queue.clone();
    r.app
        .attach_spawner(move |task| sink.borrow_mut().push(task));
    queue
}

fn run_queued(queue: &Queue) {
    let waker = futures::task::noop_waker();
    let mut context = std::task::Context::from_waker(&waker);
    let tasks: Vec<_> = queue.borrow_mut().drain(..).collect();
    for mut task in tasks {
        if task.as_mut().poll(&mut context).is_pending() {
            queue.borrow_mut().push(task);
        }
    }
}

#[test]
fn a_handoff_waits_for_a_pinned_page_already_moving_and_puts_the_card_where_it_lands() {
    let (state, first, second) = super::pin_handoff::shared_pin_state();
    let r = running_seeded(
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        state,
    );
    let queue = queued_runner(&r);
    let live = TabId::new("pin-a");
    let copy = TabId::new("pin-b");
    r.app
        .dispatch_action(Action::ActivateTab { tab: copy.clone() })
        .unwrap();
    pump(&r.app);
    assert_eq!(
        r.app
            .store()
            .snapshot()
            .tab("pin-a")
            .map(|t| t.window_id.clone()),
        Some(first.clone()),
        "the click's pin move waits on its picture"
    );
    let staying = queued_and_staying(
        &r,
        "tabs.handoff",
        json!({ "tab": "pin-a", "reason": "Approve the sign-in" }),
    );
    pump(&r.app);
    assert!(wait_pumping(
        &r,
        || {
            run_queued(&queue);
            r.app.handoff_held(&live)
        },
        Duration::from_secs(10)
    ));
    run_queued(&queue);
    pump(&r.app);
    let state = r.app.store().snapshot();
    assert_eq!(
        state.tab("pin-a").map(|t| t.window_id.clone()),
        Some(second.clone()),
        "the person's click still moved the live page"
    );
    assert_eq!(state.tab("pin-b").map(|t| t.window_id.clone()), Some(first));
    assert_eq!(
        state.focus_order.first(),
        Some(&second),
        "the person is sent to the window that now holds the live page"
    );
    assert_eq!(
        state.active_tab(second.as_str()).map(|t| t.id.clone()),
        Some(live.clone())
    );
    assert!(!r.app.handoff_held(&copy));
    let card = r
        .app
        .handoff_card(&live)
        .expect("the card is on the live page");
    press(&r, live, card.id, true);
    let deadline = Instant::now() + Duration::from_secs(15);
    let reply = loop {
        run_queued(&queue);
        if let Ok(reply) = staying.replies.try_recv() {
            break reply;
        }
        assert!(Instant::now() < deadline, "no reply");
        pump(&r.app);
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    assert_eq!(reply["result"]["tab"], "pin-a", "{reply}");
    staying.leave();
}

#[test]
fn a_handoff_whose_control_ends_while_a_pinned_page_moves_never_shows_a_card() {
    let (state, first, second) = super::pin_handoff::shared_pin_state();
    let r = running_seeded(
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        state,
    );
    let queue = queued_runner(&r);
    let live = TabId::new("pin-a");
    let copy = TabId::new("pin-b");
    r.app
        .dispatch_action(Action::ActivateTab { tab: copy.clone() })
        .unwrap();
    pump(&r.app);
    let staying = queued_and_staying(
        &r,
        "tabs.handoff",
        json!({ "tab": "pin-a", "reason": "Approve the sign-in" }),
    );
    pump(&r.app);
    assert!(
        !r.app.handoff_held(&live) && !queue.borrow().is_empty(),
        "the handoff waits for the pinned page to land"
    );
    let focus_before = r.app.store().snapshot().focus_order.clone();
    r.app
        .dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliControl", false),
            from_sync: false,
        })
        .expect("control off");
    let landed = || {
        r.app
            .store()
            .snapshot()
            .tab("pin-a")
            .is_some_and(|t| t.window_id == second)
    };
    assert!(wait_pumping(
        &r,
        || {
            run_queued(&queue);
            landed()
        },
        Duration::from_secs(10)
    ));
    for _ in 0..3 {
        run_queued(&queue);
        pump(&r.app);
    }
    assert!(
        !r.app.handoff_held(&live) && !r.app.handoff_held(&copy),
        "no handoff starts after control ended"
    );
    assert!(r.app.handoff_card(&live).is_none());
    assert!(r.app.handoff_card(&copy).is_none());
    let state = r.app.store().snapshot();
    assert_eq!(
        state.focus_order, focus_before,
        "no window is raised for a handoff nobody waits on"
    );
    assert_eq!(state.tab("pin-b").map(|t| t.window_id.clone()), Some(first));
    let _ = staying.leave.send(());
    let _ = staying.client.join();
}

#[test]
fn a_little_ardia_tab_is_refused_without_moving_the_person() {
    let r = running();
    let main = r.main_window();
    let shown = r.open(&main, "https://other.example/");
    let little = r
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://bank.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .expect("a Little Ardia window");
    pump(&r.app);
    let tab = r
        .app
        .store()
        .snapshot()
        .active_tab(little.as_str())
        .map(|t| t.id.clone())
        .expect("its tab");
    let before = r.app.store().snapshot().focus_order.clone();
    let id = tab.to_string();
    let reply = r
        .talk(move |client| client.call("tabs.handoff", json!({ "tab": id, "reason": "Sign in" })));
    let (code, message) = error(&reply);
    assert_eq!(code, "refused", "{reply}");
    assert!(message.contains("Little Ardia"), "{message}");
    assert!(!r.app.handoff_held(&tab));
    let state = r.app.store().snapshot();
    assert_eq!(state.focus_order, before, "focus stays put");
    assert_eq!(
        state.active_tab(main.as_str()).map(|t| t.id.clone()),
        Some(shown)
    );
}

#[test]
fn the_card_names_the_site_the_tab_is_on_now() {
    let r = running();
    let tab = r.open(&r.main_window(), "https://bank.example/login");
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Approve the sign-in" }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    r.app
        .dispatch_action(Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::actions::PageUpdate {
                url: Some("https://login.idp.example/authorize".into()),
                title: Some("bank.example".into()),
                ..Default::default()
            },
        })
        .unwrap();
    pump(&r.app);
    let card = r
        .app
        .handoff_card(&tab)
        .expect("the card stays across the redirect");
    assert_eq!(card.site, "login.idp.example");
    r.app
        .dispatch_action(Action::UpdatePage {
            tab: tab.clone(),
            update: ardia_state::actions::PageUpdate {
                url: Some("about:blank".into()),
                title: Some("bank.example".into()),
                ..Default::default()
            },
        })
        .unwrap();
    pump(&r.app);
    let card = r.app.handoff_card(&tab).expect("the card");
    assert_eq!(
        card.site, "this page",
        "a page's title never names the site"
    );
    press(&r, tab, card.id, false);
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "cancelled", "{reply}");
    staying.leave();
}

#[test]
fn a_handoff_outlives_a_page_ardia_rebuilds_and_ends_with_a_page_that_closes_its_tab() {
    let r = running();
    let window = r.main_window();
    let work = r
        .app
        .dispatch_action(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .unwrap()
        .profile
        .expect("a work profile");
    r.app
        .dispatch_action(Action::SwitchProfile {
            window: window.clone(),
            profile: work.clone(),
        })
        .unwrap();
    pump(&r.app);
    let tab = r.open(&window, "https://bank.example/");
    let staying = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": tab.to_string(), "reason": "Solve the CAPTCHA" }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&tab),
        Duration::from_secs(10)
    ));
    let page = r.app.engine_tab(&tab).expect("a page");
    let stale = r.app.engine_profile(&work).expect("work is loaded");
    r.engine.release_profile(stale).unwrap();
    r.engine.emit(EngineEvent::TabWillClose { tab: page });
    pump(&r.app);
    assert!(
        r.app.store().snapshot().tab(tab.as_str()).is_some(),
        "Ardia keeps the tab and rebuilds its page"
    );
    assert!(
        r.app.handoff_held(&tab),
        "the card belongs to the tab, not to the page under it"
    );
    let page = r.app.engine_tab(&tab).expect("a rebuilt page");
    r.engine.emit(EngineEvent::TabWillClose { tab: page });
    pump(&r.app);
    assert!(r.app.store().snapshot().tab(tab.as_str()).is_none());
    let reply = staying.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "closed", "{reply}");
    staying.leave();
}

#[test]
fn a_pinned_copy_is_refused_while_its_live_page_is_handed_over_and_nothing_moves() {
    let (state, first, second) = super::pin_handoff::shared_pin_state();
    let r = running_seeded(
        MockBrowserEngine::started(),
        CoordinatorConfig::default(),
        state,
    );
    let live = TabId::new("pin-a");
    let held = calling_and_staying(
        r.path.clone(),
        "tabs.handoff",
        json!({ "tab": "pin-a", "reason": "Approve the sign-in" }),
    );
    assert!(wait_pumping(
        &r,
        || r.app.handoff_held(&live),
        Duration::from_secs(10)
    ));
    let before = r.app.store().snapshot();
    let reply = r.talk(|client| {
        client.call(
            "tabs.handoff",
            json!({ "tab": "pin-b", "reason": "Approve it here too" }),
        )
    });
    let (code, message) = error(&reply);
    assert_eq!(code, "refused", "{reply}");
    assert!(message.contains("already"), "{message}");
    let after = r.app.store().snapshot();
    assert_eq!(
        after.tabs[&live].window_id, first,
        "the live page stays put"
    );
    assert_eq!(
        after.active_tab(second.as_str()).map(|t| t.id.clone()),
        before.active_tab(second.as_str()).map(|t| t.id.clone()),
        "the other window keeps the tab it showed"
    );
    assert_eq!(after.focus_order, before.focus_order, "focus stays put");
    let card = r.app.handoff_card(&live).expect("the first card stays");
    press(&r, live, card.id, true);
    let reply = held.reply_while_pumping(&r);
    assert_eq!(reply["result"]["outcome"], "done", "{reply}");
    held.leave();
}

#[test]
fn track_b_socket_methods_forward_delta_network_som_and_act_cleanly() {
    let r = running();
    let window = r.main_window();
    let tab = r.open(&window, "https://agent.example/start");
    r.engine
        .set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
    r.engine.set_service_handler("ac_cli_snapshot", |_, args| {
        Ok(json!({
            "snapshotGen": 2,
            "frameId": "MAIN-1",
            "mainNavSeq": 1,
            "unchanged": true,
            "fullRequired": false,
            "seenSinceGen": args.get("sinceGen").cloned().unwrap_or(Value::Null),
            "seenMaxDeltaBytes": args.get("maxDeltaBytes").cloned().unwrap_or(Value::Null),
        }))
    });
    r.engine
        .set_service_handler("ac_cli_page_delta", |_, args| {
            Ok(json!({
                "snapshotGen": 3,
                "baseGen": args.get("sinceGen").cloned().unwrap_or(Value::Null),
                "frameId": "MAIN-1",
                "mainNavSeq": 1,
                "unchanged": false,
                "fullRequired": false,
                "added": [],
                "changed": [],
                "removed": [],
            }))
        });
    r.engine
        .set_service_handler("ac_cli_network_delta", |_, args| {
            Ok(json!({
                "entries": [{ "seq": 1, "url": "https://u:p@api.example/x?token=abc", "status": 500, "failed": true, "slow": false }],
                "generation": 1,
                "reset": false,
                "next": 1,
                "last": 1,
                "dropped": 0,
                "withheld": 0,
                "failed": 1,
                "slow": 0,
                "more": false,
                "seenAfter": args.get("after").cloned().unwrap_or(Value::Null),
                "seenLimit": args.get("limit").cloned().unwrap_or(Value::Null),
            }))
        });
    r.engine
        .set_service_handler("ac_cli_screenshot", |_, args| {
            Ok(json!({
                "unchanged": args.get("ifHashMatches").is_some(),
                "bitmapHash": "0123456789abcdef0123456789abcdef",
                "hash": "0123456789abcdef0123456789abcdef",
                "boxes": [{ "ref": "e1", "x": 10, "y": 20, "width": 80, "height": 30 }],
                "width": 640,
                "height": 360,
                "hidden": false,
                "freshFrame": true,
                "seenRef": args.get("ref").cloned().unwrap_or(Value::Null),
                "seenMarks": args.get("marks").cloned().unwrap_or(Value::Null),
            }))
        });
    r.engine
        .set_service_handler("ac_cli_act", |_, args| {
            Ok(json!({
                "ok": true,
                "action": args.get("action").cloned().unwrap_or(Value::Null),
                "inputDelivered": true,
                "presented": true,
                "url": "https://agent.example/next",
                "title": "Next",
                "navigated": true,
                "navigatedUrl": "https://agent.example/next",
                "consoleDelta": { "entries": [{ "seq": 1, "text": "token=secret123", "source": "https://u:p@agent.example/app.js?k=1" }] },
                "networkDelta": { "entries": [{ "seq": 2, "url": "https://u:p@api.example/fail?secret=1" }] },
                "pageDelta": { "snapshotGen": 4, "frameId": "MAIN-1", "mainNavSeq": 2, "unchanged": false, "fullRequired": false },
                "seenRef": args.get("ref").cloned().unwrap_or(Value::Null),
                "seenPoints": args.get("points").cloned().unwrap_or(Value::Null),
                "seenMode": args.get("mode").cloned().unwrap_or(Value::Null),
                "seenDelayMs": args.get("delayMs").cloned().unwrap_or(Value::Null),
            }))
        });

    let tab_id = tab.to_string();
    let replies = r.talk(move |c| {
        vec![
            c.call(
                "tabs.snapshot",
                json!({ "tab": tab_id, "sinceGen": 1, "maxDeltaBytes": 32768 }),
            ),
            c.call(
                "tabs.pageDelta",
                json!({ "tab": tab_id, "sinceGen": 2, "interactiveOnly": true }),
            ),
            c.call(
                "tabs.networkDelta",
                json!({ "tab": tab_id, "after": 0, "limit": 25 }),
            ),
            c.call(
                "tabs.screenshot",
                json!({
                    "tab": tab_id,
                    "ref": "@e1",
                    "marks": true,
                    "ifHashMatches": "0123456789abcdef0123456789abcdef"
                }),
            ),
            c.call(
                "tabs.screenshot",
                json!({
                    "tab": tab_id,
                    "ref": "@e1",
                    "clip": { "x": 0, "y": 0, "width": 50, "height": 50 }
                }),
            ),
            c.call(
                "tabs.act",
                json!({ "tab": tab_id, "action": "click", "ref": "@e1", "settle": true }),
            ),
            c.call(
                "tabs.act",
                json!({ "tab": tab_id, "action": "navigate", "url": "" }),
            ),
            c.call(
                "tabs.act",
                json!({
                    "tab": tab_id,
                    "action": "clickBatch",
                    "points": [[10, 20], { "x": 30, "y": 40 }],
                    "mode": "stroke",
                    "delayMs": 15.0
                }),
            ),
        ]
    });

    assert_eq!(replies[0]["result"]["seenSinceGen"], 1, "{}", replies[0]);
    assert_eq!(replies[0]["result"]["seenMaxDeltaBytes"], 32768);
    assert_eq!(replies[0]["result"]["frameId"], "MAIN-1");
    assert_eq!(replies[0]["result"]["mainNavSeq"], 1);
    assert_eq!(replies[1]["result"]["baseGen"], 2, "{}", replies[1]);
    assert_eq!(replies[1]["result"]["snapshotGen"], 3);
    assert_eq!(replies[2]["result"]["seenAfter"], 0, "{}", replies[2]);
    assert_eq!(replies[2]["result"]["seenLimit"], 25);
    assert_eq!(replies[2]["result"]["failed"], 1);
    assert_eq!(
        replies[2]["result"]["entries"][0]["url"],
        "https://api.example/x"
    );
    assert_eq!(replies[3]["result"]["unchanged"], true, "{}", replies[3]);
    assert_eq!(replies[3]["result"]["seenRef"], "@e1");
    assert_eq!(replies[3]["result"]["seenMarks"], true);
    assert_eq!(replies[3]["result"]["boxes"][0]["ref"], "e1");
    assert_eq!(error(&replies[4]).0, "bad_request", "{}", replies[4]);
    assert_eq!(replies[5]["result"]["ok"], true, "{}", replies[5]);
    assert_eq!(replies[5]["result"]["inputDelivered"], true);
    assert_eq!(replies[5]["result"]["presented"], true);
    assert_eq!(replies[5]["result"]["navigated"], true);
    assert_eq!(replies[5]["result"]["seenRef"], "@e1");
    assert_eq!(
        replies[5]["result"]["consoleDelta"]["entries"][0]["text"],
        "token=[redacted]"
    );
    assert_eq!(
        replies[5]["result"]["consoleDelta"]["entries"][0]["source"],
        "https://agent.example/app.js"
    );
    assert_eq!(
        replies[5]["result"]["networkDelta"]["entries"][0]["url"],
        "https://api.example/fail"
    );
    assert_eq!(error(&replies[6]).0, "bad_request", "{}", replies[6]);
    assert_eq!(
        replies[7]["result"]["action"], "clickBatch",
        "{}",
        replies[7]
    );
    assert_eq!(
        replies[7]["result"]["seenPoints"],
        json!([[10, 20], { "x": 30, "y": 40 }])
    );
    assert_eq!(replies[7]["result"]["seenMode"], "stroke");
    assert_eq!(replies[7]["result"]["seenDelayMs"], 15);

    let file_tab = r.open(&window, "file:///tmp/secret.html");
    for method in ["tabs.pageDelta", "tabs.networkDelta", "tabs.act"] {
        let params = if method == "tabs.act" {
            json!({ "tab": file_tab.as_str(), "action": "press", "key": "Enter" })
        } else {
            json!({ "tab": file_tab.as_str() })
        };
        let got = Arc::new(std::sync::Mutex::new(None));
        let slot = Arc::clone(&got);
        ardia_app::control_ops::tab_engine::read_page_for_plugin(
            &r.app,
            method,
            params,
            Box::new(move |res| *slot.lock().unwrap() = Some(res)),
        );
        pump(&r.app);
        let err = got
            .lock()
            .unwrap()
            .take()
            .expect("plugin refusal")
            .unwrap_err();
        assert_eq!(err.code, "refused", "{method}");
    }
}
