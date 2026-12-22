use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_telemetry::client::{QUEUE_DOC, SendRule};
use ardia_telemetry::{
    AppInfo, CaptureOptions, Config, Histogram, Poster, PreviousSession, SharingSource, counts,
    perf,
};
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use crate::SERIAL;
const SETTLE: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_secs(3);

type Posted = (String, Vec<(String, String)>, String);

#[derive(Default)]
struct Capture {
    bodies: Mutex<Vec<Posted>>,
    status: Mutex<u16>,
}

impl Poster for Capture {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &[u8]) -> u16 {
        let status = *self.status.lock();
        self.bodies.lock().push((
            url.to_owned(),
            headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            String::from_utf8_lossy(body).into_owned(),
        ));
        status
    }
}

impl Capture {
    fn new(status: u16) -> Arc<Capture> {
        let capture = Arc::new(Capture::default());
        *capture.status.lock() = status;
        capture
    }

    fn events(&self) -> Vec<(String, Map<String, Value>)> {
        let mut out = Vec::new();
        for (_, _, body) in self.bodies.lock().iter() {
            let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let scope = &parsed["resourceLogs"][0]["scopeLogs"][0];
            if scope["scope"]["name"] != "ardia.analytics" {
                continue;
            }
            for record in scope["logRecords"].as_array().into_iter().flatten() {
                let mut props = Map::new();
                for attribute in record["attributes"].as_array().into_iter().flatten() {
                    let value = &attribute["value"];
                    let plain = value
                        .get("stringValue")
                        .cloned()
                        .or_else(|| value.get("boolValue").cloned())
                        .or_else(|| {
                            value
                                .get("intValue")
                                .and_then(Value::as_str)
                                .and_then(|n| n.parse::<i64>().ok())
                                .map(Value::from)
                        })
                        .or_else(|| value.get("doubleValue").cloned())
                        .unwrap_or(Value::Null);
                    props.insert(attribute["key"].as_str().unwrap_or("").to_owned(), plain);
                }
                out.push((
                    record["body"]["stringValue"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned(),
                    props,
                ));
            }
        }
        out
    }

    fn names(&self) -> Vec<String> {
        self.events().into_iter().map(|(name, _)| name).collect()
    }
}

fn wait_for(deadline: Duration, check: impl Fn() -> bool) -> bool {
    let until = Instant::now() + deadline;
    while Instant::now() < until {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    check()
}

fn start(dir: &Path, poster: Arc<Capture>) -> ardia_telemetry::ClientSession {
    ardia_telemetry::start(Config {
        data_dir: dir.to_path_buf(),
        info: AppInfo {
            app_version: "9.9.9".into(),
            app_build: Some("gpui".into()),
            dev: false,
            isolated: true,
            ..AppInfo::default()
        },
        url: Some("http://127.0.0.1:9/otel/v1/logs".into()),
        poster: Some(poster),
        continuing: false,
        launch_props: Map::new(),
    })
}

fn flush_until_sent(poster: &Capture, events: &[&str]) -> bool {
    wait_for(SETTLE, || {
        if let Some(client) = ardia_telemetry::client() {
            let _ = client.flush_now(Duration::from_secs(2));
        } else {
            ardia_telemetry::flush();
        }
        let names = poster.names();
        events
            .iter()
            .all(|event| names.iter().any(|name| name == event))
    })
}

fn flush_sends_nothing(poster: &Capture) -> bool {
    ardia_telemetry::flush();
    !wait_for(QUIET, || !poster.bodies.lock().is_empty())
}

fn stop() {
    assert!(ardia_telemetry::client::stop_within(SETTLE));
}

fn queued_on_disk(dir: &Path) -> Option<usize> {
    let queue: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(QUEUE_DOC)).ok()?).ok()?;
    queue["events"].as_array().map(Vec::len)
}

fn sharing_doc(dir: &Path, sharing: bool) {
    std::fs::write(
        dir.join("telemetry.json"),
        json!({"version": 2, "sharing": sharing, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "lastVersion": "9.9.9", "lastBuild": "gpui", "crashCursor": 1}).to_string(),
    )
    .expect("doc");
}

#[test]
fn sharing_off_sends_nothing_and_keeps_only_the_local_copy() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), false);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    counts::count("tabs_opened");
    perf::sample("gpui_frame", 12.0);
    ardia_telemetry::capture("translate_used", Map::new());
    ardia_telemetry::hourly();
    assert!(flush_sends_nothing(&poster));
    assert!(poster.bodies.lock().is_empty());
    let client = ardia_telemetry::client().expect("client");
    assert!(client.persist_now(SETTLE));
    let local = std::fs::read_dir(dir.path().join("Telemetry/local"))
        .expect("local dir")
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect::<String>();
    assert!(local.contains("\"event\":\"app_launched\""));
    assert!(local.contains("\"sent\":false"));
    assert!(local.contains("\"distinct_id\":null"));
    assert!(!local.contains("usage_counts"));
    stop();
}

#[test]
fn nothing_counted_while_off_is_sent_once_sharing_turns_on() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), false);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    counts::count("tabs_opened");
    counts::add("cli_pill_dismissals", 3);
    perf::sample("gpui_frame", 40.0);
    ardia_telemetry::set_sharing(true, SharingSource::Settings, None);
    counts::count("windows_opened");
    ardia_telemetry::hourly();
    assert!(flush_until_sent(
        &poster,
        &["sharing_turned_on", "usage_counts"]
    ));
    let events = poster.events();
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"sharing_turned_on"));
    let usage = &events
        .iter()
        .find(|(n, _)| n == "usage_counts")
        .expect("usage")
        .1;
    assert_eq!(usage.get("windows_opened"), Some(&json!(1)));
    assert_eq!(usage.get("tabs_opened"), Some(&json!(0)));
    assert_eq!(usage.get("cli_pill_dismissals"), Some(&json!(0)));
    assert!(!names.contains(&"perf_journeys"));
    stop();
}

#[test]
fn turning_sharing_off_and_on_again_drops_what_was_counted_before() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    let old = ardia_telemetry::consent_now();
    assert!(old.is_some());
    counts::count("tabs_opened");
    ardia_telemetry::capture("translate_used", Map::new());
    ardia_telemetry::set_sharing(false, SharingSource::Settings, None);
    let client = ardia_telemetry::client().expect("client");
    assert!(client.persist_now(SETTLE));
    let queue: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join(QUEUE_DOC)).expect("queue"))
            .expect("json");
    assert_eq!(queue["events"].as_array().map(Vec::len), Some(0));
    ardia_telemetry::set_sharing(true, SharingSource::Settings, None);
    assert_ne!(ardia_telemetry::consent_now(), old);
    counts::add_for(old.as_ref(), "windows_opened", 1);
    client.capture(
        "translate_used",
        &Map::new(),
        old.as_ref(),
        CaptureOptions::default(),
    );
    counts::count("full_screens_entered");
    ardia_telemetry::hourly();
    assert!(flush_until_sent(&poster, &["usage_counts"]));
    let events = poster.events();
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names.iter().filter(|n| **n == "translate_used").count(), 0);
    let usage = &events
        .iter()
        .find(|(n, _)| n == "usage_counts")
        .expect("usage")
        .1;
    assert_eq!(usage.get("full_screens_entered"), Some(&json!(1)));
    assert_eq!(usage.get("tabs_opened"), Some(&json!(0)));
    assert_eq!(usage.get("windows_opened"), Some(&json!(0)));
    stop();
}

#[test]
fn a_freeze_from_an_earlier_run_counts_for_the_version_that_froze() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    for version in [None, Some("0.0.1-nightly.4")] {
        let props = version.map(|version| ("$app_version".to_owned(), json!(version)));
        ardia_telemetry::capture_raw_now_for(
            "app_freeze",
            Map::from_iter(props),
            Map::from_iter([("freeze_frames".to_owned(), json!("A100"))]),
            ardia_telemetry::consent_now().as_ref(),
        );
    }
    assert!(wait_for(SETTLE, || {
        ardia_telemetry::flush();
        let names = poster.names();
        names.iter().filter(|name| *name == "app_freeze").count() == 2
    }));
    let mut versions: Vec<Value> = poster
        .events()
        .into_iter()
        .filter(|(name, _)| name == "app_freeze")
        .map(|(_, event)| event["$app_version"].clone())
        .collect();
    versions.sort_by_key(Value::to_string);
    assert_eq!(versions, [json!("0.0.1-nightly.4"), json!("9.9.9")]);
    stop();
}

#[test]
fn a_batch_has_the_old_shape_and_headers() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    let session = start(dir.path(), poster.clone());
    assert_eq!(session.previous, PreviousSession::Clean);
    let mut props = Map::new();
    props.insert("split_view_closes".into(), json!(2));
    props.insert(
        "title".into(),
        json!("open https://secret.example/path now"),
    );
    props.insert("Not A Key".into(), json!(1));
    props.insert("nested".into(), json!({"a": 1}));
    ardia_telemetry::capture("split_view_opened", props);
    assert!(flush_until_sent(&poster, &["split_view_opened"]));
    let (url, headers, body) = poster
        .bodies
        .lock()
        .iter()
        .find(|(_, _, body)| body.contains("split_view_opened"))
        .cloned()
        .expect("batch");
    assert_eq!(url, "http://127.0.0.1:9/otel/v1/logs");
    assert!(headers.contains(&(
        "X-Ardia-Key".into(),
        "ak_app_41b5d0762fd8ade6949ac2ac".into()
    )));
    assert!(headers.contains(&("Content-Type".into(), "application/json".into())));
    let parsed: Value = serde_json::from_str(&body).expect("json");
    let resource: Vec<&str> = parsed["resourceLogs"][0]["resource"]["attributes"]
        .as_array()
        .expect("resource")
        .iter()
        .filter_map(|a| a["key"].as_str())
        .collect();
    assert_eq!(
        resource,
        [
            "service.name",
            "service.version",
            "deployment.environment",
            "os.type",
            "host.arch"
        ]
    );
    let events = poster.events();
    let (_, opened) = events
        .iter()
        .find(|(n, _)| n == "split_view_opened")
        .expect("event");
    assert_eq!(
        opened["distinct_id"],
        "11111111-2222-4333-8444-555555555555"
    );
    assert_eq!(opened["$lib"], "ardia-telemetry");
    assert_eq!(opened["$environment"], "test");
    assert_eq!(opened["$app_version"], "9.9.9");
    assert_eq!(opened["$process_person_profile"], false);
    assert_eq!(opened["$geoip_disable"], true);
    assert_eq!(opened["split_view_closes"], 2);
    assert_eq!(opened["title"], "open <url> now");
    assert!(!opened.contains_key("Not A Key") && !opened.contains_key("nested"));
    assert!(
        opened["$session_id"]
            .as_str()
            .is_some_and(|s| s.len() == 36)
    );
    assert!(!body.contains("secret.example"));
    stop();
}

#[test]
fn a_failed_post_keeps_the_batch_and_a_400_drops_it() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(503);
    start(dir.path(), poster.clone());
    ardia_telemetry::capture("translate_used", Map::new());
    assert!(flush_until_sent(&poster, &["translate_used"]));
    let client = ardia_telemetry::client().expect("client");
    assert!(wait_for(SETTLE, || client.dev_state().queued_events >= 2));
    *poster.status.lock() = 400;
    poster.bodies.lock().clear();
    assert!(wait_for(SETTLE, || {
        ardia_telemetry::flush();
        client.persist_now(SETTLE) && queued_on_disk(dir.path()) == Some(0)
    }));
    assert!(poster.names().contains(&"translate_used".to_owned()));
    assert_eq!(
        ardia_telemetry::client::backoff_after(1),
        Duration::from_secs(30)
    );
    assert_eq!(
        ardia_telemetry::client::backoff_after(20),
        Duration::from_secs(1800)
    );
    stop();
}

#[test]
fn a_queue_from_an_earlier_period_is_not_sent_after_a_restart() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(503);
    start(dir.path(), poster);
    ardia_telemetry::capture("translate_used", Map::new());
    let client = ardia_telemetry::client().expect("client");
    assert!(client.persist_now(SETTLE));
    stop();
    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("telemetry.json")).expect("doc"),
    )
    .expect("json");
    let mut queue: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.path().join(QUEUE_DOC)).expect("queue"))
            .expect("json");
    assert_eq!(queue["epoch"], saved["epoch"]);
    queue["epoch"] = json!("an-older-period");
    std::fs::write(dir.path().join(QUEUE_DOC), queue.to_string()).expect("write");
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    assert!(flush_until_sent(&poster, &["app_launched"]));
    let names = poster.names();
    assert!(!names.contains(&"translate_used".to_owned()));
    assert!(names.contains(&"app_launched".to_owned()));
    stop();
}

#[test]
fn sharing_saved_without_an_install_id_reads_as_off_and_turning_on_keeps_the_id() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("telemetry.json"),
        r#"{"version":2,"sharing":true}"#,
    )
    .expect("doc");
    let poster = Capture::new(200);
    start(dir.path(), poster);
    assert!(!ardia_telemetry::is_sharing());
    assert!(ardia_telemetry::consent_now().is_none());
    ardia_telemetry::set_sharing(true, SharingSource::Onboarding, None);
    let client = ardia_telemetry::client().expect("client");
    let first = client.shown().install_id.expect("id");
    assert_eq!(&first[14..15], "4");
    ardia_telemetry::set_sharing(false, SharingSource::Settings, None);
    ardia_telemetry::set_sharing(true, SharingSource::Settings, None);
    assert_eq!(client.shown().install_id, Some(first.clone()));
    let replaced = client.replace_install_id();
    assert_ne!(replaced, first);
    assert!(client.is_sharing());
    stop();
}

#[test]
fn a_newer_state_file_keeps_its_id_and_choice() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(
        dir.path().join("telemetry.json"),
        r#"{"version":7,"sharing":true,"installId":"keep-me","epoch":"e1","futureField":1}"#,
    )
    .expect("doc");
    let poster = Capture::new(200);
    start(dir.path(), poster);
    let client = ardia_telemetry::client().expect("client");
    assert!(client.is_sharing());
    assert_eq!(client.shown().install_id.as_deref(), Some("keep-me"));
    assert_eq!(client.saved_number("futureField"), Some(1));
    stop();
}

#[test]
fn an_unclean_quit_is_reported_and_a_clean_one_is_not() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    stop();
    let session = start(dir.path(), poster.clone());
    assert_eq!(session.previous, PreviousSession::Unclean);
    ardia_telemetry::session_ending();
    stop();
    let session = start(dir.path(), poster.clone());
    assert_eq!(session.previous, PreviousSession::Clean);
    assert!(flush_until_sent(
        &poster,
        &["app_launched", "app_session_ended"]
    ));
    let events = poster.events();
    assert!(
        events
            .iter()
            .any(|(n, p)| n == "app_launched" && p["previous_session"] == "unclean")
    );
    assert!(events.iter().any(|(n, _)| n == "app_session_ended"));
    stop();
}

#[test]
fn perf_summaries_ride_perf_journeys_with_buckets_only() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    for ms in [5.0, 10.0, 20.0, 120.0] {
        perf::sample("gpui_frame", ms);
    }
    let mut buckets = [0; perf::BUCKETS];
    buckets[1] = 9;
    buckets[4] = 1;
    perf::submit_histogram(
        "gpui_layout",
        &Histogram {
            buckets,
            max_ms: 80.0,
        },
    );
    perf::sample("Not Valid", 3.0);
    ardia_telemetry::hourly();
    assert!(flush_until_sent(&poster, &["perf_journeys"]));
    let events = poster.events();
    let (_, journeys) = events
        .iter()
        .find(|(n, _)| n == "perf_journeys")
        .expect("journeys");
    assert_eq!(journeys["gpui_frame_n"], 4);
    assert_eq!(journeys["gpui_frame_p50"], 20);
    assert_eq!(journeys["gpui_frame_max"], 120);
    assert_eq!(journeys["gpui_frame_h8"], 1);
    assert_eq!(journeys["gpui_frame_h250"], 1);
    assert_eq!(journeys["gpui_layout_n"], 10);
    assert_eq!(journeys["gpui_layout_p50"], 16);
    assert_eq!(journeys["gpui_layout_p95"], 80);
    assert!(!journeys.keys().any(|k| k.starts_with("Not")));
    stop();
}

#[test]
fn the_daily_ping_has_no_install_id_and_goes_once_a_day() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), false);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    let client = ardia_telemetry::client().expect("client");
    let now = 1_795_512_295_184;
    use ardia_telemetry::daily::{DailyResult, send_daily_ping};
    assert_eq!(
        send_daily_ping(&client, true, Some("stable"), now),
        DailyResult::Sent
    );
    assert_eq!(
        send_daily_ping(&client, true, Some("stable"), now + 1000),
        DailyResult::Already
    );
    let events = poster.events();
    let (_, ping) = events
        .iter()
        .find(|(n, _)| n == "daily_active")
        .expect("ping");
    assert_eq!(ping["distinct_id"], ping["uuid"]);
    assert_ne!(ping["distinct_id"], "11111111-2222-4333-8444-555555555555");
    assert_eq!(ping["$lib"], "ardia-daily");
    assert_eq!(ping["channel"], "stable");
    assert_eq!(ping["first"], false);
    assert!(!ping.contains_key("$session_id"));
    stop();
}

#[test]
fn shipped_builds_post_to_ardia_dev_and_dev_builds_only_dry_run() {
    let shipped = SendRule::new(
        &AppInfo {
            dev: false,
            isolated: false,
            ..AppInfo::default()
        },
        None,
    );
    assert_eq!(shipped.url, "https://ardia.dev/otel/v1/logs");
    assert!(shipped.events && shipped.daily);
    let scratch = SendRule::new(
        &AppInfo {
            dev: false,
            isolated: true,
            ..AppInfo::default()
        },
        None,
    );
    assert!(!scratch.events && !scratch.daily);
    let dev = SendRule::new(
        &AppInfo {
            dev: true,
            ..AppInfo::default()
        },
        None,
    );
    assert!(!dev.events);
}

static PERIODS_SEEN: Mutex<Vec<bool>> = Mutex::new(Vec::new());
static WATCHING_PERIODS: std::sync::Once = std::sync::Once::new();

fn watch_doc(dir: &Path, started: i64, until: i64, checked: i64) {
    std::fs::write(
        dir.join("telemetry.json"),
        json!({"version": 2, "sharing": true, "installId": "11111111-2222-4333-8444-555555555555", "decidedAt": 1, "askDoneAt": 1, "lastVersion": "9.9.9", "lastBuild": "gpui", "epoch": "watch-period", "watchReport": "FB-1", "watchStartedAt": started, "watchUntil": until, "sharingUntil": until, "watchCountedMs": 0, "watchCheckedAt": checked}).to_string(),
    )
    .expect("doc");
}

fn starts_off_without_publishing_sharing(dir: &Path) {
    WATCHING_PERIODS.call_once(|| {
        ardia_telemetry::consent::on_period_change(|| {
            PERIODS_SEEN
                .lock()
                .push(ardia_telemetry::consent_now().is_some());
        });
    });
    PERIODS_SEEN.lock().clear();
    let poster = Capture::new(200);
    start(dir, poster.clone());
    assert!(ardia_telemetry::consent_now().is_none());
    assert!(!ardia_telemetry::is_sharing());
    assert!(!PERIODS_SEEN.lock().iter().any(|on| *on));
    let client = ardia_telemetry::client().expect("client");
    assert!(client.persist_now(SETTLE));
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("telemetry.json")).expect("doc"))
            .expect("json");
    assert_eq!(saved["sharing"], false);
    assert_eq!(saved["sharingUntil"], Value::Null);
    assert_eq!(saved["watchReport"], Value::Null);
    assert!(flush_sends_nothing(&poster));
    stop();
}

#[test]
fn temporary_sharing_that_ran_out_while_quit_is_off_before_launch_publishes_it() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    let now = ardia_telemetry::ids::now_ms();
    let day = 86_400_000;
    watch_doc(dir.path(), now - 20 * day, now - 6 * day, now - 20 * day);
    starts_off_without_publishing_sharing(dir.path());
    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("telemetry.json")).expect("doc"),
    )
    .expect("json");
    assert_eq!(saved["watchEndedNotice"], "FB-1");
}

#[test]
fn temporary_sharing_ends_when_the_clock_went_back_past_its_start() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    let now = ardia_telemetry::ids::now_ms();
    let day = 86_400_000;
    watch_doc(dir.path(), now + day, now + 10 * day, now + day);
    starts_off_without_publishing_sharing(dir.path());
}

#[test]
fn temporary_sharing_ends_while_running_through_the_opt_out_path() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    let now = ardia_telemetry::ids::now_ms();
    watch_doc(dir.path(), now - 1_000, now + 600_000, now - 1_000);
    let poster = Capture::new(200);
    start(dir.path(), poster);
    assert!(ardia_telemetry::consent_now().is_some());
    let client = ardia_telemetry::client().expect("client");
    client.check_watch(now + 601_000);
    assert!(ardia_telemetry::consent_now().is_none());
    assert!(!client.is_sharing());
    assert_eq!(
        client.saved_text("watchEndedNotice").as_deref(),
        Some("FB-1")
    );
    stop();
}

#[test]
fn the_hourly_report_on_the_worker_reads_the_local_store_without_waiting_on_itself() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    let client = ardia_telemetry::client().expect("client");
    ardia_telemetry::schedule_hourly(&client, Duration::ZERO);
    assert!(client.persist_now(SETTLE));
    assert!(flush_until_sent(
        &poster,
        &[ardia_telemetry::LOCAL_STORE_EVENT]
    ));
    assert!(
        poster
            .names()
            .contains(&ardia_telemetry::LOCAL_STORE_EVENT.to_owned())
    );
    stop();
}

#[test]
fn launch_keeps_the_time_a_watch_ran_while_quit_even_if_the_clock_then_goes_back() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    let now = ardia_telemetry::ids::now_ms();
    let day = 86_400_000;
    watch_doc(dir.path(), now - 9 * day, now + 5 * day, now - 9 * day);
    let poster = Capture::new(200);
    start(dir.path(), poster);
    let client = ardia_telemetry::client().expect("client");
    assert!(
        client
            .saved_number("watchCheckedAt")
            .is_some_and(|at| at >= now)
    );
    client.check_watch(now - 8 * day);
    assert!(
        client
            .saved_number("watchCountedMs")
            .is_some_and(|counted| counted >= 9 * day - 60_000)
    );
    assert!(client.is_sharing());
    stop();
}

fn local_lines(dir: &Path) -> String {
    std::fs::read_dir(dir.join("Telemetry/local"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| std::fs::read_to_string(entry.path()).unwrap_or_default())
                .collect::<String>()
        })
        .unwrap_or_default()
}

#[test]
fn a_delayed_switch_cannot_repopulate_the_log_after_a_clear_or_id_reset() {
    let _serial = SERIAL.lock();
    for (sharing, reset_id, expected_uploads) in [
        (true, true, 1),
        (false, true, 0),
        (true, false, 2),
        (false, false, 0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        sharing_doc(dir.path(), sharing);
        let poster = Capture::new(200);
        start(dir.path(), poster.clone());
        let client = ardia_telemetry::client().unwrap();
        let switch = || {
            let pending = ardia_telemetry::DeferredCapture::try_current().unwrap();
            let capture = pending.at_frame(ardia_telemetry::ids::now_ms());
            move |via: &'static str| {
                capture(
                    "profile_switched",
                    &Map::from_iter([("via".into(), json!(via))]),
                );
            }
        };
        let delayed = switch();
        if reset_id {
            ardia_telemetry::reset_anonymous_id(&client);
        } else {
            client.clear_local();
        }
        let fresh = switch();
        std::thread::spawn(move || {
            let _other = ardia_telemetry::scope::isolated();
            delayed("swipe");
            fresh("switcher");
        })
        .join()
        .unwrap();
        assert!(client.flush_now(SETTLE));
        stop();
        let uploads = poster
            .names()
            .into_iter()
            .filter(|name| name == "profile_switched")
            .count();
        assert_eq!(uploads, expected_uploads);
        let local = local_lines(dir.path());
        let mut records = local
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|row| row["event"] == "profile_switched");
        let record = records.next().unwrap();
        assert_eq!(record["properties"]["via"], "switcher");
        assert_eq!(record["sent"], sharing);
        assert!(records.next().is_none());
    }
}

#[test]
fn a_launch_while_sharing_was_off_is_not_sent_when_the_hardware_probe_finishes_after_opting_in() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), false);
    let poster = Capture::new(200);
    let (release, held) = std::sync::mpsc::channel::<()>();
    ardia_telemetry::start_probing_launch(
        Config {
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
        },
        Box::new(move || {
            let _ = held.recv_timeout(SETTLE);
            Map::new()
        }),
    );
    let client = ardia_telemetry::client().expect("client");
    client.set_sharing(true, SharingSource::Settings, None);
    let _ = release.send(());
    assert!(wait_for(SETTLE, || {
        client.persist_now(SETTLE);
        local_lines(dir.path()).contains("\"event\":\"app_launched\"")
    }));
    assert!(client.flush_now(Duration::from_secs(2)));
    assert!(!poster.names().contains(&"app_launched".to_owned()));
    let local = local_lines(dir.path());
    let launched = local
        .lines()
        .find(|line| line.contains("\"event\":\"app_launched\""))
        .unwrap_or_default();
    assert!(launched.contains("\"sent\":false"), "{launched}");
    stop();
}

#[test]
fn post_stats_from_an_earlier_consent_period_are_not_reported_in_the_next_one() {
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().expect("dir");
    sharing_doc(dir.path(), true);
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    let client = ardia_telemetry::client().expect("client");
    let first = ardia_telemetry::consent_now();
    client.take_post_stats(first.as_ref());
    ardia_telemetry::capture("translate_used", Map::new());
    assert!(flush_until_sent(&poster, &["translate_used"]));
    assert!(wait_for(SETTLE, || {
        client.post_requests(first.as_ref()) > 0
    }));
    ardia_telemetry::reset_anonymous_id(&client);
    let next = ardia_telemetry::consent_now();
    assert_ne!(first, next);
    assert_eq!(client.take_post_stats(next.as_ref()), (0, 0, 0));
    stop();
}

#[test]
fn a_layout_exception_without_asi_reaches_the_native_crash_upload_after_restart() {
    use ardia_telemetry::native_crash::{Owner, report_new, save_layout_exception};

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    let note = dir.path().join("telemetry-layout-exception.json");
    let line =
        "ardia-layout-writes page=1 callbacks=3 exc=layout_loop dirty=page_container writer=page";
    let poster = Capture::new(200);
    sharing_doc(dir.path(), false);
    start(dir.path(), poster.clone());
    save_layout_exception(line);
    assert!(!note.exists());
    stop();

    sharing_doc(dir.path(), true);
    start(dir.path(), poster.clone());
    save_layout_exception(line);
    let saved = ardia_telemetry::store::read_json(&note).unwrap();
    stop();

    let owner = Owner {
        executable: "/Applications/Ardia.app/Contents/MacOS/Ardia".into(),
        bundle: "/Applications/Ardia.app".into(),
        bundle_id: "dev.ardia".into(),
        ..Owner::default()
    };
    let report = dir.path().join("Ardia-layout.ips");
    let header = json!({"bundleID": owner.bundle_id});
    let body = json!({
        "procPath": owner.executable, "pid": std::process::id(),
        "procLaunch": "2026-12-22 00:47:48.8769 +0000",
        "exception": {"type": "EXC_BREAKPOINT", "signal": "SIGTRAP"},
        "lastExceptionBacktrace": [{"imageIndex":0, "imageOffset": 42}]
    });
    std::fs::write(&report, format!("{header}\n{body}")).unwrap();
    ardia_telemetry::native_crash::note_run(
        dir.path(),
        std::process::id(),
        1_797_900_468_876,
        &Default::default(),
    );
    let at = Duration::from_millis(saved["at"].as_u64().unwrap());
    std::fs::File::options()
        .write(true)
        .open(&report)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + at)
        .unwrap();
    start(dir.path(), poster.clone());
    let client = ardia_telemetry::client().unwrap();
    assert_eq!(
        report_new(
            &client,
            &owner,
            dir.path(),
            ardia_telemetry::consent_now().as_ref(),
            &|_| Map::new()
        ),
        1
    );
    assert!(!note.exists());
    assert!(flush_until_sent(&poster, &["$exception"]));
    let (_, props) = poster
        .events()
        .into_iter()
        .find(|(name, _)| name == "$exception")
        .unwrap();
    assert_eq!(props["source"], "native_crash");
    assert_eq!(props["crash_layout_exception"], "layout_loop");
    assert_eq!(props["crash_layout_dirty_view"], "page_container");
    assert_eq!(props["crash_layout_last_writer"], "page");
    assert_eq!(props["crash_layout_writes_callbacks"], 3);
    assert!(!json!(props).to_string().contains("ardia-layout-writes"));
    stop();
}

const LINUX: u32 = 0x8201;
const WINDOWS: u32 = 2;

fn small_dump(platform: u32, crashed_at_s: u32) -> Vec<u8> {
    let words = |values: &[u32]| -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    };
    let mut dump = words(&[0x504d_444d, 0, 3, 32, 0, crashed_at_s, 0, 0]);
    let (system, thrown, modules) = (56_u32, 168_u32, 112_u32);
    let first = 32 + 3 * 12;
    dump.extend(words(&[7, system, first, 6, thrown, first + system]));
    dump.extend(words(&[4, modules, first + system + thrown]));
    let mut info = words(&[9, 0, 0, 0, 0, platform]);
    info.resize(system as usize, 0);
    let mut exception = words(&[1, 0, 11, 1]);
    exception.resize(thrown as usize, 0);
    let name = first + system + thrown + modules;
    let mut list = words(&[1, 0x1000, 0, 0x1000, 0, 0, name]);
    list.resize(modules as usize, 0);
    let path: Vec<u8> = "ardia".encode_utf16().flat_map(u16::to_le_bytes).collect();
    for part in [info, exception, list, words(&[10]), path] {
        dump.extend(part);
    }
    dump
}

#[test]
fn a_crash_dump_written_while_sharing_was_off_is_never_sent() {
    use ardia_telemetry::native_crash::report_new_dumps;

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    let crashes = dir.path().join("Crash Reports");
    std::fs::create_dir_all(crashes.join("pending")).unwrap();
    let report = |poster: &Arc<Capture>| {
        let client = ardia_telemetry::client().unwrap();
        let consent = ardia_telemetry::consent_now();
        let sent = report_new_dumps(&client, &crashes, consent.as_ref(), &|_| Map::new());
        ardia_telemetry::flush();
        (sent, poster.names().iter().any(|name| name == "$exception"))
    };
    let poster = Capture::new(200);
    sharing_doc(dir.path(), false);
    start(dir.path(), poster.clone());
    std::fs::write(
        crashes.join("pending/off.dmp"),
        small_dump(LINUX, 1_000_000),
    )
    .unwrap();
    assert_eq!(report(&poster), (0, false));
    std::fs::write(
        crashes.join("pending/unread.dmp"),
        small_dump(LINUX, 1_000_000),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    ardia_telemetry::set_sharing(true, SharingSource::Settings, None);
    assert_eq!(
        report(&poster),
        (0, false),
        "the crash happened with sharing off"
    );
    std::thread::sleep(Duration::from_millis(5));
    std::fs::write(crashes.join("pending/on.dmp"), small_dump(LINUX, 1_000_000)).unwrap();
    assert_eq!(report(&poster).0, 1);
    assert_eq!(report(&poster).0, 0, "a crash is reported once");
    assert!(flush_until_sent(&poster, &["$exception"]));
    stop();
}

fn exceptions(poster: &Capture) -> Vec<Map<String, Value>> {
    poster
        .events()
        .into_iter()
        .filter(|(name, _)| name == "$exception")
        .map(|(_, props)| props)
        .collect()
}

#[test]
fn no_launch_sends_a_crash_from_another_profile_on_linux_or_windows() {
    use ardia_telemetry::native_crash::dump_folder::{linux_database, windows_database};
    use ardia_telemetry::native_crash::report_new_dumps;

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    let everyday = dir.path().join("config/ardia");
    let scratch = dir.path().join("scratch/Chromium");
    let telemetry = dir.path().join("telemetry");
    std::fs::create_dir_all(&telemetry).unwrap();
    sharing_doc(&telemetry, true);
    let poster = Capture::new(200);
    start(&telemetry, poster.clone());
    let crash = |folder: &Path, platform| {
        std::fs::create_dir_all(folder.join("pending")).unwrap();
        std::fs::write(
            folder.join("pending/one.dmp"),
            small_dump(platform, 1_000_000),
        )
        .unwrap();
    };
    crash(&everyday.join("Crash Reports"), LINUX);
    crash(&everyday.join("Ardia Crash Reports"), LINUX);
    crash(&everyday.join("Crashpad"), WINDOWS);
    let client = ardia_telemetry::client().unwrap();
    let report = |database: Option<std::path::PathBuf>| {
        let consent = ardia_telemetry::consent_now();
        database.map_or(0, |database| {
            report_new_dumps(&client, &database, consent.as_ref(), &|_| Map::new())
        })
    };
    let linux =
        |profile: &Path, location: Option<&Path>| linux_database(profile, location, |a, b| a == b);
    let shared = everyday.join("Crash Reports");
    let inherited = everyday.join("Ardia Crash Reports");
    for database in [
        linux(&scratch, None),
        linux(&scratch, Some(&shared)),
        linux(&scratch, Some(&inherited)),
        linux(&scratch, Some(&scratch.join("Ardia Crash Reports"))),
        linux(&everyday, None),
        linux(&everyday, Some(&shared)),
        windows_database(&scratch, None),
        windows_database(&scratch, Some(&everyday.join("Crashpad"))),
    ] {
        assert_eq!(report(database.clone()), 0, "{database:?}");
    }
    ardia_telemetry::flush();
    assert!(exceptions(&poster).is_empty());

    crash(&scratch.join("Ardia Crash Reports"), LINUX);
    crash(&scratch.join("Crashpad"), WINDOWS);
    assert_eq!(
        report(linux(&scratch, Some(&scratch.join("Ardia Crash Reports")))),
        1
    );
    assert_eq!(report(windows_database(&scratch, None)), 1);
    stop();
}

#[test]
fn a_crash_from_before_this_version_ran_never_names_this_version() {
    use ardia_telemetry::native_crash::report_new_dumps;

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    let crashes = dir.path().join("Crashpad");
    std::fs::create_dir_all(crashes.join("reports")).unwrap();
    sharing_doc(dir.path(), true);
    let doc = dir.path().join("telemetry.json");
    let updated = std::fs::read_to_string(&doc)
        .unwrap()
        .replace("\"9.9.9\"", "\"9.9.8\"");
    std::fs::write(&doc, updated).unwrap();
    let poster = Capture::new(200);
    start(dir.path(), poster.clone());
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as u32;
    let client = ardia_telemetry::client().unwrap();
    let mut versions = Vec::new();
    for (name, crashed_at) in [("a", now_s - 60), ("b", now_s + 5)] {
        let dump = crashes.join(format!("reports/{name}.dmp"));
        std::fs::write(dump, small_dump(WINDOWS, crashed_at)).unwrap();
        let consent = ardia_telemetry::consent_now();
        let sent = report_new_dumps(&client, &crashes, consent.as_ref(), &|report| {
            Map::from_iter([("dump".to_owned(), json!(report.time))])
        });
        assert_eq!(sent, 1, "{name}");
        assert!(flush_until_sent(&poster, &["$exception"]));
    }
    for props in exceptions(&poster) {
        let crashed_at = props["dump"].as_f64().unwrap();
        versions.push((crashed_at, props["crashed_version"].clone()));
    }
    versions.sort_by(|a, b| a.0.total_cmp(&b.0));
    let versions: Vec<_> = versions.into_iter().map(|(_, version)| version).collect();
    assert_eq!(
        versions,
        ["unknown", "9.9.9"],
        "the older crash comes first"
    );
    stop();
}

#[test]
fn progress_in_one_crash_folder_never_counts_for_another() {
    use ardia_telemetry::native_crash::report_new_dumps;

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    sharing_doc(dir.path(), true);
    start(dir.path(), Capture::new(200));
    let crash = |profile: &str, name: &str, at_s: u64| {
        let folder = dir.path().join(profile).join("pending");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
        std::fs::write(&path, small_dump(LINUX, 1_000_000)).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(at_s))
            .unwrap();
    };
    let client = ardia_telemetry::client().unwrap();
    let report = |profile: &str| {
        let consent = ardia_telemetry::consent_now();
        report_new_dumps(
            &client,
            &dir.path().join(profile),
            consent.as_ref(),
            &|_| Map::new(),
        )
    };
    crash("one", "new.dmp", 9_000);
    crash("two", "old.dmp", 5_000);
    assert_eq!(report("one"), 1);
    assert_eq!(
        report("two"),
        1,
        "an older crash in a folder never read before"
    );
    assert_eq!((report("one"), report("two")), (0, 0));
    crash("two", "later.dmp", 6_000);
    assert_eq!((report("one"), report("two")), (0, 1));
    stop();
}

#[test]
fn sharing_with_no_recorded_start_counts_from_now_and_sends_no_older_crash() {
    use ardia_telemetry::native_crash::{Owner, report_new, report_new_dumps};

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    sharing_doc(dir.path(), true);
    let doc = dir.path().join("telemetry.json");
    let older = std::fs::read_to_string(&doc).unwrap();
    let older = older.replace(",\"crashCursor\":1", "");
    let owner = Owner {
        executable: "/Applications/Ardia.app/Contents/MacOS/Ardia".into(),
        bundle: "/Applications/Ardia.app".into(),
        ..Owner::default()
    };
    ardia_telemetry::native_crash::note_run(
        dir.path(),
        700,
        1_797_900_468_876,
        &Default::default(),
    );
    let crash = |name: &str| {
        std::thread::sleep(Duration::from_millis(5));
        let pending = dir.path().join("pending");
        std::fs::create_dir_all(&pending).unwrap();
        let dump = small_dump(LINUX, 1_000_000);
        std::fs::write(pending.join(format!("{name}.dmp")), dump).unwrap();
        let body = json!({
            "procPath": owner.executable, "exception": {"signal": "SIGSEGV"},
            "pid": 700, "procLaunch": "2026-12-22 00:47:48.8769 +0000",
        });
        let report = dir.path().join(format!("Ardia-{name}.ips"));
        std::fs::write(report, format!("{{}}\n{body}")).unwrap();
        std::thread::sleep(Duration::from_millis(5));
    };
    for mac in [true, false] {
        std::fs::write(&doc, &older).unwrap();
        start(dir.path(), Capture::new(200));
        let client = ardia_telemetry::client().unwrap();
        assert!(client.is_sharing());
        assert_eq!(client.saved_number("crashCursor"), None);
        let report = || {
            let consent = ardia_telemetry::consent_now();
            let context = |_: &_| Map::new();
            if mac {
                report_new(&client, &owner, dir.path(), consent.as_ref(), &context)
            } else {
                report_new_dumps(&client, dir.path(), consent.as_ref(), &context)
            }
        };
        crash("before");
        assert_eq!(report(), 0, "mac {mac}");
        crash("after");
        assert_eq!(report(), 1, "mac {mac}");
        stop();
    }
}

#[test]
fn on_a_mac_no_copy_sends_the_crash_of_another_copy_of_the_same_app() {
    use ardia_telemetry::native_crash::{Owner, note_run, note_still_running, report_new};

    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    let (everyday, reports) = (dir.path().join("everyday"), dir.path().join("reports"));
    let second = dir.path().join("second");
    for folder in [&everyday, &second, &reports] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let owner = Owner {
        executable: "/Applications/Ardia.app/Contents/MacOS/Ardia".into(),
        bundle: "/Applications/Ardia.app".into(),
        bundle_id: "com.ardia.browser".into(),
        helpers: vec![("Ardia Helper (Renderer)".into(), None)],
        ..Owner::default()
    };
    let started = 1_797_900_468_876;
    let last_seen = std::time::UNIX_EPOCH + Duration::from_millis(started as u64 + 60_000);
    for (folder, pid) in [(&everyday, 41_140), (&second, 35_557)] {
        note_run(folder, pid, started, &Default::default());
        note_still_running(folder, pid, started, last_seen);
    }
    let page = "/Applications/Ardia.app/Contents/Frameworks/Chromium Framework.framework/Versions/1/Helpers/Ardia Helper (Renderer).app/Contents/MacOS/Ardia Helper (Renderer)";
    let crash = |name: &str, path: &str, pid: u32, parent: u32| {
        let body = json!({
            "procPath": path, "pid": pid, "parentPid": parent,
            "procLaunch": "2026-12-22 00:47:48.8769 +0000",
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV"},
        });
        std::fs::write(reports.join(name), format!("{{}}\n{body}")).unwrap();
    };
    sharing_doc(&everyday, true);
    let poster = Capture::new(200);
    start(&everyday, poster.clone());
    let client = ardia_telemetry::client().unwrap();
    let report = || {
        let consent = ardia_telemetry::consent_now();
        report_new(&client, &owner, &reports, consent.as_ref(), &|_| Map::new())
    };
    crash("Ardia-second.ips", &owner.executable, 35_557, 1);
    crash("Ardia Helper (Renderer)-second.ips", page, 35_600, 35_557);
    assert_eq!(report(), 0, "the second copy's browser and page crashes");
    ardia_telemetry::flush();
    assert!(exceptions(&poster).is_empty());
    for n in 0..8 {
        crash(
            &format!("Ardia-second-{n}.ips"),
            &owner.executable,
            35_557,
            1,
        );
    }
    crash("Ardia-own.ips", &owner.executable, 41_140, 1);
    crash("Ardia Helper (Renderer)-own.ips", page, 41_200, 41_140);
    assert_eq!(
        report(),
        2,
        "our own browser and page crashes, and only those"
    );
    assert_eq!(report(), 0);
    assert!(flush_until_sent(&poster, &["$exception"]));
    stop();
}

#[test]
fn a_mac_crash_names_the_version_that_ran_even_after_an_update_replaced_the_app() {
    use ardia_telemetry::native_crash::{Owner, Ran, note_run, report_new};

    const OLD: &str = "11111111-1111-1111-1111-111111111111";
    const NEW: &str = "22222222-2222-2222-2222-222222222222";
    let _serial = SERIAL.lock();
    let dir = tempfile::tempdir().unwrap();
    let app = "/Applications/Ardia.app";
    let owner = Owner {
        executable: format!("{app}/Contents/MacOS/Ardia"),
        bundle: app.into(),
        bundle_id: "dev.ardia".into(),
        executable_uuid: Some(NEW.into()),
        helpers: vec![("Ardia Helper".into(), Some("dev.ardia.helper".into()))],
    };
    let ran = |version: &str, build: &str| Ran {
        version: Some(version.into()),
        build: Some(build.into()),
    };
    let started = 1_797_900_468_876;
    note_run(dir.path(), 701, started, &ran("0.3.0-nightly.1", "101"));
    note_run(dir.path(), 702, started, &Ran::default());
    note_run(dir.path(), 703, started, &ran("a private note", "/home/me"));
    let crash = |name: &str, pid: u32, parent: u32, uuid: &str, label: &str| {
        let helper = parent != 1;
        let path = if helper {
            format!(
                "{app}/Contents/Frameworks/Helpers/Ardia Helper.app/Contents/MacOS/Ardia Helper"
            )
        } else {
            owner.executable.clone()
        };
        let bundle = if helper {
            "dev.ardia.helper"
        } else {
            "dev.ardia"
        };
        let header = json!({"bundleID": bundle, "slice_uuid": uuid, "app_version": label, "build_version": "999"});
        let body = json!({
            "procPath": path, "pid": pid, "parentPid": parent,
            "procLaunch": "2026-12-22 00:47:48.8769 +0000",
            "exception": {"type": "EXC_CRASH", "signal": "SIGABRT"}
        });
        let prefix = if helper { "Ardia Helper" } else { "Ardia" };
        std::thread::sleep(Duration::from_millis(5));
        std::fs::write(
            dir.path().join(format!("{prefix}-{name}.ips")),
            format!("{header}\n{body}"),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(5));
    };
    let poster = Capture::new(200);
    let report = || {
        let client = ardia_telemetry::client().unwrap();
        let consent = ardia_telemetry::consent_now();
        report_new(&client, &owner, dir.path(), consent.as_ref(), &|_| {
            Map::new()
        })
    };
    sharing_doc(dir.path(), false);
    start(dir.path(), poster.clone());
    crash("off", 701, 1, OLD, "0.3.0-nightly.2");
    assert_eq!(report(), 0);
    ardia_telemetry::set_sharing(true, SharingSource::Settings, None);
    assert_eq!(report(), 0, "the crash happened with sharing off");
    let mut expected = Vec::new();
    for (name, pid, parent, uuid, label, version) in [
        (
            "updated",
            701,
            1,
            OLD,
            "0.3.0-nightly.2",
            json!("0.3.0-nightly.1"),
        ),
        (
            "updated-twice",
            701,
            1,
            OLD,
            "0.3.0-nightly.3",
            json!("0.3.0-nightly.1"),
        ),
        (
            "page",
            5_000,
            701,
            OLD,
            "159.0.8154.112",
            json!("0.3.0-nightly.1"),
        ),
        ("older-note", 702, 1, OLD, "0.3.0-nightly.2", Value::Null),
        ("older-note-other-label", 702, 1, OLD, "0.2.9", Value::Null),
        (
            "older-note-same-build",
            702,
            1,
            NEW,
            "0.3.0-nightly.2",
            json!("0.3.0-nightly.2"),
        ),
        (
            "bad-note",
            703,
            1,
            NEW,
            "0.3.0-nightly.2",
            json!("0.3.0-nightly.2"),
        ),
    ] {
        crash(name, pid, parent, uuid, label);
        assert_eq!(report(), 1, "{name}");
        expected.push(version);
    }
    assert!(wait_for(SETTLE, || {
        ardia_telemetry::flush();
        exceptions(&poster).len() == expected.len()
    }));
    let sent = exceptions(&poster);
    let versions: Vec<Value> = sent
        .iter()
        .map(|props| props.get("crashed_version").cloned().unwrap_or_default())
        .collect();
    assert_eq!(versions, expected);
    assert_eq!(sent[0]["crashed_build"], "101");
    assert!(!json!(sent).to_string().contains("private note"));
    stop();
}
