use super::super::pin_mirror::{is_regular, pinned_section};
use super::*;

impl Tx<'_> {
    fn list_pins_of(&mut self, source: &WindowId, window: &WindowId, profile: &ProfileId) {
        if let Some(w) = self.s.windows.get(source).cloned() {
            let pins = pinned_section(self.s, &w, profile);
            let _ = self.conform(window, profile, &pins);
        }
    }

    pub(super) fn landing_before(
        &self,
        tabs: &[TabId],
        window: &WindowId,
        index: usize,
    ) -> Option<TabId> {
        let moving: HashSet<(&ProfileId, &str)> = tabs
            .iter()
            .filter(|id| self.s.in_pinned_container(id.as_str()))
            .filter_map(|id| self.s.tabs.get(id))
            .map(|t| (&t.profile_id, t.pin_key()))
            .collect();
        let w = self.s.windows.get(window)?;
        let from_index = w.tab_ids.iter().skip(index);
        from_index
            .filter_map(|id| self.s.tabs.get(id))
            .find(|t| !moving.contains(&(&t.profile_id, t.pin_key())))
            .map(|t| t.id.clone())
    }

    pub(in crate::actions) fn leave_splits(&mut self, id: &TabId, gone: &HashSet<TabId>) {
        let (mut carried, dissolved) = self.detach_from_splits(gone);
        if let Some(origin) = carried.shift_remove(id) {
            self.restore_origin_pin(id, &origin);
        }
        self.restore_dissolved_origins(dissolved);
    }

    pub(in crate::actions) fn swap_with_openers(&mut self, a: &TabId, b: &TabId) {
        let window_of = |id: &TabId| self.s.tabs.get(id).map(|t| t.window_id.clone());
        let windows = window_of(a).zip(window_of(b));
        self.swap_places(a, b);
        if let Some((a_window, b_window)) = windows {
            self.swap_openers((a, &a_window), (b, &b_window));
        }
    }

    fn swap_openers(
        &mut self,
        (a, a_window): (&TabId, &WindowId),
        (b, b_window): (&TabId, &WindowId),
    ) {
        if a_window == b_window {
            return;
        }
        let swapped = |window: &WindowId, id: &Option<TabId>| match id {
            Some(id) if id == a && window == a_window => Some(b.clone()),
            Some(id) if id == b && window == b_window => Some(a.clone()),
            _ => None,
        };
        let children: Vec<_> = self
            .s
            .tabs
            .values()
            .filter(|t| t.id != *a && t.id != *b)
            .map(|t| {
                let opener = swapped(&t.window_id, &t.opener_id);
                let back = swapped(&t.window_id, &t.close_return_to);
                (t.id.clone(), opener, back)
            })
            .filter(|(_, opener, back)| opener.is_some() || back.is_some())
            .collect();
        for (id, opener, back) in children {
            let _ = self.edit_tab(&id, Topics::TABS, false, |e| {
                e.opener_id = opener.or(e.opener_id.take());
                e.close_return_to = back.or(e.close_return_to.take());
            });
        }
    }

    pub(super) fn place_pins(
        &mut self,
        pins: &[TabId],
        window: &WindowId,
        before: Option<&TabId>,
    ) -> Result<(), ActionError> {
        let profile_of = |id: &TabId| self.s.tabs.get(id).map(|t| &t.profile_id);
        let placed = pins
            .first()
            .is_some_and(|pin| before.is_none_or(|b| profile_of(pin) == profile_of(b)));
        if placed {
            self.move_tabs(pins, window, before)?;
        }
        Ok(())
    }

    pub(super) fn moves_whole_window(&self, tabs: &[TabId]) -> Option<WindowId> {
        let source = &self.s.tabs.get(tabs.first()?)?.window_id;
        let w = self.s.windows.get(source)?;
        let whole = w.tab_ids.iter().all(|t| tabs.contains(t));
        whole.then(|| source.clone())
    }

    pub(super) fn close_emptied(&mut self, source: Option<WindowId>) {
        if let Some(source) = source.filter(|w| self.s.windows.contains_key(w)) {
            self.close_window(&source, false);
        }
    }

    pub(in crate::actions) fn move_lone_pin(
        &mut self,
        id: &TabId,
        window: &WindowId,
        index: usize,
    ) -> Result<bool, ActionError> {
        let tabs = std::slice::from_ref(id);
        let before = self.landing_before(tabs, window, index);
        let emptied = self.moves_whole_window(tabs);
        let Some(landed) = self.move_pin(id, window)? else {
            return Ok(false);
        };
        self.place_pins(&[landed], window, before.as_ref())?;
        self.close_emptied(emptied);
        Ok(true)
    }

    pub(super) fn move_pin(
        &mut self,
        id: &TabId,
        window: &WindowId,
    ) -> Result<Option<TabId>, ActionError> {
        let tab = self.require_listed_tab(id)?;
        let source = self.require_window(&tab.window_id)?;
        let regular = is_regular(Some(&source)) && is_regular(self.s.windows.get(window));
        if !regular || !self.s.in_pinned_container(id.as_str()) {
            return Ok(None);
        }
        if self.mirrored_copy(window, &tab).is_none() {
            self.list_pins_of(&source.id, window, &tab.profile_id);
        }
        let Some(copy) = self.mirrored_copy(window, &tab) else {
            return Ok(None);
        };
        let gone = HashSet::from([id.clone()]);
        self.settle_peeks(&gone);
        if self.s.split_of(copy.as_str()).is_none() {
            self.leave_splits(id, &gone);
            if !self.s.in_pinned_container(id.as_str()) {
                return Ok(None);
            }
        }
        let next = (source.active_tab_ids.get(&tab.profile_id) == Some(id))
            .then(|| self.successor(&source, &tab.profile_id, id, &gone))
            .flatten();
        if tab.page.has_page() && self.s.split_of(copy.as_str()).is_some() {
            self.swap_with_openers(id, &copy);
            self.activate(id);
        } else {
            self.activate(&copy);
        }
        let landed = self.s.windows[window].active_tab_ids[&tab.profile_id].clone();
        if let Some(next) = next
            && let Some(w) = self.window_mut(&source.id)
        {
            w.active_tab_ids.insert(tab.profile_id.clone(), next);
        }
        Ok(Some(landed))
    }
}
