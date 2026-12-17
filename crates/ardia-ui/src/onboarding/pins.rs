use std::collections::HashSet;

use ardia_state::actions::{Action, NewTab};
use ardia_state::model::TabPin;
use ardia_state::omnibox::url::host_of;
use ardia_state::windows::WindowKind;
use ardia_state::{ProfileId, WindowId};

use super::{OnboardingWindowView, copy, screens};
use crate::host::DispatchedNewTab;

const NEED_BROWSER_WINDOW: &str = "Open a browser window to pin your apps.";
const PIN_INCOMPLETE: &str = "Couldn't pin all selected apps. Try again.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PinTarget {
    pub(crate) window: WindowId,
    pub(crate) profile: ProfileId,
}

#[derive(Clone, Debug)]
pub(crate) struct TrackedPinEntry {
    pub(crate) key: String,
    pub(crate) dispatch: DispatchedNewTab,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrackedPin {
    Missing,
    Pending,
    Landed,
}

impl OnboardingWindowView {
    fn matching_sites(ids: &[String]) -> Vec<&'static copy::PinnableSite> {
        copy::PINNABLE_SITES
            .iter()
            .filter(|site| ids.iter().any(|id| id == site.id))
            .collect()
    }

    fn live_pin_target(&self, target: &PinTarget) -> bool {
        self.state
            .windows
            .get(&target.window)
            .is_some_and(|w| w.kind == WindowKind::Main && w.profile_id == target.profile)
    }

    fn tracked_pin_state(&self, profile: &ProfileId, id: &'static str) -> TrackedPin {
        let Some(entry) = self.pinned_keys.get(&(profile.clone(), id)) else {
            return TrackedPin::Missing;
        };
        let in_pinned_group: HashSet<&str> = self
            .state
            .groups
            .values()
            .filter(|g| g.pinned && g.profile_id == *profile)
            .flat_map(|g| g.tab_ids.iter().map(|tab| tab.as_str()))
            .collect();
        let mut found_blank = false;
        let landed_url = |u: &str| !u.is_empty() && u != "about:blank";
        for tab in self.state.tabs.values() {
            if tab.profile_id != *profile
                || tab.pin_key() != entry.key.as_str()
                || (tab.pin.is_none() && !in_pinned_group.contains(tab.id.as_str()))
            {
                continue;
            }
            if tab.pinned_url.as_deref().is_some_and(landed_url) || landed_url(&tab.url) {
                return TrackedPin::Landed;
            }
            found_blank = true;
        }
        if found_blank && entry.dispatch.is_pending() {
            TrackedPin::Pending
        } else {
            TrackedPin::Missing
        }
    }

    fn existing_pinned_key_for_host(
        &self,
        profile: &ProfileId,
        host: &str,
        exclude_key: &str,
    ) -> Option<String> {
        if host.is_empty() {
            return None;
        }
        let in_pinned_group: HashSet<&str> = self
            .state
            .groups
            .values()
            .filter(|g| g.pinned && g.profile_id == *profile)
            .flat_map(|g| g.tab_ids.iter().map(|tab| tab.as_str()))
            .collect();
        self.state
            .tabs
            .values()
            .find(|t| {
                t.pin_key() != exclude_key
                    && t.profile_id == *profile
                    && (t.pin.is_some() || in_pinned_group.contains(t.id.as_str()))
                    && host_of(t.pinned_url.as_deref().unwrap_or(&t.url)) == host
            })
            .map(|t| t.pin_key().to_owned())
    }

    pub(crate) fn ensure_pin_target(
        &mut self,
        ids: &[String],
    ) -> Result<Option<PinTarget>, &'static str> {
        if Self::matching_sites(ids).is_empty() {
            return Ok(None);
        }
        self.refresh_state();
        if self.target.is_none() {
            self.host.open_home_window(Some(self.profile()));
            self.refresh_state();
        }
        let window = self.target.clone().ok_or(NEED_BROWSER_WINDOW)?;
        let profile = self
            .state
            .windows
            .get(&window)
            .filter(|w| w.kind == WindowKind::Main)
            .map(|w| w.profile_id.clone())
            .ok_or(NEED_BROWSER_WINDOW)?;
        Ok(Some(PinTarget { window, profile }))
    }

    pub(crate) fn pin_sites_into(
        &mut self,
        target: &PinTarget,
        ids: &[String],
    ) -> Result<(), &'static str> {
        let wanted = Self::matching_sites(ids);
        if wanted.is_empty() {
            return Ok(());
        }
        self.refresh_state();
        if !self.live_pin_target(target) {
            return Err(NEED_BROWSER_WINDOW);
        }
        for site in &wanted {
            if screens::pinned_hosts(&self.state, &target.window).contains(&host_of(site.url)) {
                continue;
            }
            let tracked = self.tracked_pin_state(&target.profile, site.id);
            if tracked != TrackedPin::Missing {
                continue;
            }
            self.pinned_keys.remove(&(target.profile.clone(), site.id));
            if !self.live_pin_target(target) {
                return Err(NEED_BROWSER_WINDOW);
            }
            let created = self.host.dispatch_new_tab(
                target.window.clone(),
                NewTab {
                    url: Some(site.url.to_owned()),
                    profile: Some(target.profile.clone()),
                    background: true,
                    pin: Some(TabPin::TILE),
                    ..NewTab::default()
                },
            );
            self.refresh_state();
            if let Some(dispatch) = created
                && let Some(tab) = self.state.tabs.get(&dispatch.tab)
                && tab.profile_id == target.profile
                && tab.pin.is_some()
            {
                let pin_key = tab.pin_key().to_owned();
                let landed_host = host_of(tab.pinned_url.as_deref().unwrap_or(&tab.url));
                let tracked_key = if let Some(existing_key) =
                    self.existing_pinned_key_for_host(&target.profile, &landed_host, &pin_key)
                {
                    let duplicate = dispatch.tab.clone();
                    self.host.dispatch(Action::SetPin {
                        tab: duplicate.clone(),
                        pin: None,
                    });
                    self.host.dispatch(Action::CloseTabs {
                        tabs: vec![duplicate],
                        last_closes_window: false,
                    });
                    self.refresh_state();
                    existing_key
                } else {
                    pin_key
                };
                self.pinned_keys.insert(
                    (target.profile.clone(), site.id),
                    TrackedPinEntry {
                        key: tracked_key,
                        dispatch,
                    },
                );
            }
        }
        if !self.live_pin_target(target) {
            return Err(NEED_BROWSER_WINDOW);
        }
        let after = screens::pinned_hosts(&self.state, &target.window);
        if wanted.iter().any(|site| {
            !after.contains(&host_of(site.url))
                && self.tracked_pin_state(&target.profile, site.id) != TrackedPin::Landed
        }) {
            return Err(PIN_INCOMPLETE);
        }
        Ok(())
    }

    pub(crate) fn pin_sites(&mut self, ids: &[String]) -> Result<(), &'static str> {
        let Some(target) = self.ensure_pin_target(ids)? else {
            return Ok(());
        };
        self.pin_sites_into(&target, ids)
    }
}
