use std::sync::Arc;

use ardia_sync_merge::{Clock, Millis};

pub fn clock(device: &str, last: Option<&str>, now: Millis) -> Clock {
    Clock::with_clock(device, last, Arc::new(move || now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_reads_the_time_it_was_given() {
        let mut fixed = clock("devaaaaaaaaaaaaaaaaaaaaaaa", None, 1_700_000_000_000);
        let first = fixed.tick();
        let second = fixed.tick();
        assert!(second > first);
        assert_eq!(ardia_sync_merge::hlc::hlc_wall(&first), 1_700_000_000_000);
    }
}
