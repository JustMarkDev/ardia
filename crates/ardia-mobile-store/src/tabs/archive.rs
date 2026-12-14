use std::collections::HashSet;

use ardia_browsing_core::duplicates::{DuplicateCandidate, duplicate_ids};

use super::{
    AutoArchiveInterval, ClosedTab, Delta, Tab, TabsData, UNDO_LIMIT, end_position, insert_sorted,
    is_auto_archive_due, most_recent,
};

impl TabsData {
    pub fn archive_tabs(&mut self, ids: &[String], undoable: bool, now: i64, delta: &mut Delta) {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let closing: Vec<Tab> = self
            .open
            .iter()
            .filter(|t| set.contains(t.id.as_str()))
            .cloned()
            .collect();
        if closing.is_empty() {
            return;
        }
        if undoable {
            let selected = self.selected_id.clone();
            self.undo.push(
                closing
                    .iter()
                    .map(|tab| ClosedTab {
                        tab: tab.clone(),
                        was_selected: Some(&tab.id) == selected.as_ref(),
                    })
                    .collect(),
            );
            let overflow = self.undo.len().saturating_sub(UNDO_LIMIT);
            self.undo.drain(..overflow);
        }
        let shown: Vec<String> = self.space_tabs().map(|t| t.id.clone()).collect();
        let selected_index = self
            .selected_id
            .as_ref()
            .and_then(|selected| shown.iter().position(|id| id == selected));
        self.open.retain(|t| !set.contains(t.id.as_str()));
        let remaining: Vec<String> = shown
            .into_iter()
            .filter(|id| !set.contains(id.as_str()))
            .collect();
        let archived: Vec<Tab> = closing
            .iter()
            .map(|tab| Tab {
                archived_at_ms: Some(now),
                ..tab.clone()
            })
            .collect();
        for tab in &archived {
            delta.put(tab);
        }
        if let Some(archive) = &mut self.archive {
            let mut merged = archived.clone();
            merged.append(archive);
            merged.sort_by(|a, b| {
                b.archived_at_ms
                    .unwrap_or(0)
                    .cmp(&a.archived_at_ms.unwrap_or(0))
            });
            *archive = merged;
        }
        self.archived_count = self
            .archived_count
            .saturating_add(u64::try_from(archived.len()).unwrap_or(u64::MAX));
        if self.selected_id.as_deref().is_some_and(|s| set.contains(s)) {
            let neighbour = selected_index.and_then(|index| {
                let last = remaining.len().checked_sub(1)?;
                remaining.get(index.min(last)).cloned()
            });
            self.selected_id.clone_from(&neighbour);
            if let Some(neighbour) = neighbour {
                self.touch(&neighbour, now, delta);
            }
        }
        delta.ended_pages.extend(closing.into_iter().map(|t| t.id));
    }

    pub fn close_private_tabs(&mut self, ids: &[String], delta: &mut Delta) {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if !self.privates.iter().any(|t| set.contains(t.id.as_str())) {
            return;
        }
        let selected_index = self
            .selected_id
            .as_ref()
            .and_then(|selected| self.privates.iter().position(|t| &t.id == selected));
        let ended: Vec<String> = self
            .privates
            .iter()
            .filter(|t| set.contains(t.id.as_str()))
            .map(|t| t.id.clone())
            .collect();
        self.privates.retain(|t| !set.contains(t.id.as_str()));
        if self.selected_id.as_deref().is_some_and(|s| set.contains(s)) {
            self.selected_id = match selected_index {
                Some(index) if !self.privates.is_empty() => self
                    .privates
                    .get(index.min(self.privates.len().saturating_sub(1)))
                    .map(|t| t.id.clone()),
                _ => most_recent(self.space_tabs()).map(|t| t.id.clone()),
            };
        }
        delta.ended_pages.extend(ended);
    }

    pub fn close_tab(&mut self, id: &str, now: i64, delta: &mut Delta) {
        let ids = [id.to_owned()];
        if self.is_private_tab(id) {
            self.close_private_tabs(&ids, delta);
        } else {
            self.archive_tabs(&ids, true, now, delta);
        }
    }

    #[must_use]
    pub fn duplicate_ids(&self) -> Vec<String> {
        let candidates: Vec<DuplicateCandidate<'_>> = self
            .space_tabs()
            .map(|tab| DuplicateCandidate {
                id: &tab.id,
                url: &tab.url,
                last_active: tab.last_active_ms,
                held: tab.pinned_key.is_some(),
            })
            .collect();
        duplicate_ids(&candidates, self.selected_id.as_deref())
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    pub fn close_duplicates(&mut self, now: i64, delta: &mut Delta) -> Vec<String> {
        let ids = self.duplicate_ids();
        self.archive_tabs(&ids, true, now, delta);
        ids
    }

    pub fn close_all_private(&mut self, delta: &mut Delta) {
        let ids: Vec<String> = self.privates.iter().map(|t| t.id.clone()).collect();
        self.close_private_tabs(&ids, delta);
    }

    pub fn close_all(&mut self, now: i64, delta: &mut Delta) {
        self.close_all_private(delta);
        let ids: Vec<String> = self.space_tabs().map(|t| t.id.clone()).collect();
        self.archive_tabs(&ids, true, now, delta);
    }

    pub fn forget_all(&mut self, delta: &mut Delta) {
        delta.remove.extend(self.open.iter().map(|t| t.id.clone()));
        delta.ended_pages.extend(
            self.privates
                .iter()
                .chain(self.open.iter())
                .map(|t| t.id.clone()),
        );
        delta.clear_archived = true;
        self.open.clear();
        self.privates.clear();
        self.selected_id = None;
        self.undo.clear();
        if let Some(archive) = &mut self.archive {
            archive.clear();
        }
        self.archived_count = 0;
    }

    fn unarchive(&mut self, restored_id: &str) {
        let known = match &mut self.archive {
            Some(archive) => {
                let before = archive.len();
                archive.retain(|t| t.id != restored_id);
                before.saturating_sub(archive.len())
            }
            None => 1,
        };
        self.archived_count = self
            .archived_count
            .saturating_sub(u64::try_from(known.max(1)).unwrap_or(u64::MAX));
    }

    pub fn reopen_last_closed(&mut self, now: i64, delta: &mut Delta) -> Vec<String> {
        let Some(group) = self.undo.pop() else {
            return Vec::new();
        };
        self.reopen_group(group, now, delta)
    }

    pub fn reopen_closed(&mut self, id: &str, now: i64, delta: &mut Delta) -> Vec<String> {
        if self.open.iter().any(|t| t.id == id) {
            return Vec::new();
        }
        let Some(group_index) = self
            .undo
            .iter()
            .rposition(|group| group.iter().any(|closed| closed.tab.id == id))
        else {
            return Vec::new();
        };
        let Some(group) = self.undo.get_mut(group_index) else {
            return Vec::new();
        };
        let taken: Vec<ClosedTab> = group.extract_if(.., |closed| closed.tab.id == id).collect();
        self.undo.retain(|group| !group.is_empty());
        let Some(closed) = taken.into_iter().next() else {
            return Vec::new();
        };
        self.reopen_group(
            vec![ClosedTab {
                was_selected: true,
                ..closed
            }],
            now,
            delta,
        )
    }

    fn reopen_group(&mut self, group: Vec<ClosedTab>, now: i64, delta: &mut Delta) -> Vec<String> {
        let several = group.len() > 1;
        let mut reopened = Vec::new();
        let mut selection = None;
        for closed in group {
            if self.open.iter().any(|t| t.id == closed.tab.id) {
                continue;
            }
            let current = self
                .archive
                .iter()
                .flatten()
                .find(|t| t.id == closed.tab.id)
                .cloned()
                .unwrap_or_else(|| closed.tab.clone());
            let clash = self
                .open
                .iter()
                .any(|t| t.position.total_cmp(&closed.tab.position).is_eq());
            let end = end_position(&self.open);
            let tab = Tab {
                archived_at_ms: None,
                last_active_ms: if several {
                    closed.tab.last_active_ms
                } else {
                    now
                },
                position: if clash { end } else { closed.tab.position },
                ..current
            };
            self.unarchive(&tab.id);
            delta.put(&tab);
            reopened.push(tab.id.clone());
            if closed.was_selected {
                selection = Some(tab.id.clone());
            }
            insert_sorted(&mut self.open, tab);
        }
        if let Some(target) = selection.or_else(|| reopened.last().cloned()) {
            self.select(Some(&target), now, delta);
        }
        reopened
    }

    pub fn restore_archived(&mut self, archived: Tab, now: i64, delta: &mut Delta) -> bool {
        if archived.archived_at_ms.is_none() || self.open.iter().any(|t| t.id == archived.id) {
            return false;
        }
        let tab = Tab {
            archived_at_ms: None,
            position: end_position(&self.open),
            last_active_ms: now,
            is_private: false,
            ..archived
        };
        self.unarchive(&tab.id);
        for group in &mut self.undo {
            group.retain(|closed| closed.tab.id != tab.id);
        }
        self.undo.retain(|group| !group.is_empty());
        delta.put(&tab);
        let id = tab.id.clone();
        insert_sorted(&mut self.open, tab);
        self.select(Some(&id), now, delta);
        true
    }

    pub fn run_auto_archive(&mut self, interval: AutoArchiveInterval, now: i64, delta: &mut Delta) {
        let selected = self.selected_id.clone();
        let due: Vec<String> = self
            .open
            .iter()
            .filter(|t| {
                is_auto_archive_due(
                    t.last_active_ms,
                    now,
                    interval,
                    Some(&t.id) == selected.as_ref(),
                )
            })
            .map(|t| t.id.clone())
            .collect();
        if !due.is_empty() {
            self.archive_tabs(&due, false, now, delta);
        }
    }

    pub fn delete_archived(&mut self, ids: &[String], delta: &mut Delta) {
        let set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        if set.is_empty() {
            return;
        }
        let open: HashSet<&str> = self.open.iter().map(|t| t.id.as_str()).collect();
        let targets: Vec<String> = set
            .iter()
            .filter(|id| !open.contains(*id))
            .map(|id| (*id).to_owned())
            .collect();
        let removed = match &mut self.archive {
            Some(archive) => {
                let before = archive.len();
                archive.retain(|t| !set.contains(t.id.as_str()));
                before.saturating_sub(archive.len())
            }
            None => targets.len(),
        };
        for group in &mut self.undo {
            group.retain(|c| !set.contains(c.tab.id.as_str()));
        }
        self.undo.retain(|group| !group.is_empty());
        self.archived_count = self
            .archived_count
            .saturating_sub(u64::try_from(removed).unwrap_or(u64::MAX));
        delta.remove.extend(targets);
    }

    pub fn clear_archive(&mut self, delta: &mut Delta) {
        let open: HashSet<String> = self.open.iter().map(|t| t.id.clone()).collect();
        if let Some(archive) = &mut self.archive {
            archive.clear();
        }
        self.archived_count = 0;
        for group in &mut self.undo {
            group.retain(|c| open.contains(&c.tab.id));
        }
        self.undo.retain(|group| !group.is_empty());
        delta.clear_archived = true;
    }
}
