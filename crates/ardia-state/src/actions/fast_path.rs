use super::*;

impl BrowserState {
    pub(super) fn is_fast_activate(&self, action: &Action) -> bool {
        let Action::ActivateTab { tab: id } = action else {
            return false;
        };
        let Some(tab) = self.tabs.get(id) else {
            return false;
        };
        let Some(window) = self.windows.get(&tab.window_id) else {
            return false;
        };
        window.profile_id == tab.profile_id
            && !self.settings.share_tabs_across_windows
            && !self.persisted.parked_pins.contains_key(&tab.profile_id)
            && !tab.live.peek
            && tab.pin.is_none()
            && tab.pin_key.is_none()
            && tab.pinned_url.is_none()
            && tab.live_item.is_none()
            && tab.container_id.as_ref().is_none_or(|container| {
                self.profiles
                    .get(&tab.profile_id)
                    .is_some_and(|profile| profile.container(container).is_some())
            })
            && !self.in_pinned_container(id.as_str())
            && self.split_of(id.as_str()).is_none()
            && !self
                .tabs
                .values()
                .any(|t| matches!(t.page.kind, PageKind::Frozen { .. }))
            && ((self.persisted.top_apps_merged.is_empty()
                && !self.profiles.values().any(|p| p.share_top_apps))
                || self.persisted.top_apps_merged == top_app_mirror::circles_key(self))
    }

    pub(super) fn is_fast_live_update(&self, action: &Action) -> bool {
        let Action::UpdatePage { tab: id, update } = action else {
            return false;
        };
        if update.url.is_some() || update.engine_tab_id.is_some() || update.requested.is_some() {
            return false;
        }
        if self.settings.share_tabs_across_windows
            && (update.title.is_some() || update.favicon.is_some() || update.security.is_some())
        {
            return false;
        }
        let Some(tab) = self.tabs.get(id) else {
            return false;
        };
        tab.pin.is_none()
            && !tab.live.peek
            && tab.pin_key.is_none()
            && tab.live_item.is_none()
            && !self.in_pinned_container(id.as_str())
    }
}
