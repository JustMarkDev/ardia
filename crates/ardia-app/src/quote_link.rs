use ardia_state::text_fragment::{
    HAS_SELECTION_SCRIPT, SELECTION_CONTEXT_SCRIPT, SelectionContext, link_to_selection,
};
use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, TabId, WindowId};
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

pub fn offered_in_place(
    state: &BrowserState,
    window: &WindowId,
    copied: &Toast,
    tab: &TabId,
    url: &str,
    now: i64,
) -> Option<Toast> {
    let same_page = state
        .tab(tab.as_str())
        .is_some_and(|t| t.url == url && t.window_id == *window);
    let still_shown = state
        .window(window.as_str())
        .is_some_and(|w| w.chrome.toasts.iter().any(|shown| shown == copied));
    let unexpired = copied.expires_at.is_none_or(|end| now < end);
    (same_page && still_shown && unexpired).then(|| Toast {
        id: copied.id,
        ..copied_url_toast(&copied.message, tab, true, copied.created_at)
    })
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
        let Some((url, window)) = self.web_tab(&tab) else {
            return false;
        };
        let copied = copied_url_toast(&message, &tab, false, ardia_state::store::now_ms());
        let _ = self.dispatch_quietly(Action::PushToast {
            window: window.clone(),
            toast: copied.clone(),
        });
        let consent = crate::counted::token();
        let read = self.evaluate_page(&tab, HAS_SELECTION_SCRIPT);
        let me = self.weak();
        self.spawn(async move {
            if !matches!(read.await, Some(Value::Bool(true))) {
                return;
            }
            let Some(me) = me.upgrade() else {
                return;
            };
            let state = me.store().snapshot();
            let now = ardia_state::store::now_ms();
            let Some(offer) = offered_in_place(&state, &window, &copied, &tab, &url, now) else {
                return;
            };
            ardia_telemetry::counts::add_for(consent.as_ref(), "quote_link_offers", 1);
            let _ = me.dispatch_quietly(Action::PushToast {
                window,
                toast: offer,
            });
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

    fn window_toasts(app: &AppCoordinator, window: &WindowId) -> Vec<Toast> {
        app.store()
            .snapshot()
            .window(window.as_str())
            .map(|w| w.chrome.toasts.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn hold_page_answers(mock: &ardia_engine::MockBrowserEngine) {
        mock.gate()
            .hold(|kind| matches!(kind, ardia_engine::mock_gate::HeldKind::Evaluate { .. }));
    }

    #[test]
    fn the_copied_toast_shows_before_the_page_answers_and_the_offer_replaces_it_in_place() {
        let (app, mock, tab) = app();
        mock.set_evaluator(|_, _| Ok(Some(Value::Bool(true))));
        hold_page_answers(&mock);
        let window = app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .unwrap()
            .window_id
            .clone();
        assert!(app.toast_copied_url_of(tab.clone(), "Copied Current URL".into()));
        let shown = window_toasts(&app, &window);
        assert_eq!(shown.len(), 1, "the toast doesn't wait for the page");
        let copied = shown[0].clone();
        assert_eq!(copied.message, "Copied Current URL");
        assert_eq!(copied.action, None);
        assert_eq!(
            copied.icon.as_deref(),
            Some(ardia_ui::popovers::toast::COPIED_ICON)
        );
        assert_eq!(mock.gate().held().len(), 1, "the page has not answered yet");
        settle(&app);
        assert_eq!(window_toasts(&app, &window), vec![copied.clone()]);
        assert_eq!(mock.gate().release_all(), 1);
        settle(&app);
        let offered = window_toasts(&app, &window);
        assert_eq!(
            offered.len(),
            1,
            "the offer replaces the toast instead of adding one"
        );
        assert_eq!(offered[0].id, copied.id);
        assert_eq!(offered[0].created_at, copied.created_at);
        assert_eq!(
            offered[0].message,
            "Copied Current URL\nShare a link directly to this text instead?"
        );
        assert_eq!(
            offered[0].action.as_deref(),
            Some(format!("{QUOTE_LINK_ACTION}{tab}").as_str())
        );
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Meanwhile {
        Dismiss,
        CopyAgain,
        Navigate,
        Close,
    }

    #[derive(Clone, Copy, Debug)]
    enum Answer {
        Selected,
        NothingSelected,
        TimedOut,
    }

    fn orderings(of: &[Meanwhile]) -> Vec<Vec<Meanwhile>> {
        let mut all = vec![Vec::new()];
        for (at, first) in of.iter().enumerate() {
            let rest: Vec<Meanwhile> = of
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != at)
                .map(|(_, m)| *m)
                .collect();
            all.extend(orderings(&rest).into_iter().map(|mut tail| {
                tail.insert(0, *first);
                tail
            }));
        }
        all
    }

    struct Copy {
        id: u64,
        created_at: i64,
        url: String,
    }

    #[test]
    fn every_ordering_of_answers_dismissals_copies_and_page_changes_keeps_one_honest_toast() {
        use Meanwhile::*;
        let runs: Vec<(Vec<Meanwhile>, Answer)> = orderings(&[Dismiss, CopyAgain, Navigate, Close])
            .into_iter()
            .flat_map(|order| {
                [Answer::Selected, Answer::NothingSelected, Answer::TimedOut]
                    .map(|answer| (order.clone(), answer))
            })
            .collect();
        assert_eq!(runs.len(), 65 * 3);
        for (order, answer) in runs {
            let case = format!("{order:?} then {answer:?}");
            let (app, mock, tab) = app();
            let selected = matches!(answer, Answer::Selected);
            mock.set_evaluator(move |_, _| Ok(Some(Value::Bool(selected))));
            hold_page_answers(&mock);
            let window = app
                .store()
                .snapshot()
                .tab(tab.as_str())
                .unwrap()
                .window_id
                .clone();
            let page_url = || {
                app.store()
                    .snapshot()
                    .tab(tab.as_str())
                    .map(|t| t.url.clone())
            };
            let copy = |app: &AppCoordinator| -> Option<Copy> {
                let before: Vec<u64> = window_toasts(app, &window).iter().map(|t| t.id).collect();
                if !app.toast_copied_url_of(tab.clone(), "Copied Current URL".into()) {
                    return None;
                }
                let shown = window_toasts(app, &window);
                let fresh = shown
                    .iter()
                    .find(|t| !before.contains(&t.id))
                    .unwrap_or_else(|| panic!("{case}: the copy toast shows at once"));
                assert_eq!(fresh.message, "Copied Current URL", "{case}");
                assert_eq!(fresh.action, None, "{case}");
                Some(Copy {
                    id: fresh.id,
                    created_at: fresh.created_at,
                    url: page_url().unwrap(),
                })
            };
            let first = copy(&app).expect("the first copy toasts");
            let mut dismissed = Vec::new();
            let mut second = None;
            for step in &order {
                match step {
                    Dismiss => {
                        app.dispatch_quietly(Action::DismissToast {
                            window: window.clone(),
                            id: first.id,
                        });
                        dismissed.push(first.id);
                    }
                    CopyAgain => second = copy(&app),
                    Navigate => {
                        let _ = app.dispatch_quietly(Action::UpdatePage {
                            tab: tab.clone(),
                            update: ardia_state::actions::PageUpdate {
                                url: Some("https://b.example/next".into()),
                                ..Default::default()
                            },
                        });
                    }
                    Close => {
                        let _ = app.dispatch_quietly(Action::CloseTabs {
                            tabs: vec![tab.clone()],
                            last_closes_window: false,
                        });
                    }
                }
                settle(&app);
            }
            let before_answers = window_toasts(&app, &window);
            match answer {
                Answer::TimedOut => {
                    for held in mock.gate().held() {
                        mock.gate().cancel(held.id);
                    }
                }
                _ => {
                    mock.gate().release_all();
                }
            }
            settle(&app);
            let after = window_toasts(&app, &window);
            assert!(
                after.len() <= before_answers.len(),
                "{case}: an answer never adds a toast"
            );
            for (i, a) in after.iter().enumerate() {
                for b in &after[i + 1..] {
                    assert!(!a.is_twin_of(b), "{case}: duplicate toasts {after:?}");
                }
            }
            for id in &dismissed {
                assert!(
                    after.iter().all(|t| t.id != *id),
                    "{case}: a dismissed toast came back"
                );
            }
            let current = page_url();
            for copied in std::iter::once(&first).chain(second.as_ref()) {
                let Some(now) = after.iter().find(|t| t.id == copied.id) else {
                    continue;
                };
                assert_eq!(
                    now.created_at, copied.created_at,
                    "{case}: the toast keeps its timing"
                );
                let offered = now.action.is_some();
                let honest = selected && current.as_deref() == Some(copied.url.as_str());
                assert_eq!(
                    offered, honest,
                    "{case}: offer only on the page that was copied"
                );
                let was = before_answers.iter().find(|t| t.id == copied.id);
                assert!(was.is_some(), "{case}: an answer never brings a toast back");
            }
        }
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
