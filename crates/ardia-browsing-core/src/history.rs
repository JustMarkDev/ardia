use ardia_omnibox::safety::{LONGEST_TITLE, LONGEST_URL, clamp_text};

use crate::url::is_syncable_url;

pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;
pub const HISTORY_RETENTION_MS: i64 = 90 * DAY_MS;
pub const MAX_VISIT_TIMES: usize = 50;
pub const SUMMARY_LIMIT: u32 = 5000;
pub const MOST_DELETED_IDS: usize = 10_000;
pub const MOST_SEARCH_WORDS: usize = 8;
const WIDEST_UTC_OFFSET_MS: i64 = 18 * HOUR_MS;
const LONGEST_SEARCH_WORD: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transition {
    Typed,
    Link,
    BackForward,
    FormSubmit,
    Restored,
    Other,
}

impl Transition {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Typed => "typed",
            Self::Link => "link",
            Self::BackForward => "backForward",
            Self::FormSubmit => "formSubmit",
            Self::Restored => "restored",
            Self::Other => "other",
        }
    }

    #[must_use]
    pub fn from_key(key: &str) -> Self {
        match key {
            "typed" => Self::Typed,
            "link" => Self::Link,
            "backForward" => Self::BackForward,
            "formSubmit" => Self::FormSubmit,
            "restored" => Self::Restored,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisitInput {
    pub url: String,
    pub title: String,
    pub transition: Transition,
    pub space_id: Option<String>,
    pub visited_ms: i64,
    pub is_private: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visited_ms: i64,
    pub space_id: Option<String>,
    pub transition: Transition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRow {
    pub url: String,
    pub title: String,
    pub visits: u32,
    pub last_visit_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryDay {
    pub day_start_ms: i64,
    pub visits: Vec<Visit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryDays {
    pub days: Vec<HistoryDay>,
    pub next: Option<VisitCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryChange {
    Added { visit: Visit },
    Amended { visit: Visit, previous_url: String },
    RemovedVisits { ids: Vec<i64> },
    RemovedUrls { urls: Vec<String> },
    RemovedRange { from_ms: i64, to_ms: i64 },
    Reset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisitCursor {
    pub visited_ms: i64,
    pub id: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageTally {
    visits: u32,
    last_visit_ms: i64,
    title: String,
    titled_at: Option<(i64, i64)>,
}

impl PageTally {
    pub fn count(&mut self, visited_ms: i64, id: i64, title: &str) {
        if self.visits == 0 || visited_ms > self.last_visit_ms {
            self.last_visit_ms = visited_ms;
        }
        self.visits = self.visits.saturating_add(1);
        if !title.is_empty() && self.titled_at.is_none_or(|at| (visited_ms, id) > at) {
            self.titled_at = Some((visited_ms, id));
            self.title.clear();
            self.title.push_str(title);
        }
    }

    #[must_use]
    pub const fn visits(&self) -> u32 {
        self.visits
    }

    #[must_use]
    pub fn into_row(self, url: String) -> HistoryRow {
        HistoryRow {
            url,
            title: self.title,
            visits: self.visits,
            last_visit_ms: self.last_visit_ms,
        }
    }
}

#[must_use]
pub fn stored_text(text: &str) -> &str {
    text.split('\0').next().unwrap_or_default()
}

#[must_use]
pub fn stored_title(title: &str) -> String {
    clamp_text(stored_text(title), LONGEST_TITLE)
}

#[must_use]
pub fn keeps_url(url: &str) -> bool {
    is_syncable_url(url) && url.len() <= LONGEST_URL && !url.chars().any(char::is_control)
}

#[must_use]
pub fn build_visit(id: i64, visit: &VisitInput) -> Option<Visit> {
    if visit.is_private || !keeps_url(stored_text(&visit.url)) {
        return None;
    }
    Some(Visit {
        id,
        url: stored_text(&visit.url).to_owned(),
        title: stored_title(&visit.title),
        visited_ms: visit.visited_ms,
        space_id: visit.space_id.clone(),
        transition: visit.transition,
    })
}

#[must_use]
pub fn day_start(visited_ms: i64, utc_offset_ms: i64) -> i64 {
    let offset = utc_offset_ms.clamp(-WIDEST_UTC_OFFSET_MS, WIDEST_UTC_OFFSET_MS);
    visited_ms
        .saturating_add(offset)
        .div_euclid(DAY_MS)
        .saturating_mul(DAY_MS)
        .saturating_sub(offset)
}

#[must_use]
pub fn group_by_day(newest_first: Vec<Visit>, utc_offset_ms: i64, full: bool) -> HistoryDays {
    let next = if full {
        newest_first.last().map(|v| VisitCursor {
            visited_ms: v.visited_ms,
            id: v.id,
        })
    } else {
        None
    };
    let mut days: Vec<HistoryDay> = Vec::new();
    for visit in newest_first {
        let start = day_start(visit.visited_ms, utc_offset_ms);
        match days.last_mut() {
            Some(day) if day.day_start_ms == start => day.visits.push(visit),
            _ => days.push(HistoryDay {
                day_start_ms: start,
                visits: vec![visit],
            }),
        }
    }
    HistoryDays { days, next }
}

#[must_use]
pub fn search_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .take(MOST_SEARCH_WORDS)
        .map(|word| clamp_text(word, LONGEST_SEARCH_WORD))
        .collect()
}

fn frecency_weight(now_ms: i64, visited_ms: i64) -> f64 {
    let diff = now_ms.saturating_sub(visited_ms);
    if diff <= -DAY_MS {
        10.0
    } else if diff < 4 * DAY_MS {
        100.0
    } else if diff < 14 * DAY_MS {
        70.0
    } else if diff < 31 * DAY_MS {
        50.0
    } else if diff < 90 * DAY_MS {
        30.0
    } else {
        10.0
    }
}

#[must_use]
pub fn frecency_score(visits: u32, last_visit_ms: i64, visit_times: &[i64], now_ms: i64) -> f64 {
    let fallback = [last_visit_ms];
    let samples = if visit_times.is_empty() {
        fallback.as_slice()
    } else {
        visit_times
    };
    let sample_count = u32::try_from(samples.len()).map_or(f64::from(u32::MAX), f64::from);
    let mean = samples
        .iter()
        .map(|&at| frecency_weight(now_ms, at))
        .sum::<f64>()
        / sample_count;
    mean * f64::from(visits.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visit(id: i64, url: &str, visited_ms: i64) -> Visit {
        Visit {
            id,
            url: url.to_owned(),
            title: String::new(),
            visited_ms,
            space_id: None,
            transition: Transition::Link,
        }
    }

    #[test]
    fn retention_constants_match_expected_durations() {
        assert_eq!(DAY_MS, 86_400_000);
        assert_eq!(HISTORY_RETENTION_MS, 90 * 86_400_000);
        assert_eq!(MAX_VISIT_TIMES, 50);
        assert_eq!(SUMMARY_LIMIT, 5000);
        assert_eq!(MOST_DELETED_IDS, 10_000);
    }

    #[test]
    fn day_start_buckets_utc_and_offset_timestamps() {
        assert_eq!(day_start(DAY_MS + 12_345, 0), DAY_MS);
        assert_eq!(day_start(-1, 0), -DAY_MS);
        let plus_two = 2 * HOUR_MS;
        assert_eq!(day_start(DAY_MS - HOUR_MS, plus_two), DAY_MS - plus_two);
        let minus_five = -5 * HOUR_MS;
        assert_eq!(day_start(DAY_MS + 2 * HOUR_MS, minus_five), -minus_five);
    }

    #[test]
    fn day_start_clamps_extreme_offsets_without_overflow() {
        assert_eq!(
            day_start(DAY_MS, 100 * HOUR_MS),
            day_start(DAY_MS, WIDEST_UTC_OFFSET_MS)
        );
        assert_eq!(
            day_start(DAY_MS, -100 * HOUR_MS),
            day_start(DAY_MS, -WIDEST_UTC_OFFSET_MS)
        );
        let _ = day_start(i64::MAX, WIDEST_UTC_OFFSET_MS);
        let _ = day_start(i64::MIN, -WIDEST_UTC_OFFSET_MS);
    }

    #[test]
    fn transition_keys_round_trip_and_default_to_other() {
        let all = [
            Transition::Typed,
            Transition::Link,
            Transition::BackForward,
            Transition::FormSubmit,
            Transition::Restored,
            Transition::Other,
        ];
        for transition in all {
            assert_eq!(Transition::from_key(transition.key()), transition);
        }
        assert_eq!(Transition::from_key("unknown"), Transition::Other);
    }

    #[test]
    fn keeps_url_enforces_scheme_length_and_control_chars() {
        assert!(keeps_url("https://example.com/path?q=1"));
        assert!(keeps_url("http://example.com"));
        assert!(!keeps_url("ardia://settings"));
        assert!(!keeps_url("javascript:alert(1)"));
        assert!(!keeps_url("https://example.com/\nnewline"));
        assert!(!keeps_url("https://example.com/\0nul"));
        let too_long = format!("https://example.com/{}", "a".repeat(LONGEST_URL));
        assert!(!keeps_url(&too_long));
    }

    #[test]
    fn stored_text_and_title_strip_nul_and_clamp() {
        assert_eq!(stored_text("hello\0world"), "hello");
        assert_eq!(stored_text("\0leading"), "");
        let huge = format!("{}\0ignored", "x".repeat(LONGEST_TITLE + 50));
        assert_eq!(stored_title(&huge).len(), LONGEST_TITLE);
    }

    #[test]
    fn build_visit_filters_private_and_unsyncable_urls_and_sanitizes() {
        let private = VisitInput {
            url: "https://example.com/".to_owned(),
            title: "Example".to_owned(),
            transition: Transition::Typed,
            space_id: Some("space-1".to_owned()),
            visited_ms: 1_000,
            is_private: true,
        };
        assert_eq!(build_visit(1, &private), None);

        let unsyncable = VisitInput {
            url: "file:///tmp/a.html".to_owned(),
            is_private: false,
            ..private.clone()
        };
        assert_eq!(build_visit(2, &unsyncable), None);

        let dirty = VisitInput {
            url: "https://example.com/\0junk".to_owned(),
            title: "Clean\0tail".to_owned(),
            is_private: false,
            ..private
        };
        assert_eq!(
            build_visit(7, &dirty),
            Some(Visit {
                id: 7,
                url: "https://example.com/".to_owned(),
                title: "Clean".to_owned(),
                visited_ms: 1_000,
                space_id: Some("space-1".to_owned()),
                transition: Transition::Typed,
            })
        );
    }

    #[test]
    fn group_by_day_buckets_consecutive_visits_and_sets_cursor_when_full() {
        let visits = vec![
            visit(3, "https://a.example", 2 * DAY_MS + 5_000),
            visit(2, "https://b.example", 2 * DAY_MS + 1_000),
            visit(1, "https://c.example", DAY_MS + 500),
        ];

        let partial = group_by_day(visits.clone(), 0, false);
        assert_eq!(partial.next, None);
        assert_eq!(partial.days.len(), 2);
        assert_eq!(partial.days[0].day_start_ms, 2 * DAY_MS);
        assert_eq!(partial.days[0].visits.len(), 2);
        assert_eq!(partial.days[1].day_start_ms, DAY_MS);
        assert_eq!(partial.days[1].visits.len(), 1);

        let full = group_by_day(visits, 0, true);
        assert_eq!(
            full.next,
            Some(VisitCursor {
                visited_ms: DAY_MS + 500,
                id: 1,
            })
        );

        let empty = group_by_day(Vec::new(), 0, true);
        assert_eq!(empty.days, Vec::<HistoryDay>::new());
        assert_eq!(empty.next, None);
    }

    #[test]
    fn page_tally_tracks_count_latest_visit_and_newest_non_empty_title() {
        let mut tally = PageTally::default();
        assert_eq!(tally.visits(), 0);
        tally.count(100, 1, "Older");
        tally.count(300, 2, "");
        tally.count(200, 3, "Mid");
        tally.count(200, 4, "Mid Newer Id");
        assert_eq!(tally.visits(), 4);
        assert_eq!(
            tally.into_row("https://example.com/".to_owned()),
            HistoryRow {
                url: "https://example.com/".to_owned(),
                title: "Mid Newer Id".to_owned(),
                visits: 4,
                last_visit_ms: 300,
            }
        );
    }

    #[test]
    fn search_words_splits_limits_and_clamps_terms() {
        let long_word = "w".repeat(300);
        let query = format!("  one two three four five six seven {long_word} nine ten  ");
        let words = search_words(&query);
        assert_eq!(words.len(), MOST_SEARCH_WORDS);
        assert_eq!(words[0], "one");
        assert_eq!(words[7].len(), LONGEST_SEARCH_WORD);
        assert_eq!(search_words("   "), Vec::<String>::new());
    }

    #[test]
    fn frecency_score_applies_age_buckets_fallback_and_extreme_bounds() {
        let now = 200 * DAY_MS;
        assert!((frecency_score(1, now, &[], now) - 100.0).abs() < f64::EPSILON);
        assert!((frecency_score(0, now, &[], now) - 100.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, now - 4 * DAY_MS, &[], now) - 70.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, now - 14 * DAY_MS, &[], now) - 50.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, now - 31 * DAY_MS, &[], now) - 30.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, now - 90 * DAY_MS, &[], now) - 10.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, now + DAY_MS, &[], now) - 10.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, now + DAY_MS - 1, &[], now) - 100.0).abs() < f64::EPSILON);

        let mixed = frecency_score(4, now, &[now, now - 14 * DAY_MS], now);
        assert!((mixed - 300.0).abs() < f64::EPSILON);

        assert!((frecency_score(1, -1, &[], i64::MAX) - 10.0).abs() < f64::EPSILON);
        assert!((frecency_score(1, i64::MAX, &[i64::MAX], i64::MIN) - 10.0).abs() < f64::EPSILON);
    }
}
