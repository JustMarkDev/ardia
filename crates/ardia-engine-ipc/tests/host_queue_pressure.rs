#![cfg(unix)]

mod common;

use std::time::{Duration, Instant};

use ardia_engine_ipc::{
    Command, EngineClient, EngineEpoch, EngineEvent, EngineHost, HostConfig, LossReason, Stamped,
    SupervisorConfig,
};

const HANG_TIMEOUT_MS: u64 = 150;
const SETTLE: Duration = Duration::from_millis(5);
const DEADLINE: Duration = Duration::from_secs(10);
const ROOMY_BACKLOG: usize = 64;
const TIGHT_BACKLOG: usize = 2;

#[test]
fn reference_engine_child() {
    common::serve_when_launched_as_the_engine();
}

fn config(backlog_capacity: usize) -> HostConfig {
    HostConfig {
        supervisor: SupervisorConfig {
            heartbeat_interval_ms: 20,
            hang_timeout_ms: HANG_TIMEOUT_MS,
            startup_timeout_ms: 5_000,
            shutdown_grace_ms: 500,
            backoff_base_ms: 10,
            backoff_max_ms: 50,
            stable_after_ms: 60_000,
            max_consecutive_restarts: 4,
        },
        command_capacity: 16,
        event_capacity: 1,
        backlog_capacity,
        writer_capacity: 4,
        poll_interval: Duration::from_millis(1),
    }
}

fn start(backlog_capacity: usize) -> (EngineHost, EngineClient) {
    start_with(config(backlog_capacity))
}

fn start_with(config: HostConfig) -> (EngineHost, EngineClient) {
    let started = EngineHost::start(common::engine_launch(), config);
    assert!(
        started.is_ok(),
        "the engine host did not start: {:?}",
        started.as_ref().err()
    );
    let Ok((host, client)) = started else {
        unreachable!("checked above")
    };
    assert!(
        wait_until(|| host.engine_pid().is_some()),
        "the engine child never started"
    );
    (host, client)
}

fn wait_until(mut done: impl FnMut() -> bool) -> bool {
    let begin = Instant::now();
    while begin.elapsed() < DEADLINE {
        if done() {
            return true;
        }
        std::thread::sleep(SETTLE);
    }
    false
}

fn navigate(tab: u64) -> Command {
    Command::Navigate {
        tab,
        url: format!("https://ardia.dev/{tab}"),
    }
}

fn signal(pid: Option<u32>, signal: libc::c_int) -> bool {
    pid.and_then(|pid| libc::pid_t::try_from(pid).ok())
        .is_some_and(|pid| unsafe { libc::kill(pid, signal) } == 0)
}

#[test]
fn a_ui_that_stops_polling_is_not_mistaken_for_a_hung_engine() {
    let (host, mut client) = start(ROOMY_BACKLOG);
    let pid = host.engine_pid();
    for tab in 1..=5 {
        assert!(client.submit_command(navigate(tab)).is_ok());
    }
    std::thread::sleep(Duration::from_millis(HANG_TIMEOUT_MS * 4));
    assert_eq!(
        host.total_restarts(),
        0,
        "the engine was restarted while only the UI had stopped polling"
    );
    assert_eq!(host.engine_pid(), pid);

    let mut events: Vec<Stamped<EngineEvent>> = Vec::new();
    let committed = |events: &[Stamped<EngineEvent>]| {
        events
            .iter()
            .filter(|event| matches!(event.value, EngineEvent::NavigationCommitted { .. }))
            .count()
    };
    assert!(wait_until(|| {
        client.poll_events(&mut events, 64);
        committed(&events) == 5
    }));
    assert!(events.iter().all(|event| event.epoch == EngineEpoch(1)));
}

#[test]
fn a_frozen_engine_is_caught_even_while_the_ui_has_stopped_polling() {
    let (host, mut client) = start(TIGHT_BACKLOG);
    for tab in 1..=5 {
        assert!(client.submit_command(navigate(tab)).is_ok());
    }
    std::thread::sleep(Duration::from_millis(50));
    let frozen = host.engine_pid();
    assert!(signal(frozen, libc::SIGSTOP), "could not freeze the engine");
    assert!(
        wait_until(|| host.total_restarts() == 1),
        "a frozen engine went unnoticed because the UI was not polling"
    );
    assert!(wait_until(|| host
        .engine_pid()
        .is_some_and(|pid| Some(pid) != frozen)));
}

#[test]
fn a_ui_that_falls_too_far_behind_is_told_how_much_it_missed() {
    let (host, mut client) = start(TIGHT_BACKLOG);
    for tab in 1..=6 {
        assert!(client.submit_command(navigate(tab)).is_ok());
    }
    std::thread::sleep(Duration::from_millis(HANG_TIMEOUT_MS * 3));
    assert_eq!(host.total_restarts(), 0);

    let mut events: Vec<Stamped<EngineEvent>> = Vec::new();
    let missed = |events: &[Stamped<EngineEvent>]| {
        events
            .iter()
            .filter_map(|event| match event.value {
                EngineEvent::Overflowed { dropped } if event.epoch == EngineEpoch(1) => {
                    Some(dropped)
                }
                _ => None,
            })
            .sum::<u64>()
    };
    assert!(
        wait_until(|| {
            client.poll_events(&mut events, 64);
            missed(&events) > 0
        }),
        "events were dropped without telling the UI: {events:?}"
    );
}

#[test]
fn shutdown_frees_every_engine_thread_while_the_ui_never_polls() {
    let (host, mut client) = start(ROOMY_BACKLOG);
    for tab in 1..=5 {
        assert!(client.submit_command(navigate(tab)).is_ok());
    }
    std::thread::sleep(Duration::from_millis(100));
    let io_threads = host.io_threads();
    assert!(io_threads.live() > 0);
    host.shutdown();
    assert!(
        wait_until(|| io_threads.live() == 0),
        "{} engine I/O threads outlived the host they belonged to",
        io_threads.live()
    );
    let mut events = Vec::new();
    assert!(wait_until(|| client.poll_events(&mut events, 64).host_gone));
}

#[test]
fn each_tab_keeps_its_own_surface_when_several_arrive_before_a_poll() {
    let (host, mut client) = start(ROOMY_BACKLOG);
    for tab in [1, 2] {
        assert!(
            client
                .submit_command(Command::Resize {
                    tab,
                    width: 640 * tab as u32,
                    height: 480,
                    scale_bits: 2.0f32.to_bits(),
                })
                .is_ok()
        );
    }
    let mut events = Vec::new();
    assert!(wait_until(|| {
        client.poll_events(&mut events, 64);
        client.latest_surface_frame(1).is_some() && client.latest_surface_frame(2).is_some()
    }));
    assert_eq!(
        client
            .latest_surface_frame(1)
            .map(|frame| frame.handle.size()),
        Some((640, 480))
    );
    assert_eq!(
        client
            .latest_surface_frame(2)
            .map(|frame| frame.handle.size()),
        Some((1280, 480))
    );
    assert!(client.submit_command(Command::Close { tab: 1 }).is_ok());
    assert_eq!(client.latest_surface_frame(1), None);
    drop(host);
}

#[test]
fn a_restart_notice_survives_a_full_event_queue() {
    let (host, mut client) = start(ROOMY_BACKLOG);
    for tab in 1..=3 {
        assert!(client.submit_command(navigate(tab)).is_ok());
    }
    std::thread::sleep(Duration::from_millis(50));
    let first = host.engine_pid();
    assert!(
        signal(first, libc::SIGKILL),
        "could not kill the first engine"
    );
    assert!(wait_until(
        || host.total_restarts() == 1 && host.engine_pid().is_some_and(|pid| Some(pid) != first)
    ));
    std::thread::sleep(Duration::from_millis(50));

    let mut events: Vec<Stamped<EngineEvent>> = Vec::new();
    assert!(wait_until(|| {
        client.poll_events(&mut events, 64);
        events
            .iter()
            .any(|event| event.epoch == EngineEpoch(2) && event.value == EngineEvent::Ready)
    }));
    let started = events.iter().position(|event| {
        event.epoch == EngineEpoch(2)
            && event.value
                == EngineEvent::Started {
                    replacing: Some(LossReason::Crashed),
                }
    });
    let ready = events
        .iter()
        .position(|event| event.epoch == EngineEpoch(2) && event.value == EngineEvent::Ready);
    assert!(
        started.is_some(),
        "the restart notice was lost; the UI saw {events:?}"
    );
    assert!(
        started < ready,
        "the restart notice arrived after the new engine's Ready: {events:?}"
    );
}

#[test]
fn a_command_submitted_during_restart_backoff_reaches_the_replacement_engine() {
    const BACKOFF_MS: u64 = 1_000;
    let mut slow_restart = config(ROOMY_BACKLOG);
    slow_restart.supervisor.backoff_base_ms = BACKOFF_MS;
    slow_restart.supervisor.backoff_max_ms = BACKOFF_MS;
    let (host, mut client) = start_with(slow_restart);
    let first = host.engine_pid();
    assert!(
        signal(first, libc::SIGKILL),
        "could not kill the first engine"
    );
    assert!(wait_until(
        || host.total_restarts() == 1 && host.engine_pid().is_none()
    ));
    let submitted_at = Instant::now();
    let submitted = client.submit_command(navigate(42));
    assert!(submitted.is_ok(), "{submitted:?}");
    assert!(
        host.engine_pid().is_none()
            && submitted_at.elapsed() < Duration::from_millis(BACKOFF_MS / 2),
        "the command was not submitted inside the restart backoff"
    );
    let Ok(seq) = submitted else {
        unreachable!("checked above")
    };

    let mut events: Vec<Stamped<EngineEvent>> = Vec::new();
    let reached = |events: &[Stamped<EngineEvent>]| {
        let acked = events.iter().any(|event| {
            event.epoch == EngineEpoch(2) && event.value == EngineEvent::CommandAck { seq: seq.0 }
        });
        let committed = events.iter().any(|event| {
            event.epoch == EngineEpoch(2)
                && matches!(
                    event.value,
                    EngineEvent::NavigationCommitted { tab: 42, .. }
                )
        });
        acked && committed
    };
    assert!(
        wait_until(|| {
            client.poll_events(&mut events, 64);
            reached(&events)
        }),
        "a command accepted during the restart backoff never reached the replacement engine: {events:?}"
    );
}

#[test]
fn queued_events_reach_a_polling_ui_without_waiting_for_more_engine_traffic() {
    const QUIET_HEARTBEAT_MS: u64 = 3_000;
    let mut quiet = config(ROOMY_BACKLOG);
    quiet.supervisor.heartbeat_interval_ms = QUIET_HEARTBEAT_MS;
    quiet.supervisor.hang_timeout_ms = QUIET_HEARTBEAT_MS * 10;
    let (_host, mut client) = start_with(quiet);
    for tab in 1..=5 {
        assert!(client.submit_command(navigate(tab)).is_ok());
    }
    std::thread::sleep(Duration::from_millis(200));

    let mut events: Vec<Stamped<EngineEvent>> = Vec::new();
    let committed = |events: &[Stamped<EngineEvent>]| {
        events
            .iter()
            .filter(|event| matches!(event.value, EngineEvent::NavigationCommitted { .. }))
            .count()
    };
    let draining = Instant::now();
    while committed(&events) < 5 && draining.elapsed() < Duration::from_millis(QUIET_HEARTBEAT_MS) {
        client.poll_events(&mut events, 64);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        committed(&events),
        5,
        "queued replies trickled out one per engine frame: {:?} after {:?}",
        events,
        draining.elapsed()
    );
    assert!(
        draining.elapsed() < Duration::from_millis(QUIET_HEARTBEAT_MS / 10),
        "draining the queued replies took {:?}",
        draining.elapsed()
    );
}

#[test]
fn every_engine_announces_itself_before_its_first_event() {
    let (host, mut client) = start(ROOMY_BACKLOG);
    let first = host.engine_pid();
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        signal(first, libc::SIGKILL),
        "could not kill the first engine"
    );
    assert!(wait_until(
        || host.total_restarts() == 1 && host.engine_pid().is_some_and(|pid| Some(pid) != first)
    ));
    let mut events: Vec<Stamped<EngineEvent>> = Vec::new();
    assert!(wait_until(|| {
        client.poll_events(&mut events, 64);
        events
            .iter()
            .any(|event| event.epoch == EngineEpoch(2) && event.value == EngineEvent::Ready)
    }));
    let mut seen = Vec::new();
    for event in &events {
        if seen.contains(&event.epoch) {
            continue;
        }
        seen.push(event.epoch);
        assert!(
            matches!(event.value, EngineEvent::Started { .. }),
            "epoch {:?} reached the UI before its Started: {events:?}",
            event.epoch
        );
    }
    assert!(seen.contains(&EngineEpoch(2)));
}
