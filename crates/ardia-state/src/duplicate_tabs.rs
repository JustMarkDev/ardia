use ardia_browsing_core::duplicates::{DuplicateCandidate, duplicate_ids};

use crate::TabId;
use crate::actions::PageUpdate;
use crate::model::Millis;
use crate::state::BrowserState;
use crate::tabs::Tab;

pub use ardia_browsing_core::duplicates::{PageKey, same_page_key};

const OPENING_QUERY_WINDOW_MS: Millis = 10_000;

fn link_page_key(url: &str) -> PageKey<'_> {
    let (document, fragment) = url.split_once('#').unwrap_or((url, ""));
    if fragment.starts_with('/') || fragment.starts_with("!/") {
        same_page_key(url)
    } else {
        same_page_key(document)
    }
}

fn added_query(original: PageKey<'_>, landed: PageKey<'_>) -> bool {
    let [path, "", route, params] = original.parts() else {
        return false;
    };
    let [next_path, query, next_route, next_params] = landed.parts();
    query.len() > 1 && (path, route, params) == (next_path, next_route, next_params)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpeningLink {
    #[default]
    Current,
    QueryAdded([u8; 16]),
}

impl OpeningLink {
    pub fn query_added(landed: &str) -> Self {
        use sha2::Digest;
        let mut hash = sha2::Sha256::new();
        for part in link_page_key(landed).parts() {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        let digest = hash.finalize();
        let mut key = [0; 16];
        key.copy_from_slice(&digest[..16]);
        Self::QueryAdded(key)
    }

    pub fn is_current(&self) -> bool {
        *self == Self::Current
    }
}

impl Tab {
    pub fn matches_open_link(&self, url: &str) -> bool {
        self.matches_link_target(url, false)
    }

    pub fn matches_link_target(&self, url: &str, rewritten: bool) -> bool {
        let current = self.live.navigation.as_deref().unwrap_or(&self.url);
        if rewritten {
            return current == url;
        }
        let requested = link_page_key(url);
        let shown = link_page_key(current);
        shown == requested
            || (!self.opening_link.is_current()
                && added_query(requested, shown)
                && self.opening_link == OpeningLink::query_added(current))
    }

    pub(crate) fn same_link_page(&self, url: &str) -> bool {
        link_page_key(&self.url) == link_page_key(url)
    }

    pub fn replace_synced_url(&mut self, url: &str) {
        if !self.same_link_page(url) {
            self.opening_link = OpeningLink::Current;
            self.live.opening_started_at = None;
        }
        self.live.navigation = None;
        url.clone_into(&mut self.url);
    }

    pub(crate) fn copy_link_from(&mut self, from: &Tab) {
        self.url.clone_from(&from.url);
        self.opening_link = from.opening_link;
    }

    pub(crate) fn has_same_link(&self, other: &Tab) -> bool {
        self.url == other.url && self.opening_link == other.opening_link
    }

    pub(crate) fn start_link_navigation(&mut self, url: &str, now: Millis) {
        self.live.opening_started_at = self.url.is_empty().then_some(now);
        if !self.same_link_page(url) {
            self.opening_link = OpeningLink::Current;
        }
        if self.url.is_empty() {
            self.url = url.to_owned();
        }
    }

    pub(crate) fn note_link_navigation(&mut self, update: &PageUpdate, now: Millis) {
        if self.live.opening_started_at.is_some()
            && (update.requested.is_some() || update.can_go_back == Some(true))
        {
            self.live.opening_started_at = None;
        }
        if self.opening_link.is_current() && self.live.opening_started_at.is_none() {
            return;
        }
        let Some(next) = update.url.as_deref().filter(|url| *url != self.url) else {
            return;
        };
        if !self.same_link_page(next) {
            let added = self.live.opening_started_at.take().is_some_and(|start| {
                (0..=OPENING_QUERY_WINDOW_MS).contains(&now.saturating_sub(start))
                    && added_query(link_page_key(&self.url), link_page_key(next))
            });
            self.opening_link = if added {
                OpeningLink::query_added(next)
            } else {
                OpeningLink::Current
            };
        }
    }
}

pub fn duplicate_tab_ids(state: &BrowserState, window: &str) -> Vec<TabId> {
    let tabs = state.view_tabs(window, None);
    let open = crate::tab_use::KeptOpen::of(state);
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
                held: pinned || state.split_of(tab.id.as_str()).is_some() || open.in_use(&tab.id),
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
    fn opening_links_keep_their_fragment_route_and_rewrites_keep_the_exact_path() {
        let url = "https://docs.test/p#/view";
        let (store, _, ids) = store_with(&[url, "https://docs.test/p"]);
        let mut tab = (*store.snapshot().tabs[&ids[0]]).clone();
        let landed = "https://docs.test/p?mode=full#/view";
        tab.note_link_navigation(
            &PageUpdate {
                url: Some(landed.into()),
                ..Default::default()
            },
            tab.created_at + 100,
        );
        tab.url = landed.into();
        assert!(tab.matches_open_link(url));
        assert!(!tab.matches_open_link("https://docs.test/p#/settings"));
        assert!(!tab.matches_open_link("https://docs.test/p"));
        assert!(!added_query(
            link_page_key(url),
            link_page_key("https://docs.test/p?mode=full#/settings")
        ));
        let state = store.snapshot();
        let page = &state.tabs[&ids[1]];
        assert!(page.matches_open_link("https://docs.test/p/"));
        assert!(!page.matches_link_target("https://docs.test/p/", true));
    }

    #[test]
    fn opening_links_keep_slashes_in_query_values() {
        let (store, _, ids) = store_with(&["https://a.test/page?next=/folder/"]);
        let state = store.snapshot();
        let tab = &state.tabs[&ids[0]];
        assert!(tab.matches_open_link("https://a.test/page?next=/folder/#top"));
        assert!(!tab.matches_open_link("https://a.test/page?next=/folder"));
        assert!(tab.matches_open_link("https://a.test/page/?next=/folder/"));
        let route = link_page_key("https://a.test/page#/view?next=/folder/");
        assert_ne!(
            route,
            link_page_key("https://a.test/page#/view?next=/folder")
        );
        assert!(added_query(
            route,
            link_page_key("https://a.test/page?sk=1#/view?next=/folder/")
        ));
        assert!(!added_query(
            route,
            link_page_key("https://a.test/page?sk=1#/view?next=/folder")
        ));
    }

    #[test]
    fn opening_links_survive_close_and_reopen_without_restarting_the_timer() {
        let url = "https://a.test/artifact";
        let (store, window, ids) = store_with(&[url]);
        let at = store.snapshot().tabs[&ids[0]].created_at;
        store
            .dispatch_at(
                Action::UpdatePage {
                    tab: ids[0].clone(),
                    update: PageUpdate {
                        url: Some(format!("{url}?sk=42")),
                        ..Default::default()
                    },
                },
                at + 100,
            )
            .unwrap();
        store
            .dispatch(Action::CloseTabs {
                tabs: ids,
                last_closes_window: false,
            })
            .unwrap();
        let reopened = store
            .dispatch(Action::ReopenClosed {
                window: Some(window),
            })
            .unwrap()
            .tab
            .unwrap();
        let state = store.snapshot();
        let tab = &state.tabs[&reopened];
        assert!(tab.matches_open_link(url));
        assert!(tab.live.opening_started_at.is_none());
    }

    #[test]
    fn only_a_fresh_query_addition_without_another_history_entry_matches_the_opening_link() {
        const OPEN: &str = "https://a.test/artifact/1";
        const LANDED: &str = "https://a.test/artifact/1?sk=one";
        let (store, _, ids) = store_with(&[OPEN, OPEN, OPEN, OPEN, OPEN, OPEN, LANDED]);
        let update = |i: usize, url: &str, elapsed, back| {
            let tab = &ids[i];
            let at = store.snapshot().tabs[tab].created_at + elapsed;
            store
                .dispatch_at(
                    Action::UpdatePage {
                        tab: tab.clone(),
                        update: PageUpdate {
                            url: Some(url.into()),
                            can_go_back: Some(back),
                            ..Default::default()
                        },
                    },
                    at,
                )
                .unwrap();
        };
        let matches = |i: usize, url: &str| store.snapshot().tabs[&ids[i]].matches_open_link(url);
        let pending = serde_json::to_value(store.snapshot().tabs[&ids[0]].as_ref()).unwrap();
        assert!(pending.get("openingLink").is_none());
        update(0, LANDED, 100, false);
        assert!(matches(0, OPEN));
        assert!(matches(0, LANDED));
        assert!(matches(0, &format!("{OPEN}/")));
        assert!(!matches(0, &format!("{OPEN}//")));
        assert_ne!(
            OpeningLink::query_added(&format!("{LANDED}#/inbox//")),
            OpeningLink::query_added(&format!("{LANDED}#/inbox"))
        );
        store
            .dispatch(Action::SleepTabs {
                tabs: vec![ids[0].clone()],
            })
            .unwrap();
        assert!(matches(0, OPEN));
        let saved = serde_json::to_value(store.snapshot().tabs[&ids[0]].as_ref()).unwrap();
        let restored: Tab = serde_json::from_value(saved.clone()).unwrap();
        assert!(restored.matches_open_link(OPEN));
        let mut changed = saved;
        changed["url"] = "https://a.test/other?sk=two".into();
        let restored: Tab = serde_json::from_value(changed).unwrap();
        assert!(!restored.matches_open_link("https://a.test/other"));
        let tab = ids[0].clone();
        for fragment in ["install", "next"] {
            let input = format!("{LANDED}#{fragment}");
            store
                .dispatch(Action::Navigate {
                    tab: tab.clone(),
                    input: input.clone(),
                })
                .unwrap();
            update(0, &input, 200, true);
            assert!(matches(0, OPEN));
        }
        assert!(!matches(0, "https://a.test/artifact/1?sk=two"));
        update(0, "https://a.test/artifact/1?sk=two", 200, false);
        assert!(!matches(0, OPEN));
        update(1, LANDED, OPENING_QUERY_WINDOW_MS + 1, false);
        update(2, LANDED, 100, true);
        update(3, "https://b.test/artifact/1?sk=one", 100, false);
        update(4, "https://a.test/artifact/2?sk=one", 100, false);
        update(5, "https://a.test/elsewhere", 100, false);
        update(5, LANDED, 200, false);
        for i in 1..=6 {
            assert!(!matches(i, OPEN), "tab {i}");
        }
    }

    #[test]
    fn opening_time_starts_when_a_blank_tab_first_navigates() {
        let (store, _, ids) = store_with(&[""]);
        let tab = ids[0].clone();
        let now = store.snapshot().tabs[&tab].created_at + 60_000;
        let link = "https://a.test/artifact";
        store
            .dispatch_at(
                Action::Navigate {
                    tab: tab.clone(),
                    input: link.into(),
                },
                now,
            )
            .unwrap();
        store
            .dispatch_at(
                Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        url: Some(format!("{link}?sk=one")),
                        ..Default::default()
                    },
                },
                now + 100,
            )
            .unwrap();
        assert!(store.snapshot().tabs[&tab].matches_open_link(link));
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
