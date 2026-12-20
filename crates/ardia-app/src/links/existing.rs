use ardia_state::{BrowserState, GroupId, ProfileId, TabId, WindowId};

use super::{Batch, BatchOpened, is_web_link};

#[derive(Clone, Default)]
pub(crate) struct LinkOptions {
    pub group: Option<GroupId>,
    pub rewritten: bool,
    pub fixed_window: bool,
    pub skip_capture: bool,
}

#[derive(Clone)]
pub(crate) struct LinkTab {
    profile: ProfileId,
    container: Option<ardia_state::ContainerId>,
    rewritten: bool,
    pub activation: ardia_engine::LinkActivation,
    pub opened: Option<BatchOpened>,
    pub batch: Option<Batch>,
    pub tab: TabId,
    pub window: WindowId,
    pub page: TabId,
    pub url: url::Url,
    pub destination: WindowId,
    pub opener: Option<TabId>,
    pub group: Option<GroupId>,
}

impl LinkTab {
    pub fn same_delivery(&self, other: &Self) -> bool {
        self.tab == other.tab
            && self.page == other.page
            && self.url == other.url
            && self.rewritten == other.rewritten
            && self.destination == other.destination
            && self.window == other.window
            && self.profile == other.profile
            && self.container == other.container
            && self.group == other.group
            && self.opener == other.opener
    }

    pub fn eligible(&self, tab: &ardia_state::tabs::Tab) -> bool {
        tab.profile_id == self.profile
            && tab.container_id == self.container
            && !tab.live.peek
            && !ardia_state::pin_share::is_top_app(tab)
    }

    pub fn matches(&self, page: &ardia_state::tabs::Tab) -> bool {
        self.eligible(page) && page.matches_link_target(self.url.as_str(), self.rewritten)
    }

    pub fn anchor(&self, page: &ardia_state::tabs::Tab) -> Option<String> {
        let fragment = self.url.fragment()?;
        let current = page.live.navigation.as_deref().unwrap_or(&page.url);
        let (base, old) = current.split_once('#').unwrap_or((current, ""));
        (fragment != old).then(|| format!("{base}#{fragment}"))
    }
}

pub(crate) fn existing_tab(
    state: &BrowserState,
    window: &WindowId,
    profile: &ProfileId,
    url: &str,
    container: Option<&ardia_state::ContainerId>,
    opener: Option<&TabId>,
    options: LinkOptions,
) -> Option<LinkTab> {
    use ardia_state::settings::SwitchToExistingTab;
    let scope = state.settings.switch_to_existing_tab;
    if scope == SwitchToExistingTab::Off || !is_web_link(url) {
        return None;
    }
    let destination = state
        .windows
        .get(window)
        .filter(|w| w.kind.shows_sidebar())?;
    let url = url::Url::parse(url).ok()?;
    let (tab, page) = state
        .tabs
        .values()
        .filter(|tab| {
            &tab.profile_id == profile
                && tab.container_id.as_ref() == container
                && Some(&tab.id) != opener
                && !tab.live.peek
                && !ardia_state::pin_share::is_top_app(tab)
                && (&tab.window_id == window
                    || (!options.fixed_window
                        && scope == SwitchToExistingTab::Everywhere
                        && state
                            .windows
                            .get(&tab.window_id)
                            .is_some_and(|w| w.kind == destination.kind)))
                && options
                    .group
                    .as_ref()
                    .is_none_or(|id| state.group_of(tab.id.as_str()).is_some_and(|g| &g.id == id))
        })
        .filter_map(|tab| {
            let page = if tab.page.has_page()
                || ardia_state::pin_share::is_page_unloaded(state, &tab.id)
            {
                tab
            } else {
                ardia_state::pin_share::holder_of(state, &tab.id).unwrap_or(tab)
            };
            (Some(&page.id) != opener && page.matches_link_target(url.as_str(), options.rewritten))
                .then_some((tab, page))
        })
        .max_by_key(|(tab, page)| {
            let current = page.live.navigation.as_deref().unwrap_or(&page.url);
            (
                &tab.window_id == window,
                current.split_once('#').map_or("", |(_, fragment)| fragment)
                    == url.fragment().unwrap_or_default(),
                tab.last_active_at,
                state
                    .active_tab(tab.window_id.as_str())
                    .is_some_and(|active| active.id == tab.id),
                std::cmp::Reverse(
                    state
                        .focus_order
                        .iter()
                        .position(|id| id == &tab.window_id)
                        .unwrap_or(usize::MAX),
                ),
            )
        })?;
    Some(LinkTab {
        profile: profile.clone(),
        container: container.cloned(),
        activation: Default::default(),
        opened: None,
        batch: None,
        page: page.id.clone(),
        tab: tab.id.clone(),
        window: tab.window_id.clone(),
        url,
        destination: window.clone(),
        opener: opener.cloned(),
        group: options.group,
        rewritten: options.rewritten,
    })
}
