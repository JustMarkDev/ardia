use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserStore, TabId};
use ardia_ui::UiHost;
use ardia_ui::chrome_slots::{self, Composition, SlotId};
use ardia_ui::keybindings::plugins::{chord_starts_with_modifier, parse_sequence, reserved};
use ardia_ui::plugins::disclosure::AccessToggle;
use gpui::TestAppContext;
use parking_lot::Mutex;
use serde_json::Value;

use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::manager::{Manager, ManagerConfig};
use super::manifest;
use super::ui::{UiOp, UiSink, UiState};

const ZEN: &str = "zen-tiling-shell";
const OWNER: &str = "plugin:zen-tiling-shell";
const MANIFEST: &str = include_str!("../../../../../extras/plugins/zen-tiling-shell/plugin.json");
const COMMANDS: [&str; 4] = [
    "zen.split",
    "zen.close",
    "zen.focusNext",
    "zen.focusPrevious",
];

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
    _data: tempfile::TempDir,
    _config: tempfile::TempDir,
}

impl World {
    fn new() -> World {
        let host = ardia_ui::MockUiHost::fresh();
        host.open_window(WindowKind::Main, Some("https://example.com/zen"))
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
            _data: data,
            _config: config,
        }
    }
}

fn zen_source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../extras/plugins/zen-tiling-shell")
}

#[test]
fn the_zen_tiling_shell_manifest_replaces_the_window_root_with_live_tab_panes() {
    let parsed = manifest::parse(MANIFEST).expect("the Zen Tiling Shell manifest is valid");
    assert!(manifest::declares_v3(MANIFEST));
    assert_eq!(parsed.id, ZEN);
    assert_eq!(parsed.main.as_deref(), Some("src/main.ts"));
    let caps = &parsed.capabilities;
    assert!(
        caps.has(manifest::Capability::WindowRoot),
        "it asks to replace the whole window"
    );
    assert!(
        caps.has(manifest::Capability::TabViewport),
        "it asks to show live tabs in its panes"
    );
    assert!(
        caps.has(manifest::Capability::UiOverrides)
            && caps.has(manifest::Capability::Chrome)
            && caps.has(manifest::Capability::Tabs)
            && caps.has(manifest::Capability::Shortcuts)
    );
    assert!(
        caps.process.is_none()
            && !caps.has(manifest::Capability::Cdp)
            && !caps.has(manifest::Capability::PrivateWindows)
    );
    assert!(parsed.docks.is_empty());
    assert_eq!(parsed.slots.len(), 1);
    let root = &parsed.slots[0];
    assert_eq!(
        (root.slot, root.mode, root.view.as_str()),
        (SlotId::WindowRoot, Composition::Replace, "src/shell.tsx")
    );
    assert!(parsed.needs_ui_overrides());
    let commands: Vec<&str> = parsed.commands.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(commands, COMMANDS);
    assert_eq!(parsed.shortcuts.len(), COMMANDS.len());
    for shortcut in &parsed.shortcuts {
        assert!(COMMANDS.contains(&shortcut.command.as_str()));
        let strokes = parse_sequence(&shortcut.keys).expect("the chord parses");
        assert_eq!(strokes.len(), 1, "{} is one chord", shortcut.keys);
        assert!(chord_starts_with_modifier(&strokes), "{}", shortcut.keys);
        assert_eq!(
            reserved(&strokes[0]),
            None,
            "{} never shadows recovery",
            shortcut.keys
        );
    }
}

#[gpui::test]
fn zen_tiling_shell_mounts_the_window_root_and_leaves_nothing_behind_when_disabled(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    let world = World::new();
    let id = world
        .manager
        .install_from(&zen_source())
        .expect("the reference plugin installs");
    assert_eq!(id, ZEN);
    assert_eq!(
        world.manager.set_grant(&id, AccessToggle::Enabled, true),
        Ok(true)
    );
    world.manager.enable(&id).expect("the plugin starts");
    let ctx = world.manager.running(&id).expect("the plugin runs");
    assert!(ctx.effective.window_root && ctx.effective.tab_viewport && ctx.effective.ui_overrides);

    let ops = world.sink.take();
    assert!(
        ops.iter().any(|op| matches!(
            op,
            UiOp::Slot(mount, _)
                if mount.slot == SlotId::WindowRoot
                    && mount.mode == Composition::Replace
                    && mount.view.spec.specifier == "src/shell.tsx"
                    && mount.view.owner == OWNER
                    && mount.policy.window_root
        )),
        "the shell mounts as the window.root replacement"
    );
    let mut bound: Vec<String> = ops
        .iter()
        .filter_map(|op| match op {
            UiOp::Bind(bind, _) if bind.owner == OWNER => Some(bind.command.clone()),
            _ => None,
        })
        .collect();
    bound.sort();
    let mut wanted: Vec<String> = COMMANDS.iter().map(|c| (*c).to_owned()).collect();
    wanted.sort();
    assert_eq!(bound, wanted);

    let state = Rc::new(RefCell::new(UiState::new(true)));
    cx.update(|cx| {
        for op in ops {
            state.borrow_mut().apply(op, cx);
        }
    });
    assert_eq!(
        state.borrow().registrations(OWNER),
        2 + COMMANDS.len(),
        "one mounted view and every shortcut are registered"
    );
    cx.update(|cx| {
        let shown = chrome_slots::contributions(SlotId::WindowRoot, cx);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].owner.as_ref(), OWNER);
        assert_eq!(shown[0].mode, Composition::Replace);
        assert!(chrome_slots::replaced(SlotId::WindowRoot));
        assert!(chrome_slots::enter_safe_mode(cx));
        assert!(chrome_slots::latched() && chrome_slots::is_latched(cx));
        assert!(
            !chrome_slots::replaced(SlotId::WindowRoot),
            "Safe Mode restores stock chrome at once"
        );
        assert!(chrome_slots::exit_safe_mode(cx));
        assert!(!chrome_slots::latched());
        assert!(chrome_slots::replaced(SlotId::WindowRoot));
    });

    assert!(world.manager.disable(&id));
    assert!(!ctx.alive());
    let released = world.sink.take();
    assert!(
        released
            .iter()
            .any(|op| matches!(op, UiOp::Release { owner, .. } if owner == OWNER))
    );
    cx.update(|cx| {
        for op in released {
            state.borrow_mut().apply(op, cx);
        }
        assert_eq!(chrome_slots::owner_registrations(OWNER, cx), 0);
        assert!(chrome_slots::contributions(SlotId::WindowRoot, cx).is_empty());
        assert!(!chrome_slots::replaced(SlotId::WindowRoot));
    });
    assert_eq!(state.borrow().registrations(OWNER), 0);
    world.manager.shutdown();
}

#[test]
fn a_window_root_view_learns_which_window_it_is_mounted_in() {
    let spec = ardia_shell::MountSpec::new("src/shell.tsx").props(serde_json::json!({ "a": 1 }));
    let first = super::ui::spec_for_window(&spec, "w1");
    let second = super::ui::spec_for_window(&spec, "w2");
    assert_eq!(first.props, serde_json::json!({ "a": 1, "windowId": "w1" }));
    assert_eq!(second.props["windowId"], "w2");
    assert_eq!(first.specifier, "src/shell.tsx");
    let bare = super::ui::spec_for_window(
        &ardia_shell::MountSpec::new("v.tsx").props(serde_json::Value::Null),
        "w3",
    );
    assert_eq!(bare.props, serde_json::json!({ "windowId": "w3" }));
}
