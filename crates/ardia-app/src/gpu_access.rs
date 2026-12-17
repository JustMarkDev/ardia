mod relaunch;

#[cfg(target_os = "macos")]
#[path = "gpu_access/macos.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "gpu_access/other.rs"]
mod platform;

use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, WindowId};
use ardia_ui::popovers::toast::{GPU_LATER_ACTION, GPU_RELAUNCH_ACTION, next_toast_id};

use crate::cli::LaunchConfig;
use crate::coordinator::AppCoordinator;

use platform::{ExitWatch, Hardware, in_sight};
pub use relaunch::{OPEN, RelaunchTarget, absolute_in, bundle_of, relaunch, waiter};

pub const TITLE: &str = "Graphics acceleration is off";
pub const CRASHED_BODY: &str = "The graphics process kept crashing, so pages and video now draw on the CPU and use more power.";
pub const OFF_BODY: &str = "Pages and video now draw on the CPU and use more power.";
pub const RELAUNCH_ASK: &str = "Relaunch Ardia to turn it back on.";
pub const REOPEN_ASK: &str = "Quit and reopen Ardia to turn it back on.";
pub const ICON: &str = "exclamationmark.triangle";
const SETTLE: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(60);
pub const REOPEN_NOTICE_MS: i64 = 15_000;

fn next_retry(previous: Duration) -> Duration {
    match previous.as_secs() {
        0..60 => RETRY,
        60..300 => Duration::from_secs(300),
        _ => Duration::from_secs(900),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuHelper {
    Hardware,
    SoftwareGl,
    SoftwareOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuReading {
    pub helper: GpuHelper,
    pub recent_crashes: u32,
}

impl GpuReading {
    pub fn fell_back(self) -> bool {
        self.helper != GpuHelper::Hardware
    }
}

fn switch_of(arg: &str) -> Option<(&str, Option<&str>)> {
    let body = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))?;
    Some(match body.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (body, None),
    })
}

fn switches(args: &[String]) -> impl Iterator<Item = (&str, Option<&str>)> {
    args.iter()
        .take_while(|arg| arg.as_str() != "--")
        .filter_map(|arg| switch_of(arg))
}

fn software_angle(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.starts_with("swiftshader"))
}

pub fn reading_of(argv: &[String]) -> Option<GpuReading> {
    let mut gpu = false;
    let mut recent_crashes = None;
    let mut software_only = false;
    let mut software_gl = false;
    for (name, value) in switches(argv.get(1..)?) {
        match name {
            "type" => gpu = value == Some("gpu-process"),
            "use-gl" => software_only = value == Some("disabled"),
            "use-angle" => software_gl = software_angle(value),
            "gpu-recent-crash-count" => {
                recent_crashes = value.and_then(|count| count.parse::<u32>().ok());
            }
            _ => {}
        }
    }
    let recent_crashes = recent_crashes.filter(|_| gpu)?;
    let helper = if software_only {
        GpuHelper::SoftwareOnly
    } else if software_gl {
        GpuHelper::SoftwareGl
    } else {
        GpuHelper::Hardware
    };
    Some(GpuReading {
        helper,
        recent_crashes,
    })
}

pub fn fallback_of(gpu_helpers: &[Vec<String>]) -> Option<GpuReading> {
    gpu_helpers
        .iter()
        .find_map(|argv| reading_of(argv))
        .filter(|reading| reading.fell_back())
}

pub fn chosen_at_launch(engine_args: &[String]) -> bool {
    switches(engine_args).any(|(name, value)| match name {
        "disable-gpu" | "disable-gpu-compositing" => true,
        "use-gl" => {
            value.is_some_and(|value| value == "disabled" || value.starts_with("swiftshader"))
        }
        "use-angle" => software_angle(value),
        _ => false,
    })
}

pub fn notice_message(recent_crashes: u32, can_relaunch: bool) -> String {
    let why = if recent_crashes > 0 {
        CRASHED_BODY
    } else {
        OFF_BODY
    };
    let ask = if can_relaunch {
        RELAUNCH_ASK
    } else {
        REOPEN_ASK
    };
    format!("{TITLE}\n{why} {ask}")
}

pub fn notice(now: i64, can_relaunch: bool, recent_crashes: u32) -> Toast {
    let (action, expires_at) = if can_relaunch {
        (Some(GPU_RELAUNCH_ACTION.to_owned()), None)
    } else {
        (None, Some(now + REOPEN_NOTICE_MS))
    };
    Toast {
        id: next_toast_id(),
        kind: ToastKind::Error,
        message: notice_message(recent_crashes, can_relaunch),
        action,
        icon: Some(ICON.to_owned()),
        created_at: now,
        expires_at,
    }
}

pub fn browser_windows(state: &BrowserState) -> Vec<WindowId> {
    let mut windows: Vec<WindowId> = Vec::new();
    for id in state.focus_order.iter().chain(state.window_order.iter()) {
        let browser = state
            .window(id.as_str())
            .is_some_and(|window| window.kind.has_tabs());
        if browser && !windows.contains(id) {
            windows.push(id.clone());
        }
    }
    windows
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Notice {
    #[default]
    Unseen,
    Shown {
        window: WindowId,
        toast: u64,
        lasting: bool,
        reading: GpuReading,
    },
    Answered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub take_from: Option<(WindowId, u64)>,
    pub show_in: WindowId,
    pub reading: GpuReading,
}

pub fn place(
    notice: &Notice,
    fallback: Option<GpuReading>,
    windows: &[WindowId],
    holds_toast: impl Fn(&WindowId, u64) -> bool,
    in_sight: impl Fn(&WindowId) -> bool,
) -> Option<Placement> {
    let seen = windows.iter().find(|window| in_sight(window));
    match notice {
        Notice::Answered => None,
        Notice::Unseen => Some(Placement {
            take_from: None,
            show_in: seen.or_else(|| windows.first())?.clone(),
            reading: fallback?,
        }),
        Notice::Shown {
            window,
            toast,
            lasting,
            reading,
        } => {
            let held = holds_toast(window, *toast);
            if (held && in_sight(window)) || (!held && !lasting) {
                return None;
            }
            let show_in = match seen {
                Some(seen) => seen.clone(),
                None if held => return None,
                None => windows.first()?.clone(),
            };
            Some(Placement {
                take_from: held.then(|| (window.clone(), *toast)),
                show_in,
                reading: *reading,
            })
        }
    }
}

pub fn passed(notice: &Notice, holds_toast: impl Fn(&WindowId, u64) -> bool) -> bool {
    matches!(notice, Notice::Shown { window, toast, lasting: false, .. } if !holds_toast(window, *toast))
}

#[derive(Default)]
pub struct GpuAccess {
    pub notice: Notice,
    pub target: Option<RelaunchTarget>,
    pub enabled: bool,
    pub watching: bool,
    generation: u64,
    exit: Option<ExitWatch>,
}

pub fn relaunch_if_chosen(app: &AppCoordinator) {
    if !app.quit_relaunches() {
        return;
    }
    let target = app.bridge.lock().gpu_access.target.clone();
    match target {
        Some(target) => relaunch(&target),
        None => log::warn!("no app bundle to relaunch after the graphics fallback"),
    }
}

fn set_notice(app: &AppCoordinator, notice: Notice) {
    app.bridge.lock().gpu_access.notice = notice;
}

pub fn toast_command(app: &AppCoordinator, command: &str) -> bool {
    if command == GPU_LATER_ACTION {
        set_notice(app, Notice::Answered);
        ardia_telemetry::counts::count("gpu_fallback_notices_postponed");
        return true;
    }
    if command != GPU_RELAUNCH_ACTION {
        return false;
    }
    set_notice(app, Notice::Answered);
    ardia_telemetry::counts::count("gpu_fallback_relaunches_chosen");
    app.request_quit_to_relaunch();
    true
}

fn show_in_sight(app: &AppCoordinator, fallback: Option<GpuReading>) {
    let notice = app.bridge.lock().gpu_access.notice.clone();
    let state = app.store().snapshot();
    let windows = browser_windows(&state);
    let holds_toast = |window: &WindowId, toast: u64| {
        state
            .window(window.as_str())
            .is_some_and(|shown| shown.chrome.toasts.iter().any(|t| t.id == toast))
    };
    let Some(placement) = place(&notice, fallback, &windows, holds_toast, |window| {
        in_sight(app, window)
    }) else {
        if passed(&notice, holds_toast) {
            set_notice(app, Notice::Answered);
        }
        return;
    };
    let can_relaunch = app.bridge.lock().gpu_access.target.is_some();
    let toast = notice_toast(can_relaunch, placement.reading);
    let toast_id = toast.id;
    let lasting = toast.expires_at.is_none();
    if app
        .dispatch_quietly(Action::PushToast {
            window: placement.show_in.clone(),
            toast,
        })
        .is_none()
    {
        return;
    }
    if let Some((window, id)) = placement.take_from {
        app.dispatch_quietly(Action::DismissToast { window, id });
    }
    {
        let mut bridge = app.bridge.lock();
        if bridge.gpu_access.notice != notice {
            return;
        }
        bridge.gpu_access.notice = Notice::Shown {
            window: placement.show_in,
            toast: toast_id,
            lasting,
            reading: placement.reading,
        };
    }
    if notice == Notice::Unseen {
        ardia_telemetry::counts::count("gpu_fallback_notices");
        ardia_telemetry::counts::add(
            "gpu_fallback_recent_crashes",
            u64::from(placement.reading.recent_crashes),
        );
        log::warn!(
            "the GPU process fell back to {:?} after {} recent crash(es)",
            placement.reading.helper,
            placement.reading.recent_crashes
        );
    } else {
        ardia_telemetry::counts::count("gpu_fallback_notices_shown_again");
    }
}

fn notice_toast(can_relaunch: bool, reading: GpuReading) -> Toast {
    notice(
        ardia_state::store::now_ms(),
        can_relaunch,
        reading.recent_crashes,
    )
}

enum Check {
    Stop,
    Retry,
    Notice,
    Hardware(Hardware),
}

fn check(app: &AppCoordinator) -> Check {
    let notice = app.bridge.lock().gpu_access.notice.clone();
    let fallback = match notice {
        Notice::Answered => return Check::Stop,
        Notice::Unseen => {
            let Some((pid, reading)) = crate::child_cpu::gpu_processes()
                .into_iter()
                .find_map(|(pid, args)| reading_of(&args).map(|reading| (pid, reading)))
            else {
                return Check::Retry;
            };
            if let Some(hardware) = platform::hardware(pid, reading) {
                return Check::Hardware(hardware);
            }
            Some(reading)
        }
        Notice::Shown { .. } => None,
    };
    app.post_under(crate::counted::token(), move |app| {
        show_in_sight(app, fallback);
    });
    Check::Notice
}

pub fn start(app: &Arc<AppCoordinator>, config: &LaunchConfig) {
    if chosen_at_launch(&config.launch_options().to_args()) {
        return;
    }
    let target = std::env::current_exe()
        .ok()
        .zip(std::env::current_dir().ok())
        .and_then(|(executable, cwd)| RelaunchTarget::of(config, &executable, &cwd));
    let should_watch = {
        let mut bridge = app.bridge.lock();
        let gpu = &mut bridge.gpu_access;
        gpu.target = target;
        gpu.enabled = true;
        if gpu.watching || matches!(gpu.notice, Notice::Answered) {
            false
        } else {
            gpu.watching = true;
            true
        }
    };
    if should_watch {
        restart_watch(app, None);
    }
}

fn claim_resume(gpu: &mut GpuAccess, shutting_down: bool) -> bool {
    if !shutting_down && gpu.enabled && !gpu.watching && !matches!(gpu.notice, Notice::Answered) {
        gpu.watching = true;
        true
    } else {
        false
    }
}

fn finish_watch_step(gpu: &mut GpuAccess, shutting_down: bool, checked_keep: bool) -> bool {
    if checked_keep {
        return true;
    }
    if !shutting_down && gpu.enabled && !matches!(gpu.notice, Notice::Answered) {
        return true;
    }
    gpu.watching = false;
    false
}

pub(crate) fn resume(app: &AppCoordinator) {
    let should_watch = {
        let mut bridge = app.bridge.lock();
        claim_resume(&mut bridge.gpu_access, app.is_shutting_down())
    };
    if should_watch {
        restart_watch(app, None);
    }
}

pub(crate) fn on_system_wake(app: &AppCoordinator) {
    restart_watch(app, None);
}

fn restart_watch(app: &AppCoordinator, expected: Option<u64>) {
    let generation = {
        let mut bridge = app.bridge.lock();
        let gpu = &mut bridge.gpu_access;
        if !gpu.watching
            || expected.is_some_and(|generation| generation != gpu.generation)
            || matches!(gpu.notice, Notice::Answered)
        {
            return;
        }
        gpu.exit.take();
        gpu.generation += 1;
        gpu.generation
    };
    watch_later(app.weak(), generation, SETTLE);
}

fn watch_later(me: Weak<AppCoordinator>, generation: u64, delay: Duration) {
    crate::counted::schedule_under("gpu access", delay, move || {
        let Some(app) = me.upgrade() else {
            return;
        };
        if app.bridge.lock().gpu_access.generation != generation {
            return;
        }
        let result = if app.is_shutting_down() {
            Check::Stop
        } else {
            ardia_telemetry::counts::counting_under(crate::counted::current_period(), || {
                check(&app)
            })
        };
        let mut bridge = app.bridge.lock();
        let gpu = &mut bridge.gpu_access;
        if gpu.generation != generation
            || !finish_watch_step(gpu, app.is_shutting_down(), !matches!(result, Check::Stop))
        {
            return;
        }
        let next = match result {
            Check::Hardware(pid) => {
                gpu.exit = Some(ExitWatch::new(pid, move || {
                    if let Some(app) = me.upgrade() {
                        restart_watch(&app, Some(generation));
                    }
                }));
                return;
            }
            Check::Retry => next_retry(delay),
            Check::Notice | Check::Stop => RETRY,
        };
        drop(bridge);
        watch_later(me, generation, next);
    });
}

#[cfg(test)]
mod tests;
