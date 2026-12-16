#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::common;
use crate::common::{difference, load};
use ardia_mobile_sync::companion::adapters::{day_of, is_web_url};
use ardia_mobile_sync::companion::legacy::from_legacy_url;
use ardia_mobile_sync::companion::logins::{escaped_bytes, fillable_origin};
use ardia_mobile_sync::companion::theme::theme_of;
use ardia_mobile_sync::companion::view::data_owner;
use ardia_sync_merge::Clock;
use ardia_sync_merge::scope::{SyncFile, parse_sync_file};
use ardia_sync_merge::{ScopeState, SyncRecord, assign_positions, canonical, hlc_wall};
use serde_json::Value;

fn cases(name: &str) -> Vec<Value> {
    let pure = load("pure.json");
    let list = pure[name].as_array().unwrap().clone();
    assert!(!list.is_empty(), "{name} has cases");
    list
}

fn scope_of(records: &Value, value: impl Fn(&Value) -> Value) -> ScopeState {
    let mut state = ScopeState::default();
    for (key, record) in records.as_object().unwrap() {
        state.put_record(
            key,
            SyncRecord {
                h: "000000000.0000.x".into(),
                v: value(record),
                o: ("x".into(), 1),
            },
        );
    }
    state
}

#[test]
fn canonical_json_matches() {
    for case in cases("canonical") {
        assert_eq!(
            canonical(&case["value"]),
            case["canonical"].as_str().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn hybrid_clock_matches() {
    let mut now = cases("hlc")[0]["now"].as_i64().unwrap();
    let time = Arc::new(AtomicI64::new(now));
    let source = Arc::clone(&time);
    let mut c = Clock::with_clock(
        "devaaaaaaaaaaaaaaaaaaaaaaa",
        None,
        Arc::new(move || source.load(Ordering::SeqCst)),
    );
    let mut first_at = true;
    for case in cases("hlc") {
        if let Some(at) = case["now"].as_i64() {
            now = at;
        }
        time.store(now, Ordering::SeqCst);
        let out = match case["op"].as_str().unwrap() {
            "tick" => c.tick(),
            "at" => {
                let offset = if first_at { -100 } else { 100 };
                first_at = false;
                c.at(now + offset)
            }
            "observe" => {
                c.observe(case["in"].as_str().unwrap());
                c.last()
            }
            other => panic!("unknown op {other}"),
        };
        assert_eq!(out, case["out"].as_str().unwrap(), "{case}");
    }
}

#[test]
fn walls_match() {
    for case in cases("walls") {
        assert_eq!(
            hlc_wall(case["h"].as_str().unwrap()),
            case["wall"].as_i64().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn fractional_positions_match() {
    for case in cases("order") {
        let input: Vec<Option<&str>> = case["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_str)
            .collect();
        let out: Vec<String> = assign_positions(&input);
        let expected: Vec<String> = case["out"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(out, expected, "{case}");
    }
}

#[test]
fn legacy_urls_match() {
    for case in cases("legacy") {
        assert_eq!(
            from_legacy_url(case["url"].as_str().unwrap()),
            case["out"].as_str().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn fillable_origins_match() {
    for case in cases("origins") {
        assert_eq!(
            fillable_origin(case["origin"].as_str().unwrap()),
            case["fillable"].as_bool().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn escaped_bytes_match() {
    for case in cases("escapedBytes")
        .into_iter()
        .filter(|c| !c["text"].as_str().unwrap().contains(common::LONE_SURROGATE))
    {
        assert_eq!(
            escaped_bytes(case["text"].as_str().unwrap()) as u64,
            case["bytes"].as_u64().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn days_match() {
    for case in cases("days") {
        assert_eq!(
            day_of(case["at"].as_i64().unwrap()),
            case["day"].as_str().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn web_urls_match() {
    for case in cases("webUrls") {
        assert_eq!(
            is_web_url(case["url"].as_str().unwrap()),
            case["web"].as_bool().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn themes_match() {
    for case in cases("themes") {
        let app = scope_of(&case["records"], |r| {
            r.get("v").cloned().unwrap_or(Value::Null)
        });
        let profile = case["profileTheme"].clone();
        let theme = theme_of(&app, "p", (!profile.is_null()).then_some(&profile));
        let got = serde_json::to_value(theme).unwrap();
        if let Some(d) = difference(&got, &case["theme"], "theme") {
            panic!("{d}");
        }
    }
}

#[test]
fn data_owners_match() {
    for case in cases("owners") {
        let app = scope_of(&case["records"], Value::clone);
        for (id, owner) in case["owners"].as_object().unwrap() {
            assert_eq!(
                data_owner(Some(&app), id),
                owner.as_str().unwrap(),
                "{case}"
            );
        }
    }
}

#[test]
fn sync_file_parsing_matches() {
    for case in cases("parse") {
        let parsed = parse_sync_file(case["payload"].as_str().unwrap()).map(|file| match file {
            SyncFile::Log(log) => serde_json::to_value(log).unwrap(),
            SyncFile::Snapshot(snapshot) => serde_json::to_value(snapshot).unwrap(),
        });
        let got = parsed.unwrap_or(Value::Null);
        let mut expected = case["file"].clone();
        if let Some(fields) = expected.as_object_mut() {
            fields.retain(|k, _| {
                [
                    "v", "kind", "device", "seq", "at", "ops", "vv", "seen", "records",
                ]
                .contains(&k.as_str())
            });
        }
        if let Some(d) = difference(&got, &expected, "file") {
            panic!("{}: {d}", case["payload"]);
        }
    }
}
