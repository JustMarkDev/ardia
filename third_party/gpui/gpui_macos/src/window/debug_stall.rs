#[cfg(debug_assertions)]
const DEBUG_STALL_ENV: &str = "ARDIA_GPUI_DEBUG_STALL";

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct DebugStall {
    after: Option<u64>,
    sticky: bool,
    presented: u64,
    recovered: bool,
}

impl DebugStall {
    #[cfg(debug_assertions)]
    pub(super) fn from_env() -> Self {
        Self::parse(std::env::var(DEBUG_STALL_ENV).ok().as_deref())
    }

    #[cfg(not(debug_assertions))]
    pub(super) fn from_env() -> Self {
        Self::default()
    }

    #[cfg(any(debug_assertions, test))]
    fn parse(value: Option<&str>) -> Self {
        let Some(value) = value.map(str::trim).filter(|value| !value.is_empty()) else {
            return Self::default();
        };
        let mut parts = value.split(',').map(str::trim);
        let after = parts
            .next()
            .and_then(|first| first.strip_prefix("after:"))
            .and_then(|frames| frames.parse().ok());
        Self {
            after,
            sticky: after.is_some() && parts.any(|part| part == "sticky"),
            ..Self::default()
        }
    }

    pub(super) fn refuses_present(&self) -> bool {
        self.after.is_some_and(|after| self.presented >= after) && (self.sticky || !self.recovered)
    }

    pub(super) fn presented(&mut self) {
        self.presented = self.presented.saturating_add(1);
    }

    pub(super) fn recovered(&mut self) {
        self.recovered = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_or_malformed_never_refuses() {
        for value in [
            None,
            Some(""),
            Some("soon"),
            Some("after:"),
            Some("after:x"),
        ] {
            let mut stall = DebugStall::parse(value);
            for _ in 0..1_000 {
                stall.presented();
            }
            assert!(!stall.refuses_present(), "{value:?}");
        }
    }

    #[test]
    fn refuses_after_the_frames_until_recovered_unless_sticky() {
        let mut stall = DebugStall::parse(Some("after:3"));
        for _ in 0..3 {
            assert!(!stall.refuses_present());
            stall.presented();
        }
        assert!(stall.refuses_present());
        stall.recovered();
        assert!(!stall.refuses_present());

        let mut sticky = DebugStall::parse(Some(" after:2 , sticky "));
        sticky.presented();
        sticky.presented();
        assert!(sticky.refuses_present());
        sticky.recovered();
        assert!(sticky.refuses_present());
    }
}
