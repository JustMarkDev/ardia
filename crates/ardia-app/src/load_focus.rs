use std::time::Duration;

use ardia_state::{TabId, WindowId};
use serde_json::Value;

use crate::coordinator::AppCoordinator;
use crate::counted::Token;

pub const LOAD_FOCUS_SETTLE: Duration = Duration::from_secs(2);
pub const PAGE_HAS_FOCUS_SCRIPT: &str = "post(\"result\", JSON.stringify(document.hasFocus()))";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadFrom {
    Bar,
    LinkTab,
}

impl LoadFrom {
    pub const fn fields(self) -> (&'static str, &'static str) {
        match self {
            LoadFrom::Bar => ("bar_loads", "bar_loads_page_focused"),
            LoadFrom::LinkTab => ("link_tab_loads", "link_tab_loads_page_focused"),
        }
    }
}

pub fn count_load_focus(consent: &Token, from: LoadFrom, answer: Option<Value>) {
    let Some(answer) = answer else {
        return;
    };
    let (loads, focused) = from.fields();
    ardia_telemetry::counts::add_for(consent.as_ref(), loads, 1);
    if answer == Value::Bool(true) {
        ardia_telemetry::counts::add_for(consent.as_ref(), focused, 1);
    }
}

pub fn opens_in_front(disposition: &str) -> bool {
    !matches!(disposition, "window" | "background_tab" | "background")
}

impl AppCoordinator {
    pub(crate) fn note_link_tab_in_front(&self, window: &WindowId, tab: &TabId, disposition: &str) {
        if !opens_in_front(disposition) {
            return;
        }
        let shown = self
            .store()
            .snapshot()
            .active_tab(window.as_str())
            .is_some_and(|active| active.id == *tab);
        if shown {
            self.note_load_focus(tab, LoadFrom::LinkTab);
        }
    }

    pub(crate) fn note_load_focus(&self, tab: &TabId, from: LoadFrom) {
        let consent = crate::counted::token();
        if consent.is_none() {
            return;
        }
        let tab = tab.clone();
        let carried = consent.clone();
        self.later_under("ardia-load-focus", consent, LOAD_FOCUS_SETTLE, move |me| {
            me.check_load_focus(tab, from, carried)
        });
    }

    fn check_load_focus(&self, tab: TabId, from: LoadFrom, consent: Token) {
        if self.store().snapshot().tab(tab.as_str()).is_none() {
            return;
        }
        let read = self.evaluate_page(&tab, PAGE_HAS_FOCUS_SCRIPT);
        let counted = consent.clone();
        self.spawn_under(consent, async move {
            count_load_focus(&counted, from, read.await);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use ardia_engine::MockBrowserEngine;
    use ardia_state::{Action, TabId};
    use serde_json::Value;

    use super::*;

    fn app() -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>, TabId) {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("load-focus"),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn ardia_engine::BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(
            store,
            engine,
            crate::coordinator::CoordinatorConfig::default(),
        );
        app.start();
        app.pump();
        let window = app
            .dispatch_action(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://a.example/".into()),
                frame: None,
            })
            .expect("a window")
            .window
            .expect("its id");
        app.pump();
        let tab = app
            .store()
            .snapshot()
            .window(window.as_str())
            .expect("the window")
            .tab_ids[0]
            .clone();
        (app, mock, tab)
    }

    fn settle(app: &AppCoordinator) {
        std::thread::sleep(LOAD_FOCUS_SETTLE + Duration::from_millis(300));
        for _ in 0..20 {
            app.pump();
            app.poll_parked();
        }
    }

    fn field(counts: &serde_json::Map<String, Value>, name: &str) -> u64 {
        counts.get(name).and_then(Value::as_u64).unwrap_or(0)
    }

    #[test]
    fn a_bar_load_counts_once_the_page_settles_and_again_when_it_holds_the_keyboard() {
        let _started = crate::telemetry::test_client::start(true);
        let (app, mock, tab) = app();
        let asked = Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let seen = Arc::clone(&asked);
        mock.set_evaluator(move |_, code| {
            seen.lock().push(code.to_owned());
            Ok(Some(Value::Bool(true)))
        });
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        ardia_ui::UiHost::note_bar_load(app.as_ref(), &tab);
        app.pump();
        app.poll_parked();
        assert!(asked.lock().is_empty(), "nothing is read before 2 s");
        settle(&app);
        assert!(
            asked
                .lock()
                .iter()
                .any(|code| code.contains("document.hasFocus()")),
            "{:?}",
            asked.lock()
        );
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(field(&counts, "bar_loads"), 1, "{counts:?}");
        assert_eq!(field(&counts, "bar_loads_page_focused"), 1);
        assert_eq!(field(&counts, "link_tab_loads"), 0);
    }

    #[test]
    fn a_page_without_the_keyboard_counts_only_the_load() {
        let _started = crate::telemetry::test_client::start(true);
        let (app, mock, tab) = app();
        mock.set_evaluator(|_, _| Ok(Some(Value::Bool(false))));
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        app.note_load_focus(&tab, LoadFrom::LinkTab);
        settle(&app);
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(field(&counts, "link_tab_loads"), 1, "{counts:?}");
        assert_eq!(field(&counts, "link_tab_loads_page_focused"), 0);
    }

    #[test]
    fn a_page_that_never_answers_counts_nothing() {
        let _started = crate::telemetry::test_client::start(true);
        let (app, mock, tab) = app();
        mock.set_evaluator(|_, _| Ok(None));
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        app.note_load_focus(&tab, LoadFrom::Bar);
        settle(&app);
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(field(&counts, "bar_loads"), 0, "{counts:?}");
        assert_eq!(field(&counts, "bar_loads_page_focused"), 0);
    }

    fn link_from_page(
        app: &AppCoordinator,
        mock: &MockBrowserEngine,
        opener: &TabId,
        disposition: &str,
        url: &str,
    ) -> TabId {
        let state = app.store().snapshot();
        let window = state
            .tab(opener.as_str())
            .expect("the opener")
            .window_id
            .clone();
        let engine_window = app.engine_window(&window).expect("an engine window");
        let engine_opener = app.engine_tab(opener).expect("the opener has a page");
        if disposition == "foreground_tab" {
            mock.simulate_page_message(
                engine_opener,
                "newTabLink",
                &serde_json::json!({ "url": url }).to_string(),
                "",
                true,
            )
            .expect("the page notes the clicked link");
        }
        let link = mock
            .simulate_link_tab(engine_window, engine_opener, disposition)
            .expect("a link tab");
        mock.set_page(link, url, false).expect("the link loads");
        mock.emit(ardia_engine::EngineEvent::UrlChanged {
            tab: link,
            url: url.into(),
        });
        app.pump();
        app.state_tab(link).expect("the link is listed")
    }

    #[test]
    fn a_link_opened_in_a_tab_in_front_is_checked_and_one_behind_is_not() {
        let _started = crate::telemetry::test_client::start(true);
        let (app, mock, tab) = app();
        app.dispatch_action(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabLinksOpenIn", "tab"),
            from_sync: false,
        })
        .expect("settings");
        app.pump();
        mock.set_evaluator(|_, _| Ok(Some(Value::Bool(true))));
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        link_from_page(
            &app,
            &mock,
            &tab,
            "background_tab",
            "https://a.example/behind",
        );
        let front = link_from_page(
            &app,
            &mock,
            &tab,
            "foreground_tab",
            "https://a.example/front",
        );
        let window = app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .expect("tab")
            .window_id
            .clone();
        assert_eq!(
            app.store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.id.clone()),
            Some(front)
        );
        settle(&app);
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(field(&counts, "link_tab_loads"), 1, "{counts:?}");
        assert_eq!(field(&counts, "link_tab_loads_page_focused"), 1);
        assert_eq!(field(&counts, "bar_loads"), 0);
    }

    #[test]
    fn only_tabs_in_front_count_as_link_tab_loads() {
        assert!(opens_in_front("foreground_tab"));
        assert!(opens_in_front("popup"));
        assert!(!opens_in_front("background_tab"));
        assert!(!opens_in_front("window"));
    }
}
