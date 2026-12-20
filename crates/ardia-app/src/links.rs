use ardia_state::air_traffic::{LinkSource, OpenAs};
use ardia_state::omnibox::url::{AppRoute, app_url_route, to_app_url};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, GroupId, ProfileId, TabId, WindowId};
use ardia_ui::settings::SettingsDestination;

mod existing;
pub(crate) use existing::{LinkOptions, LinkTab, existing_tab};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkPlan {
    NewTab {
        window: WindowId,
        profile: ProfileId,
        group: Option<GroupId>,
    },
    NewWindow {
        kind: WindowKind,
        profile: ProfileId,
    },
}

impl LinkPlan {
    pub fn profile(&self) -> &ProfileId {
        match self {
            LinkPlan::NewTab { profile, .. } | LinkPlan::NewWindow { profile, .. } => profile,
        }
    }

    pub fn is_incognito(&self) -> bool {
        match self {
            LinkPlan::NewTab { profile, .. } => profile.is_incognito(),
            LinkPlan::NewWindow { kind, profile } => {
                kind == &WindowKind::Incognito || profile.is_incognito()
            }
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct LinkOrigin {
    pub return_to: Option<crate::little_handoff::LinkReturn>,
    pub activation: ardia_engine::LinkActivation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    pub index: usize,
    pub len: usize,
    pub id: u64,
}

impl Batch {
    pub const SINGLE: Batch = Batch {
        index: 0,
        len: 1,
        id: 0,
    };
}

#[derive(Default)]
struct OpenedInBatch {
    last: std::collections::HashMap<(WindowId, ProfileId), (TabId, usize)>,
    replacements: std::collections::HashMap<WindowId, WindowId>,
}

#[derive(Clone, Default)]
pub struct BatchOpened(std::sync::Arc<parking_lot::Mutex<OpenedInBatch>>);

impl BatchOpened {
    pub fn last(&self, window: &WindowId, profile: &ProfileId) -> Option<(TabId, usize)> {
        self.0
            .lock()
            .last
            .get(&(window.clone(), profile.clone()))
            .cloned()
    }

    pub fn remember(&self, window: WindowId, profile: ProfileId, tab: TabId) {
        let mut opened = self.0.lock();
        let key = (window, profile);
        let count = opened.last.get(&key).map_or(1, |(_, n)| n + 1);
        opened.last.insert(key, (tab, count));
    }

    pub fn replaced(&self, closed: WindowId, by: WindowId) {
        self.0.lock().replacements.insert(closed, by);
    }

    pub fn replacement(&self, closed: &WindowId) -> Option<WindowId> {
        self.0.lock().replacements.get(closed).cloned()
    }
}

pub type SettledLink = Box<dyn FnOnce(&crate::AppCoordinator, &BatchOpened) + Send>;

#[derive(Default)]
pub struct BatchSlots {
    next: usize,
    len: usize,
    holds: usize,
    ready: std::collections::BTreeMap<usize, Option<SettledLink>>,
    opened: BatchOpened,
}

#[derive(Default)]
pub struct LinkBatches {
    waiting: std::collections::HashMap<u64, BatchSlots>,
    undecided: usize,
    quit_held: bool,
}

impl LinkBatches {
    pub fn arrived(&mut self) {
        self.undecided += 1;
    }

    pub fn undecided(&self) -> bool {
        self.undecided > 0
    }

    pub fn hold_quit(&mut self) -> bool {
        self.quit_held |= self.undecided();
        self.undecided()
    }

    pub fn decided(&mut self) -> bool {
        self.undecided = self.undecided.saturating_sub(1);
        self.undecided == 0 && std::mem::take(&mut self.quit_held)
    }

    pub fn settle(
        &mut self,
        batch: Batch,
        link: Option<SettledLink>,
    ) -> (Option<SettledLink>, BatchOpened) {
        if batch.len <= 1 {
            return (link, BatchOpened::default());
        }
        let slots = self.waiting.entry(batch.id).or_default();
        slots.len = batch.len;
        slots.ready.insert(batch.index, link);
        (None, slots.opened.clone())
    }

    pub fn next_due(&mut self, batch: Batch) -> Option<SettledLink> {
        let slots = self.slots(batch)?;
        let mut due = None;
        while slots.holds == 0 && due.is_none() {
            let Some(link) = slots.ready.remove(&slots.next) else {
                break;
            };
            slots.next += 1;
            due = link;
        }
        if due.is_none() && slots.holds == 0 && slots.next >= slots.len {
            self.waiting.remove(&batch.id);
        }
        due
    }

    pub fn hold(&mut self, batch: Batch) {
        self.arrived();
        if let Some(slots) = self.slots(batch) {
            slots.holds += 1;
        }
    }

    pub fn resume(&mut self, batch: Batch) -> Option<BatchOpened> {
        let slots = self.slots(batch)?;
        slots.holds = slots.holds.saturating_sub(1);
        Some(slots.opened.clone())
    }

    fn slots(&mut self, batch: Batch) -> Option<&mut BatchSlots> {
        if batch.len <= 1 {
            return None;
        }
        self.waiting.get_mut(&batch.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontIncognito {
    pub window: WindowId,
    pub profile: ProfileId,
}

pub fn front_incognito(state: &BrowserState) -> Option<FrontIncognito> {
    state
        .focus_order
        .iter()
        .filter_map(|id| state.windows.get(id))
        .find(|w| w.kind.shows_sidebar())
        .filter(|w| w.kind == WindowKind::Incognito && w.profile_id.is_incognito())
        .map(|w| FrontIncognito {
            window: w.id.clone(),
            profile: w.profile_id.clone(),
        })
}

fn is_web_link(url: &str) -> bool {
    let head = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    head.starts_with("http://") || head.starts_with("https://")
}

pub fn plan_link(
    state: &BrowserState,
    url: &str,
    source: &LinkSource,
    batch: Batch,
    front_incognito: Option<&FrontIncognito>,
) -> LinkPlan {
    let mut decision = state.route_link(url, source);
    let by_rule = matches!(
        decision.by,
        Some(ardia_state::air_traffic::RoutedBy::Rule(_))
    );
    if !by_rule
        && is_web_link(url)
        && let Some(private) = front_incognito
    {
        return LinkPlan::NewTab {
            window: private.window.clone(),
            profile: private.profile.clone(),
            group: None,
        };
    }
    if !by_rule
        && decision.open == OpenAs::LittleArdia
        && (batch.len != 1 || !ardia_state::engines::is_web_page_url(url))
    {
        decision.open = OpenAs::Tab;
    }
    match decision.by {
        Some(ardia_state::air_traffic::RoutedBy::Rule(_)) => {
            ardia_telemetry::counts::count("air_traffic_rule_links")
        }
        Some(ardia_state::air_traffic::RoutedBy::Fallback) => {
            ardia_telemetry::counts::count("air_traffic_fallback_links")
        }
        None => {}
    }
    let setting_on = state.settings.open_links_in_little_ardia;
    ardia_telemetry::counts::count(match (decision.open == OpenAs::LittleArdia, setting_on) {
        (true, true) => "external_links_little_setting_on",
        (true, false) => "external_links_little_setting_off",
        (false, true) => "external_links_tab_setting_on",
        (false, false) => "external_links_tab_setting_off",
    });
    let profile = decision.profile_id;
    match decision.open {
        OpenAs::Window => LinkPlan::NewWindow {
            kind: WindowKind::Main,
            profile,
        },
        OpenAs::LittleArdia => LinkPlan::NewWindow {
            kind: WindowKind::LittleArdia,
            profile,
        },
        OpenAs::Tab => {
            let group = decision.group_key.as_deref().and_then(|key| {
                state
                    .groups
                    .values()
                    .find(|group| group.profile_id == profile && group.pin_key() == key)
                    .filter(|group| {
                        state
                            .windows
                            .get(&group.window_id)
                            .is_some_and(|window| window.kind == WindowKind::Main)
                    })
            });
            if let Some(group) = group {
                return LinkPlan::NewTab {
                    window: group.window_id.clone(),
                    profile,
                    group: Some(group.id.clone()),
                };
            }
            match state.main_window_for(Some(&profile)) {
                Some(window) => LinkPlan::NewTab {
                    window: window.clone(),
                    profile,
                    group: None,
                },
                None => LinkPlan::NewWindow {
                    kind: WindowKind::Main,
                    profile,
                },
            }
        }
    }
}

pub fn revalidated(state: &BrowserState, plan: LinkPlan, opened: &BatchOpened) -> Option<LinkPlan> {
    let known = |profile: ProfileId| {
        if state.profile(profile.as_str()).is_some() {
            profile
        } else {
            state.last_active_profile()
        }
    };
    match plan {
        LinkPlan::NewTab {
            window, profile, ..
        } if profile.is_incognito() => {
            let still_open = state
                .windows
                .get(&window)
                .is_some_and(|w| w.kind == WindowKind::Incognito && w.profile_id == profile);
            if still_open {
                return Some(LinkPlan::NewTab {
                    window,
                    profile,
                    group: None,
                });
            }
            let original = profile.incognito_original();
            if !state.profiles.contains_key(&original) {
                return None;
            }
            let replacement = opened
                .replacement(&window)
                .and_then(|id| state.windows.get(&id))
                .filter(|w| {
                    w.kind == WindowKind::Incognito && w.profile_id.incognito_original() == original
                });
            Some(match replacement {
                Some(w) => LinkPlan::NewTab {
                    window: w.id.clone(),
                    profile: w.profile_id.clone(),
                    group: None,
                },
                None => LinkPlan::NewWindow {
                    kind: WindowKind::Incognito,
                    profile: original,
                },
            })
        }
        LinkPlan::NewTab {
            window,
            profile,
            group,
        } => {
            let profile = known(profile);
            let window_open = state
                .windows
                .get(&window)
                .is_some_and(|w| w.kind == WindowKind::Main);
            if window_open {
                let group = group.filter(|g| {
                    state
                        .groups
                        .get(g)
                        .is_some_and(|g| g.window_id == window && g.profile_id == profile)
                });
                return Some(LinkPlan::NewTab {
                    window,
                    profile,
                    group,
                });
            }
            Some(match state.main_window_for(Some(&profile)) {
                Some(window) => LinkPlan::NewTab {
                    window: window.clone(),
                    profile,
                    group: None,
                },
                None => LinkPlan::NewWindow {
                    kind: WindowKind::Main,
                    profile,
                },
            })
        }
        LinkPlan::NewWindow {
            kind: WindowKind::Incognito,
            profile,
        } => state
            .profiles
            .contains_key(&profile)
            .then_some(LinkPlan::NewWindow {
                kind: WindowKind::Incognito,
                profile,
            }),
        LinkPlan::NewWindow { kind, profile } => Some(LinkPlan::NewWindow {
            kind,
            profile: known(profile),
        }),
    }
}

pub fn runs_javascript(url: &str) -> bool {
    let trimmed = url.trim_start_matches(|c: char| c.is_whitespace() || c.is_control());
    let scheme: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .take(11)
        .collect();
    scheme.eq_ignore_ascii_case("javascript:")
}

pub fn app_link_index(
    state: &BrowserState,
    window: &WindowId,
    profile: &ProfileId,
    batch_index: usize,
) -> Option<usize> {
    if !state.settings.app_links_first {
        return None;
    }
    let w = state.window(window.as_str())?;
    let first = w
        .tab_ids
        .iter()
        .position(|id| {
            state
                .tab(id.as_str())
                .is_some_and(|t| t.profile_id == *profile)
                && !state.in_pinned_container(id.as_str())
        })
        .unwrap_or(w.tab_ids.len());
    Some((first + batch_index).min(w.tab_ids.len()))
}

const UNSAFE_RANGES: [(u32, u32); 10] = [
    (0x0000, 0x0020),
    (0x007f, 0x00a0),
    (0x00ad, 0x00ad),
    (0x1680, 0x1680),
    (0x180e, 0x180e),
    (0x2000, 0x200f),
    (0x2028, 0x202f),
    (0x205f, 0x2064),
    (0x3000, 0x3000),
    (0xfeff, 0xfeff),
];

const ENGINE_PAGES_OPENED_FROM_APPS: [&str; 2] = ["game", "version"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppLinkAction {
    NewTab,
    Settings(Option<SettingsDestination>),
}

pub fn has_unsafe_character(url: &str) -> bool {
    url.chars().any(|c| {
        let code = u32::from(c);
        UNSAFE_RANGES
            .iter()
            .any(|(low, high)| (*low..=*high).contains(&code))
    })
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

fn is_web_url(url: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| {
        starts_with_ignore_case(url, scheme)
            && url[scheme.len()..]
                .chars()
                .next()
                .is_some_and(|c| !matches!(c, '/' | '?' | '#' | '\\'))
    })
}

pub fn app_link_action(url: &str) -> Option<AppLinkAction> {
    match app_url_route(url)? {
        AppRoute::NewTab => Some(AppLinkAction::NewTab),
        AppRoute::Settings(None) => Some(AppLinkAction::Settings(None)),
        AppRoute::Settings(Some(section)) => SettingsDestination::from_section(&section, None)
            .map(|destination| AppLinkAction::Settings(Some(destination))),
        AppRoute::Page(_) | AppRoute::Engine(_) => None,
    }
}

fn admit_app_url(given: &str) -> Option<String> {
    let url = ardia_state::tabs::app_new_tab_address(to_app_url(
        &crate::sync_engine::adapters::from_legacy_url(given),
    ));
    let rest = url.strip_prefix("ardia://")?;
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if host.is_empty() {
        return None;
    }
    let admitted = match app_url_route(&url)? {
        AppRoute::Page("plugin") => rest
            .strip_prefix("plugin/")
            .is_some_and(ardia_state::plugin_pages::valid_key),
        AppRoute::Page(_) | AppRoute::NewTab => true,
        AppRoute::Settings(_) => app_link_action(&url).is_some(),
        AppRoute::Engine(_) => ENGINE_PAGES_OPENED_FROM_APPS.contains(&host),
    };
    admitted.then_some(url)
}

pub fn admit_incoming_url(given: &str) -> Option<String> {
    if given.is_empty() || has_unsafe_character(given) {
        return None;
    }
    if is_web_url(given)
        || starts_with_ignore_case(given, "file://")
        || given.eq_ignore_ascii_case("about:blank")
    {
        return Some(given.to_owned());
    }
    admit_app_url(given)
}

pub fn is_openable(url: &str) -> bool {
    let url = url.trim();
    !url.is_empty() && url.len() <= 32 * 1024 && !url.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::actions::Action;
    use ardia_state::air_traffic::AirTrafficConfig;
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use serde_json::json;

    fn state() -> BrowserState {
        BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1)
    }

    fn plan_link(state: &BrowserState, url: &str, source: &LinkSource, batch: Batch) -> LinkPlan {
        super::plan_link(state, url, source, batch, front_incognito(state).as_ref())
    }

    fn revalidated(state: &BrowserState, plan: LinkPlan) -> Option<LinkPlan> {
        super::revalidated(state, plan, &BatchOpened::default())
    }

    fn links_in_main_window(state: &mut BrowserState) {
        act(
            state,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("openLinksInLittleArdia", false),
                from_sync: false,
            },
        );
    }

    fn act(state: &mut BrowserState, action: Action) -> ardia_state::Outcome {
        state
            .apply(action, 2, &IdGen::with_launch("links"))
            .unwrap()
    }

    #[test]
    fn links_match_the_live_page_of_a_local_pin_but_not_the_opener_or_another_container() {
        let mut s = state();
        let (first, profile) = open_window(&mut s, WindowKind::Main);
        let (second, _) = open_window(&mut s, WindowKind::Main);
        let ids = IdGen::with_launch("link-pin");
        let url = "https://design.test/artifact";
        let tab = s
            .apply(
                Action::NewTab {
                    window: first.clone(),
                    tab: ardia_state::NewTab {
                        url: Some(url.into()),
                        pin: Some(ardia_state::model::TabPin::Row),
                        ..Default::default()
                    },
                },
                3,
                &ids,
            )
            .unwrap()
            .tab
            .unwrap();
        s.apply(
            Action::UpdatePage {
                tab: tab.clone(),
                update: ardia_state::actions::PageUpdate {
                    url: Some(format!("{url}?sk=42")),
                    ..Default::default()
                },
            },
            4,
            &ids,
        )
        .unwrap();
        act(
            &mut s,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new()
                    .set("switchToExistingTab", "sameWindow"),
                from_sync: false,
            },
        );
        let container = &s.profiles[&profile].containers[1].id;
        assert!(
            existing_tab(
                &s,
                &first,
                &profile,
                url,
                Some(container),
                None,
                Default::default()
            )
            .is_none()
        );
        assert!(
            existing_tab(
                &s,
                &first,
                &profile,
                url,
                None,
                Some(&tab),
                Default::default()
            )
            .is_none()
        );
        assert!(
            existing_tab(
                &s,
                &first,
                &profile,
                url,
                None,
                None,
                LinkOptions {
                    group: Some(GroupId::new("another")),
                    ..Default::default()
                }
            )
            .is_none()
        );
        let link = format!("{url}#intro");
        let rewritten = LinkOptions {
            rewritten: true,
            ..Default::default()
        };
        assert!(existing_tab(&s, &second, &profile, &link, None, None, rewritten).is_none());
        let local =
            existing_tab(&s, &second, &profile, &link, None, None, Default::default()).unwrap();
        let mut grouped = local.clone();
        grouped.group = Some(GroupId::new("other"));
        assert!(!local.same_delivery(&grouped));
        let exact = existing_tab(
            &s,
            &second,
            &profile,
            &format!("{url}?sk=42"),
            None,
            None,
            LinkOptions {
                rewritten: true,
                ..Default::default()
            },
        )
        .unwrap();
        let ordinary = existing_tab(
            &s,
            &second,
            &profile,
            exact.url.as_str(),
            None,
            None,
            Default::default(),
        )
        .unwrap();
        assert!(!exact.same_delivery(&ordinary));
        assert_eq!(local.window, second);
        assert_ne!(local.tab, tab);
        let input = local.anchor(&s.tabs[&local.page]).unwrap();
        let page = local.page;
        assert_eq!(page, tab);
        assert_eq!(input, format!("{url}?sk=42#intro"));
        act(&mut s, Action::ActivateTab { tab: local.tab });
        act(
            &mut s,
            Action::Navigate {
                tab: page,
                input: input.clone(),
            },
        );
        let active = s.active_tab(second.as_str()).unwrap();
        assert_eq!(active.id, tab);
        assert_eq!(active.live.navigation.as_deref(), Some(input.as_str()));
    }

    #[test]
    fn links_land_in_the_last_main_window_or_a_new_one() {
        let mut s = state();
        assert!(
            matches!(
                plan_link(
                    &s,
                    "https://a.example",
                    &LinkSource::default(),
                    Batch::SINGLE
                ),
                LinkPlan::NewWindow {
                    kind: WindowKind::LittleArdia,
                    ..
                }
            ),
            "links from other apps open in Little Ardia by default"
        );
        links_in_main_window(&mut s);
        assert_eq!(
            plan_link(
                &s,
                "https://a.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::Main,
                profile: ProfileId::default_profile()
            }
        );
        let window = act(
            &mut s,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            },
        )
        .window
        .unwrap();
        assert_eq!(
            plan_link(
                &s,
                "https://a.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewTab {
                window,
                profile: ProfileId::default_profile(),
                group: None
            }
        );
    }

    #[test]
    fn air_traffic_rules_send_sites_to_little_ardia() {
        let mut s = state();
        let config = AirTrafficConfig::from_value(&json!({
            "version": 2,
            "rules": [{
                "id": "r1",
                "enabled": true,
                "from": null,
                "when": {"kind": "site", "host": "news.example"},
                "open": "littleArdia",
                "profileId": null
            }]
        }));
        assert_eq!(config.rules.len(), 1);
        act(&mut s, Action::SetAirTraffic { config });
        assert!(matches!(
            plan_link(
                &s,
                "https://news.example/today",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::LittleArdia,
                ..
            }
        ));
        links_in_main_window(&mut s);
        assert!(
            matches!(
                plan_link(
                    &s,
                    "https://news.example/today",
                    &LinkSource::default(),
                    Batch::SINGLE
                ),
                LinkPlan::NewWindow {
                    kind: WindowKind::LittleArdia,
                    ..
                }
            ),
            "a rule beats the setting"
        );
        assert!(matches!(
            plan_link(
                &s,
                "https://other.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::Main,
                ..
            }
        ));
        assert!(
            is_openable(" https://x\n") && !is_openable(" ") && !is_openable("https://x\u{7}y")
        );
    }

    #[test]
    fn little_ardia_from_everything_else_takes_a_single_web_link_but_a_rule_takes_any() {
        let mut s = state();
        let config = AirTrafficConfig::from_value(&json!({
            "version": 2,
            "rules": [{
                "id": "r1",
                "enabled": true,
                "from": null,
                "when": {"kind": "site", "host": "news.example"},
                "open": "littleArdia",
                "profileId": null
            }],
            "fallback": {"open": "littleArdia", "profileId": null},
            "fallbackChosen": true
        }));
        act(&mut s, Action::SetAirTraffic { config });
        let pair = Batch {
            index: 0,
            len: 2,
            id: 1,
        };
        assert!(
            matches!(
                plan_link(&s, "https://other.example", &LinkSource::default(), pair),
                LinkPlan::NewWindow {
                    kind: WindowKind::Main,
                    ..
                } | LinkPlan::NewTab { .. }
            ),
            "Everything Else sends a batch of two to tabs"
        );
        assert!(matches!(
            plan_link(
                &s,
                "https://other.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::LittleArdia,
                ..
            }
        ));
        assert!(
            matches!(
                plan_link(&s, "https://news.example/a", &LinkSource::default(), pair),
                LinkPlan::NewWindow {
                    kind: WindowKind::LittleArdia,
                    ..
                }
            ),
            "a rule still sends every link of a batch to Little Ardia"
        );
    }

    #[test]
    fn javascript_links_are_spotted_through_case_and_spaces() {
        assert!(runs_javascript("javascript:alert(1)"));
        assert!(runs_javascript("  JavaScript:void 0"));
        assert!(!runs_javascript("https://javascript.info"));
        assert!(!runs_javascript("java"));
        assert!(runs_javascript("java\tscript:alert(1)"));
        assert!(runs_javascript("\u{1}j\na\rvascript:alert(1)"));
        assert!(!runs_javascript("java script:alert(1)"));
    }

    #[test]
    fn app_links_land_first_among_regular_tabs_when_asked() {
        let mut s = state();
        let window = act(
            &mut s,
            Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            },
        )
        .window
        .unwrap();
        let profile = ProfileId::default_profile();
        assert_eq!(app_link_index(&s, &window, &profile, 0), None);
        act(
            &mut s,
            Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("appLinksFirst", true),
                from_sync: false,
            },
        );
        let first = s
            .window(window.as_str())
            .unwrap()
            .tab_ids
            .iter()
            .position(|t| !s.in_pinned_container(t.as_str()))
            .unwrap();
        assert_eq!(app_link_index(&s, &window, &profile, 0), Some(first));
        assert_eq!(app_link_index(&s, &window, &profile, 1), Some(first + 1));
    }

    fn open_window(state: &mut BrowserState, kind: WindowKind) -> (WindowId, ProfileId) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT_LAUNCH: AtomicUsize = AtomicUsize::new(0);
        let launch = format!(
            "links-window-{}",
            NEXT_LAUNCH.fetch_add(1, Ordering::Relaxed)
        );
        let window = state
            .apply(
                Action::OpenWindow {
                    kind,
                    profile: None,
                    url: None,
                    frame: None,
                },
                2,
                &IdGen::with_launch(&launch),
            )
            .unwrap()
            .window
            .unwrap();
        let profile = state.windows[&window].profile_id.clone();
        (window, profile)
    }

    fn focus(state: &mut BrowserState, window: &WindowId) {
        act(
            state,
            Action::FocusWindow {
                window: window.clone(),
            },
        );
    }

    #[test]
    fn links_from_other_apps_open_in_the_front_incognito_window() {
        let mut s = state();
        let (main, _) = open_window(&mut s, WindowKind::Main);
        let (private, private_profile) = open_window(&mut s, WindowKind::Incognito);
        assert!(private_profile.is_incognito());
        let fallback = AirTrafficConfig::from_value(&json!({
            "version": 2,
            "rules": [],
            "fallback": {"open": "window", "profileId": null},
            "fallbackChosen": true
        }));
        for config in [AirTrafficConfig::default(), fallback] {
            act(&mut s, Action::SetAirTraffic { config });
            assert_eq!(
                plan_link(
                    &s,
                    "https://private.example",
                    &LinkSource::default(),
                    Batch::SINGLE
                ),
                LinkPlan::NewTab {
                    window: private.clone(),
                    profile: private_profile.clone(),
                    group: None
                },
                "neither Little Ardia nor Everything Else takes a link from an Incognito front window"
            );
        }
        focus(&mut s, &main);
        links_in_main_window(&mut s);
        assert_eq!(
            plan_link(
                &s,
                "https://normal.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::Main,
                profile: ProfileId::default_profile()
            },
            "a normal front window keeps Everything Else"
        );
        act(
            &mut s,
            Action::SetAirTraffic {
                config: AirTrafficConfig::default(),
            },
        );
        assert_eq!(
            plan_link(
                &s,
                "https://normal.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewTab {
                window: main,
                profile: ProfileId::default_profile(),
                group: None
            },
            "a normal front window keeps the usual routing"
        );
    }

    #[test]
    fn a_rule_still_beats_the_front_incognito_window() {
        let mut s = state();
        let (private, _) = open_window(&mut s, WindowKind::Incognito);
        let config = AirTrafficConfig::from_value(&json!({
            "version": 2,
            "rules": [{
                "id": "r1",
                "enabled": true,
                "from": null,
                "when": {"kind": "site", "host": "news.example"},
                "open": "window",
                "profileId": null
            }]
        }));
        act(&mut s, Action::SetAirTraffic { config });
        assert_eq!(
            plan_link(
                &s,
                "https://news.example/today",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewWindow {
                kind: WindowKind::Main,
                profile: ProfileId::default_profile()
            }
        );
        assert!(matches!(
            plan_link(
                &s,
                "https://other.example",
                &LinkSource::default(),
                Batch::SINGLE
            ),
            LinkPlan::NewTab { window, .. } if window == private
        ));
    }

    #[test]
    fn a_link_for_a_closed_incognito_window_opens_a_new_incognito_window() {
        let mut s = state();
        open_window(&mut s, WindowKind::Main);
        let (private, private_profile) = open_window(&mut s, WindowKind::Incognito);
        let plan = plan_link(
            &s,
            "https://private.example",
            &LinkSource::default(),
            Batch::SINGLE,
        );
        assert_eq!(
            plan,
            LinkPlan::NewTab {
                window: private.clone(),
                profile: private_profile.clone(),
                group: None
            }
        );
        assert_eq!(revalidated(&s, plan.clone()), Some(plan.clone()));
        act(
            &mut s,
            Action::CloseWindow {
                window: private.clone(),
            },
        );
        assert_eq!(
            revalidated(&s, plan.clone()),
            Some(LinkPlan::NewWindow {
                kind: WindowKind::Incognito,
                profile: private_profile.incognito_original()
            })
        );
        let (replacement, replacement_profile) = open_window(&mut s, WindowKind::Incognito);
        assert_ne!(replacement, private);
        let opened = BatchOpened::default();
        opened.replaced(private, replacement.clone());
        assert_eq!(
            super::revalidated(&s, plan.clone(), &opened),
            Some(LinkPlan::NewTab {
                window: replacement.clone(),
                profile: replacement_profile,
                group: None
            }),
            "the rest of a batch joins the Incognito window that took over"
        );
        act(
            &mut s,
            Action::CloseWindow {
                window: replacement,
            },
        );
        assert_eq!(
            super::revalidated(&s, plan, &opened),
            Some(LinkPlan::NewWindow {
                kind: WindowKind::Incognito,
                profile: private_profile.incognito_original()
            })
        );
    }

    #[test]
    fn only_web_links_follow_the_front_incognito_window() {
        let mut s = state();
        links_in_main_window(&mut s);
        let (main, _) = open_window(&mut s, WindowKind::Main);
        let (private, private_profile) = open_window(&mut s, WindowKind::Incognito);
        for web in [
            "https://a.example/",
            "http://a.example/",
            "HTTPS://A.EXAMPLE/",
        ] {
            assert_eq!(
                plan_link(&s, web, &LinkSource::default(), Batch::SINGLE),
                LinkPlan::NewTab {
                    window: private.clone(),
                    profile: private_profile.clone(),
                    group: None
                },
                "{web}"
            );
        }
        for other in ["file:///tmp/page.html", "ardia://history", "about:blank"] {
            assert_eq!(
                plan_link(&s, other, &LinkSource::default(), Batch::SINGLE),
                LinkPlan::NewTab {
                    window: main.clone(),
                    profile: ProfileId::default_profile(),
                    group: None
                },
                "{other}"
            );
        }
    }

    #[test]
    fn a_held_batch_opens_no_later_link_until_its_app_launch_settles() {
        let mut batches = LinkBatches::default();
        let at = |index| Batch {
            index,
            len: 3,
            id: 7,
        };
        let link = || -> Option<SettledLink> {
            Some(Box::new(|_: &crate::AppCoordinator, _: &BatchOpened| {}))
        };
        batches.arrived();
        batches.arrived();
        batches.settle(at(1), link());
        assert!(
            batches.next_due(at(1)).is_none(),
            "the first link isn't decided yet"
        );
        batches.settle(at(0), link());
        assert!(batches.next_due(at(0)).is_some(), "the first link opens");
        batches.hold(at(0));
        assert!(
            batches.next_due(at(0)).is_none(),
            "the second link waits while the first one's app launch is out"
        );
        batches.decided();
        batches.decided();
        assert!(batches.undecided(), "a quit waits for the held launch");
        batches.hold(at(0));
        batches.resume(at(0));
        batches.decided();
        assert!(
            batches.next_due(at(0)).is_none(),
            "the fallback is moving a pin"
        );
        assert!(batches.resume(at(0)).is_some());
        batches.decided();
        assert!(!batches.undecided());
        assert!(
            batches.next_due(at(0)).is_some(),
            "the second link opens after it"
        );
        batches.settle(at(2), None);
        assert!(batches.next_due(at(2)).is_none());
        assert!(batches.waiting.is_empty(), "a finished batch is forgotten");
    }

    #[test]
    fn a_held_link_from_another_app_never_holds_a_queued_batch() {
        let mut batches = LinkBatches::default();
        let queued = Batch {
            index: 0,
            len: 2,
            id: 1,
        };
        let link: SettledLink = Box::new(|_: &crate::AppCoordinator, _: &BatchOpened| {});
        batches.settle(Batch { index: 1, ..queued }, Some(link));
        batches.hold(Batch::SINGLE);
        batches.settle(queued, None);
        assert!(
            batches.next_due(queued).is_some(),
            "a single link's launch doesn't stall an unrelated batch"
        );
    }

    #[test]
    fn an_incognito_new_window_plan_counts_as_private_even_with_a_regular_profile() {
        assert!(
            LinkPlan::NewWindow {
                kind: WindowKind::Incognito,
                profile: ProfileId::default_profile(),
            }
            .is_incognito()
        );
        assert!(
            !LinkPlan::NewWindow {
                kind: WindowKind::Main,
                profile: ProfileId::default_profile(),
            }
            .is_incognito()
        );
        assert!(
            !LinkPlan::NewWindow {
                kind: WindowKind::LittleArdia,
                profile: ProfileId::default_profile(),
            }
            .is_incognito()
        );
    }

    #[test]
    fn a_link_for_an_incognito_window_whose_profile_was_deleted_is_dropped() {
        let mut s = state();
        open_window(&mut s, WindowKind::Main);
        let work = ProfileId::new("work");
        act(
            &mut s,
            Action::CreateProfileAs {
                id: work.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            },
        );
        let private = s
            .apply(
                Action::OpenWindow {
                    kind: WindowKind::Incognito,
                    profile: Some(work.clone()),
                    url: None,
                    frame: None,
                },
                2,
                &IdGen::with_launch("links-work"),
            )
            .unwrap()
            .window
            .unwrap();
        let private_profile = s.windows[&private].profile_id.clone();
        assert_eq!(private_profile.incognito_original(), work);
        let plan = plan_link(
            &s,
            "https://private.example",
            &LinkSource::default(),
            Batch::SINGLE,
        );
        act(&mut s, Action::DeleteProfile { profile: work });
        assert!(!s.windows.contains_key(&private));
        assert_eq!(
            revalidated(&s, plan),
            None,
            "the link never moves into another profile's Incognito session"
        );
        assert_eq!(
            revalidated(
                &s,
                LinkPlan::NewWindow {
                    kind: WindowKind::Incognito,
                    profile: private_profile.incognito_original()
                }
            ),
            None
        );
    }

    mod incoming {
        use crate::coordinator::{AppCoordinator, CoordinatorConfig, ShellEffect};
        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        use ardia_state::actions::Action;
        use ardia_state::settings::SettingsPatch;
        use ardia_state::windows::WindowKind;
        use ardia_ui::settings::rows::Pane;
        use std::sync::Arc;

        fn app(patch: SettingsPatch) -> Arc<AppCoordinator> {
            let store = Arc::new(crate::test_fixtures::fresh_store(
                ardia_state::ids::IdGen::with_launch("incoming"),
            ));
            let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
            let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
            app.start();
            settle(&app);
            app.dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .unwrap();
            settle(&app);
            app.take_effects();
            app
        }

        fn settle(app: &AppCoordinator) {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        }

        fn urls(app: &AppCoordinator) -> Vec<String> {
            let state = app.store().snapshot();
            state
                .window_order
                .iter()
                .filter(|w| state.windows[*w].kind == WindowKind::Main)
                .flat_map(|w| state.windows[w].tab_ids.clone())
                .map(|t| state.tabs[&t].url.clone())
                .collect()
        }

        fn little_windows(app: &AppCoordinator) -> usize {
            app.store()
                .snapshot()
                .windows
                .values()
                .filter(|w| w.kind == WindowKind::LittleArdia)
                .count()
        }

        fn tabs_in_main_windows() -> SettingsPatch {
            SettingsPatch::new().set("openLinksInLittleArdia", false)
        }

        #[test]
        fn incoming_links_prefer_the_tab_already_showing_the_requested_screen() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows());
            let inbox = "https://mail.test/mail/u/0/#inbox";
            for url in [inbox, "https://mail.test/mail/u/0/#spam"] {
                app.open_url(url);
                settle(&app);
            }
            let before = app.store().snapshot();
            let tab = before.tabs.values().find(|t| t.url == inbox).unwrap();
            app.dispatch_action(Action::UpdateSettings {
                patch: SettingsPatch::new().set("switchToExistingTab", "sameWindow"),
                from_sync: false,
            })
            .unwrap();
            app.open_url(inbox);
            settle(&app);
            let after = app.store().snapshot();
            assert_eq!(after.tabs.len(), before.tabs.len());
            assert_eq!(after.active_tab(tab.window_id.as_str()).unwrap().id, tab.id);
        }

        #[test]
        fn incoming_link_reuse_respects_activation_requests() {
            use ardia_engine::LinkActivation;
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows().set("switchToExistingTab", "sameWindow"));
            let url = "https://docs.test/page";
            app.open_url(url);
            settle(&app);
            app.open_url("https://other.test/");
            settle(&app);
            app.take_effects();
            let before = app.store().snapshot();
            let original = before.tabs.values().find(|t| t.url == url).unwrap();
            let window = &original.window_id;
            app.open_url_activated(
                url,
                crate::links::Batch::SINGLE,
                LinkActivation::Token("xdg-link".into()),
            );
            settle(&app);
            let reused = app.store().snapshot();
            assert_eq!(reused.tabs.len(), before.tabs.len());
            assert_eq!(reused.active_tab(window.as_str()).unwrap().id, original.id);
            assert!(app.take_effects().iter().any(|effect| matches!(effect,
                ShellEffect::FocusWindowWithToken { window: id, token } if id == window && token == "xdg-link"
            )));
            app.open_url_activated(
                "https://other.test/",
                crate::links::Batch::SINGLE,
                LinkActivation::Background,
            );
            settle(&app);
            let background = app.store().snapshot();
            assert_eq!(
                background.active_tab(window.as_str()).unwrap().id,
                original.id
            );
            assert_eq!(background.tabs.len(), before.tabs.len() + 1);
            assert!(!app.take_effects().iter().any(|effect| matches!(
                effect,
                ShellEffect::FocusWindow { .. } | ShellEffect::FocusWindowWithToken { .. }
            )));
        }

        #[test]
        fn incoming_links_switch_only_in_the_chosen_scope() {
            let _scope = crate::control_scope::ControlScope::isolated();
            for (mode, reuse_here, reuse_elsewhere) in [
                ("off", false, false),
                ("sameWindow", true, false),
                ("everywhere", true, true),
            ] {
                let app = app(tabs_in_main_windows()
                    .set("shareTabsAcrossWindows", false)
                    .set("switchToExistingTab", mode));
                let url = "https://docs.test/page";
                app.open_url(url);
                settle(&app);
                let state = app.store().snapshot();
                let original = state.tabs.values().find(|t| t.url == url).unwrap();
                app.open_url("https://docs.test/page?other");
                settle(&app);
                let before = urls(&app).len();
                app.open_url("https://DOCS.test:443/page/#heading");
                settle(&app);
                assert_eq!(
                    urls(&app).len(),
                    before + usize::from(!reuse_here),
                    "{mode}"
                );
                if reuse_here {
                    let current = app.store().snapshot();
                    let shown = &current.tabs[&original.id];
                    assert_eq!(
                        shown.live.navigation.as_ref().unwrap_or(&shown.url),
                        "https://docs.test/page#heading"
                    );
                    assert_eq!(
                        current.active_tab(original.window_id.as_str()).unwrap().id,
                        original.id
                    );
                    app.open_url("https://docs.test/page#");
                    settle(&app);
                    let current = app.store().snapshot();
                    let shown = &current.tabs[&original.id];
                    assert_eq!(
                        shown.live.navigation.as_ref().unwrap_or(&shown.url),
                        "https://docs.test/page#"
                    );
                }
                let other = app
                    .dispatch_action(Action::OpenWindow {
                        kind: WindowKind::Main,
                        profile: Some(original.profile_id.clone()),
                        url: Some("https://other.test/".into()),
                        frame: None,
                    })
                    .unwrap()
                    .window
                    .unwrap();
                settle(&app);
                app.take_effects();
                let routed = crate::links::LinkOptions {
                    fixed_window: true,
                    ..Default::default()
                };
                assert!(
                    crate::links::existing_tab(
                        &app.store().snapshot(),
                        &other,
                        &original.profile_id,
                        url,
                        None,
                        None,
                        routed
                    )
                    .is_none()
                );
                let before = urls(&app).len();
                app.open_url(url);
                settle(&app);
                let expected = if reuse_elsewhere {
                    &original.window_id
                } else {
                    &other
                };
                assert_eq!(
                    urls(&app).len(),
                    before + usize::from(!reuse_elsewhere),
                    "{mode}"
                );
                assert_eq!(app.store().snapshot().focus_order.first(), Some(expected));
                assert!(app.take_effects().iter().any(|effect| matches!(effect, ShellEffect::FocusWindow { window } if window == expected)));
            }
        }

        #[test]
        fn incoming_links_reuse_pinned_rows_but_skip_top_apps_and_other_profiles() {
            use ardia_state::model::TabPin;
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows().set("switchToExistingTab", "everywhere"));
            let url = "https://design.test/proposal";
            app.open_url(url);
            settle(&app);
            let state = app.store().snapshot();
            let tab = state.tabs.values().find(|tab| tab.url == url).unwrap();
            let pin = |pin| {
                app.dispatch_action(Action::SetPin {
                    tab: tab.id.clone(),
                    pin: Some(pin),
                })
                .unwrap();
                settle(&app);
            };
            pin(TabPin::Row);
            app.open_url("https://notes.test/");
            settle(&app);
            let count = urls(&app).len();
            app.open_url(url);
            settle(&app);
            assert_eq!(urls(&app).len(), count);
            assert_eq!(
                app.store()
                    .snapshot()
                    .active_tab(tab.window_id.as_str())
                    .unwrap()
                    .id,
                tab.id
            );
            pin(TabPin::TILE);
            app.open_url(url);
            settle(&app);
            assert_eq!(urls(&app).len(), count + 1);
            app.dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap();
            let work = app
                .store()
                .snapshot()
                .profiles
                .values()
                .find(|p| p.name == "Work")
                .unwrap()
                .id
                .clone();
            app.dispatch_action(Action::SwitchProfile {
                window: tab.window_id.clone(),
                profile: work.clone(),
            })
            .unwrap();
            settle(&app);
            app.open_url(url);
            settle(&app);
            assert!(
                app.store()
                    .snapshot()
                    .tabs
                    .values()
                    .any(|t| t.profile_id == work && t.url == url)
            );
        }

        #[test]
        fn a_queued_batch_keeps_its_order_when_app_links_go_first() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows()
                .set("appLinksFirst", true)
                .set("switchToExistingTab", "sameWindow"));
            app.queue_urls(["https://first.test/".to_owned()]);
            settle(&app);
            app.queue_urls(
                [
                    "https://first.test/",
                    "https://a.test/",
                    "https://b.test/",
                    "https://c.test/",
                ]
                .map(str::to_owned),
            );
            settle(&app);
            let all = urls(&app);
            let at = all.iter().position(|u| u == "https://a.test/").unwrap();
            assert_eq!(at, 0, "{all:?}");
            assert_eq!(
                all[at..at + 3],
                ["https://a.test/", "https://b.test/", "https://c.test/"],
                "{all:?}"
            );
        }

        #[test]
        fn only_addresses_the_old_app_admitted_open_from_other_apps() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows());
            let before = urls(&app).len();
            for refused in [
                "data:text/html,<script>alert(1)</script>",
                "javascript:alert(1)",
                " https://padded.test/ ",
                "https://padded.test/\u{200b}",
                "example.com",
                "search words",
                "ardia://settings/nowhere",
                "ardia://plugin/reading/progress?extra",
                "ardia://plugin/reading",
                "ardia://flags",
                "chrome://net-internals",
                "about:config",
                "",
            ] {
                app.open_url(refused);
                settle(&app);
                assert_eq!(urls(&app).len(), before, "{refused:?} opened");
                assert_eq!(little_windows(&app), 0, "{refused:?} opened");
            }
            for admitted in [
                "file:///tmp/page.html",
                "https://ok.test/",
                "about:blank",
                "ardia://history",
                "ardia://plugin/reading/progress",
                "chrome://version",
            ] {
                app.open_url(admitted);
                settle(&app);
                assert!(
                    urls(&app)
                        .iter()
                        .any(|u| u.eq_ignore_ascii_case(admitted) || u.ends_with("version")),
                    "{admitted:?} didn't open: {:?}",
                    urls(&app)
                );
            }
        }

        #[test]
        fn settings_links_from_other_apps_open_their_pane() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows());
            let before = urls(&app);
            app.open_url("ardia://settings/passwords");
            settle(&app);
            app.open_url("ardia://settings");
            settle(&app);
            app.open_url("chrome://settings/appearance");
            settle(&app);
            app.open_url("ardia://settings/engines");
            settle(&app);
            assert_eq!(urls(&app), before, "settings links never open a tab");
            let opened: Vec<ShellEffect> = app
                .take_effects()
                .into_iter()
                .filter(|e| matches!(e, ShellEffect::OpenSettings { .. }))
                .collect();
            assert_eq!(
                opened,
                [
                    ShellEffect::open_settings(
                        ardia_ui::settings::SettingsDestination::from_section("passwords", None)
                    ),
                    ShellEffect::open_settings(None),
                    ShellEffect::open_settings(Some(
                        ardia_ui::settings::SettingsDestination::pane(Pane::Appearance)
                    )),
                    ShellEffect::open_settings(
                        ardia_ui::settings::SettingsDestination::from_section("webEngine", None)
                    ),
                ]
            );
        }

        #[test]
        fn app_url_requested_carries_tab_profile_to_settings() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows());
            app.dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap();
            let work = app
                .store()
                .snapshot()
                .profiles
                .values()
                .find(|profile| profile.name == "Work")
                .unwrap()
                .id
                .clone();
            let window = app
                .store()
                .snapshot()
                .main_window_for(None)
                .unwrap()
                .clone();
            app.dispatch_action(Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab {
                    profile: Some(work.clone()),
                    url: Some("https://work.example/".into()),
                    ..Default::default()
                },
            })
            .unwrap();
            settle(&app);
            let state_tab = app
                .store()
                .snapshot()
                .tabs
                .values()
                .find(|tab| tab.profile_id == work)
                .unwrap()
                .id
                .clone();
            let engine_tab = app
                .engine_tab(&state_tab)
                .expect("work tab synced to mock engine");
            app.take_effects();
            app.apply_counted_events(vec![crate::counted::Counted::under(
                None,
                ardia_engine::EngineEvent::AppUrlRequested {
                    tab: engine_tab,
                    url: "ardia://settings/passwords".into(),
                    user_gesture: true,
                },
            )]);
            let opened: Vec<ShellEffect> = app
                .take_effects()
                .into_iter()
                .filter(|e| matches!(e, ShellEffect::OpenSettings { .. }))
                .collect();
            assert_eq!(
                opened,
                [ShellEffect::open_settings(Some(
                    ardia_ui::settings::SettingsDestination::passwords(work)
                ))]
            );
        }

        #[test]
        fn open_settings_command_and_video_toast_route_to_their_destinations() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows());
            app.run_command("openSettings", Some("advanced")).unwrap();
            app.run_command("openSettings", Some("passwords")).unwrap();
            assert!(ardia_ui::UiHost::toast_command(
                app.as_ref(),
                ardia_ui::popovers::toast::ENGINE_VIDEO_SETTINGS_ACTION,
            ));
            let opened: Vec<ShellEffect> = app
                .take_effects()
                .into_iter()
                .filter(|e| matches!(e, ShellEffect::OpenSettings { .. }))
                .collect();
            let active_profile = app.focused_window().and_then(|w| {
                app.store()
                    .snapshot()
                    .window(w.as_str())
                    .map(|w| w.profile_id.clone())
            });
            assert_eq!(
                opened,
                [
                    ShellEffect::open_settings(Some(
                        ardia_ui::settings::SettingsDestination::pane(Pane::Advanced)
                    )),
                    ShellEffect::open_settings(
                        ardia_ui::settings::SettingsDestination::from_section(
                            "passwords",
                            active_profile,
                        )
                    ),
                    ShellEffect::open_settings(Some(
                        ardia_ui::settings::SettingsDestination::engine_mode()
                    )),
                ]
            );
        }

        fn tabs_in(app: &AppCoordinator, window: &ardia_state::WindowId) -> Vec<(String, bool)> {
            let state = app.store().snapshot();
            state.windows[window]
                .tab_ids
                .iter()
                .map(|t| (state.tabs[t].url.clone(), state.tabs[t].is_incognito()))
                .collect()
        }

        #[test]
        fn a_link_from_another_app_follows_the_front_window_into_incognito_and_out() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(SettingsPatch::new().set("openLinksInLittleArdia", true));
            let open = |kind| {
                app.dispatch_action(Action::OpenWindow {
                    kind,
                    profile: None,
                    url: None,
                    frame: None,
                })
                .unwrap()
                .window
                .unwrap()
            };
            let main = open(WindowKind::Main);
            let private = open(WindowKind::Incognito);
            settle(&app);
            app.open_url("https://private.test/");
            settle(&app);
            assert!(
                tabs_in(&app, &private).contains(&("https://private.test/".to_owned(), true)),
                "{:?}",
                tabs_in(&app, &private)
            );
            assert!(!urls(&app).contains(&"https://private.test/".to_owned()));
            assert_eq!(little_windows(&app), 0);
            app.queue_urls(["https://one.test/", "https://two.test/"].map(str::to_owned));
            settle(&app);
            let private_urls: Vec<String> = tabs_in(&app, &private)
                .into_iter()
                .map(|(u, _)| u)
                .collect();
            let at = private_urls
                .iter()
                .position(|u| u == "https://one.test/")
                .unwrap();
            assert_eq!(private_urls[at + 1], "https://two.test/");
            app.dispatch_action(Action::FocusWindow {
                window: main.clone(),
            })
            .unwrap();
            app.dispatch_action(Action::UpdateSettings {
                patch: SettingsPatch::new().set("openLinksInLittleArdia", false),
                from_sync: false,
            })
            .unwrap();
            settle(&app);
            app.open_url("https://normal.test/");
            settle(&app);
            assert!(tabs_in(&app, &main).contains(&("https://normal.test/".to_owned(), false)));
            assert!(
                !tabs_in(&app, &private)
                    .iter()
                    .any(|(u, _)| u == "https://normal.test/")
            );
        }

        #[test]
        fn a_batch_keeps_the_incognito_window_it_arrived_to_after_a_rule_opens_a_regular_one() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(tabs_in_main_windows());
            app.dispatch_action(Action::SetAirTraffic {
                config: ardia_state::air_traffic::AirTrafficConfig::from_value(
                    &serde_json::json!({
                        "version": 2,
                        "rules": [{
                            "id": "r1",
                            "enabled": true,
                            "from": null,
                            "when": {"kind": "site", "host": "rule.test"},
                            "open": "window",
                            "profileId": null
                        }]
                    }),
                ),
            })
            .unwrap();
            let private = app
                .dispatch_action(Action::OpenWindow {
                    kind: WindowKind::Incognito,
                    profile: None,
                    url: None,
                    frame: None,
                })
                .unwrap()
                .window
                .unwrap();
            settle(&app);
            app.queue_urls(["https://rule.test/a", "https://free.test/b"].map(str::to_owned));
            settle(&app);
            assert!(urls(&app).contains(&"https://rule.test/a".to_owned()));
            assert!(
                tabs_in(&app, &private).contains(&("https://free.test/b".to_owned(), true)),
                "{:?}",
                tabs_in(&app, &private)
            );
            assert!(!urls(&app).contains(&"https://free.test/b".to_owned()));
        }

        #[test]
        fn little_ardia_takes_only_a_single_web_link() {
            let _scope = crate::control_scope::ControlScope::isolated();
            let app = app(SettingsPatch::new().set("openLinksInLittleArdia", true));
            app.queue_urls(["https://one.test/", "https://two.test/"].map(str::to_owned));
            settle(&app);
            assert_eq!(little_windows(&app), 0, "a batch of two opens as tabs");
            let all = urls(&app);
            let at = all.iter().position(|u| u == "https://one.test/").unwrap();
            assert_eq!(all[at + 1], "https://two.test/");
            app.open_url("ardia://history");
            settle(&app);
            assert_eq!(little_windows(&app), 0, "an app page opens as a tab");
            app.open_url("https://single.test/");
            settle(&app);
            assert_eq!(little_windows(&app), 1);
        }
    }
}
