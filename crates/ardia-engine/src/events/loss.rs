#[path = "loss/debug_switch.rs"]
#[cfg(debug_assertions)]
mod debug_switch;

#[derive(Default)]
pub(super) struct Loss {
    count: u64,
    resync: bool,
}

impl Loss {
    pub(super) fn record(&mut self, count: u64, resync: bool) {
        self.count = self.count.saturating_add(count);
        self.resync |= resync;
    }

    pub(super) fn staged(&mut self) -> bool {
        #[cfg(debug_assertions)]
        if debug_switch::losing_events() {
            self.record(1, true);
            return true;
        }
        false
    }

    pub(super) fn pending(&self) -> bool {
        self.count != 0
    }

    pub(super) fn take(&mut self) -> Option<(u64, bool)> {
        if !self.pending() {
            return None;
        }
        let Self { count, resync } = std::mem::take(self);
        Some((count, resync))
    }
}

#[cfg(any(test, kani))]
fn check_burst(mut operations: u16) {
    let mut loss = Loss::default();
    let mut source = 0;
    let mut projection = 0;
    let mut snapshots = 0;
    let mut dirty = false;
    for _ in 0..8 {
        match operations & 3 {
            0 => loss.record(1, false),
            1 | 2 => {
                source += 1;
                dirty = true;
                loss.record(1, true);
            }
            _ => {
                if let Some((_, true)) = loss.take() {
                    assert!(dirty);
                    dirty = false;
                    snapshots += 1;
                    projection = source;
                }
                assert_eq!(projection, source);
            }
        }
        operations >>= 2;
    }
    if let Some((_, true)) = loss.take() {
        assert!(dirty);
        snapshots += 1;
        projection = source;
    }
    assert_eq!(source, projection);
    assert!(snapshots <= source);
    assert!(loss.take().is_none());
}

#[cfg(kani)]
#[kani::proof]
#[kani::unwind(10)]
fn overflow_converges_after_drain() {
    check_burst(kani::any());
}

#[test]
fn all_short_loss_and_drain_orders_converge() {
    for operations in 0..=u16::MAX {
        check_burst(operations);
    }
}
