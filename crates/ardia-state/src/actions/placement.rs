use super::*;

impl Tx<'_> {
    pub(super) fn reorder_window(&mut self, window: &WindowId) {
        let Some(w) = self.s.windows.get(window) else {
            return;
        };
        let index = groups::group_index_arc(&self.s.groups);
        let mut ordered = w.tab_ids.clone();
        let rank = |id: &TabId| {
            self.s
                .tabs
                .get(id)
                .map_or(2, |t| section_rank(t, &index.pinned))
        };
        if !ordered
            .windows(2)
            .all(|pair| rank(&pair[0]) <= rank(&pair[1]))
        {
            ordered.sort_by_key(rank);
        }
        let placed = groups::place_groups(ordered, &self.s.groups, window);
        let placed = self.splits_contiguous(placed, &index);
        if placed != w.tab_ids
            && let Some(w) = self.window_mut(window)
        {
            w.tab_ids = placed.clone();
        }
        if let Some(groups) = groups::synced_group_order(&self.s.groups, window, &placed) {
            self.set_groups(groups);
        }
    }

    pub(super) fn splits_contiguous(
        &self,
        mut tab_ids: Vec<TabId>,
        index: &groups::GroupIndex,
    ) -> Vec<TabId> {
        if self.s.splits.is_empty() {
            return tab_ids;
        }
        let mut pos: HashMap<TabId, usize> = tab_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.clone(), i))
            .collect();
        for split in self.s.splits.values() {
            let panes = split.tab_ids();
            if !panes.iter().all(|p| pos.contains_key(p)) {
                continue;
            }
            for rank in [1, 2] {
                let mut positioned: Vec<(usize, TabId)> = panes
                    .iter()
                    .filter_map(|t| {
                        let tab = self.s.tabs.get(t)?;
                        if section_rank(tab, &index.pinned) != rank {
                            return None;
                        }
                        Some((*pos.get(t)?, t.clone()))
                    })
                    .collect();
                if positioned.len() <= 1 {
                    continue;
                }
                positioned.sort_unstable_by_key(|(i, _)| *i);
                let contiguous = positioned
                    .last()
                    .zip(positioned.first())
                    .is_some_and(|((high, _), (low, _))| high - low + 1 == positioned.len());
                let block: Vec<TabId> = positioned.into_iter().map(|(_, id)| id).collect();
                let mut inside_group: Option<&GroupId> = None;
                let mut mixed_groups = false;
                let mut has_outside = false;
                for t in &block {
                    match index.innermost.get(t) {
                        Some(gid) => match inside_group {
                            None => inside_group = Some(gid),
                            Some(prev) if prev != gid => mixed_groups = true,
                            _ => {}
                        },
                        None => has_outside = true,
                    }
                }
                let placed_around_group = if !mixed_groups
                    && has_outside
                    && let Some(gid) = inside_group
                    && let Some(group) = self.s.groups.get(gid)
                {
                    let members: HashSet<&TabId> = group.tab_ids.iter().collect();
                    let spots: Vec<usize> = tab_ids
                        .iter()
                        .enumerate()
                        .filter_map(|(i, t)| members.contains(t).then_some(i))
                        .collect();
                    let (Some(&low), Some(&high)) = (spots.first(), spots.last()) else {
                        continue;
                    };
                    let block_set: HashSet<&TabId> = block.iter().collect();
                    let touches_left = block_set.contains(&tab_ids[low]);
                    let touches_right = block_set.contains(&tab_ids[high]);
                    if touches_left != touches_right {
                        let inside: Vec<TabId> = block
                            .iter()
                            .filter(|t| members.contains(t))
                            .cloned()
                            .collect();
                        let outside: Vec<TabId> = block
                            .iter()
                            .filter(|t| !members.contains(t))
                            .cloned()
                            .collect();
                        let mut rest: Vec<TabId> = tab_ids
                            .iter()
                            .filter(|t| !block_set.contains(t))
                            .cloned()
                            .collect();
                        if touches_left {
                            let anchor = tab_ids[low..=high]
                                .iter()
                                .find(|t| !block_set.contains(t))
                                .and_then(|t| rest.iter().position(|id| id == t))
                                .unwrap_or(0);
                            let mut ordered = outside;
                            ordered.extend(inside);
                            rest.splice(anchor..anchor, ordered);
                        } else {
                            let anchor = tab_ids[low..=high]
                                .iter()
                                .rev()
                                .find(|t| !block_set.contains(t))
                                .and_then(|t| rest.iter().position(|id| id == t))
                                .map_or(rest.len(), |i| i + 1);
                            let mut ordered = inside;
                            ordered.extend(outside);
                            rest.splice(anchor..anchor, ordered);
                        }
                        tab_ids = rest;
                        for (i, id) in tab_ids.iter().enumerate() {
                            if let Some(slot) = pos.get_mut(id) {
                                *slot = i;
                            }
                        }
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if !placed_around_group && !contiguous {
                    tab_ids = groups::place_block(&tab_ids, &block);
                    for (i, id) in tab_ids.iter().enumerate() {
                        if let Some(slot) = pos.get_mut(id) {
                            *slot = i;
                        }
                    }
                }
            }
        }
        tab_ids
    }

    pub(super) fn with_split_partners(&self, ids: Vec<TabId>) -> Vec<TabId> {
        let mut out = ids.clone();
        for id in &ids {
            if let Some(split) = self.s.split_of(id.as_str()) {
                for pane in split.tab_ids() {
                    if self.lane_of(&pane) == self.lane_of(id) {
                        push_unique(&mut out, &pane);
                    }
                }
            }
        }
        out
    }

    pub(super) fn lane_of(&self, id: &TabId) -> u8 {
        self.s.tabs.get(id).map_or(2, |t| match &t.pin {
            Some(TabPin::Tile { .. }) => 0,
            Some(TabPin::Row) => 1,
            None if groups::group_index_arc(&self.s.groups)
                .pinned
                .contains(&t.id) =>
            {
                1
            }
            None => 2,
        })
    }

    pub(super) fn join_lane(&mut self, anchor: &TabId, newcomers: &[TabId]) {
        let Some(lead) = self.s.tabs.get(anchor).cloned() else {
            return;
        };
        if lead.pin.as_ref().is_some_and(TabPin::is_tile) {
            return;
        }
        let row = lead.pin.as_ref().is_some_and(TabPin::is_row);
        let group = (!row)
            .then(|| self.s.group_of(anchor.as_str()).map(|g| g.id.clone()))
            .flatten();
        for id in newcomers.iter().filter(|t| *t != anchor) {
            let Some(tab) = self.s.tabs.get(id).cloned() else {
                continue;
            };
            if row {
                if !tab.pin.as_ref().is_some_and(TabPin::is_row) {
                    let _ = self.set_pin(id, Some(TabPin::Row));
                }
                continue;
            }
            if tab.pin.is_some() {
                let _ = self.set_pin(id, None);
            }
            if self.s.group_of(id.as_str()).map(|g| g.id.clone()) != group {
                let mut next = groups::leave_groups(&self.s.groups, &HashSet::from([id.clone()]));
                if let Some(target) = group.as_ref()
                    && let Some(g) = next.get_mut(target)
                {
                    Arc::make_mut(g).tab_ids.push(id.clone());
                    groups::hold_in_ancestors(&mut next, target, std::slice::from_ref(id));
                }
                self.set_groups(next);
            }
        }
    }

    pub(super) fn first_regular(&self, w: &BrowserWindow, profile: &ProfileId) -> usize {
        w.tab_ids
            .iter()
            .position(|id| {
                self.s
                    .tabs
                    .get(id)
                    .is_some_and(|t| &t.profile_id == profile)
                    && !self.s.in_pinned_container(id.as_str())
            })
            .unwrap_or(w.tab_ids.len())
    }

    pub(super) fn outside_split(&self, w: &BrowserWindow, index: usize) -> usize {
        let (Some(before), Some(after)) = (
            index.checked_sub(1).and_then(|i| w.tab_ids.get(i)),
            w.tab_ids.get(index),
        ) else {
            return index;
        };
        match self.s.split_of(before.as_str()) {
            Some(split) if split.contains(after.as_str()) => split
                .tab_ids()
                .iter()
                .filter_map(|p| w.tab_ids.iter().position(|t| t == p))
                .max()
                .map_or(index, |i| i + 1),
            _ => index,
        }
    }

    pub(super) fn after_panes(&self, w: &BrowserWindow, tab: &TabId) -> usize {
        let panes = self
            .s
            .split_of(tab.as_str())
            .map_or_else(|| vec![tab.clone()], |s| s.tab_ids());
        panes
            .iter()
            .filter_map(|p| w.tab_ids.iter().position(|t| t == p))
            .max()
            .map_or(w.tab_ids.len(), |i| i + 1)
    }

    pub(super) fn after_panes_in_section(&self, w: &BrowserWindow, tab: &TabId) -> usize {
        let rank = self.lane_of(tab);
        let panes = self
            .s
            .split_of(tab.as_str())
            .map_or_else(|| vec![tab.clone()], |s| s.tab_ids());
        panes
            .iter()
            .filter(|p| self.lane_of(p) == rank)
            .filter_map(|p| w.tab_ids.iter().position(|t| t == p))
            .max()
            .map_or(w.tab_ids.len(), |i| i + 1)
    }

    pub(super) fn insertion_index(&self, w: &BrowserWindow, tab: &Tab, background: bool) -> usize {
        let opener = tab
            .opener_id
            .as_ref()
            .and_then(|o| self.s.tabs.get(o))
            .filter(|o| o.window_id == w.id && o.profile_id == tab.profile_id);
        let index = match opener {
            Some(opener) if !self.s.in_pinned_container(opener.id.as_str()) => {
                let at = self.after_panes(w, &opener.id);
                let genius = crate::strip_mode::genius_strip(self.s, w.id.as_str());
                if background || genius {
                    self.after_family(w, tab, at, &opener.id, genius)
                } else {
                    at
                }
            }
            Some(opener) => {
                let gathered = self.s.groups.values().find(|g| {
                    g.pinned_opener_id.as_ref() == Some(&opener.id)
                        && g.profile_id == tab.profile_id
                        && !g.tab_ids.is_empty()
                });
                match gathered.and_then(|g| {
                    g.tab_ids
                        .iter()
                        .filter_map(|t| w.tab_ids.iter().position(|x| x == t))
                        .max()
                }) {
                    Some(last) => last + 1,
                    None => {
                        let start = self.first_regular(w, &tab.profile_id);
                        self.after_family(w, tab, start, &opener.id, false)
                    }
                }
            }
            None => {
                let position = if background {
                    self.s.settings.new_tab_position
                } else {
                    crate::strip_mode::new_tab_position_in(self.s, w.id.as_str())
                };
                self.position_index(w, &tab.profile_id, position)
            }
        };
        self.outside_split(w, index)
    }

    pub(super) fn arrival_index(&self, w: &BrowserWindow, profile: &ProfileId) -> usize {
        let position = crate::strip_mode::new_tab_position_in(self.s, w.id.as_str());
        self.outside_split(w, self.position_index(w, profile, position))
    }

    fn position_index(
        &self,
        w: &BrowserWindow,
        profile: &ProfileId,
        position: NewTabPosition,
    ) -> usize {
        match position {
            NewTabPosition::Top => self.first_regular(w, profile),
            NewTabPosition::NextToCurrent => match w
                .active_tab_ids
                .get(profile)
                .and_then(|a| self.s.tabs.get(a))
            {
                Some(active) if !self.s.in_pinned_container(active.id.as_str()) => {
                    self.after_panes(w, &active.id)
                }
                _ => self.first_regular(w, profile),
            },
            NewTabPosition::Bottom => w.tab_ids.len(),
        }
    }

    pub(super) fn after_family(
        &self,
        w: &BrowserWindow,
        tab: &Tab,
        from: usize,
        opener: &TabId,
        by_link: bool,
    ) -> usize {
        let mut family: HashSet<TabId> = HashSet::from([opener.clone()]);
        let group = self
            .s
            .tabs
            .get(opener)
            .filter(|o| o.window_id == w.id && !self.s.in_pinned_container(opener.as_str()))
            .and_then(|_| self.s.group_of(opener.as_str()))
            .map(|g| g.id.clone());
        let mut index = from;
        for (i, id) in w.tab_ids.iter().enumerate().skip(from) {
            let Some(t) = self.s.tabs.get(id) else {
                continue;
            };
            if t.profile_id != tab.profile_id {
                continue;
            }
            let parent = t
                .opener_id
                .as_ref()
                .or(by_link.then_some(t.link_opener_id.as_ref()).flatten());
            let in_family = parent.is_some_and(|o| family.contains(o))
                && self.s.group_of(id.as_str()).map(|g| g.id.clone()) == group;
            if !in_family {
                break;
            }
            family.insert(id.clone());
            index = i + 1;
        }
        index
    }
}

impl Tx<'_> {
    pub(super) fn arrange_tabs(
        &mut self,
        window: &WindowId,
        tabs: &[TabId],
        moved: Vec<TabId>,
    ) -> Result<(), ActionError> {
        let w = self.require_window(window)?;
        let wanted: HashSet<&TabId> = tabs.iter().collect();
        let all_in_window = if tabs.len() > 8 {
            let present: HashSet<&TabId> = w.tab_ids.iter().collect();
            tabs.iter().all(|t| present.contains(t))
        } else {
            tabs.iter().all(|t| w.tab_ids.contains(t))
        };
        if wanted.len() != tabs.len() || !all_in_window {
            return Err(ActionError::Invalid("those tabs aren't all in this window"));
        }
        let mut next = tabs.iter();
        let arranged: Vec<TabId> = w
            .tab_ids
            .iter()
            .map(|t| {
                if wanted.contains(t) {
                    next.next().cloned().unwrap_or_else(|| t.clone())
                } else {
                    t.clone()
                }
            })
            .collect();
        if arranged == w.tab_ids {
            return Ok(());
        }
        if let Some(w) = self.window_mut(window) {
            w.tab_ids = arranged;
        }
        self.sidebar_moves
            .extend(moved.into_iter().filter(|t| wanted.contains(t)));
        self.reorder_window(window);
        Ok(())
    }
}
