use super::engine::close_hang;
use super::memory::{memory_event_props, take_hangs};
use super::*;
use ardia_telemetry::{ClientSession, PreviousSession};

#[test]
fn launch_waits_only_for_marks_or_one_deadline_and_hidden_settles_immediately() {
    let wait = launch_step(false, false, LAUNCH_SETTLE, |force| force);
    assert_eq!(wait, Some(Duration::from_secs(27)));
    assert_eq!(launch_step(false, false, LAUNCH_SETTLE, |_| true), None);
    for (hidden, last) in [(true, false), (false, true)] {
        assert_eq!(
            launch_step(hidden, last, LAUNCH_SETTLE, |force| {
                assert!(force);
                false
            }),
            None
        );
    }
}

#[test]
fn a_page_that_crashed_while_sharing_was_off_stays_uncounted_when_sharing_turns_on_before_it_is_handled()
 {
    let started = crate::telemetry::test_client::start_isolated(false);
    {
        let mut gone = PAGE_GONE.lock();
        gone.shared = 0;
        gone.gone_this_session = 0;
    }
    let world = crate::tab_lifecycle::tests::World::new(1);
    let engine_tab = world.engine_tab(&world.hidden[0]);
    world
        .engine
        .simulate_renderer_crash(engine_tab)
        .expect("crash");
    started
        .client
        .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
    assert!(ardia_telemetry::consent_now().is_some());
    world.pump();
    {
        let gone = PAGE_GONE.lock();
        assert_eq!(
            (gone.shared, gone.gone_this_session),
            (0, 0),
            "the crash happened while sharing was off, so it stays local even though sharing was on by the time it was handled"
        );
    }
    world
        .engine
        .simulate_renderer_crash(engine_tab)
        .expect("crash");
    world.pump();
    let gone = PAGE_GONE.lock();
    assert_eq!(
        (gone.shared, gone.gone_this_session),
        (1, 1),
        "a crash while sharing is on is counted"
    );
}

#[test]
fn renderer_hangs_counted_before_a_period_change_never_go_out_under_the_next_one() {
    let started = crate::telemetry::test_client::start(true);
    let client = &started.client;
    let first = ardia_telemetry::consent_now();
    let epoch = first
        .as_ref()
        .map(|c| c.epoch().to_owned())
        .unwrap_or_default();
    HANGS
        .lock()
        .open
        .get_or_insert_with(HashMap::new)
        .insert("hang-test-tab".into(), (now_ms(), epoch));
    close_hang("hang-test-tab", false, first.as_ref());
    client.replace_install_id();
    let next = ardia_telemetry::consent_now();
    assert_ne!(next, first);
    assert!(take_hangs(next.as_ref()).is_empty());
}

fn session() -> ClientSession {
    ClientSession {
        previous: PreviousSession::Clean,
        updated_from: None,
        last_launch_at: Some(1_000),
        last_quit_at: Some(2_000),
        first_of_version: true,
        cold_nth: Some(4),
        version_since: Some(0),
    }
}

#[test]
fn launch_properties_bucket_and_bound_every_mark() {
    let t0 = 100 * DAY_MS;
    let props = launch_properties(&LaunchInput {
        t0,
        premain: Some(Premain {
            wall_ms: 1_900,
            cpu_ms: Some(120),
        }),
        main: Some((
            t0 + 40,
            Some(Usage {
                page_ins: Some(3),
                block_reads: Some(4),
                cpu_ms: 50,
            }),
        )),
        engine: Some((t0 + 400, None)),
        first_window: Some(t0 + 20 * MINUTE_MS),
        tabs: 12,
        windows: 14,
        history: 1_500,
        oldest_visit: Some(t0 - 40 * DAY_MS),
        boot_time: Some(t0 - 5 * MINUTE_MS),
        session: session(),
        load_1m: Some(1.25),
        launched_hidden: true,
        update_prewarm: None,
    });
    assert_eq!(props["main_ms"], 40);
    assert_eq!(props["premain_ms"], 1_900);
    assert_eq!(props["premain_offcpu_ms"], 1_780);
    assert_eq!(props["engine_ms"], 400);
    assert_eq!(props["launch_ms"], Value::Null);
    assert_eq!(props["windows"], 10);
    assert_eq!(props["history"], "<5k");
    assert_eq!(props["history_oldest"], "<91d");
    assert_eq!(props["cold"], true);
    assert_eq!(props["cold_nth"], "3+");
    assert_eq!(props["version_age"], "7d+");
    assert_eq!(props["update_prewarm"], "none");
    assert_eq!(props["since_quit"], "7d+");
    assert_eq!(props["since_boot"], "<10m");
    assert_eq!(props["main_cpu_ms"], 50);
    assert_eq!(props["engine_cpu_ms"], Value::Null);
    assert_eq!(props["launched_hidden"], true);
}

#[test]
fn a_full_launch_event_carries_every_old_field_gpui_measures() {
    let t0 = 100 * DAY_MS;
    let mut props = launch_properties(&LaunchInput {
        t0,
        premain: None,
        main: Some((t0 + 40, None)),
        engine: Some((t0 + 400, None)),
        first_window: Some(t0 + 900),
        tabs: 1,
        windows: 1,
        history: 0,
        oldest_visit: None,
        boot_time: None,
        session: session(),
        load_1m: None,
        launched_hidden: false,
        update_prewarm: Some(PrewarmRecord {
            status: 0,
            at_ms: t0 - 30_000,
            ms: 1_200,
        }),
    });
    assert_eq!(props["update_prewarm"], "done");
    assert_eq!(props["update_prewarm_ago"], "<1m");
    assert_eq!(props["premain_ms"], Value::Null);
    assert_eq!(props["premain_offcpu_ms"], Value::Null);
    let future = launch_properties(&LaunchInput {
        t0,
        premain: None,
        main: None,
        engine: Some((t0 + 700, None)),
        first_window: None,
        tabs: 1,
        windows: 1,
        history: 0,
        oldest_visit: None,
        boot_time: None,
        session: session(),
        load_1m: None,
        launched_hidden: false,
        update_prewarm: Some(PrewarmRecord {
            status: 0,
            at_ms: t0 + 1_000,
            ms: 1_200,
        }),
    });
    assert_eq!(future["update_prewarm_ago"], Value::Null);
    assert_eq!(future["main_ms"], Value::Null);
    assert_eq!(future["engine_ms"], 700);
    let repeat = launch_properties(&LaunchInput {
        t0,
        premain: None,
        main: None,
        engine: None,
        first_window: None,
        tabs: 1,
        windows: 1,
        history: 0,
        oldest_visit: None,
        boot_time: None,
        session: ClientSession {
            first_of_version: false,
            ..session()
        },
        load_1m: None,
        launched_hidden: false,
        update_prewarm: Some(PrewarmRecord {
            status: 0,
            at_ms: t0 - 30_000,
            ms: 1_200,
        }),
    });
    assert_eq!(repeat["update_prewarm"], Value::Null);
    assert_eq!(repeat["update_prewarm_ago"], Value::Null);
    let journey = crate::launch_journey::LaunchJourney::default();
    props.extend(crate::launch_journey::launch_mark_properties(
        &journey,
        t0,
        Some(t0 + 950),
        Some(t0 + 990),
        |at| launch_mark_ms(t0, at),
    ));
    assert_eq!(props["content_ms"], 950);
    assert_eq!(props["usable_ms"], 990);
    let sent: std::collections::BTreeSet<&str> = props.keys().map(String::as_str).collect();
    let wanted: std::collections::BTreeSet<&str> =
        ardia_telemetry::schema::sent_fields("perf_launch")
            .iter()
            .copied()
            .collect();
    let missing: Vec<&&str> = wanted.difference(&sent).collect();
    assert!(missing.is_empty(), "perf_launch lacks {missing:?}");
    assert_eq!(launch_mark_ms(t0, Some(t0 - 5)), None);
    assert_eq!(launch_mark_ms(t0, Some(t0 + 11 * MINUTE_MS)), None);
}

#[test]
fn cpu_sampling_distinguishes_task_ids_from_pids_and_keeps_the_first_kind() {
    let tasks = tasks_of(&json!({"tasks": [
        {"id": 1, "pid": 7, "cpu": 2, "type": "renderer"},
        {"id": 2, "pid": 7, "cpu": 5, "type": "utility"},
        {"id": 7, "pid": 0, "cpu": 8, "type": "utility"},
        {"id": 7, "cpu": 12, "type": "utility"}
    ]}));
    let fields = process_cpu_fields(&tasks);
    assert_eq!(fields["renderer_cpu_now_pct"], 5.0);
    assert_eq!(fields["helper_cpu_now_pct"], 12.0);
    assert!(tasks_of(&Value::Null).is_empty());
}

#[test]
fn memory_and_cpu_count_a_shared_renderer_process_once() {
    let tasks = tasks_of(&json!([
        {"type": "browser", "memory": 200.0 * 1_048_576.0, "cpu": 12.34, "pid": 1, "id": 1},
        {"type": "gpu", "memory": 100.0 * 1_048_576.0, "cpu": 3.0, "pid": 2, "id": 2},
        {"type": "renderer", "memory": 50.0 * 1_048_576.0, "cpu": 40.0, "pid": 3, "id": 3},
        {"type": "renderer", "memory": 50.0 * 1_048_576.0, "cpu": 45.0, "pid": 3, "id": 4},
        {"type": "utility", "memory": 10.0 * 1_048_576.0, "cpu": 1.0, "pid": 5, "id": 5}
    ]));
    let props = memory_fields(&tasks).expect("memory");
    assert_eq!(props["total_mb"], 360);
    assert_eq!(props["browser_mb"], 200);
    assert_eq!(props["gpu_mb"], 100);
    assert_eq!(props["renderer_processes"], 1);
    assert_eq!(props["browser_cpu_now_pct"], 12.3);
    assert_eq!(props["renderer_cpu_now_pct"], 45.0);
    assert_eq!(props["renderer_cpu_now_max_pct"], 45.0);
    assert_eq!(props["helper_cpu_now_pct"], 1.0);
    assert!(memory_fields(&[]).is_none());
}

#[test]
fn memory_uses_the_largest_footprint_per_pid_and_keeps_unidentified_tasks_separate() {
    let mib = 1_048_576.0;
    let mut tasks = tasks_of(&json!({"tasks": [
        {"type": "renderer", "pid": 7, "id": 1, "memory": 3.0 * mib},
        {"type": "renderer", "pid": 7, "id": 2, "memory": 8.0 * mib},
        {"type": "renderer", "pid": 8, "id": 3, "memory": 2.0 * mib},
        {"type": "utility", "pid": 0, "id": 7, "memory": 4.0 * mib},
        {"type": "gpu", "memory": 5.0 * mib},
        {"type": "browser", "memory": 6.0 * mib}
    ]}));
    let props = memory_fields(&tasks).expect("memory");
    assert_eq!(props["total_mb"], 25);
    assert_eq!(props["renderer_processes"], 2);
    assert_eq!(props["gpu_mb"], 5);
    assert_eq!(props["browser_mb"], 6);
    assert_eq!(tasks.len(), 6);
    assert_eq!(tasks[0].memory, 3.0 * mib);
    tasks.reverse();
    assert_eq!(memory_fields(&tasks).unwrap(), props);
}

#[test]
fn perf_memory_carries_the_seconds_the_stop_button_breathed_since_the_last_one() {
    let _client = crate::telemetry::test_client::start(true);
    let on = ardia_telemetry::consent_now();
    let tasks = tasks_of(&json!([
        {"type": "browser", "memory": 200.0 * 1_048_576.0, "cpu": 1.0, "pid": 1, "id": 1}
    ]));
    ardia_ui::content::stop_breathing::drop_stop_breathing();
    let breathing = ardia_ui::content::stop_breathing::Breathing::began();
    std::thread::sleep(Duration::from_millis(1_600));
    drop(breathing);
    let props = memory_event_props(&tasks, 1, on.as_ref()).expect("memory");
    assert_eq!(props["stop_breathing_s"], 2);
    let props = memory_event_props(&tasks, 1, on.as_ref()).expect("memory");
    assert_eq!(props["stop_breathing_s"], 0);
}

#[test]
fn a_hide_within_a_second_of_showing_is_a_bounce() {
    let start = std::time::Instant::now();
    let mut shown = HashMap::from([("t1".to_owned(), start)]);
    assert!(toolbar_hide_bounced(
        &mut shown,
        "t1",
        start + Duration::from_millis(400)
    ));
    assert!(!toolbar_hide_bounced(
        &mut shown,
        "t1",
        start + Duration::from_millis(500)
    ));
    shown.insert("t2".to_owned(), start);
    assert!(!toolbar_hide_bounced(
        &mut shown,
        "t2",
        start + Duration::from_millis(1_200)
    ));
}

#[test]
fn top_apps_at_launch_reports_counts_and_the_merge_marker() {
    let state = BrowserState::default();
    let props = top_apps_at_launch(&state, "", Some("0.2.48"));
    assert_eq!(props["profile_count"], json!(state.profiles.len()));
    assert_eq!(props["sharing_profiles"], 0);
    assert_eq!(props["merge_recorded"], false);
    assert_eq!(props["merge_recorded_this_launch"], false);
    assert_eq!(props["merge_marker_cleared"], false);
    assert_eq!(props["from_version"], "0.2.48");
    let cleared = top_apps_at_launch(&state, "m1", None);
    assert_eq!(cleared["merge_recorded"], true);
    assert_eq!(cleared["merge_marker_cleared"], true);
}

#[test]
fn a_freeze_keeps_the_signature_its_stack_gave_and_names_none_without_one() {
    let mut sampled = Map::from_iter([("signature".to_owned(), json!("sig_0123abcd"))]);
    freeze_context(&mut sampled);
    assert_eq!(sampled["signature"], "sig_0123abcd");
    let mut unsampled = Map::new();
    freeze_context(&mut unsampled);
    assert_eq!(unsampled["signature"], "none_main");
    let from_an_earlier_run = Map::from_iter([("$app_version".to_owned(), json!("0.0.1"))]);
    let mut fields = from_an_earlier_run.clone();
    freeze_context(&mut fields);
    assert_eq!(
        fields, from_an_earlier_run,
        "this run's state isn't that run's"
    );
}

#[test]
fn crashes_are_read_from_this_profile_alone_on_every_desktop_os() {
    use ardia_platform::OsKind;
    let dir = tempfile::tempdir().expect("dir");
    let everyday = dir.path().join("everyday");
    let scratch = dir.path().join("scratch");
    let linux = scratch.join("Ardia Crash Reports");
    let inherited = everyday.join("Ardia Crash Reports");
    for (os, dump_location, folder) in [
        (OsKind::Mac, None, None),
        (OsKind::Linux, None, None),
        (OsKind::Linux, Some(&inherited), None),
        (OsKind::Linux, Some(&linux), Some(linux.clone())),
        (OsKind::Windows, None, Some(scratch.join("Crashpad"))),
        (OsKind::Windows, Some(&inherited), None),
    ] {
        assert_eq!(
            crash_database(os, &scratch, dump_location.map(std::path::PathBuf::as_path)),
            folder,
            "{os:?} {dump_location:?}"
        );
    }
}

#[test]
fn every_wait_and_cause_a_freeze_can_send_is_a_plain_word_the_field_notes_list() {
    let notes = &ardia_telemetry::schema::port_fields().port_only;
    let listed = |field: &str, value: &str| {
        value.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
            && notes[field]
                .split([' ', ',', ';', ':'])
                .any(|word| word == value)
    };
    for wait in ardia_profile::WaitKind::ALL {
        assert!(listed("app_freeze.wait", wait.name()), "{}", wait.name());
    }
    for cause in ardia_profile::cause_names() {
        assert!(listed("app_freeze.cause", cause), "{cause}");
    }
}

#[test]
fn an_ended_freeze_ahead_of_a_live_one_never_holds_it_behind_the_main_threads_lock() {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("live-freeze-context"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    let coordinator = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let held = coordinator.bridge.lock();
    let (done, gathered) = std::sync::mpsc::channel();
    let reporter = Arc::clone(&coordinator);
    std::thread::spawn(move || {
        for _ended_then_live in 0..2 {
            let mut fields = Map::new();
            coordinator_context(&reporter, &mut fields);
            let _ = done.send(fields);
        }
    });
    for report in ["the ended report", "the live report behind it"] {
        let fields = gathered
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_else(|_| panic!("{report} waited on the stuck main thread's lock"));
        assert!(fields.contains_key("tabs_floor"));
        assert!(!fields.contains_key("sync_on"));
    }
    drop(held);
    let mut free = Map::new();
    coordinator_context(&coordinator, &mut free);
    assert_eq!(free["sync_on"], json!(false));
}

#[test]
fn a_failed_suggestion_says_why_from_a_fixed_list() {
    use super::SuggestFailure as Why;
    assert_eq!(suggest_outcome(200, 0, false), SuggestOutcome::Answered);
    assert_eq!(suggest_outcome(429, 0, true), SuggestOutcome::Blocked);
    for (status, net_error, why) in [
        (0, -106, Why::Offline),
        (0, -21, Why::Offline),
        (0, -105, Why::Dns),
        (0, -7, Why::Timeout),
        (0, -118, Why::Timeout),
        (0, -101, Why::Connection),
        (0, -201, Why::Tls),
        (0, -20, Why::Blocked),
        (302, 0, Why::Redirect),
        (0, -303, Why::Redirect),
        (0, -310, Why::Redirect),
        (0, -311, Why::Redirect),
        (200, -101, Why::Connection),
        (200, -7, Why::Timeout),
        (404, 0, Why::Refused),
        (503, -100, Why::Server),
        (0, 0, Why::Other),
        (0, i64::MIN, Why::Other),
    ] {
        assert_eq!(
            suggest_outcome(status, net_error, false),
            SuggestOutcome::Failed(why),
            "{status} {net_error}"
        );
    }
    let notes = &ardia_telemetry::schema::port_fields().port_only;
    let note = &notes["perf_omnibox.search_suggest_failure"];
    for (index, why) in Why::ALL.into_iter().enumerate() {
        assert_eq!(why as usize, index);
        assert!(
            note.split([' ', ',', ';', ':'])
                .any(|word| word == why.name()),
            "{}",
            why.name()
        );
    }
}

#[test]
fn the_commonest_suggestion_failure_is_sent_only_with_sharing_on_and_only_after_one() {
    let started = crate::telemetry::test_client::start(true);
    let consent = crate::counted::token();
    let failed = |status, net_error| suggest_outcome(status, net_error, false);
    note_search_suggest(SuggestOutcome::Answered, consent.as_ref());
    let quiet = take_search_suggests(consent.as_ref());
    assert_eq!(quiet["search_suggest_ok"], 1);
    assert!(!quiet.contains_key("search_suggest_failure"));
    assert!(!quiet.contains_key("search_suggest_throttled"));
    for _ in 0..2 {
        note_search_suggest(SuggestOutcome::Throttled, consent.as_ref());
    }
    let held_back = take_search_suggests(consent.as_ref());
    assert_eq!(held_back["search_suggest_throttled"], 2);
    assert_eq!(held_back["search_suggest_failed"], 0);
    assert!(!held_back.contains_key("search_suggest_failure"));
    for (status, net_error) in [(0, -106), (503, 0), (503, 0)] {
        note_search_suggest(failed(status, net_error), consent.as_ref());
    }
    let sent = take_search_suggests(consent.as_ref());
    assert_eq!(sent["search_suggest_failed"], 3);
    assert_eq!(sent["search_suggest_failure"], "server");
    drop(started);

    let _off = crate::telemetry::test_client::start(false);
    let none = crate::counted::token();
    note_search_suggest(failed(0, -106), none.as_ref());
    let kept = take_search_suggests(none.as_ref());
    assert_eq!(kept["search_suggest_failed"], 0);
    assert!(!kept.contains_key("search_suggest_failure"));
}

#[test]
fn small_mappings_match_the_old_tables() {
    assert_eq!(
        chip_name("Intel(R) Core(TM) i9-13900H @ 2.60GHz"),
        "Intel Core i9-13900H"
    );
    assert_eq!(gone_reason("oom"), "oom");
    assert_eq!(gone_reason("weird"), "unknown");
    assert_eq!(hang_bucket(4_999), "renderer_unresponsive_under_5s");
    assert_eq!(hang_bucket(200_000), "renderer_unresponsive_over_2m");
    assert_eq!(pressure_label(2), Some("warning"));
    assert_eq!(
        plist_string(
            "<key>CFBundleIdentifier</key>\n<string>dev.ardia</string>",
            "CFBundleIdentifier"
        )
        .as_deref(),
        Some("dev.ardia")
    );
}

#[test]
fn hardware_props_omits_videotoolbox_decode_probes() {
    let props = hardware_props();
    assert!(props.contains_key("chip"));
    for removed in [
        "hw_decode_av1",
        "hw_decode_vp9",
        "hw_decode_hevc",
        "hw_decode_h264",
    ] {
        assert!(!props.contains_key(removed), "unexpected {removed}");
    }
}

const ADAPTER_FED_FIELDS: [(&str, &[&str]); 4] = [
    ("perf_memory", &["browser_cpu_pct", "browser_wakeups_per_s"]),
    (
        "perf_launch",
        &[
            "main_ms",
            "premain_ms",
            "premain_offcpu_ms",
            "main_page_ins",
            "main_block_reads",
            "main_cpu_ms",
            "engine_page_ins",
            "engine_block_reads",
            "engine_cpu_ms",
            "load_1m",
        ],
    ),
    ("app_launched", &["chip", "displays"]),
    ("perf_freeze", &["thermal", "memory_pressure"]),
];

fn burn_cpu_for(at_least: Duration) {
    let started = std::time::Instant::now();
    let mut spin = 0u64;
    while started.elapsed() < at_least {
        spin = std::hint::black_box(spin.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1));
    }
}

fn adapter_fed_props() -> BTreeMap<&'static str, Map<String, Value>> {
    let first = WorkSample {
        at: 0,
        work: platform::process_work().expect("this process's CPU time"),
    };
    burn_cpu_for(Duration::from_millis(30));
    let second = WorkSample {
        at: MIN_WORK_WINDOW_MS,
        work: platform::process_work().expect("this process's CPU time"),
    };
    let now = now_ms();
    let t0 = now - 1_000;
    let main_at = crate::premain::process_start_ms().map_or(t0 - 1, |_| now);
    let usage = resource_usage();
    let premain = crate::premain::sample(usage.map(|u| u.cpu_ms)).map(|sample| Premain {
        wall_ms: 1_000,
        cpu_ms: sample.cpu_ms.map(|cpu| cpu.min(999)),
    });
    let launch = launch_properties(&LaunchInput {
        t0,
        premain,
        main: Some((main_at, usage)),
        engine: Some((now, resource_usage())),
        first_window: None,
        tabs: 0,
        windows: 0,
        history: 0,
        oldest_visit: None,
        boot_time: None,
        session: session(),
        load_1m: load_average(),
        launched_hidden: true,
        update_prewarm: None,
    });
    let freeze = Map::from_iter([
        ("thermal".to_owned(), json!(platform::thermal_state())),
        ("memory_pressure".to_owned(), json!(memory_pressure())),
    ]);
    BTreeMap::from([
        ("perf_memory", work_fields(work_share(first, second))),
        ("perf_launch", launch),
        ("app_launched", hardware_props()),
        ("perf_freeze", freeze),
    ])
}

#[test]
fn every_desktop_os_fills_each_adapter_fed_field_or_names_why_it_cannot() {
    let os = ardia_telemetry::context::platform_os_type();
    if !ardia_telemetry::schema::DESKTOP_OS_TYPES.contains(&os) {
        return;
    }
    let props = adapter_fed_props();
    let mut wrong = Vec::new();
    for (event, fields) in ADAPTER_FED_FIELDS {
        for field in fields {
            let empty = props[event].get(*field).is_none_or(Value::is_null);
            let gap = ardia_telemetry::schema::os_gap(event, field, os);
            match (empty, gap) {
                (true, None) => wrong.push(format!(
                    "{event}.{field} is empty on {os}: fill it through a platform adapter or list it in crates/ardia-telemetry/os-gaps.json"
                )),
                (false, Some(_)) => wrong.push(format!(
                    "{event}.{field} is sent on {os} now: drop its {os} entry from crates/ardia-telemetry/os-gaps.json"
                )),
                _ => {}
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(
        props["perf_memory"]["browser_cpu_pct"]
            .as_f64()
            .is_some_and(|pct| pct >= 0.0)
    );
}

#[test]
fn the_cross_os_gap_list_names_only_fields_the_shared_builders_send() {
    let gaps = ardia_telemetry::schema::os_gaps();
    let checked: std::collections::BTreeSet<String> = ADAPTER_FED_FIELDS
        .iter()
        .flat_map(|(event, fields)| fields.iter().map(move |f| format!("{event}.{f}")))
        .collect();
    let launch_marks = crate::launch_journey::launch_mark_properties(
        &crate::launch_journey::LaunchJourney::default(),
        0,
        None,
        None,
        |at| at,
    );
    let freeze = ardia_profile::report::freeze_event(
        &ardia_profile::Hang {
            samples: Some(1),
            leaf_samples: Some(1),
            stack: ardia_profile::Stack::from_frames(&[ardia_profile::Frame {
                image: ardia_profile::Image::Ardia,
                offset: 1,
            }]),
            load: ardia_profile::Load {
                page_ins: Some(1),
                ..ardia_profile::Load::default()
            },
            ..ardia_profile::Hang::default()
        },
        Duration::from_secs(60),
    );
    for key in gaps.fields.keys() {
        let (event, field) = key.split_once('.').expect("event.field");
        let built = checked.contains(key)
            || (event == "app_freeze" && freeze.contains_key(field))
            || (event == "perf_launch"
                && (launch_properties(&LaunchInput {
                    t0: 0,
                    premain: None,
                    main: None,
                    engine: None,
                    first_window: None,
                    tabs: 0,
                    windows: 0,
                    history: 0,
                    oldest_visit: None,
                    boot_time: None,
                    session: session(),
                    load_1m: None,
                    launched_hidden: false,
                    update_prewarm: None,
                })
                .contains_key(field)
                    || launch_marks.contains_key(field)))
            || gaps.adapters.values().flatten().any(|k| k == key);
        assert!(
            built,
            "{key} is in os-gaps.json but no shared builder sends it"
        );
    }
}
