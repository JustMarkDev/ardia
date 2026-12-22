use crate::platform::boot as platform;

#[cfg(any(unix, windows))]
mod ipc;
#[cfg(not(any(unix, windows)))]
mod ipc {
    use super::{AppCoordinator, Arc, LaunchConfig};

    pub(super) fn start_ipc(config: &LaunchConfig, _: &Arc<AppCoordinator>) {
        if config.startup.ipc {
            log::warn!("the ardia command's control socket needs Ardia on macOS or Linux for now");
        }
    }
}

#[cfg(windows)]
#[path = "boot/windows.rs"]
mod handoff;
#[cfg(not(windows))]
mod handoff {
    pub(super) fn retry_after_handoff(
        _: &super::LaunchConfig,
        _: i32,
    ) -> std::io::Result<Option<crate::instance::InstanceLock>> {
        Ok(None)
    }
}

mod shutdown;
pub use shutdown::*;

use std::{ffi::OsString, sync::Arc};

use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_state::persistence::{documents, session::SessionSource};
use ardia_state::{BrowserStore, DataDir};

use crate::cli::{self, CliOutcome, LaunchConfig};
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
    platform::configure_prewarm();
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

pub(crate) fn prepare_environment(config: &LaunchConfig) {
    if config.background {
        unsafe { std::env::set_var(cli::BACKGROUND_ENV, "1") };
    }
    if let Some(name) =
        crate::private_pasteboard::name_for_hidden_launch(config.background, std::process::id())
        && !crate::private_pasteboard::isolate(name)
    {
        log::error!("a hidden instance couldn't move its clipboard off the general pasteboard");
        crate::logging::flush();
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
                ardia_platform::scheduling::ThreadRole::Utility.apply();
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
    let (store, report) = {
        let _span = ardia_profile::span(ardia_profile::Span::SessionRestore);
        let config_dir = crate::plugins::folders::config_dir_for(&config.data_dir, config.scratch);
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
    let onboarding = crate::onboarding_launch::wanted_at_boot(
        config.startup.onboarding,
        saved
            .as_ref()
            .map(|doc| crate::onboarding_launch::SavedOnboarding {
                completed: doc.completed(),
                at_intro: doc.step.as_deref().is_none_or(|step| step == "intro"),
            }),
        has_saved_session,
    );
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

static RESTORED_BACKUP_DAYS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);
static WINDOWS_REALIGNED_TO_AUTO_HIDE_TABS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

static LINUX_WAYLAND_LAUNCH: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static NATIVE_WAYLAND_HOST: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

pub fn note_native_wayland_host() {
    NATIVE_WAYLAND_HOST.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn native_wayland_host() -> bool {
    NATIVE_WAYLAND_HOST.load(std::sync::atomic::Ordering::Relaxed)
}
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

fn launch(mut config: LaunchConfig) -> anyhow::Result<i32> {
    let _instance = match crate::instance::claim(&config.data_dir)? {
        crate::instance::Claim::Ours(lock) => lock,
        crate::instance::Claim::Taken { pid } => {
            let exit = crate::instance::hand_off(&mut config, pid);
            let Some(lock) = handoff::retry_after_handoff(&config, exit)? else {
                return Ok(exit);
            };
            lock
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
    platform::launch(config, adopts)
}

pub(crate) fn launch_standalone(config: LaunchConfig, adopts: bool) -> anyhow::Result<i32> {
    let (engine, real) = standalone_engine();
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
fn standalone_engine() -> (Arc<dyn BrowserEngine>, bool) {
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
            crash_profile: config.crash_profile.clone(),
            force_low_power: config.overrides.force_low_power,
            favicon_dir: Some(config.data_dir.join("Favicons")),
            delays_new_tab_pages: true,
            reads_config_at_launch: true,
            force_release_notes: config.overrides.force_release_notes,
            safe_mode: config.startup.safe_mode,
            relaunch_flags: crate::relaunch::RelaunchFlags::from_launch(config),
            launch_window: crate::launch_open::launch_window_switch(&config.switches),
            ..CoordinatorConfig::default()
        },
    );
    engine.set_policy(Arc::new(AppPolicy::new(coordinator.weak(), reserved)));
    ardia_telemetry::counts::add("launch_command_line_links", config.open_urls.len() as u64);
    coordinator.take_launch(&config.switches, config.open_urls.clone());
    let plugins =
        crate::plugins::v3::Launch::preload(&coordinator, &config.data_dir, config.scratch);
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
            if !crate::gpu_access::chosen_at_launch(&config.launch_options().to_args()) {
                let target = crate::relaunch::RelaunchTarget::current(coordinator.config());
                coordinator.bridge.lock().relaunch = target;
                platform::start_gpu_access(&coordinator);
            }
            coordinator.after_first_windows(crate::auto_clean_up::start);
            owner_writes.run(&coordinator);
            coordinator.start_plugins(&config.data_dir, config.scratch, plugins);
            coordinator.start_user_scripts(&config.data_dir);
            ipc::start_ipc(&config, &coordinator);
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
    platform::install_background_guard(&config)?;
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
            relaunch_flags: crate::relaunch::RelaunchFlags::from_launch(&config),
            launch_window: crate::launch_open::launch_window_switch(&config.switches),
            ..CoordinatorConfig::default()
        },
    );
    let plugins =
        crate::plugins::v3::Launch::preload(&coordinator, &config.data_dir, config.scratch);
    owner_writes.run(&coordinator);
    engine.set_policy(Arc::new(AppPolicy::new(coordinator.weak(), Vec::new())));
    crate::telemetry::started(&coordinator);
    crate::auto_clean_up::start(&coordinator);
    ardia_telemetry::counts::add("launch_command_line_links", config.open_urls.len() as u64);
    coordinator.take_launch(&config.switches, config.open_urls.clone());
    coordinator.start_plugins(&config.data_dir, config.scratch, plugins);
    coordinator.start_user_scripts(&config.data_dir);
    ipc::start_ipc(&config, &coordinator);
    let (sender, wakes) = shell::wake_channel();
    coordinator.set_waker(move || {
        let _ = sender.try_send(());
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

    fn engine_tick(received: f64, speed: f64) -> Action {
        let item = ardia_engine::DownloadItem {
            id: "engine-tick".into(),
            url: "https://dl.example/big.zip".into(),
            filename: "big.zip".into(),
            path: "/tmp/big.zip".into(),
            state: "downloading".into(),
            received,
            total: 512.0 * 1024.0 * 1024.0,
            speed,
            start_time: 1000.0,
            ..Default::default()
        };
        Action::UpsertDownload {
            download: Box::new(crate::events_pump::state_download(None, &item)),
        }
    }

    #[test]
    fn engine_progress_ticks_wait_for_the_quit_flush_to_reach_download_history() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) =
            BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).expect("a store");
        let store = Arc::new(store);
        let take = super::download_history_counts(&store);
        store.dispatch(engine_tick(1024.0, 1024.0)).unwrap();
        assert!(store.flush(Duration::from_secs(5)));
        assert_eq!(take()["download_history_writes"], 1);
        for i in 2..=30u32 {
            let received = f64::from(i) * 1024.0 * 1024.0;
            store
                .dispatch(engine_tick(received, 1024.0 + f64::from(i)))
                .unwrap();
            assert!(store.flush(Duration::from_secs(5)));
        }
        assert_eq!(take()["download_history_writes"], 0);
        assert!(store.flush_before_quit(Duration::from_secs(5)));
        assert_eq!(take()["download_history_writes"], 1);
        assert!(store.flush_before_quit(Duration::from_secs(5)));
        assert_eq!(take()["download_history_writes"], 0);
        let saved = std::fs::read_to_string(dir.path().join("downloads.json")).unwrap();
        assert!(
            saved.contains(&format!("{}", 30.0 * 1024.0 * 1024.0)),
            "the quit flush wrote the last tick: {saved}"
        );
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
            named_engine_dir: None,
            kept_engine_dir: None,
            crash_profile: None,
        }
    }

    #[test]
    fn a_hosted_background_launch_keeps_captures_in_the_instance_without_the_env_var() {
        assert_ne!(
            std::env::var(crate::cli::BACKGROUND_ENV).as_deref(),
            Ok("1"),
            "run this test without ARDIA_BACKGROUND=1"
        );
        let dir = tempfile::tempdir().expect("dir");
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let boot = super::hosted_coordinator(&launch_config(dir.path()), engine, false, Vec::new())
            .expect("a hosted coordinator");
        let app = &boot.coordinator;
        assert!(
            app.hidden_instance(),
            "a --background hosted launch is hidden"
        );
        let reaches = crate::capture::desktop_copy_reaches_clipboard(app.hidden_instance(), false);
        assert!(!reaches);
        let _ = app.take_effects();
        let mut png = Vec::new();
        image::ImageEncoder::write_image(
            image::codecs::png::PngEncoder::new(&mut png),
            &[0u8; 4],
            1,
            1,
            image::ExtendedColorType::Rgba8,
        )
        .expect("encoded");
        crate::capture::copy_png_here(app, png, reaches)
            .block()
            .expect("kept in the instance");
        assert!(
            !app.take_effects()
                .iter()
                .any(|effect| matches!(effect, crate::coordinator::ShellEffect::CopyImage(_))),
            "a hidden hosted instance never writes the system clipboard"
        );
        assert!(!crate::screen_capture::may_capture(
            "screen:1:0",
            app.hidden_instance()
        ));
        assert!(!crate::screen_capture::may_capture(
            "window:7:0",
            app.hidden_instance()
        ));
        assert!(crate::screen_capture::may_capture(
            "web-contents-media-stream://1:2",
            app.hidden_instance()
        ));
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
