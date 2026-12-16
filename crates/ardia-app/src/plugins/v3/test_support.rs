use std::path::Path;
use std::sync::Arc;

use ardia_state::{Action, BrowserStore, TabId};
use parking_lot::Mutex;
use serde_json::Value;

use super::env::{DevtoolsOp, Done, Guard, V3Env, Watcher};
use super::manager::ManagerConfig;
use super::ui::{UiOp, UiSink};

impl ManagerConfig {
    pub fn isolated(
        data: impl AsRef<Path>,
        config: impl AsRef<Path>,
        persist_grants: bool,
    ) -> Self {
        ManagerConfig {
            data_dir: data.as_ref().to_path_buf(),
            config_dir: config.as_ref().to_path_buf(),
            isolated: true,
            persist_grants,
        }
    }
}

pub struct StoreEnv {
    pub store: Arc<BrowserStore>,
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
pub struct Recorded {
    ops: Mutex<Vec<UiOp>>,
}

impl UiSink for Recorded {
    fn send(&self, op: UiOp) {
        self.ops.lock().push(op);
    }
}

impl Recorded {
    pub fn take(&self) -> Vec<UiOp> {
        std::mem::take(&mut *self.ops.lock())
    }
}

pub struct Quiet;

impl UiSink for Quiet {
    fn send(&self, _op: UiOp) {}
}

pub struct NoBrowser;

impl V3Env for NoBrowser {
    fn state(&self) -> Option<Arc<ardia_state::BrowserState>> {
        None
    }

    fn watch(&self, _changed: Watcher) -> Option<Guard> {
        None
    }

    fn dispatch(&self, _action: Action) -> Result<Option<TabId>, String> {
        Err("no browser in tests".into())
    }

    fn control(&self, method: &str, _params: Value, done: Done) {
        done(Err(format!("{method} isn't served in tests")));
    }

    fn devtools(&self, _op: DevtoolsOp, done: Done) {
        done(Err("no DevTools in tests".into()));
    }

    fn changed(&self) {}

    fn toast(&self, _title: &str, _message: &str) {}
}

pub fn profile_store(launch: &str, profile: &ardia_state::ProfileId) -> BrowserStore {
    let store = BrowserStore::in_memory(
        ardia_state::BrowserState::default(),
        ardia_state::IdGen::with_launch(launch),
    );
    store
        .dispatch(Action::CreateProfileAs {
            id: profile.clone(),
            name: "Default".into(),
            color: None,
            icon: None,
        })
        .unwrap();
    store
}

pub fn open_window(
    store: &BrowserStore,
    kind: ardia_state::windows::WindowKind,
    profile: Option<ardia_state::ProfileId>,
) -> ardia_state::WindowId {
    store
        .dispatch(Action::OpenWindow {
            kind,
            profile,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap()
}

pub fn open_tab(store: &BrowserStore, window: ardia_state::WindowId, url: &str) -> TabId {
    store
        .dispatch(Action::NewTab {
            window,
            tab: ardia_state::actions::NewTab {
                url: Some(url.into()),
                ..ardia_state::actions::NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap()
}
