use std::sync::Arc;
use std::time::Duration;

use ardia_state::{BrowserState, BrowserStore, Interest, Subscription, Topics};
use parking_lot::Mutex;
use serde_json::{Value, json};

pub const MAX_RECENT_PAGES: usize = 3;
pub const FIRST_SAMPLE: Duration = Duration::from_secs(3);
pub const SAMPLE_EVERY: Duration = Duration::from_secs(10 * 60);
pub const SAVED_FIELD: &str = "webuiPages";
pub const CRASH_FIELD: &str = "ctx_webui_pages";
const RECORD_GAP_MS: i64 = 2_000;
const MINUTE_MS: i64 = 60_000;
const MAX_PAGE_AGE_MIN: i64 = 999_999;
const SAMPLE_KEEP_MS: i64 = 2 * 60 * MINUTE_MS;
const MIN_SAMPLES: usize = 12;
const MAX_SAMPLES: usize = 600;
const MAX_PAGE_NAME: usize = 32;
const MAX_AT_DIGITS: usize = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentPage {
    pub page: String,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub at: i64,
    pub session_start: i64,
    pub pages: Vec<RecentPage>,
}

fn page_name(text: &str) -> Option<&str> {
    (1..=MAX_PAGE_NAME)
        .contains(&text.len())
        .then_some(text)
        .filter(|text| text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn segment_end(text: &str) -> usize {
    text.find(['/', '?', '#']).unwrap_or(text.len())
}

pub fn webui_page(url: &str) -> Option<String> {
    let scheme_end = url.find("://")?;
    let scheme = &url[..scheme_end];
    if !scheme.eq_ignore_ascii_case("ardia") && !scheme.eq_ignore_ascii_case("chrome") {
        return None;
    }
    let rest = &url[scheme_end + 3..];
    let host_end = segment_end(rest);
    let host = page_name(&rest[..host_end])?;
    if host.eq_ignore_ascii_case("plugin") {
        return Some("plugin".into());
    }
    let second = rest[host_end..]
        .strip_prefix('/')
        .and_then(|after| page_name(&after[..segment_end(after)]));
    let page = match second {
        Some(second) => format!("{host}/{second}"),
        None => host.to_owned(),
    };
    Some(page.to_ascii_lowercase())
}

fn valid_page_value(page: &str) -> bool {
    let mut parts = page.split('/');
    let first = parts.next().and_then(page_name);
    let second = parts.next();
    first.is_some()
        && !(first == Some("plugin") && second.is_some())
        && parts.next().is_none()
        && second.is_none_or(|second| page_name(second).is_some())
        && page.bytes().all(|b| !b.is_ascii_uppercase())
}

pub fn note_page(pages: &mut Vec<RecentPage>, page: &str, at: i64) {
    pages.retain(|p| p.page != page);
    pages.insert(
        0,
        RecentPage {
            page: page.to_owned(),
            at,
        },
    );
    pages.truncate(MAX_RECENT_PAGES);
}

pub fn format_pages(pages: &[RecentPage]) -> Option<String> {
    (!pages.is_empty()).then(|| {
        pages
            .iter()
            .map(|p| format!("{}@{}", p.page, p.at))
            .collect::<Vec<_>>()
            .join(",")
    })
}

pub fn read_pages(text: &str) -> Vec<RecentPage> {
    text.split(',')
        .take(MAX_RECENT_PAGES)
        .filter_map(|item| {
            let mut parts = item.split('@');
            let page = parts.next()?;
            let at = parts.next()?;
            let whole = parts.next().is_none()
                && valid_page_value(page)
                && (1..=MAX_AT_DIGITS).contains(&at.len())
                && at.bytes().all(|b| b.is_ascii_digit());
            if !whole {
                return None;
            }
            Some(RecentPage {
                page: page.to_owned(),
                at: at.parse().ok()?,
            })
        })
        .collect()
}

pub fn saved_value(sample: &Sample) -> Value {
    json!({
        "at": sample.at,
        "session_start": sample.session_start,
        "pages": format_pages(&sample.pages),
    })
}

pub fn read_saved(value: &Value) -> Option<Sample> {
    let at = value.get("at")?.as_i64()?;
    let session_start = value.get("session_start")?.as_i64()?;
    let pages = value
        .get("pages")
        .and_then(Value::as_str)
        .map(read_pages)
        .unwrap_or_default();
    Some(Sample {
        at,
        session_start,
        pages,
    })
}

pub fn pages_ago(sample: Option<&Sample>, at: i64) -> Option<String> {
    let pages = &sample?.pages;
    (!pages.is_empty()).then(|| {
        pages
            .iter()
            .map(|p| {
                let minutes = ((at - p.at) as f64 / MINUTE_MS as f64).round() as i64;
                format!("{}:{}", p.page, minutes.clamp(0, MAX_PAGE_AGE_MIN))
            })
            .collect::<Vec<_>>()
            .join(",")
    })
}

pub fn sample_at<'a>(
    samples: impl IntoIterator<Item = &'a Sample> + Clone,
    at: i64,
    session_starts: &[i64],
) -> Option<&'a Sample> {
    let session = session_starts
        .iter()
        .copied()
        .chain(samples.clone().into_iter().map(|s| s.session_start))
        .filter(|start| *start <= at)
        .max()?;
    samples
        .into_iter()
        .filter(|s| s.session_start == session && s.at <= at)
        .fold(None, |best: Option<&Sample>, s| match best {
            Some(best) if best.at > s.at => Some(best),
            _ => Some(s),
        })
}

pub fn keep_recent(samples: &mut Vec<Sample>, now: i64) {
    let recent = samples
        .iter()
        .filter(|s| now - s.at < SAMPLE_KEEP_MS)
        .count();
    if recent >= MIN_SAMPLES {
        samples.retain(|s| now - s.at < SAMPLE_KEEP_MS);
    } else {
        let drop = samples.len().saturating_sub(MIN_SAMPLES);
        samples.drain(..drop);
    }
    let drop = samples.len().saturating_sub(MAX_SAMPLES);
    samples.drain(..drop);
}

static SETTINGS_PANE: Mutex<Option<&'static str>> = Mutex::new(None);

pub fn settings_shown(pane: Option<&'static str>) {
    if std::mem::replace(&mut *SETTINGS_PANE.lock(), pane) == pane {
        return;
    }
    let store = SAMPLER
        .lock()
        .as_ref()
        .and_then(|sampler| sampler.store.clone())
        .and_then(|store| store.upgrade());
    if let Some(store) = store {
        page_maybe_changed(&store.snapshot());
    }
}

fn settings_page() -> Option<String> {
    SETTINGS_PANE.lock().map(|pane| format!("settings/{pane}"))
}

pub fn active_page(state: &BrowserState) -> Option<String> {
    let window = state
        .focus_order
        .iter()
        .find(|id| state.window(id.as_str()).is_some())
        .or_else(|| state.window_order.first())?;
    webui_page(&state.active_tab(window.as_str())?.url)
}

#[derive(Default)]
struct Sampler {
    store: Option<std::sync::Weak<BrowserStore>>,
    session_start: i64,
    profiles: usize,
    shown: Option<String>,
    recent: Vec<RecentPage>,
    samples: Vec<Sample>,
    previous: Option<Sample>,
    last_record_at: i64,
    record_waiting: bool,
    generation: u64,
    _watch: Option<Subscription>,
}

impl Sampler {
    fn take_sample(&mut self, began: u64, page: Option<&str>, now: i64) -> Option<Sample> {
        if self.generation != began {
            return None;
        }
        if let Some(page) = page {
            note_page(&mut self.recent, page, now);
        }
        let sample = Sample {
            at: now,
            session_start: self.session_start,
            pages: self.recent.clone(),
        };
        self.samples.push(sample.clone());
        keep_recent(&mut self.samples, now);
        Some(sample)
    }

    fn forget(&mut self) {
        self.generation += 1;
        self.recent.clear();
        self.samples.clear();
        self.previous = None;
        self.shown = None;
    }
}

static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

fn sharing() -> bool {
    ardia_telemetry::client().is_some_and(|client| client.is_sharing())
}

fn now_ms() -> i64 {
    ardia_state::store::now_ms()
}

pub fn start(store: &Arc<BrowserStore>, session_start: i64) {
    let previous = ardia_telemetry::client()
        .filter(|client| client.is_sharing())
        .and_then(|client| client.saved_text(SAVED_FIELD))
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| read_saved(&value))
        .filter(|sample| sample.session_start < session_start);
    let state = store.snapshot();
    let shown = settings_page().or_else(|| active_page(&state));
    let weak = Arc::downgrade(store);
    let watch = store.subscribe(
        Interest::Topics(Topics::TABS | Topics::WINDOWS | Topics::FOCUS | Topics::PROFILES),
        move |update| state_changed(&update.state),
    );
    *SAMPLER.lock() = Some(Sampler {
        store: Some(weak),
        session_start,
        profiles: state.profiles.len(),
        shown,
        previous,
        _watch: Some(watch),
        ..Sampler::default()
    });
    ardia_telemetry::consent::on_period_change(forget);
    if let Some(client) = ardia_telemetry::client() {
        client.every(FIRST_SAMPLE, Some(SAMPLE_EVERY), record);
    }
}

fn state_changed(state: &BrowserState) {
    let profiles = state.profiles.len();
    let profile_gone = SAMPLER.lock().as_mut().is_some_and(|sampler| {
        let fewer = profiles < sampler.profiles;
        sampler.profiles = profiles;
        fewer
    });
    if profile_gone {
        forget();
    }
    page_maybe_changed(state);
}

fn page_maybe_changed(state: &BrowserState) {
    let tab_page = active_page(state);
    let sharing = sharing();
    let wait = {
        let mut guard = SAMPLER.lock();
        let Some(sampler) = guard.as_mut() else {
            return;
        };
        let page = settings_page().or(tab_page);
        if sampler.shown == page {
            return;
        }
        let now = now_ms();
        if let Some(left) = sampler.shown.take()
            && sharing
        {
            note_page(&mut sampler.recent, &left, now);
        }
        sampler.shown = page;
        if sampler.record_waiting {
            return;
        }
        sampler.record_waiting = true;
        (sampler.last_record_at + RECORD_GAP_MS - now).max(0)
    };
    if let Some(client) = ardia_telemetry::client() {
        client.every(Duration::from_millis(wait as u64), None, || {
            if let Some(sampler) = SAMPLER.lock().as_mut() {
                sampler.record_waiting = false;
                sampler.last_record_at = now_ms();
            }
            record();
        });
    }
}

pub fn record() {
    let Some(client) = ardia_telemetry::client() else {
        return;
    };
    let consent = crate::counted::token();
    if consent.is_none() || !client.is_sharing() {
        return;
    }
    let Some((store, began)) = SAMPLER
        .lock()
        .as_ref()
        .map(|sampler| (sampler.store.clone(), sampler.generation))
    else {
        return;
    };
    let tab_page = store
        .as_ref()
        .and_then(std::sync::Weak::upgrade)
        .and_then(|store| active_page(&store.snapshot()));
    let sample = {
        let mut guard = SAMPLER.lock();
        let Some(sampler) = guard.as_mut() else {
            return;
        };
        if !ardia_telemetry::still_valid(consent.as_ref()) {
            return;
        }
        let page = settings_page().or(tab_page);
        let Some(sample) = sampler.take_sample(began, page.as_deref(), now_ms()) else {
            return;
        };
        sample
    };
    save_pages(&client, json!(saved_value(&sample).to_string()));
    let forgotten_meanwhile = SAMPLER
        .lock()
        .as_ref()
        .is_none_or(|sampler| sampler.generation != began);
    if forgotten_meanwhile || !ardia_telemetry::still_valid(consent.as_ref()) {
        save_pages(&client, Value::Null);
    }
}

fn save_pages(client: &ardia_telemetry::Client, value: Value) {
    client.save_fields(serde_json::Map::from_iter([(
        SAVED_FIELD.to_owned(),
        value,
    )]));
}

fn forget() {
    if let Some(sampler) = SAMPLER.lock().as_mut() {
        sampler.forget();
    }
    if let Some(client) = ardia_telemetry::client() {
        save_pages(&client, Value::Null);
    }
}

pub fn crash_pages(crashed_at: i64) -> Option<String> {
    let guard = SAMPLER.lock();
    let sampler = guard.as_ref()?;
    let samples = sampler.previous.iter().chain(sampler.samples.iter());
    pages_ago(
        sample_at(samples, crashed_at, &[sampler.session_start]),
        crashed_at,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_page_is_the_host_and_first_path_segment_and_nothing_for_web_urls() {
        assert_eq!(
            webui_page("chrome://settings/cookies").as_deref(),
            Some("settings/cookies")
        );
        assert_eq!(
            webui_page("ardia://settings/cookies").as_deref(),
            Some("settings/cookies")
        );
        assert_eq!(
            webui_page("CHROME://Settings/Cookies/detail?site=https%3A%2F%2Fprivate.example#top")
                .as_deref(),
            Some("settings/cookies")
        );
        assert_eq!(
            webui_page("chrome://settings/?search=private").as_deref(),
            Some("settings")
        );
        assert_eq!(webui_page("ardia://history").as_deref(), Some("history"));
        assert_eq!(
            webui_page("ardia://PLUGIN/reading/progress").as_deref(),
            Some("plugin")
        );
        assert!(read_pages("plugin/reading@100").is_empty());
        assert_eq!(webui_page("ardia://newtab/").as_deref(), Some("newtab"));
        assert_eq!(
            webui_page("chrome://net-internals#dns").as_deref(),
            Some("net-internals")
        );
        assert_eq!(
            webui_page("chrome://settings/some-text-that-is-longer-than-a-page-name-could-be")
                .as_deref(),
            Some("settings")
        );
        for url in [
            "https://example.com/settings/cookies",
            "http://localhost:3000/chrome://settings",
            "https://chrome/settings",
            "view-source:chrome://settings/cookies",
            "about:blank",
            "file:///Users/me/ardia://history",
            "chrome://user@private.example/x",
            "chrome://my.private.example/x",
            "chrome://",
            "",
        ] {
            assert_eq!(webui_page(url), None, "{url}");
        }
    }

    fn page(page: &str, at: i64) -> RecentPage {
        RecentPage {
            page: page.to_owned(),
            at,
        }
    }

    #[test]
    fn the_last_three_pages_are_kept_and_a_page_seen_twice_counts_once() {
        let mut pages = Vec::new();
        for (name, minute) in [
            ("history", 0),
            ("settings/cookies", 5),
            ("downloads", 15),
            ("flags", 20),
            ("flags", 22),
        ] {
            note_page(&mut pages, name, minute * MINUTE_MS);
        }
        assert_eq!(
            pages,
            [
                page("flags", 22 * MINUTE_MS),
                page("downloads", 15 * MINUTE_MS),
                page("settings/cookies", 5 * MINUTE_MS)
            ]
        );
        let sample = Sample {
            at: 22 * MINUTE_MS,
            session_start: 0,
            pages: pages.clone(),
        };
        assert_eq!(
            pages_ago(Some(&sample), 30 * MINUTE_MS).as_deref(),
            Some("flags:8,downloads:15,settings/cookies:25")
        );
        let saved = read_saved(&saved_value(&sample)).expect("read back");
        assert_eq!(saved, sample);
        assert_eq!(pages_ago(None, 0), None);
        assert_eq!(
            pages_ago(
                Some(&Sample {
                    pages: Vec::new(),
                    ..sample
                }),
                0
            ),
            None
        );
        assert_eq!(
            pages_ago(Some(&sample), 0).as_deref(),
            Some("flags:0,downloads:0,settings/cookies:0"),
            "a crash before a page's time reads as 0 minutes"
        );
    }

    #[test]
    fn saved_pages_that_dont_read_as_built_in_pages_are_dropped() {
        assert_eq!(
            read_pages("history@12,https://evil.example@3,settings/cookies@4,flags@5"),
            [page("history", 12), page("settings/cookies", 4)]
        );
        assert_eq!(read_pages("History@1"), []);
        assert_eq!(read_pages("history@"), []);
        assert_eq!(read_pages("history@1@2"), []);
        assert_eq!(read_pages("a/b/c@1"), []);
        assert_eq!(read_pages("history@1234567890123456"), []);
        assert_eq!(read_saved(&json!({ "at": "x" })), None);
    }

    #[test]
    fn the_crash_takes_the_last_sample_of_its_own_session_before_it() {
        let sample = |at, session_start| Sample {
            at,
            session_start,
            pages: vec![page("flags", at)],
        };
        let earlier = sample(100, 50);
        let previous = sample(900, 50);
        let now_a = sample(1_200, 1_000);
        let now_b = sample(1_500, 1_000);
        let samples = [earlier, previous.clone(), now_a.clone(), now_b];
        assert_eq!(sample_at(&samples, 950, &[1_000]), Some(&previous));
        assert_eq!(sample_at(&samples, 1_300, &[1_000]), Some(&now_a));
        assert_eq!(
            sample_at(&samples, 1_100, &[1_000]),
            None,
            "a crash in this session before its first sample has no context"
        );
        assert_eq!(sample_at(&samples, 10, &[1_000]), None);
        let same_ms = [
            Sample {
                pages: Vec::new(),
                ..sample(1_000, 500)
            },
            sample(1_000, 500),
        ];
        assert_eq!(
            sample_at(&same_ms, 1_000, &[500]),
            Some(&same_ms[1]),
            "of two samples in the same millisecond, the later one is the context"
        );
    }

    #[test]
    fn a_sample_begun_before_the_pages_were_forgotten_notes_nothing() {
        let mut sampler = Sampler {
            session_start: 5,
            ..Sampler::default()
        };
        let began = sampler.generation;
        assert!(sampler.take_sample(began, Some("history"), 10).is_some());
        let began = sampler.generation;
        sampler.forget();
        assert_eq!(sampler.take_sample(began, Some("flags"), 20), None);
        assert!(sampler.recent.is_empty() && sampler.samples.is_empty());
        let after = sampler
            .take_sample(sampler.generation, None, 30)
            .expect("a sample begun after the reset");
        assert!(
            after.pages.is_empty(),
            "nothing from before the reset comes back"
        );
    }

    #[test]
    fn samples_keep_two_hours_but_never_fewer_than_twelve_or_more_than_six_hundred() {
        let at = |minutes: i64| Sample {
            at: minutes * MINUTE_MS,
            session_start: 0,
            pages: Vec::new(),
        };
        let mut few: Vec<Sample> = (0..15).map(|i| at(i * 30)).collect();
        keep_recent(&mut few, 15 * 30 * MINUTE_MS);
        assert_eq!(few.len(), MIN_SAMPLES);
        let mut many: Vec<Sample> = (0..700).map(|i| at(i / 10)).collect();
        keep_recent(&mut many, 70 * MINUTE_MS);
        assert_eq!(many.len(), MAX_SAMPLES);
        assert_eq!(many.last(), Some(&at(69)));
    }
}
