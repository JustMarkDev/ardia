use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, TabId};
use ardia_ui::UiHost as _;
use ardia_ui::keybindings::plugins::{
    Stroke, dispatch_live, has_live_bindings, parse_sequence, set_command_sink,
};
use ardia_ui::plugins::commands as bar;
use ardia_ui::plugins::disclosure::AccessToggle;
use gpui::TestAppContext;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::commands::{Declared, Resolved};
use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::manager::{Manager, ManagerConfig};
use super::ui::{UiOp, UiSink, UiState};

const WAIT: Duration = Duration::from_secs(30);
const ID: &str = "youtube-summary";
const OWNER: &str = "plugin:youtube-summary";
const COMMAND: &str = "youtube-summary.active";
const TITLE: &str = "Summarize to Obsidian";
const ACTION: &str = "plugin:youtube-summary/youtube-summary.active";

const MAIN: &str = r#"
import { command } from "ardia/chrome";
import { fired, register } from "ardia/shortcuts";
import { set } from "ardia/storage";
let commands = 0;
let shortcuts = 0;
command.on((event) => {
  commands += 1;
  set("command", `${event.command}#${commands}`);
});
fired.on((event) => {
  shortcuts += 1;
  set("fired", `${event.command}#${shortcuts}`);
});
register("youtube-summary.active", "ctrl-alt-s").then((ok) => set("registered", ok));
"#;

struct StoreEnv {
    store: Arc<BrowserStore>,
}

impl V3Env for StoreEnv {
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
        done(Err("DevTools aren't served in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}
}

#[derive(Default)]
struct Recorded {
    ops: Mutex<Vec<UiOp>>,
}

impl UiSink for Recorded {
    fn send(&self, op: UiOp) {
        self.ops.lock().push(op);
    }
}

impl Recorded {
    fn take(&self) -> Vec<UiOp> {
        std::mem::take(&mut *self.ops.lock())
    }
}

struct World {
    _host: Arc<ardia_ui::MockUiHost>,
    sink: Arc<Recorded>,
    manager: Arc<Manager>,
    data: tempfile::TempDir,
    config: tempfile::TempDir,
}

impl World {
    fn new() -> World {
        let host = ardia_ui::MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://www.youtube.com/watch?v=1"))
            .expect("a window");
        let env = Arc::new(StoreEnv {
            store: Arc::clone(host.store()),
        });
        let sink = Arc::new(Recorded::default());
        let data = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let manager = Manager::new(
            ManagerConfig {
                data_dir: data.path().to_path_buf(),
                config_dir: config.path().to_path_buf(),
                isolated: true,
                persist_grants: false,
            },
            env,
            sink.clone(),
        );
        World {
            _host: host,
            sink,
            manager,
            data,
            config,
        }
    }

    fn personal_plugin(&self, id: &str, manifest: Value, main: &str) -> PathBuf {
        let dir = self.config.path().join("plugins").join(id);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(dir.join("src/main.ts"), main).unwrap();
        self.manager.discover();
        dir
    }

    fn start(&self, id: &str) {
        assert_eq!(
            self.manager.set_grant(id, AccessToggle::Enabled, true),
            Ok(true)
        );
        self.manager.enable(id).expect("the plugin starts");
    }

    fn storage(&self, id: &str) -> Value {
        let file = self
            .data
            .path()
            .join("PluginStorage")
            .join(id)
            .join("kv.json");
        std::fs::read_to_string(file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null)
    }

    fn wait_until(
        &self,
        cx: &mut TestAppContext,
        state: &Rc<RefCell<UiState>>,
        id: &str,
        key: &str,
        wanted: Value,
    ) {
        let deadline = Instant::now() + WAIT;
        loop {
            self.apply(cx, state);
            if self.storage(id)[key] == wanted {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{id} never stored {key} = {wanted}; it holds {}",
                self.storage(id)
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn apply(&self, cx: &mut TestAppContext, state: &Rc<RefCell<UiState>>) {
        let ops = self.sink.take();
        cx.update(|cx| {
            for op in ops {
                state.borrow_mut().apply(op, cx);
            }
        });
    }
}

fn youtube_summary() -> Value {
    json!({
        "manifest": 3,
        "id": ID,
        "name": "YouTube Summary",
        "version": "0.3.0",
        "main": "src/main.ts",
        "capabilities": { "tabs": true, "chrome": true, "shortcuts": true },
        "contributes": {
            "commands": [{ "id": COMMAND, "title": TITLE }],
            "shortcuts": [{ "command": COMMAND, "keys": "mod-alt-y" }]
        }
    })
}

fn control_app(manager: &Arc<Manager>) -> Arc<crate::coordinator::AppCoordinator> {
    let mut session = ardia_state::persistence::session::SessionData::fresh(
        ardia_state::persistence::session::LoadOptions::default(),
    );
    session.settings.cli_control = true;
    let store = Arc::new(BrowserStore::in_memory(
        ardia_state::BrowserState::from_session(session, 1_795_000_000_000),
        ardia_state::ids::IdGen::with_launch("v3-plugin-commands"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    let app =
        crate::coordinator::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    *app.plugins_v3.lock() = Some(Arc::clone(manager));
    app
}

fn wire_sink(cx: &mut TestAppContext, manager: &Arc<Manager>) {
    let firing = Arc::downgrade(manager);
    cx.update(|cx| {
        set_command_sink(
            Some(Rc::new(
                move |owner: &str, command: &str, _: &mut gpui::App| {
                    firing
                        .upgrade()
                        .is_some_and(|manager| manager.fire(owner, command))
                },
            )),
            cx,
        );
    });
}

fn stroke(keys: &str) -> Stroke {
    parse_sequence(keys).expect("the chord parses").remove(0)
}

#[gpui::test]
fn a_personal_manifest_3_plugin_gets_its_commands_from_the_bar_shortcuts_and_the_control_socket(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let world = World::new();
    world.personal_plugin(ID, youtube_summary(), MAIN);
    world.start(ID);
    wire_sink(cx, &world.manager);
    let state = Rc::new(RefCell::new(UiState::new(true)));
    world.wait_until(cx, &state, ID, "registered", json!(true));

    cx.update(|cx| {
        let listed = bar::actions(false, cx);
        let ours: Vec<(&str, &str)> = listed
            .iter()
            .filter(|action| action.id.starts_with(bar::ACTION_PREFIX))
            .map(|action| (action.id.as_str(), action.title.as_str()))
            .collect();
        assert_eq!(ours, vec![(ACTION, TITLE)], "the command bar lists it");
        assert!(
            !bar::actions(true, cx).is_empty(),
            "an enabled plugin's commands also reach private windows"
        );
        assert!(bar::run_action(ACTION, false, cx));
    });
    world.wait_until(cx, &state, ID, "command", json!("youtube-summary.active#1"));
    world.wait_until(cx, &state, ID, "fired", json!("youtube-summary.active#1"));

    cx.update(|cx| {
        assert!(has_live_bindings(cx));
        let now = Instant::now();
        assert!(
            dispatch_live(stroke("mod-alt-y"), now, cx),
            "the contributed shortcut runs"
        );
    });
    world.wait_until(cx, &state, ID, "fired", json!("youtube-summary.active#2"));
    world.wait_until(cx, &state, ID, "command", json!("youtube-summary.active#2"));
    cx.update(|cx| {
        assert!(
            dispatch_live(stroke("ctrl-alt-s"), Instant::now(), cx),
            "the registered shortcut runs"
        );
    });
    world.wait_until(cx, &state, ID, "fired", json!("youtube-summary.active#3"));
    world.wait_until(cx, &state, ID, "command", json!("youtube-summary.active#3"));

    assert_eq!(
        crate::control_methods::plugin_run_target(&json!({ "command": COMMAND })),
        Some(COMMAND)
    );
    assert_eq!(
        crate::control_methods::plugin_run_target(&json!({ "command": "reload" })),
        None,
        "built-in commands keep their own path"
    );
    let found = match world.manager.resolve_declared(COMMAND) {
        Resolved::Found(found) => found,
        other => panic!("{COMMAND} resolves to {other:?}"),
    };
    assert_eq!(
        found,
        Declared {
            plugin: ID.into(),
            command: COMMAND.into(),
            title: TITLE.into(),
        }
    );
    assert_eq!(
        world.manager.resolve_declared(ACTION),
        Resolved::Found(found.clone())
    );
    let ctx = world.manager.running(ID).expect("the plugin runs");
    assert_eq!(world.manager.run_declared(&ctx, &found), Ok(()));
    world.wait_until(cx, &state, ID, "command", json!("youtube-summary.active#4"));

    let _scope = crate::control_scope::ControlScope::isolated();
    let app = control_app(&world.manager);
    let run = |params: Value| {
        app.answer_control_from(0, "run", &params)
            .map_err(|error| (error.code, error.message))
    };
    assert_eq!(
        run(json!({ "command": COMMAND })),
        Ok(json!({ "ok": true, "plugin": ID })),
        "ardia call run -p command={COMMAND} runs the plugin's command"
    );
    world.wait_until(cx, &state, ID, "command", json!("youtube-summary.active#5"));
    assert_eq!(
        run(json!({ "command": ACTION })),
        Ok(json!({ "ok": true, "plugin": ID }))
    );
    world.wait_until(cx, &state, ID, "command", json!("youtube-summary.active#6"));
    assert_eq!(
        run(json!({ "command": COMMAND, "tab": "t1" })).map_err(|(code, _)| code),
        Err("bad_request"),
        "a plugin command takes no tab"
    );
    assert_eq!(
        run(json!({ "command": "youtube-summary.missing" })),
        Err((
            "unknown_command",
            "There's no command youtube-summary.missing.".to_owned()
        ))
    );
    let private = app
        .store()
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("a private window opens")
        .window
        .expect("a private window");
    let _ = app.store().dispatch(Action::FocusWindow {
        window: private.clone(),
    });
    assert_eq!(
        run(json!({ "command": COMMAND })),
        Ok(json!({ "ok": true, "plugin": ID })),
        "an enabled plugin runs commands even while a private window is in front"
    );
    let mut forged = (*app.store().snapshot()).clone();
    let windows = Arc::make_mut(&mut forged.windows);
    let window = windows.get_mut(&private).expect("the private window");
    Arc::make_mut(window).kind = WindowKind::Main;
    assert!(
        crate::control_methods::private_in_front(&forged),
        "a window private only by its profile still counts as private"
    );
    app.store()
        .dispatch(Action::CloseWindow { window: private })
        .expect("the private window closes");
    assert!(!crate::control_methods::private_in_front(
        &app.store().snapshot()
    ));
    let listed = app
        .answer_control_from(0, "commands", &Value::Null)
        .expect("the command listing");
    assert!(
        listed
            .as_array()
            .expect("a list")
            .iter()
            .any(|row| row["id"] == COMMAND && row["title"] == TITLE && row["plugin"] == ID),
        "ardia call commands lists it"
    );

    assert!(world.manager.disable(ID));
    world.apply(cx, &state);
    cx.update(|cx| {
        assert!(
            bar::actions(false, cx).is_empty(),
            "turning it off drops its commands"
        );
        assert!(!bar::run_action(ACTION, false, cx));
        assert!(!has_live_bindings(cx), "and its shortcuts");
    });
    assert_eq!(world.manager.resolve_declared(COMMAND), Resolved::Unknown);
    assert_eq!(
        run(json!({ "command": COMMAND })).map_err(|(code, _)| code),
        Err("unknown_command"),
        "a turned-off plugin's command is gone from the control socket"
    );
    app.plugins_v3.lock().take();
    assert_eq!(state.borrow().registrations(OWNER), 0);
    world.manager.shutdown();
}

#[gpui::test]
fn commands_from_several_plugins_stay_apart_and_need_a_receiver(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let world = World::new();
    let listening = r#"
import { command } from "ardia/chrome";
import { set } from "ardia/storage";
command.on((event) => set("command", event.command));
"#;
    for id in ["first", "second"] {
        world.personal_plugin(
            id,
            json!({
                "manifest": 3, "id": id, "name": id, "main": "src/main.ts",
                "capabilities": { "chrome": true },
                "contributes": { "commands": [{ "id": "shared.run", "title": format!("Run {id}") }] }
            }),
            listening,
        );
        world.start(id);
    }
    world.personal_plugin(
        "deaf",
        json!({
            "manifest": 3, "id": "deaf", "name": "deaf", "main": "src/main.ts",
            "capabilities": {},
            "contributes": { "commands": [{ "id": "deaf.run", "title": "Never heard" }] }
        }),
        "export {};\n",
    );
    world.start("deaf");
    wire_sink(cx, &world.manager);
    let state = Rc::new(RefCell::new(UiState::new(true)));
    world.apply(cx, &state);

    cx.update(|cx| {
        let mut ids: Vec<String> = bar::actions(false, cx).into_iter().map(|a| a.id).collect();
        ids.sort();
        assert_eq!(
            ids,
            vec![
                "plugin:deaf/deaf.run".to_owned(),
                "plugin:first/shared.run".to_owned(),
                "plugin:second/shared.run".to_owned()
            ],
            "all enabled plugins list their declared commands"
        );
        assert!(bar::run_action("plugin:second/shared.run", false, cx));
    });
    world.wait_until(cx, &state, "second", "command", json!("shared.run"));
    assert_eq!(world.storage("first")["command"], Value::Null);
    assert_eq!(
        world.manager.resolve_declared("shared.run"),
        Resolved::Ambiguous(vec![
            "plugin:first/shared.run".into(),
            "plugin:second/shared.run".into()
        ])
    );
    assert!(matches!(
        world.manager.resolve_declared("deaf.run"),
        Resolved::Found(found) if found.plugin == "deaf" && found.command == "deaf.run"
    ));
    let first = match world.manager.resolve_declared("plugin:first/shared.run") {
        Resolved::Found(found) => found,
        other => panic!("first resolves to {other:?}"),
    };
    let first_ctx = world.manager.running("first").expect("first runs");
    assert_eq!(world.manager.run_declared(&first_ctx, &first), Ok(()));
    world.wait_until(cx, &state, "first", "command", json!("shared.run"));

    world
        .manager
        .request_safe_mode(Some(super::safe_mode::SafeModeReason::Inspector));
    assert!(world.manager.commands_paused());
    assert!(
        !world.manager.fire("plugin:first", "shared.run"),
        "nothing reaches a plugin once Safe Mode is asked for"
    );
    assert!(world.manager.run_declared(&first_ctx, &first).is_err());
    world.manager.request_safe_mode(None);
    world.manager.settle_safe_mode();
    let deadline = Instant::now() + WAIT;
    while world.manager.commands_paused() || !world.manager.is_running("second") {
        assert!(Instant::now() < deadline, "Safe Mode never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    world.apply(cx, &state);

    let event = "drop.group";
    cx.update(|cx| {
        ardia_ui::plugins::hooks::set(
            "plugin:second",
            event,
            Some(("shared.run".into(), true)),
            cx,
        )
        .unwrap();
        assert!(ardia_ui::plugins::hooks::dispatch(event, "main", cx));
    });
    assert!(world.manager.disable("second"));
    cx.update(|cx| {
        assert!(
            bar::actions(false, cx)
                .iter()
                .any(|a| a.id == "plugin:second/shared.run")
        );
        assert!(!bar::run_action("plugin:second/shared.run", false, cx));
        assert!(!ardia_ui::plugins::hooks::dispatch(event, "main", cx));
    });
    world.apply(cx, &state);
    cx.update(|cx| {
        let mut ids: Vec<String> = bar::actions(false, cx).into_iter().map(|a| a.id).collect();
        ids.sort();
        assert_eq!(
            ids,
            vec![
                "plugin:deaf/deaf.run".to_owned(),
                "plugin:first/shared.run".to_owned()
            ]
        );
    });
    world.manager.shutdown();
}

#[test]
fn safe_mode_never_leaves_a_gap_where_commands_get_through() {
    use super::safe_mode::{SafeModeReason, SafeModeWish};
    let world = World::new();
    world
        .manager
        .wish_safe_mode(SafeModeWish::Enter(SafeModeReason::Inspector));
    assert!(world.manager.commands_paused());
    let held = world.manager.hold_safe_mode();
    let settling = {
        let manager = Arc::clone(&world.manager);
        std::thread::spawn(move || manager.settle_safe_mode())
    };
    let deadline = Instant::now() + WAIT;
    let mut busy_since: Option<Instant> = None;
    loop {
        match world.manager.peek_safe_mode_wish() {
            Some(None) => panic!(
                "the Enter wish was cleared before Safe Mode was published, so commands_paused read false"
            ),
            Some(Some(_)) => busy_since = None,
            None => {
                let since = *busy_since.get_or_insert_with(Instant::now);
                if since.elapsed() > Duration::from_millis(100) {
                    break;
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "Safe Mode never started settling"
        );
        std::thread::yield_now();
    }
    drop(held);
    settling.join().expect("Safe Mode settles");
    assert!(world.manager.commands_paused());
    assert_eq!(world.manager.safe_mode(), Some(SafeModeReason::Inspector));
    world.manager.request_safe_mode(None);
    world.manager.settle_safe_mode();
    assert!(
        !world.manager.commands_paused(),
        "an explicit exit lets commands through again"
    );
    world.manager.shutdown();
}
