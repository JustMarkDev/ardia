use std::collections::HashSet;

use ardia_browsing_core::duplicates::{DuplicateCandidate, duplicate_ids};
use ardia_browsing_core::tab_lifecycle::{TabCommand, TabScope};

use super::{AutoArchiveInterval, Delta, Tab, TabsData};

impl TabsData {
    pub fn archive_tabs(&mut self, ids: &[String], undoable: bool, now: i64, delta: &mut Delta) {
        self.run_lifecycle(
            TabCommand::Close {
                ids: ids.to_vec(),
                scope: TabScope::Regular,
                undoable,
                now,
            },
            delta,
        );
    }

    pub fn close_private_tabs(&mut self, ids: &[String], delta: &mut Delta) {
        self.run_lifecycle(
            TabCommand::Close {
                ids: ids.to_vec(),
                scope: TabScope::Private,
                undoable: false,
                now: 0,
            },
            delta,
        );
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
    pub fn duplicate_ids(&self, in_use: &[String]) -> Vec<String> {
        let candidates: Vec<DuplicateCandidate<'_>> = self
            .space_tabs()
            .map(|tab| DuplicateCandidate {
                id: &tab.id,
                url: &tab.url,
                last_active: tab.last_active_ms,
                held: tab.pinned_key.is_some() || in_use.contains(&tab.id),
            })
            .collect();
        duplicate_ids(&candidates, self.selected_id.as_deref())
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    pub fn close_duplicates(
        &mut self,
        in_use: &[String],
        now: i64,
        delta: &mut Delta,
    ) -> Vec<String> {
        let ids = self.duplicate_ids(in_use);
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
        self.run_lifecycle(TabCommand::ForgetAll, delta);
    }

    pub(super) fn unarchive(&mut self, restored_id: &str) {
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
        self.run_lifecycle(TabCommand::ReopenLast { now }, delta)
            .reopened
            .into_iter()
            .map(|tab| tab.id)
            .collect()
    }

    pub fn reopen_closed(&mut self, id: &str, now: i64, delta: &mut Delta) -> Vec<String> {
        self.run_lifecycle(
            TabCommand::ReopenById {
                id: id.to_owned(),
                now,
            },
            delta,
        )
        .reopened
        .into_iter()
        .map(|tab| tab.id)
        .collect()
    }

    pub fn restore_archived(&mut self, archived: Tab, now: i64, delta: &mut Delta) -> bool {
        if archived.archived_at_ms.is_none() || self.open.iter().any(|t| t.id == archived.id) {
            return false;
        }
        let id = archived.id.clone();
        let space_id = archived.space_id.clone();
        !self
            .run_lifecycle_with_tab(
                TabCommand::RestoreArchived { id, space_id, now },
                Some(archived),
                delta,
            )
            .reopened
            .is_empty()
    }

    pub fn run_auto_archive(
        &mut self,
        interval: AutoArchiveInterval,
        in_use: Vec<String>,
        now: i64,
        delta: &mut Delta,
    ) {
        self.run_lifecycle(
            TabCommand::AutoArchive {
                interval,
                in_use,
                now,
            },
            delta,
        );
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
