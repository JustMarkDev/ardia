use ardia_telemetry::Consent;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

static SUGGESTS: Mutex<ardia_telemetry::PeriodTally<SuggestTally>> =
    Mutex::new(ardia_telemetry::PeriodTally::new(SuggestTally::EMPTY));
const SUGGEST_FIELDS: [&str; 4] = [
    "search_suggest_ok",
    "search_suggest_blocked",
    "search_suggest_failed",
    "search_suggest_throttled",
];
const THROTTLED: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestFailure {
    Offline,
    Dns,
    Timeout,
    Connection,
    Tls,
    Blocked,
    Redirect,
    Refused,
    Server,
    Other,
}

impl SuggestFailure {
    pub const ALL: [SuggestFailure; 10] = [
        SuggestFailure::Offline,
        SuggestFailure::Dns,
        SuggestFailure::Timeout,
        SuggestFailure::Connection,
        SuggestFailure::Tls,
        SuggestFailure::Blocked,
        SuggestFailure::Redirect,
        SuggestFailure::Refused,
        SuggestFailure::Server,
        SuggestFailure::Other,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            SuggestFailure::Offline => "offline",
            SuggestFailure::Dns => "dns",
            SuggestFailure::Timeout => "timeout",
            SuggestFailure::Connection => "connection",
            SuggestFailure::Tls => "tls",
            SuggestFailure::Blocked => "blocked",
            SuggestFailure::Redirect => "redirect",
            SuggestFailure::Refused => "refused",
            SuggestFailure::Server => "server",
            SuggestFailure::Other => "other",
        }
    }

    fn of(status: u64, net_error: i64) -> Self {
        match (status, net_error) {
            (300..=399, _) | (_, -303 | -310 | -311) => SuggestFailure::Redirect,
            (400..=499, _) => SuggestFailure::Refused,
            (500..=599, _) => SuggestFailure::Server,
            (_, -106 | -21) => SuggestFailure::Offline,
            (_, -105 | -137 | -803 | -802) => SuggestFailure::Dns,
            (_, -7 | -118) => SuggestFailure::Timeout,
            (_, -109 | -104..=-100 | -324) => SuggestFailure::Connection,
            (_, -107 | -299..=-200) => SuggestFailure::Tls,
            (_, -10 | -20 | -22) => SuggestFailure::Blocked,
            _ => SuggestFailure::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuggestOutcome {
    Answered,
    Blocked,
    Failed(SuggestFailure),
    Throttled,
}

#[derive(Clone, Copy, Debug)]
struct SuggestTally {
    outcomes: [u64; SUGGEST_FIELDS.len()],
    failures: [u64; SuggestFailure::ALL.len()],
}

impl SuggestTally {
    const EMPTY: Self = Self {
        outcomes: [0; SUGGEST_FIELDS.len()],
        failures: [0; SuggestFailure::ALL.len()],
    };

    fn commonest_failure(&self) -> Option<SuggestFailure> {
        let most = self.failures.iter().max().filter(|most| **most > 0)?;
        SuggestFailure::ALL
            .into_iter()
            .zip(&self.failures)
            .find(|(_, count)| *count == most)
            .map(|(failure, _)| failure)
    }
}

impl Default for SuggestTally {
    fn default() -> Self {
        Self::EMPTY
    }
}

pub fn suggest_outcome(status: u64, net_error: i64, blocked: bool) -> SuggestOutcome {
    if status == 200 && net_error == 0 {
        SuggestOutcome::Answered
    } else if blocked {
        SuggestOutcome::Blocked
    } else {
        SuggestOutcome::Failed(SuggestFailure::of(status, net_error))
    }
}

pub fn note_search_suggest(outcome: SuggestOutcome, consent: Option<&Consent>) {
    SUGGESTS.lock().count(consent, |tally| {
        let slot = match outcome {
            SuggestOutcome::Answered => 0,
            SuggestOutcome::Blocked => 1,
            SuggestOutcome::Failed(failure) => {
                tally.failures[failure as usize] += 1;
                2
            }
            SuggestOutcome::Throttled => THROTTLED,
        };
        tally.outcomes[slot] += 1;
    });
}

pub fn take_search_suggests(consent: Option<&Consent>) -> Map<String, Value> {
    let taken = SUGGESTS.lock().take(consent).unwrap_or_default();
    let mut fields: Map<String, Value> = SUGGEST_FIELDS
        .iter()
        .zip(taken.outcomes)
        .enumerate()
        .filter(|(slot, (_, n))| *slot != THROTTLED || *n > 0)
        .map(|(_, (field, n))| ((*field).to_owned(), json!(n)))
        .collect();
    if let Some(failure) = taken.commonest_failure() {
        fields.insert("search_suggest_failure".into(), json!(failure.name()));
    }
    fields
}
