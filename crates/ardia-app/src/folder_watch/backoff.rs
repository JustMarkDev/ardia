use std::time::{Duration, Instant};

const FIRST_GAP: Duration = Duration::from_secs(1);
const GAP_CEILING: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(super) struct Backoff {
    gap: Duration,
    pub(super) rebuilt: Option<Instant>,
    overflowed: Option<Instant>,
    pub(super) repair: Option<Instant>,
}

impl Backoff {
    pub(super) fn overflow(&mut self, now: Instant) -> bool {
        let quiet = self
            .overflowed
            .is_none_or(|at| now.saturating_duration_since(at) >= GAP_CEILING);
        self.overflowed = Some(now);
        if quiet {
            self.rebuilt = None;
        }
        self.allows(now)
    }

    pub(super) fn allows(&mut self, now: Instant) -> bool {
        match self.rebuilt.map(|at| at + self.gap) {
            Some(due) if due > now => {
                self.repair = Some(due);
                false
            }
            _ => true,
        }
    }

    pub(super) fn repair_due(&self, now: Instant) -> bool {
        self.repair.is_some_and(|due| due <= now)
    }

    pub(super) fn schedule_repair(&mut self, now: Instant) {
        if self.allows(now) {
            self.repair = Some(now + FIRST_GAP);
        }
    }

    pub(super) fn rebuilt(&mut self, now: Instant) {
        self.gap = match self.rebuilt {
            Some(_) => (self.gap * 2).min(GAP_CEILING),
            None => FIRST_GAP,
        };
        self.rebuilt = Some(now);
        self.repair = None;
    }
}
