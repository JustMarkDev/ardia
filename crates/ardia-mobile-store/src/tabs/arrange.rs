use std::collections::HashSet;

use super::{
    Delta, IncomingTab, OpenRequest, POSITION_STEP, Received, SharedTab, Tab, TabOrigin, TabPatch,
    TabSpaces, TabsData, by_position, end_position, insert_sorted, is_syncable_url, most_recent,
    position_between, recency_order, renumber,
};

impl TabsData {
    #[must_use]
    pub fn launch(mut open: Vec<Tab>, archived_count: u64) -> Self {
        open.sort_by(by_position);
        let selected_id = most_recent(open.iter()).map(|t| t.id.clone());
        let received_keys = open
            .iter()
            .filter(|t| t.origin == TabOrigin::Sent)
            .filter_map(|t| t.received_key.clone())
            .collect();
        Self {
            open,
            selected_id,
            archived_count,
            received_keys,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn find(&self, id: &str) -> Option<&Tab> {
        self.open
            .iter()
            .chain(self.privates.iter())
            .chain(self.archive.iter().flatten())
            .find(|t| t.id == id)
    }

    #[must_use]
    pub fn selected(&self) -> Option<&Tab> {
        let id = self.selected_id.as_deref()?;
        self.open
            .iter()
            .chain(self.privates.iter())
            .find(|t| t.id == id)
    }

    #[must_use]
    pub fn is_private_tab(&self, id: &str) -> bool {
        self.privates.iter().any(|t| t.id == id)
    }

    pub fn space_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.open
            .iter()
            .filter(|t| self.spaces.belongs(t.space_id.as_ref()))
    }

    #[must_use]
    pub fn deck_order(&self) -> Vec<Tab> {
        let all: Vec<&Tab> = self.space_tabs().chain(self.privates.iter()).collect();
        recency_order(&all, self.selected_id.as_deref())
    }

    #[must_use]
    pub fn tab_before(&self, id: &str) -> Option<Tab> {
        let closing_private = self.find(id).is_some_and(|t| t.is_private);
        let others: Vec<Tab> = self
            .deck_order()
            .into_iter()
            .filter(|t| t.id != id)
            .collect();
        others
            .iter()
            .rev()
            .find(|t| t.is_private == closing_private)
            .or_else(|| others.last())
            .cloned()
    }

    fn reselect_for_space(&mut self) {
        let shown_has = |id: &str| self.space_tabs().any(|t| t.id == id);
        if let Some(selected) = self.selected_id.as_deref()
            && (self.is_private_tab(selected) || shown_has(selected))
        {
            return;
        }
        self.selected_id = most_recent(self.space_tabs()).map(|t| t.id.clone());
    }

    pub fn set_spaces(&mut self, spaces: TabSpaces) -> bool {
        if self.spaces == spaces {
            return false;
        }
        self.spaces = spaces;
        self.reselect_for_space();
        true
    }

    pub(super) fn touch(&mut self, id: &str, now: i64, delta: &mut Delta) {
        if let Some(tab) = self.open.iter_mut().find(|t| t.id == id) {
            tab.last_active_ms = now;
            let copy = tab.clone();
            delta.put(&copy);
        } else if let Some(tab) = self.privates.iter_mut().find(|t| t.id == id) {
            tab.last_active_ms = now;
        }
    }

    pub fn select(&mut self, id: Option<&str>, now: i64, delta: &mut Delta) {
        if let Some(current) = self.selected().map(|t| t.id.clone())
            && Some(current.as_str()) != id
        {
            self.touch(&current, now.saturating_sub(1), delta);
        }
        self.selected_id = id.map(str::to_owned);
        if let Some(id) = id {
            self.touch(id, now, delta);
        }
    }

    pub fn move_to_space(&mut self, id: &str, space: Option<String>, delta: &mut Delta) {
        let Some(tab) = self.open.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tab.space_id == space {
            return;
        }
        tab.space_id = space;
        let copy = tab.clone();
        delta.put(&copy);
        self.reselect_for_space();
    }

    pub fn move_tabs_to_space(
        &mut self,
        ids: &[String],
        space: Option<&String>,
        delta: &mut Delta,
    ) {
        let mut moved = false;
        for tab in &mut self.open {
            if tab.space_id.as_ref() != space && ids.contains(&tab.id) {
                tab.space_id = space.cloned();
                delta.put(tab);
                moved = true;
            }
        }
        if moved {
            self.reselect_for_space();
        }
    }

    #[must_use]
    pub fn recently_closed(&self, limit: usize) -> Vec<Tab> {
        let mut seen = HashSet::new();
        self.undo
            .iter()
            .rev()
            .flat_map(|group| group.iter())
            .filter(|closed| !self.open.iter().any(|t| t.id == closed.tab.id))
            .filter(|closed| seen.insert(closed.tab.id.clone()))
            .take(limit)
            .map(|closed| {
                self.archive
                    .iter()
                    .flatten()
                    .find(|t| t.id == closed.tab.id)
                    .cloned()
                    .unwrap_or_else(|| closed.tab.clone())
            })
            .collect()
    }

    pub fn move_tab(&mut self, id: &str, before: Option<&str>, delta: &mut Delta) {
        if before == Some(id) {
            return;
        }
        let privately = self.is_private_tab(id);
        let list = if privately {
            &self.privates
        } else {
            &self.open
        };
        let Some(tab_idx) = list.iter().position(|t| t.id == id) else {
            return;
        };
        let mut shown_now: Vec<usize> = if privately {
            (0..list.len()).collect()
        } else {
            list.iter()
                .enumerate()
                .filter(|(_, t)| self.spaces.belongs(t.space_id.as_ref()))
                .map(|(i, _)| i)
                .collect()
        };
        let is_sorted = list.is_sorted_by(|a, b| by_position(a, b) != std::cmp::Ordering::Greater);
        if !is_sorted {
            shown_now.sort_by(|&a, &b| match (list.get(a), list.get(b)) {
                (Some(lhs), Some(rhs)) => by_position(lhs, rhs),
                _ => std::cmp::Ordering::Equal,
            });
        }
        let shown: Vec<usize> = shown_now
            .iter()
            .copied()
            .filter(|&i| i != tab_idx)
            .collect();
        let at = match before {
            None => Some(shown.len()),
            Some(before) => shown
                .iter()
                .position(|&i| list.get(i).is_some_and(|t| t.id == before)),
        };
        let Some(at) = at else {
            return;
        };
        if shown_now.get(at).copied() == Some(tab_idx) {
            return;
        }
        let lower_idx = at.checked_sub(1).and_then(|i| shown.get(i)).copied();
        let upper_idx = shown.get(at).copied();
        let between = position_between(
            lower_idx.and_then(|i| list.get(i)).map(|t| t.position),
            upper_idx.and_then(|i| list.get(i)).map(|t| t.position),
        );
        let list = if privately {
            &mut self.privates
        } else {
            &mut self.open
        };
        if let Some(position) = between {
            let mut moved = list.remove(tab_idx);
            moved.position = position;
            delta.put(&moved);
            let insert_at = list
                .iter()
                .position(|t| t.position > moved.position)
                .unwrap_or(list.len());
            list.insert(insert_at, moved);
            return;
        }
        let anchor_id = upper_idx
            .and_then(|i| list.get(i))
            .map(|t| (t.id.clone(), true))
            .or_else(|| {
                lower_idx
                    .and_then(|i| list.get(i))
                    .map(|t| (t.id.clone(), false))
            });
        let moved = list.remove(tab_idx);
        if !is_sorted {
            list.sort_by(by_position);
        }
        let anchor = match anchor_id {
            Some((target, true)) => list
                .iter()
                .position(|t| t.id == target)
                .unwrap_or(list.len()),
            Some((target, false)) => list
                .iter()
                .position(|t| t.id == target)
                .map_or(list.len(), |i| i.saturating_add(1)),
            None => list.len(),
        };
        list.insert(anchor.min(list.len()), moved);
        renumber(list);
        for t in list.iter() {
            delta.put(t);
        }
    }

    fn place_after(list: &mut [Tab], after: Option<&str>, delta: &mut Delta) -> f64 {
        let end = end_position(list);
        let Some(index) = after.and_then(|after| list.iter().position(|t| t.id == after)) else {
            return end;
        };
        let here = list.get(index).map(|t| t.position);
        let next = list.get(index.saturating_add(1)).map(|t| t.position);
        if let Some(between) = position_between(here, next) {
            return between;
        }
        renumber(list);
        for tab in list.iter() {
            delta.put(tab);
        }
        list.get(index)
            .map_or(end, |t| t.position + POSITION_STEP / 2.0)
    }

    pub fn open_tab(
        &mut self,
        request: &OpenRequest,
        now: i64,
        id: String,
        delta: &mut Delta,
    ) -> Tab {
        let opener = request
            .after
            .as_deref()
            .and_then(|after| self.find(after))
            .cloned();
        let after_private = request
            .after
            .as_deref()
            .is_some_and(|after| self.is_private_tab(after));
        let space_id = match &opener {
            Some(opener) if !opener.is_private => opener.space_id.clone(),
            _ => request.space_id.clone(),
        };
        let mut tab = Tab {
            id,
            url: request.url.clone(),
            title: request.title.clone().unwrap_or_default(),
            created_ms: now,
            last_active_ms: now,
            archived_at_ms: None,
            position: 0.0,
            space_id,
            favicon_url: None,
            theme_color: None,
            snapshot_file: None,
            origin: request.origin,
            received_key: request.received.as_ref().map(|r| r.key.clone()),
            received_from_device: request
                .received
                .as_ref()
                .and_then(|r| r.from_device.clone()),
            pinned_key: request.pinned_key.clone(),
            is_private: false,
        };
        let after = request.after.as_deref();
        if request.is_private || after_private {
            tab.is_private = true;
            tab.space_id = None;
            tab.pinned_key = None;
            tab.received_key = None;
            tab.received_from_device = None;
            let mut scratch = Delta::default();
            tab.position = Self::place_after(&mut self.privates, after, &mut scratch);
            insert_sorted(&mut self.privates, tab.clone());
        } else {
            tab.position = Self::place_after(&mut self.open, after, delta);
            insert_sorted(&mut self.open, tab.clone());
            if tab.origin == TabOrigin::Sent
                && let Some(key) = &tab.received_key
            {
                self.received_keys.insert(key.clone());
            }
            delta.put(&tab);
        }
        if request.selecting {
            self.select(Some(&tab.id), now, delta);
        }
        self.find(&tab.id).cloned().unwrap_or(tab)
    }

    pub fn update(&mut self, id: &str, patch: &TabPatch, delta: &mut Delta) -> bool {
        self.open
            .iter_mut()
            .chain(self.privates.iter_mut())
            .chain(self.archive.iter_mut().flatten())
            .find(|t| t.id == id)
            .is_some_and(|tab| patch_tab(tab, patch, delta))
    }

    pub fn update_live(
        &mut self,
        id: &str,
        patch: &TabPatch,
        delta: &mut Delta,
    ) -> Option<(bool, &Tab)> {
        let tab = self
            .open
            .iter_mut()
            .chain(self.privates.iter_mut())
            .find(|t| t.id == id)?;
        Some((patch_tab(tab, patch, delta), tab))
    }

    pub fn receive_tabs(
        &mut self,
        incoming: &[IncomingTab],
        known: &HashSet<String>,
        now: i64,
        new_id: &mut dyn FnMut() -> String,
        delta: &mut Delta,
    ) -> Vec<Tab> {
        let mut held: HashSet<String> = known.clone();
        held.extend(
            self.open
                .iter()
                .chain(self.archive.iter().flatten())
                .filter_map(|t| t.received_key.clone()),
        );
        let mut sorted: Vec<&IncomingTab> = incoming.iter().collect();
        sorted.sort_by_key(|t| t.sent_ms);
        let mut opened = Vec::new();
        for tab in sorted {
            if held.contains(&tab.key) || !is_syncable_url(&tab.url) {
                continue;
            }
            held.insert(tab.key.clone());
            let request = OpenRequest {
                title: Some(tab.title.clone()),
                selecting: false,
                space_id: tab.space_id.clone(),
                received: Some(Received {
                    key: tab.key.clone(),
                    from_device: tab.from_device.clone(),
                }),
                ..OpenRequest::new(tab.url.clone(), TabOrigin::Sent)
            };
            opened.push(self.open_tab(&request, now, new_id(), delta));
        }
        opened
    }

    pub fn add_shared_tab(
        &mut self,
        shared: &SharedTab,
        known: &HashSet<String>,
        now: i64,
        id: String,
        delta: &mut Delta,
    ) -> Option<Tab> {
        if known.contains(&shared.key) || !is_syncable_url(&shared.url) {
            return None;
        }
        if self
            .open
            .iter()
            .chain(self.archive.iter().flatten())
            .any(|t| t.received_key.as_deref() == Some(shared.key.as_str()))
        {
            return None;
        }
        let request = OpenRequest {
            title: Some(shared.title.clone()),
            selecting: shared.selecting,
            space_id: shared.space_id.clone(),
            received: Some(Received {
                key: shared.key.clone(),
                from_device: None,
            }),
            ..OpenRequest::new(shared.url.clone(), TabOrigin::Share)
        };
        Some(self.open_tab(&request, now, id, delta))
    }
}

fn patch_tab(tab: &mut Tab, patch: &TabPatch, delta: &mut Delta) -> bool {
    let mut changed = false;
    let set = |field: &mut String, value: &Option<String>| -> bool {
        if let Some(value) = value
            && field != value
        {
            field.clone_from(value);
            return true;
        }
        false
    };
    changed |= set(&mut tab.url, &patch.url);
    changed |= set(&mut tab.title, &patch.title);
    let set_optional = |field: &mut Option<String>, value: &Option<String>| -> bool {
        if value.is_some() && field != value {
            field.clone_from(value);
            return true;
        }
        false
    };
    changed |= set_optional(&mut tab.favicon_url, &patch.favicon_url);
    changed |= set_optional(&mut tab.theme_color, &patch.theme_color);
    changed |= set_optional(&mut tab.snapshot_file, &patch.snapshot_file);
    if !tab.is_private {
        changed |= set_optional(&mut tab.pinned_key, &patch.pinned_key);
    }
    if !changed {
        return false;
    }
    delta.put(tab);
    true
}
