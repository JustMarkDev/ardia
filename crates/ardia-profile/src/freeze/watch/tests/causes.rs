use std::time::{Duration, Instant};

use serde_json::Value;

use super::*;
use crate::freeze::cause::{Found, WaitKind, classify};
use crate::freeze::load::Machine;
use crate::report::{Telemetry, freeze_event};

fn found(names: &[&'static str]) -> Found {
    let frames: Vec<Frame> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Frame {
            image: match *name {
                "Ardia" => Image::Ardia,
                "Chromium" => Image::Chromium,
                "other" => Image::Other,
                _ => Image::System,
            },
            offset: index as u64,
        })
        .collect();
    classify(&Stack::from_frames(&frames), |offset| {
        names
            .get(offset as usize)
            .copied()
            .filter(|name| !name.is_empty())
    })
}

const RUN_LOOP: [&str; 6] = [
    "mach_msg2_trap",
    "mach_msg2_internal",
    "mach_msg_overwrite",
    "mach_msg",
    "__CFRunLoopServiceMachPort",
    "__CFRunLoopRun",
];

fn under_run_loop(callers: &[&'static str]) -> Vec<&'static str> {
    RUN_LOOP.iter().chain(callers).copied().collect()
}

#[test]
fn the_stacks_behind_most_unattributed_mac_freezes_each_name_their_cause() {
    for (callers, cause) in [
        (
            vec![
                "_CFRunLoopRunSpecificWithOptions",
                "__60-[HIRunLoopSemaphore invokeLoopInModeForDuration:withBlock:]_block_invoke_2",
                "-[HIRunLoopSemaphore mediaTime:]",
                "-[NSSavePanel _initBridgeAndStuff]",
                "+[NSSavePanel(NSSavePanelPrivate) _createPanel:]",
                "Chromium",
            ],
            "file_panel",
        ),
        (
            vec![
                "-[NSMoveHelper _doAnimation]",
                "-[NSSheetMoveHelper openSheet]",
                "-[NSWindow(NSSheets) _orderFrontRelativeToWindow:]",
                "-[NSSavePanel _reallyDoOrderWindow:]",
                "Ardia",
            ],
            "sheet_slide",
        ),
        (
            vec![
                "waitForTransaction",
                "minimizeItems",
                "-[NSWindow(NSWindow_Theme) _regularMinimizeToDock]",
            ],
            "dock_minimize",
        ),
        (
            vec![
                "waitForTransaction",
                "-[NSWindow(NSWindow_Theme) _doRestoreComingFromDock:forceActivation:wantsToBeKey:]",
                "Chromium",
            ],
            "dock_restore",
        ),
    ] {
        assert_eq!(
            found(&under_run_loop(&callers)),
            Found {
                wait: Some(WaitKind::RunLoop),
                cause: Some(cause)
            }
        );
    }
}

#[test]
fn a_leaf_names_its_wait_and_the_frames_above_our_code_name_its_cause() {
    for (names, wait, cause) in [
        (
            &["mach_msg2_trap", "CGSSnarfAndDispatchDatagrams", "Chromium"][..],
            WaitKind::Ipc,
            "window_server",
        ),
        (
            &[
                "mach_msg2_trap",
                "mach_msg",
                "Chromium",
                "_ZN2CA11Transaction6commitEv",
            ],
            WaitKind::Ipc,
            "engine_wait",
        ),
        (
            &[
                "__psynch_mutexwait",
                "_pthread_mutex_firstfit_lock_wait",
                "Ardia",
            ],
            WaitKind::Lock,
            "app_wait",
        ),
        (
            &["__psynch_cvwait", "_pthread_cond_wait", "Chromium"],
            WaitKind::Semaphore,
            "engine_wait",
        ),
        (
            &["__open", "dlopen_from", "Ardia"],
            WaitKind::File,
            "library_load",
        ),
        (&["_platform_memmove", "Ardia"], WaitKind::Cpu, "app_code"),
        (&["CFEqual", "Ardia"], WaitKind::Cpu, "system_other"),
        (&["", "clock_gettime", "Ardia"], WaitKind::Cpu, "app_code"),
        (&["__fcntl", "fcntl", "Ardia"], WaitKind::File, "app_wait"),
        (&["Ardia", "mach_msg2_trap"], WaitKind::Cpu, "app_code"),
        (
            &["Chromium", "SLSGetNextEvent"],
            WaitKind::Cpu,
            "engine_code",
        ),
    ] {
        assert_eq!(
            found(names),
            Found {
                wait: Some(wait),
                cause: Some(cause)
            },
            "{names:?}"
        );
    }
}

#[test]
fn a_stack_nothing_can_name_claims_no_cause() {
    assert_eq!(found(&[]), Found::default());
    assert_eq!(found(&["", "", "Ardia"]), Found::default());
    assert_eq!(found(&["other", "Chromium"]), Found::default());
}

#[test]
fn a_freeze_reports_the_load_from_its_first_sample_to_its_end() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let reading = |cpu, busy, total, page_ins| Reading {
        main_cpu_ns: Some(cpu),
        machine: Some(Machine { busy, total }),
        page_ins: Some(page_ins),
    };
    let mut fake = Fake::with(&[0x1100, 0x1200]);
    fake.reading = reading(0, 0, 0, 1);
    turn(since + 400 * MS, &mut fake);
    fake.reading = reading(90 * MS, 90, 100, 9);
    turn(since + 500 * MS, &mut fake);
    let taken = take_reading(since, since + 600 * MS, &reading(100 * MS, 95, 100, 3));
    assert_eq!(taken.leaf_samples, Some(2));
    assert_eq!(
        taken.load,
        Load {
            main_cpu_pct: Some(50),
            machine_cpu_pct: Some(95),
            page_ins: Some(2),
        }
    );
}

#[test]
fn a_wait_without_a_stack_still_reaches_the_event() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[]);
    fake.wait = Some(WaitKind::Lock);
    turn(since + 400 * MS, &mut fake);
    turn(since + 500 * MS, &mut fake);
    record::main_busy_ended(since + 650 * MS);
    let event = freeze_event(&only_hang(), Duration::from_secs(60));
    assert_eq!(event["wait"], "lock");
    assert_eq!(event["samples"], 2);
    assert_eq!(event["cause"], Value::Null);
    for key in ["leaf_samples", "page_ins", "input_wait_ms"] {
        assert!(event.get(key).is_none(), "{key}");
    }
    assert!(event.get("freeze_frames").is_none());
}

#[test]
fn with_sharing_off_a_sampled_freeze_sends_no_cause_then_or_later() {
    let _guard = setup();
    sampling_for_tests(true);
    let started = Instant::now();
    let mut telemetry = Telemetry::new(started);
    let hour = crate::TELEMETRY_INTERVAL;
    assert!(telemetry.tick(None, started, hour).is_empty());
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    fake.wait = Some(WaitKind::Lock);
    turn(since + 400 * MS, &mut fake);
    record::main_busy_ended(since + 650 * MS);
    assert_eq!(only_hang().samples, Some(1));
    assert!(telemetry.tick(None, started, hour).is_empty());
    assert!(telemetry.tick(Some("on"), started, hour).is_empty());
    assert!(telemetry.tick(Some("on"), started, hour).is_empty());
}

#[test]
fn a_freeze_row_costs_a_fraction_of_the_frame_objects_it_replaces() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let deep: Vec<u64> = (0..MAX_FRAMES as u64)
        .map(|n| 0x100_0000 + n * 0x111)
        .collect();
    let mut fake = Fake::with(&deep);
    turn(since + 400 * MS, &mut fake);
    record::main_busy_ended(since + 650 * MS);
    let event = freeze_event(&only_hang(), Duration::from_secs(60));
    let bytes = Value::Object(event).to_string().len();
    assert!(bytes < 1_100, "{bytes}");
}

#[test]
fn a_freeze_just_over_the_floor_is_sampled_even_when_the_timer_fires_late() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    assert_eq!(turn(since, &mut fake), super::Wait::Until(since + MARK_NS));
    turn(since + 395 * MS, &mut fake);
    record::main_busy_ended(since + 400 * MS);
    let hang = only_hang();
    assert_eq!(hang.us, crate::record::HANG_EVENT_FLOOR_US);
    assert_eq!(hang.samples, Some(1));
}

#[test]
fn a_live_report_counts_every_late_sample_at_its_place() {
    let _guard = setup();
    sampling_for_tests(true);
    let since = began();
    let mut fake = Fake::with(&[0x1100]);
    for at in [300, 400, 500] {
        turn(since + at * MS, &mut fake);
    }
    fake.addresses = vec![0x1300];
    for at in [1_000, 2_000, 4_000, 8_000, 10_000] {
        turn(since + at * MS, &mut fake);
    }
    let hangs = record::take_queued_hangs();
    let live = hangs
        .iter()
        .find(|hang| hang.ongoing)
        .expect("a live report");
    assert_eq!(live.samples, Some(8));
    assert_eq!(live.leaf_samples, Some(5));
}
