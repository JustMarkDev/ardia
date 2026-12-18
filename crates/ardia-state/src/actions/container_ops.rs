use super::*;
use crate::profiles::Container;

fn container_name(name: &str) -> Result<String, ActionError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ActionError::Invalid("a container needs a name"));
    }
    Ok(name.to_owned())
}

fn container_icon(icon: Option<String>) -> Option<String> {
    icon.map(|icon| icon.trim().to_owned())
        .filter(|icon| !icon.is_empty())
}

impl Tx<'_> {
    pub(super) fn owned_container(
        &self,
        profile: &ProfileId,
        container: Option<ContainerId>,
    ) -> Option<ContainerId> {
        container.filter(|container| {
            self.s
                .profiles
                .get(profile)
                .is_some_and(|owner| owner.container(container).is_some())
        })
    }

    pub(super) fn settle_containers(&mut self, prev: &BrowserState) {
        if Arc::ptr_eq(&self.s.tabs, &prev.tabs) {
            return;
        }
        let stray: Vec<TabId> = crate::state::changed_tab_ids(&self.s.tabs, &prev.tabs)
            .into_iter()
            .filter(|id| {
                self.s.tabs.get(id).is_some_and(|tab| {
                    tab.container_id.is_some()
                        && self
                            .owned_container(&tab.profile_id, tab.container_id.clone())
                            .is_none()
                })
            })
            .collect();
        for id in &stray {
            if let Some(tab) = self.tab_mut(id) {
                tab.container_id = None;
                tab.live.new_tab_home = None;
            }
        }
    }

    fn container_profile_mut(&mut self, profile: &ProfileId) -> Result<&mut Profile, ActionError> {
        Arc::make_mut(&mut self.s.profiles)
            .get_mut(profile)
            .map(Arc::make_mut)
            .ok_or_else(|| ActionError::NoProfile(profile.to_string()))
    }

    fn note_containers(&mut self, profile: &ProfileId) {
        self.out.changes.note(Topics::PROFILES, false);
        push_unique(&mut self.out.changes.profiles, profile);
    }

    pub(super) fn create_container(
        &mut self,
        profile: &ProfileId,
        name: &str,
        color: ColorChoice,
        icon: Option<String>,
    ) -> Result<(), ActionError> {
        let name = container_name(name)?;
        let id = self.ids.container();
        self.container_profile_mut(profile)?
            .containers
            .push(Container {
                id,
                name,
                color,
                icon: container_icon(icon),
            });
        self.note_containers(profile);
        Ok(())
    }

    pub(super) fn update_container(
        &mut self,
        profile: &ProfileId,
        container: &ContainerId,
        name: &str,
        color: ColorChoice,
        icon: Option<String>,
    ) -> Result<(), ActionError> {
        let name = container_name(name)?;
        let target = self
            .container_profile_mut(profile)?
            .containers
            .iter_mut()
            .find(|c| c.id == *container)
            .ok_or_else(|| ActionError::NoContainer(container.to_string()))?;
        target.name = name;
        target.color = color;
        target.icon = container_icon(icon);
        self.note_containers(profile);
        Ok(())
    }

    pub(super) fn delete_container(
        &mut self,
        profile: &ProfileId,
        container: &ContainerId,
    ) -> Result<(), ActionError> {
        let owner = self.container_profile_mut(profile)?;
        if owner.container(container).is_none() {
            return Err(ActionError::NoContainer(container.to_string()));
        }
        owner.containers.retain(|c| c.id != *container);
        let stranded: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|t| t.profile_id == *profile && t.container_id.as_ref() == Some(container))
            .map(|t| t.id.clone())
            .collect();
        for id in &stranded {
            if let Some(tab) = self.tab_mut(id) {
                tab.container_id = None;
                tab.live.new_tab_home = None;
            }
        }
        let left_in = |snapshot: &TabSnapshot| {
            snapshot.profile_id == *profile && snapshot.container_id.as_ref() == Some(container)
        };
        if self.s.closed.snapshots().any(left_in) {
            for snapshot in self.closed_mut().snapshots_mut() {
                if left_in(snapshot) {
                    snapshot.container_id = None;
                }
            }
        }
        let parked = |park: &crate::closed::ParkedPins| {
            park.tabs.iter().any(|parked| left_in(&parked.snapshot))
        };
        if self.s.persisted.parked_pins.values().any(parked) {
            let persisted = Arc::make_mut(&mut self.s.persisted);
            for parked in persisted
                .parked_pins
                .values_mut()
                .flat_map(|park| &mut park.tabs)
            {
                if left_in(&parked.snapshot) {
                    parked.snapshot.container_id = None;
                }
            }
            self.out.changes.note(Topics::PINS, false);
        }
        self.note_containers(profile);
        Ok(())
    }

    pub(super) fn open_in_container(
        &mut self,
        profile: &ProfileId,
        container: Option<ContainerId>,
        window: Option<WindowId>,
        url: Option<String>,
        new_window: bool,
    ) -> Result<(), ActionError> {
        let owner = self
            .s
            .profiles
            .get(profile)
            .ok_or_else(|| ActionError::NoProfile(profile.to_string()))?;
        if let Some(missing) = container.as_ref().filter(|c| owner.container(c).is_none()) {
            return Err(ActionError::NoContainer(missing.to_string()));
        }
        let asked = window.filter(|id| {
            self.s
                .window(id.as_str())
                .is_some_and(|w| w.kind == WindowKind::Main)
        });
        let existing = asked
            .or_else(|| self.s.main_window_for(Some(profile)).cloned())
            .filter(|_| !new_window);
        let window = match existing {
            Some(window) => window,
            None => {
                let (window, _) =
                    self.open_bare_window(WindowKind::Main, Some(profile.clone()), None, true);
                self.out.window = Some(window.clone());
                window
            }
        };
        let tab = self.new_tab(
            &window,
            NewTab {
                url,
                profile: Some(profile.clone()),
                container,
                ..NewTab::default()
            },
        )?;
        if new_window {
            self.activate(&tab);
        }
        Ok(())
    }

    pub(super) fn move_tab_to_container(
        &mut self,
        tab: &TabId,
        container: Option<ContainerId>,
    ) -> Result<(), ActionError> {
        let current = self.require_tab(tab)?;
        let owner = self.s.profiles.get(&current.profile_id);
        if let Some(missing) = container
            .as_ref()
            .filter(|c| owner.is_none_or(|p| p.container(c).is_none()))
        {
            return Err(ActionError::NoContainer(missing.to_string()));
        }
        let copies: Vec<TabId> = self
            .s
            .tabs
            .values()
            .filter(|t| t.profile_id == current.profile_id && t.pin_key() == current.pin_key())
            .map(|t| t.id.clone())
            .collect();
        for copy in &copies {
            if let Some(t) = self.tab_mut(copy)
                && t.container_id != container
            {
                t.container_id = container.clone();
                t.live.new_tab_home = None;
            }
        }
        Ok(())
    }
}
