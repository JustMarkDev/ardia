use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use ardia_app::control_ops::challenge::PROVIDERS;
use ardia_app::control_peer::Policy;
use ardia_app::control_scope::{ControlScope, Entered};
use ardia_app::ipc::socket::ControlServer;
use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::{
    BrowserEngine, EngineError, EngineEvent, EngineTabId, MockBrowserEngine, ServiceEvent,
};
use ardia_state::actions::{Action, NewTab};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::common::fresh_store;

const POLICY_OFF: &str = "DevTools is turned off for this tab by your administrator";

#[derive(Default)]
struct Page {
    main: Value,
    children: Vec<(String, Value)>,
    loaders: Vec<String>,
    frame_trees: usize,
    opened: usize,
    closed: usize,
    next_session: i64,
    contexts: HashMap<i64, Value>,
    refuse_open: Option<String>,
    commit_on_open: Option<EngineTabId>,
    live: usize,
    peak: usize,
    looked_at: std::collections::HashSet<String>,
}

fn row(provider: &str, kind: &str) -> usize {
    PROVIDERS
        .iter()
        .position(|r| r.provider == provider && r.kind == kind)
        .expect("a provider row")
}

fn facts(url: &str, hits: Value, solved: Value) -> Value {
    json!({ "url": url, "hits": hits, "solved": solved })
}

fn widget(provider: &str, kind: &str, frame: &str) -> Value {
    json!([{ "row": row(provider, kind), "box": { "x": 10, "y": 20, "width": 304, "height": 78 }, "frame": frame }])
}

fn nothing(url: &str) -> Value {
    facts(url, json!([]), json!([]))
}

struct Rig {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    page: Arc<Mutex<Page>>,
    _dir: tempfile::TempDir,
    _server: ControlServer,
    writer: UnixStream,
    lines: Receiver<Option<Value>>,
    events: Vec<Value>,
    next_id: u64,
    _scope: Entered,
}

impl Rig {
    fn new() -> Self {
        let scope = ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let store = Arc::new(fresh_store("challenge"));
        let config = CoordinatorConfig {
            data_dir: Some(dir.path().to_path_buf()),
            ..CoordinatorConfig::default()
        };
        let app = AppCoordinator::new(store, shared, config);
        app.set_waker(|| {});
        app.start();
        app.pump();
        app.set_control_policy(Policy {
            same_user_is_enough: true,
            ..Policy::default()
        });
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("cliControl", true),
            from_sync: false,
        })
        .expect("settings");
        for _ in 0..8 {
            app.pump();
        }
        let page = Arc::new(Mutex::new(Page {
            main: json!({ "url": "https://plain.example/", "hits": [], "solved": [] }),
            loaders: vec!["L1".into()],
            next_session: 40,
            ..Page::default()
        }));
        serve_page(&engine, &page);
        let path = dir.path().join("ArdiaControl.sock");
        let server = ControlServer::start(path.clone(), &app).expect("server");
        let stream = UnixStream::connect(&path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .expect("timeout");
        let writer = stream.try_clone().expect("clone");
        let (send, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stream);
            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).unwrap_or(0);
                let parsed = (read > 0).then(|| serde_json::from_str(&line).expect("json"));
                let ended = parsed.is_none();
                if send.send(parsed).is_err() || ended {
                    return;
                }
            }
        });
        let mut rig = Self {
            app,
            engine,
            page,
            _dir: dir,
            _server: server,
            writer,
            lines,
            events: Vec::new(),
            next_id: 0,
            _scope: scope,
        };
        rig.result("hello", json!({ "protocol": 4 }));
        rig
    }

    fn turn(&mut self) {
        self.app.pump();
        self.app.poll_parked();
        while let Ok(line) = self.lines.try_recv() {
            let line = line.expect("the socket stays open");
            if line.get("event").is_some() {
                self.events.push(line);
            } else {
                panic!("an unasked reply: {line}");
            }
        }
    }

    fn reply(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let line = json!({ "id": self.next_id, "method": method, "params": params });
        writeln!(self.writer, "{line}").expect("write");
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            self.app.pump();
            self.app.poll_parked();
            if let Ok(reply) = self.lines.try_recv() {
                let reply = reply.expect("the socket stays open");
                if reply.get("event").is_some() {
                    self.events.push(reply);
                    continue;
                }
                assert_eq!(reply["id"], json!(self.next_id));
                return reply;
            }
            assert!(Instant::now() < deadline, "no reply to {method}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let reply = self.reply(method, params);
        assert!(
            reply.get("error").is_none(),
            "{method} failed: {}",
            reply["error"]
        );
        reply["result"].clone()
    }

    fn challenge(&mut self, tab: &TabId) -> Value {
        self.result("tabs.challenge", json!({ "tab": tab.as_str() }))
    }

    fn wait_for_event(&mut self, name: &str, within: Duration) -> Value {
        let deadline = Instant::now() + within;
        loop {
            self.turn();
            if let Some(at) = self.events.iter().position(|e| e["event"] == name) {
                return self.events.remove(at);
            }
            assert!(Instant::now() < deadline, "no {name} event");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn idle(&mut self, for_how_long: Duration) {
        let until = Instant::now() + for_how_long;
        while Instant::now() < until {
            self.turn();
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn window(&self) -> WindowId {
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

    fn open(&self, url: &str) -> TabId {
        let outcome = self
            .app
            .dispatch_action(Action::NewTab {
                window: self.window(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .expect("tab");
        for _ in 0..4 {
            self.app.pump();
        }
        outcome.tab.expect("tab id")
    }

    fn private_tab(&self) -> TabId {
        let before = self.app.store().snapshot().window_order.clone();
        self.app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: Some("https://private.example/".into()),
                frame: None,
            })
            .expect("window");
        for _ in 0..4 {
            self.app.pump();
        }
        let state = self.app.store().snapshot();
        let window = state
            .window_order
            .iter()
            .find(|w| !before.contains(w))
            .cloned()
            .expect("a private window");
        state.window(window.as_str()).expect("window").tab_ids[0].clone()
    }

    fn sessions_left(&self) -> usize {
        let page = self.page.lock();
        page.opened - page.closed
    }
}

fn serve_page(engine: &Arc<MockBrowserEngine>, page: &Arc<Mutex<Page>>) {
    let opening = page.clone();
    let reloading = Arc::downgrade(engine);
    engine.set_service_handler("ac_cli_devtools_open", move |_, args| {
        let mut page = opening.lock();
        if let Some(message) = page.refuse_open.clone() {
            return Err(EngineError::Service {
                service: "ac_cli_devtools_open".into(),
                message,
            });
        }
        if let (Some(tab), Some(engine)) = (page.commit_on_open.take(), reloading.upgrade()) {
            engine.emit(EngineEvent::DocumentCommitted { tab });
        }
        page.opened += 1;
        page.live += 1;
        page.peak = page.peak.max(page.live);
        page.looked_at.insert(args["tab"].to_string());
        page.next_session += 1;
        Ok(json!({ "session": page.next_session, "targetId": "TARGET" }))
    });
    let closing = page.clone();
    engine.set_service_handler("ac_cli_devtools_close", move |_, _| {
        let mut page = closing.lock();
        page.closed += 1;
        page.live = page.live.saturating_sub(1);
        Ok(json!({ "closed": true }))
    });
    engine.set_service_handler("ac_cli_cancel", |_, _| Ok(json!({})));
    let sending = page.clone();
    let bus = Arc::downgrade(engine);
    engine.set_service_handler("ac_cli_devtools_send", move |_, args| {
        let method = args["method"].as_str().unwrap_or_default();
        let child = args["sessionId"].as_str().map(str::to_owned);
        let session = args["session"].clone();
        let mut page = sending.lock();
        match method {
            "Target.setAutoAttach" => {
                let children = page.children.clone();
                drop(page);
                if let Some(engine) = bus.upgrade() {
                    for (id, facts) in children {
                        engine.emit(EngineEvent::Service(ServiceEvent {
                            topic: "cliDevTools".into(),
                            profile: None,
                            off_the_record: false,
                            payload: json!({ "session": session, "method": "Target.attachedToTarget", "params": {
                                "sessionId": id,
                                "targetInfo": { "type": "iframe", "url": facts["url"] }
                            } }),
                        }));
                    }
                }
                Ok(json!({ "result": {} }))
            }
            "Page.getFrameTree" => {
                let url = match &child {
                    Some(id) => page
                        .children
                        .iter()
                        .find(|(c, _)| c == id)
                        .map(|(_, f)| f["url"].clone())
                        .unwrap_or(Value::Null),
                    None => page.main["url"].clone(),
                };
                let loader = if child.is_none() {
                    let at = page.frame_trees.min(page.loaders.len() - 1);
                    page.frame_trees += 1;
                    page.loaders[at].clone()
                } else {
                    "child".into()
                };
                let frame = child.unwrap_or_else(|| "main".into());
                Ok(
                    json!({ "result": { "frameTree": { "frame": { "id": frame, "url": url, "loaderId": loader } } } }),
                )
            }
            "Page.createIsolatedWorld" => {
                let facts = match &child {
                    Some(id) => page
                        .children
                        .iter()
                        .find(|(c, _)| c == id)
                        .map(|(_, f)| f.clone())
                        .unwrap_or(Value::Null),
                    None => page.main.clone(),
                };
                let context = page.contexts.len() as i64 + 100;
                page.contexts.insert(context, facts);
                Ok(json!({ "result": { "executionContextId": context } }))
            }
            "Runtime.evaluate" => {
                let context = args["params"]["contextId"].as_i64().unwrap_or(0);
                let expression = args["params"]["expression"].as_str().unwrap_or_default();
                assert!(
                    expression.contains("g-recaptcha-response"),
                    "the probe is the provider table"
                );
                let value = page.contexts.get(&context).cloned().unwrap_or(Value::Null);
                Ok(json!({ "result": { "result": { "type": "object", "value": value } } }))
            }
            _ => Ok(json!({ "result": {} })),
        }
    });
}

#[test]
fn a_recaptcha_checkbox_is_named_with_its_frame_and_box_and_its_token_marks_it_solved() {
    let mut rig = Rig::new();
    let tab = rig.open("https://shop.example/checkout");
    let anchor = "https://www.google.com/recaptcha/api2/anchor?k=site";
    rig.page.lock().main = facts(
        "https://shop.example/checkout",
        widget("recaptcha", "checkbox", anchor),
        json!([]),
    );
    let before = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(before["challenge"], Value::Null, "{before}");
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], true, "{found}");
    assert_eq!(found["provider"], "recaptcha");
    assert_eq!(found["kind"], "checkbox");
    assert_eq!(found["state"], "open");
    assert_eq!(found["frame"], anchor);
    assert_eq!(found["box"]["width"], 304);
    assert_eq!(found["stale"], false);
    assert!(found["tookMs"].as_u64().unwrap() < 1500, "{found}");
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"]["provider"], "recaptcha", "{read}");
    assert_eq!(read["challenge"]["state"], "open");
    let listed = rig.result("tabs.list", json!({}));
    let row = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == tab.as_str())
        .cloned()
        .expect("the tab is listed");
    assert_eq!(row["challenge"]["kind"], "checkbox");
    let checkbox = row_of_recaptcha();
    rig.page.lock().main = facts(
        "https://shop.example/checkout",
        widget("recaptcha", "checkbox", anchor),
        json!([checkbox]),
    );
    let solved = rig.challenge(&tab);
    assert_eq!(solved["present"], true, "{solved}");
    assert_eq!(solved["state"], "solved");
    assert_eq!(rig.sessions_left(), 0, "every probe closes its session");
}

fn row_of_recaptcha() -> usize {
    row("recaptcha", "checkbox")
}

#[test]
fn every_provider_answers_its_own_name_and_kind() {
    let mut rig = Rig::new();
    let tab = rig.open("https://gate.example/");
    for (provider, kind) in [
        ("hcaptcha", "checkbox"),
        ("turnstile", "checkbox"),
        ("cloudflare", "interstitial"),
        ("geetest", "slider"),
        ("arkose", "puzzle"),
        ("recaptcha", "image"),
    ] {
        rig.page.lock().main = facts(
            "https://gate.example/",
            widget(provider, kind, "https://gate.example/"),
            json!([]),
        );
        let found = rig.challenge(&tab);
        assert_eq!(found["provider"], provider, "{found}");
        assert_eq!(found["kind"], kind, "{found}");
        assert_eq!(found["present"], true);
    }
    assert_eq!(rig.sessions_left(), 0);
}

#[test]
fn a_page_without_a_challenge_answers_quickly_and_leaves_no_session() {
    let mut rig = Rig::new();
    let tab = rig.open("https://plain.example/");
    let started = Instant::now();
    let found = rig.challenge(&tab);
    assert!(started.elapsed() < Duration::from_millis(1500));
    assert_eq!(found["present"], false, "{found}");
    assert_eq!(found["provider"], Value::Null);
    assert_eq!(found["reason"], Value::Null);
    let again = rig.challenge(&tab);
    assert_eq!(again["present"], false);
    assert_eq!(rig.page.lock().opened, 2);
    assert_eq!(rig.sessions_left(), 0, "two probes leave nothing open");
    assert_eq!(rig.result("devtools.sessions", json!({})), json!([]));
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"], Value::Null);
}

#[test]
fn a_recaptcha_in_a_cross_site_iframe_is_found_through_its_child_session() {
    let mut rig = Rig::new();
    let tab = rig.open("https://news.example/");
    let embed = "https://forms.partner.example/signup";
    {
        let mut page = rig.page.lock();
        page.main = json!({ "url": "https://news.example/", "hits": [], "solved": [], "shown": ["https://forms.partner.example/signup?from=news"] });
        page.children = vec![(
            "CHILD1".into(),
            facts(
                embed,
                widget(
                    "recaptcha",
                    "checkbox",
                    "https://www.google.com/recaptcha/api2/anchor",
                ),
                json!([]),
            ),
        )];
    }
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], true, "{found}");
    assert_eq!(found["provider"], "recaptcha");
    assert_eq!(found["frames"], 2);
    assert_eq!(rig.sessions_left(), 0);
}

#[test]
fn a_page_script_filling_a_token_without_a_widget_is_no_challenge() {
    let mut rig = Rig::new();
    let tab = rig.open("https://spoof.example/");
    rig.page.lock().main = facts(
        "https://spoof.example/",
        json!([]),
        json!([row_of_recaptcha()]),
    );
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], false, "{found}");
    assert_eq!(found["state"], Value::Null);
}

#[test]
fn private_own_and_policy_tabs_answer_without_a_provider() {
    let mut rig = Rig::new();
    let private = rig.private_tab();
    let reply = rig.reply("tabs.challenge", json!({ "tab": private.as_str() }));
    assert_eq!(reply["error"]["code"], "no_window", "{reply}");
    let own = rig.open("chrome://settings");
    let found = rig.challenge(&own);
    assert_eq!(found["present"], false, "{found}");
    assert_eq!(found["skipped"], json!(["webui"]));
    let tab = rig.open("https://locked.example/");
    rig.page.lock().refuse_open = Some(POLICY_OFF.into());
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], false, "{found}");
    assert_eq!(found["reason"], "policy");
    assert_eq!(rig.page.lock().opened, 0, "no session opened anywhere");
}

#[test]
fn a_navigation_while_probing_answers_stale_and_never_the_old_provider() {
    let mut rig = Rig::new();
    let tab = rig.open("https://moving.example/");
    {
        let mut page = rig.page.lock();
        page.main = facts(
            "https://moving.example/",
            widget("hcaptcha", "checkbox", "https://moving.example/"),
            json!([]),
        );
        page.loaders = vec!["L1".into(), "L2".into()];
    }
    let found = rig.challenge(&tab);
    assert_eq!(found["stale"], true, "{found}");
    assert_eq!(found["present"], false);
    assert_eq!(found["provider"], Value::Null);
    assert_eq!(found["reason"], "navigated");
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"], Value::Null, "a stale probe isn't cached");
    assert_eq!(rig.sessions_left(), 0);
}

#[test]
fn a_reload_of_the_same_url_while_the_session_opens_answers_stale() {
    let mut rig = Rig::new();
    let tab = rig.open("https://reload.example/");
    let page = rig.app.engine_tab(&tab).expect("an engine tab");
    {
        let mut served = rig.page.lock();
        served.main = facts(
            "https://reload.example/",
            widget("hcaptcha", "checkbox", "https://reload.example/"),
            json!([]),
        );
        served.commit_on_open = Some(page);
    }
    let found = rig.challenge(&tab);
    assert_eq!(found["stale"], true, "{found}");
    assert_eq!(found["reason"], "navigated");
    assert_eq!(found["provider"], Value::Null);
    let again = rig.challenge(&tab);
    assert_eq!(
        again["stale"], false,
        "a probe with no commit answers: {again}"
    );
    assert_eq!(again["provider"], "hcaptcha");
}

#[test]
fn a_main_frame_that_yields_nothing_answers_failed_and_keeps_the_last_challenge() {
    let mut rig = Rig::new();
    let tab = rig.open("https://busy.example/");
    rig.page.lock().main = facts(
        "https://busy.example/",
        widget("cloudflare", "interstitial", "https://busy.example/"),
        json!([]),
    );
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], true, "{found}");
    rig.page.lock().main = Value::Null;
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], false, "{found}");
    assert_eq!(
        found["reason"], "failed",
        "a read that saw nothing isn't a clear page"
    );
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"]["provider"], "cloudflare", "{read}");
    assert_eq!(rig.sessions_left(), 0);
}

#[test]
fn a_challenge_probed_before_anyone_subscribed_is_announced_to_the_first_subscriber() {
    let mut rig = Rig::new();
    let tab = rig.open("https://early.example/");
    rig.page.lock().main = facts(
        "https://early.example/",
        widget("hcaptcha", "checkbox", "https://early.example/"),
        json!([]),
    );
    assert_eq!(rig.challenge(&tab)["present"], true);
    rig.result(
        "tabs.hold",
        json!({ "session": "agent", "tabs": [tab.as_str()], "untilDisconnect": true }),
    );
    rig.result("subscribe", json!({ "events": ["challenge.shown"] }));
    let shown = rig.wait_for_event("challenge.shown", Duration::from_secs(8));
    assert_eq!(shown["data"]["provider"], "hcaptcha", "{shown}");
}

#[test]
fn an_explicit_probe_forgets_closed_tabs_without_a_subscription() {
    let mut rig = Rig::new();
    let closing = rig.open("https://closing.example/");
    rig.page.lock().main = facts(
        "https://closing.example/",
        widget("turnstile", "checkbox", "https://closing.example/"),
        json!([]),
    );
    rig.challenge(&closing);
    assert!(ardia_app::control_ops::challenge::seen(closing.as_str()).is_some());
    rig.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![closing.clone()],
            last_closes_window: false,
        })
        .expect("closed");
    for _ in 0..4 {
        rig.app.pump();
    }
    let other = rig.open("https://other.example/");
    rig.page.lock().main = nothing("https://other.example/");
    rig.challenge(&other);
    assert_eq!(
        ardia_app::control_ops::challenge::seen(closing.as_str()),
        None,
        "a closed tab's challenge is forgotten"
    );
}

#[test]
fn closing_a_tab_forgets_its_document_count_without_a_probe_or_a_watcher() {
    let rig = Rig::new();
    let closing = rig.open("https://closing.example/");
    let kept = rig.open("https://kept.example/");
    for tab in [&closing, &kept] {
        let page = rig.app.engine_tab(tab).expect("an engine tab");
        rig.engine
            .emit(EngineEvent::DocumentCommitted { tab: page });
    }
    crate::common::pump_until(&rig.app, |_| {
        ardia_app::control_ops::challenge::remembers(closing.as_str())
            && ardia_app::control_ops::challenge::remembers(kept.as_str())
    });
    rig.app
        .dispatch_action(Action::CloseTabs {
            tabs: vec![closing.clone()],
            last_closes_window: false,
        })
        .expect("closed");
    crate::common::pump_until(&rig.app, |_| {
        !ardia_app::control_ops::challenge::remembers(closing.as_str())
    });
    assert!(ardia_app::control_ops::challenge::remembers(kept.as_str()));
    assert_eq!(rig.page.lock().opened, 0, "nothing was probed");
}

#[test]
fn subscribing_names_challenge_events_and_still_refuses_unknown_ones() {
    let mut rig = Rig::new();
    let accepted = rig.reply(
        "subscribe",
        json!({ "events": ["challenge.shown", "challenge.cleared"] }),
    );
    assert!(accepted.get("error").is_none(), "{accepted}");
    let refused = rig.reply("subscribe", json!({ "events": ["challenge.solved"] }));
    assert_eq!(refused["error"]["code"], "bad_request", "{refused}");
}

#[test]
fn a_held_tab_announces_its_challenge_once_and_clears_once() {
    let mut rig = Rig::new();
    let tab = rig.open("https://bank.example/login?token=secret");
    rig.result(
        "subscribe",
        json!({ "events": ["challenge.shown", "challenge.cleared"] }),
    );
    rig.result(
        "tabs.hold",
        json!({ "session": "agent", "tabs": [tab.as_str()], "untilDisconnect": true }),
    );
    rig.page.lock().main = facts(
        "https://bank.example/login",
        widget(
            "turnstile",
            "checkbox",
            "https://challenges.cloudflare.com/x",
        ),
        json!([]),
    );
    let shown = rig.wait_for_event("challenge.shown", Duration::from_secs(8));
    assert_eq!(shown["data"]["tabId"], tab.as_str(), "{shown}");
    assert_eq!(shown["data"]["provider"], "turnstile");
    assert_eq!(shown["data"]["state"], "open");
    assert!(
        !shown["data"]["url"]
            .as_str()
            .unwrap_or_default()
            .contains("secret"),
        "event URLs are redacted like other tab events: {shown}"
    );
    let read = rig.challenge(&tab);
    assert_eq!(read["present"], true);
    rig.idle(Duration::from_millis(2500));
    assert!(
        !rig.events.iter().any(|e| e["event"] == "challenge.shown"),
        "a challenge still open isn't announced again: {:?}",
        rig.events
    );
    let turnstile = row("turnstile", "checkbox");
    rig.page.lock().main = facts(
        "https://bank.example/login",
        widget(
            "turnstile",
            "checkbox",
            "https://challenges.cloudflare.com/x",
        ),
        json!([turnstile]),
    );
    let cleared = rig.wait_for_event("challenge.cleared", Duration::from_secs(8));
    assert_eq!(cleared["data"]["state"], "solved", "{cleared}");
    rig.idle(Duration::from_millis(2500));
    assert!(
        !rig.events.iter().any(|e| e["event"] == "challenge.cleared"),
        "one clearance, one event: {:?}",
        rig.events
    );
}

#[test]
fn a_navigation_forgets_the_cached_challenge_and_an_unheld_tab_is_never_watched() {
    let mut rig = Rig::new();
    let tab = rig.open("https://shop.example/");
    rig.page.lock().main = facts(
        "https://shop.example/",
        widget("geetest", "slider", "https://shop.example/"),
        json!([]),
    );
    rig.result("subscribe", json!({ "events": ["challenge.shown"] }));
    rig.idle(Duration::from_millis(2600));
    assert!(
        rig.events.is_empty(),
        "an unheld tab isn't probed: {:?}",
        rig.events
    );
    assert_eq!(rig.page.lock().opened, 0);
    rig.challenge(&tab);
    let shown = rig.wait_for_event("challenge.shown", Duration::from_secs(2));
    assert_eq!(shown["data"]["provider"], "geetest");
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"]["provider"], "geetest");
    let page = rig.app.engine_tab(&tab).expect("an engine tab");
    rig.engine
        .emit(EngineEvent::DocumentCommitted { tab: page });
    crate::common::pump_until(&rig.app, |_| {
        ardia_app::control_ops::challenge::seen(tab.as_str()).is_none()
    });
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"], Value::Null, "{read}");
    rig.challenge(&tab);
    let again = rig.wait_for_event("challenge.shown", Duration::from_secs(2));
    assert_eq!(
        again["data"]["provider"], "geetest",
        "the same challenge on a new document is a new one: {again}"
    );
    rig.challenge(&tab);
    rig.idle(Duration::from_millis(50));
    assert!(
        !rig.events.iter().any(|e| e["event"] == "challenge.shown"),
        "a second read of the same document isn't: {:?}",
        rig.events
    );
}

#[test]
fn a_child_frame_that_cant_be_read_never_clears_the_last_challenge() {
    let mut rig = Rig::new();
    let tab = rig.open("https://half.example/");
    rig.result("subscribe", json!({ "events": ["challenge.cleared"] }));
    rig.page.lock().main = facts(
        "https://half.example/",
        widget("hcaptcha", "checkbox", "https://half.example/"),
        json!([]),
    );
    assert_eq!(rig.challenge(&tab)["present"], true);
    {
        let mut page = rig.page.lock();
        page.main = nothing("https://half.example/");
        page.children = vec![("CHILD1".into(), Value::Null)];
    }
    let found = rig.challenge(&tab);
    assert_eq!(found["present"], false, "{found}");
    assert!(
        found["skipped"]
            .as_array()
            .is_some_and(|skipped| skipped.contains(&json!("unread"))),
        "{found}"
    );
    let read = rig.result("tabs.get", json!({ "tab": tab.as_str() }));
    assert_eq!(read["challenge"]["provider"], "hcaptcha", "{read}");
    rig.idle(Duration::from_millis(100));
    assert!(
        !rig.events.iter().any(|e| e["event"] == "challenge.cleared"),
        "a read that missed a frame sends no clearance: {:?}",
        rig.events
    );
}

#[test]
fn a_page_with_more_frames_than_the_budget_reads_only_the_budget() {
    let mut rig = Rig::new();
    let tab = rig.open("https://many.example/");
    {
        let mut page = rig.page.lock();
        page.main = nothing("https://many.example/");
        page.children = (0..24)
            .map(|n| {
                let url = format!("https://frame{n}.example/");
                (format!("CHILD{n}"), nothing(&url))
            })
            .collect();
    }
    let found = rig.challenge(&tab);
    assert!(found["frames"].as_u64().unwrap() <= 16, "{found}");
    assert!(
        found["skipped"]
            .as_array()
            .is_some_and(|skipped| skipped.contains(&json!("frames"))),
        "{found}"
    );
    assert_eq!(rig.sessions_left(), 0);
}

#[test]
fn an_expanded_handoff_card_pauses_background_watcher_probes_until_collapsed() {
    use ardia_ui::UiHost;
    let mut rig = Rig::new();
    let tab = rig.open("https://bank.example/login");
    rig.result(
        "subscribe",
        json!({ "events": ["challenge.shown", "challenge.cleared"] }),
    );
    rig.result(
        "tabs.hold",
        json!({ "session": "agent", "tabs": [tab.as_str()], "untilDisconnect": true }),
    );
    rig.page.lock().main = facts(
        "https://bank.example/login",
        widget(
            "turnstile",
            "checkbox",
            "https://challenges.cloudflare.com/x",
        ),
        json!([]),
    );
    let path = rig._dir.path().join("ArdiaControl.sock");
    let tab_str = tab.to_string();
    let handoff_thread = std::thread::spawn(move || {
        let mut stream = UnixStream::connect(&path).expect("connect");
        let line = json!({
            "id": 99,
            "method": "tabs.handoff",
            "params": { "tab": tab_str, "reason": "Solve the CAPTCHA", "seconds": 30 }
        });
        writeln!(stream, "{line}").expect("write");
        stream.flush().expect("flush");
        let mut reader = BufReader::new(stream);
        let mut reply = String::new();
        let _ = reader.read_line(&mut reply);
        reply
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !rig.app.handoff_held(&tab) && Instant::now() < deadline {
        rig.app.pump();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(rig.app.handoff_held(&tab));
    rig.idle(Duration::from_millis(2600));
    assert_eq!(
        rig.page.lock().opened,
        0,
        "watcher skips expanded handoff cards"
    );
    let card = rig.app.handoff_card(&tab).expect("a card");
    rig.app.take_over_handoff(tab.clone(), card.id.clone());
    let shown = rig.wait_for_event("challenge.shown", Duration::from_secs(8));
    assert_eq!(shown["data"]["provider"], "turnstile");
    rig.app.answer_handoff(tab, card.id, true);
    assert!(
        crate::common::poll_until(|| {
            rig.turn();
            handoff_thread.is_finished()
        }),
        "handoff never answered"
    );
    handoff_thread.join().unwrap();
}

#[test]
fn many_held_tabs_are_watched_a_few_at_a_time_and_every_one_gets_its_turn() {
    let mut rig = Rig::new();
    let tabs: Vec<TabId> = (0..24)
        .map(|n| rig.open(&format!("https://site-{n}.example/")))
        .collect();
    rig.result("subscribe", json!({ "events": ["challenge.shown"] }));
    for (n, held) in tabs.chunks(12).enumerate() {
        rig.result(
            "tabs.hold",
            json!({
                "session": format!("agent-{n}"),
                "tabs": held.iter().map(TabId::as_str).collect::<Vec<_>>(),
                "untilDisconnect": true,
            }),
        );
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while rig.page.lock().looked_at.len() < tabs.len() {
        assert!(
            Instant::now() < deadline,
            "only {} of {} held tabs were looked at",
            rig.page.lock().looked_at.len(),
            tabs.len()
        );
        rig.turn();
        std::thread::sleep(Duration::from_millis(10));
    }
    let page = rig.page.lock();
    assert!(
        (2..=4).contains(&page.peak),
        "at most 4 DevTools sessions at once, and more than one: {}",
        page.peak
    );
}
