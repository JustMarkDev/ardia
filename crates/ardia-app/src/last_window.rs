use ardia_state::{Action, BrowserState};
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;
use crate::telemetry_events::{ago, bucket};

pub const LAST_WINDOW_RESTORED_EVENT: &str = "last_window_restored";
pub const LAST_WINDOW_QUITS: &str = "last_window_quits";
pub const QUITS_WITH_LAST_WINDOW: bool =
    ardia_platform::HostCapabilities::current().quits_with_last_window();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastWindowSource {
    Dock,
    Launch,
}

impl LastWindowSource {
    pub fn as_str(self) -> &'static str {
        match self {
            LastWindowSource::Dock => "dock",
            LastWindowSource::Launch => "launch",
        }
    }
}

pub fn restore_properties(
    state: &BrowserState,
    now: i64,
    source: LastWindowSource,
) -> Option<Map<String, Value>> {
    if state.main_window_for(None).is_some() {
        return None;
    }
    let entry = state.closed.windows.last().filter(|c| c.last_window)?;
    let tabs = i64::try_from(entry.tabs.len()).unwrap_or(i64::MAX);
    Some(Map::from_iter([
        ("source".to_owned(), json!(source.as_str())),
        (
            "tabs".to_owned(),
            json!(bucket(
                tabs,
                &[(0, "0"), (1, "1"), (5, "2-5"), (20, "6-20"), (50, "21-50")],
                "50+"
            )),
        ),
        ("pinned_shown".to_owned(), json!(entry.active_pin.is_some())),
        ("closed_for".to_owned(), json!(ago(now - entry.closed_at))),
    ]))
}

pub fn opens_a_fresh_window(state: &BrowserState) -> bool {
    state.main_window_for(None).is_none()
        && !state.closed.windows.last().is_some_and(|c| c.last_window)
}

pub fn closed_window_waits(state: &BrowserState) -> bool {
    state.main_window_for(None).is_none()
        && state.closed.windows.last().is_some_and(|c| c.last_window)
}

pub fn quits_without_windows(state: &BrowserState, background: bool, downloading: u32) -> bool {
    !background && downloading == 0 && state.windows.is_empty()
}

impl AppCoordinator {
    pub(crate) fn open_last_window_or_new(&self, source: LastWindowSource) {
        if opens_a_fresh_window(&self.store().snapshot()) {
            self.open_home_window_now(None);
            return;
        }
        let restoring = restore_properties(
            &self.store().snapshot(),
            ardia_state::store::now_ms(),
            source,
        );
        let consent = crate::counted::token();
        self.dispatch_quietly(Action::OpenLastWindowOrNew);
        if let Some(props) = restoring {
            ardia_telemetry::capture_for(LAST_WINDOW_RESTORED_EVENT, props, consent.as_ref());
        }
    }

    pub(crate) fn quit_if_no_window_is_left(&self) {
        if self.is_shutting_down()
            || !quits_without_windows(
                &self.shown_state(),
                self.config().background,
                self.downloads_in_progress(),
            )
            || self.hold_quit_for_undecided_links()
        {
            return;
        }
        log::info!("the last window closed, so Ardia quits");
        ardia_telemetry::counts::count(LAST_WINDOW_QUITS);
        self.request_quit();
    }

    pub(crate) fn note_downloads_without_windows(&self) {
        if self.shown_state().windows.is_empty() && self.downloads_in_progress() == 0 {
            self.effect(crate::coordinator::ShellEffect::WindowsRanOut);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::BrowserStore;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};

    #[test]
    fn reopening_the_closed_last_window_reports_it_and_a_fresh_window_does_not() {
        let now = 1_795_000_000_000;
        let store = Arc::new(BrowserStore::in_memory(
            BrowserState::from_session(SessionData::fresh(LoadOptions::default()), now),
            IdGen::with_launch("w129"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        assert_eq!(
            restore_properties(&app.store().snapshot(), now, LastWindowSource::Launch),
            None
        );
        app.open_last_window_or_new(LastWindowSource::Launch);
        let window = app.store().snapshot().window_order[0].clone();
        let tab = app
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .map(|tab| tab.id.clone())
            .expect("a tab");
        app.dispatch_quietly(Action::Navigate {
            tab,
            input: "https://kept.example/".into(),
        });
        assert_eq!(
            restore_properties(&app.store().snapshot(), now, LastWindowSource::Dock),
            None,
            "an open window is only focused"
        );
        app.dispatch_quietly(Action::CloseWindow { window });
        let state = app.store().snapshot();
        let closed_at = state.closed.windows.last().expect("closed").closed_at;
        let props = restore_properties(&state, closed_at + 2 * 60_000, LastWindowSource::Dock)
            .expect("the last window comes back");
        assert_eq!(props["source"], json!("dock"));
        assert_eq!(props["tabs"], json!("1"));
        assert_eq!(props["pinned_shown"], json!(false));
        assert_eq!(props["closed_for"], json!("<10m"));
        let mut keys: Vec<String> = props.keys().cloned().collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ardia_telemetry::schema::old_events()[LAST_WINDOW_RESTORED_EVENT].fields
        );
        app.open_last_window_or_new(LastWindowSource::Dock);
        assert_eq!(app.store().snapshot().window_order.len(), 1);
    }

    fn windowed_app(background: bool) -> Arc<AppCoordinator> {
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "w7140",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let config = crate::CoordinatorConfig {
            background,
            ..crate::CoordinatorConfig::default()
        };
        let app = AppCoordinator::new(store, engine, config);
        app.open_home_window_now(None);
        app.open_home_window_now(None);
        app
    }

    fn quits(app: &AppCoordinator) -> bool {
        app.take_effects()
            .contains(&crate::coordinator::ShellEffect::Quit)
    }

    fn close_all(app: &AppCoordinator) {
        for window in app.store().snapshot().window_order.iter().cloned() {
            app.dispatch_quietly(Action::CloseWindow { window });
        }
        assert!(app.store().snapshot().windows.is_empty());
    }

    fn downloading(app: &AppCoordinator, state: &str) {
        let row: ardia_state::downloads::Download = serde_json::from_value(json!({
            "id": "d7140",
            "url": "https://files.test/big.zip",
            "filename": "big.zip",
            "state": state,
        }))
        .expect("row");
        app.dispatch_quietly(Action::UpsertDownload {
            download: Box::new(row),
        });
    }

    #[test]
    fn only_the_mac_keeps_running_once_its_last_window_closes() {
        assert_eq!(
            QUITS_WITH_LAST_WINDOW,
            ardia_platform::HostCapabilities::current().quits_with_last_window()
        );
        for os in ardia_platform::OsKind::ALL {
            assert_eq!(
                ardia_platform::HostCapabilities::for_os(os).quits_with_last_window(),
                !os.is_mac(),
                "{os:?}"
            );
        }
    }

    #[test]
    fn ardia_quits_once_its_last_window_closes_and_nothing_else_keeps_it() {
        let app = windowed_app(false);
        let first = app.store().snapshot().window_order[0].clone();
        app.dispatch_quietly(Action::CloseWindow { window: first });
        app.quit_if_no_window_is_left();
        assert!(!quits(&app), "a window is still open");

        close_all(&app);
        app.quit_if_no_window_is_left();
        assert!(quits(&app));
    }

    #[test]
    fn a_hidden_instance_stays_when_its_last_window_closes() {
        let app = windowed_app(true);
        close_all(&app);
        app.quit_if_no_window_is_left();
        assert!(!quits(&app));
    }

    #[test]
    fn a_download_keeps_ardia_running_without_windows_until_it_ends() {
        let app = windowed_app(false);
        downloading(&app, "downloading");
        close_all(&app);
        app.take_effects();
        app.quit_if_no_window_is_left();
        assert!(
            !quits(&app),
            "closing the last window never cancels a download"
        );

        app.note_downloads_without_windows();
        assert!(
            !app.take_effects()
                .contains(&crate::coordinator::ShellEffect::WindowsRanOut),
            "nothing to look at while the download runs"
        );
        downloading(&app, "finished");
        app.note_downloads_without_windows();
        assert!(
            app.take_effects()
                .contains(&crate::coordinator::ShellEffect::WindowsRanOut),
            "the ended download hands the windowless check back to the shell"
        );
        app.quit_if_no_window_is_left();
        assert!(quits(&app));
    }

    #[test]
    fn removing_the_last_download_without_windows_hands_back_the_windowless_check() {
        let app = windowed_app(false);
        downloading(&app, "downloading");
        close_all(&app);
        app.take_effects();
        app.engine_download_removed("d7140".to_owned());
        assert_eq!(app.downloads_in_progress(), 0);
        assert!(
            app.take_effects()
                .contains(&crate::coordinator::ShellEffect::WindowsRanOut),
            "a removed download no longer keeps Ardia running without windows"
        );
        app.quit_if_no_window_is_left();
        assert!(quits(&app));
    }
}
