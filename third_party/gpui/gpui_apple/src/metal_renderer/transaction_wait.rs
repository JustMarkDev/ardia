use std::{sync::Arc, time::Duration};

#[allow(missing_docs)]
pub fn is_standard_refresh_interval(interval: f64) -> bool {
    interval.is_finite() && interval >= 1.0 / 60.5
}

pub(super) fn budget(
    deferred: bool,
    chrome: bool,
    refresh_interval: f64,
    wait_override: Option<Duration>,
) -> Duration {
    if let Some(wait) = wait_override {
        return wait;
    }
    if !deferred {
        Duration::from_millis(50)
    } else if chrome {
        Duration::ZERO
    } else if !is_standard_refresh_interval(refresh_interval) {
        Duration::from_millis(2)
    } else {
        Duration::from_millis(8)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum HandoffState {
    Waiting,
    Ready,
    HandedOff,
    ReadyAfterHandOff,
    Failed,
}

impl HandoffState {
    pub(super) fn new(defer_chrome: bool) -> Self {
        if defer_chrome {
            Self::HandedOff
        } else {
            Self::Waiting
        }
    }

    pub(super) fn complete(&mut self, failed: bool) -> bool {
        *self = if failed {
            Self::Failed
        } else if *self == Self::HandedOff {
            Self::ReadyAfterHandOff
        } else {
            Self::Ready
        };
        *self != Self::Ready
    }

    pub(super) fn hand_off(&mut self) -> bool {
        if *self == Self::Waiting {
            *self = Self::HandedOff;
        }
        *self == Self::Ready
    }
}

#[allow(missing_docs)]
#[derive(Clone, Default)]
pub struct DrawablesInUse(Arc<std::sync::atomic::AtomicUsize>);

#[allow(missing_docs)]
impl DrawablesInUse {
    pub fn count(&self) -> usize {
        self.0.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn has_free_drawable(&self, maximum: usize) -> bool {
        self.count() + 2 <= maximum
    }

    pub fn lease(&self) -> DrawableLease {
        self.0.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        DrawableLease(self.0.clone())
    }
}

#[allow(missing_docs)]
pub struct DrawableLease(Arc<std::sync::atomic::AtomicUsize>);

impl Drop for DrawableLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_chrome_never_waits_for_completion_at_any_refresh_rate() {
        for (interval, standard) in [
            (1. / 30., true),
            (1. / 59.94, true),
            (1. / 60., true),
            (1. / 60.5, true),
            (1. / 60.51, false),
            (1. / 120., false),
            (1. / 144., false),
            (1. / 240., false),
            (0., false),
            (-1., false),
            (f64::NAN, false),
            (f64::INFINITY, false),
        ] {
            for deferred in [false, true] {
                for chrome in [false, true] {
                    let expected = match (deferred, chrome, standard) {
                        (false, _, _) => 50,
                        (true, false, false) => 2,
                        (true, false, true) => 8,
                        (true, true, _) => 0,
                    };
                    for wait in [None, Some(Duration::ZERO), Some(Duration::from_millis(7))] {
                        assert_eq!(
                            budget(deferred, chrome, interval, wait),
                            wait.unwrap_or(Duration::from_millis(expected))
                        );
                    }
                }
            }
        }
    }
}

#[cfg(any(test, kani))]
mod verification {
    use super::*;

    fn check_handoff(defer: bool, early: bool, failed: bool) {
        let mut state = HandoffState::new(defer);
        let mut notified = false;
        if early {
            notified = state.complete(failed);
        }
        let immediate = !defer && state.hand_off();
        if !early {
            notified = state.complete(failed);
        }
        assert_eq!(immediate, early && !defer && !failed);
        assert_ne!(immediate, notified);
        assert_eq!(state == HandoffState::Failed, failed);
        assert_eq!(
            state == HandoffState::ReadyAfterHandOff,
            notified && !failed
        );
    }

    fn check_deferred_pair(newer_first: bool, coalesced: bool, failed: [bool; 2]) {
        let pool = DrawablesInUse::default();
        let mut leases = [Some(pool.lease()), Some(pool.lease())];
        let mut states = [HandoffState::new(true); 2];
        let mut pending = [true; 2];
        let mut published = [false; 2];
        let first = usize::from(newer_first);
        for index in [first, 1 - first] {
            drop(leases[index].take().unwrap());
            assert_eq!(pool.count(), usize::from(index == first));
            assert!(states[index].complete(failed[index]));
            if coalesced && index == first {
                continue;
            }
            let ready = |i: usize| pending[i] && states[i] == HandoffState::ReadyAfterHandOff;
            if let Some(newest) = [1, 0].into_iter().find(|&i| ready(i)) {
                assert!(!published[newest] && !failed[newest]);
                assert!(newest == 1 || !published[1]);
                assert!(leases[newest].is_none());
                published[newest] = true;
                pending[..=newest].fill(false);
            }
            if states[0] == HandoffState::Failed {
                pending[0] = false;
            }
            if states[1] == HandoffState::Failed {
                pending[1] = false;
            }
        }
        assert_eq!(pool.count(), 0);
        assert_eq!(pending, [false, false]);
        assert_eq!(published[1], !failed[1]);
        assert_eq!(
            published[0],
            !failed[0] && (failed[1] || (!coalesced && !newer_first))
        );
    }

    #[test]
    fn every_completion_order_preserves_ownership_and_releases_leases() {
        for bits in 0..16 {
            let failed = [bits & 1 != 0, bits & 2 != 0];
            check_handoff(bits & 4 != 0, bits & 8 != 0, failed[0]);
            check_deferred_pair(bits & 4 != 0, bits & 8 != 0, failed);
        }
    }

    #[cfg(kani)]
    #[kani::proof]
    fn deferred_chrome_budget() {
        let interval: f64 = kani::any();
        assert_eq!(budget(true, true, interval, None), Duration::ZERO);
    }

    #[cfg(kani)]
    #[kani::proof]
    #[kani::unwind(4)]
    fn deferred_chrome_ownership() {
        check_handoff(kani::any(), kani::any(), kani::any());
        check_deferred_pair(kani::any(), kani::any(), kani::any());
    }
}
