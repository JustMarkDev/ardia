use ardia_browsing_core::duplicates::{DuplicateCandidate, duplicate_ids};

use crate::TabId;
use crate::state::BrowserState;

pub use ardia_browsing_core::duplicates::{PageKey, same_page_key};

pub fn duplicate_tab_ids(state: &BrowserState, window: &str) -> Vec<TabId> {
    let tabs = state.view_tabs(window, None);
    let candidates: Vec<DuplicateCandidate<'_>> = tabs
        .iter()
        .filter(|tab| !tab.live.peek)
        .filter_map(|tab| {
            let pinned = state.in_pinned_container(tab.id.as_str());
            if pinned && tab.pin.as_ref().is_some_and(|pin| pin.is_tile()) {
                return None;
            }
            Some(DuplicateCandidate {
                id: tab.id.as_str(),
                url: &tab.url,
                last_active: tab.last_active_at,
                held: pinned || state.split_of(tab.id.as_str()).is_some() || tab.live.audible,
            })
        })
        .collect();
    let selected = state.active_tab(window).map(|t| t.id.as_str());
    duplicate_ids(&candidates, selected)
        .into_iter()
        .map(TabId::new)
        .collect()
}

pub fn has_duplicate_tabs(state: &BrowserState, window: &str) -> bool {
    !duplicate_tab_ids(state, window).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{Action, NewTab};
    use crate::ids::IdGen;
    use crate::model::TabPin;
    use crate::store::BrowserStore;
    use crate::windows::WindowKind;
    use crate::{TabId, WindowId};

    fn store_with(urls: &[&str]) -> (BrowserStore, WindowId, Vec<TabId>) {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("d"));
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
            .expect("a window");
        let mut ids = Vec::new();
        for url in urls {
            let outcome = store
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some((*url).to_owned()),
                        ..NewTab::default()
                    },
                })
                .expect("a tab");
            ids.push(outcome.tab.expect("a new tab"));
        }
        (store, window, ids)
    }

    #[test]
    fn page_keys_keep_the_fragment_and_ignore_a_trailing_slash() {
        assert_eq!(
            same_page_key("https://a.test/x/#top"),
            same_page_key("https://a.test/x#top")
        );
        assert_eq!(
            same_page_key("https://a.test/"),
            same_page_key("https://a.test")
        );
        assert_ne!(
            same_page_key("https://a.test/#/inbox"),
            same_page_key("https://a.test/#/settings")
        );
        assert_ne!(
            same_page_key("https://mail.test/mail/u/0/#inbox"),
            same_page_key("https://mail.test/mail/u/0/#spam")
        );
    }

    #[test]
    fn tabs_on_different_screens_of_one_web_app_stay_open() {
        let (store, window, ids) = store_with(&[
            "https://mail.test/mail/u/0/#inbox",
            "https://mail.test/mail/u/0/#spam",
            "https://mail.test/mail/u/0/#inbox/FMfcgz",
            "https://mail.test/mail/u/0/#inbox",
        ]);
        store
            .dispatch(Action::ActivateTab {
                tab: ids[0].clone(),
            })
            .expect("activate");
        let state = store.snapshot();
        assert_eq!(
            duplicate_tab_ids(&state, window.as_str()),
            vec![ids[3].clone()]
        );
        store
            .dispatch(Action::CloseDuplicateTabs {
                window: window.clone(),
            })
            .expect("close duplicates");
        let state = store.snapshot();
        assert!(ids[..3].iter().all(|id| state.tab(id.as_str()).is_some()));
        assert!(state.tab(ids[3].as_str()).is_none());
        assert!(!has_duplicate_tabs(&state, window.as_str()));
    }

    #[test]
    fn hash_route_tabs_under_the_same_domain_are_not_duplicates() {
        let (store, window, _) = store_with(&[
            "https://app.test/#/inbox",
            "https://app.test/#/settings",
            "https://app.test/#!/thread/1",
            "https://app.test/#!/thread/2",
        ]);
        let state = store.snapshot();
        assert!(duplicate_tab_ids(&state, window.as_str()).is_empty());
        assert!(!has_duplicate_tabs(&state, window.as_str()));
    }

    #[test]
    fn the_selected_copy_stays_and_the_others_close_in_list_order() {
        let (store, window, ids) = store_with(&[
            "https://a.test/",
            "https://b.test/",
            "https://a.test/#",
            "https://a.test",
        ]);
        store
            .dispatch(Action::ActivateTab {
                tab: ids[2].clone(),
            })
            .expect("activate");
        let state = store.snapshot();
        assert_eq!(
            duplicate_tab_ids(&state, window.as_str()),
            vec![ids[0].clone(), ids[3].clone()]
        );
        assert!(has_duplicate_tabs(&state, window.as_str()));
    }

    #[test]
    fn a_pinned_copy_holds_the_page_and_its_loose_copies_close() {
        let (store, window, ids) =
            store_with(&["https://a.test/", "https://a.test/", "https://c.test/"]);
        store
            .dispatch(Action::SetPin {
                tab: ids[0].clone(),
                pin: Some(TabPin::Row),
            })
            .expect("pin");
        store
            .dispatch(Action::ActivateTab {
                tab: ids[2].clone(),
            })
            .expect("activate");
        let state = store.snapshot();
        assert_eq!(
            duplicate_tab_ids(&state, window.as_str()),
            vec![ids[1].clone()]
        );
    }

    #[test]
    fn top_apps_neither_close_nor_count() {
        let (store, window, ids) =
            store_with(&["https://a.test/", "https://a.test/", "https://c.test/"]);
        store
            .dispatch(Action::SetPin {
                tab: ids[0].clone(),
                pin: Some(TabPin::TILE),
            })
            .expect("pin");
        store
            .dispatch(Action::ActivateTab {
                tab: ids[2].clone(),
            })
            .expect("activate");
        let state = store.snapshot();
        assert!(duplicate_tab_ids(&state, window.as_str()).is_empty());
        assert!(!has_duplicate_tabs(&state, window.as_str()));
    }

    #[test]
    fn closing_duplicates_keeps_one_copy_and_undo_brings_them_back() {
        let (store, window, ids) = store_with(&[
            "https://a.test/",
            "https://a.test/",
            "https://b.test/",
            "https://a.test/",
        ]);
        store
            .dispatch(Action::ActivateTab {
                tab: ids[2].clone(),
            })
            .expect("activate");
        store
            .dispatch(Action::CloseDuplicateTabs {
                window: window.clone(),
            })
            .expect("close duplicates");
        let state = store.snapshot();
        let left = ids
            .iter()
            .filter(|id| state.tab(id.as_str()).is_some())
            .count();
        assert_eq!(left, 2);
        assert!(state.tab(ids[2].as_str()).is_some());
        assert!(!has_duplicate_tabs(&state, window.as_str()));
        assert_eq!(
            state.active_tab(window.as_str()).map(|t| t.id.clone()),
            Some(ids[2].clone())
        );
        store.dispatch(Action::UndoClear { window }).expect("undo");
        let state = store.snapshot();
        assert!(ids.iter().all(|id| state.tab(id.as_str()).is_some()));
    }
}
