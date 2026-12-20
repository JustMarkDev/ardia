#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EngineEpoch(pub u64);

impl EngineEpoch {
    pub const NONE: EngineEpoch = EngineEpoch(0);

    pub fn next(self) -> Option<EngineEpoch> {
        self.0.checked_add(1).map(EngineEpoch)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamped<T> {
    pub epoch: EngineEpoch,
    pub value: T,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EpochFence {
    current: EngineEpoch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceVerdict {
    Current,
    Advanced { from: EngineEpoch },
    Stale,
}

impl FenceVerdict {
    pub fn admitted(self) -> bool {
        !matches!(self, FenceVerdict::Stale)
    }
}

impl EpochFence {
    pub fn new(current: EngineEpoch) -> Self {
        Self { current }
    }

    pub fn current(&self) -> EngineEpoch {
        self.current
    }

    pub fn observe(&mut self, epoch: EngineEpoch) -> bool {
        if epoch > self.current {
            self.current = epoch;
            true
        } else {
            false
        }
    }

    pub fn admit(&mut self, epoch: EngineEpoch) -> FenceVerdict {
        if epoch < self.current || epoch == EngineEpoch::NONE {
            FenceVerdict::Stale
        } else if epoch == self.current {
            FenceVerdict::Current
        } else {
            let from = self.current;
            self.current = epoch;
            FenceVerdict::Advanced { from }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_epoch_is_dropped_after_any_newer_one_is_seen() {
        let mut fence = EpochFence::default();
        assert_eq!(
            fence.admit(EngineEpoch(1)),
            FenceVerdict::Advanced {
                from: EngineEpoch::NONE
            }
        );
        assert_eq!(
            fence.admit(EngineEpoch(3)),
            FenceVerdict::Advanced {
                from: EngineEpoch(1)
            }
        );
        assert_eq!(fence.admit(EngineEpoch(2)), FenceVerdict::Stale);
        assert_eq!(fence.admit(EngineEpoch(1)), FenceVerdict::Stale);
        assert_eq!(fence.admit(EngineEpoch(3)), FenceVerdict::Current);
        assert!(!fence.observe(EngineEpoch(2)));
        assert!(fence.observe(EngineEpoch(4)));
        assert_eq!(fence.admit(EngineEpoch(3)), FenceVerdict::Stale);
    }

    #[test]
    fn epoch_zero_is_never_admitted() {
        let mut fence = EpochFence::default();
        assert_eq!(fence.admit(EngineEpoch::NONE), FenceVerdict::Stale);
    }

    #[test]
    fn the_last_epoch_has_no_successor() {
        assert_eq!(EngineEpoch(u64::MAX).next(), None);
        assert_eq!(EngineEpoch(1).next(), Some(EngineEpoch(2)));
    }
}
