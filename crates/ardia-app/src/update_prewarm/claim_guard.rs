use std::sync::Arc;
use std::time::Instant;

use super::{PendingSlot, STALE_AFTER, StagedCopy, State};

#[derive(Clone, Copy, Default)]
pub(super) struct ClaimGuard<'a> {
    pub(super) epoch: Option<u64>,
    pub(super) install: Option<&'a Arc<PendingSlot>>,
    pub(super) once_per_copy: bool,
    pub(super) rerun_completed_by: Option<Instant>,
}

impl ClaimGuard<'_> {
    pub(super) fn prompt(now: Instant) -> Self {
        Self {
            rerun_completed_by: now.checked_sub(STALE_AFTER),
            ..Default::default()
        }
    }

    pub(super) fn blocks(&self, state: &State, copy: &StagedCopy) -> bool {
        self.epoch.is_some_and(|epoch| epoch != state.epoch)
            || self.install.is_some_and(|install| !install.is_waiting())
            || (self.once_per_copy && state.started.contains(copy))
            || state.install_queued_for(&copy.version)
            || state.running.as_ref() == Some(copy)
            || state.completed.as_ref().is_some_and(|(done, at)| {
                done == copy && self.rerun_completed_by.is_none_or(|by| *at > by)
            })
    }
}
