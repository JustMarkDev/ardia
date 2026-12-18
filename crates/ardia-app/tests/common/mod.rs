#![allow(dead_code)]

#[cfg(target_os = "macos")]
pub(crate) mod native;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_app::{AppCoordinator, CoordinatorConfig};
use ardia_engine::mock::MockCall;
use ardia_engine::{BrowserEngine, EngineTabId, MockBrowserEngine, TabCommand};
use ardia_state::actions::{Action, NewTab};
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{BrowserState, BrowserStore, Outcome, ProfileId, TabId, WindowId};

pub(crate) fn fresh_state() -> BrowserState {
    BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        1_795_000_000_000,
    )
}

pub(crate) fn fresh_store(launch: &str) -> BrowserStore {
    BrowserStore::in_memory(fresh_state(), IdGen::with_launch(launch))
}

pub(crate) struct Harness {
    pub(crate) engine: Arc<MockBrowserEngine>,
    pub(crate) app: Arc<AppCoordinator>,
}

impl Harness {
    pub(crate) fn new(launch: &str) -> Self {
        Self::started(
            fresh_store(launch),
            MockBrowserEngine::started(),
            CoordinatorConfig::default(),
        )
    }

    pub(crate) fn scratch(launch: &str, data_dir: &Path) -> Self {
        Self::started(
            fresh_store(launch),
            MockBrowserEngine::started(),
            CoordinatorConfig {
                scratch: true,
                data_dir: Some(data_dir.to_path_buf()),
                ..CoordinatorConfig::default()
            },
        )
    }

    pub(crate) fn started(
        store: BrowserStore,
        engine: MockBrowserEngine,
        config: CoordinatorConfig,
    ) -> Self {
        Self::prepared(store, engine, config, |_| {})
    }

    pub(crate) fn prepared(
        store: BrowserStore,
        engine: MockBrowserEngine,
        config: CoordinatorConfig,
        prepare: impl FnOnce(&Self),
    ) -> Self {
        let engine = Arc::new(engine);
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(Arc::new(store), shared, config);
        let harness = Harness { engine, app };
        prepare(&harness);
        harness.app.set_waker(|| {});
        harness.app.start();
        harness.pump();
        harness
    }

    pub(crate) fn pump(&self) {
        for _ in 0..12 {
            self.app.poll_parked();
            if self.app.pump().rounds == 0 && self.app.poll_parked() == 0 {
                break;
            }
        }
    }

    pub(crate) fn state(&self) -> Arc<BrowserState> {
        self.app.store().snapshot()
    }

    pub(crate) fn windows(&self, kind: WindowKind) -> Vec<WindowId> {
        let state = self.state();
        state
            .window_order
            .iter()
            .filter(|id| state.window(id.as_str()).is_some_and(|w| w.kind == kind))
            .cloned()
            .collect()
    }

    pub(crate) fn window_of(&self, kind: WindowKind) -> WindowId {
        self.windows(kind).into_iter().next().expect("a window")
    }

    pub(crate) fn window(&self) -> WindowId {
        self.window_of(WindowKind::Main)
    }

    pub(crate) fn profile(&self) -> ProfileId {
        self.shown_profile(&self.window())
    }

    pub(crate) fn shown_profile(&self, window: &WindowId) -> ProfileId {
        self.state()
            .window(window.as_str())
            .expect("the window")
            .profile_id
            .clone()
    }

    pub(crate) fn tab_profile(&self, tab: &TabId) -> ProfileId {
        self.state()
            .tab(tab.as_str())
            .expect("the tab")
            .profile_id
            .clone()
    }

    pub(crate) fn popover(&self, window: &WindowId) -> Option<Popover> {
        self.state()
            .window(window.as_str())
            .and_then(|w| w.chrome.popover.clone())
    }

    pub(crate) fn open(&self, window: &WindowId, url: &str) -> TabId {
        let tab = self.new_tab(window, url);
        self.pump();
        tab
    }

    pub(crate) fn open_active(&self, url: &str) -> TabId {
        let tab = self.new_tab(&self.window(), url);
        self.app
            .dispatch_action(Action::ActivateTab { tab: tab.clone() })
            .unwrap();
        self.pump();
        tab
    }

    fn new_tab(&self, window: &WindowId, url: &str) -> TabId {
        self.app
            .dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .unwrap()
            .tab
            .unwrap()
    }

    pub(crate) fn act(&self, action: Action) -> Outcome {
        let outcome = self.app.dispatch_action(action).expect("action");
        self.pump();
        outcome
    }

    pub(crate) fn settings(&self, patch: SettingsPatch) {
        self.act(Action::UpdateSettings {
            patch,
            from_sync: false,
        });
    }

    pub(crate) fn active(&self, window: &WindowId) -> TabId {
        self.state()
            .active_tab(window.as_str())
            .map(|t| t.id.clone())
            .expect("an active tab")
    }

    pub(crate) fn live(&self, tab: &TabId) -> EngineTabId {
        self.app.engine_tab(tab).expect("an engine tab")
    }

    pub(crate) fn url(&self, tab: &TabId) -> String {
        self.state().tab(tab.as_str()).expect("the tab").url.clone()
    }

    pub(crate) fn loads(&self) -> Vec<String> {
        self.engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Tab(_, TabCommand::LoadUrl { url, .. }) => Some(url),
                _ => None,
            })
            .collect()
    }
}

pub(crate) fn pump(app: &AppCoordinator) {
    for _ in 0..12 {
        if app.pump().rounds == 0 {
            break;
        }
    }
}

pub(crate) fn wait_until(
    timeout: Duration,
    mut step: impl FnMut(Duration),
    mut done: impl FnMut() -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while !done() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        step(remaining.min(Duration::from_millis(10)));
    }
    true
}

pub(crate) fn poll_until(done: impl FnMut() -> bool) -> bool {
    wait_until(Duration::from_secs(5), std::thread::sleep, done)
}

pub(crate) fn pump_until(app: &AppCoordinator, done: impl Fn(&AppCoordinator) -> bool) {
    let ready = wait_until(
        Duration::from_secs(10),
        |slice| {
            app.pump();
            std::thread::sleep(slice.min(Duration::from_millis(5)));
        },
        || done(app),
    );
    assert!(ready, "timed out waiting");
}
