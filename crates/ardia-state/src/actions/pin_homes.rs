use std::sync::Arc;

use super::*;

pub const PINNED_CLOSES_BACK_TO_PINNED_URL: &str = "pinned_closes_back_to_pinned_url";
pub const PINNED_CLOSES_KEPT_LAST_PAGE: &str = "pinned_closes_kept_last_page";
pub const PINNED_REOPEN_CHOICES_CHANGED: &str = "pinned_reopen_choices_changed";

fn fragment_of(url: &str) -> &str {
    url.split_once('#').map_or("", |(_, fragment)| fragment)
}

pub fn same_address(a: &str, b: &str) -> bool {
    crate::tabs::same_page_key(a, b) && fragment_of(a) == fragment_of(b)
}

pub fn reopens_at_pinned_url(settings: &crate::settings::Settings, tab: &Tab) -> bool {
    tab.reopen_at_pinned_url
        .unwrap_or(settings.pinned_tabs_reopen_at_pinned_url)
}

fn route_of(url: &str) -> &str {
    match fragment_of(url) {
        "/" | "!" | "!/" => "",
        fragment => fragment,
    }
}

pub fn left_pinned_page(url: &str, home: &str) -> bool {
    if url.is_empty() || home.is_empty() {
        return false;
    }
    let url = crate::omnibox::url::clean_url(url);
    let home = crate::omnibox::url::clean_url(home);
    if !crate::tabs::same_page_key(&url, &home) {
        return true;
    }
    let route = route_of(&url);
    match route_of(&home) {
        "" => route.starts_with('!') || route.contains('/'),
        pinned => route != pinned,
    }
}

pub fn left_home(tab: &Tab) -> bool {
    tab.pinned_url
        .as_deref()
        .is_some_and(|home| left_pinned_page(&tab.url, home))
}

pub fn away_from_home(tab: &Tab) -> bool {
    tab.pinned_url.as_deref().is_some_and(|home| {
        !home.is_empty() && !tab.url.is_empty() && !same_address(&tab.url, home)
    })
}

pub fn keeps_last_page(settings: &crate::settings::Settings, tab: &Tab) -> bool {
    away_from_home(tab) && !reopens_at_pinned_url(settings, tab)
}

pub fn pin_home_of(tab: &Tab, housed: bool) -> Option<String> {
    if !housed {
        return None;
    }
    tab.pinned_url
        .clone()
        .filter(|u| !u.is_empty())
        .or_else(|| Some(tab.url.clone()).filter(|u| !u.is_empty()))
}

impl Tx<'_> {
    pub(super) fn pop_out_top_app(&mut self, id: &TabId) -> Result<(), ActionError> {
        let source = self.require_listed_tab(id)?;
        let home = source.pin_home();
        if !crate::pin_share::is_top_app(&source)
            || !source.page.has_page()
            || source.url.is_empty()
            || !left_pinned_page(&source.url, home)
        {
            return Ok(());
        }
        let window = self.require_window(&source.window_id)?;
        let replacement = self.new_tab(
            &window.id,
            NewTab {
                url: Some(home.to_owned()),
                profile: Some(source.profile_id.clone()),
                container: source.container_id.clone(),
                background: true,
                index: Some(self.arrival_index(&window, &source.profile_id)),
                ..Default::default()
            },
        )?;
        self.swap_places(id, &replacement);
        if let Some(tile) = self.tab_mut(&replacement) {
            tile.custom_title = source.custom_title.clone();
            tile.custom_icon = source.custom_icon.clone();
            tile.tile_letters = source.tile_letters.clone();
            tile.reopen_at_pinned_url = source.reopen_at_pinned_url;
            tile.muted = source.muted;
            tile.zoom = source.zoom;
            tile.engine = source.engine;
            tile.unseen = false;
            tile.last_active_at = source.last_active_at;
        }
        for copy in crate::pin_share::frozen_copies_of(self.s, id) {
            if let Some(tab) = self.tab_mut(&copy.id) {
                tab.page = crate::pin_share::frozen_on(tab, &replacement);
            }
        }
        let return_to = window
            .active_tab_ids
            .get(&source.profile_id)
            .map(|shown| if shown == id { &replacement } else { shown })
            .and_then(|shown| self.shown_top_app(shown));
        if let Some(live) = self.tab_mut(id) {
            live.pin_key = Some(replacement.to_string());
            live.custom_title = None;
            live.custom_icon = None;
            live.tile_letters = None;
            live.reopen_at_pinned_url = None;
            live.close_return_to = return_to;
        }
        self.activate(id);
        self.out.tab = Some(id.clone());
        Ok(())
    }

    pub(super) fn toggle_reopen_at_pinned_url(&mut self, id: &TabId) -> Result<(), ActionError> {
        let tab = self.require_tab(id)?;
        let reopen = !reopens_at_pinned_url(&self.s.settings, &tab);
        if !self.s.in_pinned_container(id.as_str()) {
            return Err(ActionError::Invalid(
                "only a pinned tab reopens at its pinned URL",
            ));
        }
        let _ = self.edit_tab(id, Topics::TABS, false, |t| {
            t.reopen_at_pinned_url = Some(reopen)
        });
        self.out.counts.push((PINNED_REOPEN_CHOICES_CHANGED, 1));
        Ok(())
    }

    pub(crate) fn settle_pin_homes(&mut self, prev: &BrowserState) {
        if !Arc::ptr_eq(&self.s.splits, &prev.splits) {
            let splits = self.s.splits.clone();
            for id in splits.values().flat_map(|view| view.tab_ids()) {
                if self
                    .s
                    .tabs
                    .get(&id)
                    .is_some_and(|t| t.live.new_tab_home.is_some())
                    && let Some(t) = self.tab_mut(&id)
                {
                    t.live.new_tab_home = None;
                }
            }
        }
        let groups_changed = !Arc::ptr_eq(&self.s.groups, &prev.groups);
        if Arc::ptr_eq(&self.s.tabs, &prev.tabs) && !groups_changed {
            return;
        }
        let members = crate::groups::pinned_group_members(&self.s.groups);
        let rehome = |t: &Arc<Tab>| {
            let housed = t.pin.is_some() || members.contains(&t.id);
            if !housed && t.live_item.is_some() {
                return None;
            }
            let home = pin_home_of(t, housed);
            (home != t.pinned_url || (housed && t.live.new_tab_home.is_some()))
                .then(|| (t.id.clone(), home, housed))
        };
        let homed: Vec<_> = if groups_changed {
            self.s.tabs.values().filter_map(rehome).collect()
        } else {
            crate::state::changed_tab_ids(&self.s.tabs, &prev.tabs)
                .iter()
                .filter_map(|id| self.s.tabs.get(id))
                .filter_map(rehome)
                .collect()
        };
        for (id, home, housed) in homed {
            if let Some(t) = self.tab_mut(&id) {
                t.pinned_url = home;
                if housed {
                    t.live.new_tab_home = None;
                }
            }
        }
    }

    pub(crate) fn pinned_tabs_leave_live(&mut self, prev: &BrowserState) {
        if Arc::ptr_eq(&self.s.tabs, &prev.tabs) {
            return;
        }
        let left: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|t| {
                t.pin.is_some()
                    && t.live_item.is_some()
                    && prev
                        .tabs
                        .get(&t.id)
                        .is_none_or(|before| before.pin.is_none())
            })
            .map(|t| t.id.clone())
            .collect();
        for id in left {
            if let Some(t) = self.tab_mut(&id) {
                t.live_item = None;
            }
        }
    }
}
