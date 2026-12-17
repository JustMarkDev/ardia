use crate::model::Millis;
use crate::state::BrowserState;
use crate::{TabId, WindowId};

pub const CLEAN_UP_AFTER_MS: Millis = 12 * 60 * 60 * 1000;
pub const DAILY_CLEAN_UP_MINUTES: f64 = 24.0 * 60.0;
pub const UPSELL_MIN: usize = 10;

pub fn inactive_after_ms(state: &BrowserState) -> Millis {
    state
        .settings
        .clean_up_inactive_tabs_after_minutes
        .filter(|m| *m > 0.0)
        .map_or(CLEAN_UP_AFTER_MS, |m| (m * 60_000.0) as Millis)
}

pub fn clean_up_candidates(
    state: &BrowserState,
    window: &str,
    inactive_for: Millis,
    now: Millis,
) -> Vec<TabId> {
    crate::auto_clean_up::candidates(state, &WindowId::new(window), inactive_for, now, None)
}

pub fn upsell_wanted(state: &BrowserState) -> bool {
    state.settings.suggest_clean_up
        && state
            .settings
            .clean_up_inactive_tabs_after_minutes
            .is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{Action, NewTab};
    use crate::ids::IdGen;
    use crate::store::BrowserStore;
    use crate::windows::WindowKind;

    fn store_with(urls: &[&str]) -> (BrowserStore, String) {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("t"));
        store
            .dispatch(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .ok();
        let window = store
            .read(|state| state.windows.keys().next().cloned())
            .map(|w| w.as_str().to_owned())
            .unwrap_or_default();
        for url in urls {
            store
                .dispatch(Action::NewTab {
                    window: crate::WindowId::new(&window),
                    tab: NewTab {
                        url: Some((*url).to_owned()),
                        ..NewTab::default()
                    },
                })
                .ok();
        }
        (store, window)
    }

    #[test]
    fn tabs_on_different_screens_of_one_web_app_are_not_duplicates() {
        let (store, window) = store_with(&[
            "https://mail.test/mail/u/0/#inbox",
            "https://mail.test/mail/u/0/#spam",
            "https://mail.test/mail/u/0/#inbox/FMfcgz",
            "https://a.test/",
            "https://a.test/#",
            "https://b.test/x/",
            "https://b.test/x",
            "https://c.test/",
        ]);
        let state = store.snapshot();
        let fresh = clean_up_candidates(&state, &window, CLEAN_UP_AFTER_MS, 0);
        let closing: Vec<&str> = fresh
            .iter()
            .filter_map(|id| state.tabs.get(id).map(|t| t.url.as_str()))
            .collect();
        assert!(
            !closing
                .iter()
                .any(|url| url.starts_with("https://mail.test/")),
            "different screens of one web app must stay open: {closing:?}"
        );
        let copies = |page: &str| {
            closing
                .iter()
                .filter(|url| url.trim_end_matches(['#', '/']) == page)
                .count()
        };
        assert_eq!(copies("https://a.test"), 1, "{closing:?}");
        assert_eq!(copies("https://b.test/x"), 1, "{closing:?}");
        assert_eq!(closing.len(), 2, "{closing:?}");
    }

    #[test]
    fn old_unused_tabs_and_duplicates_are_candidates_but_the_active_tab_is_not() {
        let (store, window) =
            store_with(&["https://a.test/", "https://a.test/#", "https://b.test/"]);
        assert!(!window.is_empty());
        let state = store.snapshot();
        let active = state.active_tab(&window).map(|t| t.id.clone());
        let fresh = clean_up_candidates(&state, &window, CLEAN_UP_AFTER_MS, 0);
        assert!(!fresh.iter().any(|id| Some(id) == active.as_ref()));
        assert_eq!(fresh.len(), 1, "one of the two a.test tabs is a duplicate");
        let later = clean_up_candidates(&state, &window, CLEAN_UP_AFTER_MS, Millis::MAX / 2);
        assert!(!later.iter().any(|id| Some(id) == active.as_ref()));
        assert!(later.len() >= fresh.len());
    }

    #[test]
    fn the_upsell_waits_for_ten_and_stops_once_auto_clean_up_is_on() {
        assert_eq!(UPSELL_MIN, 10);
        let mut state = BrowserState::default();
        assert!(upsell_wanted(&state));
        std::sync::Arc::make_mut(&mut state.settings).clean_up_inactive_tabs_after_minutes =
            Some(DAILY_CLEAN_UP_MINUTES);
        assert!(!upsell_wanted(&state));
    }

    #[test]
    fn cleaning_up_moves_tabs_to_the_cleaned_list_and_undo_brings_them_back() {
        let (store, window) =
            store_with(&["https://a.test/", "https://a.test/#", "https://b.test/"]);
        let before = store.read(|s| s.view_tabs(&window, None).len());
        let tabs = store.read(|s| clean_up_candidates(s, &window, CLEAN_UP_AFTER_MS, 0));
        assert_eq!(tabs.len(), 1);
        store.dispatch(Action::CleanUpTabs { tabs }).ok();
        let (left, cleaned) = store.read(|s| {
            (
                s.view_tabs(&window, None).len(),
                s.closed.cleaned_tabs.clone(),
            )
        });
        assert_eq!(left, before - 1);
        assert_eq!(cleaned.len(), 1);
        assert!(store.read(|s| s.closed.tabs.iter().all(|c| c.id != cleaned[0].id)));
        store
            .dispatch(Action::RestoreClosed {
                id: cleaned[0].id.clone(),
                window: Some(crate::WindowId::new(&window)),
            })
            .ok();
        assert_eq!(store.read(|s| s.view_tabs(&window, None).len()), before);
        assert!(store.read(|s| s.closed.cleaned_tabs.is_empty()));
    }
}
