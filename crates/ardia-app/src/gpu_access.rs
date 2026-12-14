use std::io::PipeReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Weak};
use std::time::Duration;

use ardia_state::windows::{Toast, ToastKind};
use ardia_state::{Action, BrowserState, WindowId};
use ardia_ui::popovers::toast::{GPU_LATER_ACTION, GPU_RELAUNCH_ACTION, next_toast_id};

use crate::cli::LaunchConfig;
use crate::coordinator::AppCoordinator;

pub const TITLE: &str = "Graphics acceleration is off";
pub const CRASHED_BODY: &str = "The graphics process kept crashing, so pages and video now draw on the CPU and use more power.";
pub const OFF_BODY: &str = "Pages and video now draw on the CPU and use more power.";
pub const RELAUNCH_ASK: &str = "Relaunch Ardia to turn it back on.";
pub const REOPEN_ASK: &str = "Quit and reopen Ardia to turn it back on.";
pub const ICON: &str = "exclamationmark.triangle";
const SETTLE: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(60);
pub const REOPEN_NOTICE_MS: i64 = 15_000;
pub const OPEN: &str = "/usr/bin/open";

fn next_retry(previous: Duration) -> Duration {
    match previous.as_secs() {
        0..60 => RETRY,
        60..300 => Duration::from_secs(300),
        _ => Duration::from_secs(900),
    }
}

#[cfg(target_os = "macos")]
struct ExitWatch(dispatch2::DispatchRetained<dispatch2::DispatchSource>);

#[cfg(target_os = "macos")]
impl ExitWatch {
    fn new(pid: i32, exited: impl Fn() + Send + Sync + 'static) -> Self {
        use block2::RcBlock;
        use dispatch2::{
            _dispatch_source_type_proc, DispatchObject, DispatchSource,
            dispatch_source_proc_flags_t,
        };
        let callback = RcBlock::new(exited);
        unsafe {
            let source = DispatchSource::new(
                (&raw const _dispatch_source_type_proc).cast_mut(),
                pid as usize,
                dispatch_source_proc_flags_t::DISPATCH_PROC_EXIT.0 as usize,
                None,
            );
            source.set_event_handler_with_block(RcBlock::as_ptr(&callback));
            source.activate();
            Self(source)
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for ExitWatch {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

const WAIT_FOR_EXIT_THEN_RUN: &str = "/bin/cat >/dev/null; exec \"$@\"";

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

pub fn bundle_of(executable: &Path) -> Option<PathBuf> {
    executable
        .ancestors()
        .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

pub fn absolute_in(cwd: &Path, dir: &Path) -> PathBuf {
    if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        cwd.join(dir)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelaunchTarget {
    pub bundle: PathBuf,
    pub data_dir: PathBuf,
    pub scratch: bool,
    pub background: bool,
}

impl RelaunchTarget {
    pub fn of(config: &LaunchConfig, executable: &Path, cwd: &Path) -> Option<Self> {
        Some(Self {
            bundle: bundle_of(executable)?,
            data_dir: absolute_in(cwd, &config.data_dir),
            scratch: config.scratch,
            background: config.background,
        })
    }

    pub fn open_args(&self) -> Vec<String> {
        let data_dir = self.data_dir.display().to_string();
        let mut args = vec!["-n".to_owned()];
        if self.background && self.scratch {
            args.push("-g".to_owned());
            args.push("--env".to_owned());
            args.push(format!("{}=1", crate::cli::BACKGROUND_ENV));
        }
        if self.scratch {
            args.push("--env".to_owned());
            args.push(format!("{}={data_dir}", crate::cli::DATA_DIR_ENV));
        }
        args.push(self.bundle.display().to_string());
        args.push("--args".to_owned());
        args.push("--data-dir".to_owned());
        args.push(data_dir);
        args
    }
}

pub fn waiter(lifeline: PipeReader, program: &str, args: &[String]) -> Command {
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(WAIT_FOR_EXIT_THEN_RUN)
        .arg("ardia-relaunch")
        .arg(program)
        .args(args)
        .env_remove(crate::cli::DATA_DIR_ENV)
        .env_remove(crate::cli::BACKGROUND_ENV)
        .stdin(Stdio::from(lifeline))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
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
    #[cfg(target_os = "macos")]
    exit: Option<ExitWatch>,
}

pub fn relaunch(target: &RelaunchTarget) {
    let started = std::io::pipe().and_then(|(lifeline, keep)| {
        crate::spawn::spawn(&mut waiter(lifeline, OPEN, &target.open_args()))?;
        std::mem::forget(keep);
        Ok(())
    });
    match started {
        Ok(()) => ardia_telemetry::counts::count("gpu_fallback_relaunch_waiters_started"),
        Err(problem) => {
            ardia_telemetry::counts::count("gpu_fallback_relaunch_waiter_failures");
            log::warn!("couldn't start the relaunch after the graphics fallback: {problem}");
        }
    }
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

#[cfg(target_os = "macos")]
fn in_sight(app: &AppCoordinator, window: &WindowId) -> bool {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    let Some(engine_window) = app.engine_window(window) else {
        return false;
    };
    let Some(native) = app.hosted_native_window(engine_window) else {
        return true;
    };
    let pointer = native.handle().0.cast::<AnyObject>();
    if pointer.is_null() {
        return false;
    }
    let (shown, minimized): (bool, bool) = unsafe {
        (
            msg_send![pointer, isVisible],
            msg_send![pointer, isMiniaturized],
        )
    };
    shown && !minimized
}

#[cfg(not(target_os = "macos"))]
fn in_sight(app: &AppCoordinator, window: &WindowId) -> bool {
    app.engine_window(window).is_some()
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
    #[cfg(target_os = "macos")]
    Hardware(i32),
}

fn check(app: &AppCoordinator) -> Check {
    let notice = app.bridge.lock().gpu_access.notice.clone();
    let fallback = match notice {
        Notice::Answered => return Check::Stop,
        Notice::Unseen => {
            let Some((_pid, reading)) = crate::child_cpu::gpu_processes()
                .into_iter()
                .find_map(|(pid, args)| reading_of(&args).map(|reading| (pid, reading)))
            else {
                return Check::Retry;
            };
            #[cfg(target_os = "macos")]
            if !reading.fell_back() {
                return Check::Hardware(_pid);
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
        #[cfg(target_os = "macos")]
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
            #[cfg(target_os = "macos")]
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
mod tests {
    use std::ffi::OsString;

    use super::*;

    const HELPER: &str =
        "/A.app/Contents/Frameworks/Ardia Helper (GPU).app/Contents/MacOS/Ardia Helper (GPU)";

    fn argv(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn hardware() -> Vec<String> {
        argv(&[
            HELPER,
            "--type=gpu-process",
            "--gpu-recent-crash-count=0",
            "--gpu-preferences=AAAA",
        ])
    }

    fn software_only(crashes: &str) -> Vec<String> {
        argv(&[HELPER, "--type=gpu-process", crashes, "--use-gl=disabled"])
    }

    fn launch(args: &[&str], env: &[(&str, &str)]) -> LaunchConfig {
        let args: Vec<OsString> = std::iter::once("ardia")
            .chain(args.iter().copied())
            .map(OsString::from)
            .collect();
        let env: Vec<(String, String)> = std::iter::once(("HOME", "/Users/me"))
            .chain(env.iter().copied())
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        let read = |name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        match crate::cli::parse(args, &read) {
            crate::cli::CliOutcome::Run(config) => *config,
            other @ crate::cli::CliOutcome::Exit { .. } => {
                panic!("expected a launch, got {other:?}")
            }
        }
    }

    const EXECUTABLE: &str = "/Applications/Ardia.app/Contents/MacOS/Ardia";

    #[test]
    fn missing_helper_backs_off_until_a_new_settle() {
        assert_eq!(SETTLE, Duration::from_secs(5));
        let mut delay = SETTLE;
        for seconds in [60, 300, 900, 900] {
            delay = next_retry(delay);
            assert_eq!(delay, Duration::from_secs(seconds));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn helper_exit_wakes_the_gpu_check() {
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        let _watch = ExitWatch::new(child.id() as i32, move || {
            let _ = send.send(());
        });
        drop(child.stdin.take());
        child.wait().unwrap();
        recv.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn the_software_only_gpu_helper_reads_as_a_fallback() {
        let reading = reading_of(&software_only("--gpu-recent-crash-count=1"));
        assert_eq!(
            reading,
            Some(GpuReading {
                helper: GpuHelper::SoftwareOnly,
                recent_crashes: 1
            })
        );
        assert!(reading.is_some_and(GpuReading::fell_back));
    }

    #[test]
    fn a_hardware_gpu_helper_is_not_a_fallback() {
        let reading = reading_of(&hardware()).expect("a GPU helper");
        assert_eq!(reading.helper, GpuHelper::Hardware);
        assert!(!reading.fell_back());
        assert_eq!(fallback_of(&[hardware()]), None);
    }

    #[test]
    fn swiftshader_counts_as_a_fallback() {
        let reading = reading_of(&argv(&[
            HELPER,
            "--type=gpu-process",
            "--gpu-recent-crash-count=3",
            "--use-gl=angle",
            "--use-angle=swiftshader-webgl",
        ]))
        .expect("a GPU helper");
        assert_eq!(reading.helper, GpuHelper::SoftwareGl);
        assert!(reading.fell_back());
    }

    #[test]
    fn only_a_whole_rendering_gpu_helper_is_read() {
        assert_eq!(
            reading_of(&argv(&[HELPER, "--type=renderer", "--use-gl=disabled"])),
            None
        );
        assert_eq!(
            reading_of(&argv(&[HELPER, "--type=gpu-process", "--use-gl=disabled"])),
            None
        );
        assert_eq!(
            reading_of(&argv(&[
                "--type=gpu-process --gpu-recent-crash-count=1 --use-gl=disabled"
            ])),
            None,
            "a path that reads like switches is still only the path"
        );
        assert_eq!(
            reading_of(&software_only("--gpu-recent-crash-count=lots")),
            None
        );
        assert_eq!(reading_of(&[]), None);
    }

    #[test]
    fn the_first_whole_gpu_helper_decides() {
        let half_read = argv(&[HELPER, "--type=gpu-process", "--use-gl=disabled"]);
        assert_eq!(
            fallback_of(&[
                half_read.clone(),
                software_only("--gpu-recent-crash-count=2")
            ]),
            Some(GpuReading {
                helper: GpuHelper::SoftwareOnly,
                recent_crashes: 2
            })
        );
        assert_eq!(fallback_of(&[half_read]), None);
        assert_eq!(fallback_of(&[]), None);
    }

    #[test]
    fn a_gpu_the_user_turned_off_is_never_reported() {
        for chosen in [
            "--disable-gpu",
            "--disable-gpu=1",
            "--disable-gpu=",
            "-disable-gpu",
            "--disable-gpu-compositing",
            "--disable-gpu-compositing=true",
            "--use-gl=disabled",
            "--use-gl=swiftshader",
            "--use-angle=swiftshader",
            "--use-angle=swiftshader-webgl",
        ] {
            assert!(
                chosen_at_launch(&argv(&["--user-data-dir=/x", chosen])),
                "{chosen}"
            );
        }
        for kept in [
            "--enable-smooth-scrolling",
            "--use-gl=angle",
            "--use-angle=metal",
            "--disable-gpu-sandbox",
            "--disable-gpu-shader-disk-cache",
        ] {
            assert!(
                !chosen_at_launch(&argv(&["--user-data-dir=/x", kept])),
                "{kept}"
            );
        }
        assert!(!chosen_at_launch(&argv(&["--", "--disable-gpu"])));
    }

    #[test]
    fn the_bundle_is_the_nearest_app_folder() {
        assert_eq!(
            bundle_of(Path::new(EXECUTABLE)),
            Some(PathBuf::from("/Applications/Ardia.app"))
        );
        assert_eq!(bundle_of(Path::new("/tmp/target/debug/ardia")), None);
    }

    const CWD: &str = "/Users/me/projects";

    fn target(args: &[&str], env: &[(&str, &str)]) -> RelaunchTarget {
        RelaunchTarget::of(&launch(args, env), Path::new(EXECUTABLE), Path::new(CWD))
            .expect("a bundle")
    }

    fn installed() -> String {
        launch(&[], &[]).data_dir.display().to_string()
    }

    #[test]
    fn an_installed_launch_relaunches_the_installed_profile_by_name() {
        assert_eq!(
            target(&[], &[]).open_args(),
            argv(&[
                "-n",
                "/Applications/Ardia.app",
                "--args",
                "--data-dir",
                &installed(),
            ])
        );
        assert_eq!(
            RelaunchTarget::of(
                &launch(&[], &[]),
                Path::new("/tmp/target/debug/ardia"),
                Path::new(CWD)
            ),
            None
        );
    }

    #[test]
    fn an_installed_data_dir_named_on_the_command_line_beats_an_inherited_environment() {
        let chosen = target(
            &["--data-dir", &installed()],
            &[("ARDIA_DATA_DIR", "/Users/me/older")],
        );
        assert!(!chosen.scratch);
        let open = chosen.open_args();
        assert_eq!(
            open,
            argv(&[
                "-n",
                "/Applications/Ardia.app",
                "--args",
                "--data-dir",
                &installed(),
            ])
        );
        assert!(!open.iter().any(|arg| arg.contains("ARDIA_DATA_DIR")));
    }

    #[test]
    fn a_relative_data_dir_relaunches_where_it_pointed_at_launch() {
        let relative = target(&["--data-dir", "scratch"], &[]);
        let expected = Path::new(CWD).join("scratch");
        assert_eq!(relative.data_dir, expected);
        let shown = expected.display().to_string();
        assert_eq!(
            relative.open_args(),
            argv(&[
                "-n",
                "--env",
                &format!("ARDIA_DATA_DIR={shown}"),
                "/Applications/Ardia.app",
                "--args",
                "--data-dir",
                &shown,
            ])
        );
        assert_eq!(
            target(&[], &[("ARDIA_DATA_DIR", "rel")]).data_dir,
            Path::new(CWD).join("rel")
        );
    }

    #[test]
    fn a_relaunch_of_the_installed_profile_comes_up_in_front() {
        let chosen = target(&["--background"], &[("ARDIA_BACKGROUND", "1")]);
        assert!(chosen.background && !chosen.scratch);
        assert_eq!(
            chosen.open_args(),
            argv(&[
                "-n",
                "/Applications/Ardia.app",
                "--args",
                "--data-dir",
                &installed(),
            ])
        );
    }

    #[test]
    fn a_data_dir_and_background_from_the_command_line_survive_the_relaunch() {
        assert_eq!(
            target(&["--data-dir", "/Users/me/scratch", "--background"], &[]).open_args(),
            argv(&[
                "-n",
                "-g",
                "--env",
                "ARDIA_BACKGROUND=1",
                "--env",
                "ARDIA_DATA_DIR=/Users/me/scratch",
                "/Applications/Ardia.app",
                "--args",
                "--data-dir",
                "/Users/me/scratch",
            ])
        );
    }

    #[test]
    fn a_data_dir_and_background_from_the_environment_survive_the_relaunch() {
        let chosen = target(
            &[],
            &[
                ("ARDIA_DATA_DIR", "/Users/me/scratch"),
                ("ARDIA_BACKGROUND", "1"),
            ],
        );
        assert_eq!(chosen.data_dir, PathBuf::from("/Users/me/scratch"));
        assert!(chosen.scratch && chosen.background);
    }

    #[test]
    fn the_command_line_data_dir_wins_over_the_environment() {
        let chosen = target(
            &["--data-dir", "/Users/me/chosen"],
            &[("ARDIA_DATA_DIR", "/Users/me/older")],
        );
        assert_eq!(chosen.data_dir, PathBuf::from("/Users/me/chosen"));
        assert!(!chosen.background);
    }

    #[test]
    fn the_waiter_never_hands_on_this_process_data_dir_or_background() {
        let (lifeline, _keep) = std::io::pipe().expect("pipe");
        let command = waiter(lifeline, OPEN, &[]);
        let removed: Vec<String> = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        assert!(removed.contains(&"ARDIA_DATA_DIR".to_owned()));
        assert!(removed.contains(&"ARDIA_BACKGROUND".to_owned()));
    }

    #[test]
    fn the_waiter_runs_open_on_the_target() {
        let (lifeline, _keep) = std::io::pipe().expect("pipe");
        let open = argv(&["-n", "/Applications/Ardia.app"]);
        let command = waiter(lifeline, OPEN, &open);
        assert_eq!(command.get_program(), "/bin/sh");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            argv(&[
                "-c",
                WAIT_FOR_EXIT_THEN_RUN,
                "ardia-relaunch",
                OPEN,
                "-n",
                "/Applications/Ardia.app"
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_waiter_runs_only_once_every_copy_of_the_lifeline_is_gone() {
        let dir = tempfile::tempdir().expect("scratch dir");
        let marker = dir.path().join("opened");
        let (lifeline, keep) = std::io::pipe().expect("pipe");
        let mut waiting = waiter(lifeline, "/usr/bin/touch", &[marker.display().to_string()])
            .spawn()
            .expect("waiter");
        assert_eq!(waiting.try_wait().expect("still there"), None);
        assert!(!marker.exists(), "ran while the lifeline was held");
        drop(keep);
        assert!(waiting.wait().expect("waiter ends").success());
        assert!(marker.exists(), "never ran after the lifeline closed");
    }

    #[test]
    fn the_notice_offers_a_relaunch_and_stays_until_answered() {
        let toast = notice(5, true, 3);
        assert_eq!(toast.kind, ToastKind::Error);
        assert_eq!(
            toast.message,
            format!("{TITLE}\n{CRASHED_BODY} {RELAUNCH_ASK}")
        );
        assert_eq!(toast.action.as_deref(), Some(GPU_RELAUNCH_ACTION));
        assert_eq!(toast.expires_at, None);
        assert_eq!(
            ardia_ui::popovers::toast::toast_buttons(GPU_RELAUNCH_ACTION),
            vec![
                ("Relaunch", GPU_RELAUNCH_ACTION.to_owned()),
                ("Not Now", GPU_LATER_ACTION.to_owned()),
            ]
        );
        assert_eq!(ardia_ui::popovers::toast::title_lines(&toast), Some(1));
    }

    #[test]
    fn without_recent_crashes_the_notice_claims_none() {
        let toast = notice(5, true, 0);
        assert_eq!(toast.message, format!("{TITLE}\n{OFF_BODY} {RELAUNCH_ASK}"));
        assert!(!toast.message.contains("crash"));
    }

    #[test]
    fn without_a_bundle_the_notice_says_to_reopen_and_times_out() {
        let toast = notice(5, false, 1);
        assert_eq!(
            toast.message,
            format!("{TITLE}\n{CRASHED_BODY} {REOPEN_ASK}")
        );
        assert_eq!(toast.action, None);
        assert_eq!(toast.expires_at, Some(5 + REOPEN_NOTICE_MS));
    }

    fn reading() -> GpuReading {
        GpuReading {
            helper: GpuHelper::SoftwareOnly,
            recent_crashes: 1,
        }
    }

    fn windows(names: &[&str]) -> Vec<WindowId> {
        names.iter().map(|name| WindowId::new(*name)).collect()
    }

    fn shown_in(window: &str, toast: u64) -> Notice {
        Notice::Shown {
            window: WindowId::new(window),
            toast,
            lasting: true,
            reading: reading(),
        }
    }

    fn timed_in(window: &str, toast: u64) -> Notice {
        Notice::Shown {
            window: WindowId::new(window),
            toast,
            lasting: false,
            reading: reading(),
        }
    }

    #[test]
    fn a_timed_notice_that_ran_out_is_never_shown_again() {
        let gone = |_: &WindowId, _: u64| false;
        assert_eq!(
            place(
                &timed_in("w-1", 7),
                None,
                &windows(&["w-1", "w-2"]),
                gone,
                |_| true
            ),
            None
        );
        assert_eq!(
            place(
                &timed_in("w-gone", 7),
                None,
                &windows(&["w-2"]),
                gone,
                |_| true
            ),
            None
        );
        assert!(passed(&timed_in("w-1", 7), gone));
        let held = |window: &WindowId, toast: u64| window.as_str() == "w-1" && toast == 7;
        assert!(!passed(&timed_in("w-1", 7), held));
        assert!(!passed(&shown_in("w-1", 7), gone));
        assert_eq!(
            place(
                &timed_in("w-1", 7),
                None,
                &windows(&["w-1", "w-2"]),
                held,
                |window| { window.as_str() == "w-2" }
            )
            .map(|placed| placed.show_in),
            Some(WindowId::new("w-2")),
            "a timed notice still showing moves out of a minimized window"
        );
    }

    #[test]
    fn the_first_notice_goes_to_a_window_in_sight() {
        let placed = place(
            &Notice::Unseen,
            Some(reading()),
            &windows(&["w-1", "w-2"]),
            |_, _| false,
            |window| window.as_str() == "w-2",
        );
        assert_eq!(
            placed,
            Some(Placement {
                take_from: None,
                show_in: WindowId::new("w-2"),
                reading: reading()
            })
        );
        assert_eq!(
            place(
                &Notice::Unseen,
                None,
                &windows(&["w-1"]),
                |_, _| false,
                |_| true
            ),
            None
        );
        assert_eq!(
            place(
                &Notice::Unseen,
                Some(reading()),
                &[],
                |_, _| false,
                |_| true
            ),
            None
        );
    }

    #[test]
    fn a_notice_in_a_minimized_window_moves_to_one_in_sight() {
        let placed = place(
            &shown_in("w-1", 7),
            None,
            &windows(&["w-1", "w-2"]),
            |window, toast| window.as_str() == "w-1" && toast == 7,
            |window| window.as_str() == "w-2",
        );
        assert_eq!(
            placed,
            Some(Placement {
                take_from: Some((WindowId::new("w-1"), 7)),
                show_in: WindowId::new("w-2"),
                reading: reading()
            })
        );
    }

    #[test]
    fn an_evicted_notice_comes_back_while_unanswered() {
        let placed = place(
            &shown_in("w-1", 7),
            None,
            &windows(&["w-1"]),
            |_, _| false,
            |_| true,
        );
        assert_eq!(
            placed,
            Some(Placement {
                take_from: None,
                show_in: WindowId::new("w-1"),
                reading: reading()
            })
        );
        let closed = place(
            &shown_in("w-gone", 7),
            None,
            &windows(&["w-2"]),
            |_, _| false,
            |_| false,
        );
        assert_eq!(
            closed.map(|placed| placed.show_in),
            Some(WindowId::new("w-2")),
            "a notice whose window closed comes back even when nothing is in sight"
        );
    }

    #[test]
    fn a_notice_in_sight_or_with_nowhere_better_stays_and_an_answered_one_never_shows() {
        let held = |window: &WindowId, toast: u64| window.as_str() == "w-1" && toast == 7;
        assert_eq!(
            place(
                &shown_in("w-1", 7),
                None,
                &windows(&["w-1", "w-2"]),
                held,
                |_| true
            ),
            None
        );
        assert_eq!(
            place(
                &shown_in("w-1", 7),
                None,
                &windows(&["w-1", "w-2"]),
                held,
                |_| false
            ),
            None,
            "every window is minimized, so the notice waits where it is"
        );
        assert_eq!(
            place(
                &Notice::Answered,
                Some(reading()),
                &windows(&["w-1"]),
                |_, _| false,
                |_| true
            ),
            None
        );
    }

    #[test]
    fn gpu_watch_survives_every_shutdown_cancellation_interleaving_without_duplicates() {
        let mut gpu = GpuAccess {
            notice: Notice::Unseen,
            target: None,
            enabled: true,
            watching: true,
            ..Default::default()
        };
        assert!(!claim_resume(&mut gpu, false));
        assert!(finish_watch_step(&mut gpu, false, false));
        assert!(gpu.watching);

        assert!(!finish_watch_step(&mut gpu, true, false));
        assert!(!gpu.watching);
        assert!(claim_resume(&mut gpu, false));
        assert!(gpu.watching);
        assert!(!claim_resume(&mut gpu, false));

        gpu.notice = Notice::Answered;
        assert!(!finish_watch_step(&mut gpu, false, false));
        assert!(!gpu.watching);
        assert!(!claim_resume(&mut gpu, false));
    }
}
