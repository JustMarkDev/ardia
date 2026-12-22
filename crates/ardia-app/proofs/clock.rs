use std::ops::{Add, AddAssign};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Instant(Duration);

impl Instant {
    pub(crate) fn now() -> Self {
        Self(Duration::ZERO)
    }
}

impl Add<Duration> for Instant {
    type Output = Self;

    fn add(self, delta: Duration) -> Self {
        Self(self.0 + delta)
    }
}

impl AddAssign<Duration> for Instant {
    fn add_assign(&mut self, delta: Duration) {
        self.0 += delta;
    }
}
