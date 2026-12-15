use super::*;
use crate::split_origins::{OriginGroup, PaneOrigin, PaneOrigins};

impl Tx<'_> {
    pub(super) fn lane_matches_origin(&self, anchor: &TabId, origin: &PaneOrigin) -> bool {
        let Some(lead) = self.s.tabs.get(anchor) else {
            return false;
        };
        if lead.pin.as_ref().is_some_and(TabPin::is_tile) {
            return false;
        }
        if lead.pin.as_ref().is_some_and(TabPin::is_row) {
            return origin.pin.as_ref().is_some_and(TabPin::is_row) && origin.groups.is_empty();
        }
        let anchor_group = self.s.group_of(anchor.as_str()).map(|g| &g.id);
        let origin_group = origin.groups.last().map(|g| &g.id);
        origin.pin.is_none() && anchor_group == origin_group
    }

    pub(super) fn capture_pane_origin(&self, tab_id: &TabId, anchor: &TabId) -> Option<PaneOrigin> {
        if tab_id == anchor {
            return None;
        }
        let lead = self.s.tabs.get(anchor)?;
        let tab = self.s.tabs.get(tab_id)?;
        if lead.pin.as_ref().is_some_and(TabPin::is_tile)
            || tab.pin.as_ref().is_some_and(TabPin::is_tile)
        {
            return None;
        }
        let mut group_ids: Vec<GroupId> = Vec::new();
        if let Some(inner) = self.s.group_of(tab_id.as_str()) {
            let mut chain = groups::ancestors(&self.s.groups, inner.id.as_str());
            chain.reverse();
            chain.push(inner.id.clone());
            group_ids = chain;
        }
        let lead_row = lead.pin.as_ref().is_some_and(TabPin::is_row);
        let tab_row = tab.pin.as_ref().is_some_and(TabPin::is_row);
        let lead_group = (!lead_row)
            .then(|| self.s.group_of(anchor.as_str()).map(|g| &g.id))
            .flatten();
        let tab_group = group_ids.last();
        let same_lane =
            (lead_row && tab_row) || (!lead_row && tab.pin.is_none() && lead_group == tab_group);
        if same_lane {
            return None;
        }
        self.pane_origin_snapshot(tab_id)
    }

    pub(super) fn pane_origin_snapshot(&self, tab_id: &TabId) -> Option<PaneOrigin> {
        let tab = self.s.tabs.get(tab_id)?;
        let mut group_ids: Vec<GroupId> = Vec::new();
        if let Some(inner) = self.s.group_of(tab_id.as_str()) {
            let mut chain = groups::ancestors(&self.s.groups, inner.id.as_str());
            chain.reverse();
            chain.push(inner.id.clone());
            group_ids = chain;
        }
        let w = self.s.windows.get(&tab.window_id)?;
        let index = w.tab_ids.iter().position(|t| t == tab_id)?;
        let before = index.checked_sub(1).and_then(|i| w.tab_ids.get(i)).cloned();
        let after = w.tab_ids.get(index + 1).cloned();
        let groups: Vec<OriginGroup> = group_ids
            .iter()
            .filter_map(|gid| self.s.groups.get(gid))
            .map(|g| OriginGroup::from_group(g))
            .collect();
        Some(PaneOrigin {
            pin: tab.pin.clone(),
            pinned_url: tab.pinned_url.clone(),
            pin_key: tab.pin_key.clone(),
            groups,
            before,
            after,
            index,
        })
    }

    pub(super) fn resolve_pane_origin(
        &self,
        tab_id: &TabId,
        anchor: &TabId,
        carried: Option<PaneOrigin>,
    ) -> Option<PaneOrigin> {
        match carried {
            Some(prev) => (!self.lane_matches_origin(anchor, &prev)).then_some(prev),
            None => self.capture_pane_origin(tab_id, anchor),
        }
    }

    pub(super) fn detach_from_splits(
        &mut self,
        leaving: &HashSet<TabId>,
    ) -> (PaneOrigins, Vec<(WindowId, TabId, PaneOrigin)>) {
        let touched: Vec<SplitId> = self
            .s
            .splits
            .values()
            .filter(|s| s.tab_ids().iter().any(|t| leaving.contains(t)))
            .map(|s| s.id.clone())
            .collect();
        let mut carried = PaneOrigins::new();
        let mut restores: Vec<(WindowId, TabId, PaneOrigin)> = Vec::new();
        for sid in touched {
            let Some(view) = self.s.splits.get(&sid).cloned() else {
                continue;
            };
            for (tab, origin) in &view.origins {
                if leaving.contains(tab) {
                    carried.insert(tab.clone(), origin.clone());
                }
            }
            let rest = view.without_panes(leaving);
            let dissolves = rest.pane_count() < 2;
            self.replace_split(&sid, Some(rest));
            if dissolves {
                for (tab, origin) in &view.origins {
                    if !leaving.contains(tab) {
                        restores.push((view.window_id.clone(), tab.clone(), origin.clone()));
                    }
                }
            }
        }
        (carried, restores)
    }

    pub(super) fn detach_closed_from_splits(&mut self, gone: &HashSet<TabId>) {
        let touched: Vec<SplitId> = self
            .s
            .splits
            .values()
            .filter(|s| s.tab_ids().iter().any(|t| gone.contains(t)))
            .map(|s| s.id.clone())
            .collect();
        if touched.is_empty() {
            return;
        }
        let mut restores: Vec<(WindowId, TabId, PaneOrigin)> = Vec::new();
        for sid in touched {
            let Some(view) = self.s.splits.get(&sid).cloned() else {
                continue;
            };
            let rest = view.without_panes(gone);
            let dissolves = rest.pane_count() < 2;
            self.replace_split(&sid, Some(rest));
            if dissolves {
                for (tab, origin) in &view.origins {
                    if !gone.contains(tab) {
                        restores.push((view.window_id.clone(), tab.clone(), origin.clone()));
                    }
                }
            }
        }
        self.restore_dissolved_origins(restores);
    }

    pub(super) fn detach_unloaded_from_splits(&mut self, leaving: &HashSet<TabId>) {
        let touched: Vec<SplitId> = self
            .s
            .splits
            .values()
            .filter(|s| s.tab_ids().iter().any(|t| leaving.contains(t)))
            .map(|s| s.id.clone())
            .collect();
        if touched.is_empty() {
            return;
        }
        let mut restores: Vec<(WindowId, TabId, PaneOrigin)> = Vec::new();
        for sid in touched {
            let Some(view) = self.s.splits.get(&sid).cloned() else {
                continue;
            };
            let rest = view.without_panes(leaving);
            let dissolves = rest.pane_count() < 2;
            self.replace_split(&sid, Some(rest));
            for (tab, origin) in &view.origins {
                if dissolves || leaving.contains(tab) {
                    restores.push((view.window_id.clone(), tab.clone(), origin.clone()));
                }
            }
        }
        self.restore_dissolved_origins(restores);
    }

    pub(super) fn update_pane_origin_url(&mut self, tab: &TabId, url: &str) {
        if let Some(split) = self.s.split_of(tab.as_str())
            && let Some(origin) = split.origins.get(tab)
            && origin.pinned_url.as_deref() != Some(url)
        {
            let id = split.id.clone();
            let mut updated = origin.clone();
            updated.pinned_url = Some(url.to_owned());
            self.set_pane_origin(&id, None, Some((tab.clone(), updated)));
        }
    }

    pub(super) fn set_pane_origin(
        &mut self,
        split: &SplitId,
        removed: Option<&TabId>,
        added: Option<(TabId, PaneOrigin)>,
    ) {
        if removed.is_none() && added.is_none() {
            return;
        }
        let Some(current) = self.s.splits.get(split).cloned() else {
            return;
        };
        let mut next = (*current).clone();
        if let Some(old) = removed {
            next.origins.shift_remove(old);
        }
        if let Some((tab, origin)) = added
            && next.contains(tab.as_str())
        {
            next.origins.insert(tab, origin);
        }
        if next.origins != current.origins {
            self.replace_split(split, Some(next));
        }
    }

    pub(super) fn restore_dissolved_origins(
        &mut self,
        restores: Vec<(WindowId, TabId, PaneOrigin)>,
    ) {
        if restores.is_empty() {
            return;
        }
        let mut by_window: IndexMap<WindowId, Vec<(TabId, PaneOrigin)>> = IndexMap::new();
        for (window, tab, origin) in restores {
            by_window.entry(window).or_default().push((tab, origin));
        }
        for (window, entries) in by_window {
            self.restore_pane_origins(&window, entries);
        }
    }

    pub(super) fn restore_pane_origins(
        &mut self,
        window: &WindowId,
        mut entries: Vec<(TabId, PaneOrigin)>,
    ) -> bool {
        entries.retain(|(tab_id, _)| {
            self.s
                .tabs
                .get(tab_id)
                .is_some_and(|t| t.window_id == *window && self.is_listed(tab_id))
        });
        if entries.is_empty() {
            return false;
        }
        entries.sort_by_key(|(_, origin)| std::cmp::Reverse(origin.index));
        for (tab_id, origin) in &entries {
            self.restore_single_origin(window, tab_id, origin);
        }
        let holding: Vec<GroupId> = self
            .s
            .groups
            .values()
            .filter(|g| entries.iter().any(|(t, _)| g.tab_ids.contains(t)))
            .map(|g| g.id.clone())
            .collect();
        self.dissolve_lone_groups(&holding);
        self.reorder_window(window);
        true
    }

    pub(super) fn restore_origin_pin(&mut self, tab_id: &TabId, origin: &PaneOrigin) {
        let Some(tab) = self.s.tabs.get(tab_id).cloned() else {
            return;
        };
        let pin = if tab.profile_id.is_incognito() {
            None
        } else {
            origin.pin.clone()
        };
        let pinned_url = pin.as_ref().and_then(|_| {
            origin
                .pinned_url
                .clone()
                .filter(|u| !u.is_empty())
                .or_else(|| (!tab.url.is_empty()).then(|| tab.url.clone()))
        });
        let pin_key = pin.as_ref().and_then(|_| origin.pin_key.clone());
        if let Some(t) = self.tab_mut(tab_id) {
            t.pin = pin;
            t.pinned_url = pinned_url;
            t.pin_key = pin_key;
        }
    }

    fn restore_single_origin(&mut self, window: &WindowId, tab_id: &TabId, origin: &PaneOrigin) {
        let Some(tab) = self.s.tabs.get(tab_id).cloned() else {
            return;
        };
        let left = groups::leave_groups(&self.s.groups, &HashSet::from([tab_id.clone()]));
        if left != *self.s.groups {
            self.set_groups(left);
        }
        let placement_group = if origin.groups.is_empty() {
            self.restore_origin_pin(tab_id, origin);
            None
        } else {
            let mut next = (*self.s.groups).clone();
            let existing_at = origin.groups.iter().rposition(|og| {
                next.get(&og.id)
                    .is_some_and(|g| g.window_id == tab.window_id && g.profile_id == tab.profile_id)
            });
            let target_gid = if existing_at == Some(origin.groups.len() - 1) {
                let gid = origin.groups[origin.groups.len() - 1].id.clone();
                if let Some(g) = next.get_mut(&gid)
                    && !g.tab_ids.contains(tab_id)
                {
                    Arc::make_mut(g).tab_ids.push(tab_id.clone());
                }
                groups::hold_in_ancestors(&mut next, &gid, std::slice::from_ref(tab_id));
                gid
            } else {
                let (mut parent_id, start_idx) = match existing_at {
                    Some(k) => (Some(origin.groups[k].id.clone()), k + 1),
                    None => (None, 0),
                };
                for og in &origin.groups[start_idx..] {
                    if parent_id.as_ref().is_some_and(|p| {
                        groups::depth(&next, p.as_str()) >= groups::MAX_GROUP_DEPTH
                    }) {
                        break;
                    }
                    let gid = if next.contains_key(&og.id) {
                        self.ids.group()
                    } else {
                        og.id.clone()
                    };
                    let pinned = match &parent_id {
                        Some(p) => next.get(p).is_some_and(|pg| pg.pinned),
                        None => og.pinned && !tab.profile_id.is_incognito(),
                    };
                    let mut group = TabGroup::new(
                        gid.clone(),
                        tab.window_id.clone(),
                        tab.profile_id.clone(),
                        vec![tab_id.clone()],
                        og.created_at,
                    );
                    group.name = og.name.clone();
                    group.icon = og.icon.clone();
                    group.color = og.color;
                    group.collapsed = og.collapsed;
                    group.pinned = pinned;
                    group.auto_ungroup = og.auto_ungroup;
                    group.pinned_opener_id = og.pinned_opener_id.clone();
                    group.pin_key = pinned.then(|| og.pin_key.clone()).flatten();
                    group.parent_id = parent_id.clone();
                    next.insert(gid.clone(), Arc::new(group));
                    parent_id = Some(gid);
                }
                let target_gid = parent_id.expect("at least one origin group");
                if let Some(g) = next.get_mut(&target_gid)
                    && !g.tab_ids.contains(tab_id)
                {
                    Arc::make_mut(g).tab_ids.push(tab_id.clone());
                }
                groups::hold_in_ancestors(&mut next, &target_gid, std::slice::from_ref(tab_id));
                target_gid
            };
            let target_pinned = next.get(&target_gid).is_some_and(|g| g.pinned);
            self.set_groups(next);
            let pinned_url = target_pinned
                .then(|| {
                    origin
                        .pinned_url
                        .clone()
                        .filter(|u| !u.is_empty())
                        .or_else(|| (!tab.url.is_empty()).then(|| tab.url.clone()))
                })
                .flatten();
            let pin_key = target_pinned.then(|| origin.pin_key.clone()).flatten();
            if let Some(t) = self.tab_mut(tab_id) {
                t.pin = None;
                t.pinned_url = pinned_url;
                t.pin_key = pin_key;
            }
            existing_at.map(|i| &origin.groups[i].id)
        };
        self.place_restored_tab(window, tab_id, origin, placement_group);
    }

    fn root_span_in(&self, order: &[TabId], anchor: &TabId) -> Option<(usize, usize)> {
        let pos = order.iter().position(|t| t == anchor)?;
        let Some(gid) = self.s.group_of(anchor.as_str()).map(|g| g.id.clone()) else {
            return Some((pos, pos));
        };
        let root_id = groups::root(&self.s.groups, gid.as_str()).unwrap_or(gid);
        let Some(root) = self.s.groups.get(&root_id) else {
            return Some((pos, pos));
        };
        let members: HashSet<&TabId> = root.tab_ids.iter().collect();
        let first = order
            .iter()
            .position(|t| members.contains(t))
            .unwrap_or(pos);
        let last = order
            .iter()
            .rposition(|t| members.contains(t))
            .unwrap_or(pos);
        Some((first, last))
    }

    fn place_restored_tab(
        &mut self,
        window: &WindowId,
        tab_id: &TabId,
        origin: &PaneOrigin,
        placement_group: Option<&GroupId>,
    ) {
        let Some(w) = self.s.windows.get(window) else {
            return;
        };
        let mut rest: Vec<TabId> = w.tab_ids.iter().filter(|t| *t != tab_id).cloned().collect();
        let insert_at = if let Some(group) = placement_group.and_then(|id| self.s.groups.get(id)) {
            let members: HashSet<&TabId> = group.tab_ids.iter().filter(|t| *t != tab_id).collect();
            origin
                .after
                .as_ref()
                .filter(|a| members.contains(a))
                .and_then(|a| rest.iter().position(|t| t == a))
                .or_else(|| {
                    origin
                        .before
                        .as_ref()
                        .filter(|b| members.contains(b))
                        .and_then(|b| rest.iter().position(|t| t == b).map(|i| i + 1))
                })
                .or_else(|| {
                    rest.iter()
                        .rposition(|t| members.contains(t))
                        .map(|i| i + 1)
                })
                .unwrap_or(rest.len())
        } else {
            let rank = self.lane_of(tab_id);
            origin
                .after
                .as_ref()
                .filter(|a| self.lane_of(a) == rank)
                .and_then(|a| self.root_span_in(&rest, a).map(|(first, _)| first))
                .or_else(|| {
                    origin
                        .before
                        .as_ref()
                        .filter(|b| self.lane_of(b) <= rank)
                        .and_then(|b| self.root_span_in(&rest, b).map(|(_, last)| last + 1))
                })
                .or_else(|| {
                    origin
                        .after
                        .as_ref()
                        .filter(|a| self.lane_of(a) >= rank)
                        .and_then(|a| self.root_span_in(&rest, a).map(|(first, _)| first))
                })
                .unwrap_or_else(|| origin.index.min(rest.len()))
        };
        let at = insert_at.min(rest.len());
        rest.insert(at, tab_id.clone());
        if rest != w.tab_ids
            && let Some(w) = self.window_mut(window)
        {
            w.tab_ids = rest;
        }
    }

    pub(super) fn remove_from_split(&mut self, tab: TabId) -> Result<(), ActionError> {
        let split = self
            .s
            .split_of(tab.as_str())
            .cloned()
            .ok_or(ActionError::Invalid("the tab isn't split"))?;
        let rest = split.without_panes(&HashSet::from([tab.clone()]));
        let panes = rest.tab_ids();
        let dissolves = rest.pane_count() < 2;
        self.replace_split(&split.id, Some(rest));
        let to_restore: Vec<(TabId, PaneOrigin)> = if dissolves {
            split
                .origins
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        } else {
            split
                .origins
                .get(&tab)
                .cloned()
                .map(|o| vec![(tab.clone(), o)])
                .unwrap_or_default()
        };
        let tab_restored = to_restore.iter().any(|(id, _)| *id == tab);
        if !to_restore.is_empty() {
            self.restore_pane_origins(&split.window_id, to_restore);
        }
        let pinned =
            dissolves || tab_restored || self.s.tabs.get(&tab).is_some_and(|t| t.pin.is_some());
        if let Some(w) = self.window_mut(&split.window_id).filter(|_| !pinned) {
            w.tab_ids.retain(|t| *t != tab);
            let after = panes
                .iter()
                .filter_map(|p| w.tab_ids.iter().position(|t| t == p))
                .max()
                .map_or(w.tab_ids.len(), |i| i + 1);
            w.tab_ids.insert(after, tab.clone());
        }
        self.reorder_window(&split.window_id);
        Ok(())
    }

    pub(super) fn unsplit(&mut self, split: SplitId) -> Result<(), ActionError> {
        let view = self.require_split(&split)?;
        let window = view.window_id.clone();
        let to_restore: Vec<(TabId, PaneOrigin)> = view
            .origins
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        self.replace_split(&split, None);
        if !to_restore.is_empty() {
            self.restore_pane_origins(&window, to_restore);
        }
        Ok(())
    }

    pub(super) fn affected_origin_tabs(&self, action: &Action) -> Vec<TabId> {
        if self.s.splits.is_empty() {
            return Vec::new();
        }
        match action {
            Action::SetPin { tab, .. } => vec![tab.clone()],
            Action::PinTabs { tabs, .. } | Action::DropPinnedRows { tabs, .. } => {
                crate::tidy::with_split_rows(self.s, tabs)
            }
            Action::CreateGroup { tabs, .. }
            | Action::GroupTabs { tabs, .. }
            | Action::AddToGroup { tabs, .. }
            | Action::DropIntoGroup { tabs, .. }
            | Action::RemoveFromGroups { tabs } => self.with_split_partners(tabs.clone()),
            Action::Ungroup { group }
            | Action::MoveGroup { group, .. }
            | Action::MoveGroupToWindow { group, .. }
            | Action::MoveGroupToProfile { group, .. } => self
                .s
                .groups
                .get(group)
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default(),
            Action::UpdateGroup { group, patch } if patch.pinned.is_some() => self
                .s
                .groups
                .get(group)
                .map(|g| g.tab_ids.clone())
                .unwrap_or_default(),
            Action::MoveTabsToProfile { tabs, .. } | Action::DropTabsInProfile { tabs, .. } => {
                tabs.clone()
            }
            _ => Vec::new(),
        }
    }

    pub(super) fn fill_pane(
        &mut self,
        split: &SplitId,
        pane: &TabId,
        tab: &TabId,
    ) -> Result<(), ActionError> {
        let current = self.require_split(split)?;
        let ids: Vec<TabId> = current
            .tab_ids()
            .into_iter()
            .map(|id| if id == *pane { tab.clone() } else { id })
            .collect();
        self.replace_split(split, Some(current.with_pane_ids(&ids)));
        Ok(())
    }

    pub(super) fn finish_replace_split_pane(
        &mut self,
        split: &SplitId,
        held: &Tab,
        pane: &TabId,
        tab: &TabId,
        track_origin: bool,
    ) -> Result<(), ActionError> {
        let (carried, dissolved) = self.detach_from_splits(&HashSet::from([tab.clone()]));
        let tab_origin = track_origin
            .then(|| self.resolve_pane_origin(tab, pane, carried.get(tab).cloned()))
            .flatten();
        self.join_lane(pane, std::slice::from_ref(tab));
        self.fill_pane(split, pane, tab)?;
        self.set_pane_origin(split, Some(pane), tab_origin.map(|o| (tab.clone(), o)));
        self.close_tabs(std::slice::from_ref(pane), false);
        self.restore_dissolved_origins(dissolved);
        self.reorder_window(&held.window_id);
        self.activate(tab);
        Ok(())
    }

    pub(super) fn clear_split_origins_for(&mut self, tabs: &[TabId]) {
        if tabs.is_empty() || self.s.splits.is_empty() {
            return;
        }
        let target: HashSet<&TabId> = tabs.iter().collect();
        let touched: Vec<SplitId> = self
            .s
            .splits
            .values()
            .filter(|s| s.origins.keys().any(|t| target.contains(t)))
            .map(|s| s.id.clone())
            .collect();
        for sid in touched {
            let Some(current) = self.s.splits.get(&sid).cloned() else {
                continue;
            };
            let mut next = (*current).clone();
            next.origins.retain(|t, _| !target.contains(t));
            self.replace_split(&sid, Some(next));
        }
    }
}
