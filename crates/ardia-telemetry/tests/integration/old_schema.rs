use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_telemetry::schema::{self, ANY_KEY, Status};
use ardia_telemetry::{AppInfo, Config, Poster, counts};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .to_path_buf()
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn shipped_port_sources() -> Vec<(PathBuf, String)> {
    let test_module = regex::Regex::new(r"#\[cfg\(test\)\]\nmod \w+ \{").expect("regex");
    let mut files = Vec::new();
    for krate in std::fs::read_dir(crates_dir()).expect("crates").flatten() {
        rust_sources(&krate.path().join("src"), &mut files);
    }
    files
        .into_iter()
        .filter(|file| !file.ends_with("ardia-telemetry/src/schema.rs"))
        .map(|file| {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let shipped = test_module
                .find(&text)
                .map_or(text.clone(), |at| text[..at.start()].to_owned());
            (file, shipped)
        })
        .collect()
}

fn names_in_port_sources() -> BTreeSet<String> {
    let literal = regex::Regex::new(r#""([$a-z][a-z0-9_$]*)""#).expect("regex");
    shipped_port_sources()
        .iter()
        .flat_map(|(_, shipped)| literal.captures_iter(shipped).map(|c| c[1].to_owned()))
        .collect()
}

fn requires_test(cfg: &str) -> bool {
    let cfg = cfg.trim();
    if cfg == "test" {
        return true;
    }
    let Some(inner) = cfg
        .strip_prefix("all(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let mut depth = 0usize;
    let mut start = 0;
    let mut parts = Vec::new();
    for (at, c) in inner.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&inner[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&inner[start..]);
    parts.into_iter().any(requires_test)
}

fn without_test_modules(text: &str) -> &str {
    let module = regex::Regex::new(r"(?m)^#\[cfg\(([^\n]*)\)\]\n(?:pub(?:\([^)]*\))? )?mod \w+ \{")
        .expect("regex");
    module
        .captures_iter(text)
        .find(|found| requires_test(&found[1]))
        .map_or(text, |found| &text[..found.get(0).expect("match").start()])
}

fn uncalled_emitters(shipped: &[&str]) -> Vec<String> {
    let definition =
        regex::Regex::new(r"(?m)(?:^[ \t]*#\[cfg\(([^\n]*)\)\]\n)?[^\n]*\bfn (note_\w+)")
            .expect("regex");
    let mut defined: BTreeMap<String, usize> = BTreeMap::new();
    for text in shipped {
        for found in definition.captures_iter(text) {
            if !found.get(1).is_some_and(|cfg| requires_test(cfg.as_str())) {
                *defined.entry(found[2].to_owned()).or_default() += 1;
            }
        }
    }
    defined
        .into_iter()
        .filter(|(name, definitions)| {
            let mention = regex::Regex::new(&format!(r"\b{name}\b")).expect("regex");
            let mentions: usize = shipped
                .iter()
                .map(|text| mention.find_iter(text).count())
                .sum();
            mentions <= *definitions
        })
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn every_note_emitter_in_crates_has_a_shipped_caller() {
    let test_only = regex::Regex::new(r"/tests/|(^|/|_)tests?\.rs$").expect("regex");
    let sources: Vec<String> = shipped_port_sources()
        .into_iter()
        .filter(|(file, _)| !test_only.is_match(&file.to_string_lossy()))
        .map(|(_, text)| text)
        .collect();
    let shipped: Vec<&str> = sources
        .iter()
        .map(|text| without_test_modules(text))
        .collect();
    let uncalled = uncalled_emitters(&shipped);
    assert!(
        uncalled.is_empty(),
        "these telemetry emitters are never called outside tests, so the fields they name are listed as sent but never sent; call each where its event happens, or delete it and move its fields to not_yet or not_applicable in crates/ardia-telemetry/port-fields.json: {uncalled:?}"
    );
}

#[test]
fn an_emitter_only_a_platform_test_calls_counts_as_uncalled() {
    let source = "pub fn note_used() {}\npub fn note_tested() {}\n#[cfg(test)]\npub fn note_helper() {}\n#[cfg(any(test, target_os = \"macos\"))]\npub fn note_shipped_on_mac() {}\n#[cfg(all(target_os = \"macos\", not(test)))]\nmod mac {\n    fn live() {\n        super::note_used();\n    }\n}\n#[cfg(all(test, not(windows)))]\nmod tests {\n    fn t() {\n        super::note_tested();\n        super::note_shipped_on_mac();\n    }\n}\n";
    assert_eq!(
        uncalled_emitters(&[without_test_modules(source)]),
        vec!["note_shipped_on_mac".to_owned(), "note_tested".to_owned()]
    );
    assert!(requires_test("all(target_os = \"macos\", test)"));
    assert!(!requires_test("any(test, target_os = \"macos\")"));
    assert!(!requires_test("all(target_os = \"macos\", not(test))"));
}

#[test]
fn every_old_event_and_field_is_sent_not_applicable_or_listed_as_not_yet() {
    let named = names_in_port_sources();
    let mut unaccounted = Vec::new();
    let mut now_sent = Vec::new();
    for (event, old) in schema::old_events() {
        let event_named = named.contains(event);
        match schema::event_status(event) {
            Status::NotApplicable => continue,
            Status::NotYet => {
                if event_named {
                    now_sent.push(event.clone());
                }
                continue;
            }
            Status::Sent if !event_named => unaccounted.push(event.clone()),
            Status::Sent => {}
        }
        for field in old.fields.iter().filter(|field| *field != ANY_KEY) {
            let key = format!("{event}.{field}");
            match schema::status(event, field) {
                Status::Sent if !named.contains(field) => unaccounted.push(key),
                Status::NotYet if named.contains(field) => now_sent.push(key),
                _ => {}
            }
        }
    }
    assert!(
        unaccounted.is_empty(),
        "the old app sends these but nothing in crates/ names them; send them under the old name, or add each to not_applicable (holding the reason) or not_yet in crates/ardia-telemetry/port-fields.json: {unaccounted:?}"
    );
    assert!(
        now_sent.is_empty(),
        "these are named in crates/ now; remove them from not_yet in crates/ardia-telemetry/port-fields.json: {now_sent:?}"
    );
}

#[test]
fn every_port_only_field_is_named_in_crates_and_never_shadows_an_old_one() {
    let named = names_in_port_sources();
    for (key, meaning) in &schema::port_fields().port_only {
        let (event, field) = key.split_once('.').expect("event.field");
        assert!(
            named.contains(field),
            "{key} is listed but nothing counts it"
        );
        assert!(
            schema::old_events()
                .get(event)
                .is_none_or(|old| !old.fields.iter().any(|f| f == field)),
            "{key} is an old field; it belongs to the old schema, not port_only"
        );
        assert!(meaning.len() > 20, "{key}: say what it counts");
    }
}

#[test]
fn every_not_applicable_entry_says_why() {
    for (key, reason) in &schema::port_fields().not_applicable {
        assert!(
            reason.len() > 40,
            "{key}: say why it does not apply to GPUI"
        );
        assert!(
            !schema::port_fields().not_yet.contains(key),
            "{key} is in both lists"
        );
    }
}

#[derive(Default)]
struct Capture {
    bodies: Mutex<Vec<String>>,
}

impl Poster for Capture {
    fn post(&self, _url: &str, _headers: &[(&str, &str)], body: &[u8]) -> u16 {
        self.bodies
            .lock()
            .push(String::from_utf8_lossy(body).into_owned());
        200
    }
}

impl Capture {
    fn event(&self, name: &str) -> Option<BTreeSet<String>> {
        for body in self.bodies.lock().iter() {
            let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            for scope in parsed["resourceLogs"][0]["scopeLogs"]
                .as_array()
                .into_iter()
                .flatten()
            {
                for record in scope["logRecords"].as_array().into_iter().flatten() {
                    if record["body"]["stringValue"] == name {
                        return Some(
                            record["attributes"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|a| a["key"].as_str().map(str::to_owned))
                                .collect(),
                        );
                    }
                }
            }
        }
        None
    }
}

#[test]
fn a_full_usage_snapshot_carries_every_old_key_the_port_measures() {
    let _serial = crate::SERIAL.lock();
    let _scope = ardia_telemetry::scope::isolated();
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("telemetry.json"),
        json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "lastVersion": "9.9.9", "lastBuild": "gpui"}).to_string(),
    )
    .expect("doc");
    let poster = Arc::new(Capture::default());
    ardia_telemetry::start(Config {
        data_dir: dir.path().to_path_buf(),
        info: AppInfo {
            app_version: "9.9.9".into(),
            app_build: Some("gpui".into()),
            isolated: true,
            ..AppInfo::default()
        },
        url: Some("http://127.0.0.1:9/otel/v1/logs".into()),
        poster: Some(poster.clone()),
        continuing: false,
        launch_props: Map::new(),
    });
    counts::count("tabs_opened");
    ardia_telemetry::emit_usage(ardia_telemetry::consent_now().as_ref());
    ardia_telemetry::flush();
    let until = Instant::now() + Duration::from_secs(60);
    let keys = loop {
        if let Some(keys) = poster.event("usage_counts") {
            break keys;
        }
        assert!(Instant::now() < until, "usage_counts was never posted");
        std::thread::sleep(Duration::from_millis(20));
    };
    let old: BTreeSet<String> = schema::old_events()["usage_counts"]
        .fields
        .iter()
        .cloned()
        .collect();
    let measured: BTreeSet<String> = schema::sent_fields("usage_counts")
        .iter()
        .map(|field| (*field).to_owned())
        .collect();
    let missing: Vec<&String> = measured
        .difference(&keys)
        .filter(|field| {
            !schema::SENT_ONLY_WHEN_SET.contains(&format!("usage_counts.{field}").as_str())
        })
        .collect();
    assert!(missing.is_empty(), "missing from the payload: {missing:?}");
    let unmeasured_sent: Vec<&String> = old
        .difference(&measured)
        .filter(|field| keys.contains(*field))
        .collect();
    assert!(
        unmeasured_sent.is_empty(),
        "sent though listed as not measured: {unmeasured_sent:?}"
    );
    ardia_telemetry::client::stop();
}
