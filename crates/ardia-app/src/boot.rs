use std::{ffi::OsString, sync::Arc};

use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::persistence::{documents, session::SessionSource};
use ardia_state::{BrowserStore, DataDir};
use futures::channel::mpsc::unbounded;

use crate::cli::{self, CliOutcome, EngineChoice, LaunchConfig};
use crate::coordinator::{AppCoordinator, CoordinatorConfig};
use crate::policy::AppPolicy;
use crate::shell::{self, ShellMode};

pub fn run(args: impl IntoIterator<Item = OsString>) -> i32 {
    crate::telemetry_events::mark_main_entry();
    if cli::prewarm_only(&|name| std::env::var(name).ok()) {
        return 0;
    }
    crate::launch_journey::watch_appkit();
    crate::logging::init();
    #[cfg(target_os = "macos")]
    crate::update_prewarm::configure(cli::prewarm_env_at_launch());
    let config = match cli::parse(args, &|name| std::env::var(name).ok()) {
        CliOutcome::Run(config) => *config,
        CliOutcome::Exit { code, message } => {
            if code == 0 {
                println!("{}", message.trim_end());
            } else {
                eprintln!("{}", message.trim_end());
            }
            return code;
        }
    };
    if let Some(refusal) =
        cli::pipe_refusal(&config.switches, config.launch_options().mock_keychain)
    {
        eprintln!("{refusal}");
        return 2;
    }
    match launch(config) {
        Ok(code) => code,
        Err(problem) => {
            log::error!("Ardia couldn't start: {problem:#}");
            1
        }
    }
}

fn prepare_environment(config: &LaunchConfig) {
    if config.background {
        unsafe { std::env::set_var(cli::BACKGROUND_ENV, "1") };
    }
    if let Some(name) =
        crate::private_pasteboard::name_for_hidden_launch(config.background, std::process::id())
        && !crate::private_pasteboard::isolate(name)
    {
        log::error!("a hidden instance couldn't move its clipboard off the general pasteboard");
        std::process::exit(70);
    }
    if let Some(framework) = &config.framework {
        unsafe { std::env::set_var(cli::FRAMEWORK_ENV, framework) };
    }
}

pub struct OwnerWrites {
    data_dir: std::path::PathBuf,
    mark_onboarding: bool,
    has_saved_session: bool,
}

impl OwnerWrites {
    fn launch_documents(&self, version: &str) -> ardia_state::ntp_extras::InspectedReleaseNotes {
        let inspected = crate::ntp_extras::inspect_release_notes_for_launch(
            &self.data_dir,
            version,
            self.has_saved_session,
        );
        if self.mark_onboarding {
            crate::onboarding_doc::mark_completed_for_existing_session(&self.data_dir);
        }
        inspected
    }

    pub fn run(self, coordinator: &Arc<AppCoordinator>) {
        let weak = coordinator.weak();
        let version = coordinator
            .config()
            .app_version
            .clone()
            .unwrap_or_else(crate::cli::current_app_version);
        let carried = crate::counted::carried();
        if let Err(problem) = std::thread::Builder::new()
            .name("ardia-ntp-extras".into())
            .spawn(move || {
                let _counting = carried.enter();
                let inspected = self.launch_documents(&version);
                let doc = inspected.doc.clone();
                if let Some(coordinator) = weak.upgrade() {
                    coordinator.post(move |me| me.receive_release_notes_launch(inspected));
                }
                crate::ntp_extras::preload_from_release_notes(&self.data_dir, &doc);
            })
        {
            log::warn!("couldn't read the launch documents: {problem}");
        }
    }
}

pub fn open_store(config: &LaunchConfig) -> anyhow::Result<(Arc<BrowserStore>, bool, OwnerWrites)> {
    crate::private_folder::ensure(&config.data_dir)?;
    let dir = DataDir::new(&config.data_dir);
    let saved = documents::load_onboarding(&dir);
    let mut onboarding =
        config.startup.onboarding && saved.as_ref().is_none_or(|doc| !doc.completed());
    let (store, report) = {
        let _span = ardia_profile::span(ardia_profile::Span::SessionRestore);
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let config_dir = crate::plugins::folders::config_dir_for(
            &config.data_dir,
            config.scratch,
            home.as_deref(),
        );
        BrowserStore::open(
            dir,
            crate::config_settings::launch_load_options(&config_dir),
        )?
    };
    if let SessionSource::Backup { age_days, .. } = &report.source {
        RESTORED_BACKUP_DAYS.store(*age_days, std::sync::atomic::Ordering::Relaxed);
    }
    WINDOWS_REALIGNED_TO_AUTO_HIDE_TABS.store(
        report.windows_realigned_to_auto_hide_tabs as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
    let has_saved_session = report.source != SessionSource::Fresh;
    let mark_onboarding = saved.is_none() && has_saved_session;
    if mark_onboarding {
        onboarding = false;
    }
    log::info!(
        "session from {:?} ({} rows dropped{}), program control {}",
        report.source,
        report.dropped_rows,
        report.problem.map(|p| format!(", {p}")).unwrap_or_default(),
        if store.snapshot().settings.cli_control {
            "on"
        } else {
            "off"
        }
    );
    Ok((
        Arc::new(store),
        onboarding,
        OwnerWrites {
            data_dir: config.data_dir.clone(),
            mark_onboarding,
            has_saved_session,
        },
    ))
}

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
    crate::gpu_access::relaunch_if_chosen(coordinator);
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
    let services = coordinator.stop_sync_by(deadline);
    let history = crate::webkit::page::history_saved_by(deadline);
    let app_icon = crate::app_icon_choice::saved_by(deadline);
    let stored = if store_saving {
        stored_rx.recv_timeout(left()).unwrap_or(Settled::RUNNING)
    } else {
        Settled::RUNNING
    };
    let fenced = coordinator.store().close_files_by(deadline);
    let required = services
        .and(history)
        .and(app_icon)
        .and(stored)
        .and(Settled::of(fenced, true));
    if !required.finished {
        log::warn!(
            "a profile write was still running at the deadline (sync and shared folders {services:?}, WebKit history {history:?}, app icon {app_icon:?}, session {stored:?}, folder closed {fenced})"
        );
    } else if !required.succeeded {
        log::warn!(
            "a profile write finished but failed (sync and shared folders {services:?}, WebKit history {history:?}, app icon {app_icon:?}, session {stored:?})"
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
    let _ = done.send(sealed && crate::shutdown_watchdog::finished_by(deadline));
    coordinator.stop_extras();
    crate::profiling::stop();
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

static RESTORED_BACKUP_DAYS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);
static WINDOWS_REALIGNED_TO_AUTO_HIDE_TABS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

static LINUX_WAYLAND_LAUNCH: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
const WAYLAND_NATIVE: u8 = 1;
const WAYLAND_FELL_BACK_TO_X11: u8 = 2;

pub fn note_linux_wayland_launch(native: bool, fell_back_to_x11: bool) {
    let mut bits = 0;
    if native {
        bits |= WAYLAND_NATIVE;
    }
    if fell_back_to_x11 {
        bits |= WAYLAND_FELL_BACK_TO_X11;
    }
    LINUX_WAYLAND_LAUNCH.fetch_or(bits, std::sync::atomic::Ordering::Relaxed);
}

fn note_launch_session_counts() {
    let wayland = LINUX_WAYLAND_LAUNCH.swap(0, std::sync::atomic::Ordering::Relaxed);
    if wayland & WAYLAND_NATIVE != 0 {
        ardia_telemetry::counts::count("linux_wayland_native_started");
    }
    if wayland & WAYLAND_FELL_BACK_TO_X11 != 0 {
        ardia_telemetry::counts::count("linux_wayland_fallback_x11");
    }
    let days = RESTORED_BACKUP_DAYS.swap(-1, std::sync::atomic::Ordering::Relaxed);
    if days >= 0 {
        ardia_telemetry::counts::count("session_restored_from_backup");
        ardia_telemetry::counts::raise("session_restored_backup_days_max", days as u64);
    }
    ardia_telemetry::counts::add(
        "windows_realigned_to_auto_hide_tabs",
        WINDOWS_REALIGNED_TO_AUTO_HIDE_TABS.swap(0, std::sync::atomic::Ordering::Relaxed),
    );
}

fn note_session_counts(store: &Arc<BrowserStore>) {
    note_launch_session_counts();
    let store = Arc::clone(store);
    let last = std::sync::atomic::AtomicU64::new(store.saves());
    let download_history = download_history_counts(&store);
    let pin_backups = pin_backup_counts(&store);
    ardia_telemetry::counts::register_source(move |_| {
        let now = store.saves();
        let before = last.swap(now, std::sync::atomic::Ordering::Relaxed);
        let mut fields = download_history();
        fields.extend(pin_backups());
        fields.insert(
            "session_saves".to_owned(),
            serde_json::json!(now.saturating_sub(before)),
        );
        fields
    });
}

fn pin_backup_counts(
    store: &Arc<BrowserStore>,
) -> impl Fn() -> serde_json::Map<String, serde_json::Value> + Send + Sync + 'static {
    let store = Arc::clone(store);
    let last = parking_lot::Mutex::new(store.pin_backup_stats());
    move || {
        let (before, now) = {
            let mut last = last.lock();
            let now = store.pin_backup_stats();
            let before = std::mem::replace(&mut *last, now);
            (before, now)
        };
        serde_json::Map::from_iter([
            (
                "session_pin_backups".to_owned(),
                serde_json::json!(now.backups.saturating_sub(before.backups)),
            ),
            (
                "session_pins_backed_up".to_owned(),
                serde_json::json!(now.pins_backed_up.saturating_sub(before.pins_backed_up)),
            ),
            (
                "session_pin_backup_failures".to_owned(),
                serde_json::json!(now.failures.saturating_sub(before.failures)),
            ),
            (
                "session_pin_backups_beside".to_owned(),
                serde_json::json!(now.beside.saturating_sub(before.beside)),
            ),
        ])
    }
}

fn download_history_counts(
    store: &Arc<BrowserStore>,
) -> impl Fn() -> serde_json::Map<String, serde_json::Value> + Send + Sync + 'static {
    let store = Arc::clone(store);
    let last = parking_lot::Mutex::new(store.download_history_writes());
    move || {
        let now = store.download_history_writes();
        let before = std::mem::replace(&mut *last.lock(), now);
        let bytes = now.bytes.saturating_sub(before.bytes);
        serde_json::Map::from_iter([
            (
                "download_history_writes".to_owned(),
                serde_json::json!(now.writes.saturating_sub(before.writes)),
            ),
            (
                "download_history_kb_written".to_owned(),
                serde_json::json!((bytes + 512) / 1024),
            ),
        ])
    }
}

#[cfg(any(unix, windows))]
fn start_ipc(config: &LaunchConfig, coordinator: &Arc<AppCoordinator>) {
    let socket = config.startup.ipc.then(|| config.socket_path());
    coordinator.configure_control_socket(config.data_dir.clone(), socket);
}

#[cfg(not(any(unix, windows)))]
fn start_ipc(config: &LaunchConfig, _: &Arc<AppCoordinator>) {
    if config.startup.ipc {
        log::warn!("the ardia command's control socket needs Ardia on macOS or Linux for now");
    }
}

fn launch(mut config: LaunchConfig) -> anyhow::Result<i32> {
    let _instance = match crate::instance::claim(&config.data_dir)? {
        crate::instance::Claim::Ours(lock) => lock,
        crate::instance::Claim::Taken { pid } => {
            let exit = crate::instance::hand_off(&mut config, pid);
            #[cfg(windows)]
            if exit != 0
                && let crate::instance::Claim::Ours(lock) =
                    crate::instance::claim(&config.data_dir)?
            {
                lock
            } else {
                return Ok(exit);
            }
            #[cfg(not(windows))]
            return Ok(exit);
        }
    };
    let test_hooks = cli::test_hooks_allowed(config.scratch);
    let adopts = crate::adopt::adopts(config.scratch, test_hooks, &|name| std::env::var(name).ok());
    if let Some(pid) = crate::adopt::other_app_holding(&config.data_dir) {
        return Ok(crate::adopt::refuse_beside(pid, config.background));
    }
    prepare_environment(&config);
    crate::launch_journey::mark_startup();
    crate::profiling::start(&config.data_dir);
    #[cfg(target_os = "macos")]
    if config.engine == EngineChoice::Auto {
        match chromium::load() {
            Ok(engine) => return chromium::run(config, engine, adopts),
            Err(problem) if !config.scratch => {
                return Ok(crate::adopt::refuse_without_engine(
                    &problem.to_string(),
                    config.background,
                ));
            }
            Err(problem) => {
                log::warn!("Chromium isn't available, so the UI runs on the mock engine: {problem}")
            }
        }
    }
    let (engine, real) = standalone_engine(&config);
    if !real && !config.scratch {
        return Ok(crate::adopt::refuse_without_engine(
            "only a scratch folder runs on the mock engine",
            config.background,
        ));
    }
    let adoption = match crate::adopt::decide(&config.data_dir, adopts) {
        crate::adopt::Prepared::Needed(adoption) if real => Some(adoption),
        _ => None,
    };
    run_standalone(config, engine, adoption)
}

pub fn take_adoption(
    adoption: crate::adopt::Adoption,
    config: &LaunchConfig,
) -> Result<(), crate::adopt::Refusal> {
    if let Some(adopted) = crate::adopt::take_for_start(adoption, config)? {
        log::info!(
            "kept {} React Native documents in {}{}",
            adopted.files,
            adopted.backup.display(),
            if adopted.reused {
                " (a copy an interrupted start had made, unchanged since)"
            } else {
                ""
            }
        );
    }
    Ok(())
}

#[allow(clippy::arc_with_non_send_sync)]
fn standalone_engine(config: &LaunchConfig) -> (Arc<dyn BrowserEngine>, bool) {
    if config.engine == EngineChoice::Auto && !cfg!(target_os = "macos") {
        log::warn!(
            "on Linux and Windows the engine loads this app as a library; the ardia binary runs only on the mock engine"
        );
    }
    (Arc::new(MockBrowserEngine::started()), false)
}

pub type Owned = Box<dyn FnOnce() -> Vec<Box<dyn std::any::Any>>>;

pub struct HostedBoot {
    pub coordinator: Arc<AppCoordinator>,
    pub once_owned: Owned,
}

pub fn hosted_coordinator(
    config: &LaunchConfig,
    engine: Arc<dyn BrowserEngine>,
    hosts_native_windows: bool,
    reserved: Vec<ardia_engine::KeyChord>,
) -> anyhow::Result<HostedBoot> {
    let (store, onboarding, owner_writes) = open_store(config)?;
    let coordinator = AppCoordinator::new(
        store,
        engine.clone(),
        CoordinatorConfig {
            hosts_native_windows,
            background: config.background,
            onboarding,
            data_dir: Some(config.data_dir.clone()),
            scratch: config.scratch,
            data_dir_from_env: config.data_dir_from_env,
            force_low_power: config.overrides.force_low_power,
            favicon_dir: Some(config.data_dir.join("Favicons")),
            delays_new_tab_pages: true,
            reads_config_at_launch: true,
            force_release_notes: config.overrides.force_release_notes,
            safe_mode: config.startup.safe_mode,
            ..CoordinatorConfig::default()
        },
    );
    engine.set_policy(Arc::new(AppPolicy::new(coordinator.weak(), reserved)));
    ardia_telemetry::counts::add("launch_command_line_links", config.open_urls.len() as u64);
    coordinator.take_launch(&config.switches, config.open_urls.clone());
    let once_owned: Owned = {
        let coordinator = coordinator.clone();
        let config = config.clone();
        Box::new(move || {
            let store = coordinator.store().clone();
            crate::telemetry::start(
                &config.data_dir,
                config.scratch,
                owner_writes.has_saved_session,
            );
            let kept: Vec<Box<dyn std::any::Any>> = vec![
                Box::new(crate::telemetry::watch_store(&store)),
                Box::new(crate::telemetry_snapshot::start(&store, &config.data_dir)),
            ];
            note_session_counts(&store);
            crate::telemetry::started(&coordinator);
            #[cfg(target_os = "macos")]
            crate::gpu_access::start(&coordinator, &config);
            crate::auto_clean_up::start(&coordinator);
            owner_writes.run(&coordinator);
            coordinator.start_plugins(&config.data_dir, config.scratch);
            coordinator.start_user_scripts(&config.data_dir);
            start_ipc(&config, &coordinator);
            kept
        })
    };
    Ok(HostedBoot {
        coordinator,
        once_owned,
    })
}

fn run_standalone(
    config: LaunchConfig,
    engine: Arc<dyn BrowserEngine>,
    adoption: Option<crate::adopt::Adoption>,
) -> anyhow::Result<i32> {
    #[cfg(target_os = "macos")]
    if config.background {
        ardia_engine::macos::platform::install_background_guard()?;
    }
    if !engine.is_started() {
        crate::content_blocker::migrate_legacy_storage(&config.chromium_data_dir());
        engine.run_with_args(&config.launch_options().to_args())?;
    }
    if let Some(adoption) = adoption
        && let Err(refusal) = take_adoption(adoption, &config)
    {
        return Ok(crate::adopt::refuse_without_backup(&refusal));
    }
    crate::telemetry_events::mark_engine_started();
    let (store, onboarding, owner_writes) = open_store(&config)?;
    crate::telemetry::start(
        &config.data_dir,
        config.scratch,
        owner_writes.has_saved_session,
    );
    let _usage = crate::telemetry::watch_store(&store);
    let _snapshot = crate::telemetry_snapshot::start(&store, &config.data_dir);
    note_session_counts(&store);
    let coordinator = AppCoordinator::new(
        store,
        engine.clone(),
        CoordinatorConfig {
            hosts_native_windows: false,
            background: config.background,
            onboarding,
            data_dir: Some(config.data_dir.clone()),
            scratch: config.scratch,
            data_dir_from_env: config.data_dir_from_env,
            force_low_power: config.overrides.force_low_power,
            favicon_dir: Some(config.data_dir.join("Favicons")),
            delays_new_tab_pages: true,
            reads_config_at_launch: true,
            force_release_notes: config.overrides.force_release_notes,
            safe_mode: config.startup.safe_mode,
            ..CoordinatorConfig::default()
        },
    );
    owner_writes.run(&coordinator);
    engine.set_policy(Arc::new(AppPolicy::new(coordinator.weak(), Vec::new())));
    crate::telemetry::started(&coordinator);
    crate::auto_clean_up::start(&coordinator);
    ardia_telemetry::counts::add("launch_command_line_links", config.open_urls.len() as u64);
    coordinator.queue_urls(config.open_urls.clone());
    coordinator.start_plugins(&config.data_dir, config.scratch);
    coordinator.start_user_scripts(&config.data_dir);
    start_ipc(&config, &coordinator);
    let (sender, wakes) = unbounded();
    coordinator.set_waker(move || {
        let _ = sender.unbounded_send(());
    });
    let app = gpui_platform::application();
    {
        let coordinator = coordinator.clone();
        app.on_reopen(move |cx| coordinator.reopen(cx));
    }
    {
        let coordinator = coordinator.clone();
        app.on_open_urls(move |urls| {
            crate::link_activation::link_arrived(&urls);
            crate::link_sources::remember(&urls, &crate::link_sources::current_sender());
            coordinator.queue_urls(urls)
        });
    }
    let shell_coordinator = coordinator.clone();
    app.run(move |cx| shell::install(cx, shell_coordinator, wakes, ShellMode::Standalone));
    coordinator.begin_shutdown();
    crate::webkit::page::close_main_pump();
    crate::telemetry::quit();
    crate::profiling::stop();
    coordinator.flush();
    coordinator.stop_control_socket();
    Ok(0)
}

#[cfg(target_os = "macos")]
mod main_queue {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[repr(C)]
    pub struct DispatchQueue {
        _opaque: [u8; 0],
    }

    unsafe extern "C" {
        static _dispatch_main_q: DispatchQueue;
        fn dispatch_async_f(
            queue: *const DispatchQueue,
            context: *mut c_void,
            work: extern "C" fn(*mut c_void),
        );
    }

    static SCHEDULED: AtomicBool = AtomicBool::new(false);

    pub fn schedule(work: extern "C" fn(*mut c_void)) {
        if !SCHEDULED.swap(true, Ordering::AcqRel) {
            unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), work) };
        }
    }

    pub fn ran() {
        SCHEDULED.store(false, Ordering::Release);
    }
}

#[cfg(target_os = "macos")]
mod chromium {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use ardia_engine::macos::menu::MenuContext;
    use ardia_engine::macos::{MacEngine, install_hosted_window_hooks, platform};
    use ardia_engine::{BrowserEngine, EngineResult};
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};

    use super::{HostedBoot, Owned, main_queue};
    use crate::adopt::holds_engine_lock;
    use crate::cli::LaunchConfig;
    use crate::coordinator::AppCoordinator;
    use crate::hosted_input::GpuiInputRoutes;
    use crate::menu_bridge::native;
    use crate::policy::reserved_chords;
    use crate::shell::{self, ShellMode};

    struct Boot {
        coordinator: Arc<AppCoordinator>,
        wakes: Option<UnboundedReceiver<()>>,
        app: Option<gpui::ApplicationHandle>,
        booted: Arc<AtomicBool>,
        once_owned: Option<Owned>,
        kept: Vec<Box<dyn std::any::Any>>,
    }

    thread_local! {
        static BOOT: RefCell<Option<Boot>> = const { RefCell::new(None) };
    }

    impl Boot {
        fn tick(&mut self) {
            if self.app.is_some() {
                return;
            }
            let started = self
                .coordinator
                .engine()
                .is_some_and(|engine| engine.is_started());
            if !started {
                self.coordinator.pump();
                return;
            }
            crate::telemetry_events::mark_engine_started();
            let Some(wakes) = self.wakes.take() else {
                return;
            };
            if let Some(owned) = self.once_owned.take() {
                self.kept = owned();
            }
            self.booted.store(true, Ordering::Release);
            let coordinator = self.coordinator.clone();
            let app = gpui_platform::attached_macos_application()
                .run_embedded(move |cx| shell::install(cx, coordinator, wakes, ShellMode::Hosted));
            self.app = Some(app);
        }
    }

    extern "C" fn boot_tick(_: *mut c_void) {
        main_queue::ran();
        let ran = BOOT.with(|slot| match slot.try_borrow_mut() {
            Ok(mut slot) => {
                if let Some(boot) = slot.as_mut() {
                    boot.tick();
                }
                true
            }
            Err(_) => false,
        });
        if !ran {
            main_queue::schedule(boot_tick);
        }
    }

    pub fn load() -> EngineResult<Arc<MacEngine>> {
        unsafe { MacEngine::load() }.map(Arc::new)
    }

    enum Acquired {
        Waiting,
        Owned(Arc<AppCoordinator>, Arc<AtomicBool>),
        Foreign(String),
        Refused(crate::adopt::Refusal),
        Failed(anyhow::Error),
    }

    fn drain_hosted(coordinator: &Arc<AppCoordinator>, session_ending: bool) {
        super::shut_down_or_exit(coordinator, super::drain_budget(session_ending));
        BOOT.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut()
                && let Some(boot) = slot.as_mut()
            {
                boot.kept.clear();
            }
        });
        log::info!(
            "the {} the profile writers are drained",
            if session_ending {
                "session is ending:"
            } else {
                "engine is shutting down:"
            }
        );
    }

    pub const PROFILE_REFUSED_EXIT: i32 = 4;

    fn own_profile(
        config: &LaunchConfig,
        engine: &Arc<MacEngine>,
    ) -> anyhow::Result<(Arc<AppCoordinator>, Arc<AtomicBool>)> {
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let reserved = reserved_chords(&native::menu_bar(&MenuContext::default()));
        let HostedBoot {
            coordinator,
            once_owned,
        } = super::hosted_coordinator(config, shared, true, reserved)?;
        let (sender, wakes) = unbounded();
        let booted = Arc::new(AtomicBool::new(false));
        BOOT.with_borrow_mut(|slot| {
            *slot = Some(Boot {
                coordinator: coordinator.clone(),
                wakes: Some(wakes),
                app: None,
                booted: booted.clone(),
                once_owned: Some(once_owned),
                kept: Vec::new(),
            })
        });
        {
            let booted = booted.clone();
            coordinator.set_waker(move || {
                let _ = sender.unbounded_send(());
                if !booted.load(Ordering::Acquire) {
                    main_queue::schedule(boot_tick);
                }
            });
        }
        Ok((coordinator, booted))
    }

    pub fn run(config: LaunchConfig, engine: Arc<MacEngine>, adopts: bool) -> anyhow::Result<i32> {
        log::info!("Chromium from {}", engine.framework_path().display());
        if !engine.reports_profile_acquisition() {
            return Ok(crate::adopt::refuse_without_engine(
                "its engine can't say when it holds the profile: it is older than this app",
                config.background,
            ));
        }
        crate::symbols::register_icon_symbols();
        ardia_ui::primitives::haptics::install_performer(crate::profile_sync::haptic_alignment);
        crate::window_frames::use_defaults_dir(config.scratch.then_some(config.data_dir.as_path()));
        let hooks = install_hosted_window_hooks(GpuiInputRoutes)?;
        platform::install_app_events(true, true)?;
        crate::adopt::wait_for_test_gate(&config);
        let acquired = std::rc::Rc::new(RefCell::new(Acquired::Waiting));
        {
            let acquired = acquired.clone();
            let config = config.clone();
            let engine_for_profile = engine.clone();
            engine.on_profile_acquired(move |user_data_dir| {
                if let Err(problem) = holds_engine_lock(&config.data_dir, user_data_dir) {
                    *acquired.borrow_mut() = Acquired::Foreign(problem);
                    return PROFILE_REFUSED_EXIT;
                }
                log::info!("the engine holds the profile");
                if let crate::adopt::Prepared::Needed(adoption) =
                    crate::adopt::decide(&config.data_dir, adopts)
                    && let Err(refusal) = super::take_adoption(adoption, &config)
                {
                    *acquired.borrow_mut() = Acquired::Refused(refusal);
                    return PROFILE_REFUSED_EXIT;
                }
                match own_profile(&config, &engine_for_profile) {
                    Ok((coordinator, booted)) => {
                        crate::native_messaging::sync_at_launch(user_data_dir);
                        crate::content_blocker::migrate_legacy_storage(user_data_dir);
                        let drained = coordinator.clone();
                        engine_for_profile.on_shutdown_will_begin(|session_ending| {
                            super::arm_shutdown_watchdog(super::drain_budget(session_ending));
                        });
                        engine_for_profile.on_will_shut_down(move |session_ending| {
                            drain_hosted(&drained, session_ending);
                        });
                        *acquired.borrow_mut() = Acquired::Owned(coordinator, booted);
                        0
                    }
                    Err(problem) => {
                        *acquired.borrow_mut() = Acquired::Failed(problem);
                        PROFILE_REFUSED_EXIT
                    }
                }
            });
        }
        gpui_platform::prewarm_metal();
        crate::launch_journey::mark_chromium();
        let exit = engine.launch(&crate::middle_click_autoscroll::launch_options(&config));
        let outcome = std::mem::replace(&mut *acquired.borrow_mut(), Acquired::Waiting);
        let (coordinator, booted) = match outcome {
            Acquired::Owned(coordinator, booted) => (coordinator, booted),
            Acquired::Waiting => {
                log::warn!(
                    "the engine never held the profile (it handed the launch to the app that holds it, or failed); quitting without reading or writing it"
                );
                ardia_telemetry::counts::add(crate::adopt::BESIDE_REFUSALS, 1);
                drop(hooks);
                return Ok(exit.unwrap_or(0));
            }
            Acquired::Refused(refusal) => {
                drop(hooks);
                return Ok(crate::adopt::refuse_without_backup(&refusal));
            }
            Acquired::Foreign(problem) => {
                drop(hooks);
                return Ok(crate::adopt::refuse_foreign_profile(
                    &problem,
                    config.background,
                ));
            }
            Acquired::Failed(problem) => {
                drop(hooks);
                return Err(problem);
            }
        };
        if !booted.load(Ordering::Acquire) {
            log::warn!("the engine held the profile but never finished starting");
        }
        if !coordinator.store().is_shut_down() {
            log::warn!(
                "the engine exited without telling the app it was shutting down; draining now"
            );
            drain_hosted(&coordinator, false);
        }
        let boot = BOOT.with_borrow_mut(Option::take);
        drop(boot);
        drop(hooks);
        Ok(exit?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use ardia_state::persistence::session::LoadOptions;
    use ardia_state::{Action, BrowserStore, DataDir};

    fn download(id: &str, received: u64) -> Box<ardia_state::downloads::Download> {
        Box::new(
            serde_json::from_value(serde_json::json!({
                "id": id,
                "url": "https://dl.example/file",
                "filename": "file",
                "path": "/tmp/file",
                "state": "finished",
                "received": received,
                "total": received,
            }))
            .unwrap(),
        )
    }

    #[test]
    fn each_download_history_write_is_counted_with_the_kilobytes_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).expect("a store");
        let store = Arc::new(store);
        let take = super::download_history_counts(&store);
        store
            .dispatch(Action::UpsertDownload {
                download: download("a", 1),
            })
            .unwrap();
        assert!(store.flush(Duration::from_secs(5)));
        store
            .dispatch(Action::UpsertDownload {
                download: download("b", 2),
            })
            .unwrap();
        assert!(store.flush(Duration::from_secs(5)));
        let written = std::fs::metadata(dir.path().join("downloads.json"))
            .unwrap()
            .len();
        let fields = take();
        assert_eq!(fields["download_history_writes"], 2);
        let kb = fields["download_history_kb_written"].as_u64().unwrap();
        assert!(
            kb * 1024 <= 2 * written + 512,
            "{kb} KB for {written} bytes"
        );
        let again = take();
        assert_eq!(again["download_history_writes"], 0);
        assert_eq!(again["download_history_kb_written"], 0);
    }

    #[test]
    fn each_pin_backup_is_counted_with_pins_and_beside_writes() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).expect("a store");
        let store = Arc::new(store);
        let take = super::pin_backup_counts(&store);
        let win = store
            .dispatch(Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: Some("https://pin.example/".into()),
                frame: None,
            })
            .unwrap()
            .window
            .unwrap();
        let tab = store.snapshot().windows[&win].tab_ids[0].clone();
        store
            .dispatch(Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            })
            .unwrap();
        assert!(store.flush(Duration::from_secs(5)));
        store.dispatch(Action::SetPin { tab, pin: None }).unwrap();
        assert!(store.flush(Duration::from_secs(5)));
        let fields = take();
        assert_eq!(fields["session_pin_backups"], 1);
        assert_eq!(fields["session_pins_backed_up"], 1);
        assert_eq!(fields["session_pin_backup_failures"], 0);
        assert_eq!(fields["session_pin_backups_beside"], 0);
        let again = take();
        assert_eq!(again["session_pin_backups"], 0);
        assert_eq!(again["session_pins_backed_up"], 0);
    }
}

#[cfg(test)]
mod launch_session_counts {
    use serde_json::{Value, json};

    fn launch_config(data_dir: &std::path::Path) -> crate::cli::LaunchConfig {
        crate::cli::LaunchConfig {
            program: "ardia".into(),
            data_dir: data_dir.to_path_buf(),
            scratch: true,
            data_dir_from_env: false,
            engine: crate::cli::EngineChoice::Mock,
            background: true,
            startup: crate::cli::StartupOptions {
                onboarding: false,
                ipc: false,
                safe_mode: false,
            },
            overrides: crate::cli::LaunchOverrides {
                force_low_power: false,
                force_release_notes: false,
            },
            engine_flags: crate::cli::EngineFlags {
                allow_audio: false,
                allow_occlusion: false,
                tab_freezing: true,
            },
            remote_debugging_port: None,
            open_urls: Vec::new(),
            switches: Vec::new(),
            framework: None,
            kept_engine_dir: None,
        }
    }

    #[test]
    fn a_native_wayland_start_and_an_x11_fallback_are_counted_once_after_launch() {
        let _client = crate::telemetry::test_client::start(true);
        let on = ardia_telemetry::consent_now();
        let field = |counts: &serde_json::Map<String, Value>, name: &str| {
            counts.get(name).and_then(Value::as_u64)
        };
        super::note_linux_wayland_launch(true, false);
        super::note_launch_session_counts();
        let counts = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(field(&counts, "linux_wayland_native_started"), Some(1));
        assert_eq!(field(&counts, "linux_wayland_fallback_x11"), None);
        super::note_linux_wayland_launch(false, true);
        super::note_launch_session_counts();
        let counts = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(field(&counts, "linux_wayland_native_started"), None);
        assert_eq!(field(&counts, "linux_wayland_fallback_x11"), Some(1));
        super::note_linux_wayland_launch(false, false);
        super::note_launch_session_counts();
        let counts = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(field(&counts, "linux_wayland_native_started"), None);
        assert_eq!(field(&counts, "linux_wayland_fallback_x11"), None);
    }

    #[test]
    fn a_window_saved_against_auto_hide_tabs_is_counted_once_after_launch() {
        let _client = crate::telemetry::test_client::start(true);
        let dir = tempfile::tempdir().expect("dir");
        let mut doc: Value = serde_json::from_str(include_str!(
            "../../ardia-state/tests/fixtures/session-v11.json"
        ))
        .expect("the fixture is JSON");
        doc["settings"]["autoHideTabs"] = json!(true);
        doc["windows"][0]["sidebarOpen"] = json!(true);
        std::fs::write(
            dir.path().join(ardia_state::persistence::session::SESSION),
            doc.to_string(),
        )
        .expect("session");
        let (store, _, _) = super::open_store(&launch_config(dir.path())).expect("store");
        super::note_launch_session_counts();
        let on = ardia_telemetry::consent_now();
        let counts = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(
            counts
                .get("windows_realigned_to_auto_hide_tabs")
                .and_then(Value::as_u64),
            Some(1)
        );
        super::note_launch_session_counts();
        let again = ardia_telemetry::counts::take(on.as_ref());
        assert_eq!(again.get("windows_realigned_to_auto_hide_tabs"), None);
        drop(store);
    }
}
