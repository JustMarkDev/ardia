use super::*;

impl BrowserState {
    pub fn apply(
        &mut self,
        action: Action,
        now: Millis,
        ids: &IdGen,
    ) -> Result<Outcome, ActionError> {
        if self.is_fast_live_update(&action) {
            let mut tx = Tx::new(self, now, ids);
            return tx.run_live_update(action);
        }
        if let Action::ActivateTab { tab } = &action
            && self.is_fast_activate(&action)
            && self.tabs[tab].page.has_page()
        {
            let windows = self.windows.clone();
            let mut tx = Tx::new(self, now, ids);
            tx.switch_to(tab);
            let out = std::mem::take(&mut tx.out);
            let prev = Self {
                windows,
                deselected: Arc::default(),
                ..self.clone()
            };
            return Ok(self.finish_settling(&prev, now, out, true));
        }
        let (next, out) = self.reduce(action, now, ids)?;
        *self = next;
        Ok(out)
    }

    pub(super) fn is_fast_activate(&self, action: &Action) -> bool {
        let Action::ActivateTab { tab: id } = action else {
            return false;
        };
        if self.settings.share_tabs_across_windows || self.frozen_count != 0 {
            return false;
        }
        let Some(tab) = self.tabs.get(id) else {
            return false;
        };
        let Some(window) = self.windows.get(&tab.window_id) else {
            return false;
        };
        window.profile_id == tab.profile_id
            && !self.persisted.parked_pins.contains_key(&tab.profile_id)
            && !tab.live.peek
            && tab.live_item.is_none()
            && tab.container_id.as_ref().is_none_or(|container| {
                self.profiles
                    .get(&tab.profile_id)
                    .is_some_and(|profile| profile.container(container).is_some())
            })
            && (self.windows.len() == 1
                || (self.plain_tab(tab) && self.split_of(id.as_str()).is_none()))
            && self.group_of(id.as_str()).is_none_or(|group| {
                !group.collapsed
                    && (group.parent_id.is_none()
                        || groups::ancestors(&self.groups, group.id.as_str())
                            .iter()
                            .all(|id| !self.groups[id].collapsed))
            })
            && ((self.persisted.top_apps_merged.is_empty()
                && !self.profiles.values().any(|p| p.share_top_apps))
                || self.persisted.top_apps_merged == top_app_mirror::circles_key(self))
    }

    fn plain_tab(&self, tab: &Tab) -> bool {
        tab.pin.is_none()
            && tab.pin_key.is_none()
            && tab.pinned_url.is_none()
            && tab.live_item.is_none()
            && !self.in_pinned_container(tab.id.as_str())
    }

    pub(super) fn is_fast_live_update(&self, action: &Action) -> bool {
        let Action::UpdatePage { tab: id, update } = action else {
            return false;
        };
        if update.url.is_some() || update.engine_tab_id.is_some() || update.requested.is_some() {
            return false;
        }
        let Some(tab) = self.tabs.get(id).filter(|t| !t.live.peek) else {
            return false;
        };
        if update.title.is_none() && update.favicon.is_none() {
            return true;
        }
        !self.settings.share_tabs_across_windows
            && ((self.windows.len() <= 1
                && (self.frozen_count == 0 || !crate::pin_share::is_top_app(tab)))
                || self.plain_tab(tab))
    }

    pub fn refresh_frozen_count(&mut self) {
        self.frozen_count = self.actual_frozen_count();
    }

    pub(super) fn actual_frozen_count(&self) -> usize {
        self.tabs
            .values()
            .filter(|t| matches!(t.page.kind, PageKind::Frozen { .. }))
            .count()
    }

    pub(super) fn update_frozen_count(&mut self, prev: &Self, changed: &[TabId]) {
        self.frozen_count = prev.frozen_count;
        for id in changed {
            let frozen = |s: &Self| {
                s.tabs
                    .get(id)
                    .is_some_and(|t| matches!(t.page.kind, PageKind::Frozen { .. }))
            };
            match (frozen(prev), frozen(self)) {
                (false, true) => self.frozen_count += 1,
                (true, false) => self.frozen_count -= 1,
                _ => {}
            }
        }
    }
}

impl Tx<'_> {
    pub(super) fn run_live_update(&mut self, action: Action) -> Result<Outcome, ActionError> {
        let Action::UpdatePage { tab, update } = action else {
            unreachable!()
        };
        if let Some(progress) = update.progress.filter(|p| p.is_finite())
            && update
                == (PageUpdate {
                    progress: Some(progress),
                    ..Default::default()
                })
        {
            let progress = progress.clamp(0.0, 1.0);
            if self.s.tabs[&tab].live.progress != progress
                && let Some(t) = self.tab_mut_as(&tab, Topics::LIVE, true)
            {
                t.live.progress = progress;
            }
            self.out.changes.page_details_only = true;
            self.out.changes.progress_only = true;
            return Ok(std::mem::take(&mut self.out));
        }
        let mirror = self.s.frozen_count != 0 && update.security.is_some();
        self.update_page(&tab, update)?;
        if mirror && !self.out.changes.tabs.is_empty() {
            let current = &self.s.tabs[&tab];
            if let PageKind::Frozen { holder } = &current.page.kind {
                if let Some(holder) = self.s.tabs.get(holder) {
                    let security = holder.live.security;
                    self.edit_tab(&tab, Topics::TABS, false, |t| t.live.security = security)?;
                }
            } else {
                let security = current.live.security;
                for copy in crate::pin_share::frozen_copies_of(self.s, &tab) {
                    self.edit_tab(&copy.id, Topics::TABS, false, |t| {
                        t.live.security = security
                    })?;
                }
            }
        }
        Ok(std::mem::take(&mut self.out))
    }
}

#[cfg(test)]
mod tests;
