use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const OLD_APP_FIELDS: &str = include_str!("../old-app-fields.json");
pub const PORT_FIELDS: &str = include_str!("../port-fields.json");
pub const OS_GAPS: &str = include_str!("../os-gaps.json");
pub const DESKTOP_OS_TYPES: [&str; 3] = ["darwin", "linux", "windows"];
pub const ANY_KEY: &str = "*";
pub const ZERO_FILLED_EVENTS: [&str; 1] = ["usage_counts"];
pub const SENT_ONLY_WHEN_SET: [&str; 1] = ["usage_counts.menu_sleep_kept_reason"];

#[derive(Debug, Deserialize)]
pub struct OldEvent {
    pub from: Vec<String>,
    pub fields: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct PortFields {
    pub not_applicable: BTreeMap<String, String>,
    pub not_yet: BTreeSet<String>,
    #[serde(default)]
    pub port_only: BTreeMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct OsGaps {
    pub fields: BTreeMap<String, BTreeMap<String, String>>,
    pub adapters: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Sent,
    NotApplicable,
    NotYet,
}

static OLD: LazyLock<BTreeMap<String, OldEvent>> =
    LazyLock::new(|| serde_json::from_str(OLD_APP_FIELDS).unwrap_or_default());
static PORT: LazyLock<PortFields> = LazyLock::new(|| {
    serde_json::from_str(PORT_FIELDS).unwrap_or(PortFields {
        not_applicable: BTreeMap::new(),
        not_yet: BTreeSet::new(),
        port_only: BTreeMap::new(),
    })
});
static GAPS: LazyLock<OsGaps> = LazyLock::new(|| serde_json::from_str(OS_GAPS).unwrap_or_default());
static SENT: LazyLock<BTreeMap<&'static str, Vec<&'static str>>> = LazyLock::new(|| {
    OLD.iter()
        .filter(|(event, _)| event_status(event) == Status::Sent)
        .map(|(event, old)| {
            let fields = old
                .fields
                .iter()
                .filter(|field| *field != ANY_KEY && status(event, field) == Status::Sent)
                .map(String::as_str)
                .collect();
            (event.as_str(), fields)
        })
        .collect()
});

pub fn old_events() -> &'static BTreeMap<String, OldEvent> {
    &OLD
}

pub fn port_fields() -> &'static PortFields {
    &PORT
}

pub fn event_status(event: &str) -> Status {
    if PORT.not_applicable.contains_key(event) {
        Status::NotApplicable
    } else if PORT.not_yet.contains(event) {
        Status::NotYet
    } else {
        Status::Sent
    }
}

pub fn status(event: &str, field: &str) -> Status {
    match event_status(event) {
        Status::Sent => {}
        other => return other,
    }
    let key = format!("{event}.{field}");
    if PORT.not_applicable.contains_key(&key) {
        Status::NotApplicable
    } else if PORT.not_yet.contains(&key) {
        Status::NotYet
    } else {
        Status::Sent
    }
}

pub fn os_gaps() -> &'static OsGaps {
    &GAPS
}

pub fn os_gap(event: &str, field: &str, os_type: &str) -> Option<&'static str> {
    GAPS.fields
        .get(&format!("{event}.{field}"))?
        .get(os_type)
        .map(String::as_str)
}

pub fn sent_fields(event: &str) -> &'static [&'static str] {
    SENT.get(event).map_or(&[], Vec::as_slice)
}

pub fn fill_zeros(event: &str, properties: &mut Map<String, Value>) {
    if !ZERO_FILLED_EVENTS.contains(&event) {
        return;
    }
    for field in sent_fields(event) {
        if SENT_ONLY_WHEN_SET.contains(&format!("{event}.{field}").as_str()) {
            continue;
        }
        if !properties.contains_key(*field) {
            properties.insert((*field).to_owned(), json!(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_sent_only_when_set_is_never_filled_with_zero() {
        let mut usage = Map::new();
        fill_zeros("usage_counts", &mut usage);
        assert!(!usage.contains_key("menu_sleep_kept_reason"));
        assert_eq!(usage.get("menu_sleeps_kept_awake"), Some(&json!(0)));
        for key in SENT_ONLY_WHEN_SET {
            let (event, field) = key.split_once('.').expect("event.field");
            assert_eq!(status(event, field), Status::Sent, "{key}");
        }
    }

    #[test]
    fn every_port_fields_file_is_in_the_built_lists() {
        let parsed: PortFields =
            serde_json::from_str(PORT_FIELDS).expect("the built port fields parse");
        assert!(!parsed.not_applicable.is_empty());
        assert!(!parsed.port_only.is_empty());
        assert!(
            parsed
                .not_applicable
                .values()
                .all(|reason| !reason.trim().is_empty())
        );
        assert!(
            parsed
                .port_only
                .values()
                .all(|meaning| !meaning.trim().is_empty())
        );
        for key in parsed.not_applicable.keys() {
            assert!(!parsed.not_yet.contains(key), "{key}");
            assert!(!parsed.port_only.contains_key(key), "{key}");
        }
    }

    #[test]
    fn every_os_gap_names_a_desktop_os_a_reason_and_no_macos_only_promise() {
        let parsed: OsGaps = serde_json::from_str(OS_GAPS).expect("os-gaps.json parses");
        assert!(!parsed.fields.is_empty());
        for (key, by_os) in &parsed.fields {
            assert!(key.split_once('.').is_some(), "{key}: name it event.field");
            assert!(!by_os.is_empty(), "{key}: an entry with no OS");
            assert!(
                !by_os.contains_key("darwin"),
                "{key}: macOS is the reference platform; a field it can't send needs a port-fields.json entry"
            );
            for (os, reason) in by_os {
                assert!(DESKTOP_OS_TYPES.contains(&os.as_str()), "{key}: {os}");
                assert!(!reason.trim().is_empty(), "{key} on {os}: give a reason");
                if let Some(issue) = reason.strip_prefix("tracked:#") {
                    assert!(issue.parse::<u32>().is_ok(), "{key} on {os}: {reason}");
                }
            }
        }
        for (adapter, keys) in &parsed.adapters {
            assert!(
                !keys.is_empty(),
                "{adapter}: name the fields it leaves empty"
            );
            for key in keys {
                for os in ["linux", "windows"] {
                    assert!(
                        parsed
                            .fields
                            .get(key)
                            .is_some_and(|by_os| by_os.contains_key(os)),
                        "{adapter} answers nothing on {os}, so {key} needs a gap for {os}"
                    );
                }
            }
        }
        assert!(os_gap("perf_memory", "browser_wakeups_per_s", "linux").is_some());
        assert_eq!(os_gap("perf_memory", "browser_cpu_pct", "linux"), None);
        assert_eq!(os_gap("perf_launch", "startup_ms", "windows"), None);
    }

    #[test]
    fn port_fields_json_is_the_only_place_a_port_field_lives() {
        let stray = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("port-fields");
        assert!(
            !stray.exists(),
            "{} is read by nothing; move its entries into port-fields.json",
            stray.display()
        );
    }

    #[test]
    fn both_lists_parse_and_name_only_old_events() {
        assert!(OLD.contains_key("usage_counts"));
        assert!(sent_fields("usage_counts").len() > 500);
        for key in PORT.not_applicable.keys().chain(PORT.not_yet.iter()) {
            let (event, field) = key.split_once('.').unwrap_or((key, ""));
            let old = OLD
                .get(event)
                .unwrap_or_else(|| panic!("{key}: no old event"));
            assert!(
                field.is_empty() || old.fields.iter().any(|f| f == field),
                "{key}: the old app never sent this field"
            );
        }
    }

    #[test]
    fn zero_filling_keeps_counted_values_and_skips_unmeasured_fields() {
        let mut usage = Map::new();
        usage.insert("tabs_opened".into(), json!(3));
        fill_zeros("usage_counts", &mut usage);
        assert_eq!(usage["tabs_opened"], json!(3));
        assert_eq!(usage["windows_opened"], json!(0));
        for key in &PORT.not_yet {
            if let Some(field) = key.strip_prefix("usage_counts.") {
                assert!(!usage.contains_key(field), "{field} is not measured yet");
            }
        }
        let mut other = Map::new();
        fill_zeros("perf_launch", &mut other);
        assert!(other.is_empty());
    }
}
