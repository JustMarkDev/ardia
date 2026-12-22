use std::sync::Arc;

use crate::coordinator::AppCoordinator;

pub const DRAIN_STARTED: &str = "gpui_shutdown_drains_started";
pub const DRAIN_FINISHED: &str = "gpui_shutdown_drains_finished";
pub const SESSION_END_DRAIN_STARTED: &str = "gpui_session_end_drains_started";
pub const SESSION_END_DRAIN_FINISHED: &str = "gpui_session_end_drains_finished";
pub const DRAIN_WRITES_FAILED: &str = "gpui_shutdown_writes_failed";
pub const SESSION_END_WRITES_FAILED: &str = "gpui_session_end_writes_failed";
pub const TELEMETRY_SNAPSHOT_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrainBudget {
    pub total: std::time::Duration,
    pub started_counter: &'static str,
    pub finished_counter: &'static str,
    pub failed_counter: &'static str,
}

pub const QUIT_DRAIN: DrainBudget = DrainBudget {
    total: std::time::Duration::from_secs(10),
    started_counter: DRAIN_STARTED,
    finished_counter: DRAIN_FINISHED,
    failed_counter: DRAIN_WRITES_FAILED,
};

pub const SESSION_END_DRAIN: DrainBudget = DrainBudget {
    total: std::time::Duration::from_secs(8),
    started_counter: SESSION_END_DRAIN_STARTED,
    finished_counter: SESSION_END_DRAIN_FINISHED,
    failed_counter: SESSION_END_WRITES_FAILED,
};

pub const DRAIN_TIMEOUT_EXIT: i32 = 7;

pub fn drain_profile_writers(coordinator: &Arc<AppCoordinator>) -> bool {
    drain_profile_writers_within(coordinator, QUIT_DRAIN)
}

pub fn drain_profile_writers_within(
    coordinator: &Arc<AppCoordinator>,
    budget: DrainBudget,
) -> bool {
    drain_profile_writers_by(
        coordinator,
        budget,
        std::time::Instant::now() + budget.total,
    )
}

pub fn shut_down_or_exit(coordinator: &Arc<AppCoordinator>, budget: DrainBudget) {
    if budget == QUIT_DRAIN {
        crate::relaunch::if_chosen(coordinator);
    }
    let deadline = arm_shutdown_watchdog(budget);
    crate::webkit::page::close_main_pump();
    let _ = drain_profile_writers_by(coordinator, budget, deadline);
    crate::shutdown_watchdog::conclude(DRAIN_TIMEOUT_EXIT);
}

pub fn arm_shutdown_watchdog(budget: DrainBudget) -> std::time::Instant {
    let deadline = std::time::Instant::now() + budget.total;
    if crate::shutdown_watchdog::arm(deadline, DRAIN_TIMEOUT_EXIT)
        == crate::shutdown_watchdog::Armed::Missing
    {
        unsafe { libc::_exit(DRAIN_TIMEOUT_EXIT) }
    }
    crate::shutdown_watchdog::deadline().unwrap_or(deadline)
}

pub fn drain_budget(session_ending: bool) -> DrainBudget {
    if session_ending {
        SESSION_END_DRAIN
    } else {
        QUIT_DRAIN
    }
}

pub fn drain_profile_writers_by(
    coordinator: &Arc<AppCoordinator>,
    budget: DrainBudget,
    deadline: std::time::Instant,
) -> bool {
    let after_updates = stop_after_updates(coordinator, deadline);
    ardia_telemetry::begin_ending();
    crate::updater::stop_retries();
    coordinator.hold_for_quit();
    let (done, finished) = std::sync::mpsc::sync_channel(1);
    let writer = coordinator.clone();
    let carried = crate::counted::carried();
    let scope = crate::control_scope::ControlScope::current();
    let spawned = std::thread::Builder::new()
        .name("ardia-drain".into())
        .spawn(move || {
            let _counting = carried.enter();
            scope.run(|| persist_and_stop_by(&writer, budget, deadline, &done));
        });
    let drained = spawned.is_ok()
        && finished
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .unwrap_or(false);
    if let Some(stopped) = after_updates {
        let _ = stopped.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()));
    }
    drained
}

fn stop_after_updates(
    coordinator: &Arc<AppCoordinator>,
    deadline: std::time::Instant,
) -> Option<std::sync::mpsc::Receiver<()>> {
    use crate::plugins::after_update::{QUIT_BUDGET, QUIT_GRACE, record_quit_stops, runs};
    runs().begin_quit();
    if runs().running() == 0 {
        return None;
    }
    let data_dir = coordinator.config.data_dir.clone()?;
    let consent = crate::counted::token()
        .map(|c| c.epoch().to_owned())
        .unwrap_or_default();
    let budget = QUIT_BUDGET.min(deadline.saturating_duration_since(std::time::Instant::now()));
    let (stopped, done) = std::sync::mpsc::sync_channel(1);
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-drain-after-update".into())
        .spawn(move || {
            let _counting = carried.enter();
            let stops = runs().stop_for_quit(QUIT_GRACE, budget);
            record_quit_stops(&data_dir, stops, &consent);
            let _ = stopped.send(());
        })
        .ok()
        .map(|_| done)
}

type SessionEnding = Option<(ardia_telemetry::SessionEnd, bool)>;

fn start_telemetry_end(
    budget: DrainBudget,
    deadline: std::time::Instant,
) -> Option<std::sync::mpsc::Receiver<SessionEnding>> {
    let (sent, ended) = std::sync::mpsc::sync_channel(1);
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-drain-telemetry".into())
        .spawn(move || {
            let _counting = carried.enter();
            crate::telemetry::session_ending_captures();
            let snapshot_by = (std::time::Instant::now() + TELEMETRY_SNAPSHOT_WAIT).min(deadline);
            let _ = sent.send(ardia_telemetry::capture_session_end(
                budget.started_counter,
                snapshot_by,
            ));
        })
        .ok()
        .map(|_| ended)
}

fn persist_and_stop_by(
    coordinator: &Arc<AppCoordinator>,
    budget: DrainBudget,
    deadline: std::time::Instant,
    done: &std::sync::mpsc::SyncSender<bool>,
) {
    let left = || deadline.saturating_duration_since(std::time::Instant::now());
    ardia_fs::durable::try_now();
    let store = coordinator.store().clone();
    let (stored_tx, stored_rx) = std::sync::mpsc::sync_channel(1);
    let carried = crate::counted::carried();
    let store_saving = std::thread::Builder::new()
        .name("ardia-drain-store".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _ = stored_tx.send(store.save_and_close_by(deadline));
        })
        .is_ok();
    crate::sync_engine::ui_bridge::note_cold_start_at_quit(coordinator);
    let telemetry = start_telemetry_end(budget, deadline);
    use ardia_state::settled::Settled;
    let services =
        crate::sync_engine::ui_bridge::stop_before_returned_choices_by(coordinator, deadline);
    let history = crate::webkit::page::history_saved_by(deadline);
    let app_icon = crate::app_icon_choice::saved_by(deadline);
    let stored = if store_saving {
        stored_rx.recv_timeout(left()).unwrap_or(Settled::RUNNING)
    } else {
        Settled::RUNNING
    };
    let link_senders = crate::link_sources::saved_by(deadline);
    let state_files = crate::coordinator::quit::saving::end_state_files_by(coordinator, deadline);
    let returned_choices =
        crate::sync_engine::ui_bridge::save_returned_choices_by(coordinator, deadline);
    let fenced = coordinator.store().close_files_by(deadline);
    let required = services
        .and(history)
        .and(app_icon)
        .and(stored)
        .and(link_senders)
        .and(state_files)
        .and(returned_choices)
        .and(Settled::of(fenced, true));
    if !required.finished {
        log::warn!(
            "a profile write was still running at the deadline (sync and shared folders {services:?}, WebKit history {history:?}, app icon {app_icon:?}, session {stored:?}, link senders {link_senders:?}, state files {state_files:?}, sync choices tried again {returned_choices:?}, folder closed {fenced})"
        );
    } else if !required.succeeded {
        log::warn!(
            "a profile write finished but failed (sync and shared folders {services:?}, WebKit history {history:?}, app icon {app_icon:?}, session {stored:?}, link senders {link_senders:?}, state files {state_files:?}, sync choices tried again {returned_choices:?})"
        );
        ardia_telemetry::counts::add(budget.failed_counter, 1);
    }
    if !required.finished {
        ardia_telemetry::seal_writes_by(deadline);
        let _ = done.send(false);
        return;
    }
    let seal_reserve = std::time::Duration::from_millis(500).min(left() / 2);
    let telemetry_deadline = deadline - seal_reserve;
    let ending = telemetry.and_then(|ended| {
        ended
            .recv_timeout(telemetry_deadline.saturating_duration_since(std::time::Instant::now()))
            .ok()
            .flatten()
    });
    if let Some((end, snapshot_saved)) = ending {
        let finished_saved = finish_telemetry_by(end, budget.finished_counter, telemetry_deadline);
        if !(snapshot_saved && finished_saved) {
            log::warn!(
                "telemetry's quit counts weren't saved in time (started {snapshot_saved}, finished {finished_saved})"
            );
        }
    }
    let sealed = ardia_telemetry::seal_writes_by(deadline);
    if !sealed {
        log::warn!("a telemetry write was still running at the deadline");
    }
    crate::profiling::stop();
    let _ = done.send(sealed && crate::shutdown_watchdog::finished_by(deadline));
    coordinator.stop_extras();
}

fn finish_telemetry_by(
    end: ardia_telemetry::SessionEnd,
    counter: &'static str,
    deadline: std::time::Instant,
) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let carried = crate::counted::carried();
    let spawned = std::thread::Builder::new()
        .name("ardia-drain-telemetry-end".into())
        .spawn(move || {
            let _counting = carried.enter();
            let _ = tx.send(end.finish_by(counter, deadline));
        })
        .is_ok();
    if !spawned {
        return false;
    }
    rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
        .unwrap_or(false)
}

pub fn end_if_undrained(drained: bool, end: impl FnOnce(i32)) {
    if !drained {
        end(DRAIN_TIMEOUT_EXIT);
    }
}
