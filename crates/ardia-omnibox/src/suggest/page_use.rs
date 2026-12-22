use super::visit_age_ms;
use crate::Millis;

const DAY_MS: Millis = 86_400_000;
const UNKNOWN_AGE_MS: Millis = 10 * DAY_MS;
pub(super) const UNUSED_PAGE: f64 = 0.5;
pub(super) const USED_AS_BOOKMARK: f64 = 3.0;
pub(super) const USED_AS_TAB: f64 = 0.75;
const COUNTED_VISITS: f64 = 10.0;
const ANY_TEXT_MATCH: f64 = 120.0;

pub(super) fn recency(now: Millis, last_visit: Millis) -> f64 {
    let age = if last_visit > 0 {
        visit_age_ms(now, last_visit)
    } else {
        UNKNOWN_AGE_MS
    };
    let day = age as f64 / DAY_MS as f64;
    let between =
        |from: (f64, f64), to: (f64, f64)| to.1 + (to.0 - day) * (from.1 - to.1) / (to.0 - from.0);
    match day {
        ..=4.0 => 1.0,
        ..=14.0 => between((4.0, 1.0), (14.0, 0.7)),
        ..=31.0 => between((14.0, 0.7), (31.0, 0.5)),
        ..=90.0 => between((31.0, 0.5), (90.0, 0.2)),
        ..=365.0 => between((90.0, 0.2), (365.0, 0.1)),
        _ => 0.1,
    }
}

pub(super) fn visit_weight(visits: u32) -> f64 {
    let visits = f64::from(visits);
    visits.min(COUNTED_VISITS) + (1.0 + visits).log2() / 8.0
}

pub(super) fn page_score(text: f64, use_weight: f64) -> f64 {
    (ANY_TEXT_MATCH + text) * use_weight
}
