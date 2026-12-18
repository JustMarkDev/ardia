use std::sync::Arc;
use std::time::Instant;

use super::{PREWARMER, PendingSlot, STALE_AFTER, StagedCopy, State};

pub fn warm(version: &str) {
    PREWARMER.find_in_background(version, ClaimGuard::default());
}

pub fn warm_for_prompt(version: &str) {
    PREWARMER.find_in_background(version, ClaimGuard::prompt(Instant::now()));
}

pub(crate) fn refresh_for_intent(version: &str) {
    let guard = PREWARMER
        .state
        .try_lock()
        .and_then(|mut state| ClaimGuard::intent(&mut state, version, Instant::now()));
    if let Some(guard) = guard {
        PREWARMER.find_in_background(version, guard);
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct ClaimGuard<'a> {
    pub(super) epoch: Option<u64>,
    pub(super) install: Option<&'a Arc<PendingSlot>>,
    pub(super) once_per_copy: bool,
    pub(super) refresh_only: bool,
    pub(super) rerun_completed_by: Option<Instant>,
}

impl State {
    fn refresh_copy(&self) -> Option<&StagedCopy> {
        self.completed
            .as_ref()
            .map(|(done, _)| done)
            .or(self.retry_refresh.as_ref())
    }

    pub(super) fn begin_attempt(&mut self, copy: &StagedCopy) {
        self.generation = self.generation.wrapping_add(1);
        self.running = Some(copy.clone());
        if let Some((done, _)) = self.completed.take() {
            self.retry_refresh = Some(done);
        }
        if self.retry_refresh.as_ref() != Some(copy) {
            self.retry_refresh = None;
            self.last_intent = None;
        }
    }

    pub(super) fn invalidate_attempts(&mut self) {
        self.running = None;
        self.completed = None;
        self.retry_refresh = None;
        self.last_intent = None;
        self.generation = self.generation.wrapping_add(1);
        self.epoch = self.epoch.wrapping_add(1);
    }
}

impl ClaimGuard<'_> {
    pub(super) fn intent(state: &mut State, version: &str, now: Instant) -> Option<Self> {
        let copy = state.refresh_copy()?;
        let guard = Self {
            epoch: Some(state.epoch),
            refresh_only: true,
            ..Self::prompt(now)
        };
        if copy.version != version
            || guard.blocks(state, copy)
            || state
                .last_intent
                .is_some_and(|last| now.saturating_duration_since(last) < STALE_AFTER)
        {
            return None;
        }
        state.last_intent = Some(now);
        Some(guard)
    }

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
            || (self.refresh_only
                && (!state.scanning.is_empty()
                    || state.running.is_some()
                    || state.refresh_copy() != Some(copy)))
            || state.install_queued_for(&copy.version)
            || state.running.as_ref() == Some(copy)
            || state.completed.as_ref().is_some_and(|(done, at)| {
                done == copy && self.rerun_completed_by.is_none_or(|by| *at > by)
            })
    }
}
