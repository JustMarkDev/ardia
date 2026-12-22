use std::time::{Duration, Instant};

const SHORTEST: Duration = Duration::from_secs(5);
const LONGEST: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Retries {
    refused: u32,
}

impl Retries {
    pub(super) fn after_refusal(&mut self, now: Instant) -> Instant {
        let wait = SHORTEST
            .saturating_mul(1 << self.refused.min(3))
            .min(LONGEST);
        self.refused = self.refused.saturating_add(1);
        now + wait
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_session_save_waits_longer_each_time_up_to_half_a_minute() {
        let now = Instant::now();
        let mut retries = Retries::default();
        let mut wait = || (retries.after_refusal(now) - now).as_secs();
        assert_eq!([(); 6].map(|()| wait()), [5, 10, 20, 30, 30, 30]);
        retries.refused = u32::MAX;
        assert_eq!(retries.after_refusal(now), now + LONGEST);
    }
}
