use std::cmp::Ordering;
use std::collections::HashSet;

use crate::archive::is_auto_archive_due;

use super::{
    OpenTab, POSITION_STEP, ReopenedTab, SpaceFilter, TabCommand, TabEntry, TabLifecycle, TabScope,
    TabTransition, UndoEntry, after_close, after_reopen, end_position, position_between,
};

impl TabLifecycle {
    pub fn apply(&mut self, command: TabCommand) -> TabTransition {
        let mut transition = TabTransition {
            selected_id: self.selected_id.clone(),
            ..TabTransition::default()
        };
        match command {
            TabCommand::Open(open) => {
                self.apply_open(open, &mut transition);
            }
            TabCommand::Select { id, now } => {
                self.apply_select(id.as_deref(), now, &mut transition);
            }
            TabCommand::Close {
                ids,
                scope,
                undoable,
                now,
            } => match scope {
                TabScope::Regular => {
                    self.apply_close_regular(&ids, undoable, now, &mut transition);
                }
                TabScope::Private => {
                    self.apply_close_private(&ids, &mut transition);
                }
            },
            TabCommand::ReopenLast { now } => {
                if let Some(group) = self.undo.pop() {
                    self.apply_reopen_group(group, now, &mut transition);
                }
            }
            TabCommand::ReopenById { id, now } => {
                self.apply_reopen_by_id(&id, now, &mut transition);
            }
            TabCommand::RestoreArchived { id, space_id, now } => {
                self.apply_restore_archived(&id, space_id, now, &mut transition);
            }
            TabCommand::MoveBefore { id, before } => {
                self.apply_move_before(&id, before.as_deref(), &mut transition);
            }
            TabCommand::MoveToSpace { ids, space_id } => {
                self.apply_move_to_space(&ids, space_id.as_ref(), &mut transition);
            }
            TabCommand::SetSpaceFilter { filter } => {
                if self.space_filter != filter {
                    self.space_filter = filter;
                    self.reselect_for_space();
                    transition.changed = true;
                }
            }
            TabCommand::AutoArchive {
                interval,
                in_use,
                now,
            } => {
                let selected = self.selected_id.clone();
                let due: Vec<String> = self
                    .open
                    .iter()
                    .filter(|tab| {
                        !in_use.contains(&tab.id)
                            && is_auto_archive_due(
                                tab.last_active_ms,
                                now,
                                interval,
                                Some(&tab.id) == selected.as_ref(),
                            )
                    })
                    .map(|tab| tab.id.clone())
                    .collect();
                if !due.is_empty() {
                    self.apply_close_regular(&due, false, now, &mut transition);
                }
            }
            TabCommand::ForgetAll => {
                self.apply_forget_all(&mut transition);
            }
        }
        transition.selected_id.clone_from(&self.selected_id);
        transition
    }

    fn apply_open(&mut self, open: OpenTab, transition: &mut TabTransition) {
        let after = open.after.as_deref();
        let after_private = after.is_some_and(|after_id| self.is_private(after_id));
        let effective_scope = if open.scope == TabScope::Private || after_private {
            TabScope::Private
        } else {
            TabScope::Regular
        };
        let resolved_space = if effective_scope == TabScope::Private {
            None
        } else {
            after
                .and_then(|after_id| self.find(after_id))
                .filter(|opener| opener.scope == TabScope::Regular)
                .map_or(open.space_id, |opener| opener.space_id.clone())
        };
        let position = match effective_scope {
            TabScope::Private => {
                place_after(&mut self.privates, after, &mut transition.repositioned)
            }
            TabScope::Regular => place_after(&mut self.open, after, &mut transition.repositioned),
        };
        let entry = TabEntry {
            id: open.id.clone(),
            position,
            last_active_ms: open.now,
            space_id: resolved_space,
            scope: effective_scope,
        };
        match effective_scope {
            TabScope::Private => insert_sorted(&mut self.privates, entry.clone()),
            TabScope::Regular => insert_sorted(&mut self.open, entry.clone()),
        }
        transition.opened = Some(entry);
        transition.changed = true;
        if open.selecting {
            self.apply_select(Some(&open.id), open.now, transition);
        }
    }

    fn apply_select(&mut self, id: Option<&str>, now: i64, transition: &mut TabTransition) {
        if let Some(target) = id
            && self.find(target).is_none()
        {
            return;
        }
        if let Some(current) = self.selected_id.clone()
            && Some(current.as_str()) != id
        {
            self.touch(&current, now.saturating_sub(1), transition);
        }
        if self.selected_id.as_deref() != id {
            transition.changed = true;
        }
        self.selected_id = id.map(str::to_owned);
        if let Some(target) = id {
            self.touch(target, now, transition);
        }
    }

    fn touch(&mut self, id: &str, now: i64, transition: &mut TabTransition) {
        if let Some(tab) = self.open.iter_mut().find(|tab| tab.id == id) {
            tab.last_active_ms = now;
            record_touch(&mut transition.touched, id, now);
            transition.changed = true;
        } else if let Some(tab) = self.privates.iter_mut().find(|tab| tab.id == id) {
            tab.last_active_ms = now;
            record_touch(&mut transition.touched, id, now);
            transition.changed = true;
        }
    }

    fn apply_close_regular(
        &mut self,
        ids: &[String],
        undoable: bool,
        now: i64,
        transition: &mut TabTransition,
    ) {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let closing: Vec<TabEntry> = self
            .open
            .iter()
            .filter(|tab| set.contains(tab.id.as_str()))
            .cloned()
            .collect();
        if closing.is_empty() {
            return;
        }
        if undoable && self.policy.undo_limit > 0 {
            let selected = self.selected_id.as_deref();
            self.undo.push(
                closing
                    .iter()
                    .map(|tab| UndoEntry {
                        id: tab.id.clone(),
                        position: tab.position,
                        last_active_ms: tab.last_active_ms,
                        space_id: tab.space_id.clone(),
                        was_selected: selected == Some(tab.id.as_str()),
                    })
                    .collect(),
            );
            let overflow = self.undo.len().saturating_sub(self.policy.undo_limit);
            self.undo.drain(..overflow);
        }
        let surviving =
            surviving_before_selected(self.space_tabs(), self.selected_id.as_deref(), &set);
        self.open.retain(|tab| !set.contains(tab.id.as_str()));
        for tab in &closing {
            transition.archived.push((tab.id.clone(), now));
            transition.ended_pages.push(tab.id.clone());
        }
        if self.selected_id.as_deref().is_some_and(|s| set.contains(s)) {
            let neighbour = surviving.and_then(|gap| {
                let remaining: Vec<&str> = self.space_tabs().map(|tab| tab.id.as_str()).collect();
                after_close(&remaining, gap, self.policy.close_side, |_| 0, |_| true)
                    .copied()
                    .map(str::to_owned)
            });
            self.selected_id.clone_from(&neighbour);
            if let Some(neighbour) = neighbour {
                self.touch(&neighbour, now, transition);
            }
        }
        transition.changed = true;
    }

    fn apply_close_private(&mut self, ids: &[String], transition: &mut TabTransition) {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if !self
            .privates
            .iter()
            .any(|tab| set.contains(tab.id.as_str()))
        {
            return;
        }
        let surviving =
            surviving_before_selected(self.privates.iter(), self.selected_id.as_deref(), &set);
        let ended: Vec<String> = self
            .privates
            .iter()
            .filter(|tab| set.contains(tab.id.as_str()))
            .map(|tab| tab.id.clone())
            .collect();
        self.privates.retain(|tab| !set.contains(tab.id.as_str()));
        if self.selected_id.as_deref().is_some_and(|s| set.contains(s)) {
            self.selected_id = surviving
                .and_then(|gap| {
                    after_close(&self.privates, gap, self.policy.close_side, |_| 0, |_| true)
                })
                .or_else(|| most_recent(self.space_tabs()))
                .map(|tab| tab.id.clone());
        }
        transition.ended_pages.extend(ended);
        transition.changed = true;
    }

    fn apply_reopen_by_id(&mut self, id: &str, now: i64, transition: &mut TabTransition) {
        if self.open.iter().any(|tab| tab.id == id) {
            return;
        }
        let Some(group_index) = self
            .undo
            .iter()
            .rposition(|group| group.iter().any(|entry| entry.id == id))
        else {
            return;
        };
        let Some(group) = self.undo.get_mut(group_index) else {
            return;
        };
        let taken: Vec<UndoEntry> = group.extract_if(.., |entry| entry.id == id).collect();
        self.undo.retain(|group| !group.is_empty());
        let Some(entry) = taken.into_iter().next() else {
            return;
        };
        self.apply_reopen_group(
            vec![UndoEntry {
                was_selected: true,
                ..entry
            }],
            now,
            transition,
        );
    }

    fn apply_reopen_group(
        &mut self,
        group: Vec<UndoEntry>,
        now: i64,
        transition: &mut TabTransition,
    ) {
        let several = group.len() > 1;
        let mut reopened_ids = Vec::new();
        let mut selection_index = None;
        for closed in group {
            if self.open.iter().any(|tab| tab.id == closed.id) {
                continue;
            }
            let clash = self
                .open
                .iter()
                .any(|tab| tab.position.total_cmp(&closed.position).is_eq());
            let end = end_position(self.open.iter().map(|tab| tab.position));
            let position = if clash { end } else { closed.position };
            let last_active_ms = if several { closed.last_active_ms } else { now };
            if closed.was_selected {
                selection_index = Some(reopened_ids.len());
            }
            reopened_ids.push(closed.id.clone());
            let entry = TabEntry {
                id: closed.id.clone(),
                position,
                last_active_ms,
                space_id: closed.space_id.clone(),
                scope: TabScope::Regular,
            };
            insert_sorted(&mut self.open, entry);
            transition.reopened.push(ReopenedTab {
                id: closed.id,
                position,
                last_active_ms,
                space_id: closed.space_id,
            });
            transition.changed = true;
        }
        let selected = selection_index.and_then(|index| reopened_ids.get(index));
        if let Some(target) =
            after_reopen(&reopened_ids, None, selected, self.policy.reopen_fallback)
        {
            if self.space_filter.is_split()
                && let Some(tab) = self.find(target)
                && let Some(space) = self.space_filter.space_of(tab.space_id.as_ref()).cloned()
            {
                self.space_filter.current = Some(space);
            }
            self.apply_select(Some(target), now, transition);
        }
    }

    fn apply_restore_archived(
        &mut self,
        id: &str,
        space_id: Option<String>,
        now: i64,
        transition: &mut TabTransition,
    ) {
        if self.open.iter().any(|tab| tab.id == id) {
            return;
        }
        let position = end_position(self.open.iter().map(|tab| tab.position));
        for group in &mut self.undo {
            group.retain(|entry| entry.id != id);
        }
        self.undo.retain(|group| !group.is_empty());
        let entry = TabEntry {
            id: id.to_owned(),
            position,
            last_active_ms: now,
            space_id: space_id.clone(),
            scope: TabScope::Regular,
        };
        insert_sorted(&mut self.open, entry);
        transition.reopened.push(ReopenedTab {
            id: id.to_owned(),
            position,
            last_active_ms: now,
            space_id,
        });
        transition.changed = true;
        self.apply_select(Some(id), now, transition);
    }

    fn apply_move_before(
        &mut self,
        id: &str,
        before: Option<&str>,
        transition: &mut TabTransition,
    ) {
        if before == Some(id) {
            return;
        }
        let privately = self.is_private(id);
        let list = if privately {
            &self.privates
        } else {
            &self.open
        };
        let Some(tab_idx) = list.iter().position(|tab| tab.id == id) else {
            return;
        };
        let (shown_now, is_sorted) = visible_indices(list, privately, &self.space_filter);
        let shown: Vec<usize> = shown_now
            .iter()
            .copied()
            .filter(|&i| i != tab_idx)
            .collect();
        let at = match before {
            None => Some(shown.len()),
            Some(target) => shown
                .iter()
                .position(|&i| list.get(i).is_some_and(|tab| tab.id == target)),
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
            lower_idx.and_then(|i| list.get(i)).map(|tab| tab.position),
            upper_idx.and_then(|i| list.get(i)).map(|tab| tab.position),
        );
        let list = if privately {
            &mut self.privates
        } else {
            &mut self.open
        };
        if let Some(position) = between {
            let mut moved = list.remove(tab_idx);
            moved.position = position;
            transition.repositioned.push((moved.id.clone(), position));
            let insert_at = list
                .iter()
                .position(|tab| tab.position > moved.position)
                .unwrap_or(list.len());
            list.insert(insert_at, moved);
            transition.changed = true;
            return;
        }
        renumber_and_insert(list, tab_idx, lower_idx, upper_idx, is_sorted, transition);
    }

    fn apply_move_to_space(
        &mut self,
        ids: &[String],
        space_id: Option<&String>,
        transition: &mut TabTransition,
    ) {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut moved = false;
        for tab in &mut self.open {
            if set.contains(tab.id.as_str()) && tab.space_id.as_ref() != space_id {
                tab.space_id = space_id.cloned();
                transition
                    .reassigned_space
                    .push((tab.id.clone(), space_id.cloned()));
                moved = true;
            }
        }
        if moved {
            self.reselect_for_space();
            transition.changed = true;
        }
    }

    fn apply_forget_all(&mut self, transition: &mut TabTransition) {
        transition
            .removed_open
            .extend(self.open.iter().map(|tab| tab.id.clone()));
        transition.ended_pages.extend(
            self.privates
                .iter()
                .chain(self.open.iter())
                .map(|tab| tab.id.clone()),
        );
        transition.clear_archived = true;
        transition.changed = true;
        self.open.clear();
        self.privates.clear();
        self.selected_id = None;
        self.undo.clear();
    }

    fn reselect_for_space(&mut self) {
        let shown_has = |id: &str| self.space_tabs().any(|tab| tab.id == id);
        if let Some(selected) = self.selected_id.as_deref()
            && (self.is_private(selected) || shown_has(selected))
        {
            return;
        }
        self.selected_id = most_recent(self.space_tabs()).map(|tab| tab.id.clone());
    }
}

fn visible_indices(
    list: &[TabEntry],
    privately: bool,
    space_filter: &SpaceFilter,
) -> (Vec<usize>, bool) {
    let mut shown_now: Vec<usize> = if privately {
        (0..list.len()).collect()
    } else {
        list.iter()
            .enumerate()
            .filter(|(_, tab)| space_filter.belongs(tab.space_id.as_ref()))
            .map(|(i, _)| i)
            .collect()
    };
    let is_sorted = list.is_sorted_by(|a, b| by_position(a, b) != Ordering::Greater);
    if !is_sorted {
        shown_now.sort_by(|&a, &b| match (list.get(a), list.get(b)) {
            (Some(lhs), Some(rhs)) => by_position(lhs, rhs),
            _ => Ordering::Equal,
        });
    }
    (shown_now, is_sorted)
}

fn renumber_and_insert(
    list: &mut Vec<TabEntry>,
    tab_idx: usize,
    lower_idx: Option<usize>,
    upper_idx: Option<usize>,
    is_sorted: bool,
    transition: &mut TabTransition,
) {
    let anchor_id = upper_idx
        .and_then(|i| list.get(i))
        .map(|tab| (tab.id.clone(), true))
        .or_else(|| {
            lower_idx
                .and_then(|i| list.get(i))
                .map(|tab| (tab.id.clone(), false))
        });
    let moved = list.remove(tab_idx);
    if !is_sorted {
        list.sort_by(by_position);
    }
    let anchor = match anchor_id {
        Some((target, true)) => list
            .iter()
            .position(|tab| tab.id == target)
            .unwrap_or(list.len()),
        Some((target, false)) => list
            .iter()
            .position(|tab| tab.id == target)
            .map_or(list.len(), |i| i.saturating_add(1)),
        None => list.len(),
    };
    list.insert(anchor.min(list.len()), moved);
    renumber(list);
    for tab in list.iter() {
        transition.repositioned.push((tab.id.clone(), tab.position));
    }
    transition.changed = true;
}

fn surviving_before_selected<'a>(
    tabs: impl Iterator<Item = &'a TabEntry>,
    selected: Option<&str>,
    removed: &HashSet<&str>,
) -> Option<usize> {
    let selected = selected?;
    let mut count = 0usize;
    for tab in tabs {
        if tab.id == selected {
            return Some(count);
        }
        if !removed.contains(tab.id.as_str()) {
            count += 1;
        }
    }
    None
}

fn record_touch(touched: &mut Vec<(String, i64)>, id: &str, now: i64) {
    if let Some(existing) = touched.iter_mut().find(|(entry_id, _)| entry_id == id) {
        existing.1 = now;
    } else {
        touched.push((id.to_owned(), now));
    }
}

fn by_position(a: &TabEntry, b: &TabEntry) -> Ordering {
    a.position.total_cmp(&b.position)
}

fn most_recent<'a>(tabs: impl Iterator<Item = &'a TabEntry>) -> Option<&'a TabEntry> {
    tabs.fold(None, |best: Option<&TabEntry>, tab| match best {
        Some(best) if tab.last_active_ms <= best.last_active_ms => Some(best),
        _ => Some(tab),
    })
}

fn insert_sorted(list: &mut Vec<TabEntry>, tab: TabEntry) {
    list.retain(|existing| existing.id != tab.id);
    let index = list
        .iter()
        .position(|existing| existing.position > tab.position)
        .unwrap_or(list.len());
    list.insert(index, tab);
}

fn renumber(list: &mut [TabEntry]) {
    let mut position = 0.0;
    for tab in list {
        tab.position = position;
        position += POSITION_STEP;
    }
}

fn place_after(
    list: &mut [TabEntry],
    after: Option<&str>,
    repositioned: &mut Vec<(String, f64)>,
) -> f64 {
    let end = end_position(list.iter().map(|tab| tab.position));
    let Some(index) = after.and_then(|after_id| list.iter().position(|tab| tab.id == after_id))
    else {
        return end;
    };
    let here = list.get(index).map(|tab| tab.position);
    let next = list.get(index.saturating_add(1)).map(|tab| tab.position);
    if let Some(between) = position_between(here, next) {
        return between;
    }
    renumber(list);
    for tab in list.iter() {
        repositioned.push((tab.id.clone(), tab.position));
    }
    list.get(index)
        .map_or(end, |tab| tab.position + POSITION_STEP / 2.0)
}
