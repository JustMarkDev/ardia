use crate::history::HOUR_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoArchiveInterval {
    OneHour,
    FourHours,
    TwelveHours,
    Day,
    ThreeDays,
    Week,
    Never,
}

impl AutoArchiveInterval {
    pub const ALL: [Self; 7] = [
        Self::OneHour,
        Self::FourHours,
        Self::TwelveHours,
        Self::Day,
        Self::ThreeDays,
        Self::Week,
        Self::Never,
    ];

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::OneHour => "oneHour",
            Self::FourHours => "fourHours",
            Self::TwelveHours => "twelveHours",
            Self::Day => "day",
            Self::ThreeDays => "threeDays",
            Self::Week => "week",
            Self::Never => "never",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|interval| interval.key() == key)
    }

    #[must_use]
    pub const fn duration_ms(self) -> Option<i64> {
        match self {
            Self::OneHour => Some(HOUR_MS),
            Self::FourHours => Some(4 * HOUR_MS),
            Self::TwelveHours => Some(12 * HOUR_MS),
            Self::Day => Some(24 * HOUR_MS),
            Self::ThreeDays => Some(72 * HOUR_MS),
            Self::Week => Some(168 * HOUR_MS),
            Self::Never => None,
        }
    }
}

#[must_use]
pub fn is_auto_archive_due(
    last_active_ms: i64,
    now: i64,
    interval: AutoArchiveInterval,
    viewed: bool,
) -> bool {
    match interval.duration_ms() {
        None => false,
        Some(_) if viewed || last_active_ms > now => false,
        Some(duration) => now.saturating_sub(last_active_ms) >= duration,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_keys_round_trip() {
        for interval in AutoArchiveInterval::ALL {
            assert_eq!(
                AutoArchiveInterval::from_key(interval.key()),
                Some(interval)
            );
        }
        assert_eq!(AutoArchiveInterval::from_key("unknown"), None);
    }

    #[test]
    fn auto_archive_due_respects_viewed_clock_skew_and_never() {
        let hour = HOUR_MS;
        assert!(is_auto_archive_due(
            0,
            hour,
            AutoArchiveInterval::OneHour,
            false
        ));
        assert!(!is_auto_archive_due(
            0,
            hour - 1,
            AutoArchiveInterval::OneHour,
            false
        ));
        assert!(!is_auto_archive_due(
            0,
            hour,
            AutoArchiveInterval::OneHour,
            true
        ));
        assert!(!is_auto_archive_due(
            hour + 1,
            hour,
            AutoArchiveInterval::OneHour,
            false
        ));
        assert!(!is_auto_archive_due(
            0,
            i64::MAX,
            AutoArchiveInterval::Never,
            false
        ));
    }
}
