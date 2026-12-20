#![cfg(unix)]

mod common;

use std::time::{Duration, Instant};

use ardia_engine_ipc::{
    BackpressureError, Command, EngineEpoch, EngineEvent, EngineHost, HostConfig, LossReason,
    Stamped, SupervisorConfig,
};

const TICK: Duration = Duration::from_micros(8_333);
const FREEZE_AT_LEAST: Duration = Duration::from_millis(300);
const TICK_BUDGET: Duration = Duration::from_micros(8_333);
const STALL_LIMIT: Duration = Duration::from_millis(75);
const DEADLINE: Duration = Duration::from_secs(20);
const WARM_UP_TICKS: u64 = 120;
const TAIL_TICKS: usize = 120;
const MAX_TICKS: usize = 2_400;

fn config() -> HostConfig {
    HostConfig {
        supervisor: SupervisorConfig {
            heartbeat_interval_ms: 25,
            hang_timeout_ms: 400,
            startup_timeout_ms: 5_000,
            shutdown_grace_ms: 500,
            backoff_base_ms: 10,
            backoff_max_ms: 100,
            stable_after_ms: 60_000,
            max_consecutive_restarts: 4,
        },
        command_capacity: 16,
        event_capacity: 1_024,
        backlog_capacity: 4_096,
        writer_capacity: 4,
        poll_interval: Duration::from_millis(1),
    }
}

fn signal(pid: u32, signal: libc::c_int) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    unsafe { libc::kill(pid, signal) == 0 }
}

fn gone(pid: i64) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return true;
    };
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    !alive && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[cfg(target_vendor = "apple")]
fn run_as_ui_thread() {
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
}

#[cfg(not(target_vendor = "apple"))]
fn run_as_ui_thread() {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    WarmingUp,
    Frozen,
    Recovered,
}

#[test]
fn reference_engine_child() {
    common::serve_when_launched_as_the_engine();
}

#[test]
fn sigstop_engine_freeze_immunity() {
    run_as_ui_thread();
    let launch = common::engine_launch();
    let started = EngineHost::start(launch, config());
    assert!(
        started.is_ok(),
        "the engine host did not start: {:?}",
        started.as_ref().err()
    );
    let Ok((host, mut client)) = started else {
        return;
    };

    let long_url = format!("https://ardia.dev/{}", "x".repeat(2_048));
    let mut navigations: Vec<Command> = (0..MAX_TICKS)
        .map(|_| Command::Navigate {
            tab: 1,
            url: long_url.clone(),
        })
        .collect();
    let mut refused: Option<Command> = None;
    let mut ticks: Vec<Duration> = Vec::with_capacity(4_096);
    let mut tick_starts: Vec<Instant> = Vec::with_capacity(4_096);
    let mut events: Vec<Stamped<EngineEvent>> = Vec::with_capacity(4_096);
    let mut phase = Phase::WarmingUp;
    let mut frozen_pid = None;
    let mut frozen_at = None;
    let mut hang_seen_after = None;
    let mut backpressured = 0usize;
    let mut ready_ticks_after_recovery = 0usize;
    let mut next_tick = Instant::now();
    let begin = Instant::now();
    let mut tab_seq = 0u64;

    while begin.elapsed() < DEADLINE {
        let work = Instant::now();
        tab_seq += 1;
        let navigate = refused.take().or_else(|| navigations.pop());
        let resize = Command::Resize {
            tab: 1,
            width: 1280,
            height: 800,
            scale_bits: 2.0f32.to_bits(),
        };
        for command in [Some(resize), navigate].into_iter().flatten() {
            match client.submit_command(command) {
                Ok(_) => {}
                Err(BackpressureError::Full(command)) => {
                    backpressured += 1;
                    if matches!(command, Command::Navigate { .. }) {
                        refused = Some(command);
                    }
                }
                Err(BackpressureError::Disconnected(_)) => {
                    unreachable!("the host stopped mid-test")
                }
                Err(BackpressureError::TooLarge(_)) => {
                    unreachable!("a {} byte navigation fits in one frame", long_url.len())
                }
            }
        }
        let before = events.len();
        client.poll_events(&mut events, 256);
        let surface = client.latest_surface_frame(1);
        ticks.push(work.elapsed());
        tick_starts.push(work);

        for event in &events[before..] {
            match (&event.value, phase) {
                (EngineEvent::Ready, Phase::WarmingUp) if event.epoch == EngineEpoch(1) => {}
                (
                    EngineEvent::Lost {
                        reason: LossReason::Hung,
                    },
                    _,
                )
                | (
                    EngineEvent::Started {
                        replacing: Some(LossReason::Hung),
                    },
                    _,
                ) => {
                    if hang_seen_after.is_none() {
                        hang_seen_after = frozen_at.map(|at: Instant| at.elapsed());
                    }
                }
                (EngineEvent::Ready, Phase::Frozen) if event.epoch == EngineEpoch(2) => {
                    phase = Phase::Recovered
                }
                _ => {}
            }
        }

        if phase == Phase::WarmingUp
            && tab_seq > WARM_UP_TICKS
            && surface.is_some_and(|frame| frame.epoch == EngineEpoch(1))
        {
            let pid = host.engine_pid();
            assert!(pid.is_some(), "no engine pid while epoch 1 is ready");
            if let Some(pid) = pid {
                assert!(signal(pid, libc::SIGSTOP), "SIGSTOP to engine {pid} failed");
                frozen_pid = Some(pid);
                frozen_at = Some(Instant::now());
                phase = Phase::Frozen;
            }
        }
        if phase == Phase::Recovered {
            ready_ticks_after_recovery += 1;
            if ready_ticks_after_recovery > TAIL_TICKS
                && client
                    .latest_surface_frame(1)
                    .is_some_and(|frame| frame.epoch == EngineEpoch(2))
            {
                break;
            }
        }

        next_tick += TICK;
        let now = Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }

    assert_eq!(
        phase,
        Phase::Recovered,
        "the supervisor never brought a fresh engine back; events: {events:?}"
    );
    let frozen_for = hang_seen_after.unwrap_or_default();
    assert!(
        frozen_for >= FREEZE_AT_LEAST,
        "the engine was only frozen for {frozen_for:?} before the supervisor acted"
    );

    let mut sorted = ticks.clone();
    sorted.sort();
    let p99 = sorted[(sorted.len() * 99).div_ceil(100).saturating_sub(1)];
    let worst = sorted.last().copied().unwrap_or_default();
    let dropped = ticks.iter().filter(|tick| **tick >= TICK_BUDGET).count();
    let frozen_window = frozen_at.map(|at: Instant| (at, at + frozen_for));
    let ticks_while_frozen = frozen_window.map_or(0, |(from, to)| {
        tick_starts
            .iter()
            .filter(|start| **start >= from && **start <= to)
            .count()
    });
    let ticks_the_freeze_allows = (frozen_for.as_micros() / TICK.as_micros()) as usize;
    eprintln!(
        "ticks={} p99={p99:?} worst={worst:?} dropped={dropped} backpressured={backpressured} frozen_for={frozen_for:?} ticks_while_frozen={ticks_while_frozen}/{ticks_the_freeze_allows}",
        ticks.len()
    );
    assert!(
        backpressured > 0,
        "the UI never got Full back while the engine was frozen, so submit_command waited instead of refusing"
    );
    assert!(
        worst < STALL_LIMIT,
        "a UI tick took {worst:?}, a stall on the scale of the {frozen_for:?} engine freeze"
    );
    assert!(
        ticks_while_frozen * 2 >= ticks_the_freeze_allows,
        "the UI ran only {ticks_while_frozen} of {ticks_the_freeze_allows} ticks while the engine was frozen"
    );

    let mut last_epoch = EngineEpoch::NONE;
    for event in &events {
        assert!(
            event.epoch >= last_epoch,
            "event {event:?} arrived after epoch {last_epoch:?} was already current"
        );
        last_epoch = event.epoch;
    }
    assert_eq!(client.current_epoch(), EngineEpoch(2));
    assert_eq!(host.total_restarts(), 1);

    assert!(frozen_pid.is_some(), "no engine was ever frozen");
    let old_pid = frozen_pid.map(i64::from).unwrap_or(i64::MAX);
    assert!(
        gone(old_pid),
        "frozen engine {old_pid} is still a process or an unreaped zombie"
    );
    assert!(
        gone(-old_pid),
        "frozen engine's process group {old_pid} still has members"
    );
    let fresh_pid = host.engine_pid();
    assert!(
        fresh_pid.is_some_and(|pid| Some(pid) != frozen_pid),
        "no fresh engine process after the restart"
    );

    host.shutdown();
    let fresh = fresh_pid.map(i64::from).unwrap_or(i64::MAX);
    assert!(gone(fresh), "engine {fresh} outlived the shell's shutdown");
}
