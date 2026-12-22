use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use ardia_engine::{
    BrowserEngine, EngineBackend, EngineProfileId, EngineTabId, EngineWindowId, NativeView,
    NativeWindow, Rect,
};
use ardia_state::{BrowserStore, Interest, TabId, Topics, WindowId};
use ardia_ui::UtilityWindowKind;
use ardia_ui::host_data::HostSignal;
use parking_lot::Mutex;

use crate::events_pump::EngineFeed;
use crate::links::Batch;
use crate::main_thread::MainThread;
use crate::maps::ProfileOwner;

mod bridge;
mod closing;
#[cfg(any(unix, windows))]
mod control_socket;
#[cfg(not(any(unix, windows)))]
#[path = "coordinator/no_control_socket.rs"]
mod control_socket;
mod dispatch;
mod effects;
mod home;
mod host_commands;
mod launch;
mod links;
mod new_tab;
mod profile_waits;
use crate::platform::coordinator_platform as platform;
mod pump;
mod queued_records;
pub(crate) mod quit;
mod spare_renderer;
mod top_app;
mod ui_host;
mod window_host;

pub use bridge::*;
pub use closing::ClosingPages;
pub use dispatch::action_name;
pub use effects::{HostedWindow, Presentation, ShellEffect};
pub(crate) use home::{HomeDocument, HomeOverNewTab, ReloadOnBind, TabHomeState};
pub use pump::PumpReport;

pub type LocalTask = Pin<Box<dyn Future<Output = ()>>>;
pub type Spawner = Box<dyn Fn(LocalTask)>;
pub type Waker = Arc<dyn Fn() + Send + Sync>;
pub type Job = Box<dyn FnOnce(&AppCoordinator) + Send>;

pub const PAGE_DRAW_STATE_SCRIPT: &str = r#"post("result", JSON.stringify([innerWidth * devicePixelRatio, innerHeight * devicePixelRatio, !!document.fullscreenElement]))"#;

#[derive(Clone, Debug, PartialEq)]
pub struct CoordinatorConfig {
    pub hosts_native_windows: bool,
    pub background: bool,
    pub onboarding: bool,
    pub default_frame: Rect,
    pub data_dir: Option<std::path::PathBuf>,
    pub scratch: bool,
    pub data_dir_from_env: bool,
    pub crash_profile: Option<PathBuf>,
    pub force_low_power: bool,
    pub favicon_dir: Option<PathBuf>,
    pub delays_new_tab_pages: bool,
    pub reads_config_at_launch: bool,
    pub dev_build: bool,
    pub force_release_notes: bool,
    pub release_notes_launch: Option<ardia_state::ntp_extras::InspectedReleaseNotes>,
    pub release_notes_page: Option<String>,
    pub app_version: Option<String>,
    pub safe_mode: bool,
    pub relaunch_flags: crate::relaunch::RelaunchFlags,
    pub launch_window: Option<crate::launch_open::LaunchWindow>,
}

impl Default for CoordinatorConfig {
    fn default() -> Self {
        Self {
            hosts_native_windows: false,
            background: false,
            onboarding: false,
            default_frame: Rect::new(0.0, 0.0, 1360.0, 860.0),
            data_dir: None,
            scratch: false,
            data_dir_from_env: false,
            crash_profile: None,
            force_low_power: false,
            favicon_dir: None,
            delays_new_tab_pages: false,
            reads_config_at_launch: false,
            dev_build: crate::cli::is_dev_build(),
            force_release_notes: false,
            release_notes_launch: None,
            release_notes_page: None,
            app_version: None,
            safe_mode: false,
            relaunch_flags: Default::default(),
            launch_window: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuitAttempt {
    pub id: u64,
    pub from_system: bool,
    pub from_app: bool,
    pub downloads_confirmed: bool,
    pub handed_to_engine: bool,
    pub update_hold_until: Option<std::time::Instant>,
    pub relaunch: bool,
}

#[derive(Clone, Debug)]
struct DownloadQuitHold {
    chosen: bool,
    asked: Option<ardia_engine::EngineEvent>,
    until: std::time::Instant,
}

pub(crate) struct EngineSide {
    pub(crate) engine: Arc<dyn BrowserEngine>,
    pub(crate) hosted: HashMap<EngineWindowId, (NativeWindow, NativeView)>,
    pub(crate) views: HashMap<EngineTabId, NativeView>,
    pub(crate) devtools: HashMap<EngineTabId, NativeView>,
    spawner: Option<Spawner>,
    parked: Vec<LocalTask>,
}

pub const PLUGIN_START_MS: &str = "plugin_start_ms";

pub const QUITS_HELD_FOR_REJECTED_UPDATE: &str = "quits_held_for_rejected_update";
pub const QUIT_HOLDS_FOR_UPDATES_TIMED_OUT: &str = "quit_holds_for_rejected_update_timed_out";

pub struct AppCoordinator {
    me: Weak<AppCoordinator>,
    pub(crate) store: Arc<BrowserStore>,
    backend: EngineBackend,
    pub(crate) config: CoordinatorConfig,
    pub(crate) background_executor: OnceLock<gpui::BackgroundExecutor>,
    pub(crate) auto_clean_up: OnceLock<crate::auto_clean_up::AutoCleanUp>,
    pub(crate) web_notifier: OnceLock<Arc<dyn crate::notifications::Notifier>>,
    pub(crate) side: MainThread<RefCell<EngineSide>>,
    pub(crate) bridge: ardia_profile::strict::Mutex<Bridge>,
    pub(crate) engine_windows: crate::maps::RightIndex<WindowId, EngineWindowId>,
    pub(crate) engine_tabs: crate::maps::RightIndex<ardia_state::TabId, ardia_engine::EngineTabId>,
    pub(crate) engine_profiles: crate::maps::ProfileReader,
    pub(crate) escape_facts: crate::maps::SharedMap<WindowId, bridge::EscapeFacts>,
    pub(crate) focused_link_frames: crate::maps::SharedMap<ardia_state::TabId, String>,
    pub(crate) closing_engine_windows:
        crate::maps::SharedMap<EngineWindowId, crate::counted::Token>,
    pub(crate) linux_page_holds: Mutex<crate::linux_page_keys::PageHolds>,
    pub(crate) capture_possible: AtomicBool,
    pub(crate) platform: platform::State,
    effects: Mutex<Vec<ShellEffect>>,
    pub(crate) key_history: Mutex<crate::undo_reopen::KeyHistory>,
    jobs: Mutex<VecDeque<Job>>,
    pub(crate) feed: Arc<EngineFeed>,
    waker: Mutex<Option<Waker>>,
    touched: Mutex<HashMap<WindowId, bool>>,
    spare_renderer_due: Mutex<Option<EngineProfileId>>,
    pub(crate) launch_spare_after_present: Mutex<Option<WindowId>>,
    dirty: AtomicBool,
    pub(crate) cli_active_tab_owed: Mutex<Option<crate::cli_active_tab::PendingActiveTab>>,
    pub(crate) app_icon_stale: AtomicBool,
    menu_revision: AtomicU64,
    pub(crate) reconcile_runs: AtomicU64,
    pub(crate) windows_waiting_to_show: AtomicBool,
    pub(crate) held_windows: crate::held_windows::HeldWindows,
    pub(crate) closed_window_owed: AtomicBool,
    launch_tail: Mutex<Vec<crate::counted::Counted<Job>>>,
    pub(crate) shows_windows_before_tabs: AtomicBool,
    pub(crate) first_window_tabs_shown: AtomicBool,
    pub(crate) first_window_hold_since: Mutex<Option<std::time::Instant>>,
    pub(crate) shutting_down: Arc<AtomicBool>,
    pub(crate) quit_attempt: Mutex<Option<QuitAttempt>>,
    download_quit_holds: Mutex<HashMap<u64, DownloadQuitHold>>,
    pub(crate) system_quit: Mutex<crate::system_quit::SystemQuit>,
    quit_cancels_applied: AtomicU64,
    pub(crate) events_ahead: Mutex<VecDeque<ardia_engine::EngineEvent>>,
    pub(crate) started: AtomicBool,
    pub(crate) launch_actions_ran: AtomicBool,
    pub(crate) launch_window_up: AtomicBool,
    pub(crate) launch_config_pending: AtomicBool,
    release_notes_launch:
        Mutex<Option<crate::counted::Counted<ardia_state::ntp_extras::InspectedReleaseNotes>>>,
    pending_urls: Mutex<Vec<crate::counted::Counted<(String, Batch)>>>,
    link_batches: Mutex<crate::links::LinkBatches>,
    pub(crate) queued_records: queued_records::QueuedRecords,
    next_link_batch: std::sync::atomic::AtomicU64,
    pub(crate) gone_views: MainThread<RefCell<Vec<ardia_engine::NativeViewHandle>>>,
    platform_focus: Mutex<Option<WindowId>>,
    pub(crate) front_windows: Mutex<crate::front_window::FrontWindows<gpui::WindowId>>,
    platform_focus_waiters: Mutex<Vec<futures::channel::oneshot::Sender<()>>>,
    pub(crate) key_utility: Mutex<Option<UtilityWindowKind>>,
    store_subscription: Mutex<Option<ardia_state::Subscription>>,
    pub(crate) signal: HostSignal,
    pub(crate) icon_disk: Option<crate::favicons::DiskCache>,
    pub(crate) plugins_v3: Mutex<Option<Arc<crate::plugins::v3::Manager>>>,
    theme_bell: Arc<crate::plugins::v3::ThemeBell>,
    pub(crate) plugin_ui: Arc<crate::plugins::v3::ui::ChannelSink>,
    pub(crate) user_scripts: Mutex<Option<Arc<crate::user_scripts::UserScripts>>>,
    pub(crate) control_gate: Arc<crate::control_doorbell::ControlGate>,
    control_socket: control_socket::ControlSocket,
    pub(crate) file_arms: Arc<crate::file_arms::FileArms>,
    pub(crate) retiring_owner: u64,
    pub(crate) suggest_pacer: Arc<Mutex<ardia_state::omnibox::suggest_pace::SuggestPacer>>,
}

impl Drop for AppCoordinator {
    fn drop(&mut self) {
        crate::webkit::swap::drain_swaps(self.retiring_owner);
        crate::webkit::retiring::drain_owner(self.retiring_owner, self.side.owner());
    }
}

impl std::fmt::Debug for AppCoordinator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bridge = self.bridge.lock();
        f.debug_struct("AppCoordinator")
            .field("backend", &self.backend)
            .field("windows", &bridge.windows.len())
            .field("tabs", &bridge.tabs.len())
            .finish()
    }
}

impl AppCoordinator {
    pub fn new(
        store: Arc<BrowserStore>,
        engine: Arc<dyn BrowserEngine>,
        config: CoordinatorConfig,
    ) -> Arc<Self> {
        crate::counted::carry_consent_with_updates(&store);
        let shutting_down = Arc::new(AtomicBool::new(false));
        let feed = EngineFeed::attach(engine.as_ref(), store.clone(), shutting_down.clone());
        let backend = engine.backend();
        let reads_config_at_launch = config.reads_config_at_launch;
        let release_notes_launch = config
            .release_notes_launch
            .clone()
            .map(crate::counted::Counted::new);
        let bridge = Bridge::default();
        let coordinator = Arc::new_cyclic(|me: &Weak<AppCoordinator>| AppCoordinator {
            icon_disk: config.favicon_dir.clone().and_then(|dir| {
                let me = me.clone();
                crate::favicons::DiskCache::start(dir, move |result| {
                    if let Some(coordinator) = me.upgrade() {
                        coordinator.post(move |coordinator| coordinator.disk_icon_result(result));
                    }
                })
            }),
            me: me.clone(),
            held_windows: crate::held_windows::at_launch(config.launch_window, &store.snapshot()),
            closed_window_owed: AtomicBool::new(
                config.launch_window == Some(crate::launch_open::LaunchWindow::Private)
                    && crate::last_window::closed_window_waits(&store.snapshot()),
            ),
            retiring_owner: crate::webkit::retiring::next_owner(),
            suggest_pacer: Arc::default(),
            store,
            backend,
            config,
            background_executor: OnceLock::new(),
            auto_clean_up: OnceLock::new(),
            web_notifier: OnceLock::new(),
            side: MainThread::new(RefCell::new(EngineSide {
                engine,
                hosted: HashMap::new(),
                views: HashMap::new(),
                devtools: HashMap::new(),
                spawner: None,
                parked: Vec::new(),
            })),
            engine_windows: bridge.windows.right_index(),
            engine_tabs: bridge.tabs.right_index(),
            engine_profiles: bridge.profiles.reader(),
            escape_facts: bridge.escape_facts.clone(),
            focused_link_frames: bridge.focused_link_frames.clone(),
            closing_engine_windows: bridge.closing_windows.clone(),
            bridge: ardia_profile::strict::Mutex::new(bridge),
            linux_page_holds: Mutex::default(),
            capture_possible: AtomicBool::new(false),
            platform: platform::State::default(),
            effects: Mutex::new(Vec::new()),
            key_history: Mutex::default(),
            jobs: Mutex::new(VecDeque::new()),
            feed,
            waker: Mutex::new(None),
            touched: Mutex::new(HashMap::new()),
            spare_renderer_due: Mutex::new(None),
            launch_spare_after_present: Mutex::new(None),
            dirty: AtomicBool::new(true),
            cli_active_tab_owed: Mutex::new(None),
            app_icon_stale: AtomicBool::new(false),
            menu_revision: AtomicU64::new(1),
            reconcile_runs: AtomicU64::new(0),
            windows_waiting_to_show: AtomicBool::new(false),
            launch_tail: Mutex::new(Vec::new()),
            shows_windows_before_tabs: AtomicBool::new(false),
            first_window_tabs_shown: AtomicBool::new(false),
            first_window_hold_since: Mutex::new(None),
            shutting_down,
            quit_attempt: Mutex::new(None),
            download_quit_holds: Mutex::new(HashMap::new()),
            system_quit: Mutex::new(crate::system_quit::SystemQuit::default()),
            quit_cancels_applied: AtomicU64::new(0),
            events_ahead: Mutex::new(VecDeque::new()),
            started: AtomicBool::new(false),
            launch_actions_ran: AtomicBool::new(false),
            launch_window_up: AtomicBool::new(false),
            launch_config_pending: AtomicBool::new(reads_config_at_launch),
            release_notes_launch: Mutex::new(release_notes_launch),
            pending_urls: Mutex::new(Vec::new()),
            link_batches: Mutex::new(crate::links::LinkBatches::default()),
            queued_records: Default::default(),
            next_link_batch: std::sync::atomic::AtomicU64::new(1),
            gone_views: MainThread::new(RefCell::default()),
            platform_focus: Mutex::new(None),
            front_windows: Mutex::default(),
            platform_focus_waiters: Mutex::new(Vec::new()),
            key_utility: Mutex::new(None),
            store_subscription: Mutex::new(None),
            signal: HostSignal::new(),
            plugins_v3: Mutex::new(None),
            theme_bell: Arc::default(),
            plugin_ui: Arc::default(),
            user_scripts: Mutex::new(None),
            control_gate: Arc::default(),
            control_socket: Default::default(),
            file_arms: Arc::default(),
        });
        {
            let state = coordinator.store.snapshot();
            let mut bridge = coordinator.bridge.lock();
            for window in state.window_order.iter() {
                if let Some(tab) = state.active_tab(window.as_str()) {
                    bridge.runtime_mut(&tab.id).launch_card = true;
                }
            }
        }
        coordinator.watch_control_writes();
        let weak = Arc::downgrade(&coordinator);
        let subscription =
            coordinator
                .store
                .subscribe(Interest::Topics(Topics::ALL), move |update| {
                    if let Some(coordinator) = weak.upgrade() {
                        coordinator.note_store_update(update);
                    }
                });
        *coordinator.store_subscription.lock() = Some(subscription);
        let weak = Arc::downgrade(&coordinator);
        coordinator.feed.on_ready(move || {
            if let Some(coordinator) = weak.upgrade() {
                coordinator.wake();
            }
        });
        coordinator
    }

    pub fn weak(&self) -> Weak<AppCoordinator> {
        self.me.clone()
    }

    pub fn store(&self) -> &Arc<BrowserStore> {
        &self.store
    }

    pub fn backend(&self) -> EngineBackend {
        self.backend
    }

    pub fn engine_serves_page_views(&self) -> bool {
        matches!(self.backend, EngineBackend::Mac | EngineBackend::Linux)
    }

    pub fn hands_out_page_views(&self) -> bool {
        matches!(
            self.backend,
            EngineBackend::Mac | EngineBackend::Windows | EngineBackend::Linux
        )
    }

    pub fn config(&self) -> &CoordinatorConfig {
        &self.config
    }

    pub(crate) fn note_release_notes_launch(
        &self,
        plan: ardia_state::ntp_extras::InspectedReleaseNotes,
    ) {
        *self.release_notes_launch.lock() = Some(crate::counted::Counted::new(plan));
    }

    pub(crate) fn take_release_notes_launch(
        &self,
    ) -> Option<crate::counted::Counted<ardia_state::ntp_extras::InspectedReleaseNotes>> {
        self.release_notes_launch.lock().take()
    }

    pub fn engine(&self) -> Option<Arc<dyn BrowserEngine>> {
        self.side.get().map(|side| side.borrow().engine.clone())
    }

    pub(crate) fn side(&self) -> Option<&RefCell<EngineSide>> {
        self.side.get()
    }

    pub fn on_main_thread(&self) -> bool {
        self.side.is_owner()
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Acquire)
    }

    pub fn set_clock(&self, reading: impl Fn() -> std::time::Instant + Send + Sync + 'static) {
        self.feed.clock.set(reading);
    }

    pub(crate) fn clock(&self) -> crate::clock::Clock {
        self.feed.clock.clone()
    }

    pub(crate) fn clock_now(&self) -> std::time::Instant {
        self.feed.clock.now()
    }

    pub fn check_control_socket_health(self: &Arc<Self>) {
        if self.is_shutting_down() || self.control_socket_healthy() {
            return;
        }
        let _ = self.ensure_control_socket();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub owner: ProfileOwner,
    pub certain: bool,
}

pub(crate) struct ContainerData {
    pub container: ardia_state::ContainerId,
    pub folder: String,
    pub engine_profile: Option<EngineProfileId>,
    pub tabs: Vec<TabId>,
}

#[cfg(test)]
pub(crate) mod tests;
