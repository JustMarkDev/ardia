use crate::omnibox::url::host_of;
use crate::state::BrowserState;
use crate::tabs::Tab;
use crate::{Action, TabId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MuteState {
    Site,
    Tab,
}

fn host_muted(state: &BrowserState, tab: &Tab, host: &str) -> bool {
    let own = tab
        .is_incognito()
        .then(|| {
            state
                .private_site_mutes
                .get(&tab.window_id)
                .and_then(|hosts| hosts.get(host).copied())
        })
        .flatten();
    own.unwrap_or_else(|| state.settings.muted_sites.iter().any(|h| h == host))
}

pub fn site_muted(state: &BrowserState, tab: &Tab) -> bool {
    site_muted_at(state, tab, &tab.url)
}

pub fn site_muted_at(state: &BrowserState, tab: &Tab, url: &str) -> bool {
    let any_muted = !state.settings.muted_sites.is_empty()
        || (tab.is_incognito() && state.private_site_mutes.contains_key(&tab.window_id));
    if !any_muted || url.is_empty() {
        return false;
    }
    let host = host_of(url);
    !host.is_empty() && host_muted(state, tab, &host)
}

pub fn silenced(state: &BrowserState, tab: &Tab) -> bool {
    silenced_at(state, tab, &tab.url)
}

pub fn silenced_at(state: &BrowserState, tab: &Tab, url: &str) -> bool {
    tab.muted || site_muted_at(state, tab, url)
}

pub fn mute_state(state: &BrowserState, tab: &Tab) -> Option<MuteState> {
    if site_muted(state, tab) {
        Some(MuteState::Site)
    } else if tab.muted {
        Some(MuteState::Tab)
    } else {
        None
    }
}

pub fn mute_title(state: Option<MuteState>) -> &'static str {
    match state {
        Some(MuteState::Site) => "Unmute Site",
        Some(MuteState::Tab) => "Unmute Tab",
        None => "Mute Tab",
    }
}

pub fn site_mute_title(state: Option<MuteState>) -> &'static str {
    match state {
        Some(MuteState::Site) => "Unmute Site",
        _ => "Mute Site",
    }
}

pub fn toggle_mute(state: &BrowserState, tab: &Tab) -> Vec<Action> {
    if !site_muted(state, tab) {
        return vec![Action::SetMuted {
            tab: tab.id.clone(),
            muted: !tab.muted,
        }];
    }
    let mut actions = vec![Action::SetSiteMuted {
        tab: tab.id.clone(),
        muted: false,
    }];
    if tab.muted {
        actions.push(Action::SetMuted {
            tab: tab.id.clone(),
            muted: false,
        });
    }
    actions
}

pub fn set_silenced(state: &BrowserState, tab: &Tab, silenced: bool) -> Vec<Action> {
    if silenced {
        return if self::silenced(state, tab) {
            Vec::new()
        } else {
            vec![Action::SetMuted {
                tab: tab.id.clone(),
                muted: true,
            }]
        };
    }
    let mut actions = Vec::new();
    if site_muted(state, tab) {
        actions.push(Action::SetSiteMuted {
            tab: tab.id.clone(),
            muted: false,
        });
    }
    if tab.muted {
        actions.push(Action::SetMuted {
            tab: tab.id.clone(),
            muted: false,
        });
    }
    actions
}

pub fn toggle_site_mute(state: &BrowserState, tab: &Tab) -> Vec<Action> {
    vec![Action::SetSiteMuted {
        tab: tab.id.clone(),
        muted: !site_muted(state, tab),
    }]
}

pub fn toggle(state: &BrowserState, tab: &TabId, site: bool) -> Vec<Action> {
    match state.tab(tab.as_str()) {
        Some(tab) if site => toggle_site_mute(state, tab),
        Some(tab) => toggle_mute(state, tab),
        None => Vec::new(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineMute(Option<bool>);

impl Default for EngineMute {
    fn default() -> Self {
        Self::FRESH_PAGE
    }
}

impl EngineMute {
    pub const FRESH_PAGE: Self = Self(Some(false));

    pub fn to_send(self, silenced: bool) -> Option<bool> {
        (self.0 != Some(silenced)).then_some(silenced)
    }

    pub fn sent(&mut self, muted: bool) {
        self.0 = Some(muted);
    }

    pub fn reported(&mut self, engine_muted: bool) -> bool {
        let known = *self;
        if !engine_muted {
            self.0 = Some(false);
        }
        *self != known
    }

    pub fn forget(&mut self) {
        self.0 = None;
    }
}

#[cfg(any(test, kani))]
pub(crate) mod engine_mute_model;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::NewTab;
    use crate::ids::IdGen;
    use crate::store::BrowserStore;
    use crate::windows::WindowKind;

    fn tab_in(kind: WindowKind, url: &str) -> (BrowserStore, TabId) {
        let store = BrowserStore::in_memory(BrowserState::default(), IdGen::with_launch("m"));
        store
            .dispatch(Action::OpenWindow {
                kind,
                profile: None,
                url: None,
                frame: None,
            })
            .ok();
        let window = store
            .read(|state| state.windows.keys().next().cloned())
            .expect("a window");
        let tab = store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(url.to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a new tab");
        (store, tab)
    }

    fn run(store: &BrowserStore, actions: Vec<Action>) {
        for action in actions {
            store.dispatch(action).expect("the action applies");
        }
    }

    fn state_of(store: &BrowserStore, tab: &TabId) -> (Option<MuteState>, bool, bool) {
        store.read(|s| {
            let t = s.tab(tab.as_str()).expect("the tab");
            (mute_state(s, t), silenced(s, t), t.muted)
        })
    }

    #[test]
    fn muting_a_site_silences_its_tabs_without_muting_the_tab_itself() {
        let (store, tab) = tab_in(WindowKind::Main, "https://www.music.test/a");
        run(&store, store.read(|s| toggle(s, &tab, true)));
        assert_eq!(state_of(&store, &tab), (Some(MuteState::Site), true, false));
        assert_eq!(
            store.read(|s| s.settings.muted_sites.clone()),
            vec!["music.test".to_owned()]
        );
        assert_eq!(mute_title(Some(MuteState::Site)), "Unmute Site");
        run(&store, store.read(|s| toggle(s, &tab, false)));
        assert_eq!(state_of(&store, &tab), (None, false, false));
        assert!(store.read(|s| s.settings.muted_sites.is_empty()));
    }

    #[test]
    fn unmuting_a_site_muted_tab_also_clears_its_own_mute() {
        let (store, tab) = tab_in(WindowKind::Main, "https://music.test/");
        run(&store, store.read(|s| toggle(s, &tab, false)));
        assert_eq!(state_of(&store, &tab), (Some(MuteState::Tab), true, true));
        run(&store, store.read(|s| toggle(s, &tab, true)));
        assert_eq!(state_of(&store, &tab).0, Some(MuteState::Site));
        run(&store, store.read(|s| toggle(s, &tab, false)));
        assert_eq!(state_of(&store, &tab), (None, false, false));
    }

    #[test]
    fn silencing_twice_or_unsilencing_twice_never_flips_back() {
        let (store, tab) = tab_in(WindowKind::Main, "https://music.test/");
        let set = |on: bool| store.read(|s| set_silenced(s, s.tab(tab.as_str()).unwrap(), on));
        let first = set(true);
        run(&store, first.clone());
        run(&store, first);
        assert_eq!(state_of(&store, &tab), (Some(MuteState::Tab), true, true));
        assert!(set(true).is_empty(), "already silenced asks for nothing");
        run(&store, store.read(|s| toggle(s, &tab, true)));
        let clear = set(false);
        run(&store, clear.clone());
        run(&store, clear);
        assert_eq!(state_of(&store, &tab), (None, false, false));
        assert!(set(false).is_empty(), "already audible asks for nothing");
    }

    fn relaunched(store: &BrowserStore, launch: &str) -> BrowserStore {
        let doc = store
            .read(|s| s.to_session_value())
            .as_object()
            .expect("a session object")
            .clone();
        let (session, _) = crate::persistence::session::session_from_doc(
            doc,
            crate::persistence::session::LoadOptions::default(),
        );
        BrowserStore::in_memory(
            BrowserState::from_session(session, crate::store::now_ms()),
            IdGen::with_launch(launch),
        )
    }

    #[test]
    fn tab_and_site_mutes_survive_a_relaunch_and_stay_independent() {
        let (store, loud) = tab_in(WindowKind::Main, "https://www.music.test/a");
        let window = store.read(|s| s.tab(loud.as_str()).unwrap().window_id.clone());
        let quiet = store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://talk.test/".to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a new tab");
        run(&store, store.read(|s| toggle(s, &loud, true)));
        run(&store, store.read(|s| toggle(s, &quiet, false)));

        let store = relaunched(&store, "first");
        assert_eq!(
            state_of(&store, &loud),
            (Some(MuteState::Site), true, false)
        );
        assert_eq!(state_of(&store, &quiet), (Some(MuteState::Tab), true, true));
        let fresh = store
            .dispatch(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://music.test/b".to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a new tab");
        assert_eq!(
            state_of(&store, &fresh),
            (Some(MuteState::Site), true, false)
        );

        run(
            &store,
            vec![Action::UpdatePage {
                tab: quiet.clone(),
                update: crate::actions::PageUpdate {
                    url: Some("https://music.test/c".to_owned()),
                    ..Default::default()
                },
            }],
        );
        assert_eq!(
            state_of(&store, &quiet),
            (Some(MuteState::Site), true, true)
        );
        run(&store, store.read(|s| toggle(s, &loud, true)));
        assert_eq!(state_of(&store, &loud), (None, false, false));
        assert_eq!(state_of(&store, &quiet), (Some(MuteState::Tab), true, true));

        run(
            &store,
            vec![Action::CloseTabs {
                tabs: vec![quiet],
                last_closes_window: false,
            }],
        );
        let store = relaunched(&store, "second");
        run(
            &store,
            vec![Action::ReopenClosed {
                window: Some(window),
            }],
        );
        let reopened = store.read(|s| {
            s.tabs
                .values()
                .find(|t| t.url == "https://music.test/c")
                .map(|t| (t.id.clone(), t.muted))
        });
        assert!(matches!(reopened, Some((_, true))), "{reopened:?}");
        assert!(reopened.is_some_and(|(id, _)| id != fresh));
        assert!(store.read(|s| {
            s.tab(fresh.as_str())
                .is_some_and(|t| t.url == "https://music.test/b")
        }));
        assert!(store.read(|s| s.settings.muted_sites.is_empty()));
    }

    #[test]
    fn closed_pinned_tabs_and_top_apps_keep_their_mutes_across_a_relaunch() {
        let (store, row) = tab_in(WindowKind::Main, "https://row.test/");
        let window = store.read(|s| s.tab(row.as_str()).unwrap().window_id.clone());
        let tile = store
            .dispatch(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some("https://www.tile.test/".to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a tab")
            .tab
            .expect("a new tab");
        run(&store, store.read(|s| toggle(s, &row, false)));
        run(&store, store.read(|s| toggle(s, &tile, true)));
        run(
            &store,
            vec![
                Action::SetPin {
                    tab: row.clone(),
                    pin: Some(crate::model::TabPin::Row),
                },
                Action::SetPin {
                    tab: tile.clone(),
                    pin: Some(crate::model::TabPin::TILE),
                },
                Action::CloseTabs {
                    tabs: vec![row.clone(), tile.clone()],
                    last_closes_window: false,
                },
            ],
        );
        let store = relaunched(&store, "again");
        assert!(store.read(|s| s.tab(row.as_str()).is_some_and(|t| t.is_unloaded())));
        assert_eq!(state_of(&store, &row), (Some(MuteState::Tab), true, true));
        assert_eq!(
            state_of(&store, &tile),
            (Some(MuteState::Site), true, false)
        );
    }

    #[test]
    fn private_windows_keep_their_site_mutes_to_themselves() {
        let (store, tab) = tab_in(WindowKind::Incognito, "https://music.test/");
        run(&store, store.read(|s| toggle(s, &tab, true)));
        assert_eq!(state_of(&store, &tab), (Some(MuteState::Site), true, false));
        assert!(store.read(|s| s.settings.muted_sites.is_empty()));
    }

    fn walk(world: engine_mute_model::World, depth: usize, aloud: &mut bool) {
        world.check_settles();
        *aloud |= world.plays_aloud_while_held();
        if depth == 0 {
            return;
        }
        for step in engine_mute_model::STEPS {
            let mut next = world;
            next.step(step);
            walk(next, depth - 1, aloud);
        }
    }

    #[test]
    fn every_six_step_mix_of_mutes_wakes_lost_reports_and_resyncs_settles_on_ardias_mute() {
        for wanted in [false, true] {
            let mut aloud = false;
            walk(engine_mute_model::World::fresh(wanted, true), 6, &mut aloud);
            assert!(
                !aloud,
                "a page that keeps Ardia's mute never plays a held tab aloud"
            );
            let mut aloud = false;
            walk(
                engine_mute_model::World::fresh(wanted, false),
                6,
                &mut aloud,
            );
            assert!(
                aloud,
                "a page that drops an untagged mute on reload plays aloud until its report lands"
            );
        }
    }

    #[test]
    fn an_unmute_report_or_a_repeated_ask_makes_the_next_reconcile_send_again() {
        let mut mirror = EngineMute::FRESH_PAGE;
        assert_eq!(mirror.to_send(false), None);
        assert_eq!(mirror.to_send(true), Some(true));
        mirror.sent(true);
        assert_eq!(mirror.to_send(true), None);
        assert!(!mirror.reported(true));
        assert!(mirror.reported(false));
        assert_eq!(mirror.to_send(true), Some(true));
        mirror.sent(true);
        mirror.forget();
        assert_eq!(mirror.to_send(true), Some(true));
        assert_eq!(mirror.to_send(false), Some(false));
        assert!(!mirror.reported(true));
        assert_eq!(mirror.to_send(true), Some(true));
    }
}
