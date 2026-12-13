mod history;
mod outbox;

use super::state::{Ack, BookmarkOp, PendingLogin, PendingSend, Stamps};
use crate::js;
use ardia_sync_merge::scope::ApplyRecords;
use ardia_sync_merge::{Adapter, ExtractContext, Extraction, IndexMap, IndexSet, Millis};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub use history::{HistoryAdapter, ProfileVisit};
pub use outbox::{BookmarksAdapter, LoginsAdapter, SendsAdapter};

pub const DAY_MS: i64 = 86_400_000;
pub const HISTORY_WINDOW_MS: i64 = 90 * DAY_MS;
pub const SEND_LIFETIME_MS: i64 = 7 * DAY_MS;
pub const MAX_DEVICE_TABS: usize = 30;
pub const MAX_VISIT_TIMES: usize = 50;

fn lenient_number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    Ok(Value::deserialize(deserializer)?
        .as_f64()
        .unwrap_or(f64::NAN))
}

fn lenient_numbers<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<f64>, D::Error> {
    let values = Vec::<Value>::deserialize(deserializer)?;
    Ok(values
        .iter()
        .map(|v| v.as_f64().unwrap_or(f64::NAN))
        .collect())
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LocalTab {
    pub u: String,
    pub t: String,
    #[serde(deserialize_with = "lenient_number")]
    pub at: f64,
    #[serde(default)]
    pub p: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct LocalVisit {
    pub u: String,
    pub t: String,
    #[serde(deserialize_with = "lenient_numbers")]
    pub vt: Vec<f64>,
    #[serde(default)]
    pub p: Option<String>,
}

#[derive(Debug, Default)]
pub struct Work {
    pub sends: Vec<PendingSend>,
    pub acks: Vec<Ack>,
    pub bookmarks: Vec<BookmarkOp>,
    pub logins: Vec<PendingLogin>,
    pub floors: IndexMap<String, Stamps>,
    pub visited: IndexMap<String, Stamps>,
    pub due: IndexMap<String, IndexMap<String, bool>>,
    pub removals: IndexMap<String, Vec<String>>,
    pub(crate) removing: HashMap<String, HashSet<String>>,
}

impl Work {
    pub fn removed(&mut self, profile: &str, url: &str) {
        let list = self.removals.entry(profile.to_owned()).or_default();
        let listed = self
            .removing
            .entry(profile.to_owned())
            .or_insert_with(|| list.iter().cloned().collect());
        if listed.insert(url.to_owned()) {
            list.push(url.to_owned());
        }
    }
}

pub type Shared = Arc<Mutex<Work>>;

pub fn is_web_url(url: &str) -> bool {
    let lower = |n: usize| url.get(..n).map(str::to_ascii_lowercase);
    lower(7).as_deref() == Some("http://") || lower(8).as_deref() == Some("https://")
}

pub fn last_visit_of(value: Option<&Value>) -> f64 {
    let Some(times) = value
        .filter(|v| js::truthy(v))
        .and_then(|v| js::field(v, "vt"))
        .and_then(Value::as_array)
    else {
        return 0.0;
    };
    times.iter().fold(0.0, |m, t| js::max(m, js::to_number(t)))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond times are far below 2^53"
)]
fn float(ms: Millis) -> f64 {
    ms as f64
}

pub fn history_expired(key: &str, value: &Value, now: Millis) -> bool {
    key.starts_with("h:") && last_visit_of(Some(value)) < float(now - HISTORY_WINDOW_MS)
}

pub fn day_of(at: Millis) -> String {
    let days = at.div_euclid(DAY_MS);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let iso = if (0..=9999).contains(&year) {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        let sign = if year < 0 { '-' } else { '+' };
        format!("{sign}{:06}-{month:02}-{day:02}", year.unsigned_abs())
    };
    iso.chars().take(10).filter(|c| *c != '-').collect()
}

fn ghost_keys(prefix: &str, ghosts: &[String]) -> HashSet<String> {
    ghosts.iter().map(|g| format!("{prefix}{g}")).collect()
}

pub struct DeviceAdapter {
    key: String,
    name: String,
    retiring: bool,
    old: Arc<HashSet<String>>,
}

impl DeviceAdapter {
    pub fn new(device: &str, name: &str, retiring: bool, ghosts: &[String]) -> DeviceAdapter {
        DeviceAdapter {
            key: format!("dev:{device}"),
            name: name.to_owned(),
            retiring,
            old: Arc::new(ghost_keys("dev:", ghosts)),
        }
    }
}

impl Adapter for DeviceAdapter {
    fn prefix(&self) -> &'static str {
        "dev:"
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        let mut values = IndexMap::new();
        if !self.retiring {
            values.insert(
                self.key.clone(),
                json!({ "n": self.name, "k": "phone", "f": ["send"], "s": day_of(cx.now) }),
            );
        }
        let key = self.key.clone();
        let old = Arc::clone(&self.old);
        Some(Extraction::of(values).ignoring(move |k| k != key && !old.contains(k)))
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        true
    }
}

pub struct DeviceTabsAdapter {
    key: String,
    name: String,
    tabs: Option<Vec<LocalTab>>,
    retiring: bool,
    old: Arc<HashSet<String>>,
}

impl DeviceTabsAdapter {
    pub fn new(
        device: &str,
        name: &str,
        tabs: Option<Vec<LocalTab>>,
        retiring: bool,
        ghosts: &[String],
    ) -> DeviceTabsAdapter {
        DeviceTabsAdapter {
            key: format!("tabs:{device}"),
            name: name.to_owned(),
            tabs,
            retiring,
            old: Arc::new(ghost_keys("tabs:", ghosts)),
        }
    }
}

impl Adapter for DeviceTabsAdapter {
    fn prefix(&self) -> &'static str {
        "tabs:"
    }

    fn extract(&mut self, _: &ExtractContext) -> Option<Extraction> {
        let key = self.key.clone();
        let old = Arc::clone(&self.old);
        let ignore = move |k: &str| k != key && !old.contains(k);
        if self.retiring {
            return Some(Extraction::of(IndexMap::new()).ignoring(ignore));
        }
        let Some(tabs) = &self.tabs else {
            if self.old.is_empty() {
                return None;
            }
            let old = Arc::clone(&self.old);
            return Some(Extraction::of(IndexMap::new()).ignoring(move |k| !old.contains(k)));
        };
        let mut recent: Vec<&LocalTab> = tabs.iter().filter(|t| is_web_url(&t.u)).collect();
        recent.sort_by(|a, z| z.at.total_cmp(&a.at));
        let list: Vec<Value> = recent
            .into_iter()
            .take(MAX_DEVICE_TABS)
            .map(|t| json!({ "u": t.u, "t": t.t }))
            .collect();
        let mut values = IndexMap::new();
        values.insert(
            self.key.clone(),
            json!({ "n": self.name, "k": "phone", "tabs": list }),
        );
        Some(Extraction::of(values).ignoring(ignore))
    }

    fn apply(
        &mut self,
        _: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_follow_the_utc_calendar() {
        assert_eq!(day_of(0), "19700101");
        assert_eq!(day_of(-1), "19691231");
        assert_eq!(day_of(951_782_400_000), "20000229");
    }
}
