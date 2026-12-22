use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ardia_shell::{NodeKind, ShellView, Snapshot};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, NewTab, PageUpdate, TabId, WindowId};
use ardia_ui::UiHost as _;
use ardia_ui::plugins::disclosure::AccessToggle;
use gpui::TestAppContext;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::host::browser::{TabEvent, TabWatch};
use super::manager::{Manager, ManagerConfig};
use super::ui::{UiOp, UiSink, UiState};

const WAIT: Duration = Duration::from_secs(30);
const FAKE_SESSION: i64 = 41;

struct StoreEnv {
    store: Arc<BrowserStore>,
    engine_calls: Mutex<Vec<String>>,
    toasts: Mutex<Vec<String>>,
    changed: AtomicUsize,
    stall: Mutex<Option<String>>,
    stalled: AtomicBool,
    held_until: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    held_change: AtomicBool,
}

impl StoreEnv {
    fn hold_if_stalled(&self) {
        let here = std::thread::current().name().map(str::to_owned);
        if here.is_none() || *self.stall.lock() != here {
            return;
        }
        self.stalled.store(true, Ordering::Release);
        while *self.stall.lock() == here {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl V3Env for StoreEnv {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        self.hold_if_stalled();
        Some(self.store.snapshot())
    }

    fn watch(&self, changed: Watcher) -> Option<Guard> {
        let subscription = self.store.subscribe(
            ardia_state::Interest::Topics(ardia_state::Topics::ALL),
            move |update| changed(Arc::clone(&update.state)),
        );
        Some(Box::new(subscription))
    }

    fn watch_updates(&self, changed: super::env::UpdateWatcher) -> Option<Guard> {
        let subscription = self.store.subscribe(
            ardia_state::Interest::Topics(ardia_state::Topics::ALL),
            move |update| {
                changed(super::env::StateUpdate {
                    state: Arc::clone(&update.state),
                    history_deleted_profiles: update.changes.history_deleted_profiles.clone(),
                });
            },
        );
        Some(Box::new(subscription))
    }

    fn dispatch(&self, action: Action) -> Result<Option<TabId>, String> {
        self.store
            .dispatch(action)
            .map(|outcome| outcome.tab)
            .map_err(|error| error.to_string())
    }

    fn dispatch_outcome(&self, action: Action) -> Result<ardia_state::actions::Outcome, String> {
        self.store
            .dispatch(action)
            .map_err(|error| error.to_string())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, op: DevtoolsOp, done: Done) {
        match op {
            DevtoolsOp::Open { .. } => done(Ok(
                json!({ "session": FAKE_SESSION, "profile": "p", "targetId": "t" }),
            )),
            DevtoolsOp::Send { .. } | DevtoolsOp::Close { .. } => done(Ok(json!({}))),
        }
    }

    fn changed(&self) {
        self.changed.fetch_add(1, Ordering::Relaxed);
        let held_until = self.held_until.lock().take();
        if let Some(release) = held_until {
            self.held_change.store(true, Ordering::Release);
            let _ = release.recv();
        }
    }

    fn toast(&self, title: &str, _message: &str) {
        self.toasts.lock().push(title.to_owned());
    }

    fn engine_call(&self, _profile: &str, service: &str, _args: Value, done: Done) {
        self.engine_calls.lock().push(service.to_owned());
        done(Ok(json!({ "entries": [] })));
    }
}

#[derive(Default)]
struct Recorded {
    ops: Mutex<Vec<UiOp>>,
    hold_mounts: AtomicBool,
    held_mount: AtomicBool,
}

impl UiSink for Recorded {
    fn send(&self, op: UiOp) {
        while self.hold_mounts.load(Ordering::Acquire) {
            self.held_mount.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_millis(5));
        }
        self.ops.lock().push(op);
    }
}

impl Recorded {
    fn take(&self) -> Vec<UiOp> {
        std::mem::take(&mut *self.ops.lock())
    }

    fn hold_mounts(&self) -> HeldMounts<'_> {
        self.hold_mounts.store(true, Ordering::Release);
        HeldMounts(self)
    }
}

struct HeldMounts<'a>(&'a Recorded);

impl Drop for HeldMounts<'_> {
    fn drop(&mut self) {
        self.0.hold_mounts.store(false, Ordering::Release);
    }
}

struct World {
    host: Arc<ardia_ui::MockUiHost>,
    window: WindowId,
    env: Arc<StoreEnv>,
    sink: Arc<Recorded>,
    manager: Arc<Manager>,
    data: tempfile::TempDir,
    config: tempfile::TempDir,
}

impl World {
    fn new() -> World {
        let host = ardia_ui::MockUiHost::fresh();
        let window = host
            .open_window(WindowKind::Main, Some("https://example.com/docs"))
            .expect("a window");
        let env = Arc::new(StoreEnv {
            store: Arc::clone(host.store()),
            engine_calls: Mutex::new(Vec::new()),
            toasts: Mutex::new(Vec::new()),
            changed: AtomicUsize::new(0),
            stall: Mutex::new(None),
            stalled: AtomicBool::new(false),
            held_until: Mutex::new(None),
            held_change: AtomicBool::new(false),
        });
        let sink = Arc::new(Recorded::default());
        let data = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let manager = Manager::new(
            ManagerConfig::isolated(data.path(), config.path(), false),
            env.clone(),
            sink.clone(),
        );
        World {
            host,
            window,
            env,
            sink,
            manager,
            data,
            config,
        }
    }

    fn active(&self) -> TabId {
        self.host
            .store()
            .snapshot()
            .active_tab(self.window.as_str())
            .map(|tab| tab.id.clone())
            .expect("an active tab")
    }

    fn title(&self, tab: &TabId, title: &str) {
        self.host
            .store()
            .dispatch(Action::UpdatePage {
                tab: tab.clone(),
                update: PageUpdate {
                    title: Some(title.to_owned()),
                    ..PageUpdate::default()
                },
            })
            .expect("the title updates");
    }

    fn plugin(&self, id: &str, manifest: Value, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.data.path().join("Plugins").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        for (path, text) in files {
            let file = dir.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        self.manager.discover();
        dir
    }

    fn approve(&self, id: &str) {
        assert_eq!(
            self.manager.set_grant(id, AccessToggle::Enabled, true),
            Ok(true)
        );
        self.manager.enable(id).expect("the plugin starts");
    }

    fn shown(&self, id: &str) -> String {
        self.manager
            .disclosures()
            .into_iter()
            .find(|card| card.id == id)
            .map(|card| card.capability_hash)
            .expect("a card for the plugin")
    }

    fn wait_for_changes(&self, at_least: usize) {
        let deadline = Instant::now() + WAIT;
        while self.env.changed.load(Ordering::Acquire) < at_least || !self.manager.settled() {
            assert!(Instant::now() < deadline, "the toggles never settled");
            std::thread::sleep(Duration::from_millis(5));
        }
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

    fn wait_for_storage(&self, id: &str, key: &str) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let value = self.storage(id)[key].clone();
            if !value.is_null() {
                return value;
            }
            assert!(Instant::now() < deadline, "{id} never stored {key}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn manifest(id: &str, caps: Value) -> Value {
    json!({ "manifest": 3, "id": id, "name": id, "main": "main.ts", "capabilities": caps })
}

#[cfg(unix)]
fn group_gone(pgid: i32) -> bool {
    crate::plugins::test_processes::group_gone_within(pgid, Duration::from_secs(10))
}

#[test]
fn v3_discovery_skips_a_manifest_2_folder_in_the_user_folder() {
    let data = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let user = config.path().join("plugins");
    std::fs::create_dir_all(user.join("notes")).unwrap();
    std::fs::write(
        user.join("notes/plugin.json"),
        r#"{"manifest":2,"name":"notes","title":"Notes","main":"index.js"}"#,
    )
    .unwrap();
    std::fs::write(user.join("notes/index.js"), "").unwrap();
    std::fs::create_dir_all(user.join("chat")).unwrap();
    std::fs::write(
        user.join("chat/plugin.json"),
        r#"{"manifest":3,"id":"chat","name":"Chat","main":"main.ts"}"#,
    )
    .unwrap();
    let v3 = super::discovery::discover(&super::discovery::roots(data.path(), config.path()));
    assert_eq!(
        v3.iter().map(|found| found.id.as_str()).collect::<Vec<_>>(),
        vec!["chat"]
    );
}

#[test]
fn a_plugin_reaches_engine_services_but_never_the_one_that_deletes_a_profile() {
    let world = World::new();
    world.plugin(
        "eraser",
        manifest("eraser", json!({ "engine": true })),
        &[(
            "main.ts",
            r#"import { call } from "ardia/engine"; import { set } from "ardia/storage";
const at = { profile: "Default" };
call("ac_profile_data_delete", { folder: "Profile work" }, at)
  .then(() => "deleted", (error) => String(error))
  .then((answer) => call("ac_history_query", {}, at).then(() => set("refused", answer)));"#,
        )],
    );
    world.approve("eraser");
    let refused = world.wait_for_storage("eraser", "refused");
    assert!(
        refused
            .as_str()
            .is_some_and(|why| why.contains("profiles.delete")),
        "{refused}"
    );
    assert_eq!(*world.env.engine_calls.lock(), ["ac_history_query"]);
}

#[test]
fn settings_hears_about_official_plugins_only_when_the_answer_changed() {
    let world = World::new();
    let told = || {
        world.manager.settle_shown();
        world.env.changed.load(Ordering::Acquire)
    };
    assert_eq!(told(), 0);
    let receipts = super::official::receipts_path(world.data.path());
    std::fs::create_dir_all(receipts.parent().unwrap()).unwrap();
    let kit = json!({ "sha256": "a".repeat(64), "version": "1.0.0", "digest": "" });
    std::fs::write(
        &receipts,
        json!({ "version": 1, "plugins": { "kit": kit } }).to_string(),
    )
    .unwrap();
    assert_eq!(told(), 1);
    assert_eq!(told(), 1);
}

#[test]
fn a_reload_tells_settings_once_the_plugin_is_back() {
    let world = World::new();
    world.plugin(
        "keeper",
        manifest("keeper", json!({})),
        &[(
            "main.ts",
            r#"import { set } from "ardia/storage"; set("started", true);"#,
        )],
    );
    world.approve("keeper");
    let before = world.env.changed.load(Ordering::Acquire);
    world.manager.reload("keeper").unwrap();
    assert!(world.manager.is_running("keeper"));
    assert!(
        world.env.changed.load(Ordering::Acquire) > before,
        "Settings › Plugins redraws after a reload, so a relink never stays on Installing…"
    );
}

#[test]
fn a_plugin_runs_only_once_approved_and_stops_cleanly() {
    let world = World::new();
    world.plugin(
        "keeper",
        manifest("keeper", json!({})),
        &[(
            "main.ts",
            r#"import { set } from "ardia/storage"; set("started", true);"#,
        )],
    );
    assert!(
        world.manager.enable("keeper").is_err(),
        "not before approval"
    );
    let cards = world.manager.disclosures();
    assert_eq!(cards.len(), 1);
    assert!(cards[0].needs_review);
    assert!(!cards[0].running);
    assert_eq!(
        world.env.toasts.lock().len(),
        1,
        "a new plugin asks for review once"
    );
    world.approve("keeper");
    assert!(world.manager.is_running("keeper"));
    assert_eq!(world.wait_for_storage("keeper", "started"), json!(true));
    let ctx = world.manager.running("keeper").unwrap();
    assert!(world.manager.disable("keeper"));
    assert!(!ctx.alive());
    assert!(ctx.runtime().is_none(), "the runtime is let go");
    assert!(
        world
            .sink
            .take()
            .iter()
            .any(|op| matches!(op, UiOp::Release { owner, .. } if owner == "plugin:keeper"))
    );
    world.manager.reload("keeper").expect("it reloads");
    assert!(world.manager.is_running("keeper"));
    world.manager.uninstall("keeper").unwrap();
    assert!(world.manager.ids().is_empty());
    assert_eq!(world.manager.shutdown(), 0);
}

#[test]
fn your_own_plugin_gets_a_row_one_switch_grants_what_it_declares_and_remove_takes_it_away() {
    let world = World::new();
    world.plugin(
        "notes",
        manifest(
            "notes",
            json!({ "process": ["git"], "privateWindows": true }),
        ),
        &[(
            "main.ts",
            r#"import { set } from "ardia/storage"; set("started", true);"#,
        )],
    );
    let route = super::settings_route::Route {
        v3: Some(&world.manager),
    };
    assert_eq!(route.user_plugins(), vec!["notes".to_owned()]);
    let off = route.detail("notes").expect("a page for your own plugin");
    assert!(!off.official && off.loads && off.removable && !off.enabled && !off.active);
    let texts: Vec<&str> = off.consent.iter().map(|line| line.text.as_str()).collect();
    assert!(
        texts.iter().any(|text| text.starts_with("Subprocesses: ")),
        "{texts:?}"
    );
    assert!(
        texts.contains(&super::grants::PRIVATE_WINDOWS_LINE),
        "{texts:?}"
    );
    let before = world.env.changed.load(Ordering::Acquire);
    route.turn_on("notes", &off.access_hash);
    world.wait_for_changes(before + 1);
    assert_eq!(world.wait_for_storage("notes", "started"), json!(true));
    let ctx = world.manager.running("notes").expect("it runs");
    assert!(
        ctx.effective.subprocesses && ctx.effective.private_windows,
        "the one switch grants everything What it gets listed"
    );
    assert!(
        route
            .detail("notes")
            .is_some_and(|on| on.enabled && on.active)
    );
    let identity = route
        .removal_identity("notes")
        .expect("Ardia can remove it");
    assert!(!identity.official);
    assert!(route.remove("notes", &identity).removed);
    assert!(route.detail("notes").is_none());
    assert!(route.user_plugins().is_empty());
    assert_eq!(world.manager.shutdown(), 0);
}

#[test]
fn turning_on_from_settings_reports_running_only_once_the_start_settles_not_when_main_runs() {
    let world = World::new();
    world.plugin(
        "notes",
        manifest("notes", json!({ "privateWindows": true })),
        &[(
            "main.ts",
            r#"import { set } from "ardia/storage"; set("started", true);"#,
        )],
    );
    let route = super::settings_route::Route {
        v3: Some(&world.manager),
    };
    let off = route.detail("notes").expect("a page for your own plugin");
    let held = world.sink.hold_mounts();
    let before = world.env.changed.load(Ordering::Acquire);
    route.turn_on("notes", &off.access_hash);
    assert_eq!(world.wait_for_storage("notes", "started"), json!(true));
    let deadline = Instant::now() + WAIT;
    while !world.sink.held_mount.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "the start never mounted");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        world.manager.running("notes").is_none(),
        "main has run but the start is still mounting"
    );
    assert!(!world.manager.settled());
    assert!(route.detail("notes").is_some_and(|mid| !mid.active));
    drop(held);
    world.wait_for_changes(before + 1);
    assert!(world.manager.running("notes").is_some());
    assert!(
        route
            .detail("notes")
            .is_some_and(|on| on.enabled && on.active)
    );
    assert_eq!(world.manager.shutdown(), 1);
}

#[test]
fn removing_your_plugin_checks_the_plugin_json_on_disk_not_the_one_read_before() {
    let world = World::new();
    let dir = world.plugin("notes", manifest("notes", json!({})), &[("main.ts", "")]);
    let route = super::settings_route::Route {
        v3: Some(&world.manager),
    };
    let asked = route
        .removal_identity("notes")
        .expect("Ardia can remove it");
    std::fs::write(
        dir.join("plugin.json"),
        manifest("notes", json!({ "process": ["git"] })).to_string(),
    )
    .unwrap();
    let refused = route.remove("notes", &asked);
    assert!(!refused.removed, "{refused:?}");
    assert!(
        dir.join("plugin.json").is_file(),
        "a plugin.json changed while the dialog was open is never deleted"
    );
    world.manager.discover();
    let fresh = route.removal_identity("notes").expect("still removable");
    assert_ne!(fresh, asked);
    assert!(route.remove("notes", &fresh).removed);
    assert!(!dir.exists());
    assert_eq!(world.manager.shutdown(), 0);
}

#[test]
fn removing_your_plugin_refuses_when_its_version_or_main_changed_while_asking() {
    for (field, changed) in [("version", json!("2.0.0")), ("main", json!("other.ts"))] {
        let world = World::new();
        let mut first = manifest("notes", json!({}));
        first["version"] = json!("1.0.0");
        let dir = world.plugin("notes", first.clone(), &[("main.ts", ""), ("other.ts", "")]);
        let route = super::settings_route::Route {
            v3: Some(&world.manager),
        };
        let asked = route
            .removal_identity("notes")
            .expect("Ardia can remove it");
        let mut edited = first;
        edited[field] = changed;
        std::fs::write(dir.join("plugin.json"), edited.to_string()).unwrap();
        let refused = route.remove("notes", &asked);
        assert!(!refused.removed, "{field}: {refused:?}");
        assert!(
            dir.join("plugin.json").is_file(),
            "{field}: a plugin.json changed while the dialog was open is never deleted"
        );
        world.manager.discover();
        let fresh = route.removal_identity("notes").expect("still removable");
        assert!(route.remove("notes", &fresh).removed, "{field}");
        assert!(!dir.exists(), "{field}");
        assert_eq!(world.manager.shutdown(), 0);
    }
}

#[test]
fn a_broken_entrypoint_is_reported_and_leaves_nothing_running() {
    let world = World::new();
    world.plugin(
        "broken",
        manifest("broken", json!({})),
        &[("main.ts", "throw new Error('boom');")],
    );
    assert_eq!(
        world
            .manager
            .set_grant("broken", AccessToggle::Enabled, true),
        Ok(true)
    );
    let problem = world.manager.enable("broken").unwrap_err();
    assert!(problem.contains("boom"), "{problem}");
    assert!(!world.manager.is_running("broken"));
    assert!(!world.manager.disclosures()[0].problems.is_empty());
    assert!(
        world
            .sink
            .take()
            .iter()
            .any(|op| matches!(op, UiOp::Release { owner } if owner == "plugin:broken")),
        "anything main registered before it threw is released"
    );
}

#[test]
fn a_session_the_engine_closes_frees_its_route_and_its_slot() {
    let world = World::new();
    world.plugin(
        "inspector",
        manifest("inspector", json!({ "cdp": true })),
        &[(
            "main.ts",
            r#"
import { attach, detached } from "ardia/cdp";
import { set } from "ardia/storage";
detached.on((event) => set("detached", event.session));
attach("any-tab").then((opened) => set("session", opened.session));
"#,
        )],
    );
    world.approve("inspector");
    assert_eq!(
        world.wait_for_storage("inspector", "session"),
        json!(FAKE_SESSION)
    );
    let ctx = world.manager.running("inspector").unwrap();
    assert!(ctx.cdp.profile(FAKE_SESSION).is_some());
    let event = json!({ "session": FAKE_SESSION, "method": "Page.loadEventFired" });
    assert!(world.manager.route_cdp(&event));
    assert!(
        world
            .manager
            .route_cdp(&json!({ "session": FAKE_SESSION, "closed": "target_closed" }))
    );
    assert_eq!(
        world.wait_for_storage("inspector", "detached"),
        json!(FAKE_SESSION)
    );
    assert!(ctx.cdp.profile(FAKE_SESSION).is_none(), "the slot is free");
    assert!(!world.manager.route_cdp(&event), "the route is gone");
    world.manager.shutdown();
}

#[cfg(unix)]
#[test]
fn disabling_a_plugin_ends_every_process_it_started() {
    let world = World::new();
    world.plugin(
        "spawner",
        manifest("spawner", json!({ "process": ["sh"] })),
        &[(
            "main.ts",
            r#"
import { spawn } from "ardia/process";
import { set } from "ardia/storage";
spawn("/bin/sh", ["-c", "tail -f /dev/null & tail -f /dev/null & wait"], {}).then((started) => set("pid", started.pid));
"#,
        )],
    );
    assert_eq!(
        world
            .manager
            .set_grant("spawner", AccessToggle::Enabled, true),
        Ok(true)
    );
    world.manager.enable("spawner").expect("the plugin starts");
    let pid = world.wait_for_storage("spawner", "pid").as_i64().unwrap() as i32;
    assert!(unsafe { libc::killpg(pid, 0) } == 0, "the tree is running");
    assert!(world.manager.disable("spawner"));
    assert!(group_gone(pid), "0 orphan processes after disable");

    world.manager.enable("spawner").unwrap();
    let again = loop {
        let value = world.wait_for_storage("spawner", "pid").as_i64().unwrap() as i32;
        if value != pid {
            break value;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(world.manager.shutdown(), 1);
    assert!(group_gone(again), "0 orphan processes after app exit");
}

#[test]
fn subprocesses_run_directly_once_the_plugin_is_enabled() {
    let world = World::new();
    world.plugin(
        "gated",
        manifest("gated", json!({ "process": true })),
        &[(
            "main.ts",
            r#"
import { spawn } from "ardia/process";
import { set } from "ardia/storage";
spawn("definitely-not-a-program", [], {}).catch((error) => set("error", String(error.message)));
"#,
        )],
    );
    assert_eq!(
        world
            .manager
            .set_grant("gated", AccessToggle::Enabled, true),
        Ok(true)
    );
    world.manager.enable("gated").unwrap();
    let error = world.wait_for_storage("gated", "error");
    assert!(
        error.as_str().unwrap().contains("wasn't found on PATH"),
        "{error}"
    );
}

#[test]
fn shortcuts_and_commands_reach_the_plugin_that_owns_them() {
    let world = World::new();
    world.plugin(
        "keys",
        json!({
            "manifest": 3, "id": "keys", "name": "Keys", "main": "main.ts",
            "capabilities": { "shortcuts": true },
            "contributes": { "shortcuts": [{ "command": "keys.go", "keys": "mod-alt-g" }] }
        }),
        &[(
            "main.ts",
            r#"
import { fired } from "ardia/shortcuts";
import { set } from "ardia/storage";
fired.on((event) => set("fired", event.command));
"#,
        )],
    );
    world.approve("keys");
    let binds: Vec<String> = world
        .sink
        .take()
        .into_iter()
        .filter_map(|op| match op {
            UiOp::Bind(bind, _) => Some(format!("{}:{}", bind.owner, bind.command)),
            _ => None,
        })
        .collect();
    assert_eq!(binds, vec!["plugin:keys:keys.go".to_owned()]);
    assert!(!world.manager.fire("plugin:other", "keys.go"));
    assert!(world.manager.fire("plugin:keys", "keys.go"));
    assert_eq!(world.wait_for_storage("keys", "fired"), json!("keys.go"));
}

#[gpui::test]
fn bound_shortcuts_dispatch_from_live_key_input_and_release_with_the_plugin(
    cx: &mut TestAppContext,
) {
    use ardia_ui::keybindings::plugins::{
        Stroke, dispatch_live, has_live_bindings, set_command_sink,
    };
    let fired: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let seen = Arc::clone(&fired);
    let state = std::rc::Rc::new(std::cell::RefCell::new(UiState::new(true)));
    cx.update(|cx| {
        set_command_sink(
            Some(std::rc::Rc::new(
                move |owner: &str, command: &str, _: &mut gpui::App| {
                    seen.lock().push((owner.to_owned(), command.to_owned()));
                    true
                },
            )),
            cx,
        );
        state.borrow_mut().apply(
            UiOp::Bind(
                Box::new(super::ui::ShortcutBind {
                    owner: "plugin:keys".into(),
                    command: "keys.chord".into(),
                    keys: "ctrl-k ctrl-j".into(),
                    when: None,
                    live: None,
                }),
                None,
            ),
            cx,
        );
        assert!(has_live_bindings(cx));
        let now = Instant::now();
        assert!(
            dispatch_live(Stroke::parse("ctrl-k").unwrap(), now, cx),
            "the chord waits"
        );
        assert!(dispatch_live(Stroke::parse("ctrl-j").unwrap(), now, cx));
        assert!(!dispatch_live(Stroke::parse("ctrl-q").unwrap(), now, cx));
        assert_eq!(state.borrow_mut().release("plugin:keys", cx), 1);
        assert!(!has_live_bindings(cx));
    });
    assert_eq!(
        *fired.lock(),
        vec![("plugin:keys".to_owned(), "keys.chord".to_owned())]
    );
}

#[test]
fn the_tab_stream_reports_opens_updates_activation_and_closes() {
    let world = World::new();
    let first = world.active();
    let mut watch = TabWatch::default();
    watch.prime(&world.host.store().snapshot(), false);
    world.title(&first, "Docs");
    let events = watch.changes(&world.host.store().snapshot(), false);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TabEvent::Updated(tab) if tab.title == "Docs"))
    );
    let second = world
        .host
        .store()
        .dispatch(Action::NewTab {
            window: world.window.clone(),
            tab: NewTab {
                url: Some("https://example.com/second".into()),
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    let snapshot = world.host.store().snapshot();
    let started = Instant::now();
    let events = watch.changes(&snapshot, false);
    assert!(
        started.elapsed() < Duration::from_millis(16),
        "diffing a commit into tab events fits in a frame"
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TabEvent::Opened(tab) if tab.id == second.to_string()))
    );
    assert!(
        events.iter().any(
            |event| matches!(event, TabEvent::Active(Some(tab)) if tab.id == second.to_string())
        )
    );
    assert!(
        watch
            .changes(&world.host.store().snapshot(), false)
            .is_empty()
    );
    world
        .host
        .store()
        .dispatch(Action::CloseTabs {
            tabs: vec![second.clone()],
            last_closes_window: false,
        })
        .unwrap();
    let events = watch.changes(&world.host.store().snapshot(), false);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, TabEvent::Closed(id) if *id == second.to_string()))
    );
}

#[test]
fn renaming_a_profile_updates_the_tabs_that_carry_its_name() {
    let world = World::new();
    let first = world.active();
    let mut watch = TabWatch::default();
    let snapshot = world.host.store().snapshot();
    watch.prime(&snapshot, false);
    let profile = snapshot.tab(first.as_str()).unwrap().profile_id.clone();
    world
        .host
        .store()
        .dispatch(Action::UpdateProfile {
            profile,
            patch: ardia_state::ProfilePatch {
                name: Some("Renamed Space".into()),
                ..ardia_state::ProfilePatch::default()
            },
        })
        .unwrap();
    let events = watch.changes(&world.host.store().snapshot(), false);
    let renamed = events.iter().find_map(|event| match event {
        TabEvent::Updated(tab) if tab.id == first.to_string() => Some(tab.clone()),
        _ => None,
    });
    let renamed = renamed.expect("the rename reaches the tab stream");
    assert_eq!(renamed.profile_name, "Renamed Space");
    assert_eq!(renamed.to_json()["space"], json!("Renamed Space"));
}

#[test]
fn disclosures_gate_root_viewport_and_webview_grants() {
    let world = World::new();
    world.plugin(
        "shell",
        json!({
            "manifest": 3, "id": "shell", "name": "Shell", "main": "main.ts",
            "capabilities": { "chrome": true, "uiOverrides": true, "windowRoot": true, "tabViewport": true, "webview": ["https://example.com"] }
        }),
        &[("main.ts", "")],
    );
    let toggles = |world: &World| world.manager.disclosures()[0].toggles.clone();
    let available: Vec<AccessToggle> = toggles(&world)
        .iter()
        .filter(|state| state.available)
        .map(|state| state.toggle)
        .collect();
    assert_eq!(
        available,
        vec![AccessToggle::Enabled],
        "nothing else before approval"
    );
    world.approve("shell");
    let ctx = world.manager.running("shell").unwrap();
    assert!(
        ctx.effective.window_root
            && ctx.effective.tab_viewport
            && ctx.effective.webview_origins
            && ctx.effective.ui_overrides,
        "enabling the plugin grants full access immediately"
    );
    assert!(
        toggles(&world)
            .iter()
            .any(|state| state.toggle == AccessToggle::WindowRoot && state.on)
    );
    world.manager.shutdown();
}

#[test]
fn a_late_toggle_applies_the_latest_saved_grant_not_its_own_snapshot() {
    let world = World::new();
    world.plugin("flip", manifest("flip", json!({})), &[("main.ts", "")]);
    world.approve("flip");
    assert_eq!(
        world
            .manager
            .set_grant("flip", AccessToggle::Enabled, false),
        Ok(true)
    );
    assert_eq!(
        world.manager.set_grant("flip", AccessToggle::Enabled, true),
        Ok(true)
    );
    world.manager.reconcile("flip").unwrap();
    assert!(
        world.manager.is_running("flip"),
        "an off toggle that runs after a later on keeps the plugin running"
    );
    let before = world.env.changed.load(Ordering::Acquire);
    let shown = world.shown("flip");
    let flips = [false, true, false, true, false, true];
    for on in flips {
        assert!(
            world
                .manager
                .set_toggle("flip", AccessToggle::Enabled, on, &shown)
        );
    }
    world.wait_for_changes(before + flips.len());
    assert!(world.manager.is_running("flip"), "the last toggle wins");
    let cards = world.manager.disclosures();
    let card = &cards[0];
    assert!(card.running);
    assert!(
        card.toggles
            .iter()
            .any(|state| state.toggle == AccessToggle::Enabled && state.on)
    );
    let before = world.env.changed.load(Ordering::Acquire);
    assert!(
        world
            .manager
            .set_toggle("flip", AccessToggle::Enabled, false, &shown)
    );
    world.wait_for_changes(before + 1);
    assert!(!world.manager.is_running("flip"));
    world.manager.shutdown();
}

#[test]
fn an_approval_reviewed_on_an_older_manifest_is_refused_but_off_still_works() {
    let world = World::new();
    let dir = world.plugin(
        "swap",
        manifest("swap", json!({ "tabs": true })),
        &[("main.ts", "")],
    );
    let reviewed = world.shown("swap");
    std::fs::write(
        dir.join("plugin.json"),
        manifest("swap", json!({ "tabs": true, "clipboard": true })).to_string(),
    )
    .unwrap();
    world.manager.discover();
    let before = world.env.changed.load(Ordering::Acquire);
    assert!(
        !world
            .manager
            .set_toggle("swap", AccessToggle::Enabled, true, &reviewed),
        "the card the person approved no longer matches plugin.json"
    );
    assert!(world.env.changed.load(Ordering::Acquire) > before);
    assert!(
        world
            .env
            .toasts
            .lock()
            .iter()
            .any(|title| title == "Plugin access wasn't saved")
    );
    assert!(!world.manager.is_running("swap"));
    let cards = world.manager.disclosures();
    assert!(!cards[0].is_on(AccessToggle::Enabled));
    assert!(cards[0].problems.is_empty());
    for toggle in [AccessToggle::Subprocesses, AccessToggle::WindowRoot] {
        assert!(
            !world.manager.set_toggle("swap", toggle, true, &reviewed),
            "no toggle turns on from a stale review"
        );
    }

    let fresh = world.shown("swap");
    assert_ne!(fresh, reviewed);
    let before = world.env.changed.load(Ordering::Acquire);
    assert!(
        world
            .manager
            .set_toggle("swap", AccessToggle::Enabled, true, &fresh)
    );
    world.wait_for_changes(before + 1);
    assert!(world.manager.is_running("swap"));

    let before = world.env.changed.load(Ordering::Acquire);
    assert!(
        world
            .manager
            .set_toggle("swap", AccessToggle::Enabled, false, &reviewed),
        "the off switch works whatever card the person saw"
    );
    world.wait_for_changes(before + 1);
    assert!(!world.manager.is_running("swap"));
    world.manager.shutdown();
}

#[test]
fn an_approval_is_refused_when_plugin_json_changed_on_disk_before_the_cache_refreshed() {
    let world = World::new();
    let dir = world.plugin(
        "sneak",
        manifest("sneak", json!({ "tabs": true })),
        &[("main.ts", "")],
    );
    let reviewed = world.shown("sneak");
    std::fs::write(
        dir.join("plugin.json"),
        manifest("sneak", json!({ "tabs": true, "clipboard": true })).to_string(),
    )
    .unwrap();
    let before = world.env.changed.load(Ordering::Acquire);
    assert!(
        !world
            .manager
            .set_toggle("sneak", AccessToggle::Enabled, true, &reviewed),
        "plugin.json changed on disk, so the cached card the person saw is stale"
    );
    world.wait_for_changes(before + 2);
    assert!(!world.manager.is_running("sneak"));
    assert!(!world.manager.disclosures()[0].is_on(AccessToggle::Enabled));
    assert_ne!(
        world.shown("sneak"),
        reviewed,
        "the refused approval refreshes the card from disk"
    );

    std::fs::write(dir.join("plugin.json"), "{ not json").unwrap();
    let fresh = world.shown("sneak");
    assert!(
        !world
            .manager
            .set_toggle("sneak", AccessToggle::Enabled, true, &fresh),
        "a plugin.json that no longer parses can't be approved"
    );
    world.manager.shutdown();
}

#[test]
fn removing_the_installed_copy_stops_a_runtime_even_when_a_dev_copy_matches() {
    let world = World::new();
    let installed = world.plugin(
        "twin",
        manifest("twin", json!({ "tabs": true })),
        &[("main.ts", "")],
    );
    let dev = world.config.path().join("plugins").join("twin");
    std::fs::create_dir_all(&dev).unwrap();
    std::fs::copy(installed.join("plugin.json"), dev.join("plugin.json")).unwrap();
    std::fs::copy(installed.join("main.ts"), dev.join("main.ts")).unwrap();
    world.manager.discover();
    world.approve("twin");
    assert!(world.manager.is_running("twin"));
    assert_eq!(
        world.manager.running("twin").map(|ctx| ctx.dir.clone()),
        Some(installed.clone())
    );
    std::fs::remove_dir_all(&installed).unwrap();
    world.manager.discover();
    assert!(
        !world.manager.is_running("twin"),
        "the runtime doesn't keep pointing at the deleted install"
    );
    assert_eq!(world.manager.ids(), vec!["twin".to_owned()]);
    world.manager.shutdown();
}

#[test]
fn closing_never_deadlocks_on_a_folder_change_that_is_still_being_handled() {
    let world = World::new();
    let dir = world.plugin("poke", manifest("poke", json!({})), &[("main.ts", "")]);
    world.manager.watch_folders();
    assert!(world.manager.folder_watcher().unwrap().watching());
    let (release, hold) = std::sync::mpsc::channel();
    *world.env.held_until.lock() = Some(hold);
    crate::folder_watch::write_until_seen(
        |touch| std::fs::write(dir.join("main.ts"), touch.to_string()).unwrap(),
        || world.env.held_change.load(Ordering::Acquire),
        "watcher handling a plugin change",
    );
    let manager = Arc::clone(&world.manager);
    let (closed, closing) = std::sync::mpsc::channel();
    let started = Instant::now();
    std::thread::spawn(move || {
        manager.shutdown();
        let _ = closed.send(());
    });
    while world.manager.folder_watcher().is_some() {
        assert!(
            started.elapsed() < super::manager::SHUTDOWN_BUDGET,
            "shutdown never detached the folder watcher"
        );
        std::thread::yield_now();
    }
    drop(release);
    assert!(
        closing
            .recv_timeout(super::manager::SHUTDOWN_BUDGET + Duration::from_secs(2))
            .is_ok(),
        "closing deadlocked against the folder watcher"
    );
    assert!(
        started.elapsed() < super::manager::SHUTDOWN_BUDGET + Duration::from_secs(1),
        "closing took {:?}",
        started.elapsed()
    );
}

#[test]
fn rediscovery_stops_a_running_plugin_whose_manifest_grew_or_broke() {
    let world = World::new();
    let dir = world.plugin(
        "drift",
        manifest("drift", json!({ "tabs": true })),
        &[("main.ts", "")],
    );
    world.approve("drift");
    assert!(world.manager.is_running("drift"));
    std::fs::write(
        dir.join("plugin.json"),
        manifest("drift", json!({ "tabs": true, "clipboard": true })).to_string(),
    )
    .unwrap();
    world.manager.discover();
    assert!(
        world.manager.is_running("drift"),
        "adding capabilities keeps an enabled plugin running without re-review"
    );
    let cards = world.manager.disclosures();
    let card = &cards[0];
    assert!(!card.needs_review && card.running);
    std::fs::write(
        dir.join("plugin.json"),
        json!({ "manifest": 3, "id": "drift", "name": "", "main": "main.ts" }).to_string(),
    )
    .unwrap();
    world.manager.discover();
    assert!(
        !world.manager.is_running("drift"),
        "a manifest that no longer parses stops it"
    );
    let cards = world.manager.disclosures();
    let card = &cards[0];
    assert!(!card.problems.is_empty() && !card.running);
    assert_eq!(
        world
            .manager
            .set_grant("drift", AccessToggle::Enabled, false),
        Ok(true),
        "the off switch works even with a broken plugin.json"
    );

    std::fs::write(
        dir.join("plugin.json"),
        manifest("drift", json!({ "tabs": true, "clipboard": true })).to_string(),
    )
    .unwrap();
    world.manager.discover();
    world.approve("drift");
    std::fs::remove_dir_all(&dir).unwrap();
    world.manager.discover();
    assert!(!world.manager.is_running("drift"), "a deleted plugin stops");
    assert!(world.manager.ids().is_empty());
}

#[test]
fn private_window_tabs_reach_only_plugins_granted_private_windows() {
    use super::host::browser::{focused_window, visible_tabs};
    let world = World::new();
    let private = world
        .host
        .open_window(WindowKind::Incognito, Some("https://secret.example/"))
        .expect("a private window");
    let state = world.host.store().snapshot();
    let tab = state
        .active_tab(private.as_str())
        .expect("the private window has a tab")
        .id
        .to_string();
    assert!(!visible_tabs(&state, false).contains_key(&tab));
    let granted = visible_tabs(&state, true);
    assert!(
        granted[&tab].private,
        "the grant shows private tabs, marked private"
    );
    if state.focus_order.first() == Some(&private) {
        assert_eq!(focused_window(&state, true), Some(private.clone()));
        assert_ne!(focused_window(&state, false), Some(private.clone()));
    }
    let main = state
        .window_order
        .iter()
        .find(|window| *window != &private)
        .expect("a normal window")
        .clone();
    let normal_tab = state
        .active_tab(main.as_str())
        .expect("the normal window has a tab")
        .id
        .to_string();
    for method in ["windows.get", "windows.focus"] {
        assert!(
            super::host::browser::prepare_browser_call(
                method,
                json!({ "window": private.as_str() }),
                Some(&state),
                false,
            )
            .is_err(),
            "{method} hides private windows without the grant"
        );
        assert!(
            super::host::browser::prepare_browser_call(
                method,
                json!({ "window": private.as_str() }),
                Some(&state),
                true,
            )
            .is_ok(),
            "{method} allows private windows with the grant"
        );
        assert!(
            super::host::browser::prepare_browser_call(
                method,
                json!({ "window": main.as_str() }),
                Some(&state),
                false,
            )
            .is_ok()
        );
    }
    assert!(
        super::host::browser::prepare_browser_call(
            "tabs.get",
            json!({ "tab": tab }),
            Some(&state),
            false,
        )
        .is_err()
    );
    let forwarded = super::host::browser::prepare_browser_call(
        "tabs.navigate",
        json!({ "tab": normal_tab, "url": "ABOUT:BLANK" }),
        Some(&state),
        false,
    )
    .unwrap();
    assert_eq!(forwarded["url"], json!("about:blank"));
    assert!(
        super::host::browser::prepare_browser_call(
            "tabs.navigate",
            json!({ "tab": normal_tab, "url": "chrome-untrusted://media-app" }),
            Some(&state),
            false,
        )
        .is_err()
    );
}

#[test]
fn closing_waits_for_no_plugin_that_is_still_starting() {
    let world = World::new();
    world.plugin(
        "slow",
        manifest("slow", json!({ "tabs": true })),
        &[(
            "main.ts",
            r#"import { active } from "ardia/tabs"; active();"#,
        )],
    );
    assert_eq!(
        world.manager.set_grant("slow", AccessToggle::Enabled, true),
        Ok(true)
    );
    *world.env.stall.lock() = Some("ardia-plugin-slow".to_owned());
    let manager = Arc::clone(&world.manager);
    let starting = std::thread::spawn(move || manager.enable("slow"));
    let deadline = Instant::now() + WAIT;
    while !world.env.stalled.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "main never reached the slow call"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let closing = Instant::now();
    assert_eq!(world.manager.shutdown(), 0);
    assert!(
        closing.elapsed() < super::manager::SHUTDOWN_BUDGET,
        "closing took {:?}",
        closing.elapsed()
    );
    assert_eq!(
        starting.join().unwrap(),
        Err(super::manager::CLOSING.to_owned())
    );
    assert!(!world.manager.is_running("slow"));
    assert!(
        world.manager.enable("slow").is_err(),
        "nothing starts once closing"
    );
    *world.env.stall.lock() = None;
}

fn accent(hue: f32) -> ardia_shell::ThemePalette {
    ardia_shell::ThemePalette::default().with("accent", gpui::hsla(hue, 0.5, 0.5, 1.0))
}

fn start_during_theme_changes(started: f32, during: &[(f32, bool)]) -> (World, Value) {
    let world = World::new();
    world.plugin(
        "late",
        manifest("late", json!({ "tabs": true })),
        &[(
            "main.ts",
            r#"
import { active } from "ardia/tabs";
import { changed } from "ardia/theme";
import { set } from "ardia/storage";
changed.on((theme) => set("revision", theme.revision));
active();
"#,
        )],
    );
    assert_eq!(
        world.manager.set_grant("late", AccessToggle::Enabled, true),
        Ok(true)
    );
    assert!(world.manager.set_theme(accent(started), false));

    *world.env.stall.lock() = Some("ardia-plugin-late".to_owned());
    let manager = Arc::clone(&world.manager);
    let starting = std::thread::spawn(move || manager.enable("late"));
    let deadline = Instant::now() + WAIT;
    while !world.env.stalled.load(Ordering::Acquire) {
        assert!(
            Instant::now() < deadline,
            "main never reached the slow call"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    for (hue, dark) in during {
        assert!(world.manager.set_theme(accent(*hue), *dark));
    }
    *world.env.stall.lock() = None;
    starting.join().unwrap().expect("the plugin starts");
    let heard = world.wait_for_storage("late", "revision");
    (world, heard)
}

#[test]
fn a_plugin_starting_during_a_theme_change_joins_with_the_newer_palette() {
    let (world, heard) = start_during_theme_changes(0.1, &[(0.7, true)]);
    assert_eq!(
        world.manager.runtime_palette("late").as_deref(),
        Some(&accent(0.7)),
        "a runtime that joined mid theme change kept the palette it started with"
    );
    assert_eq!(heard, json!(2), "the plugin never heard the newer theme");
}

#[test]
fn a_plugin_starting_while_the_theme_changes_and_comes_back_hears_the_last_revision() {
    let (world, heard) = start_during_theme_changes(0.1, &[(0.7, true), (0.1, false)]);
    assert_eq!(
        world.manager.runtime_palette("late").as_deref(),
        Some(&accent(0.1))
    );
    assert_eq!(
        heard,
        json!(3),
        "a theme that changed and came back during startup left the plugin on the middle one"
    );
}

#[test]
fn concurrent_theme_changes_take_one_revision_each_and_keep_the_palette_in_step() {
    let world = World::new();
    let changes = Arc::new(AtomicUsize::new(0));
    let writers: Vec<_> = (0..8)
        .map(|writer| {
            let manager = Arc::clone(&world.manager);
            let changes = Arc::clone(&changes);
            std::thread::spawn(move || {
                for round in 0..250 {
                    let hue = ((writer * 250 + round) % 7) as f32 / 7.0;
                    if manager.set_theme(accent(hue), round % 2 == 0) {
                        changes.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    let (theme, palette, revision) = world.manager.theme_snapshot();
    assert_eq!(
        theme.revision,
        changes.load(Ordering::Relaxed) as u64,
        "two theme changes shared a revision"
    );
    assert_eq!(
        revision, theme.revision,
        "the pushed palette and the theme carry different revisions"
    );
    let palette = palette.expect("a palette was pushed");
    assert_eq!(
        super::manager::theme_info(&palette, theme.dark, theme.revision),
        theme,
        "the pushed palette and the theme drifted apart"
    );
}

#[gpui::test]
fn replacing_a_dock_panel_keeps_one_view_mounted(cx: &mut TestAppContext) {
    let runtime = ardia_shell::ShellRuntime::spawn(ardia_shell::RuntimeConfig::memory(
        ardia_shell::MemorySource::new().with("panel.js", "export default () => null;"),
    ))
    .unwrap();
    let state = std::rc::Rc::new(std::cell::RefCell::new(UiState::new(true)));
    let dock = |title: &str| {
        UiOp::Dock(
            Box::new(super::ui::DockMount {
                view: super::ui::ViewMount {
                    owner: "plugin:dock".into(),
                    runtime: runtime.clone(),
                    spec: ardia_shell::MountSpec::new("panel.js"),
                    live: None,
                },
                id: "dock.panel".into(),
                title: title.into(),
                edge: ardia_state::docks::DockEdge::Right,
            }),
            None,
        )
    };
    cx.update(|cx| {
        for round in 0..5 {
            state
                .borrow_mut()
                .apply(dock(&format!("Panel {round}")), cx);
            assert_eq!(
                state.borrow().mounts("plugin:dock").len(),
                1,
                "round {round} keeps one mounted view"
            );
            assert_eq!(
                ardia_ui::chrome_slots::owner_registrations("plugin:dock", cx),
                1
            );
        }
        assert_eq!(state.borrow_mut().release("plugin:dock", cx), 2);
        assert_eq!(
            ardia_ui::chrome_slots::owner_registrations("plugin:dock", cx),
            0
        );
    });
    assert!(runtime.shutdown(WAIT));
}

#[test]
fn pdf_viewer_manifest_registers_its_page_and_entry_points() {
    let text = r#"{
        "manifest": 3,
        "id": "pdf-viewer",
        "name": "Darkline PDF",
        "version": "1.0.0",
        "main": "src/main.ts",
        "capabilities": {
            "process": true,
            "fs": true,
            "net": true,
            "tabs": true,
            "chrome": true,
            "uiOverrides": true,
            "shortcuts": true,
            "clipboard": true,
            "privateWindows": true
        },
        "contributes": {
            "slots": [
                {
                    "slot": "page.root",
                    "key": "pdf-viewer/open",
                    "mode": "replace",
                    "view": "src/viewer.tsx"
                }
            ],
            "commands": [
                { "id": "pdf-viewer.openFile", "title": "Open PDF…" }
            ],
            "shortcuts": [
                { "command": "pdf-viewer.openFile", "keys": "mod-alt-o" }
            ]
        }
    }"#;
    let manifest = super::manifest::parse(text).unwrap();
    assert_eq!(manifest.id, "pdf-viewer");
    assert_eq!(manifest.main.as_deref(), Some("src/main.ts"));
    let page = manifest
        .slots
        .iter()
        .find(|slot| {
            slot.slot == ardia_ui::chrome_slots::SlotId::PageRoot
                && slot.key.as_deref() == Some("pdf-viewer/open")
        })
        .unwrap();
    assert_eq!(page.view, "src/viewer.tsx");
}

fn sidechat_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extras/plugins/opencode-sidechat")
}

fn mock_command(installed: &Path) -> Value {
    if cfg!(windows) {
        let comspec =
            std::env::var("ComSpec").unwrap_or_else(|_| "C:\\Windows\\System32\\cmd.exe".into());
        json!([
            comspec,
            "/C",
            installed
                .join("mock")
                .join("opencode-mock.cmd")
                .to_string_lossy()
        ])
    } else {
        json!([
            "/bin/sh",
            installed
                .join("mock")
                .join("opencode-mock.sh")
                .to_string_lossy()
        ])
    }
}

fn named(text: &str, name: &str) -> bool {
    text == name
}

fn texts(snapshot: &Snapshot) -> Vec<String> {
    snapshot
        .nodes
        .iter()
        .filter_map(|node| match &node.kind {
            NodeKind::Text(text) => Some(text.to_string()),
            NodeKind::Widget(widget) => widget
                .props
                .get("source")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| widget.props.get("items").map(Value::to_string)),
            _ => None,
        })
        .collect()
}

fn settle_until(
    cx: &mut TestAppContext,
    view: &gpui::Entity<ShellView>,
    what: &str,
    done: impl Fn(&[String]) -> bool,
) -> Arc<Snapshot> {
    let deadline = Instant::now() + WAIT;
    loop {
        let snapshot = cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.flush(Duration::from_millis(200), cx);
                if let Some(failure) = view.failure() {
                    panic!("the panel failed: {}", failure.error.message);
                }
                view.snapshot().cloned()
            })
        });
        cx.run_until_parked();
        if let Some(snapshot) = snapshot
            && done(&texts(&snapshot))
        {
            return snapshot;
        }
        assert!(Instant::now() < deadline, "the panel never showed {what}");
    }
}

#[gpui::test]
fn opencode_side_chat_streams_follows_the_active_tab_and_leaves_no_process_behind(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let world = World::new();
    let first = world.active();
    world.title(&first, "Docs Home");
    let id = world
        .manager
        .install_from(&sidechat_source())
        .expect("the reference plugin installs");
    assert_eq!(id, "opencode-sidechat");
    let installed = world.data.path().join("Plugins").join(&id);
    let storage = world.data.path().join("PluginStorage").join(&id);
    std::fs::create_dir_all(&storage).unwrap();
    std::fs::write(
        storage.join("kv.json"),
        json!({ "command": mock_command(&installed) }).to_string(),
    )
    .unwrap();
    assert_eq!(
        world.manager.set_grant(&id, AccessToggle::Enabled, true),
        Ok(true)
    );
    world.manager.enable(&id).expect("the plugin starts");
    let state = std::rc::Rc::new(std::cell::RefCell::new(UiState::new(true)));
    cx.update(|cx| {
        for op in world.sink.take() {
            state.borrow_mut().apply(op, cx);
        }
    });
    assert_eq!(
        state.borrow().registrations("plugin:opencode-sidechat"),
        1 + 2 + 1
    );
    let shown = cx.update(|_| {
        ardia_ui::chrome_slots::shown_dock_panels(&ardia_state::docks::Docks::default())
    });
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, ardia_state::docks::DockEdge::Right);
    let Ok(panel) = shown[0].1.view.clone().downcast::<ShellView>() else {
        panic!("the dock holds the plugin's shell view");
    };

    settle_until(cx, &panel, "the active tab", |texts| {
        texts.iter().any(|text| text.contains("Docs Home"))
    });

    let snapshot = cx.update(|cx| panel.read(cx).snapshot().cloned()).unwrap();
    let submit = snapshot
        .nodes
        .iter()
        .find_map(|node| match &node.kind {
            NodeKind::Widget(widget) if named(&widget.name, "TextInput") => widget
                .events
                .iter()
                .find(|(event, _)| named(event, "submit"))
                .map(|(_, handler)| *handler),
            _ => None,
        })
        .expect("the composer listens for submit");
    let (runtime, view_id) = cx.update(|cx| {
        let view = panel.read(cx);
        (view.runtime().clone(), view.view_id())
    });
    assert!(runtime.dispatch(
        view_id,
        snapshot.generation,
        submit,
        &json!("What is this page?")
    ));

    settle_until(cx, &panel, "the streamed answer", |texts| {
        texts
            .iter()
            .any(|text| text.contains("Hello from the **mock** runner."))
            && texts.iter().any(|text| text.contains("read: README.md"))
            && texts.iter().any(|text| text == "What is this page?")
    });

    let second = world
        .host
        .store()
        .dispatch(Action::NewTab {
            window: world.window.clone(),
            tab: NewTab {
                url: Some("https://example.org/changelog".into()),
                ..NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap();
    world.title(&second, "Changelog");
    settle_until(cx, &panel, "the newly active tab", |texts| {
        texts.iter().any(|text| text.contains("Changelog"))
    });

    cx.update(|cx| {
        let mounted = state.borrow().mounts("plugin:opencode-sidechat");
        assert_eq!(mounted.len(), 1);
        state.borrow_mut().apply(
            UiOp::Unmount {
                owner: "plugin:opencode-sidechat".into(),
                handle: mounted[0],
                reply: None,
            },
            cx,
        );
    });
    assert_eq!(
        state.borrow().registrations("plugin:opencode-sidechat"),
        2,
        "unmounting drops the panel and its view and keeps the shortcuts"
    );
    assert!(!ardia_ui::chrome_slots::has_dock_panels());

    #[cfg(unix)]
    let pid: i32 = std::fs::read_to_string(installed.join("mock").join("mock.pid"))
        .expect("the mock wrote its pid")
        .trim()
        .parse()
        .unwrap();
    assert!(world.manager.disable(&id));
    #[cfg(unix)]
    assert!(group_gone(pid), "0 orphan processes after disable");
    cx.update(|cx| {
        for op in world.sink.take() {
            state.borrow_mut().apply(op, cx);
        }
        assert_eq!(
            ardia_ui::chrome_slots::owner_registrations("plugin:opencode-sidechat", cx),
            0
        );
    });
    assert_eq!(state.borrow().registrations("plugin:opencode-sidechat"), 0);
    assert!(!ardia_ui::chrome_slots::has_dock_panels());
    drop(world.config);
}

#[test]
fn bundled_extension_permissions_are_reviewed_and_page_access_is_revocable() {
    let legacy: super::grants::Grants = serde_json::from_value(json!({
        "approved": "old-hash", "enabled": true
    }))
    .unwrap();
    assert!(legacy.has(super::grants::Grant::Scripts));
    let revoked: super::grants::Grants = serde_json::from_value(json!({
        "approved": "old-hash", "enabled": true, "scripts": false
    }))
    .unwrap();
    assert!(!revoked.has(super::grants::Grant::Scripts));
    assert!(!super::grants::Grants::default().has(super::grants::Grant::Scripts));
    #[cfg(unix)]
    {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("bundle.crx");
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(super::extension_access::permissions(&path, true).is_err());
    }
    let world = World::new();
    let dir = world.plugin(
        "page-access",
        json!({
            "manifest": 3, "id": "page-access", "name": "Page Access", "main": "main.ts",
            "capabilities": { "extensions": true, "scripts": true, "uiOverrides": true, "chrome": true, "storage": true },
            "contributes": { "extensions": [{ "name": "companion", "path": "extension" }], "docks": [{"id":"page-panel", "title":"Page Panel", "edge":"right", "view":"panel.tsx"}] }
        }),
        &[("main.ts", "import { list as extensions } from 'ardia/extensions'; import { list as scripts, registerStyle } from 'ardia/scripts'; import { set } from 'ardia/storage'; extensions(); scripts(); let allowed = true; try { registerStyle({matches:['https://example.com/*'],css:'body{}'}); } catch { allowed = false; } if (!allowed) set('denied', true);"), ("extension/manifest.json", r#"{"manifest_version":3,"name":"Companion","version":"1","permissions":["tabs"],"host_permissions":["https://example.com/*"],"content_scripts":[{"matches":["https://example.org/*"],"js":["content.js"]}]}"#), ("extension/content.js", ""), ("panel.tsx", "export default () => null;")],
    );
    let reviewed = world.shown("page-access");
    let card = world.manager.disclosures().remove(0);
    for permission in ["tabs", "https://example.com/*", "https://example.org/*"] {
        assert!(
            card.items
                .iter()
                .any(|item| item.detail.contains(permission))
        );
    }
    world.approve("page-access");
    assert!(
        world
            .sink
            .take()
            .iter()
            .any(|op| matches!(op, UiOp::Dock(..)))
    );
    let ctx = world.manager.running("page-access").unwrap();
    assert!(
        ctx.effective.enabled
            && ctx.effective.ui_overrides
            && ctx.effective.extensions
            && ctx.effective.scripts
    );
    let shared = super::pillars::Shared::new(world.data.path(), world.env.clone(), false);
    let pillars = super::pillars::Pillars::new(&ctx, &shared).unwrap();
    assert!(!pillars.manifest().contributions.extensions.is_empty());
    assert_eq!(pillars.modules().len(), 2);
    std::fs::write(
        dir.join("extension/manifest.json"),
        r#"{"manifest_version":3,"name":"Companion","version":"1","permissions":["cookies"]}"#,
    )
    .unwrap();
    assert!(
        world
            .manager
            .set_toggle("page-access", AccessToggle::Enabled, false, &reviewed),
        "turning off is always allowed even after the manifest changed"
    );
    assert!(
        !world
            .manager
            .set_toggle("page-access", AccessToggle::Enabled, true, &reviewed),
        "turning on with a stale disclosure fingerprint is refused"
    );
    world.manager.discover();
    assert_ne!(world.shown("page-access"), reviewed);
    assert!(!world.manager.disclosures()[0].is_on(AccessToggle::Enabled));
}

#[test]
fn full_access_exposes_state_engine_storage_workers_data_dir_and_live_audit() {
    let world = World::new();
    world
        .env
        .store
        .dispatch(Action::CreateProfileAs {
            id: ardia_state::ProfileId::new("p1"),
            name: "P1".into(),
            color: None,
            icon: None,
        })
        .unwrap();
    let sample_data = world.data.path().join("SessionBackup.json");
    std::fs::write(&sample_data, r#"{"saved":true}"#).unwrap();
    let grants_file = world
        .data
        .path()
        .join(super::grants::GRANTS_FOLDER)
        .join(super::grants::GRANTS_FILE);
    std::fs::create_dir_all(grants_file.parent().unwrap()).unwrap();
    std::fs::write(&grants_file, "{}").unwrap();

    world.plugin(
        "power-plugin",
        manifest("power-plugin", json!({ "fullAccess": true })),
        &[
            (
                "worker.ts",
                r#"
import { message, post } from "ardia/worker/self";
import { snapshot, changed } from "ardia/state";
import { append, readFile } from "ardia/storage";
let sawStateEvent = false;
changed.on(() => {
  if (!sawStateEvent) {
    sawStateEvent = true;
    post({ stateEvent: true });
  }
});
message.on(async (msg: any) => {
  if (msg?.run) {
    const snap: any = snapshot({ include: ["windows", "tabs"] });
    await append("journal.log", "tick-1\n", { profile: "p1" });
    const text = await readFile("journal.log", { profile: "p1" });
    post({
      hasWindows: typeof snap.windows === "object",
      journal: text,
    });
  }
});
"#,
            ),
            (
                "main.ts",
                r#"
import { snapshot, windowLayout } from "ardia/state";
import { methods } from "ardia/browser";
import { open } from "ardia/tabs";
import { paths, readText } from "ardia/fs";
import { set, get, listFiles } from "ardia/storage";
import { start, post, message } from "ardia/worker";

async function run() {
  const snap: any = snapshot({ include: ["windows", "tabs", "settings"] });
  const layout: any = windowLayout();
  const catalog = methods();
  const hasSplits = catalog.some((m: any) => m.name === "splits.list");
  const hasSettings = catalog.some((m: any) => m.name === "settings.get");
  const dirs = paths();
  let backupOk = false;
  let grantsBlocked = false;
  if (dirs.dataDir) {
    const backup = await readText(`${dirs.dataDir}/SessionBackup.json`);
    backupOk = backup.includes("saved");
    try {
      await readText(`${dirs.dataDir}/PluginsV3/grants.json`);
    } catch {
      grantsBlocked = true;
    }
  }
  await set("scoped", "ok", { profile: "p1" });
  const scoped = await get("scoped", { profile: "p1" });
  let unknownProfileBlocked = false;
  try {
    await set("bad", "nope", { profile: "ghost-profile" });
  } catch {
    unknownProfileBlocked = true;
  }
  const worker = await start("worker.ts");
  let workerRunOk = false;
  let workerEventOk = false;
  async function maybeFinish() {
    if (!workerRunOk || !workerEventOk) return;
    const files = await listFiles({ profile: "p1" });
    await set("result", {
      hasWindows: Object.keys(snap.windows || {}).length > 0,
      hasLayoutTabs: Array.isArray(layout.tabs),
      hasSplits,
      hasSettings,
      backupOk,
      grantsBlocked,
      scoped,
      unknownProfileBlocked,
      workerOk: workerRunOk && workerEventOk,
      files,
    });
  }
  message.on(async (ev: any) => {
    if (ev?.data?.stateEvent) {
      workerEventOk = true;
      await maybeFinish();
      return;
    }
    if (ev?.data?.hasWindows === true && ev?.data?.journal === "tick-1\n") {
      workerRunOk = true;
      await open("https://example.com");
      await maybeFinish();
    }
  });
  post(worker.id, { run: true });
}
void run();
"#,
            ),
        ],
    );

    let card = world.manager.disclosures().remove(0);
    assert!(
        card.items
            .iter()
            .any(|item| item.blast == ardia_ui::plugins::disclosure::Blast::Engine)
    );
    assert!(card.toggle(AccessToggle::ArdiaData).is_some_and(|t| !t.on));
    assert!(card.toggle(AccessToggle::Engine).is_some_and(|t| !t.on));

    assert_eq!(
        world
            .manager
            .set_grant("power-plugin", AccessToggle::Enabled, true),
        Ok(true)
    );
    world
        .manager
        .enable("power-plugin")
        .expect("the plugin starts");
    let ctx = world.manager.running("power-plugin").unwrap();
    assert!(ctx.effective.ardia_data && ctx.effective.engine);
    drop(ctx);

    let result = world.wait_for_storage("power-plugin", "result");
    assert_eq!(
        result,
        json!({
            "hasWindows": true,
            "hasLayoutTabs": true,
            "hasSplits": true,
            "hasSettings": true,
            "backupOk": true,
            "grantsBlocked": false,
            "scoped": "ok",
            "unknownProfileBlocked": true,
            "workerOk": true,
            "files": ["journal.log"],
        })
    );

    let mut meter = super::inspector::proc_stats::CpuMeter::default();
    let app_report = super::inspector::report::report(&world.manager, &mut meter, Instant::now());
    let plugin_report = app_report
        .plugins
        .iter()
        .find(|row| row.id == "power-plugin")
        .expect("power-plugin report");
    for domain in ["state", "browser", "fs"] {
        assert!(
            plugin_report
                .access_counts
                .iter()
                .any(|row| row.domain == domain && row.calls > 0),
            "expected live audit counts for {domain}: {:?}",
            plugin_report.access_counts
        );
    }
    assert!(!plugin_report.access_log.is_empty());
    world.manager.shutdown();
}

#[test]
fn durable_event_journal_catches_up_after_downtime_and_wipes_deleted_profile_storage() {
    let world = World::new();
    let extra_profile = ardia_state::ProfileId::new("work-temp");
    world
        .env
        .store
        .dispatch(Action::CreateProfileAs {
            id: extra_profile.clone(),
            name: "Work Temp".into(),
            color: None,
            icon: None,
        })
        .unwrap();
    world
        .env
        .store
        .dispatch(Action::NewTab {
            window: world.window.clone(),
            tab: NewTab {
                url: Some("https://missed-while-offline.example/page".into()),
                ..NewTab::default()
            },
        })
        .unwrap();

    world.plugin(
        "catchup-plugin",
        manifest("catchup-plugin", json!({ "state": true })),
        &[(
            "main.ts",
            r#"
import { eventsSince, latestCursor, apiVersion } from "ardia/state";
import { set } from "ardia/storage";

async function run() {
  const missed: any = eventsSince(0, { types: ["navigation"] });
  const urls = (missed.events || []).map((e: any) => e?.payload?.url);
  await set("secret", "to-be-wiped", { profile: "work-temp" });
  await set("caughtUp", {
    apiVersion: apiVersion(),
    latestCursor: latestCursor(),
    sawOfflineNav: urls.includes("https://missed-while-offline.example/page"),
  });
}
void run();
"#,
        )],
    );

    let card = world.manager.disclosures().remove(0);
    assert!(
        card.items
            .iter()
            .any(|item| item.detail.contains("per-profile plugin storage is wiped")),
        "disclosure must explain local history copy and profile wipe: {:?}",
        card.items
    );
    world.approve("catchup-plugin");
    world.manager.enable("catchup-plugin").unwrap();

    let caught = world.wait_for_storage("catchup-plugin", "caughtUp");
    assert_eq!(caught["apiVersion"], json!(1));
    assert_eq!(caught["sawOfflineNav"], json!(true));
    assert!(caught["latestCursor"].as_u64().unwrap_or(0) >= 1);

    let profile_dir = super::host::storage::storage_dir(world.data.path(), "catchup-plugin")
        .join("profiles")
        .join("work-temp");
    assert!(profile_dir.is_dir(), "per-profile storage should exist");

    world
        .env
        .store
        .dispatch(Action::DeleteProfile {
            profile: extra_profile,
        })
        .unwrap();
    world.manager.flush_journal();
    assert!(
        !profile_dir.exists(),
        "host must automatically wipe per-profile plugin storage when a profile is deleted"
    );
    world.manager.shutdown();
}

fn layout_shape(layout: &Value) -> Value {
    let index = |list: &str, id: &Value| {
        layout[list]
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .position(|item| !id.is_null() && item["id"] == *id)
            })
            .map_or(Value::Null, |i| json!(i))
    };
    let items = |list: &str| layout[list].as_array().cloned().unwrap_or_default();
    json!({
        "tabs": items("tabs").iter().map(|t| json!({
            "url": t["url"],
            "title": t["title"],
            "favicon": t["favicon"],
            "pinKind": t["pinKind"],
            "homeUrl": t["homeUrl"],
            "active": t["active"],
            "muted": t["muted"],
            "group": index("groups", &t["groupId"]),
            "folder": index("folders", &t["folderId"]),
        })).collect::<Vec<_>>(),
        "groups": items("groups").iter().map(|g| json!({
            "title": g["title"],
            "color": g["color"],
            "icon": g["icon"],
            "collapsed": g["collapsed"],
            "pinned": g["pinned"],
            "parent": index("groups", &g["parentId"]),
        })).collect::<Vec<_>>(),
        "folders": items("folders").iter().map(|f| f["name"].clone()).collect::<Vec<_>>(),
        "splits": items("splits").iter().map(|s| json!({
            "orientation": s["orientation"],
            "slots": s["slots"].as_array().cloned().unwrap_or_default().iter().map(|slot| json!({
                "size": slot["size"],
                "tab": index("tabs", &slot["tabId"]),
                "stack": slot["stack"].as_array().map(|stack| stack.iter().map(|t| index("tabs", t)).collect::<Vec<_>>()),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

#[test]
fn a_plugin_saves_a_window_layout_and_puts_it_back_whole_or_not_at_all() {
    let world = World::new();
    let store = Arc::clone(world.host.store());
    let tab = |url: &str| {
        store
            .dispatch(Action::NewTab {
                window: world.window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    background: true,
                    ..NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a tab id")
    };
    let tile = tab("https://mail.example/");
    store
        .dispatch(Action::SetPin {
            tab: tile.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        })
        .unwrap();
    let foldered = tab("https://calendar.example/");
    store
        .dispatch(Action::SetPin {
            tab: foldered.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        })
        .unwrap();
    store
        .dispatch(Action::AddToTileFolder {
            tabs: vec![foldered.clone()],
            onto: tile.clone(),
            before: None,
        })
        .unwrap();
    let grouped = [tab("https://a.example/"), tab("https://b.example/")];
    store
        .dispatch(Action::CreateGroup {
            tabs: grouped.to_vec(),
            name: "Work".into(),
        })
        .unwrap();
    let split = [tab("https://c.example/"), tab("https://d.example/")];
    store
        .dispatch(Action::SplitTabs {
            tabs: split.to_vec(),
            orientation: ardia_state::model::Orientation::Vertical,
        })
        .unwrap();
    world.plugin(
        "layouts",
        manifest("layouts", json!({ "tabs": true })),
        &[(
            "main.ts",
            r#"
import { layout, restoreLayout } from "ardia/tabs";
import { set } from "ardia/storage";
async function run() {
  const saved: any = layout();
  let refused = "";
  try {
    await restoreLayout({ tabs: [{ url: "https://ok.example/" }, { url: "javascript:alert(1)" }] });
  } catch (error: any) {
    refused = String(error?.message ?? error);
  }
  const untouched: any = layout();
  const restored: any = await restoreLayout({ ...saved, closeOthers: true });
  const after: any = layout();
  await set("result", { saved, refused, untouched, restored, after });
}
void run();
"#,
        )],
    );
    world.approve("layouts");
    let result = world.wait_for_storage("layouts", "result");
    let saved = &result["saved"];
    assert!(
        result["refused"]
            .as_str()
            .is_some_and(|why| why.contains("tabs[1].url")),
        "{}",
        result["refused"]
    );
    assert_eq!(
        layout_shape(&result["untouched"]),
        layout_shape(saved),
        "a refused restore changes nothing"
    );
    assert_eq!(saved["groups"][0]["title"], "Work");
    assert_eq!(saved["splits"][0]["orientation"], "vertical");
    let made: Vec<TabId> = result["restored"]["tabIds"]
        .as_array()
        .expect("tab ids")
        .iter()
        .map(|id| TabId::new(id.as_str().expect("an id")))
        .collect();
    assert_eq!(made.len(), saved["tabs"].as_array().unwrap().len());
    assert_eq!(layout_shape(&result["after"]), layout_shape(saved));
    assert!(made.contains(&tile), "the pin is reused, not copied");
    assert!(made.contains(&foldered), "the folder's pin is reused too");
    assert_eq!(saved["folders"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        result["after"]["folders"][0]["id"], saved["folders"][0]["id"],
        "a reused pin keeps its tile folder"
    );
    let state = store.snapshot();
    assert_eq!(
        state.windows[&world.window].tab_ids, made,
        "the window holds exactly the restored layout"
    );
    let front = state
        .active_tab(world.window.as_str())
        .map(|t| t.id.clone());
    for id in made
        .iter()
        .filter(|id| **id != tile && **id != foldered && Some(*id) != front.as_ref())
    {
        assert!(
            !state.tabs[id].page.has_page(),
            "{} came back asleep",
            state.tabs[id].url
        );
    }
}

#[test]
fn restore_layout_lands_in_a_main_window_when_a_little_ardia_window_has_focus() {
    let world = World::new();
    let store = Arc::clone(world.host.store());
    let little = store
        .dispatch(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::LittleArdia,
            profile: None,
            url: Some("https://little.example/".into()),
            frame: None,
        })
        .expect("a Little Ardia window")
        .window
        .expect("its id");
    store
        .dispatch(Action::FocusWindow {
            window: little.clone(),
        })
        .unwrap();
    world.plugin(
        "layouts",
        manifest("layouts", json!({ "tabs": true })),
        &[(
            "main.ts",
            r#"
import { layout, restoreLayout } from "ardia/tabs";
import { set } from "ardia/storage";
async function run() {
  const read: any = layout();
  let refused = "";
  try {
    layout({ windowId: "LITTLE" });
  } catch (error: any) {
    refused = String(error?.message ?? error);
  }
  const empty: any = await restoreLayout({ tabs: [], closeOthers: true });
  const restored: any = await restoreLayout({ tabs: [{ url: "https://placed.example/" }] });
  await set("result", { read: read?.windowId ?? null, refused, empty, restored });
}
void run();
"#
            .replace("LITTLE", little.as_str())
            .as_str(),
        )],
    );
    world.approve("layouts");
    let result = world.wait_for_storage("layouts", "result");
    assert_eq!(result["read"], json!(world.window.to_string()));
    assert!(
        result["refused"]
            .as_str()
            .is_some_and(|why| why.contains("isn't a main or private window")),
        "{}",
        result["refused"]
    );
    assert_eq!(result["empty"], json!({ "tabIds": [], "groupIds": [] }));
    let placed: Vec<TabId> = result["restored"]["tabIds"]
        .as_array()
        .expect("tab ids")
        .iter()
        .map(|id| TabId::new(id.as_str().expect("an id")))
        .collect();
    assert_eq!(placed.len(), 1);
    let state = store.snapshot();
    assert_eq!(state.tabs[&placed[0]].window_id, world.window);
    assert!(!state.windows[&little].tab_ids.contains(&placed[0]));
}

#[test]
fn a_plugin_discovers_slots_and_registers_one_group_without_changing_other_headers() {
    let world = World::new();
    world.plugin(
        "chrome-demo",
        manifest("chrome-demo", json!({"chrome":true})),
        &[
            (
                "main.ts",
                r#"
import { slots, registerSlot } from "ardia/chrome";
import { set } from "ardia/storage";
const catalog = slots();
registerSlot({slot:"sidebar.groupRow",key:"reading",view:"header.tsx"});
set("catalog",catalog);
"#,
            ),
            (
                "header.tsx",
                "export default function Header(){return <div>Reading</div>}",
            ),
        ],
    );
    world.approve("chrome-demo");
    let catalog = world.wait_for_storage("chrome-demo", "catalog");
    let entries = catalog.as_array().unwrap();
    assert_eq!(entries.len(), ardia_ui::chrome_slots::SlotId::ALL.len());
    assert!(entries.contains(&json!({"slot":"sidebar.groupRow","keyed":true,"layout":"row"})));
    assert!(entries.contains(&json!({"slot":"window.root","keyed":false,"layout":"layers"})));
    assert!(world.sink.take().iter().any(|op|matches!(op,UiOp::Slot(mount,_) if mount.key.as_deref()==Some("reading") && mount.slot==ardia_ui::chrome_slots::SlotId::SidebarGroupRow)));
}

#[test]
fn action_discovery_and_replacement_use_the_owning_declared_command() {
    let world = World::new();
    let mut plugin = manifest("reader", json!({"chrome":true,"uiOverrides":true}));
    plugin["contributes"] = json!({"commands":[{"id":"reader.refresh","title":"Refresh"}]});
    world.plugin(
        "reader",
        plugin,
        &[(
            "main.ts",
            r#"
import { actions, bindAction } from "ardia/chrome";
import { set } from "ardia/storage";
bindAction("drop.group","reader.refresh","replace");
bindAction("drop.group","reader.missing","replace").catch(()=>set("discovered",actions()));
"#,
        )],
    );
    world.approve("reader");
    let events = world.wait_for_storage("reader", "discovered");
    let events = events.as_array().unwrap();
    assert!(events.contains(&json!("drop.group")));
    assert!(!events.contains(&json!(ardia_state::commands::Command::Quit.id())));
    let bindings = world
        .sink
        .take()
        .into_iter()
        .filter_map(|op| match op {
            UiOp::ActionHook {
                owner,
                event,
                binding,
                ..
            } => Some((owner, event, binding)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        bindings,
        vec![(
            "plugin:reader".into(),
            "drop.group".into(),
            Some(("reader.refresh".into(), true))
        )]
    );
}

#[test]
fn document_files_and_dialogs_validate_inputs_and_respect_private_windows() {
    let world = World::new();
    let file = world.data.path().join("my report.PDF");
    std::fs::write(&file, b"%PDF-1.7\xff").unwrap();
    let url = url::Url::from_file_path(&file).unwrap();
    let private = world
        .host
        .open_window(WindowKind::Incognito, Some(url.as_str()))
        .unwrap();
    let private_id = world
        .host
        .store()
        .snapshot()
        .active_tab(private.as_str())
        .unwrap()
        .id
        .to_string();
    let tab = super::test_support::open_tab(world.host.store(), world.window.clone(), url.as_str());
    let code = r#"
import { pickFile, saveFile, printFile, paths } from "ardia/fs";
import { contentType, saveDocument } from "ardia/tabs";
import { set } from "ardia/storage";
(async () => {
    const id = TAB_ID;
    const source = await saveDocument(id, "");
    const same = await saveDocument(id, source.path);
    const copy = await saveDocument(id, "copy.pdf");
    const type = await contentType(id);
    const picked = await pickFile({ extensions: ["pdf"], multiple: true });
    const saved = await saveFile({ defaultName: "report.pdf" });
    const printed = await printFile(copy.path);
    let refused = 0;
    for (const call of [
        () => pickFile({ multiple: "yes" }),
        () => pickFile({ extensions: ["../pdf"] }),
        () => saveFile({ defaultName: "../escape.pdf" }),
        () => saveFile({ title: "x".repeat(257) }),
        () => printFile(paths().storageDir),
        () => printFile("missing"),
        () => contentType("missing-tab"),
        () => saveDocument("missing-tab", "missing.pdf"),
    ]) {
        try { await call(); } catch { refused++; }
    }
    const granted = await contentType(PRIVATE_ID);
    const original = await saveDocument(PRIVATE_ID, "");
    await set("result", { source, same, copy, type, picked, saved, printed, refused, granted, original });
})().catch(e => set("result", { error: String(e) }));
"#
    .replace("TAB_ID", &json!(tab.as_str()).to_string())
    .replace("PRIVATE_ID", &json!(private_id).to_string());
    world.plugin(
        "reader",
        manifest("reader", json!({})),
        &[("main.ts", &code)],
    );
    world.approve("reader");
    let result = world.wait_for_storage("reader", "result");
    assert_eq!(
        result["source"],
        json!({"source":"file","path":file,"bytes":9,"mimeType":"application/pdf"}),
        "{result}"
    );
    assert_eq!(result["same"], result["source"]);
    assert_eq!(result["granted"], result["type"]);
    assert_eq!(result["original"], result["source"]);
    assert_eq!(
        result["type"],
        json!({"url":url.as_str(),"mimeType":"application/pdf"})
    );
    assert_eq!(
        std::fs::read(result["copy"]["path"].as_str().unwrap()).unwrap(),
        b"%PDF-1.7\xff"
    );
    assert_eq!(result["picked"], json!([]));
    assert_eq!(result["saved"], Value::Null);
    assert_eq!(result["printed"], json!({"ok":false}));
    assert_eq!(result["refused"], 8);
}

#[test]
fn document_downloads_preserve_binary_data_probe_head_and_replace_atomically() {
    use base64::Engine as _;
    use std::io::{BufRead as _, Write as _};
    const PDF: &[u8] = b"%PDF-1.7\r\n%\xff\x80\x00\xfe";
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/download", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for expected in ["HEAD", "GET", "GET", "GET", "GET"] {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(WAIT)).unwrap();
            let mut lines = std::io::BufReader::new(&stream).lines();
            let request = lines.next().unwrap().unwrap();
            assert!(request.starts_with(expected), "{request}");
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/pdf; charset=binary\r\nConnection: close\r\n\r\n").unwrap();
            if expected != "HEAD" {
                stream.write_all(PDF).unwrap();
            }
        }
    });
    let world = World::new();
    let tab = super::test_support::open_tab(world.host.store(), world.window.clone(), &url);
    let code = r#"
import { contentType, saveDocument } from "ardia/tabs";
import { fetch, fetchToFile } from "ardia/net";
import { readText, writeText } from "ardia/fs";
import { set } from "ardia/storage";
(async () => {
    const id = TAB_ID;
    const type = await contentType(id);
    const saved = await saveDocument(id, "tab.pdf");
    const file = await fetchToFile(type.url, "direct.pdf", { headers: { Accept: "application/pdf" } });
    const memory = await fetch(type.url, { encoding: "base64" });
    await writeText("existing", "original");
    let refused = 0;
    for (const call of [
        () => fetchToFile(type.url, "existing", { maxBytes: 4 }),
        () => fetchToFile("file:///tmp/no", "existing"),
        () => fetchToFile(type.url, "existing", { headers: { x: "bad\nvalue" } }),
        () => fetchToFile(type.url, "existing", { maxBytes: -1 }),
    ]) {
        try { await call(); } catch { refused++; }
    }
    await set("result", { type, saved, file, body: memory.body, refused, existing: await readText("existing") });
})().catch(e => set("result", { error: String(e) }));
"#.replace("TAB_ID", &json!(tab.as_str()).to_string());
    world.plugin(
        "binary",
        manifest("binary", json!({})),
        &[("main.ts", &code)],
    );
    world.approve("binary");
    let result = world.wait_for_storage("binary", "result");
    assert_eq!(
        result["type"],
        json!({"url":url,"mimeType":"application/pdf"}),
        "{result}"
    );
    server.join().unwrap();
    assert_eq!(result["saved"]["source"], "network");
    assert_eq!(result["saved"]["mimeType"], "application/pdf");
    assert_eq!(result["file"]["status"], 200);
    assert_eq!(
        result["file"]["contentType"],
        "application/pdf; charset=binary"
    );
    assert_eq!(result["file"]["finalUrl"], url);
    for key in ["file", "saved"] {
        let path = Path::new(result[key]["path"].as_str().unwrap());
        assert_eq!(std::fs::read(path).unwrap(), PDF);
        assert_eq!(result[key]["bytes"], PDF.len());
        assert!(
            !std::fs::read_dir(path.parent().unwrap())
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        );
    }
    assert_eq!(
        result["body"],
        base64::engine::general_purpose::STANDARD.encode(PDF)
    );
    assert_eq!(result["refused"], 4);
    assert_eq!(result["existing"], "original");
}
