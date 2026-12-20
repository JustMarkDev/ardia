use std::collections::{HashMap, HashSet};
use std::time::Duration;

use ardia_engine::{EngineTabId, EngineWindowId};
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;

use crate::coordinator::{AppCoordinator, HostedWindow};

pub(crate) const PAGE_COMMIT_WAIT: Duration = Duration::from_millis(48);

pub(crate) const SHOWN_AFTER_COMMIT: &str = "engine_windows_shown_after_commit";
pub(crate) const SHOWN_AT_PAGE_WAIT: &str = "engine_windows_shown_at_page_wait";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeldChrome {
    pub kind: WindowKind,
    pub host: Option<HostedWindow>,
}

#[derive(Debug)]
struct Waiting {
    engine_window: EngineWindowId,
    pages: HashSet<EngineTabId>,
    chrome: Option<HeldChrome>,
    _held: ardia_profile::gate::Held,
}

#[derive(Debug, Default)]
pub(crate) struct PageFirstWindows {
    waiting: HashMap<WindowId, Waiting>,
}

pub(crate) fn waits_for_page(kind: WindowKind) -> bool {
    matches!(kind, WindowKind::Main | WindowKind::Incognito)
}

impl PageFirstWindows {
    pub(crate) fn wait(&mut self, window: WindowId, engine_window: EngineWindowId) {
        self.waiting.insert(
            window,
            Waiting {
                engine_window,
                pages: HashSet::new(),
                chrome: None,
                _held: ardia_profile::gate::hold(ardia_profile::gate::Gate::PageFirst),
            },
        );
    }

    pub(crate) fn hold(&mut self, window: &WindowId, chrome: HeldChrome) -> bool {
        let Some(waiting) = self.waiting.get_mut(window) else {
            return false;
        };
        waiting.chrome = Some(chrome);
        true
    }

    pub(crate) fn page_inserted(&mut self, engine_window: EngineWindowId, page: EngineTabId) {
        for waiting in self
            .waiting
            .values_mut()
            .filter(|waiting| waiting.engine_window == engine_window)
        {
            waiting.pages.insert(page);
        }
    }

    pub(crate) fn window_of_page(&self, page: EngineTabId) -> Option<WindowId> {
        self.waiting
            .iter()
            .find(|(_, waiting)| waiting.pages.contains(&page))
            .map(|(window, _)| window.clone())
    }

    pub(crate) fn release(&mut self, window: &WindowId) -> Option<HeldChrome> {
        self.waiting
            .remove(window)
            .and_then(|waiting| waiting.chrome)
    }

    #[cfg(test)]
    pub(crate) fn is_waiting(&self, window: &WindowId) -> bool {
        self.waiting.contains_key(window)
    }
}

impl AppCoordinator {
    pub(crate) fn wait_for_first_page(
        &self,
        window: &WindowId,
        kind: WindowKind,
        engine_window: EngineWindowId,
    ) {
        if !waits_for_page(kind) || self.side().is_none() {
            return;
        }
        self.bridge
            .lock()
            .page_first
            .wait(window.clone(), engine_window);
        let wait = self
            .clock()
            .sleep("ardia-page-first-window", PAGE_COMMIT_WAIT);
        let me = self.weak();
        let window = window.clone();
        self.spawn_under(crate::counted::token(), async move {
            let _ = wait.await;
            if let Some(coordinator) = me.upgrade() {
                coordinator.show_chrome_held_for_page(&window, SHOWN_AT_PAGE_WAIT);
            }
        });
    }

    pub(crate) fn holds_chrome_for_page(
        &self,
        window: &WindowId,
        kind: WindowKind,
        host: Option<HostedWindow>,
    ) -> bool {
        self.bridge
            .lock()
            .page_first
            .hold(window, HeldChrome { kind, host })
    }

    pub(crate) fn note_page_of_waiting_window(
        &self,
        engine_window: EngineWindowId,
        page: EngineTabId,
    ) {
        self.bridge
            .lock()
            .page_first
            .page_inserted(engine_window, page);
    }

    pub(crate) fn page_committed_in_waiting_window(&self, page: EngineTabId) {
        let window = self.bridge.lock().page_first.window_of_page(page);
        if let Some(window) = window {
            self.show_chrome_held_for_page(&window, SHOWN_AFTER_COMMIT);
        }
    }

    fn show_chrome_held_for_page(&self, window: &WindowId, shown: &'static str) {
        let held = self.bridge.lock().page_first.release(window);
        let Some(chrome) = held else {
            return;
        };
        if self.engine_window(window).is_none() {
            return;
        }
        ardia_telemetry::counts::count(shown);
        self.request_gpui_window(window, chrome.kind, chrome.host);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use ardia_engine::{BrowserEngine, MockBrowserEngine, NewBrowserKind, OpenTab};
    use ardia_state::ProfileId;
    use parking_lot::Mutex;

    use super::*;
    use crate::coordinator::ShellEffect;

    fn started_app(launch: &str) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch(launch),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        app.take_effects();
        (app, mock)
    }

    fn adopted(app: &AppCoordinator, made: EngineWindowId) -> WindowId {
        app.store()
            .snapshot()
            .window_order
            .iter()
            .find(|id| app.engine_window(id) == Some(made))
            .cloned()
            .expect("Ardia adopts the engine's window")
    }

    fn opens_chrome(app: &AppCoordinator, window: &WindowId) -> bool {
        app.take_effects().iter().any(|effect| {
            matches!(effect, ShellEffect::OpenBrowserWindow { window: opened, .. } if opened == window)
        })
    }

    #[test]
    fn the_book_holds_a_waiting_window_until_its_own_page_commits() {
        let mut book = PageFirstWindows::default();
        let window = WindowId::from("w-page-first");
        let engine_window = EngineWindowId::from_raw(7).expect("a nonzero id");
        let other_window = EngineWindowId::from_raw(8).expect("a nonzero id");
        let page = |raw| EngineTabId::from_raw(raw).expect("a nonzero id");
        let chrome = HeldChrome {
            kind: WindowKind::Main,
            host: None,
        };
        assert!(
            !book.hold(&window, chrome),
            "an unknown window is never held"
        );
        book.wait(window.clone(), engine_window);
        assert!(book.hold(&window, chrome));
        book.page_inserted(other_window, page(1));
        book.page_inserted(engine_window, page(2));
        assert_eq!(book.window_of_page(page(1)), None);
        assert_eq!(book.window_of_page(page(2)), Some(window.clone()));
        assert_eq!(book.release(&window), Some(chrome));
        assert!(!book.is_waiting(&window));
        assert_eq!(book.release(&window), None, "a window is released once");
        assert_eq!(book.window_of_page(page(2)), None);
    }

    #[test]
    fn only_page_windows_wait_for_their_page() {
        assert!(waits_for_page(WindowKind::Main));
        assert!(waits_for_page(WindowKind::Incognito));
        for kind in [
            WindowKind::LittleArdia,
            WindowKind::Settings,
            WindowKind::Import,
            WindowKind::Onboarding,
        ] {
            assert!(!waits_for_page(kind), "{kind:?}");
        }
        assert!(PAGE_COMMIT_WAIT <= Duration::from_millis(48));
    }

    #[test]
    fn an_engine_made_window_builds_its_chrome_once_its_page_commits() {
        let (app, mock) = started_app("page-first-commit");
        let made = mock
            .simulate_new_browser(None, NewBrowserKind::Normal)
            .expect("a new normal browser gets a window");
        app.pump();
        let window = adopted(&app, made);
        assert!(
            !opens_chrome(&app, &window),
            "the chrome build waits so Chromium's navigation has the main thread first"
        );
        assert!(app.bridge.lock().page_first.is_waiting(&window));
        let profile = app
            .engine_profile(&ProfileId::default_profile())
            .expect("the default profile is loaded");
        mock.open_tab(
            made,
            OpenTab {
                url: "https://page-first.example/".into(),
                profile,
                foreground: true,
                container: None,
            },
        )
        .expect("the engine's page");
        app.pump();
        assert!(
            opens_chrome(&app, &window),
            "the commit of the window's page releases its chrome"
        );
        assert!(!app.bridge.lock().page_first.is_waiting(&window));
    }

    #[test]
    fn an_engine_made_window_without_a_commit_shows_when_the_page_wait_ends() {
        let (app, mock) = started_app("page-first-deadline");
        let now = Arc::new(Mutex::new(Instant::now()));
        let reading = now.clone();
        app.set_clock(move || *reading.lock());
        let pass = |by: Duration| {
            *now.lock() += by;
            app.clock().moved();
            app.poll_parked();
            app.pump();
        };
        let made = mock
            .simulate_new_browser(None, NewBrowserKind::Normal)
            .expect("a new normal browser gets a window");
        app.pump();
        let window = adopted(&app, made);
        assert!(!opens_chrome(&app, &window));
        pass(PAGE_COMMIT_WAIT - Duration::from_millis(1));
        assert!(
            !opens_chrome(&app, &window),
            "nothing shows before the wait ends"
        );
        pass(Duration::from_millis(1));
        assert!(
            opens_chrome(&app, &window),
            "a page that never commits still gets its window on time"
        );
        assert!(!app.bridge.lock().page_first.is_waiting(&window));
    }

    #[test]
    fn engine_made_popups_build_their_chrome_at_once() {
        let (app, mock) = started_app("page-first-popup");
        let made = mock
            .simulate_new_browser(None, NewBrowserKind::Popup)
            .expect("a popup gets a window");
        app.pump();
        let window = adopted(&app, made);
        assert!(opens_chrome(&app, &window));
        assert!(!app.bridge.lock().page_first.is_waiting(&window));
    }
}
