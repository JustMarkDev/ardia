use ardia_state::text_fragment::{
    HAS_SELECTION_SCRIPT, SELECTION_CONTEXT_SCRIPT, SelectionContext, link_to_selection,
};
use ardia_state::windows::ToastKind;
use ardia_state::{Action, TabId, WindowId};
use ardia_ui::popovers::toast::{QUOTE_LINK_ACTION, toast};
use serde_json::Value;

use crate::coordinator::AppCoordinator;

pub const QUOTE_OFFER: &str = "Share a link directly to this text instead?";
pub const QUOTE_COPIED: &str = "Copied Quote Link";
pub const QUOTE_COPIED_DETAIL: &str = "Links directly to the selected text.";

fn on_the_web(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

pub fn copied_url_toast(
    message: &str,
    tab: &TabId,
    selected: bool,
    now: i64,
) -> ardia_state::windows::Toast {
    let mut shown = if selected {
        toast(
            format!("{message}\n{QUOTE_OFFER}"),
            ToastKind::Info,
            Some(&format!("{QUOTE_LINK_ACTION}{tab}")),
            now,
        )
    } else {
        toast(message, ToastKind::Info, None, now)
    };
    shown.icon = Some(ardia_ui::popovers::toast::COPIED_ICON.into());
    shown
}

pub fn quote_link_from(url: &str, read: Option<Value>) -> Option<String> {
    let context: SelectionContext = serde_json::from_value(read?).ok()?;
    link_to_selection(url, &context)
}

impl AppCoordinator {
    fn reads_page(&self, tab: &TabId) -> bool {
        crate::webkit::page::has(tab) || (self.engine().is_some() && self.engine_tab(tab).is_some())
    }

    fn web_tab(&self, tab: &TabId) -> Option<(String, WindowId)> {
        let state = self.store().snapshot();
        let t = state.tab(tab.as_str())?;
        (on_the_web(&t.url) && self.reads_page(tab)).then(|| (t.url.clone(), t.window_id.clone()))
    }

    pub(crate) fn toast_copied_url_of(&self, tab: TabId, message: String) -> bool {
        let Some((_, window)) = self.web_tab(&tab) else {
            return false;
        };
        let consent = crate::counted::token();
        let read = self.evaluate_page(&tab, HAS_SELECTION_SCRIPT);
        let me = self.weak();
        self.spawn(async move {
            let selected = matches!(read.await, Some(Value::Bool(true)));
            let Some(me) = me.upgrade() else {
                return;
            };
            if selected {
                ardia_telemetry::counts::add_for(consent.as_ref(), "quote_link_offers", 1);
            }
            let toast = copied_url_toast(&message, &tab, selected, ardia_state::store::now_ms());
            let _ = me.dispatch_quietly(Action::PushToast { window, toast });
        });
        true
    }

    pub(crate) fn quote_link_command(&self, command: &str) -> bool {
        let Some(tab) = command.strip_prefix(QUOTE_LINK_ACTION) else {
            return false;
        };
        let tab = TabId::new(tab);
        let Some((url, window)) = self.web_tab(&tab) else {
            return true;
        };
        let consent = crate::counted::token();
        let read = self.evaluate_page(&tab, SELECTION_CONTEXT_SCRIPT);
        let me = self.weak();
        self.spawn(async move {
            let link = quote_link_from(&url, read.await);
            let Some(me) = me.upgrade() else {
                return;
            };
            let Some(link) = link else {
                ardia_telemetry::counts::add_for(consent.as_ref(), "quote_links_unmade", 1);
                return;
            };
            ardia_telemetry::counts::add_for(consent.as_ref(), "quote_links_copied", 1);
            me.copy_text(link);
            let mut done = toast(
                format!("{QUOTE_COPIED}\n{QUOTE_COPIED_DETAIL}"),
                ToastKind::Info,
                None,
                ardia_state::store::now_ms(),
            );
            done.icon = Some("quote.bubble.fill".into());
            let _ = me.dispatch_quietly(Action::PushToast {
                window,
                toast: done,
            });
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn app() -> (
        std::sync::Arc<AppCoordinator>,
        std::sync::Arc<ardia_engine::MockBrowserEngine>,
        TabId,
    ) {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("quote"),
        ));
        let mock = std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> = mock.clone();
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
                url: Some("https://a.example/page?utm_source=x".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        app.pump();
        let tab = app
            .store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .tab_ids[0]
            .clone();
        (app, mock, tab)
    }

    fn settle(app: &AppCoordinator) {
        for _ in 0..20 {
            app.pump();
            app.poll_parked();
        }
    }

    fn toasts(
        app: &AppCoordinator,
        tab: &TabId,
    ) -> std::collections::VecDeque<ardia_state::windows::Toast> {
        let state = app.store().snapshot();
        let window = state.tab(tab.as_str()).unwrap().window_id.clone();
        state.window(window.as_str()).unwrap().chrome.toasts.clone()
    }

    #[test]
    fn copying_with_text_selected_offers_and_copies_a_quote_link() {
        let (app, mock, tab) = app();
        mock.set_evaluator(|_, code| {
            Ok(Some(if code.contains("getRangeAt") {
                json!({
                    "selected": "quick brown",
                    "before": "The ",
                    "after": " fox",
                    "pageText": "The quick brown fox",
                })
            } else {
                assert!(code.contains("getSelection()"));
                Value::Bool(true)
            }))
        });
        assert!(app.toast_copied_url_of(tab.clone(), "Copied Current URL".into()));
        settle(&app);
        let offered = toasts(&app, &tab);
        let offer = offered.back().expect("a toast");
        assert_eq!(
            offer.message,
            "Copied Current URL\nShare a link directly to this text instead?"
        );
        let action = offer.action.clone().expect("Copy Quote Link");
        app.take_effects();
        assert!(app.quote_link_command(&action));
        settle(&app);
        let copied: Vec<String> = app
            .take_effects()
            .into_iter()
            .filter_map(|e| match e {
                crate::coordinator::ShellEffect::Copy(text) => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(copied, vec!["https://a.example/page#:~:text=quick%20brown"]);
        assert_eq!(
            toasts(&app, &tab).back().map(|t| t.message.clone()),
            Some("Copied Quote Link\nLinks directly to the selected text.".into())
        );
    }

    #[test]
    fn copying_without_a_selection_shows_the_plain_toast() {
        let (app, mock, tab) = app();
        mock.set_evaluator(|_, _| Ok(Some(Value::Bool(false))));
        assert!(app.toast_copied_url_of(tab.clone(), "Copied Current URL".into()));
        settle(&app);
        let shown = toasts(&app, &tab);
        let plain = shown.back().expect("a toast");
        assert_eq!(plain.message, "Copied Current URL");
        assert_eq!(plain.action, None);
        assert!(!app.toast_copied_url_of(TabId::new("missing"), "x".into()));
    }

    #[test]
    fn a_selection_offers_the_quote_link_under_the_copied_toast() {
        let tab = TabId::new("t1");
        let offered = copied_url_toast("Copied Current URL", &tab, true, 0);
        assert_eq!(
            offered.message,
            "Copied Current URL\nShare a link directly to this text instead?"
        );
        assert_eq!(offered.action.as_deref(), Some("copyQuoteLink:t1"));
        assert_eq!(
            offered.icon.as_deref(),
            Some(ardia_ui::popovers::toast::COPIED_ICON)
        );
        let plain = copied_url_toast("Copied Current URL", &tab, false, 0);
        assert_eq!(plain.message, "Copied Current URL");
        assert_eq!(plain.action, None);
    }

    #[test]
    fn the_quote_link_points_at_the_selected_text() {
        let read = json!({
            "selected": "quick brown",
            "before": "The ",
            "after": " fox",
            "pageText": "The quick brown fox",
        });
        assert_eq!(
            quote_link_from("https://x.example/a?utm_source=y", Some(read.clone())).as_deref(),
            Some("https://x.example/a#:~:text=quick%20brown")
        );
        assert_eq!(quote_link_from("file:///a", Some(read)), None);
        assert_eq!(quote_link_from("https://x.example/", None), None);
        assert_eq!(
            quote_link_from("https://x.example/", Some(Value::Null)),
            None
        );
    }
}
