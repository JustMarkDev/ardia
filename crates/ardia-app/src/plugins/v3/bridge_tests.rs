use std::collections::BTreeMap;
use std::net::TcpStream;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, TabId};
use ardia_ui::UiHost as _;
use ardia_ui::plugins::disclosure::AccessToggle;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tungstenite::Message;
use tungstenite::client::IntoClientRequest as _;

use super::bridge::{
    Bridge, BridgeEvent, MAX_CLIENTS, MAX_WAITING, extension_origin, handshake_refusal, incoming,
    same_secret,
};
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::fake_engine::{FakeEngine, fake_id};
use super::manager::{Manager, ManagerConfig};
use super::scripts::{ScriptSet, parse_script};
use super::style_shim::{BRIDGE_SIGNAL, FRAME_SIGNAL, bridge_register_js};
use super::ui::{UiOp, UiSink};
use super::webkit_bridge::{FrameBook, WebKitPlan, message_targets};

const WAIT: Duration = Duration::from_secs(30);
const KITCHEN: &str = "kitchen-sink";

pub type Socket = tungstenite::WebSocket<TcpStream>;

pub fn dial(port: u16, origin: Option<&str>, host: Option<&str>) -> Result<Socket, String> {
    let mut request = format!("ws://127.0.0.1:{port}/")
        .into_client_request()
        .map_err(|error| error.to_string())?;
    for (name, value) in [("origin", origin), ("host", host)] {
        if let Some(value) = value {
            request.headers_mut().insert(
                name,
                tungstenite::http::HeaderValue::from_str(value).unwrap(),
            );
        }
    }
    let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    tungstenite::client::client_with_config(request, stream, None)
        .map(|(socket, _)| socket)
        .map_err(|error| error.to_string())
}

fn frame(socket: &mut Socket) -> Option<Value> {
    loop {
        match socket.read() {
            Ok(Message::Text(text)) => return serde_json::from_str(text.as_str()).ok(),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

fn frame_where(socket: &mut Socket, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
    let deadline = Instant::now() + WAIT;
    while Instant::now() < deadline {
        let next = frame(socket)?;
        if wanted(&next) {
            return Some(next);
        }
    }
    None
}

pub fn auth(socket: &mut Socket, token: &str, plugin: &str) -> Option<Value> {
    socket
        .send(Message::text(
            json!({ "type": "auth", "token": token, "pluginId": plugin }).to_string(),
        ))
        .ok()?;
    frame(socket)
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < deadline, "{what} never happened");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn origin() -> String {
    format!("chrome-extension://{}", "a".repeat(32))
}

fn collecting() -> (Arc<Mutex<Vec<BridgeEvent>>>, super::bridge::Events) {
    let seen: Arc<Mutex<Vec<BridgeEvent>>> = Arc::default();
    let sink = Arc::clone(&seen);
    (seen, Arc::new(move |event| sink.lock().push(event)))
}

#[test]
fn the_secret_check_is_exact_and_handshakes_take_only_local_extension_origins() {
    let token = "f".repeat(64);
    assert!(same_secret(&token, &token));
    assert!(!same_secret(&token, &"e".repeat(64)));
    assert!(!same_secret(&token, &token[..63]));
    assert!(!same_secret(&token, &format!("{token}0")));
    assert!(!same_secret(&token, ""));
    assert_eq!(extension_origin(Some(&origin())), Some("a".repeat(32)));
    for refused in [
        None,
        Some("https://evil.example"),
        Some("null"),
        Some("chrome-extension://short"),
    ] {
        assert_eq!(extension_origin(refused), None, "{refused:?}");
    }
    let request = |host: &str, origin: Option<&str>| {
        let mut builder = tungstenite::http::Request::builder().header("host", host);
        if let Some(origin) = origin {
            builder = builder.header("origin", origin);
        }
        builder.body(()).unwrap()
    };
    assert_eq!(
        handshake_refusal(&request("127.0.0.1:9", Some(&origin())), 9),
        None
    );
    assert!(handshake_refusal(&request("evil.example:9", Some(&origin())), 9).is_some());
    assert!(handshake_refusal(&request("127.0.0.1:9", Some("https://evil.example")), 9).is_some());
    assert!(handshake_refusal(&request("127.0.0.1:9", None), 9).is_some());
    assert!(incoming(1, r#"{"type":"send","topic":"","payload":1}"#).is_none());
    assert!(incoming(1, r#"{"type":"request","topic":"t"}"#).is_none());
    assert!(incoming(1, r#"{"type":"auth","topic":"t"}"#).is_none());
}

#[test]
fn only_an_extension_holding_the_secret_reaches_the_plugin_and_teardown_leaves_nothing() {
    let (seen, events) = collecting();
    let bridge = Bridge::start("p", events).expect("the bridge listens");
    let config = bridge.config();
    assert_eq!(config.token.len(), 64);
    assert_ne!(
        config.token,
        Bridge::start("p", Arc::new(|_| {})).unwrap().config().token
    );

    assert!(
        dial(config.port, Some("https://evil.example"), None).is_err(),
        "a web page can't connect"
    );
    assert!(
        dial(config.port, None, None).is_err(),
        "a client without an origin can't connect"
    );
    let rebound = format!("localhost:{}", config.port);
    assert!(
        dial(config.port, Some(&origin()), Some(&rebound)).is_err(),
        "a rebound host name is refused"
    );

    let mut guessing = dial(config.port, Some(&origin()), None).unwrap();
    assert_eq!(
        auth(&mut guessing, &"0".repeat(64), "p"),
        None,
        "a wrong secret is cut off"
    );
    let mut other = dial(config.port, Some(&origin()), None).unwrap();
    assert_eq!(
        auth(&mut other, &config.token, "q"),
        None,
        "another plugin's id is refused"
    );

    let mut client = dial(config.port, Some(&origin()), None).unwrap();
    let ready = auth(&mut client, &config.token, "p").expect("the right secret is let in");
    assert_eq!(ready["type"], "ready");
    let id = ready["client"].as_u64().unwrap();
    wait_until("the connection event", || {
        seen.lock()
            .iter()
            .any(|event| matches!(event, BridgeEvent::Connected { client, .. } if *client == id))
    });
    assert_eq!(
        bridge.clients().len(),
        1,
        "only the authenticated client is listed"
    );

    client
        .send(Message::text(json!({ "type": "request", "id": 5, "topic": "page-seen", "payload": { "host": "example.com" }, "source": "main" }).to_string()))
        .unwrap();
    wait_until("the request event", || {
        seen.lock().iter().any(|event| matches!(event, BridgeEvent::Message { request: Some(5), source, .. } if source == "background"))
    });
    bridge.respond(id, 5, Ok(json!({ "label": "hi" }))).unwrap();
    let answer = frame_where(&mut client, |frame| frame["type"] == "response").unwrap();
    assert_eq!(answer["payload"]["label"], "hi");
    bridge.send(id, "ping", json!(1)).unwrap();
    assert_eq!(
        frame_where(&mut client, |frame| frame["type"] == "message").unwrap()["topic"],
        "ping"
    );
    assert_eq!(bridge.broadcast("all", json!(2)).unwrap(), 1);
    assert_eq!(
        frame_where(&mut client, |frame| frame["type"] == "message").unwrap()["topic"],
        "all"
    );
    assert!(bridge.send(id, "", json!(1)).is_err());
    assert!(bridge.send(id + 100, "ping", json!(1)).is_err());
    let huge = "x".repeat(super::bridge::MAX_MESSAGE_BYTES + 1);
    assert!(
        bridge.send(id, "big", json!(huge)).is_err(),
        "an oversized message is refused"
    );

    assert!(bridge.close(), "every bridge thread ends");
    assert!(bridge.is_closed());
    assert!(
        dial(config.port, Some(&origin()), None).is_err(),
        "the listener is gone"
    );
    assert!(frame(&mut client).is_none(), "the client is dropped");
}

#[test]
fn connections_that_never_authenticate_hold_no_client_slot() {
    let bridge = Bridge::start("p", Arc::new(|_| {})).unwrap();
    let port = bridge.config().port;
    let held: Vec<TcpStream> = (0..MAX_CLIENTS)
        .map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap())
        .collect();
    assert!(
        dial(port, Some(&origin()), None).is_ok(),
        "silent sockets don't fill the client slots"
    );
    drop(held);
    assert!(bridge.close());
}

struct KitchenEnv {
    store: Arc<BrowserStore>,
    engine: Arc<FakeEngine>,
    overlays: Mutex<Vec<bool>>,
    webkit: Mutex<BTreeMap<String, usize>>,
}

impl V3Env for KitchenEnv {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        Some(self.store.snapshot())
    }

    fn watch(&self, changed: Watcher) -> Option<Guard> {
        let subscription = self.store.subscribe(
            ardia_state::Interest::Topics(ardia_state::Topics::ALL),
            move |update| changed(Arc::clone(&update.state)),
        );
        Some(Box::new(subscription))
    }

    fn dispatch(&self, action: Action) -> Result<Option<TabId>, String> {
        self.store
            .dispatch(action)
            .map(|outcome| outcome.tab)
            .map_err(|error| error.to_string())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, _op: DevtoolsOp, done: Done) {
        done(Err("no DevTools in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}

    fn engine_call(&self, profile: &str, service: &str, args: Value, done: Done) {
        done(self.engine.answer(profile, service, &args));
    }

    fn extension_profiles(&self) -> Vec<String> {
        self.engine.profiles.lock().clone()
    }

    fn theme_overlay(&self, overlay: Option<ardia_theme::plugin_overlay::Overlay>) {
        self.overlays.lock().push(overlay.is_some());
    }

    fn webkit_scripts(&self, owner: &str, plan: WebKitPlan) {
        self.webkit
            .lock()
            .insert(owner.to_owned(), plan.scripts.len());
    }
}

struct Quiet;

impl UiSink for Quiet {
    fn send(&self, _op: UiOp) {}
}

fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn turning_off_the_kitchen_sink_leaves_no_extension_style_theme_or_thread_behind() {
    let host = ardia_ui::MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://github.com/ardia"))
        .expect("a window");
    let engine = FakeEngine::with_profiles(&["Default", "Profile 1"]);
    let users = fake_id("the user's own extension");
    engine.installed.lock().insert(
        "Default".into(),
        vec![(users.clone(), "/Users/me/ext".into())],
    );
    let env = Arc::new(KitchenEnv {
        store: Arc::clone(host.store()),
        engine: Arc::clone(&engine),
        overlays: Mutex::new(Vec::new()),
        webkit: Mutex::new(BTreeMap::new()),
    });
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let reference = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extras/plugins/kitchen-sink");
    copy_folder(&reference, &data.path().join("Plugins").join(KITCHEN));
    let manager = Manager::new(
        ManagerConfig {
            data_dir: data.path().to_path_buf(),
            config_dir: config.path().to_path_buf(),
            isolated: true,
            persist_grants: false,
        },
        env.clone(),
        Arc::new(Quiet),
    );
    manager.discover();
    let card = manager
        .disclosures()
        .into_iter()
        .find(|card| card.id == KITCHEN)
        .expect("a card");
    assert!(card.problems.is_empty(), "{:?}", card.problems);
    assert!(
        card.items
            .iter()
            .any(|item| item.blast == ardia_ui::plugins::disclosure::Blast::PageScripts)
    );
    assert_eq!(
        manager.set_grant(KITCHEN, AccessToggle::Enabled, true),
        Ok(true)
    );
    manager.enable(KITCHEN).expect("the kitchen sink starts");
    assert!(manager.settle_extensions(WAIT));

    assert_eq!(
        engine.ids("Default").len(),
        3,
        "companion and page scripts join the user's extension"
    );
    assert_eq!(engine.ids("Profile 1").len(), 2);
    let bridged = usize::from(cfg!(target_os = "macos"));
    assert_eq!(
        env.webkit.lock().get("plugin:kitchen-sink"),
        Some(&(3 + bridged)),
        "a style, its frame registration, a script and, on WebKit, the isolated-world bridge"
    );
    assert_eq!(env.overlays.lock().last(), Some(&true));
    assert_eq!(manager.themes().host(), Some("github.com".into()));
    let pillars = manager.pillars(KITCHEN).expect("pillars run");
    let bridge = Arc::clone(pillars.bridge().expect("a bridge"));
    let config = bridge.config();
    let companion = pillars
        .owned()
        .into_iter()
        .find(|owned| owned.name == "companion")
        .unwrap();
    let mut client = dial(
        config.port,
        Some(&format!("chrome-extension://{}", companion.id)),
        None,
    )
    .unwrap();
    assert_eq!(
        auth(&mut client, &config.token, KITCHEN).unwrap()["type"],
        "ready"
    );
    client
        .send(Message::text(json!({ "type": "request", "id": 1, "topic": "page-seen", "payload": { "host": "example.com" }, "source": "content" }).to_string()))
        .unwrap();
    let answer =
        frame_where(&mut client, |frame| frame["type"] == "response").expect("the plugin answers");
    assert_eq!(answer["payload"]["label"], "Kitchen Sink on example.com");

    assert!(manager.disable(KITCHEN));
    assert!(manager.settle_extensions(WAIT));
    assert_eq!(
        engine.ids("Default"),
        vec![users],
        "only the user's extension is left"
    );
    assert!(engine.ids("Profile 1").is_empty());
    assert_eq!(env.webkit.lock().get("plugin:kitchen-sink"), Some(&0));
    assert_eq!(env.overlays.lock().last(), Some(&false));
    assert!(manager.themes().applied().is_none());
    assert!(bridge.is_closed());
    assert!(bridge.close(), "every bridge thread ends");
    assert!(frame(&mut client).is_none());
    assert!(!data.path().join("PluginExtensions").join(KITCHEN).exists());
    assert!(!manager.is_running(KITCHEN));
    assert_eq!(manager.shutdown(), 0);
}

#[test]
fn closing_never_waits_on_a_silent_or_unauthenticated_client() {
    let (_seen, events) = collecting();
    let bridge = Bridge::start("quiet", events).unwrap();
    let port = bridge.config().port;
    let silent = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let unauthed = dial(port, Some(&origin()), None).unwrap();
    let started = Instant::now();
    assert!(bridge.close(), "every bridge thread ends");
    assert!(
        started.elapsed() < super::bridge::AUTH_WINDOW / 2,
        "no read waits out the auth window: {:?}",
        started.elapsed()
    );
    drop((silent, unauthed));
}

#[test]
fn a_flood_of_silent_sockets_never_locks_out_the_secret_holder() {
    let bridge = Bridge::start("flood", Arc::new(|_| {})).unwrap();
    let config = bridge.config();
    let held: Vec<TcpStream> = (0..2 * MAX_WAITING)
        .map(|_| TcpStream::connect(("127.0.0.1", config.port)).unwrap())
        .collect();
    let mut client =
        dial(config.port, Some(&origin()), None).expect("a real client still connects");
    let ready = auth(&mut client, &config.token, "flood").expect("it authenticates");
    assert_eq!(ready["type"], "ready");
    assert_eq!(bridge.clients().len(), 1);
    drop(held);
    assert!(bridge.close());
}

#[test]
fn an_iframe_that_matches_only_after_a_same_document_navigation_joins_the_bridge() {
    let widget = vec!["https://example.com/widget/*".to_owned()];
    let mut set = ScriptSet::default();
    let spec =
        json!({ "matches": widget, "code": "late()", "allFrames": true, "runAt": "document_end" });
    set.put_script(parse_script(&spec, Some(widget.as_slice()), "late".into()).unwrap())
        .unwrap();
    let scripts = set.webkit_tracking("plugin:p", Some("p"), true);
    let late = scripts
        .iter()
        .find(|script| script.source.contains("late()"))
        .unwrap();
    assert!(!late.at_start);
    let register = bridge_register_js();
    let at = |needle: &str| scripts.iter().position(|it| it.source.contains(needle));
    let joins = at(&register).expect("the script registers");
    assert_eq!(
        Some(joins + 1),
        at("late()"),
        "right before the plugin's code"
    );
    assert!(!late.source.contains(&register), "in a script of its own");
    let joins = &scripts[joins];
    assert_eq!(joins.source.replace(&register, "late()"), late.source);
    assert_eq!((joins.at_start, joins.all_frames), (false, true));
    assert!(!joins.main_world && !joins.style);
    assert!(
        !set.webkit_tracking("plugin:p", None, true)
            .iter()
            .any(|script| script.source.contains(&register)),
        "no bridge, no registration"
    );

    let rules = set.bridge_frame_rules();
    let alive = |_: &&str| true;
    let mut book: FrameBook<&str> = FrameBook::default();
    let start = "https://example.com/start";
    book.register("plugin:p", "spa", FRAME_SIGNAL, Some(&rules), start, alive);
    book.register("plugin:p", "ad", FRAME_SIGNAL, Some(&rules), start, alive);
    assert!(
        book.bridged("plugin:p", alive).is_empty(),
        "no frame matched at document start"
    );
    let pushed = "https://example.com/widget/7";
    book.register(
        "plugin:p",
        "spa",
        BRIDGE_SIGNAL,
        Some(&rules),
        pushed,
        alive,
    );
    let ads = "https://ads.example.net/slot";
    book.register("plugin:p", "ad", BRIDGE_SIGNAL, Some(&rules), ads, alive);
    book.register("plugin:p", "off", BRIDGE_SIGNAL, None, pushed, alive);
    let bridged = book.bridged("plugin:p", alive);
    assert_eq!(bridged, vec!["spa"]);
    assert_eq!(book.live("plugin:p", alive), vec!["spa", "ad"]);
    let views = [("tab", true), ("private", false)];
    let frames: Vec<(&str, &str)> = bridged.iter().map(|frame| ("tab", *frame)).collect();
    assert_eq!(
        message_targets(&views, &frames),
        vec![("tab", None), ("tab", Some("spa"))],
        "the late iframe receives broadcasts and unmatched frames do not"
    );
}

#[cfg(unix)]
#[test]
fn a_stream_accepted_from_the_polling_listener_is_blocking() {
    use super::bridge::accept_blocking;
    use std::os::fd::AsRawFd;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let deadline = Instant::now() + WAIT;
    let (stream, peer) = loop {
        if let Ok(accepted) = accept_blocking(&listener) {
            break accepted;
        }
        assert!(Instant::now() < deadline, "the listener never accepted");
        std::thread::yield_now();
    };
    assert!(peer.ip().is_loopback());
    let flags = unsafe { libc::fcntl(stream.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0);
    assert_eq!(
        flags & libc::O_NONBLOCK,
        0,
        "macOS hands accepted streams the listener's O_NONBLOCK, so writes before the handshake would fail with WouldBlock"
    );
}
