use std::collections::HashMap;
use std::time::{Duration, Instant};

use ardia_engine::{EngineTabId, TabInfo};
use ardia_state::actions::Action;
use ardia_state::actions::PageUpdate;
use ardia_state::settings::{NewTabLinksOpenIn, PeekModifier, SwitchToExistingTab};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, ContainerId, ProfileId, TabId, WindowId};
use ardia_telemetry::Consent;
use ardia_ui::{HostCommand, UiHost};

use crate::coordinator::AppCoordinator;
use crate::events_pump::{LinkSpace, PendingLink};
use crate::peek_links::{KEY_SHIFT, MouseUp};

pub const CLICK_LIFETIME: Duration = Duration::from_secs(2);

pub(crate) struct StrayRewrite {
    original: String,
    target: String,
    consent: Option<Consent>,
}

impl AppCoordinator {
    fn with_stray_rewrites<R>(
        &self,
        run: impl FnOnce(&mut HashMap<EngineTabId, StrayRewrite>) -> R,
    ) -> R {
        run(&mut self.bridge.lock().stray_rewrites)
    }

    pub(crate) fn forget_stray_rewrite(&self, tab: EngineTabId) {
        self.with_stray_rewrites(|rewrites| rewrites.remove(&tab));
    }

    fn keep_clicked_container(&self, tab: &TabId, container: Option<&ContainerId>) {
        let listed = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .and_then(|listed| listed.container_id.clone());
        if listed.as_ref() == container {
            return;
        }
        if let Err(problem) = self.store().dispatch(Action::MoveTabToContainer {
            tab: tab.clone(),
            container: container.cloned(),
        }) {
            log::warn!("{tab} can't keep the container its link was clicked in: {problem}");
        }
    }
}

struct PageLink<'a> {
    window: &'a WindowId,
    opener: Option<&'a TabId>,
    profile: Option<&'a ProfileId>,
    disposition: &'a str,
    url: &'a str,
    rewrite: Option<&'a str>,
    late: Option<(&'a TabInfo, u64)>,
    container: Option<&'a ContainerId>,
}

#[derive(Clone)]
pub(crate) struct ClickedLink {
    pub(crate) window: WindowId,
    pub(crate) opener: Option<TabId>,
    pub(crate) profile: Option<ProfileId>,
    pub(crate) opener_is_current: bool,
    pub(crate) disposition: String,
    pub(crate) page_route: Option<LinkRoute>,
    pub(crate) original: String,
    pub(crate) rewrite: Option<String>,
    pub(crate) mouse_seq: u64,
    pub(crate) peek: Option<TabId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkRoute {
    Tab,
    TryExisting,
    Peek,
    LittleArdia,
    InPlace,
}

fn refreshed_after_launch(
    first: TabInfo,
    mut link: ClickedLink,
    fresh: TabInfo,
) -> (TabInfo, ClickedLink) {
    if crate::events_pump::is_blank_link(&fresh.url) {
        return (first, link);
    }
    let url = match &link.rewrite {
        Some(target) => target.clone(),
        None => {
            link.original = fresh.url.clone();
            fresh.url.clone()
        }
    };
    (TabInfo { url, ..fresh }, link)
}

pub fn click_keys(mouse: &MouseUp, now: Instant, test_hooks: bool) -> Option<u8> {
    let fresh = mouse
        .at
        .is_some_and(|at| now.saturating_duration_since(at) <= CLICK_LIFETIME)
        && !mouse.pressed_since;
    if fresh {
        Some(mouse.keys)
    } else {
        test_hooks.then_some(0)
    }
}

fn web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

fn host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    (!host.is_empty()).then_some(host)
}

pub fn leaves_site(url: &str, page_url: &str) -> bool {
    host(url).is_some_and(|to| Some(to) != host(page_url))
}

pub fn route(
    state: &BrowserState,
    window: &WindowId,
    opener: Option<&TabId>,
    url: &str,
    disposition: &str,
    keys: Option<u8>,
) -> LinkRoute {
    let Some(w) = state.window(window.as_str()) else {
        return LinkRoute::Tab;
    };
    let Some(source) = opener.and_then(|id| state.tab(id.as_str())) else {
        return LinkRoute::Tab;
    };
    if source.window_id != w.id || !web(url) {
        return LinkRoute::Tab;
    }
    let plain = disposition == "foreground_tab" && keys == Some(0);
    if w.kind == WindowKind::LittleArdia {
        return if plain && state.settings.little_ardia_opens_new_tab_links {
            LinkRoute::InPlace
        } else {
            LinkRoute::Tab
        };
    }
    if !w.kind.shows_sidebar() || source.live.peek {
        return LinkRoute::Tab;
    }
    let tab_route = if plain && state.settings.switch_to_existing_tab != SwitchToExistingTab::Off {
        LinkRoute::TryExisting
    } else {
        LinkRoute::Tab
    };
    if w.kind == WindowKind::Incognito {
        return tab_route;
    }
    match disposition {
        "window" => {
            let shifted = matches!(keys, Some(KEY_SHIFT) | Some(0));
            if shifted && state.settings.peek_modifier == PeekModifier::Shift {
                LinkRoute::Peek
            } else {
                LinkRoute::Tab
            }
        }
        _ if plain => {
            if crate::peek_links::peeks_other_sites(state, &source.id)
                && leaves_site(url, &source.url)
            {
                return LinkRoute::Peek;
            }
            match state.settings.new_tab_links_open_in {
                NewTabLinksOpenIn::Peek => LinkRoute::Peek,
                NewTabLinksOpenIn::LittleArdia => LinkRoute::LittleArdia,
                NewTabLinksOpenIn::Tab => tab_route,
            }
        }
        _ => LinkRoute::Tab,
    }
}

impl AppCoordinator {
    pub(crate) fn route_page_link(
        &self,
        engine_tab: EngineTabId,
        window: &WindowId,
        opener: Option<(&TabId, Option<&ContainerId>)>,
        disposition: &str,
        url: &str,
        rewrite: Option<&str>,
    ) -> bool {
        let Some((opener, container)) = opener else {
            return false;
        };
        let opener = Some(opener);
        let route = self.page_link_route(engine_tab, window, opener, disposition, url);
        let link = PageLink {
            window,
            opener,
            profile: None,
            disposition,
            url,
            rewrite,
            late: None,
            container,
        };
        self.open_page_link_route(engine_tab, route, link)
    }

    pub(crate) fn page_link_route(
        &self,
        engine_tab: EngineTabId,
        window: &WindowId,
        opener: Option<&TabId>,
        disposition: &str,
        url: &str,
    ) -> LinkRoute {
        let keys = click_keys(
            &crate::peek_links::last_mouse_up(),
            self.clock_now(),
            crate::peek_links::peek_test_hooks(),
        )
        .filter(|_| self.opened_by_click(engine_tab, disposition));
        if opener.is_none() {
            return LinkRoute::Tab;
        }
        route(
            &self.store().snapshot(),
            window,
            opener,
            url,
            disposition,
            keys,
        )
    }

    fn open_page_link_route(
        &self,
        engine_tab: EngineTabId,
        route: LinkRoute,
        link: PageLink<'_>,
    ) -> bool {
        let PageLink {
            window,
            opener,
            profile,
            disposition,
            url,
            rewrite,
            late,
            container,
        } = link;
        let state = self.store().snapshot();
        let Some(opener) = opener else {
            return false;
        };
        match route {
            LinkRoute::Tab => false,
            LinkRoute::TryExisting => {
                let Some(source) = state.tab(opener.as_str()) else {
                    return false;
                };
                let profile = profile.unwrap_or(&source.profile_id);
                if profile != &source.profile_id {
                    return false;
                }
                let Some(target) = crate::links::existing_tab(
                    &state,
                    window,
                    profile,
                    rewrite.unwrap_or(url),
                    container,
                    Some(opener),
                    crate::links::LinkOptions {
                        rewritten: rewrite.is_some(),
                        ..Default::default()
                    },
                ) else {
                    return false;
                };
                let Some(engine) = self.engine() else {
                    return false;
                };
                self.bridge.lock().closing_tabs.insert(engine_tab);
                if let Err(problem) = engine.close_now(engine_tab)
                    && !problem.is_gone()
                {
                    self.bridge.lock().closing_tabs.remove(&engine_tab);
                    log::warn!(
                        "{engine_tab} couldn't close before switching to an existing tab: {problem}"
                    );
                    return false;
                }
                if late.is_none_or(|(_, seq)| crate::peek_links::last_mouse_up().seq == seq) {
                    crate::peek_links::spend_mouse_up();
                }
                if !self.activate_link_tab(target) {
                    log::warn!("The matching tab disappeared while closing {engine_tab}");
                    self.dispatch_quietly(Action::NewTab {
                        window: window.clone(),
                        tab: ardia_state::NewTab {
                            url: Some(rewrite.unwrap_or(url).to_owned()),
                            profile: Some(profile.clone()),
                            container: container.cloned(),
                            opener: Some(opener.clone()),
                            by_page: true,
                            ..Default::default()
                        },
                    });
                }
                true
            }
            LinkRoute::Peek => {
                let opened = self.store().dispatch(Action::OpenPeek {
                    window: window.clone(),
                    url: url.to_owned(),
                    source: Some(opener.clone()),
                });
                match opened.ok().and_then(|outcome| outcome.tab) {
                    Some(peek) => {
                        log::info!("a {disposition} link from {opener} opens in a peek");
                        self.bridge.lock().set_link_peek(&peek, Instant::now());
                        if disposition == "window" {
                            ardia_telemetry::counts::count("shift_click_window_peeks");
                        }
                        if late.is_none_or(|(_, seq)| crate::peek_links::last_mouse_up().seq == seq)
                        {
                            crate::peek_links::spend_mouse_up();
                        }
                        if late.is_some() {
                            self.keep_clicked_container(&peek, container);
                        }
                        self.bind_tab(&peek, engine_tab, window);
                        self.note_page_made_tab(&peek, ardia_state::model::PageEngine::Chromium);
                        self.arrived_on_first_page(&peek, url);
                        if let Some((info, _)) = late {
                            self.dispatch_quietly(Action::UpdatePage {
                                tab: peek,
                                update: PageUpdate {
                                    title: (rewrite.is_none() && !info.title.is_empty())
                                        .then(|| info.title.clone()),
                                    loading: Some(rewrite.is_some() || info.loading),
                                    ..PageUpdate::default()
                                },
                            });
                        }
                        true
                    }
                    None => false,
                }
            }
            LinkRoute::InPlace => {
                log::info!("Little Ardia opens a new-tab link from {opener} in place");
                self.bridge.lock().closing_tabs.insert(engine_tab);
                if let Some(engine) = self.engine() {
                    let _ = engine.close_now(engine_tab);
                }
                match rewrite {
                    Some(target) => {
                        ardia_telemetry::counts::count("little_ardia_link_rewrites_kept");
                        crate::control_decide::passing_gate(|| {
                            self.send(HostCommand::Navigate(
                                window.clone(),
                                opener.clone(),
                                target.to_owned(),
                            ))
                        });
                    }
                    None => self.send(HostCommand::Navigate(
                        window.clone(),
                        opener.clone(),
                        url.to_owned(),
                    )),
                }
                true
            }
            LinkRoute::LittleArdia => {
                let profile = profile
                    .cloned()
                    .or_else(|| state.tab(opener.as_str()).map(|t| t.profile_id.clone()));
                let opened = self.store().dispatch(Action::OpenWindow {
                    kind: WindowKind::LittleArdia,
                    profile,
                    url: None,
                    frame: None,
                });
                let Some((little, Some(placeholder))) = opened
                    .ok()
                    .and_then(|outcome| outcome.window.map(|w| (w, outcome.tab)))
                else {
                    return false;
                };
                log::info!("a new-tab link from {opener} opens in Little Ardia");
                match late {
                    Some(_) => self.keep_clicked_container(&placeholder, container),
                    None => self.give_opener_container(&placeholder, Some(opener)),
                }
                {
                    let mut bridge = self.bridge.lock();
                    bridge
                        .placeholders
                        .insert(little.clone(), placeholder.clone());
                    bridge.strays.insert(little, engine_tab);
                }
                if let Some(target) = rewrite {
                    self.with_stray_rewrites(|rewrites| {
                        rewrites.insert(
                            engine_tab,
                            StrayRewrite {
                                original: url.to_owned(),
                                target: target.to_owned(),
                                consent: ardia_telemetry::counts::consent_in_scope(),
                            },
                        )
                    });
                }
                let landing = rewrite.unwrap_or(url).to_owned();
                self.dispatch_quietly(Action::UpdatePage {
                    tab: placeholder.clone(),
                    update: PageUpdate {
                        url: Some(landing.clone()),
                        ..PageUpdate::default()
                    },
                });
                self.note_page_made_tab(&placeholder, ardia_state::model::PageEngine::Chromium);
                self.arrived_on_first_page(&placeholder, &landing);
                self.mark_dirty();
                true
            }
        }
    }
}

impl AppCoordinator {
    pub(crate) fn link_tab_gone(&self, tab: EngineTabId, window: &WindowId) -> bool {
        self.store().snapshot().window(window.as_str()).is_none()
            || self.state_tab(tab).is_some()
            || self.bridge.lock().closing_tabs.contains(&tab)
            || self
                .engine()
                .is_none_or(|engine| engine.tab_info(tab).is_err())
    }

    pub(crate) fn place_link_tab_late(
        &self,
        tab: EngineTabId,
        mut pending: PendingLink,
        info: TabInfo,
        link: ClickedLink,
    ) {
        if self.link_tab_gone(tab, &link.window) {
            return;
        }
        let Some(fresh) = self
            .engine()
            .and_then(|engine| engine.tab_info(tab).ok())
            .filter(|fresh| !fresh.closed)
        else {
            return;
        };
        let blocked = crate::events_pump::behind_if_blocked(&link.disposition, &fresh.url)
            == "background_tab";
        let (info, mut link) = refreshed_after_launch(info, link, fresh);
        let state = self.store().snapshot();
        let opener_shown = state.window(link.window.as_str()).is_some_and(|window| {
            link.opener.as_ref().is_some_and(|opener| {
                window.active_tab() == Some(opener)
                    && state.tab(opener.as_str()).is_some_and(|tab| {
                        tab.window_id == link.window
                            && tab.profile_id == window.profile_id
                            && link.profile.as_ref() == Some(&tab.profile_id)
                    })
            })
        });
        if !opener_shown && link.page_route == Some(LinkRoute::TryExisting) {
            link.page_route = None;
        }
        if !opener_shown && link.page_route == Some(LinkRoute::Peek) {
            link.disposition = "background_tab".to_owned();
            link.page_route = None;
            link.opener = None;
            pending.profile = pending.profile.or_else(|| link.profile.clone());
        }
        let newer_peek = link.page_route == Some(LinkRoute::Peek)
            && state
                .window(link.window.as_str())
                .and_then(|window| window.chrome.peek.as_ref())
                .is_some_and(|peek| Some(&peek.tab_id) != link.peek.as_ref());
        if blocked || newer_peek {
            link.disposition = "background_tab".to_owned();
            link.page_route = None;
        }
        if let Some(profile) = &pending.profile
            && !state.profiles.contains_key(profile)
        {
            self.bridge.lock().closing_tabs.insert(tab);
            if let Some(engine) = self.engine() {
                let _ = engine.close_now(tab);
            }
            return;
        }
        self.place_link_tab(tab, pending, info, link, true);
    }

    pub(crate) fn place_link_tab(
        &self,
        tab: EngineTabId,
        pending: PendingLink,
        info: TabInfo,
        link: ClickedLink,
        late: bool,
    ) {
        let page_link = PageLink {
            window: &link.window,
            opener: link.opener.as_ref(),
            profile: link.profile.as_ref(),
            disposition: &link.disposition,
            url: &link.original,
            rewrite: link.rewrite.as_deref(),
            late: late.then_some((&info, link.mouse_seq)),
            container: pending.container.as_ref(),
        };
        if let Some(route) = link.page_route
            && self.open_page_link_route(tab, route, page_link)
        {
            if let Some(target) = &link.rewrite
                && let Some(routed) = self.state_tab(tab)
                && let Some(engine) = self.engine()
            {
                crate::control_events::skip_commit_of(&routed, &link.original);
                let target = ardia_state::omnibox::url::to_engine_url(target);
                let _ = engine.load_url(tab, &target, false);
            }
            return;
        }
        if !link.opener_is_current && pending.profile.is_some() {
            ardia_telemetry::counts::count("page_tabs_kept_in_their_space");
        }
        let space = LinkSpace {
            profile: pending.profile,
            container: pending.container,
        };
        let ClickedLink {
            window,
            opener,
            disposition,
            original,
            rewrite,
            ..
        } = link;
        let Some(created) = self.list_engine_tab(
            &window,
            space,
            opener,
            &disposition,
            Some(original.clone()),
            true,
        ) else {
            log::warn!("{tab} couldn't be listed in {window}");
            return;
        };
        if let Some(target) = &rewrite
            && let Some(engine) = self.engine()
        {
            let target = ardia_state::omnibox::url::to_engine_url(target);
            let _ = engine.load_url(tab, &target, false);
        }
        if rewrite.is_some() {
            crate::control_events::skip_commit_of(&created, &original);
        }
        self.bind_listed_tab(&created, tab, &window, info);
    }

    pub(crate) fn apply_stray_rewrite(&self, stray: EngineTabId, bound: Option<&TabId>) {
        let Some(rewrite) = self.with_stray_rewrites(|rewrites| rewrites.remove(&stray)) else {
            return;
        };
        let Some(bound) = bound else {
            return;
        };
        crate::control_events::skip_commit_of(bound, &rewrite.original);
        if let Some(engine) = self.engine()
            && engine
                .load_url(
                    stray,
                    &ardia_state::omnibox::url::to_engine_url(&rewrite.target),
                    false,
                )
                .is_ok()
        {
            ardia_telemetry::counts::add_for(
                rewrite.consent.as_ref(),
                "little_ardia_link_rewrites_kept",
                1,
            );
        }
    }
}

#[cfg(test)]
#[path = "new_tab_links_routes.rs"]
mod route_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::actions::Action;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::settings::SettingsPatch;

    fn act(state: &mut BrowserState, ids: &IdGen, action: Action) -> ardia_state::Outcome {
        state.apply(action, 2, ids).expect("action")
    }

    fn setting(state: &mut BrowserState, ids: &IdGen, key: &str, value: &str) {
        act(
            state,
            ids,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set(key, value),
                from_sync: false,
            },
        );
    }

    fn browser(kind: WindowKind) -> (BrowserState, IdGen, WindowId, TabId) {
        let ids = IdGen::with_launch("links");
        let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1);
        act(
            &mut state,
            &ids,
            Action::OpenWindow {
                kind,
                profile: None,
                url: Some("https://a.example/page".into()),
                frame: None,
            },
        );
        let window = state
            .window_order
            .iter()
            .find(|w| state.window(w.as_str()).is_some_and(|w| w.kind == kind))
            .cloned()
            .expect("window");
        let tab = state.active_tab(window.as_str()).expect("tab").id.clone();
        (state, ids, window, tab)
    }

    #[test]
    fn plain_clicks_on_new_tab_links_follow_the_setting() {
        let (mut state, ids, window, tab) = browser(WindowKind::Main);
        let go = |s: &BrowserState, keys| {
            route(
                s,
                &window,
                Some(&tab),
                "https://b.example/",
                "foreground_tab",
                keys,
            )
        };
        assert_eq!(go(&state, Some(0)), LinkRoute::Peek);
        setting(&mut state, &ids, "switchToExistingTab", "everywhere");
        assert_eq!(go(&state, Some(0)), LinkRoute::Peek);
        assert_eq!(
            go(&state, Some(KEY_SHIFT | crate::peek_links::KEY_COMMAND)),
            LinkRoute::Tab
        );
        assert_eq!(go(&state, None), LinkRoute::Tab);
        setting(&mut state, &ids, "newTabLinksOpenIn", "littleArdia");
        assert_eq!(go(&state, Some(0)), LinkRoute::LittleArdia);
        setting(&mut state, &ids, "newTabLinksOpenIn", "tab");
        setting(&mut state, &ids, "switchToExistingTab", "off");
        assert_eq!(go(&state, Some(0)), LinkRoute::Tab);
        setting(&mut state, &ids, "switchToExistingTab", "sameWindow");
        assert_eq!(go(&state, Some(0)), LinkRoute::TryExisting);
        assert_eq!(
            go(&state, Some(crate::peek_links::KEY_COMMAND)),
            LinkRoute::Tab
        );
        assert_eq!(go(&state, None), LinkRoute::Tab);
        assert_eq!(
            route(
                &state,
                &window,
                Some(&tab),
                "file:///x",
                "foreground_tab",
                Some(0)
            ),
            LinkRoute::Tab
        );
        assert_eq!(
            route(
                &state,
                &window,
                Some(&tab),
                "https://b.example/",
                "background_tab",
                Some(0)
            ),
            LinkRoute::Tab
        );
    }

    #[test]
    fn only_plain_foreground_links_try_to_reuse_a_private_tab() {
        let (mut state, ids, window, tab) = browser(WindowKind::Incognito);
        let go = |s: &BrowserState, disposition, keys| {
            route(
                s,
                &window,
                Some(&tab),
                "https://b.example/",
                disposition,
                keys,
            )
        };
        assert_eq!(go(&state, "foreground_tab", Some(0)), LinkRoute::Tab);
        setting(&mut state, &ids, "switchToExistingTab", "everywhere");
        assert_eq!(
            go(&state, "foreground_tab", Some(0)),
            LinkRoute::TryExisting
        );
        assert_eq!(
            go(&state, "foreground_tab", Some(KEY_SHIFT)),
            LinkRoute::Tab
        );
        assert_eq!(go(&state, "background_tab", Some(0)), LinkRoute::Tab);
        assert_eq!(go(&state, "popup", Some(0)), LinkRoute::Tab);
    }

    #[test]
    fn shift_click_windows_fall_back_to_peek_with_the_shift_modifier() {
        let (mut state, ids, window, tab) = browser(WindowKind::Main);
        let go = |s: &BrowserState| {
            route(
                s,
                &window,
                Some(&tab),
                "https://b.example/",
                "window",
                Some(KEY_SHIFT),
            )
        };
        assert_eq!(go(&state), LinkRoute::Peek);
        setting(&mut state, &ids, "peekModifier", "alt");
        assert_eq!(go(&state), LinkRoute::Tab);
        assert_eq!(
            route(
                &state,
                &window,
                Some(&tab),
                "https://b.example/",
                "popup",
                Some(KEY_SHIFT)
            ),
            LinkRoute::Tab
        );
    }

    #[test]
    fn little_ardia_opens_new_tab_links_in_place_when_asked() {
        let (mut state, ids, window, tab) = browser(WindowKind::LittleArdia);
        let go = |s: &BrowserState| {
            route(
                s,
                &window,
                Some(&tab),
                "https://b.example/",
                "foreground_tab",
                Some(0),
            )
        };
        assert_eq!(go(&state), LinkRoute::InPlace);
        act(
            &mut state,
            &ids,
            Action::UpdateSettings {
                patch: SettingsPatch::new().set("littleArdiaOpensNewTabLinks", false),
                from_sync: false,
            },
        );
        assert_eq!(go(&state), LinkRoute::Tab);
    }

    #[test]
    fn links_from_a_peek_stay_tabs() {
        let (mut state, ids, window, tab) = browser(WindowKind::Main);
        let peek = act(
            &mut state,
            &ids,
            Action::OpenPeek {
                window: window.clone(),
                url: "https://c.example".into(),
                source: Some(tab),
            },
        )
        .tab
        .expect("peek");
        assert_eq!(
            route(
                &state,
                &window,
                Some(&peek),
                "https://b.example/",
                "foreground_tab",
                Some(0)
            ),
            LinkRoute::Tab
        );
    }

    #[test]
    fn the_click_must_be_fresh_unless_tests_drive_it() {
        let now = Instant::now();
        let mouse = MouseUp {
            at: Some(now),
            keys: KEY_SHIFT,
            seq: 1,
            used: 0,
            pressed_since: false,
        };
        assert_eq!(click_keys(&mouse, now, false), Some(KEY_SHIFT));
        assert_eq!(
            click_keys(&mouse, now + Duration::from_secs(3), false),
            None
        );
        assert_eq!(
            click_keys(&mouse, now + Duration::from_secs(3), true),
            Some(0)
        );
        assert_eq!(click_keys(&MouseUp::default(), now, false), None);
    }

    #[test]
    fn leaving_the_site_compares_hosts() {
        assert!(leaves_site("https://b.example/x", "https://a.example/"));
        assert!(!leaves_site(
            "https://www.a.example/x",
            "https://a.example/y"
        ));
        assert!(!leaves_site("about:blank", "https://a.example/"));
    }
}
