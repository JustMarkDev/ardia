use std::cell::RefCell;
use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::task::{Context, Poll};

use ardia_engine::{
    AutofillPromptAction, BrowserEngine, CastRoute, DownloadCommand, EngineBackend,
    EngineProfileId, EngineTabId, EngineWindowId, NativeView, NativeWindow, PasswordPromptAction,
    PermissionResult, Rect, Services,
};
use ardia_state::actions::{Action, ActionError, Outcome, PageUpdate};
use ardia_state::tabs::FindState;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserStore, Interest, ProfileId, TabId, Topics, Update, WindowId};
use ardia_theme::IconTheme;
use ardia_ui::host_data::{
    CastPanel, ExtensionItem, ExtensionList, ExtensionPopupView, HostSignal, HostTopics,
    ImportProgress, SyncStatus,
};
use ardia_ui::{HostCommand, HostTabView, UiHost, UtilityWindowKind};
use gpui::AnyWindowHandle;
use parking_lot::Mutex;

use crate::events_pump::EngineFeed;
use crate::links::{
    AppLinkAction, Batch, LinkPlan, admit_incoming_url, app_link_action, plan_link,
};
use crate::main_thread::MainThread;
use crate::maps::{BiMap, ProfileMap, ProfileOwner};
use crate::prompts::{PromptBook, RequestKind};

mod top_app;

pub type LocalTask = Pin<Box<dyn Future<Output = ()>>>;
pub type Spawner = Box<dyn Fn(LocalTask)>;
pub type Waker = Arc<dyn Fn() + Send + Sync>;
pub type Job = Box<dyn FnOnce(&AppCoordinator) + Send>;

const MAX_PUMP_ROUNDS: usize = 16;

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

static QUIT_ATTEMPTS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn quit_question_tag(attempt: u64) -> String {
    format!("quit-question-{attempt}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostedWindow {
    pub window: usize,
    pub view: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShellEffect {
    OpenBrowserWindow {
        window: WindowId,
        kind: WindowKind,
        host: Option<HostedWindow>,
    },
    CloseWindow {
        window: WindowId,
    },
    FocusWindow {
        window: WindowId,
    },
    DockReopened,
    ActivateNotification {
        window: WindowId,
        token: Option<String>,
    },
    OpenUtility(UtilityWindowKind),
    OpenOnboardingPicker,
    UtilityCommand {
        kind: UtilityWindowKind,
        command: String,
    },
    OpenSettings(Option<ardia_ui::settings::SettingsDestination>),
    #[cfg(not(target_os = "macos"))]
    ChooseSyncFolder {
        id: uuid::Uuid,
        prompt: &'static str,
    },
    OpenPluginSettings(String),
    #[cfg(target_os = "linux")]
    UpdateNotice(
        crate::linux_update_kind::UpdateNotice,
        crate::counted::Carried,
    ),
    ConfirmCloseWithDownloads {
        window: Option<WindowId>,
        request: u64,
        count: u32,
        quitting: bool,
    },
    ConfirmQuitWithDownloads {
        count: u32,
        attempt: u64,
    },
    DismissQuitQuestion {
        attempt: u64,
    },
    PluginPageMenu(TabId),
    InstallMenu,
    Copy(String),
    Quit,
    WindowsRanOut,
    SyntheticInput {
        window: WindowId,
        steps: Vec<crate::synthetic_input::Step>,
    },
    RunCommand {
        window: WindowId,
        window_number: Option<isize>,
        command: String,
        mouse_flags: Option<u64>,
    },
    RunPageShortcut {
        window: WindowId,
        command: String,
        hold: u64,
    },
    AskControlPeer {
        question: crate::control_doorbell::Question,
        window: Option<WindowId>,
    },
    DismissControlPeer {
        ask: u64,
    },
    Confirm(crate::webkit::tabs::ConfirmRequest),
    ChoosePath {
        id: u64,
        request: crate::path_picker::PathRequest,
    },
    SystemContrast(bool),
    SystemReduceMotion(bool),
    #[cfg(not(target_os = "macos"))]
    ApplyAppIcon,
    ScreenLocked,
    ToggleKeepOnTop {
        window: WindowId,
    },
    ShowAbout,
    MinimizeAll,
    ArrangeInFront,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    Activate,
    ShowInactive,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PumpReport {
    pub events: usize,
    pub jobs: usize,
    pub rounds: usize,
    pub refresh: Vec<WindowId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Applied {
    pub muted: bool,
    pub zoom: f64,
    pub pinned: bool,
    pub asleep: bool,
    pub contents_background: Option<ardia_engine::Rgba>,
}

impl Default for Applied {
    fn default() -> Self {
        Self {
            muted: false,
            zoom: 1.0,
            pinned: false,
            asleep: false,
            contents_background: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSwitchTicket {
    pub tab: TabId,
    pub generation: u64,
    pub released: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaveState {
    Asking,
    Prompting,
    Confirmed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncRefreshState {
    #[default]
    Idle,
    Running {
        queued: bool,
    },
}

pub struct RecordedVisit {
    pub url: String,
    pub page: String,
    pub title: String,
    pub favicon: Option<String>,
    pub superseded: bool,
    pub recorded_seq: u64,
    pub last_meta_at: Option<std::time::Instant>,
    pub deferred: Option<DeferredVisitUpdate>,
    pub timer_gen: Option<u64>,
}

pub struct DeferredVisitUpdate {
    pub profile: ProfileId,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBinding {
    pub window: WindowId,
    pub profile: Option<(EngineProfileId, Option<u64>)>,
    pub container: Option<ardia_state::ContainerId>,
}

impl TabBinding {
    pub fn engine_profile(&self) -> Option<EngineProfileId> {
        self.profile.map(|(id, _)| id)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabIcon {
    pub url: Option<String>,
    pub page: Option<String>,
    pub theme: Option<IconTheme>,
}

#[derive(Default, Debug, PartialEq)]
pub(crate) struct EngineTabState {
    pub applied: Option<Applied>,
    pub pending_restore: Option<u64>,
    pub pending_extension: Option<Box<crate::extensions::PendingExtension>>,
    pub devtools_open: bool,
    pub new_tab: bool,
    pub theme_stale: bool,
}

#[derive(Default)]
pub(crate) struct TabRuntime {
    pub engine: EngineTabState,
    hard_reload_on_bind: bool,
    pub launch_card: bool,
    pub closing: bool,
    pub scrolled_down: bool,
    pub back_to_new_tab: bool,
    pub new_tab_shown: Option<(String, String, Option<String>)>,
    pub action_states: Option<ardia_engine::ExtensionActionStates>,
    pub media_access: Option<ardia_engine::MediaAccess>,
    pub replace_note: Option<ardia_ui::host::ReplaceNote>,
    link_peek: Option<std::time::Instant>,
}

impl TabRuntime {
    pub(crate) fn has_link_peek(&self) -> bool {
        self.link_peek.is_some()
    }

    pub(crate) fn asleep(&self) -> bool {
        self.engine.applied.is_some_and(|applied| applied.asleep)
    }

    pub(crate) fn capturing(&self) -> bool {
        self.media_access
            .is_some_and(|access| access.camera || access.microphone || access.screen)
    }

    pub(crate) fn applied_mut(&mut self) -> &mut Applied {
        self.engine.applied.get_or_insert_default()
    }
}

impl Bridge {
    pub(crate) fn runtime(&self, tab: &TabId) -> &TabRuntime {
        static EMPTY: std::sync::LazyLock<TabRuntime> =
            std::sync::LazyLock::new(TabRuntime::default);
        self.tab_runtime.get(tab).unwrap_or_else(|| &EMPTY)
    }

    pub(crate) fn runtime_mut(&mut self, tab: &TabId) -> &mut TabRuntime {
        self.tab_runtime.entry(tab.clone()).or_default()
    }

    pub(crate) fn set_link_peek(&mut self, tab: &TabId, at: std::time::Instant) {
        if self.runtime_mut(tab).link_peek.replace(at).is_none() {
            self.link_peek_count += 1;
        }
    }

    pub(crate) fn take_link_peek(&mut self, tab: &TabId) -> Option<std::time::Instant> {
        let at = self.tab_runtime.get_mut(tab)?.link_peek.take()?;
        self.link_peek_count -= 1;
        Some(at)
    }

    pub(crate) fn retain_link_peeks(
        &mut self,
        now: std::time::Instant,
        keep: impl Fn(&TabId) -> bool,
    ) {
        for (tab, runtime) in &mut self.tab_runtime {
            if runtime.link_peek.is_some_and(|at| {
                now.duration_since(at) > crate::link_clicks::BLOCKED_REDIRECT_WINDOW || !keep(tab)
            }) {
                runtime.link_peek = None;
                self.link_peek_count -= 1;
            }
        }
    }

    pub(crate) fn hard_reload_on_bind(&self, tab: &TabId) -> bool {
        self.runtime(tab).hard_reload_on_bind
    }

    pub(crate) fn set_hard_reload_on_bind(&mut self, tab: &TabId, wanted: bool) {
        if wanted {
            self.may_have_hard_reloads = true;
            self.runtime_mut(tab).hard_reload_on_bind = true;
        } else if let Some(runtime) = self.tab_runtime.get_mut(tab) {
            runtime.hard_reload_on_bind = false;
        }
    }

    pub(crate) fn take_theme_stale(&mut self, tab: &TabId) -> bool {
        self.tab_runtime
            .get_mut(tab)
            .is_some_and(|runtime| std::mem::take(&mut runtime.engine.theme_stale))
    }

    pub(crate) fn leave_engine_new_tab(&mut self, tab: &TabId) -> bool {
        self.tab_runtime
            .get_mut(tab)
            .is_some_and(|runtime| std::mem::take(&mut runtime.engine.new_tab))
    }
}

#[derive(Default)]
pub struct Bridge {
    pub linux_page_holds: crate::linux_page_keys::PageHolds,
    pub path_pickers: crate::path_picker::PathPickers,
    pub windows: BiMap<WindowId, EngineWindowId>,
    pub tabs: BiMap<TabId, EngineTabId>,
    pub tab_bindings: HashMap<TabId, TabBinding>,
    pub(crate) tab_runtime: HashMap<TabId, TabRuntime>,
    pub(crate) link_peek_count: usize,
    may_have_hard_reloads: bool,
    pub profiles: ProfileMap,
    pub profile_keys: HashMap<ProfileId, String>,
    pub profile_paths: HashMap<ProfileId, String>,
    pub profile_waits: HashMap<ProfileId, u64>,
    pub next_profile_wait: u64,
    pub profile_generations: HashMap<ProfileId, u64>,
    pub stale_profile_recoveries: HashMap<ProfileId, u32>,
    pub recovering_stale_folders: HashSet<String>,
    pub profile_failures: HashMap<ProfileId, u32>,
    pub next_restore: u64,
    pub placeholders: HashMap<WindowId, TabId>,
    pub(crate) pending_links:
        HashMap<EngineTabId, crate::counted::Counted<crate::events_pump::PendingLink>>,
    pub(crate) stray_rewrites: HashMap<EngineTabId, crate::new_tab_links::StrayRewrite>,
    pub(crate) link_notes: HashMap<EngineTabId, crate::link_clicks::LinkNotes>,
    pub(crate) app_link_tabs: crate::app_link_tabs::AppLinkTabs,
    pub(crate) link_clicks: HashMap<EngineTabId, bool>,
    pub(crate) link_waits: HashSet<EngineTabId>,
    pub(crate) adopting_offers: HashSet<EngineTabId>,
    pub(crate) new_tab_offers: HashSet<EngineTabId>,
    pub(crate) link_keys_applied: Option<(&'static str, &'static str)>,
    pub(crate) adaptive_dark_sent: Option<crate::adaptive_dark::Plan>,
    pub(crate) unbound_commits: crate::control_events::UnboundCommits,
    pub(crate) page_notes: crate::page_notifications::Book,
    pub shown: HashMap<WindowId, Vec<TabId>>,
    pub(crate) page_slots: HashMap<WindowId, Vec<(TabId, Rect)>>,
    pub(crate) page_holes: HashMap<WindowId, Vec<(TabId, ardia_engine::PageHole)>>,
    pub(crate) mounted_viewports: HashMap<WindowId, Vec<TabId>>,
    pub resize_acks: crate::resize_acks::ResizeAcks,
    pub(crate) chrome_recoverable: HashSet<WindowId>,
    pub(crate) page_presses: HashSet<WindowId>,
    pub(crate) pages_to_refocus: HashMap<WindowId, Vec<TabId>>,
    #[cfg(windows)]
    pub(crate) page_inert_wanted: HashSet<WindowId>,
    pub(crate) placed_slots:
        HashMap<WindowId, HashMap<EngineTabId, crate::reconcile::SlotPlacement>>,
    pub(crate) page_slot_retries: HashMap<WindowId, std::time::Instant>,
    pub offscreen: crate::control_ops::offscreen::Offscreen,
    pub(crate) gpu_access: crate::gpu_access::GpuAccess,
    pub(crate) middle_click_autoscroll_kept: Option<bool>,
    pub(crate) windows_installer: Option<(u64, crate::windows_updates::Held)>,
    pub hidden: crate::hidden_windows::HiddenWindows,
    pub confirm_hold: Option<Vec<futures::channel::oneshot::Sender<bool>>>,
    pub control_wait_cap: Option<std::time::Duration>,
    pub engine_active: HashMap<WindowId, EngineTabId>,
    pub deferred_activate: HashMap<WindowId, (EngineWindowId, EngineTabId, TabId, u64)>,
    pub tab_switches: HashMap<WindowId, TabSwitchTicket>,
    pub tab_switch_generation: u64,
    pub strip_follow: crate::strip_follow::StripFollow,
    pub window_profiles: HashMap<WindowId, ProfileId>,
    pub profile_switch_refocus: HashMap<WindowId, (ProfileId, TabId)>,
    pub default_page_zoom: HashMap<(EngineProfileId, u64), u64>,
    pub followed_page_zoom: Option<u64>,
    pub tab_icons: HashMap<TabId, TabIcon>,
    pub recorded_visit_pages: HashMap<TabId, RecordedVisit>,
    pub next_visit_seq: u64,
    pub next_visit_timer_gen: u64,
    pub icons: crate::favicons::IconCache,
    pub artwork: crate::media_artwork::ArtworkCache,
    pub data_icon_themes: crate::favicons::DataIconThemes,
    pub backdrops: crate::backdrop::BackdropCache,
    pub readers: crate::reader::ReaderBook,
    pub open_when_done: HashSet<String>,
    pub(crate) history_loaded: HashMap<ProfileId, crate::history_sync::HistoryLoadState>,
    pub downloads_watched: HashSet<String>,
    pub(crate) downloads_relist_pending: HashMap<String, crate::counted::Counted<()>>,
    pub bookmark_sync: crate::bookmark_engine::BookmarkSync,
    pub sync_engine: Option<Arc<crate::sync_engine::SyncEngine>>,
    pub sync_init: crate::sync_engine::ui_bridge::SyncInit,
    pub shared_folders: Option<Arc<crate::shared_folders::SharedFolders>>,
    pub(crate) page_icons: HashMap<String, Option<crate::page_icons::PageIcon>>,
    pub page_icon_queue: HashMap<ProfileId, Vec<String>>,
    pub file_icons: crate::library_actions::FileIcons,
    pub page_overlays: crate::page_overlays::PageOverlayBook,
    pub settings_data: crate::settings_data::SettingsData,
    pub settings_services: crate::settings_services::SettingsServices,
    pub program_control: crate::program_control::ProgramControlBook,
    pub handoffs: crate::handoff::HandoffBook,
    pub cli_active_tab: crate::cli_active_tab::SentActive,
    pub control_gate: Arc<crate::control_doorbell::ControlGate>,
    pub prompts: PromptBook,
    pub site: crate::site::SiteBook,
    pub translate: crate::translate::TranslateBook,
    pub blocker: crate::content_blocker::BlockerBook,
    pub closing_windows: HashMap<EngineWindowId, crate::counted::Token>,
    pub closing_tabs: HashSet<EngineTabId>,
    pub reparenting_tabs: HashSet<EngineTabId>,
    pub leave_states: HashMap<EngineTabId, LeaveState>,
    pub strays: HashMap<WindowId, EngineTabId>,
    pub gpui: HashMap<WindowId, AnyWindowHandle>,
    pub gpui_requested: HashSet<WindowId>,
    pub cast_routes: Vec<CastRoute>,
    pub extension_lists: HashMap<ProfileId, Vec<(ExtensionItem, bool)>>,
    pub extension_lists_revision: u64,
    pub password_app_asks: crate::password_app_pairing::Asks,
    pub password_app_told: Option<crate::password_app_pairing::ToldState>,
    pub(crate) extension_loads: HashMap<ProfileId, crate::extensions::ExtensionLoad>,
    pub extension_watched: HashSet<ProfileId>,
    pub(crate) extension_install_notices: crate::extensions::ExtensionInstallNotices,
    pub(crate) crx_installs: Arc<AtomicUsize>,
    pub(crate) action_refresh: crate::extensions::ActionRefresh,
    pub toolbar_snapshots: HashMap<WindowId, (Option<TabId>, ExtensionList)>,
    pub snapshots_pending: HashSet<WindowId>,
    pub popups: HashMap<WindowId, crate::extensions::PopupEntry>,
    pub popup_tabs: HashMap<EngineTabId, WindowId>,
    pub engine_made_unshown: HashSet<WindowId>,
    pub side_panels: HashMap<WindowId, crate::extensions::SidePanelEntry>,
    pub pin_dialogs: HashSet<WindowId>,
    pub media: crate::media::MediaState,
    pub share: crate::screen_share::ShareState,
    pub unlocked: crate::import_run::UnlockedKeys,
    pub page_scroll_direction: Option<bool>,
    pub new_tab_pages: crate::new_tab_pages::NewTabPages,
    pub import: Option<ImportProgress>,
    pub import_runs: u64,
    pub import_groups_made: usize,
    pub import_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub import_browsers: Option<Vec<ardia_ui::host_data::ImportBrowser>>,
    pub import_browser_scans: u64,
    pub sync_status: SyncStatus,
    pub sync_refresh: SyncRefreshState,
    pub sync_folder_probe: crate::sync_status::FolderProbe,
    pub cast_screens: HashSet<i32>,
    pub imported_folders: Option<crate::bookmark_merge::ImportedFolders>,
    pub window_failures: HashMap<WindowId, u32>,
    pub unattached: HashMap<WindowId, (u64, ardia_engine::Rect)>,
    pub menu_signature: Option<u64>,
    pub pin_handoffs: crate::pin_handoff::Handoffs,
    pub pin_moves: Vec<futures::channel::oneshot::Sender<()>>,
    pub tab_pictures: crate::tab_pictures::TabPictures,
    pub capture: crate::capture::Captures,
    pub webkit: crate::webkit::tabs::WebKitBook,
    pub lifecycle: crate::tab_lifecycle::LifecycleBook,
    pub typed_redirects: crate::typed_redirects::TypedRedirectWatch,
}

pub(crate) struct EngineSide {
    pub(crate) engine: Arc<dyn BrowserEngine>,
    pub(crate) hosted: HashMap<EngineWindowId, (NativeWindow, NativeView)>,
    pub(crate) views: HashMap<EngineTabId, NativeView>,
    pub(crate) devtools: HashMap<EngineTabId, NativeView>,
    spawner: Option<Spawner>,
    parked: Vec<LocalTask>,
}

#[cfg(target_os = "macos")]
impl Drop for EngineSide {
    fn drop(&mut self) {
        for (_, view) in self.hosted.values() {
            crate::hidden_pages::mac::forget_host(view.handle().as_ptr());
        }
    }
}

pub const PLUGIN_START_MS: &str = "plugin_start_ms";

const UPDATE_HOLD_CHECK: std::time::Duration = std::time::Duration::from_millis(100);
#[cfg(any(unix, windows))]
const CONTROL_SOCKET_RETRY: std::time::Duration = std::time::Duration::from_millis(500);
#[cfg(any(unix, windows))]
const CONTROL_SOCKET_RETRIES: u32 = 20;

#[cfg(any(unix, windows))]
struct ControlSocketSlot {
    path: Option<std::path::PathBuf>,
    data_dir: Option<std::path::PathBuf>,
    server: Option<crate::ipc::socket::ControlServer>,
    problem: Option<String>,
    scope: crate::control_scope::ControlScope,
    epoch: u64,
    retry_scheduled: bool,
    retries: u32,
    retry_token: u64,
    retry_delay: std::time::Duration,
}

#[cfg(any(unix, windows))]
impl ControlSocketSlot {
    fn cancel_retry(&mut self) {
        self.retry_scheduled = false;
        self.retries = 0;
        self.retry_token += 1;
    }
}

#[cfg(any(unix, windows))]
impl Default for ControlSocketSlot {
    fn default() -> Self {
        Self {
            path: None,
            data_dir: None,
            server: None,
            problem: None,
            scope: crate::control_scope::ControlScope::PROCESS,
            epoch: 0,
            retry_scheduled: false,
            retries: 0,
            retry_token: 0,
            retry_delay: CONTROL_SOCKET_RETRY,
        }
    }
}

pub const QUITS_HELD_FOR_REJECTED_UPDATE: &str = "quits_held_for_rejected_update";
pub const QUIT_HOLDS_FOR_UPDATES_TIMED_OUT: &str = "quit_holds_for_rejected_update_timed_out";

#[cfg(not(target_os = "macos"))]
type SyncFolderReply = crate::counted::Counted<std::sync::mpsc::SyncSender<Option<String>>>;

pub struct AppCoordinator {
    me: Weak<AppCoordinator>,
    pub(crate) store: Arc<BrowserStore>,
    backend: EngineBackend,
    pub(crate) config: CoordinatorConfig,
    pub(crate) auto_clean_up: OnceLock<crate::auto_clean_up::AutoCleanUp>,
    pub(crate) web_notifier: OnceLock<Arc<dyn crate::notifications::Notifier>>,
    side: MainThread<RefCell<EngineSide>>,
    pub(crate) bridge: ardia_profile::strict::Mutex<Bridge>,
    #[cfg(not(target_os = "macos"))]
    sync_pickers: Mutex<HashMap<uuid::Uuid, SyncFolderReply>>,
    effects: Mutex<Vec<ShellEffect>>,
    pub(crate) key_history: Mutex<crate::undo_reopen::KeyHistory>,
    jobs: Mutex<VecDeque<Job>>,
    pub(crate) feed: Arc<EngineFeed>,
    waker: Mutex<Option<Waker>>,
    touched: Mutex<HashSet<WindowId>>,
    dirty: AtomicBool,
    menu_revision: AtomicU64,
    pub(crate) reconcile_runs: AtomicU64,
    pub(crate) windows_waiting_to_show: AtomicBool,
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
    next_link_batch: std::sync::atomic::AtomicU64,
    platform_focus: Mutex<Option<WindowId>>,
    key_utility: Mutex<Option<UtilityWindowKind>>,
    #[cfg(target_os = "macos")]
    settings_window: Mutex<Option<(gpui::WindowId, isize)>>,
    store_subscription: Mutex<Option<ardia_state::Subscription>>,
    pub(crate) signal: HostSignal,
    pub(crate) icon_disk: Option<crate::favicons::DiskCache>,
    pub(crate) plugins_v3: Mutex<Option<Arc<crate::plugins::v3::Manager>>>,
    theme_bell: Arc<crate::plugins::v3::ThemeBell>,
    pub(crate) plugin_ui: Arc<crate::plugins::v3::ui::ChannelSink>,
    pub(crate) user_scripts: Mutex<Option<Arc<crate::user_scripts::UserScripts>>>,
    #[cfg(any(unix, windows))]
    control_socket: Mutex<ControlSocketSlot>,
    #[cfg(any(unix, windows))]
    control_socket_start: Mutex<()>,
    pub(crate) file_arms: Arc<crate::file_arms::FileArms>,
    pub(crate) retiring_owner: u64,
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

fn event_needs_reconcile(event: &ardia_engine::EngineEvent) -> bool {
    !matches!(
        event,
        ardia_engine::EngineEvent::PageScroll { .. }
            | ardia_engine::EngineEvent::PageOverscroll { .. }
            | ardia_engine::EngineEvent::StatusText { .. }
            | ardia_engine::EngineEvent::ProgressChanged { .. }
            | ardia_engine::EngineEvent::PageMessage { .. }
    )
}

fn noop_poll(task: &mut LocalTask) -> Poll<()> {
    let waker = futures::task::noop_waker();
    let mut context = Context::from_waker(&waker);
    task.as_mut().poll(&mut context)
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
            retiring_owner: crate::webkit::retiring::next_owner(),
            store,
            backend,
            config,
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
            bridge: ardia_profile::strict::Mutex::new(Bridge::default()),
            #[cfg(not(target_os = "macos"))]
            sync_pickers: Mutex::default(),
            effects: Mutex::new(Vec::new()),
            key_history: Mutex::default(),
            jobs: Mutex::new(VecDeque::new()),
            feed,
            waker: Mutex::new(None),
            touched: Mutex::new(HashSet::new()),
            dirty: AtomicBool::new(true),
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
            next_link_batch: std::sync::atomic::AtomicU64::new(1),
            platform_focus: Mutex::new(None),
            key_utility: Mutex::new(None),
            #[cfg(target_os = "macos")]
            settings_window: Mutex::new(None),
            store_subscription: Mutex::new(None),
            signal: HostSignal::new(),
            plugins_v3: Mutex::new(None),
            theme_bell: Arc::default(),
            plugin_ui: Arc::default(),
            user_scripts: Mutex::new(None),
            #[cfg(any(unix, windows))]
            control_socket: Mutex::new(ControlSocketSlot::default()),
            #[cfg(any(unix, windows))]
            control_socket_start: Mutex::new(()),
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

    fn flush_frames_of(&self, tabs: &[TabId]) {
        if tabs.is_empty() {
            return;
        }
        let state = self.store.snapshot();
        let mut windows: Vec<&WindowId> = tabs
            .iter()
            .filter_map(|tab| state.tab(tab.as_str()).map(|t| &t.window_id))
            .collect();
        windows.sort_unstable();
        windows.dedup();
        for window in windows {
            if crate::window_frames::flush(window) {
                ardia_telemetry::counts::count("window_frames_flushed_on_tab_close");
            }
        }
    }

    pub fn hold_for_quit(&self) {
        let first = !self.shutting_down.swap(true, Ordering::AcqRel);
        crate::mouse_gestures::shut_down();
        crate::window_frames::flush_all();
        self.flush_all_deferred_visits();
        if first {
            crate::control_events::emit_quitting();
        }
        self.wake_lifecycle();
        crate::webkit::page::capture_history();
    }

    pub fn begin_shutdown(&self) -> bool {
        self.begin_shutdown_within(crate::sync_engine::QUIT_WAIT)
    }

    pub fn begin_shutdown_within(&self, sync_wait: std::time::Duration) -> bool {
        self.hold_for_quit();
        self.finish_shutdown_by(std::time::Instant::now() + sync_wait)
    }

    pub fn finish_shutdown_by(&self, deadline: std::time::Instant) -> bool {
        let sync_settled = self.stop_sync_by(deadline);
        self.stop_extras();
        sync_settled.succeeded
    }

    pub fn stop_sync_by(&self, deadline: std::time::Instant) -> ardia_state::settled::Settled {
        crate::sync_engine::ui_bridge::shutdown_by(self, deadline)
    }

    pub fn stop_extras(&self) {
        crate::config_theme::stop();
        let scripts = self.user_scripts.lock().take();
        if let Some(scripts) = scripts {
            scripts.stop();
        }
        self.retire_plugins_v3();
        self.plugin_ui.disconnect();
        self.stop_control_socket();
    }

    pub fn start_user_scripts(self: &Arc<Self>, data_dir: &std::path::Path) {
        let scripts = crate::user_scripts::UserScripts::start(self, data_dir.to_path_buf());
        let previous = self.user_scripts.lock().replace(scripts);
        if let Some(previous) = previous {
            previous.stop();
        }
    }

    pub(crate) fn sync_user_scripts(&self) {
        let scripts = self.user_scripts.lock().clone();
        if let Some(scripts) = scripts {
            scripts.sync();
        }
    }

    pub(crate) fn wake_user_scripts(&self) {
        let scripts = self.user_scripts.lock().clone();
        if let Some(scripts) = scripts {
            scripts.wake();
        }
    }

    #[cfg(any(unix, windows))]
    pub fn configure_control_socket(
        self: &Arc<Self>,
        data_dir: std::path::PathBuf,
        path: Option<std::path::PathBuf>,
    ) {
        let disabled = path.is_none().then(|| {
            let note = "Control socket disabled. Restart Ardia without --no-ipc to enable it.";
            log::info!("{note}");
            note.to_owned()
        });
        let old = {
            let mut slot = self.control_socket.lock();
            slot.data_dir = Some(data_dir);
            slot.path = path;
            slot.problem = disabled;
            slot.scope = crate::control_scope::ControlScope::current();
            slot.epoch += 1;
            slot.cancel_retry();
            slot.server.take()
        };
        {
            let _restarts_wait = self.control_socket_start.lock();
            drop(old);
        }
        crate::control_signals::register_wake(self);
        let _ = self.ensure_control_socket();
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
    }

    #[cfg(any(unix, windows))]
    pub(crate) fn control_socket_problem(&self) -> Option<String> {
        self.control_socket.lock().problem.clone()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn set_control_socket_retry_delay(&self, delay: std::time::Duration) {
        self.control_socket.lock().retry_delay = delay;
    }

    #[cfg(all(test, unix))]
    pub(crate) fn control_socket_server_scope(&self) -> Option<crate::control_scope::ControlScope> {
        self.control_socket
            .lock()
            .server
            .as_ref()
            .map(crate::ipc::socket::ControlServer::scope)
    }

    #[cfg(all(test, unix))]
    pub(crate) fn control_socket_fd_copies(&self) -> Vec<std::os::fd::OwnedFd> {
        self.control_socket
            .lock()
            .server
            .as_ref()
            .map(crate::ipc::socket::ControlServer::fd_copies)
            .unwrap_or_default()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn control_socket_epoch(&self) -> u64 {
        self.control_socket.lock().epoch
    }

    #[cfg(all(test, unix))]
    pub(crate) fn take_control_socket_server(&self) -> Option<crate::ipc::socket::ControlServer> {
        self.control_socket.lock().server.take()
    }

    #[cfg(all(test, unix))]
    pub(crate) fn control_socket_retry_state(&self) -> (bool, u32) {
        let slot = self.control_socket.lock();
        (slot.retry_scheduled, slot.retries)
    }

    #[cfg(all(test, unix))]
    pub(crate) fn control_socket_retry_token(&self) -> u64 {
        self.control_socket.lock().retry_token
    }

    #[cfg(any(unix, windows))]
    fn schedule_control_socket_retry(self: &Arc<Self>, epoch: u64) {
        let (delay, scope, token) = {
            let mut slot = self.control_socket.lock();
            if slot.epoch != epoch
                || slot.retry_scheduled
                || slot.retries >= CONTROL_SOCKET_RETRIES
                || slot.path.is_none()
                || self.is_shutting_down()
            {
                return;
            }
            slot.retry_scheduled = true;
            slot.retries += 1;
            (slot.retry_delay, slot.scope, slot.retry_token)
        };
        let weak = self.weak();
        let started = crate::counted::schedule_under("control socket retry", delay, move || {
            let Some(coordinator) = weak.upgrade() else {
                return;
            };
            scope.run(|| {
                let _ = coordinator.run_control_socket_retry(epoch, token);
            });
        });
        if !started {
            log::warn!("the control socket retry couldn't be scheduled");
            self.control_socket.lock().retry_scheduled = false;
        }
    }

    #[cfg(any(unix, windows))]
    pub(crate) fn run_control_socket_retry(self: &Arc<Self>, epoch: u64, token: u64) -> bool {
        self.start_control_socket(epoch, Some(token))
    }

    #[cfg(not(any(unix, windows)))]
    pub fn configure_control_socket(
        self: &Arc<Self>,
        _data_dir: std::path::PathBuf,
        _path: Option<std::path::PathBuf>,
    ) {
    }

    #[cfg(any(unix, windows))]
    pub fn ensure_control_socket(self: &Arc<Self>) -> bool {
        let (scope, epoch) = {
            let slot = self.control_socket.lock();
            (slot.scope, slot.epoch)
        };
        if scope == crate::control_scope::ControlScope::current() {
            self.ensure_control_socket_for(epoch)
        } else {
            scope.run(|| self.ensure_control_socket_for(epoch))
        }
    }

    #[cfg(any(unix, windows))]
    pub(crate) fn ensure_control_socket_for(self: &Arc<Self>, epoch: u64) -> bool {
        self.start_control_socket(epoch, None)
    }

    #[cfg(any(unix, windows))]
    fn start_control_socket(self: &Arc<Self>, epoch: u64, retry: Option<u64>) -> bool {
        let one_start_at_a_time = self.control_socket_start.lock();
        let (path, data_dir, stale) = {
            let mut slot = self.control_socket.lock();
            if slot.epoch != epoch {
                return false;
            }
            if let Some(token) = retry {
                if slot.retry_token != token {
                    return false;
                }
                slot.retry_scheduled = false;
            }
            if self.is_shutting_down() {
                return false;
            }
            if slot
                .server
                .as_ref()
                .is_some_and(crate::ipc::socket::ControlServer::healthy)
            {
                return true;
            }
            let Some(path) = slot.path.clone() else {
                return false;
            };
            (path, slot.data_dir.clone(), slot.server.take())
        };
        if stale.is_some() {
            log::warn!(
                "control socket stopped or disappeared; recreating {}",
                path.display()
            );
            drop(stale);
        }
        match crate::ipc::socket::ControlServer::start(path.clone(), self) {
            Ok(server) => {
                let mut recovered = false;
                let superseded = {
                    let mut slot = self.control_socket.lock();
                    if self.is_shutting_down()
                        || slot.epoch != epoch
                        || slot.path.as_ref() != Some(&path)
                    {
                        Some(server)
                    } else {
                        slot.server = Some(server);
                        recovered = slot.problem.take().is_some();
                        slot.cancel_retry();
                        None
                    }
                };
                let installed = superseded.is_none();
                drop(superseded);
                drop(one_start_at_a_time);
                if installed {
                    if recovered {
                        log::info!("control socket is available again");
                        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
                    }
                    if let Some(dir) = data_dir {
                        crate::instance::deliver_queued(&dir, None, self);
                    }
                    true
                } else {
                    false
                }
            }
            Err(problem) => {
                let note = format!(
                    "Control socket unavailable. {problem} Turn Command Line off and on to retry."
                );
                let changed = {
                    let mut slot = self.control_socket.lock();
                    if slot.epoch != epoch || self.is_shutting_down() {
                        return false;
                    }
                    slot.problem.replace(note.clone()).as_ref() != Some(&note)
                };
                drop(one_start_at_a_time);
                if changed {
                    log::warn!("{note}");
                    self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
                }
                if problem.kind() == std::io::ErrorKind::AddrInUse {
                    self.schedule_control_socket_retry(epoch);
                }
                false
            }
        }
    }

    #[cfg(not(any(unix, windows)))]
    pub fn ensure_control_socket(self: &Arc<Self>) -> bool {
        false
    }

    #[cfg(any(unix, windows))]
    pub fn control_socket_healthy(&self) -> bool {
        self.control_socket
            .lock()
            .server
            .as_ref()
            .is_some_and(crate::ipc::socket::ControlServer::healthy)
    }

    #[cfg(not(any(unix, windows)))]
    pub fn control_socket_healthy(&self) -> bool {
        false
    }

    #[cfg(any(unix, windows))]
    pub fn stop_control_socket(&self) {
        let server = {
            let mut slot = self.control_socket.lock();
            slot.path = None;
            slot.problem = None;
            slot.epoch += 1;
            slot.cancel_retry();
            slot.server.take()
        };
        drop(server);
    }

    #[cfg(not(any(unix, windows)))]
    pub fn stop_control_socket(&self) {}

    pub fn check_control_socket_health(self: &Arc<Self>) {
        if self.is_shutting_down() || self.control_socket_healthy() {
            return;
        }
        let _ = self.ensure_control_socket();
    }

    #[cfg(any(unix, windows))]
    pub(crate) fn control_socket_scope(&self) -> crate::control_scope::ControlScope {
        self.control_socket.lock().scope
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn control_socket_scope(&self) -> crate::control_scope::ControlScope {
        crate::control_scope::ControlScope::current()
    }

    pub fn start_plugins(self: &Arc<Self>, data_dir: &std::path::Path, scratch: bool) {
        let started = std::time::Instant::now();
        crate::plugins::after_update::take_quit_stops(
            data_dir,
            &crate::counted::token()
                .map(|c| c.epoch().to_owned())
                .unwrap_or_default(),
        );
        let home = crate::plugins::folders::home_dir();
        let config_dir =
            crate::plugins::folders::config_dir_for(data_dir, scratch, home.as_deref());
        crate::control_events::record_launch(&self.store().snapshot());
        self.start_plugins_v3(data_dir, scratch);
        crate::config_problems::start(self);
        crate::config_theme::start(self, config_dir);
        ardia_telemetry::counts::add(
            PLUGIN_START_MS,
            started.elapsed().as_millis().min(u128::from(u32::MAX)) as u64,
        );
    }

    fn start_plugins_v3(self: &Arc<Self>, data_dir: &std::path::Path, scratch: bool) {
        let manager = crate::plugins::v3::create(self, data_dir, scratch);
        let previous = self.plugins_v3.lock().replace(Arc::clone(&manager));
        if let Some(previous) = previous {
            previous.shutdown();
        }
        let safe_mode = crate::plugins::v3::launch_safe_mode(self, &manager, data_dir);
        crate::plugins::v3::start_in_background(&manager, safe_mode);
    }

    pub fn plugins_v3(&self) -> Option<Arc<crate::plugins::v3::Manager>> {
        self.plugins_v3.lock().clone()
    }

    pub(crate) fn retire_plugins_v3(&self) {
        let programmable = self.plugins_v3.lock().take();
        if let Some(programmable) = programmable {
            programmable.shutdown();
        }
        self.theme_stale();
    }

    pub(crate) fn theme_bell(&self) -> &Arc<crate::plugins::v3::ThemeBell> {
        &self.theme_bell
    }

    pub(crate) fn theme_stale(&self) {
        self.theme_bell.ring();
    }

    pub fn set_waker(&self, waker: impl Fn() + Send + Sync + 'static) {
        *self.waker.lock() = Some(Arc::new(waker));
        self.wake();
    }

    pub fn wake(&self) {
        let waker = self.waker.lock().clone();
        if let Some(waker) = waker {
            waker();
        }
    }

    pub fn attach_spawner(&self, spawner: impl Fn(LocalTask) + 'static) {
        let Some(side) = self.side.get() else {
            log::error!("the spawner must be attached on the main thread");
            return;
        };
        let parked = {
            let mut side = side.borrow_mut();
            side.spawner = Some(Box::new(spawner));
            std::mem::take(&mut side.parked)
        };
        let side = side.borrow();
        if let Some(spawner) = side.spawner.as_ref() {
            for task in parked {
                spawner(task);
            }
        }
    }

    pub(crate) fn has_spawner(&self) -> bool {
        self.side
            .get()
            .is_some_and(|side| side.borrow().spawner.is_some())
    }

    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + 'static) {
        self.spawn_under(crate::counted::token(), task);
    }

    pub(crate) fn spawn_uncounted(&self, task: impl Future<Output = ()> + 'static) {
        let Some(side) = self.side.get() else {
            log::error!("async engine work was started off the main thread and dropped");
            return;
        };
        let mut task: LocalTask = Box::pin(task);
        {
            let side = side.borrow();
            if let Some(spawner) = side.spawner.as_ref() {
                spawner(task);
                return;
            }
        }
        if noop_poll(&mut task).is_pending() {
            side.borrow_mut().parked.push(task);
        }
    }

    pub fn poll_parked(&self) -> usize {
        let Some(side) = self.side.get() else {
            return 0;
        };
        let parked = std::mem::take(&mut side.borrow_mut().parked);
        let mut still = Vec::new();
        for mut task in parked {
            if noop_poll(&mut task).is_pending() {
                still.push(task);
            }
        }
        let left = still.len();
        side.borrow_mut().parked.extend(still);
        left
    }

    pub fn post(&self, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.post_under(crate::counted::token(), job);
    }

    pub fn queued_jobs(&self) -> usize {
        self.jobs.lock().len()
    }

    pub(crate) fn post_uncounted(&self, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.jobs.lock().push_back(Box::new(job));
        self.wake();
    }

    pub(crate) fn effect(&self, effect: ShellEffect) {
        self.effects.lock().push(effect);
        self.wake();
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn choose_sync_folder(
        &self,
        prompt: &'static str,
    ) -> Option<(uuid::Uuid, std::sync::mpsc::Receiver<Option<String>>)> {
        if self.config.background || self.is_shutting_down() {
            return None;
        }
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let id = uuid::Uuid::new_v4();
        let mut pickers = self.sync_pickers.lock();
        if !pickers.is_empty() {
            return None;
        }
        pickers.insert(id, crate::counted::Counted::new(sender));
        drop(pickers);
        self.effect(ShellEffect::ChooseSyncFolder { id, prompt });
        Some((id, receiver))
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn pending_sync_picker(&self, id: uuid::Uuid) -> bool {
        self.sync_pickers.lock().contains_key(&id)
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn answer_sync_picker(&self, id: uuid::Uuid, folder: Option<String>) {
        let waiter = self.sync_pickers.lock().remove(&id);
        if let Some(waiter) = waiter {
            let _ = waiter.run(|sender| sender.try_send(folder));
        }
    }

    pub fn take_effects(&self) -> Vec<ShellEffect> {
        std::mem::take(&mut *self.effects.lock())
    }

    pub(crate) fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
        self.wake();
    }

    pub fn menu_revision(&self) -> u64 {
        self.menu_revision.load(Ordering::Acquire)
    }

    pub fn reconcile_runs(&self) -> u64 {
        self.reconcile_runs.load(Ordering::Relaxed)
    }

    pub(crate) fn note_menu_change(&self) {
        self.menu_revision.fetch_add(1, Ordering::AcqRel);
    }

    pub(crate) fn touch(&self, window: WindowId) {
        self.touched.lock().insert(window);
    }

    pub(crate) fn note_store_update(&self, update: &Update) {
        for &id in &update.changes.closed_cast_dialogs {
            if self.side.is_owner() {
                self.close_cast_dialog(id);
            } else {
                self.post(move |coordinator| coordinator.close_cast_dialog(id));
            }
        }
        {
            let mut touched = self.touched.lock();
            touched.extend(update.changes.windows.iter().cloned());
            for tab in &update.changes.tabs {
                if let Some(tab) = update.state.tab(tab.as_str()) {
                    touched.insert(tab.window_id.clone());
                }
            }
        }
        let structural = update.changes.topics.intersects(
            Topics::WINDOWS
                | Topics::TABS
                | Topics::SPLITS
                | Topics::PROFILES
                | Topics::FOCUS
                | Topics::CLOSED,
        );
        let page_details = update.changes.page_details_only
            && (Topics::TABS | Topics::LIVE).contains(update.changes.topics);
        if structural && !page_details {
            self.dirty.store(true, Ordering::Release);
        }
        let progress_only = update.changes.progress_only
            && (Topics::TABS | Topics::LIVE).contains(update.changes.topics);
        if !progress_only
            && update.changes.topics.intersects(
                Topics::PROFILES
                    | Topics::WINDOWS
                    | Topics::TABS
                    | Topics::GROUPS
                    | Topics::SPLITS
                    | Topics::CLOSED
                    | Topics::SETTINGS
                    | Topics::FOCUS
                    | Topics::PINS
                    | Topics::BOOKMARKS
                    | Topics::LIVE
                    | Topics::CHROME,
            )
        {
            self.note_menu_change();
        }
        if !progress_only
            && update.changes.topics.intersects(
                Topics::WINDOWS
                    | Topics::TABS
                    | Topics::SPLITS
                    | Topics::FOCUS
                    | Topics::LIVE
                    | Topics::SETTINGS,
            )
        {
            self.post(|coordinator| coordinator.report_cli_active_tab());
        }
        if update.changes.topics.intersects(Topics::SETTINGS) {
            self.post(|coordinator| coordinator.sync_control_server());
            self.post(|coordinator| coordinator.note_lifecycle_settings());
            let hides = update.state.settings.hide_toolbar_while_scrolling;
            self.post(move |coordinator| coordinator.sync_page_scroll_direction(hides));
        }
        if update
            .changes
            .topics
            .intersects(Topics::SETTINGS | Topics::PROFILES)
        {
            self.post(|coordinator| coordinator.sync_user_scripts());
        }
        if update.changes.topics.intersects(Topics::BOOKMARKS)
            && self.bookmarks_need_push(&update.state)
        {
            self.post(|coordinator| coordinator.push_engine_bookmarks());
        }
        if update.changes.topics.intersects(Topics::TABS) {
            self.note_tabs_for_file_arms(&update.state);
            self.end_closed_handoffs();
        }
        self.wake();
    }

    pub fn queue_urls(&self, urls: impl IntoIterator<Item = String>) {
        let urls: Vec<String> = urls.into_iter().collect();
        let len = urls.len();
        let id = self.new_link_batch();
        self.pending_urls.lock().extend(
            urls.into_iter()
                .enumerate()
                .map(|(index, url)| crate::counted::Counted::new((url, Batch { index, len, id }))),
        );
        self.wake();
    }

    pub(crate) fn new_link_batch(&self) -> u64 {
        self.next_link_batch.fetch_add(1, Ordering::Relaxed)
    }

    fn settle_link(&self, batch: Batch, link: Option<crate::links::SettledLink>) {
        let (due, opened) = self.link_batches.lock().settle(batch, link);
        for link in due {
            link(self, &opened);
        }
        if self.link_batches.lock().decided() {
            self.effect(ShellEffect::WindowsRanOut);
        }
    }

    pub(crate) fn hold_quit_for_undecided_links(&self) -> bool {
        self.link_batches.lock().hold_quit()
    }

    #[cfg(test)]
    pub(crate) fn links_wait_on_hooks(&self) -> bool {
        self.link_batches.lock().undecided()
    }

    pub fn start(&self) {
        if let Some(engine) = self.engine()
            && engine.is_started()
            && !self.started.swap(true, Ordering::AcqRel)
        {
            if let Err(problem) = engine.ask_before_terminating() {
                ardia_telemetry::counts::count("quit_asks_not_installed");
                log::error!("a quit from the system won't ask first: {problem}");
            }
            self.boot_session();
        }
        self.pump();
    }

    pub(crate) fn boot_session(&self) {
        self.sync_control_server();
        self.load_last_tab_policy();
        self.report_cli_active_tab();
        self.prewarm_automation_rules();
        self.recover_download_moves_at_launch();
        self.reclaim_dropped_crx_at_launch();
        crate::app_icon_choice::note_instance(self.config.scratch);
        crate::system_probe::note_instance(self.config.scratch);
        #[cfg(not(target_os = "macos"))]
        {
            let me = self.weak();
            crate::app_icon_choice::load(self.config.data_dir.clone(), move |changed| {
                if changed && let Some(coordinator) = me.upgrade() {
                    coordinator.effect(ShellEffect::ApplyAppIcon);
                    coordinator
                        .signal
                        .emit(ardia_ui::host_data::HostTopics::SYNC);
                }
            });
        }
        self.after_first_windows(|_| crate::app_icon_choice::restore());
        crate::system_probe::prewarm_login_item();
        let launch_consent = crate::counted::token();
        crate::system_probe::prewarm_default_browser_then(move |is_default| {
            if is_default {
                ardia_telemetry::counts::add_for(
                    launch_consent.as_ref(),
                    "launches_as_default_browser",
                    1,
                );
            }
        });
        crate::webkit::content_rules::start(self.config.data_dir.as_deref(), None);
        self.install_webkit_services();
        crate::held_keys::install();
        crate::mouse_shortcuts::install(self.weak());
        crate::mouse_gestures::install(self.weak());
        crate::scroll_phase::install();
        crate::layout_write_counts::install();
        crate::scroll_zoom::install(self.weak());
        crate::page_window_drag::install(self.weak());
        crate::peek_links::watch_mouse();
        crate::content_blocker::menu_pick::watch_menu_picks(self.weak());
        self.install_page_swipes();
        let state = self.store.snapshot();
        let has_browser = state.windows.values().any(|w| w.kind.has_tabs());
        if !has_browser {
            self.open_last_window_or_new(crate::last_window::LastWindowSource::Launch);
        }
        self.effect(ShellEffect::InstallMenu);
        self.start_live();
        self.start_tab_lifecycle();
        if self.config.onboarding && !self.config.background {
            let fresh = self
                .config
                .data_dir
                .as_deref()
                .and_then(crate::onboarding_doc::read)
                .is_none_or(|record| {
                    !record.completed && record.step.as_deref().is_none_or(|step| step == "intro")
                });
            self.effect(ShellEffect::OpenUtility(if fresh {
                UtilityWindowKind::Intro
            } else {
                UtilityWindowKind::Onboarding
            }));
        }
        self.schedule_release_notes_after_update();
        self.mark_dirty();
    }

    pub(crate) fn after_first_windows(&self, job: impl FnOnce(&AppCoordinator) + Send + 'static) {
        self.launch_tail
            .lock()
            .push(crate::counted::Counted::new(Box::new(job)));
    }

    fn run_launch_tail(&self) {
        let jobs = std::mem::take(&mut *self.launch_tail.lock());
        for job in jobs {
            job.run(|job| job(self));
        }
    }

    pub fn show_windows_before_tabs(&self) {
        self.shows_windows_before_tabs
            .store(true, Ordering::Release);
    }

    pub fn is_started(&self) -> bool {
        self.started.load(Ordering::Acquire)
    }

    pub fn pump(&self) -> PumpReport {
        let mut report = PumpReport::default();
        if !self.side.is_owner() {
            return report;
        }
        let mut showing_windows = false;
        for _ in 0..MAX_PUMP_ROUNDS {
            let events = self.feed.take_counted();
            let jobs: Vec<Job> = self.jobs.lock().drain(..).collect();
            let urls: Vec<crate::counted::Counted<(String, Batch)>> = if self.is_started() {
                std::mem::take(&mut *self.pending_urls.lock())
            } else {
                Vec::new()
            };
            let dirty = self.dirty.swap(false, Ordering::AcqRel);
            if events.is_empty() && jobs.is_empty() && urls.is_empty() && !dirty {
                break;
            }
            report.rounds += 1;
            report.events += events.len();
            report.jobs += jobs.len();
            let events_need_reconcile = events
                .iter()
                .any(|event| event_needs_reconcile(event.get()));
            let had_jobs_or_urls = !jobs.is_empty() || !urls.is_empty();
            self.apply_counted_events(events);
            for job in jobs {
                job(self);
            }
            let front_incognito = (!urls.is_empty())
                .then(|| crate::links::front_incognito(&self.store.snapshot()))
                .flatten();
            for url in urls {
                url.run(|(url, batch)| self.open_url_seen(&url, batch, front_incognito.clone()));
            }
            let needs_reconcile = dirty
                || had_jobs_or_urls
                || events_need_reconcile
                || self.dirty.swap(false, Ordering::AcqRel);
            if self.is_started() && needs_reconcile {
                self.reconcile_showing_windows_first();
            }
            if self.windows_waiting_to_show.swap(false, Ordering::AcqRel) {
                showing_windows = true;
                break;
            }
        }
        if self.is_started() && !showing_windows {
            self.run_launch_tail();
            self.tend_readers();
            self.load_engine_history();
            self.watch_engine_downloads();
            self.load_engine_bookmarks();
            crate::sync_engine::ui_bridge::engine(self);
        }
        let busy = !self.feed.is_idle()
            || !self.jobs.lock().is_empty()
            || self.dirty.load(Ordering::Acquire);
        if busy {
            self.wake();
        }
        report.refresh = self.touched.lock().drain().collect();
        report
    }

    pub(crate) fn dispatch_quietly(&self, action: Action) -> Option<Outcome> {
        let name = action_name(&action);
        let closing = self.pages_closed_by(&action);
        let intent = match &action {
            Action::DeleteProfile { .. }
            | Action::SwitchProfile { .. }
            | Action::OpenWindow { .. }
            | Action::ReopenClosed { .. }
            | Action::RestoreClosed { .. }
            | Action::DeleteContainer { .. }
            | Action::OpenLastWindowOrNew
            | Action::ShareProfileData { .. } => Intent::of(&action, self),
            _ => Intent::None,
        };
        match self.store.dispatch(action) {
            Ok(outcome) => {
                self.prune_hard_reloads();
                self.cancel_ended_downloads(&outcome);
                self.retire_unloaded(&closing.unloaded);
                self.follow_through(intent, &outcome);
                Some(outcome)
            }
            Err(problem) => {
                log::debug!("{name} changed nothing: {problem}");
                None
            }
        }
    }

    fn cancel_ended_downloads(&self, outcome: &Outcome) {
        for ended in &outcome.ended_downloads {
            self.command_download(
                ended.id.to_string(),
                ended.profile.clone().unwrap_or_default(),
                DownloadCommand::Cancel,
            );
        }
    }

    fn command_download(&self, download_id: String, profile_dir: String, command: DownloadCommand) {
        if crate::webkit::downloads::handles(&download_id) {
            crate::webkit::downloads::command(command.as_str(), &download_id);
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let reply = Services::new(engine.as_ref(), &profile_dir)
            .downloads()
            .command(&download_id, command);
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::warn!("the download command didn't run: {problem}");
            }
        });
    }

    pub fn dispatch_action(&self, action: Action) -> Result<Outcome, ActionError> {
        self.note_close_request(&action);
        if let Action::ActivateTab { tab } = &action
            && self.hands_off_pin(tab)
        {
            return Ok(Outcome::default());
        }
        let navigated_directly = matches!(action, Action::Navigate { .. });
        let action = match action {
            Action::ReturnToPinnedUrl { tab } => self.return_to_pinned(tab)?,
            other => other,
        };
        let action = match self.gate_opening_action(action) {
            crate::control_decide::Gated::Proceed(action) => action,
            crate::control_decide::Gated::Done(outcome) => return Ok(outcome),
            crate::control_decide::Gated::Fail(err) => return Err(err),
        };
        if self.guard_shared_removal(&action) {
            return Ok(Outcome::default());
        }
        if self.side.is_owner() && self.warn_before(&action) {
            return Ok(Outcome::default());
        }
        if let Action::Navigate { tab, input } = &action {
            self.note_leaving_new_tab(tab);
            if navigated_directly {
                self.note_typed_new_tab_page(tab, input);
            }
        }
        match &action {
            Action::RemoveHistory { profile, url } => {
                self.forget_history_in_engine(profile, std::slice::from_ref(url))
            }
            Action::RemoveHistoryPages { profile, urls } => {
                self.forget_history_in_engine(profile, urls)
            }
            Action::UpdateSettings {
                patch,
                from_sync: false,
            } => ardia_ui::settings::panes::note_settings_picks(patch),
            Action::ClearRecentlyClosed { window } => {
                let gone = ardia_state::closed::recently_closed_to_clear(
                    &self.store.snapshot(),
                    window.as_ref(),
                )
                .len() as u64;
                if gone > 0 {
                    ardia_telemetry::counts::count("recently_closed_clears");
                    ardia_telemetry::counts::add("recently_closed_entries_cleared", gone);
                }
            }
            _ => {}
        }
        if let Action::CloseWindow { window } = &action {
            crate::window_frames::flush(window);
            if self.is_shutting_down() {
                log::debug!("{window} stays in the session while Ardia quits");
                return Ok(Outcome::default());
            }
            crate::little_handoff::close_asked(self, window);
            if self.close_through_engine(window) {
                return Ok(Outcome::default());
            }
        }
        let closing = self.pages_closed_by(&action);
        if !matches!(action, Action::CloseWindow { .. }) {
            self.flush_frames_of(&closing.all());
        }
        if self.side.is_owner() && self.ask_before_closing(&action, &closing) {
            return Ok(Outcome::default());
        }
        let intent = Intent::of(&action, self);
        let retry_hint = self.profile_retried_by(&action);
        let counted = dispatched_counts(&action);
        let promoting = match &action {
            Action::PromoteLittleArdia { window } => Some(window.clone()),
            _ => None,
        };
        let arranged = self.arrangement_before(&action);
        let click = match &action {
            Action::ActivateTab { tab } => self.store.read(|state| {
                let target = state.tab(tab.as_str())?;
                let from = state.active_tab(target.window_id.as_str())?;
                Some((Arc::clone(from), self.clock_now()))
            }),
            _ => None,
        };
        let outcome = self.store.dispatch(action)?;
        if let Some((from, at)) = click
            && let Some(shown) = self.store.snapshot().active_tab(from.window_id.as_str())
            && shown.id != from.id
        {
            self.bridge
                .lock()
                .strip_follow
                .clicked(&from.window_id, &from.id, &shown.id, at);
        }
        if let Some(before) = arranged {
            self.remember_move(before);
        }
        if let Some(window) = promoting.as_ref() {
            crate::little_handoff::promoted(window);
        }
        self.prune_hard_reloads();
        let retry_profile = self.resolved_retry_profile(retry_hint, &outcome);
        if let Some(profile) = retry_profile {
            self.clear_profile_failures(&profile);
        }
        self.cancel_ended_downloads(&outcome);
        for (field, by) in counted.into_iter().chain(outcome.counts.iter().copied()) {
            ardia_telemetry::counts::add(field, by);
        }
        self.follow_through(intent, &outcome);
        self.retire_unloaded(&closing.unloaded);
        if self.side.is_owner() && self.is_started() {
            self.reconcile();
        } else {
            self.mark_dirty();
        }
        if promoting.is_some()
            && let Some(window) = outcome.window.clone()
        {
            self.effect(ShellEffect::FocusWindow { window });
        }
        Ok(outcome)
    }

    fn follow_through(&self, intent: Intent, outcome: &Outcome) {
        match intent {
            Intent::None => {}
            Intent::ShowsProfile => self.password_app_profile_shown(),
            Intent::MayRevealProfile(before) => {
                let after = self.store.read(crate::password_app_pairing::shown_profiles);
                if after.iter().any(|profile| !before.contains(profile)) {
                    self.password_app_profile_shown();
                }
            }
            Intent::Navigate(tab) => self.load_navigation(&tab),
            Intent::NavigateIfMoved => {
                if let Some(tab) = &outcome.tab {
                    self.load_navigation(tab);
                }
            }
            Intent::Duplicate(source) => {
                if let Some(copy) = outcome.tab.clone() {
                    self.duplicate_in_engine(&source, &copy);
                }
            }
            Intent::DeleteProfile {
                profile,
                webkit_store,
                folder,
                engine_profile,
                shared_engine,
                shared_containers,
            } => {
                for container in shared_containers {
                    self.delete_container_data(container);
                }
                self.advance_webkit_profile_binding_epoch(&profile);
                self.forget_webkit_cookie_profile(&webkit_store);
                self.forget_profile_binding(&profile);
                if let Some(engine_profile) = engine_profile {
                    self.bridge
                        .lock()
                        .lifecycle
                        .profiles
                        .orphaned
                        .retain(|_, current| *current != engine_profile);
                    self.delete_engine_profile(engine_profile);
                    self.release_hidden_of_profile(engine_profile);
                } else if let Some(shared_engine) = shared_engine {
                    self.leave_to_idle_sweep(folder, shared_engine);
                }
            }
            Intent::DeleteContainer(container) => self.delete_container_data(container),
            Intent::ShareProfileData {
                profile,
                previous_key,
                previous_folder,
                previous_engine,
            } => {
                let state = self.store.snapshot();
                if state.engine_profile(&profile) != previous_key {
                    self.advance_webkit_profile_binding_epoch(&profile);
                    self.forget_webkit_cookie_profile(&previous_key);
                }
                if crate::reconcile::canonical_profile_folder(&state, &profile) != previous_folder {
                    self.forget_profile_binding(&profile);
                    self.signal.emit(HostTopics::EXTENSIONS);
                    self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
                    let moved_tabs: Vec<(TabId, EngineTabId)> = {
                        let bridge = self.bridge.lock();
                        bridge
                            .tabs
                            .iter()
                            .filter(|(tab, _)| {
                                state.tab(tab.as_str()).is_some_and(|listed| {
                                    listed.profile_id == profile
                                        || (listed.profile_id.is_incognito()
                                            && listed.profile_id.incognito_original() == profile)
                                })
                            })
                            .map(|(tab, engine_tab)| (tab.clone(), *engine_tab))
                            .collect()
                    };
                    let engine = self.engine().filter(|engine| engine.is_started());
                    if let Some(engine) = &engine {
                        for (tab, engine_tab) in moved_tabs {
                            self.retire_engine_tab(&tab, engine_tab, engine);
                        }
                    }
                    let still_used = state.profiles.keys().any(|other| {
                        crate::idle_profiles::same_profile_folder(
                            &state,
                            other,
                            &previous_folder,
                            engine.as_deref(),
                        )
                    });
                    if let Some(old_engine) = previous_engine {
                        let bound_elsewhere = self
                            .bridge
                            .lock()
                            .profiles
                            .iter()
                            .any(|(_, id)| id == old_engine);
                        if !still_used && !bound_elsewhere {
                            self.release_abandoned_engine_profile(
                                &previous_folder,
                                old_engine,
                                engine.as_deref(),
                            );
                        } else if !bound_elsewhere
                            && crate::idle_profiles::unloadable(&previous_folder)
                        {
                            {
                                let mut bridge = self.bridge.lock();
                                bridge
                                    .lifecycle
                                    .profiles
                                    .orphaned
                                    .insert(previous_folder.clone(), old_engine);
                                bridge.lifecycle.profiles.had_pages.insert(previous_folder);
                            }
                            self.wake_lifecycle();
                        }
                    }
                } else {
                    let current_key = state.engine_profile(&profile);
                    if previous_key != current_key {
                        {
                            let mut bridge = self.bridge.lock();
                            if bridge.profile_keys.contains_key(&profile) {
                                bridge
                                    .profile_keys
                                    .insert(profile.clone(), current_key.clone());
                            }
                            bridge.history_loaded.remove(&profile);
                        }
                        if let Some(previous_history) = state.history.get(&previous_key) {
                            let existing: Vec<ardia_state::history::HistoryEntry> = state
                                .history
                                .get(&current_key)
                                .map(|history| history.entries().cloned().collect())
                                .unwrap_or_default();
                            let carried: Vec<ardia_state::history::HistoryEntry> =
                                previous_history.entries().cloned().collect();
                            if !carried.is_empty() {
                                self.dispatch_quietly(Action::ReplaceHistory {
                                    entries: crate::history_sync::merged_history(
                                        carried, &existing,
                                    ),
                                    profile,
                                });
                            }
                        }
                        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
                    }
                }
            }
        }
    }

    fn profile_retried_by(&self, action: &Action) -> Option<ProfileId> {
        match action {
            Action::SwitchProfile { profile, .. }
            | Action::ShareProfileData { profile, .. }
            | Action::OpenWindow {
                profile: Some(profile),
                ..
            } => Some(profile.clone()),
            Action::ActivateTab { tab } | Action::Navigate { tab, .. } => self
                .store
                .snapshot()
                .tab(tab.as_str())
                .map(|listed| listed.profile_id.clone()),
            _ => None,
        }
    }

    fn resolved_retry_profile(
        &self,
        hint: Option<ProfileId>,
        outcome: &Outcome,
    ) -> Option<ProfileId> {
        let state = self.store.snapshot();
        if let Some(tab) = outcome.tab.as_ref().and_then(|id| state.tab(id.as_str())) {
            return Some(tab.profile_id.clone());
        }
        if let Some(window) = outcome
            .window
            .as_ref()
            .and_then(|id| state.window(id.as_str()))
        {
            return Some(window.profile_id.clone());
        }
        hint
    }

    pub(crate) fn pages_closed_by(&self, action: &Action) -> ClosingPages {
        if let Action::ShareProfileData { profile, with } = action {
            let state = self.store.snapshot();
            if state.profiles.contains_key(profile)
                && state.profiles.contains_key(with)
                && crate::reconcile::canonical_profile_folder(&state, profile)
                    != crate::reconcile::canonical_profile_folder(&state, with)
            {
                let mut unloaded: Vec<TabId> = state
                    .tabs
                    .values()
                    .filter(|tab| {
                        &tab.profile_id == profile
                            || (tab.profile_id.is_incognito()
                                && &tab.profile_id.incognito_original() == profile)
                    })
                    .map(|tab| tab.id.clone())
                    .collect();
                unloaded.sort();
                return ClosingPages {
                    unloaded,
                    ..ClosingPages::default()
                };
            }
            return ClosingPages::default();
        }
        let reloaded_elsewhere: Option<Vec<TabId>> = match action {
            Action::MoveTabToContainer { tab, container } => Some(self.store.read(|s| {
                let Some(moving) = s.tab(tab.as_str()) else {
                    return Vec::new();
                };
                s.tabs
                    .values()
                    .filter(|listed| {
                        listed.profile_id == moving.profile_id
                            && listed.pin_key() == moving.pin_key()
                            && listed.container_id != *container
                    })
                    .map(|listed| listed.id.clone())
                    .collect()
            })),
            Action::DeleteContainer { profile, container } => Some(self.store.read(|s| {
                s.tabs
                    .values()
                    .filter(|listed| {
                        listed.profile_id == *profile
                            && listed.container_id.as_ref() == Some(container)
                    })
                    .map(|listed| listed.id.clone())
                    .collect()
            })),
            _ => None,
        };
        if let Some(mut unloaded) = reloaded_elsewhere {
            unloaded.sort();
            return ClosingPages {
                unloaded,
                ..ClosingPages::default()
            };
        }
        let closes = match action {
            Action::CloseTabs { .. }
            | Action::UnloadTopApp { .. }
            | Action::CloseSyncedTabs { .. }
            | Action::CloseTabsClosedElsewhere { .. }
            | Action::ClearUnpinned { .. }
            | Action::CloseDuplicateTabs { .. }
            | Action::CloseGroup { .. }
            | Action::DeleteGroup { .. } => true,
            Action::SwitchProfile { window, .. } => self.store.read(|s| {
                s.window(window.as_str())
                    .is_some_and(|w| w.kind == WindowKind::LittleArdia)
            }),
            _ => false,
        };
        if !closes {
            return ClosingPages::default();
        }
        let state = self.store.snapshot();
        let Ok((next, _)) = state.reduce(
            action.clone(),
            ardia_state::store::now_ms(),
            self.store.ids(),
        ) else {
            return ClosingPages::default();
        };
        let mut pages = ClosingPages::default();
        for (id, before) in state.tabs.iter() {
            match next.tabs.get(id) {
                None => pages.removed.push(id.clone()),
                Some(after) if !before.is_unloaded() && after.is_unloaded() => {
                    pages.unloaded.push(id.clone())
                }
                Some(_) => {}
            }
        }
        pages.removed.sort();
        pages.unloaded.sort();
        pages
    }

    fn ask_before_closing(&self, action: &Action, closing: &ClosingPages) -> bool {
        let all = closing.all();
        if all.is_empty() {
            return false;
        }
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return false;
        };
        let live: Vec<(TabId, EngineTabId)> = {
            let bridge = self.bridge.lock();
            all.iter()
                .filter_map(|tab| {
                    bridge
                        .tabs
                        .by_left(tab)
                        .map(|engine_tab| (tab.clone(), *engine_tab))
                })
                .filter(|(_, engine_tab)| {
                    bridge.leave_states.get(engine_tab) != Some(&LeaveState::Confirmed)
                })
                .collect()
        };
        let (prompting, still_asking) = {
            let bridge = self.bridge.lock();
            let state_of = |engine_tab: &EngineTabId| bridge.leave_states.get(engine_tab).copied();
            (
                live.iter()
                    .find(|(_, engine_tab)| state_of(engine_tab) == Some(LeaveState::Prompting))
                    .map(|(tab, _)| tab.clone()),
                live.iter().any(|(_, engine_tab)| {
                    matches!(
                        state_of(engine_tab),
                        Some(LeaveState::Asking | LeaveState::Prompting)
                    )
                }),
            )
        };
        if let Some(tab) = prompting {
            log::info!("{tab} is still asking before it closes, so it comes forward");
            self.dispatch_quietly(Action::ActivateTab { tab });
            self.mark_dirty();
        }
        if still_asking {
            return true;
        }
        let asking: Vec<(TabId, EngineTabId)> = live
            .into_iter()
            .filter(|(_, engine_tab)| {
                engine
                    .tab_info(*engine_tab)
                    .is_ok_and(|info| info.asks_before_leaving)
            })
            .collect();
        if asking.is_empty() {
            return false;
        }
        let fronts = match action {
            Action::SwitchProfile { window, .. } => self.store.read(|s| {
                s.active_tab(window.as_str())
                    .map(|shown| vec![shown.id.clone()])
                    .unwrap_or_default()
            }),
            _ => self.front_tabs(&all),
        };
        {
            let mut bridge = self.bridge.lock();
            bridge.leave_states.extend(
                asking
                    .iter()
                    .map(|(_, engine_tab)| (*engine_tab, LeaveState::Asking)),
            );
            for tab in &all {
                bridge.runtime_mut(tab).closing = true;
            }
        }
        let me = self.weak();
        let action = action.clone();
        let consent = ardia_telemetry::counts::consent_in_scope();
        let all_or_nothing = matches!(
            action,
            Action::SwitchProfile { .. } | Action::ShareProfileData { .. }
        );
        let asked_tabs: HashSet<TabId> = asking.iter().map(|(tab, _)| tab.clone()).collect();
        self.spawn(ardia_telemetry::counts::counting_in(consent, async move {
            let mut staying = Vec::new();
            let mut leaving = Vec::new();
            let mut asking = asking.into_iter();
            while let Some((tab, engine_tab)) = asking.next() {
                if me.upgrade().is_none() {
                    return;
                }
                log::info!("{tab} asks before it closes");
                let reply = engine.ask_before_leaving(engine_tab);
                let answer = reply.await;
                log::info!("{tab} answered {answer:?}");
                let leave = answer.unwrap_or(true);
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                {
                    let mut bridge = coordinator.bridge.lock();
                    if leave {
                        bridge
                            .leave_states
                            .insert(engine_tab, LeaveState::Confirmed);
                    } else {
                        bridge.leave_states.remove(&engine_tab);
                        if let Some(runtime) = bridge.tab_runtime.get_mut(&tab) {
                            runtime.closing = false;
                        }
                    }
                }
                if leave {
                    leaving.push((tab.clone(), engine_tab));
                    if !all_or_nothing {
                        coordinator.retire_left(&mut leaving, &engine);
                        if !asking.as_slice().is_empty() {
                            coordinator.restore_after_retiring(&tab, &fronts);
                        }
                    }
                } else {
                    staying.push(tab);
                    if all_or_nothing {
                        break;
                    }
                }
            }
            let Some(coordinator) = me.upgrade() else {
                return;
            };
            if all_or_nothing {
                coordinator.restore_fronts(&fronts, &asked_tabs);
            }
            let goes_ahead = staying.is_empty()
                && (!all_or_nothing || coordinator.still_closes_the_same_pages(&action, &all));
            if goes_ahead {
                coordinator.retire_left(&mut leaving, &engine);
            } else {
                let mut bridge = coordinator.bridge.lock();
                for (_, engine_tab) in asking.chain(leaving.drain(..)) {
                    bridge.leave_states.remove(&engine_tab);
                }
            }
            coordinator.finish_closing(action, all, &staying, fronts, &asked_tabs);
        }));
        true
    }

    fn restore_fronts(&self, fronts: &[TabId], asked: &HashSet<TabId>) {
        let state = self.store.snapshot();
        for front in fronts {
            let Some(listed) = state.tab(front.as_str()) else {
                continue;
            };
            let pulled_by_prompt = state
                .active_tab(listed.window_id.as_str())
                .is_some_and(|shown| asked.contains(&shown.id));
            if pulled_by_prompt {
                self.dispatch_quietly(Action::ActivateTab { tab: front.clone() });
            }
        }
    }

    fn restore_after_retiring(&self, retired: &TabId, fronts: &[TabId]) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(retired.as_str()) else {
            return;
        };
        if state
            .active_tab(listed.window_id.as_str())
            .is_none_or(|shown| shown.id != *retired)
        {
            return;
        }
        let window_id = listed.window_id.as_str();
        let gone = {
            let mut gone: HashSet<_> = self
                .bridge
                .lock()
                .tab_runtime
                .iter()
                .filter(|(_, runtime)| runtime.closing)
                .map(|(tab, _)| tab.clone())
                .collect();
            gone.insert(retired.clone());
            gone
        };
        let replacement = fronts
            .iter()
            .find(|front| {
                !gone.contains(*front)
                    && state
                        .tab(front.as_str())
                        .is_some_and(|tab| tab.window_id.as_str() == window_id && !tab.live.peek)
            })
            .cloned()
            .or_else(|| {
                state.close_successor(&listed.window_id, &listed.profile_id, retired, &gone)
            });
        if let Some(tab) = replacement {
            self.dispatch_quietly(Action::ActivateTab { tab });
            self.mark_dirty();
            if self.is_started() {
                self.reconcile();
            }
        }
    }

    fn still_closes_the_same_pages(&self, action: &Action, asked_about: &[TabId]) -> bool {
        let state = self.store.snapshot();
        let still_listed: Vec<TabId> = asked_about
            .iter()
            .filter(|tab| state.tab(tab.as_str()).is_some())
            .cloned()
            .collect();
        same_tabs(&self.pages_closed_by(action).all(), &still_listed)
    }

    fn retire_left(&self, left: &mut Vec<(TabId, EngineTabId)>, engine: &Arc<dyn BrowserEngine>) {
        for (tab, engine_tab) in left.drain(..) {
            self.retire_engine_tab(&tab, engine_tab, engine);
        }
        self.mark_dirty();
    }

    fn front_tabs(&self, closing: &[TabId]) -> Vec<TabId> {
        let state = self.store.snapshot();
        let mut fronts: Vec<TabId> = Vec::new();
        for tab in closing {
            let front = state
                .tab(tab.as_str())
                .and_then(|listed| state.active_tab(listed.window_id.as_str()))
                .map(|front| front.id.clone());
            if let Some(front) = front
                && !closing.contains(&front)
                && !fronts.contains(&front)
            {
                fronts.push(front);
            }
        }
        fronts
    }

    fn finish_closing(
        &self,
        action: Action,
        all: Vec<TabId>,
        staying: &[TabId],
        fronts: Vec<TabId>,
        asked: &HashSet<TabId>,
    ) {
        let state = self.store.snapshot();
        let expected: Vec<TabId> = all
            .iter()
            .filter(|tab| !staying.contains(tab) && state.tab(tab.as_str()).is_some())
            .cloned()
            .collect();
        if !expected.is_empty() {
            if staying.is_empty() {
                self.restore_fronts(&fronts, asked);
            }
            let last_closes_window = matches!(
                action,
                Action::CloseTabs {
                    last_closes_window: true,
                    ..
                }
            );
            let action = self.closing_after_asking(action, &expected, staying, last_closes_window);
            if let Some(action) = action {
                let name = action_name(&action);
                if let Err(problem) =
                    crate::close_warnings::without_warnings(|| self.dispatch_action(action))
                {
                    log::debug!("{name} changed nothing after asking: {problem}");
                }
            }
        }
        {
            let mut bridge = self.bridge.lock();
            for tab in &all {
                if let Some(runtime) = bridge.tab_runtime.get_mut(tab) {
                    runtime.closing = false;
                }
            }
        }
        self.mark_dirty();
    }

    fn closing_after_asking(
        &self,
        action: Action,
        expected: &[TabId],
        staying: &[TabId],
        last_closes_window: bool,
    ) -> Option<Action> {
        let keeps_stayers = |candidate: &Action| -> bool {
            self.pages_closed_by(candidate)
                .all()
                .iter()
                .all(|tab| !staying.contains(tab))
        };
        let matches_expected =
            |candidate: &Action| same_tabs(&self.pages_closed_by(candidate).all(), expected);
        if matches!(
            action,
            Action::SwitchProfile { .. }
                | Action::ShareProfileData { .. }
                | Action::MoveTabToContainer { .. }
                | Action::DeleteContainer { .. }
        ) {
            return (staying.is_empty() && matches_expected(&action)).then_some(action);
        }
        let replay = match &action {
            Action::CloseGroup { group } if !staying.is_empty() => {
                self.dispatch_quietly(Action::RemoveFromGroups {
                    tabs: staying.to_vec(),
                });
                Some(Action::CloseGroup {
                    group: group.clone(),
                })
            }
            _ if staying.is_empty() => Some(action),
            _ => None,
        };
        if let Some(replay) =
            replay.filter(|candidate| matches_expected(candidate) && keeps_stayers(candidate))
        {
            return Some(replay);
        }
        let close = |tabs: Vec<TabId>| Action::CloseTabs {
            tabs,
            last_closes_window,
        };
        let everything = close(expected.to_vec());
        if keeps_stayers(&everything) {
            return Some(everything);
        }
        let safe: Vec<TabId> = expected
            .iter()
            .filter(|tab| keeps_stayers(&close(vec![(*tab).clone()])))
            .cloned()
            .collect();
        let safe = close(safe);
        if keeps_stayers(&safe) {
            return Some(safe);
        }
        log::info!(
            "closing the rest would take a page that stayed with it, so nothing more closes"
        );
        None
    }

    fn prune_hard_reloads(&self) {
        if !self.bridge.lock().may_have_hard_reloads {
            return;
        }
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        let mut pending = false;
        for (tab, runtime) in &mut bridge.tab_runtime {
            if runtime.hard_reload_on_bind {
                runtime.hard_reload_on_bind = state.tab(tab.as_str()).is_some_and(|listed| {
                    !listed.page.is_asleep()
                        && !matches!(
                            listed.page.kind,
                            ardia_state::model::PageKind::Frozen { .. }
                        )
                });
                pending |= runtime.hard_reload_on_bind;
            }
        }
        bridge.may_have_hard_reloads = pending;
    }

    fn retire_unloaded(&self, tabs: &[TabId]) {
        if tabs.is_empty() {
            return;
        }
        let engine = self.engine();
        let state = self.store.snapshot();
        for tab in tabs
            .iter()
            .filter(|tab| state.tab(tab.as_str()).is_some_and(|t| t.is_unloaded()))
        {
            if let Some(runtime) = self.bridge.lock().tab_runtime.get_mut(tab) {
                runtime.engine.pending_restore = None;
                runtime.hard_reload_on_bind = false;
            }
            let chromium = engine.as_ref().zip(self.engine_tab(tab));
            let webkit = self.is_webkit_page(tab);
            if let Some((engine, engine_tab)) = chromium {
                self.retire_engine_tab(tab, engine_tab, engine);
            }
            if webkit {
                self.close_webkit_page(tab);
            }
            if chromium.is_none() && !webkit {
                self.clear_page_media(tab);
            }
        }
    }

    pub fn follow_platform_focus(&self, window: Option<&WindowId>) {
        let changed = {
            let mut last = self.platform_focus.lock();
            let changed = last.as_ref() != window;
            *last = window.cloned();
            changed
        };
        if changed {
            self.focus_browser_window(window);
            self.check_occlusion_after_focus(window);
            if let (Some(_), Some(hub)) = (window, crate::live::hub()) {
                hub.note_focus();
            }
        }
    }

    pub fn follow_key_utility(&self, kind: Option<UtilityWindowKind>) {
        *self.key_utility.lock() = kind;
    }

    pub fn settings_is_key(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.backend() == EngineBackend::Mac {
            use objc2::runtime::AnyObject;
            use objc2::{class, msg_send};
            if objc2_foundation::MainThreadMarker::new().is_some() {
                let Some((_, number)) = *self.settings_window.lock() else {
                    return false;
                };
                return unsafe {
                    let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                    let key: *mut AnyObject = msg_send![app, keyWindow];
                    if key.is_null() {
                        return false;
                    }
                    let key_number: isize = msg_send![key, windowNumber];
                    key_number == number
                };
            }
        }
        *self.key_utility.lock() == Some(UtilityWindowKind::Settings)
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn register_settings_window(
        &self,
        id: gpui::WindowId,
        handle: ardia_engine::NativeWindowHandle,
    ) {
        let native = handle.0.cast::<objc2::runtime::AnyObject>();
        let number: isize = unsafe { objc2::msg_send![native, windowNumber] };
        *self.settings_window.lock() = Some((id, number));
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn unregister_settings_window(&self, id: gpui::WindowId) {
        let mut settings = self.settings_window.lock();
        if settings.is_some_and(|(window, _)| window == id) {
            *settings = None;
            self.follow_key_utility(None);
        }
    }

    pub(crate) fn platform_focus_window(&self) -> Option<WindowId> {
        self.platform_focus.lock().clone()
    }

    pub fn platform_window(&self) -> Option<WindowId> {
        #[cfg(target_os = "macos")]
        if self.config.hosts_native_windows {
            return self.app_main_window();
        }
        self.platform_focus.lock().clone()
    }

    pub fn focus_platform_window(&self) {
        let window = self.platform_window();
        self.focus_browser_window(window.as_ref());
    }

    pub fn command_window(&self, state: &ardia_state::BrowserState) -> Option<WindowId> {
        self.platform_window()
            .filter(|window| {
                state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind.has_tabs())
            })
            .or_else(|| crate::menu_bridge::focused_window(state))
    }

    #[cfg(target_os = "macos")]
    fn app_main_window(&self) -> Option<WindowId> {
        let engine_window = self.hosted_engine_window(crate::hosted_input::main_window()?)?;
        self.bridge.lock().windows.by_right(&engine_window).cloned()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn window_of_native(&self, native: usize) -> Option<WindowId> {
        let engine_window = self.hosted_engine_window(native)?;
        self.bridge
            .try_lock()?
            .windows
            .by_right(&engine_window)
            .cloned()
    }

    #[cfg(target_os = "macos")]
    fn hosted_engine_window(&self, native: usize) -> Option<EngineWindowId> {
        let side = self.side.get()?.try_borrow().ok()?;
        side.hosted
            .iter()
            .find(|(_, (window, _))| window.handle().as_ptr() as usize == native)
            .map(|(engine_window, _)| *engine_window)
    }

    fn focus_browser_window(&self, window: Option<&WindowId>) {
        let Some(window) = window else {
            return;
        };
        let state = self.store.snapshot();
        let browser = state
            .window(window.as_str())
            .is_some_and(|w| w.kind.has_tabs());
        if browser && state.focus_order.first() != Some(window) {
            self.dispatch_quietly(Action::FocusWindow {
                window: window.clone(),
            });
        }
    }

    fn close_through_engine(&self, window: &WindowId) -> bool {
        if self.is_shutting_down() || !self.side.is_owner() {
            return false;
        }
        let Some(engine_window) = self.bridge.lock().windows.by_left(window).copied() else {
            return false;
        };
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return false;
        };
        self.bridge
            .lock()
            .closing_windows
            .insert(engine_window, crate::counted::token());
        match engine.close_window(engine_window) {
            Ok(()) => true,
            Err(problem) => {
                log::warn!("the engine couldn't close {window}: {problem}");
                self.bridge.lock().closing_windows.remove(&engine_window);
                self.bridge.lock().windows.remove_left(window);
                false
            }
        }
    }

    fn load_navigation(&self, tab: &TabId) {
        let state = self.store.snapshot();
        let Some(url) = state
            .tab(tab.as_str())
            .and_then(|t| t.live.navigation.clone().or_else(|| Some(t.url.clone())))
            .filter(|url| !url.is_empty())
        else {
            return;
        };
        self.load_into_tab(tab, &url);
    }

    fn return_to_pinned(&self, tab: TabId) -> Result<Action, ActionError> {
        let state = self.store.snapshot();
        let listed = state
            .tab(tab.as_str())
            .ok_or_else(|| ActionError::NoTab(tab.to_string()))?;
        let home = listed
            .pinned_url
            .clone()
            .filter(|home| !home.is_empty())
            .ok_or(ActionError::Invalid("this tab has no pinned address"))?;
        if ardia_state::tabs::same_page_key(&listed.url, &home) {
            return Err(ActionError::Invalid(
                "the tab is already at its pinned address",
            ));
        }
        Ok(Action::Navigate { tab, input: home })
    }

    fn load_into_tab(&self, tab: &TabId, url: &str) {
        if url.is_empty() {
            return;
        }
        self.bridge.lock().leave_engine_new_tab(tab);
        if let Some(page) = ardia_ui::InternalPage::of(url) {
            self.show_internal_page(tab, &page);
            return;
        }
        if self.leaves_internal_page_in_place(tab, url) {
            return;
        }
        if self.webkit_load(tab, url) {
            return;
        }
        let engine_tab = self.bridge.lock().tabs.by_left(tab).copied();
        if let (Some(engine_tab), Some(engine)) = (engine_tab, self.engine()) {
            let target = ardia_state::omnibox::url::to_engine_url(url);
            if let Err(problem) = engine.load_url(engine_tab, &target, true) {
                log::warn!("{tab} couldn't load {url}: {problem}");
            }
        }
    }

    pub fn open_url(&self, url: &str) -> bool {
        self.open_url_at(url, Batch::SINGLE)
    }

    pub fn open_url_at(&self, url: &str, batch: Batch) -> bool {
        let front_incognito = crate::links::front_incognito(&self.store.snapshot());
        self.open_url_seen(url, batch, front_incognito)
    }

    pub(crate) fn open_url_seen(
        &self,
        url: &str,
        batch: Batch,
        front_incognito: Option<crate::links::FrontIncognito>,
    ) -> bool {
        self.link_batches.lock().arrived();
        let state = self.store.snapshot();
        let scripted =
            state.settings.allow_javascript_from_apple_events && crate::links::runs_javascript(url);
        let Some(url) = scripted
            .then(|| url.to_owned())
            .or_else(|| admit_incoming_url(url))
        else {
            ardia_telemetry::counts::count("incoming_links_refused");
            log::info!("refused a link from another app that Ardia doesn't open");
            self.settle_link(batch, None);
            return false;
        };
        let source = crate::link_sources::take(&url);
        if let Some(dir) = self.config.data_dir.as_deref() {
            crate::link_sources::note(dir, &source);
        }
        let return_to = crate::little_handoff::app_for_link(source.bundle_id.as_deref());
        drop(state);
        let ask = crate::control_decide::OpeningAsk {
            url: url.clone(),
            via: "external",
            window: None,
            tab: None,
            profile: None,
        };
        self.decide_opening_then(ask, move |me, verdict| {
            let url = match verdict {
                Some(crate::control_decide::Opening::Cancel) => return me.settle_link(batch, None),
                Some(crate::control_decide::Opening::Url(target)) if target != url => {
                    match admit_incoming_url(&target) {
                        Some(target) => target,
                        None => {
                            ardia_telemetry::counts::count("incoming_links_refused");
                            log::info!("refused a rewritten link Ardia doesn't open");
                            return me.settle_link(batch, None);
                        }
                    }
                }
                Some(crate::control_decide::Opening::Url(_)) | None => url,
            };
            if let Some(AppLinkAction::Settings(destination)) = app_link_action(&url) {
                return me.settle_link(
                    batch,
                    Some(Box::new(move |me: &AppCoordinator, _| {
                        ardia_telemetry::counts::count("incoming_links_settings");
                        me.effect(ShellEffect::OpenSettings(destination));
                    })),
                );
            }
            me.route_external_link(url, source, batch, return_to, front_incognito);
        });
        true
    }

    fn route_external_link(
        &self,
        url: String,
        source: ardia_state::air_traffic::LinkSource,
        batch: Batch,
        return_to: Option<crate::little_handoff::LinkReturn>,
        front_incognito: Option<crate::links::FrontIncognito>,
    ) {
        let state = self.store.snapshot();
        if matches!(
            state.route_link(&url, &source).by,
            Some(ardia_state::air_traffic::RoutedBy::Rule(_))
        ) {
            let plan = plan_link(&state, &url, &source, batch, None);
            return self.settle_planned_link(url, plan, batch, return_to);
        }
        let routed_source = source.clone();
        let link = url.clone();
        self.decide_link_then(link, routed_source, move |me, verdict| {
            let state = me.store.snapshot();
            let plan = match verdict {
                Some(crate::control_decide::LinkVerdict::Drop) => {
                    return me.settle_link(batch, None);
                }
                Some(crate::control_decide::LinkVerdict::Route {
                    profile,
                    open,
                    window,
                }) => {
                    crate::control_decide::plan_routed(&state, profile, open, window, &url, batch)
                }
                None => plan_link(&state, &url, &source, batch, front_incognito.as_ref()),
            };
            me.settle_planned_link(url, plan, batch, return_to);
        });
    }

    fn settle_planned_link(
        &self,
        url: String,
        plan: LinkPlan,
        batch: Batch,
        return_to: Option<crate::little_handoff::LinkReturn>,
    ) {
        self.settle_link(
            batch,
            Some(Box::new(
                move |me: &AppCoordinator, opened: &crate::links::BatchOpened| {
                    me.open_planned_link(url, plan, batch.index, return_to, opened)
                },
            )),
        );
    }

    fn open_planned_link(
        &self,
        url: String,
        plan: LinkPlan,
        batch_index: usize,
        return_to: Option<crate::little_handoff::LinkReturn>,
        opened: &crate::links::BatchOpened,
    ) {
        let state = self.store.snapshot();
        let private_window = match &plan {
            LinkPlan::NewTab {
                window, profile, ..
            } if profile.is_incognito() => Some(window.clone()),
            _ => None,
        };
        let Some(plan) = crate::links::revalidated(&state, plan, opened) else {
            log::info!("dropped a link for a private window whose profile is gone");
            return;
        };
        match plan {
            LinkPlan::NewTab {
                window,
                profile,
                group,
            } => {
                let index = group
                    .is_none()
                    .then(|| crate::links::app_link_index(&state, &window, &profile, batch_index))
                    .flatten();
                let after = (group.is_none() && index.is_none())
                    .then(|| opened.last(&window, &profile))
                    .flatten();
                let outcome = self.dispatch_quietly(Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::NewTab {
                        url: Some(url),
                        profile: Some(profile.clone()),
                        index,
                        after,
                        ..ardia_state::NewTab::default()
                    },
                });
                let tab = outcome.and_then(|o| o.tab);
                if tab.is_some() && private_window.is_some() {
                    ardia_telemetry::counts::count("external_links_front_incognito");
                }
                if let Some(tab) = tab.as_ref()
                    && group.is_none()
                    && !self.store.snapshot().in_pinned_container(tab.as_str())
                {
                    opened.remember(window.clone(), profile, tab.clone());
                }
                if let (Some(group), Some(tab)) = (group, tab)
                    && self
                        .dispatch_quietly(Action::AddToGroup {
                            group,
                            tabs: vec![tab],
                        })
                        .is_some()
                {
                    ardia_telemetry::counts::count("air_traffic_group_links");
                }
                self.dispatch_quietly(Action::FocusWindow {
                    window: window.clone(),
                });
                self.effect(ShellEffect::FocusWindow { window });
            }
            LinkPlan::NewWindow { kind, profile } => {
                let outcome = self.dispatch_quietly(Action::OpenWindow {
                    kind,
                    profile: Some(profile.clone()),
                    url: Some(url),
                    frame: None,
                });
                if let Some(outcome) = outcome {
                    if kind == WindowKind::Main
                        && let Some(window) = outcome.window.as_ref()
                        && let Some(tab) = outcome.tab.as_ref()
                    {
                        opened.remember(window.clone(), profile, tab.clone());
                    }
                    if kind == WindowKind::Incognito
                        && let Some(closed) = private_window
                        && let Some(window) = outcome.window.as_ref()
                        && let Some(tab) = outcome.tab.as_ref()
                    {
                        ardia_telemetry::counts::count("external_links_front_incognito");
                        opened.replaced(closed, window.clone());
                        if let Some(private) = self
                            .store
                            .snapshot()
                            .windows
                            .get(window)
                            .map(|w| w.profile_id.clone())
                        {
                            opened.remember(window.clone(), private, tab.clone());
                        }
                    }
                    if kind == WindowKind::LittleArdia
                        && let Some(window) = outcome.window
                    {
                        crate::little_handoff::link_opened(&window, return_to);
                    }
                }
            }
        }
        self.mark_dirty();
    }

    pub fn engine_tab(&self, tab: &TabId) -> Option<EngineTabId> {
        self.bridge.lock().tabs.by_left(tab).copied()
    }

    pub fn engine_is_quitting(&self) -> bool {
        let Some(engine) = self.engine() else {
            return true;
        };
        if !engine.is_started() {
            return true;
        }
        match engine.query(ardia_engine::EngineQuery::KeepAliveState) {
            Ok(state) => state
                .as_str()
                .is_some_and(|state| state.contains("trying_to_quit=1")),
            Err(_) => self.backend == EngineBackend::Mac,
        }
    }

    pub fn engine_window(&self, window: &WindowId) -> Option<EngineWindowId> {
        self.bridge.lock().windows.by_left(window).copied()
    }

    pub fn engine_profile(&self, profile: &ProfileId) -> Option<EngineProfileId> {
        self.bridge.lock().profiles.engine_of(profile)
    }

    pub(crate) fn profile_owner(&self, engine_profile: EngineProfileId) -> Option<Owner> {
        if let Some(owner) = self.bridge.lock().profiles.owner(engine_profile).cloned() {
            return Some(Owner {
                owner,
                certain: true,
            });
        }
        let info = self.engine()?.profile_info(engine_profile).ok()?;
        if !info.off_the_record {
            return None;
        }
        let state = self.store.snapshot();
        let Some(original) = self.private_original(&state, &info.path) else {
            log::info!("{engine_profile} is private, but its own profile isn't known yet");
            return Some(Owner {
                owner: ProfileOwner::Private(state.last_active_profile()),
                certain: false,
            });
        };
        let owner = ProfileOwner::Private(original);
        self.bridge
            .lock()
            .profiles
            .note_owner(engine_profile, owner.clone());
        Some(Owner {
            owner,
            certain: true,
        })
    }

    fn private_original(&self, state: &ardia_state::BrowserState, path: &str) -> Option<ProfileId> {
        if path.is_empty() {
            return None;
        }
        let private = std::path::Path::new(path);
        let by_path = state
            .profile_order
            .iter()
            .filter(|profile| !profile.is_incognito() && self.engine_profile(profile).is_some())
            .filter_map(|profile| {
                let own = self.service_profile_dir(profile)?;
                (!own.is_empty() && private.starts_with(&own)).then(|| (own.len(), profile.clone()))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, profile)| profile);
        by_path.or_else(|| {
            let names: Vec<&std::ffi::OsStr> = [
                private.file_name(),
                private.parent().and_then(std::path::Path::file_name),
            ]
            .into_iter()
            .flatten()
            .collect();
            state
                .profile_order
                .iter()
                .filter(|profile| !profile.is_incognito())
                .find(|profile| {
                    let folder = state.engine_profile(profile);
                    let chromium = crate::reconcile::chromium_profile_folder(&folder);
                    names.iter().any(|name| {
                        *name == std::ffi::OsStr::new(&folder)
                            || *name == std::ffi::OsStr::new(&chromium)
                    })
                })
                .cloned()
        })
    }

    pub(crate) fn engine_profile_of(&self, tab: &TabId) -> Option<EngineProfileId> {
        let profile = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|t| t.profile_id.clone())?;
        self.engine_profile(&profile)
    }

    pub fn gpui_window(&self, window: &WindowId) -> Option<AnyWindowHandle> {
        self.bridge.lock().gpui.get(window).copied()
    }

    pub fn cast_routes(&self) -> Vec<CastRoute> {
        self.bridge.lock().cast_routes.clone()
    }

    pub fn held_prompts(&self) -> Vec<ardia_engine::EngineEvent> {
        self.bridge.lock().prompts.held()
    }

    pub fn blocked_popups(&self, tab: &TabId) -> Vec<ardia_engine::BlockedPopup> {
        self.bridge.lock().prompts.blocked_popups(tab).to_vec()
    }

    pub fn open_blocked_popup(&self, tab: &TabId, popup_id: &str, always: bool) -> bool {
        if crate::webkit::page::has(tab) {
            return self.open_webkit_blocked_popup(tab, popup_id, always);
        }
        let popup = self.bridge.lock().prompts.take_popup(tab, popup_id);
        match (popup, self.engine_tab(tab), self.engine()) {
            (Some(popup), Some(engine_tab), Some(engine)) => engine
                .open_blocked_popup(engine_tab, &popup.id, always)
                .is_ok(),
            _ => false,
        }
    }

    pub fn devtools_open(&self, tab: &TabId) -> bool {
        self.bridge.lock().runtime(tab).engine.devtools_open
    }

    fn with_engine_tab(
        &self,
        tab: &TabId,
        what: &str,
        run: impl FnOnce(&dyn BrowserEngine, EngineTabId) -> ardia_engine::EngineResult<()>,
    ) {
        self.engine_tab_refuses(tab, what, run);
    }

    fn engine_tab_refuses(
        &self,
        tab: &TabId,
        what: &str,
        run: impl FnOnce(&dyn BrowserEngine, EngineTabId) -> ardia_engine::EngineResult<()>,
    ) -> bool {
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(tab), self.engine()) else {
            log::debug!("{tab} has no page yet to {what}");
            return false;
        };
        match run(engine.as_ref(), engine_tab) {
            Ok(()) => false,
            Err(problem) => {
                log::warn!("{tab} couldn't {what}: {problem}");
                true
            }
        }
    }

    pub(crate) fn forget_devtools_view(&self, tab: EngineTabId) {
        if let Some(side) = self.side.get() {
            let view = side.borrow_mut().devtools.remove(&tab);
            drop(view);
        }
    }

    pub(crate) fn forget_hosted(&self, window: EngineWindowId) {
        self.forget_hidden_page_shelf(window);
        if let Some(side) = self.side.get() {
            let hosted = side.borrow_mut().hosted.remove(&window);
            drop(hosted);
        }
    }

    #[doc(hidden)]
    pub fn host_engine_window(
        &self,
        window: EngineWindowId,
        native: NativeWindow,
        view: NativeView,
    ) {
        if let Some(side) = self.side.get() {
            let new_ptr = view.handle().as_ptr();
            let replaced = side.borrow_mut().hosted.insert(window, (native, view));
            #[cfg(target_os = "macos")]
            if let Some((_, old_view)) = replaced
                && old_view.handle().as_ptr() != new_ptr
            {
                crate::hidden_pages::mac::forget_host(old_view.handle().as_ptr());
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (new_ptr, replaced);
        }
    }

    pub fn should_focus_browser_window(&self, window: &WindowId) -> bool {
        if self.config.background {
            return false;
        }
        let state = self.store.snapshot();
        match state.focus_order.first() {
            Some(focused) => focused == window,
            None => crate::reconcile::primary_browser_window(&state).as_ref() == Some(window),
        }
    }

    pub fn present_window(&self, window: &WindowId) -> Presentation {
        let presentation = self.window_presentation(window);
        if presentation == Presentation::ShowInactive {
            self.show_window_inactive(window);
        }
        presentation
    }

    pub fn host_alive(&self, window: &WindowId, host: HostedWindow) -> bool {
        let (Some(engine_window), Some(side)) = (self.engine_window(window), self.side.get())
        else {
            return false;
        };
        side.borrow()
            .hosted
            .get(&engine_window)
            .is_some_and(|(native, view)| {
                native.handle().as_ptr() as usize == host.window
                    && view.handle().as_ptr() as usize == host.view
            })
    }

    pub fn tab_views(&self, tab: &TabId) -> Option<HostTabView> {
        let state = self.store.snapshot();
        state.tab(tab.as_str())?;
        if let Some(views) = self.webkit_views(tab) {
            return Some(views);
        }
        let empty = HostTabView {
            tab_id: tab.clone(),
            page_view: None,
            devtools_view: None,
        };
        if !self.hands_out_page_views() {
            return Some(empty);
        }
        let engine_tab = self.engine_tab(tab)?;
        let side = self.side.get()?;
        let engine = self.engine()?;
        let cached = side.borrow().views.get(&engine_tab).map(NativeView::handle);
        let page_view = match cached {
            Some(handle) => Some(handle),
            None => match engine.native_view_handle(engine_tab) {
                Ok(view) => {
                    let handle = view.handle();
                    side.borrow_mut().views.insert(engine_tab, view);
                    log::debug!("{tab} shows its page");
                    Some(handle)
                }
                Err(problem) => {
                    log::debug!("{tab} has no page view yet: {problem}");
                    None
                }
            },
        };
        let devtools_view = if self.devtools_open(tab) {
            let cached = side
                .borrow()
                .devtools
                .get(&engine_tab)
                .map(NativeView::handle);
            match cached {
                Some(handle) => Some(handle),
                None => match engine.devtools_view_handle(engine_tab) {
                    Ok(Some(view)) => {
                        let handle = view.handle();
                        side.borrow_mut().devtools.insert(engine_tab, view);
                        Some(handle)
                    }
                    _ => None,
                },
            }
        } else {
            None
        };
        Some(HostTabView {
            page_view,
            devtools_view,
            ..empty
        })
    }

    pub fn request_quit(&self) {
        self.disarm_held_update("another quit was asked for");
        if let Some(attempt) = self.claim_quit_attempt(false) {
            self.continue_quit(attempt);
        }
    }

    pub(crate) fn claim_quit_attempt(&self, from_system: bool) -> Option<u64> {
        if from_system
            && self
                .take_quit_attempt(|pending| pending.from_system && !pending.handed_to_engine)
                .is_some()
        {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a new system quit replaced a question left from an older one");
        }
        let mut attempt = self.quit_attempt.lock();
        let (id, fresh) = match attempt.as_mut() {
            Some(pending) => {
                pending.from_system |= from_system;
                (pending.id, false)
            }
            None => {
                let id = QUIT_ATTEMPTS.fetch_add(1, Ordering::Relaxed) + 1;
                *attempt = Some(QuitAttempt {
                    id,
                    from_system,
                    from_app: !from_system,
                    downloads_confirmed: false,
                    handed_to_engine: false,
                    update_hold_until: None,
                    relaunch: false,
                });
                (id, true)
            }
        };
        drop(attempt);
        if from_system {
            self.system_quit.lock().bind_app(id);
        }
        if fresh {
            self.drop_held_update_if(|held_for, _| held_for != id, "a new quit began");
        }
        fresh.then_some(id)
    }

    pub(crate) fn mark_quit_relaunches(&self) {
        if let Some(attempt) = self.quit_attempt.lock().as_mut()
            && !attempt.handed_to_engine
        {
            attempt.relaunch = true;
        }
    }

    pub(crate) fn quit_relaunches(&self) -> bool {
        self.quit_attempt
            .lock()
            .is_some_and(|attempt| attempt.relaunch && attempt.handed_to_engine)
    }

    fn take_quit_attempt(&self, ends: impl FnOnce(&QuitAttempt) -> bool) -> Option<QuitAttempt> {
        let ended = {
            let mut attempt = self.quit_attempt.lock();
            if attempt.as_ref().is_some_and(ends) {
                attempt.take()
            } else {
                None
            }
        };
        if let Some(ended) = ended {
            self.effect(ShellEffect::DismissQuitQuestion { attempt: ended.id });
            self.drop_update_held_for(ended.id);
        }
        ended
    }

    fn drop_update_held_for(&self, attempt: u64) {
        self.drop_held_update_if(
            |held_for, _| held_for == attempt,
            "the quit ended without quitting",
        );
    }

    fn drop_held_update_if(
        &self,
        drops: impl FnOnce(u64, &crate::windows_updates::Held) -> bool,
        why: &str,
    ) -> bool {
        let dropped = self
            .bridge
            .lock()
            .windows_installer
            .take_if(|(held_for, held)| drops(*held_for, held));
        if dropped.is_none() {
            return false;
        }
        log::info!("[updater] {why}, so the held update won't install");
        crate::updater::held_update_dropped();
        true
    }

    pub(crate) fn disarm_held_update(&self, why: &str) -> bool {
        self.drop_held_update_if(|_, _| true, why)
    }

    #[cfg(any(windows, test))]
    pub(crate) fn drop_held_update_off_channel(&self, channel: ardia_ui::host::UpdateChannel) {
        self.drop_held_update_if(
            |_, held| held.channel() != channel,
            "the update channel changed",
        );
    }

    pub(crate) fn take_update_for_committed_quit(
        &self,
        channel: ardia_ui::host::UpdateChannel,
    ) -> Option<crate::windows_updates::Held> {
        let committed = self
            .quit_attempt
            .lock()
            .as_ref()
            .filter(|attempt| attempt.handed_to_engine)
            .map(|attempt| attempt.id);
        let (held_for, held) = self.bridge.lock().windows_installer.take()?;
        if committed != Some(held_for) {
            log::info!(
                "[updater] Ardia is stopping without the quit the update asked for, so it won't install"
            );
            return None;
        }
        if held.channel() != channel {
            log::info!("[updater] the held update is from another channel, so it won't install");
            return None;
        }
        Some(held)
    }

    #[cfg(any(windows, test))]
    pub(crate) fn show_update_notice(&self, message: String) -> bool {
        let state = self.store().snapshot();
        let Some(window) = crate::approval_notices::notice_window(&state) else {
            return false;
        };
        let now = ardia_state::store::now_ms();
        self.dispatch_quietly(ardia_state::Action::PushToast {
            window,
            toast: ardia_state::windows::Toast {
                id: ardia_ui::popovers::toast::next_toast_id(),
                kind: ardia_state::windows::ToastKind::Error,
                message,
                action: None,
                icon: None,
                created_at: now,
                expires_at: Some(now + ardia_ui::popovers::toast::TOAST_MS),
            },
        });
        true
    }

    #[cfg(test)]
    pub(crate) fn commit_quit_for_test(&self) -> u64 {
        let attempt = self.claim_quit_attempt(false).unwrap_or_default();
        self.mark_quit_handed(attempt);
        attempt
    }

    #[cfg(windows)]
    pub(crate) fn hold_update_for_quit(
        &self,
        held: crate::windows_updates::Held,
        active_channel: ardia_ui::host::UpdateChannel,
    ) -> bool {
        if held.channel() != active_channel {
            log::info!(
                "[updater] the channel changed while build {} was checked, so it won't install",
                held.ready().offer.build
            );
            crate::updater::held_update_dropped();
            return false;
        }
        let Some(attempt) = self.claim_quit_attempt(false) else {
            log::info!(
                "[updater] another quit is already under way, so build {} stays ready for Update",
                held.ready().offer.build
            );
            crate::updater::held_update_dropped();
            return false;
        };
        self.bridge.lock().windows_installer = Some((attempt, held));
        self.continue_quit(attempt);
        true
    }

    pub(crate) fn quit_attempt_is_live(&self, id: u64) -> bool {
        let Some(attempt) = *self.quit_attempt.lock() else {
            return false;
        };
        if attempt.id != id {
            return false;
        }
        if !attempt.from_system {
            return true;
        }
        let engine_attempt = self.system_quit.lock().attempt().cloned();
        engine_attempt.is_some_and(|engine_attempt| self.engine_quit_is_open(&engine_attempt))
    }

    pub(crate) fn retire_quit_attempt(&self, id: u64) {
        let Some(ended) = self.take_quit_attempt(|attempt| attempt.id == id) else {
            return;
        };
        if ended.from_system {
            let mut system_quit = self.system_quit.lock();
            if system_quit.app_decided(id, false).is_some() {
                system_quit.answer_refused();
            }
        }
    }

    pub(crate) fn continue_quit(&self, attempt: u64) {
        let downloading = self.downloads_in_progress();
        let windowless = self.bridge.lock().windows.is_empty();
        let engine_wont_ask = windowless || self.webkit_downloads_in_progress() > 0;
        if downloading > 0 && engine_wont_ask && !self.config.background && !self.is_shutting_down()
        {
            self.effect(ShellEffect::ConfirmQuitWithDownloads {
                count: downloading,
                attempt,
            });
            return;
        }
        self.finish_quit();
    }

    fn finish_quit(&self) {
        if !crate::updater::rejected_update_outstanding() {
            return self.finish_quit_now();
        }
        let held = match self.quit_attempt.lock().as_mut() {
            None => None,
            Some(attempt) if attempt.update_hold_until.is_some() => return,
            Some(attempt) => {
                attempt.update_hold_until =
                    Some(std::time::Instant::now() + crate::updater::REJECTED_UPDATE_HOLD);
                Some(attempt.id)
            }
        };
        let Some(attempt) = held else {
            return self.finish_quit_now();
        };
        crate::updater::hurry_drop_for_quit();
        ardia_telemetry::counts::count(QUITS_HELD_FOR_REJECTED_UPDATE);
        log::info!("[updater] quitting waits for the rejected update to be cancelled");
        self.check_update_hold_later(attempt);
    }

    fn check_update_hold_later(&self, attempt: u64) {
        let scheduled = self.later_under(
            "ardia-quit-update-hold",
            crate::counted::token(),
            UPDATE_HOLD_CHECK,
            move |coordinator| coordinator.check_update_hold(attempt, std::time::Instant::now()),
        );
        if !scheduled {
            log::warn!(
                "[updater] the quit couldn't wait for the rejected update, so it goes ahead"
            );
            self.release_update_hold(attempt);
        }
    }

    pub(crate) fn check_update_hold(&self, attempt: u64, now: std::time::Instant) {
        let until = self
            .quit_attempt
            .lock()
            .as_ref()
            .filter(|held| held.id == attempt)
            .and_then(|held| held.update_hold_until);
        let Some(until) = until else {
            return;
        };
        if crate::updater::rejected_update_outstanding() {
            if now < until {
                return self.check_update_hold_later(attempt);
            }
            ardia_telemetry::counts::count(QUIT_HOLDS_FOR_UPDATES_TIMED_OUT);
            log::warn!(
                "[updater] Sparkle didn't drop the rejected update before the quit deadline; quitting, and it may install"
            );
        }
        self.release_update_hold(attempt);
    }

    fn release_update_hold(&self, attempt: u64) {
        let released = match self.quit_attempt.lock().as_mut() {
            Some(held) if held.id == attempt && held.update_hold_until.is_some() => {
                held.update_hold_until = None;
                true
            }
            _ => false,
        };
        if released {
            self.finish_quit_now();
        }
    }

    pub(crate) fn hold_download_quit_for_update(
        &self,
        request: u64,
        chosen: bool,
        asked: Option<ardia_engine::EngineEvent>,
    ) -> bool {
        {
            let mut holds = self.download_quit_holds.lock();
            if holds.contains_key(&request) {
                return true;
            }
            holds.insert(
                request,
                DownloadQuitHold {
                    chosen,
                    asked,
                    until: std::time::Instant::now() + crate::updater::REJECTED_UPDATE_HOLD,
                },
            );
        }
        crate::updater::hurry_drop_for_quit();
        ardia_telemetry::counts::count(QUITS_HELD_FOR_REJECTED_UPDATE);
        log::info!(
            "[updater] quitting with downloads waits for the rejected update to be cancelled"
        );
        self.check_download_quit_hold_later(request);
        true
    }

    pub(crate) fn cancel_download_quit_hold(&self, request: u64) {
        self.download_quit_holds.lock().remove(&request);
    }

    pub(crate) fn has_download_quit_hold(&self, request: u64) -> bool {
        self.download_quit_holds.lock().contains_key(&request)
    }

    fn check_download_quit_hold_later(&self, request: u64) {
        let scheduled = self.later_under(
            "ardia-quit-download-update-hold",
            crate::counted::token(),
            UPDATE_HOLD_CHECK,
            move |coordinator| {
                coordinator.check_download_quit_hold(request, std::time::Instant::now())
            },
        );
        if !scheduled {
            log::warn!(
                "[updater] the quit couldn't wait for the rejected update, so it goes ahead"
            );
            self.release_download_quit_hold(request);
        }
    }

    pub(crate) fn check_download_quit_hold(&self, request: u64, now: std::time::Instant) {
        let until = self
            .download_quit_holds
            .lock()
            .get(&request)
            .map(|hold| hold.until);
        let Some(until) = until else {
            return;
        };
        let key = ardia_engine::PromptKey::CloseWithDownloads(request);
        if self
            .engine()
            .is_some_and(|engine| !engine.events().has_open_prompt(&key))
        {
            self.download_quit_holds.lock().remove(&request);
            return;
        }
        if crate::updater::rejected_update_outstanding() {
            if now < until {
                return self.check_download_quit_hold_later(request);
            }
            ardia_telemetry::counts::count(QUIT_HOLDS_FOR_UPDATES_TIMED_OUT);
            log::warn!(
                "[updater] Sparkle didn't drop the rejected update before the quit deadline; quitting, and it may install"
            );
        }
        self.release_download_quit_hold(request);
    }

    fn release_download_quit_hold(&self, request: u64) {
        let Some(hold) = self.download_quit_holds.lock().remove(&request) else {
            return;
        };
        let key = ardia_engine::PromptKey::CloseWithDownloads(request);
        if self
            .engine()
            .is_some_and(|engine| !engine.events().has_open_prompt(&key))
        {
            return;
        }
        self.resolve_downloads_question_now(request, true, hold.chosen, hold.asked);
    }

    fn finish_quit_now(&self) {
        let Some(attempt) = *self.quit_attempt.lock() else {
            return;
        };
        if !attempt.from_system {
            self.mark_quit_handed(attempt.id);
            let ended = self.system_quit.lock().committed_by_app();
            if ended.app != Some(attempt.id) {
                self.engine_quit_ended(ended.app);
            }
            return self.quit_now();
        }
        let decided = self.system_quit.lock().app_decided(attempt.id, true);
        let Some(engine_attempt) =
            decided.filter(|engine_attempt| self.engine_quit_is_open(engine_attempt))
        else {
            let ended = self.system_quit.lock().answer_refused();
            self.take_quit_attempt(|open| open.id == attempt.id);
            self.apply_quit_end(ended);
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("the system quit was answered after the engine had already ended it");
            return;
        };
        self.mark_quit_handed(attempt.id);
        self.hold_for_quit();
        if !self.store.flush(crate::events_pump::SHUTDOWN_FLUSH) {
            log::warn!("the session didn't finish saving before quitting");
        }
        if !self.answer_engine_quit(true, &engine_attempt) {
            let ended = self.system_quit.lock().answer_refused();
            self.take_quit_attempt(|_| true);
            self.apply_quit_end(ended);
        }
    }

    fn mark_quit_handed(&self, id: u64) {
        if let Some(attempt) = self.quit_attempt.lock().as_mut()
            && attempt.id == id
        {
            attempt.handed_to_engine = true;
        }
    }

    fn answer_engine_quit(
        &self,
        quit: bool,
        engine_attempt: &crate::system_quit::EngineAttempt,
    ) -> bool {
        let Some(engine) = self.engine() else {
            return true;
        };
        match engine.answer_terminate_attempt(quit, engine_attempt.arg().as_deref()) {
            Ok(()) => true,
            Err(problem) => {
                ardia_telemetry::counts::count("system_quit_answers_failed");
                log::error!("the system quit couldn't be answered: {problem}");
                false
            }
        }
    }

    pub(crate) fn holds_system_quit(&self) -> bool {
        self.system_quit.lock().is_asking()
    }

    pub(crate) fn end_quit_attempt(&self, id: u64) {
        let Some(ended) = self.take_quit_attempt(|attempt| attempt.id == id) else {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("an answer for a quit that already ended changed nothing");
            return;
        };
        if !ended.from_system {
            return;
        }
        let decided = self.system_quit.lock().app_decided(id, false);
        let Some(engine_attempt) = decided else {
            return;
        };
        if !self.engine_quit_is_open(&engine_attempt) {
            self.system_quit.lock().answer_refused();
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a decline arrived after the engine had already ended that quit");
            return;
        }
        if !self.answer_engine_quit(false, &engine_attempt) {
            let refused = self.system_quit.lock().answer_refused();
            self.apply_quit_end(refused);
        }
    }

    fn engine_quit_ended(&self, app: Option<u64>) {
        let Some(app) = app else {
            return;
        };
        let kept_for_user = {
            let mut attempt = self.quit_attempt.lock();
            let Some(open) = attempt.as_mut().filter(|open| open.id == app) else {
                return;
            };
            if !open.from_app {
                attempt.take();
                false
            } else {
                open.from_system = false;
                true
            }
        };
        if kept_for_user {
            ardia_telemetry::counts::count("quit_questions_kept_for_the_user");
            log::info!("the system quit ended, and the user's own quit question stays");
        } else {
            self.effect(ShellEffect::DismissQuitQuestion { attempt: app });
        }
    }

    fn apply_quit_end(&self, ended: crate::system_quit::Ended) {
        self.engine_quit_ended(ended.app);
        if ended.leave_shutdown {
            self.leave_shutdown();
        }
    }

    fn leave_shutdown(&self) {
        self.take_quit_attempt(|attempt| attempt.handed_to_engine);
        self.download_quit_holds.lock().clear();
        self.shutting_down.store(false, Ordering::Release);
        crate::gpu_access::resume(self);
        self.hidden_wake();
        self.wake_lifecycle();
        self.control_quit_cancelled();
    }

    pub(crate) fn quit_cancelled_by_engine(&self) {
        let seen = self
            .engine()
            .map_or(u64::MAX, |engine| engine.events().quit_cancellations());
        let applied = self.quit_cancels_applied.load(Ordering::Acquire);
        self.quit_cancels_applied
            .store(applied.saturating_add(1).min(seen), Ordering::Release);
        let ended = self.system_quit.lock().cancelled();
        self.engine_quit_ended(ended.app);
        if !self.engine_shutting_down_again() {
            self.leave_shutdown();
        }
        if let Some(open) = self
            .engine_quit_open()
            .filter(|_| !self.quit_cancel_in_flight())
        {
            let request = ardia_engine::EngineEvent::MenuCommand {
                command: "terminateRequested".into(),
                arg: open.arg(),
            };
            if !self.event_in_flight(&request) {
                self.terminate_requested(open.arg().as_deref());
            }
        }
    }

    pub(crate) fn engine_still_shutting_down(&self) -> bool {
        self.engine()
            .is_none_or(|engine| engine.events().engine_shutting_down())
    }

    fn engine_shutting_down_again(&self) -> bool {
        self.engine()
            .is_some_and(|engine| engine.events().engine_shutting_down())
    }

    pub(crate) fn engine_will_shut_down(&self) {
        self.system_quit.lock().will_shut_down();
        self.take_quit_attempt(|open| !open.handed_to_engine);
        self.shutting_down.store(true, Ordering::Release);
        crate::webkit::page::flush_history();
    }

    pub(crate) fn engine_quit_unanswered(&self, attempt: Option<&str>) {
        let Some(attempt) = crate::system_quit::EngineAttempt::from_arg(attempt) else {
            return;
        };
        let ended = self.system_quit.lock().unanswered(&attempt);
        self.apply_quit_end(ended);
    }

    pub(crate) fn resync_system_quit(&self) {
        let Some(engine) = self.engine() else {
            return;
        };
        let events = engine.events();
        let (seen, queued) = self.feed.quit_cancellations_in_flight().unwrap_or((0, 0));
        let batched = self
            .events_ahead
            .lock()
            .iter()
            .filter(|event| matches!(event, ardia_engine::EngineEvent::QuitCancelled))
            .count() as u64;
        let accounted = seen.saturating_sub(queued + batched);
        if accounted > self.quit_cancels_applied.swap(accounted, Ordering::AcqRel) {
            log::info!("a quit cancellation was lost to an event overflow");
            let ended = self.system_quit.lock().cancelled();
            self.engine_quit_ended(ended.app);
            if !events.engine_shutting_down() {
                self.leave_shutdown();
            }
        }
        if events.engine_shutting_down() {
            self.engine_will_shut_down();
        }
        let open = self.engine_quit_open();
        let ended = self.system_quit.lock().engine_holds(open.as_ref());
        if ended != crate::system_quit::Ended::default() {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a system quit ended while its events were lost to an overflow");
        }
        self.apply_quit_end(ended);
    }

    fn engine_quit_open(&self) -> Option<crate::system_quit::EngineAttempt> {
        let (arg, _) = self.engine()?.events().open_quit()?;
        crate::system_quit::EngineAttempt::from_arg(arg.as_deref())
    }

    fn engine_quit_is_open(&self, attempt: &crate::system_quit::EngineAttempt) -> bool {
        self.engine().is_none() || self.engine_quit_open().as_ref() == Some(attempt)
    }

    pub(crate) fn terminate_requested(&self, attempt: Option<&str>) {
        let Some(attempt) = crate::system_quit::EngineAttempt::from_arg(attempt) else {
            return;
        };
        if !self.engine_quit_is_open(&attempt) {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("a system quit request arrived after that quit had already ended");
            return;
        }
        let step = self.system_quit.lock().requested(attempt.clone());
        match step {
            crate::system_quit::OnRequest::Replay => {}
            crate::system_quit::OnRequest::AnswerYes => {
                if !self.answer_engine_quit(true, &attempt) {
                    let engine_shutting_down = self
                        .engine()
                        .is_some_and(|engine| engine.events().engine_shutting_down());
                    let ended = self
                        .system_quit
                        .lock()
                        .automatic_yes_refused(engine_shutting_down);
                    self.apply_quit_end(ended);
                }
            }
            crate::system_quit::OnRequest::Ask { superseded } => {
                if superseded.is_some() {
                    ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
                    log::info!(
                        "a newer system quit replaced the one the app was still asking about"
                    );
                }
                self.engine_quit_ended(superseded);
                self.ask_before_quitting(true);
            }
        }
    }

    pub(crate) fn quit_downloads_confirmed(&self) -> bool {
        self.quit_attempt
            .lock()
            .as_ref()
            .is_some_and(|attempt| attempt.downloads_confirmed)
    }

    pub fn quit_with_downloads_confirmed(&self, attempt: u64) {
        let current = match self.quit_attempt.lock().as_mut() {
            Some(pending) if pending.id == attempt => {
                pending.downloads_confirmed = true;
                true
            }
            _ => false,
        };
        if !current {
            ardia_telemetry::counts::count("quit_answers_for_ended_attempts");
            log::info!("quitting was confirmed for a quit that already ended");
            return;
        }
        self.finish_quit();
    }

    pub fn quit_with_downloads_declined(&self, attempt: u64) {
        log::info!("quitting stopped so the downloads can finish");
        self.end_quit_attempt(attempt);
    }

    pub fn webkit_downloads_in_progress(&self) -> u32 {
        let state = self.store.snapshot();
        let active = state
            .downloads
            .items()
            .iter()
            .filter(|download| {
                download.is_active() && crate::webkit::downloads::handles(download.id.as_str())
            })
            .count();
        u32::try_from(active).unwrap_or(u32::MAX)
    }

    pub fn quit_now(&self) {
        self.hold_for_quit();
        self.store.flush_soon();
        self.effect(ShellEffect::Quit);
    }

    pub fn downloads_in_progress(&self) -> u32 {
        let state = self.store.snapshot();
        let active = state
            .downloads
            .items()
            .iter()
            .filter(|download| download.is_active())
            .count();
        u32::try_from(active).unwrap_or(u32::MAX)
    }

    pub fn flush(&self) -> bool {
        self.store.flush(crate::events_pump::SHUTDOWN_FLUSH)
    }

    fn resolve_request(&self, request_id: &str, result: PermissionResult, remember: bool) {
        if result == PermissionResult::Accept {
            self.ensure_system_access_for(request_id);
        }
        if self.webkit_resolve_notification_permission(request_id, result, remember)
            || self.webkit_resolve_capture_permission(request_id, result, remember)
        {
            let tab = self.bridge.lock().prompts.settle_request(request_id);
            if let Some(tab) = tab {
                self.publish_prompts(&tab);
            }
            return;
        }
        let Some(engine) = self.engine() else {
            return;
        };
        let request = self.bridge.lock().prompts.request(request_id);
        note_request_answer(
            request.as_ref().map(|(_, kind)| *kind),
            &self.bridge.lock().prompts.permissions_of(request_id),
            result,
            remember,
        );
        let outcome = match request.map(|(_, kind)| kind) {
            Some(RequestKind::ExternalApp) => engine.resolve_external_app(
                request_id,
                result == PermissionResult::Accept,
                remember,
            ),
            _ => engine.resolve_permission(request_id, result, remember),
        };
        if let Err(problem) = outcome {
            log::warn!("couldn't answer {request_id}: {problem}");
        }
        let tab = self.bridge.lock().prompts.settle_request(request_id);
        if let Some(tab) = tab {
            self.publish_prompts(&tab);
        }
    }
}

fn note_request_answer(
    kind: Option<RequestKind>,
    permissions: &[String],
    result: PermissionResult,
    remember: bool,
) {
    use ardia_telemetry::counts::count;
    if kind == Some(RequestKind::ExternalApp) {
        count(match (result, remember) {
            (PermissionResult::Accept, true) => "external_app_allows_always",
            (PermissionResult::Accept, false) => "external_app_allows",
            _ => "external_app_declines",
        });
        return;
    }
    if !permissions.iter().any(|name| name == "multipleDownloads") {
        return;
    }
    count("multiple_download_asks");
    match result {
        PermissionResult::Accept => {
            count("multiple_download_allows");
            crate::library_actions::note_multiple_downloads_allowed();
        }
        PermissionResult::Deny => count("multiple_download_blocks"),
        PermissionResult::Dismiss => {}
    }
}

impl AppCoordinator {
    fn ensure_system_access_for(&self, request_id: &str) {
        let (permissions, tab) = {
            let bridge = self.bridge.lock();
            (
                bridge.prompts.permissions_of(request_id),
                bridge.prompts.request(request_id).map(|(tab, _)| tab),
            )
        };
        let window = tab.and_then(|tab| {
            self.store
                .snapshot()
                .tab(tab.as_str())
                .map(|t| t.window_id.clone())
        });
        if permissions.iter().any(|kind| kind == "notifications") {
            self.ensure_notification_permission(window.clone());
        }
        if permissions
            .iter()
            .any(|kind| kind == "location" || kind == "geolocation")
        {
            self.ensure_location_permission(window);
        }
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

enum Intent {
    None,
    Navigate(TabId),
    NavigateIfMoved,
    Duplicate(TabId),
    DeleteProfile {
        profile: ProfileId,
        webkit_store: String,
        folder: String,
        engine_profile: Option<EngineProfileId>,
        shared_engine: Option<EngineProfileId>,
        shared_containers: Vec<ContainerData>,
    },
    DeleteContainer(ContainerData),
    ShareProfileData {
        profile: ProfileId,
        previous_key: String,
        previous_folder: String,
        previous_engine: Option<EngineProfileId>,
    },
    ShowsProfile,
    MayRevealProfile(Vec<ProfileId>),
}

impl Intent {
    fn of(action: &Action, coordinator: &AppCoordinator) -> Self {
        match action {
            Action::Navigate { tab, .. } => Intent::Navigate(tab.clone()),
            Action::SetPinnedUrl { url: Some(_), .. } => Intent::NavigateIfMoved,
            Action::DuplicateTab { tab, .. } => Intent::Duplicate(tab.clone()),
            Action::SwitchProfile { .. } | Action::OpenWindow { .. } => Intent::ShowsProfile,
            Action::ReopenClosed { .. }
            | Action::RestoreClosed { .. }
            | Action::OpenLastWindowOrNew => Intent::MayRevealProfile(
                coordinator
                    .store
                    .read(crate::password_app_pairing::shown_profiles),
            ),
            Action::DeleteProfile { profile } => {
                let state = coordinator.store.snapshot();
                let folder = crate::reconcile::canonical_profile_folder(&state, profile);
                let engine = coordinator.engine();
                let current_engine = coordinator
                    .engine_profile(profile)
                    .map(|id| (folder.clone(), id))
                    .or_else(|| {
                        coordinator
                            .bridge
                            .lock()
                            .lifecycle
                            .profiles
                            .orphaned
                            .iter()
                            .find(|(other, _)| {
                                crate::idle_profiles::same_folder(other, &folder, engine.as_deref())
                            })
                            .map(|(other, id)| (other.clone(), *id))
                    });
                let shared = state.profiles.keys().any(|other| {
                    other != profile
                        && (crate::idle_profiles::same_profile_folder(
                            &state,
                            other,
                            &folder,
                            engine.as_deref(),
                        ) || current_engine.as_ref().is_some_and(|(owner_folder, id)| {
                            coordinator.engine_profile(other) == Some(*id)
                                || crate::idle_profiles::same_profile_folder(
                                    &state,
                                    other,
                                    owner_folder,
                                    engine.as_deref(),
                                )
                        }))
                });
                let current_engine = current_engine.map(|(_, id)| id);
                let shared_containers = state
                    .profiles
                    .get(profile)
                    .filter(|_| shared)
                    .map(|owner| {
                        owner
                            .containers
                            .iter()
                            .map(|c| coordinator.container_data(&state, profile, &c.id))
                            .collect()
                    })
                    .unwrap_or_default();
                Intent::DeleteProfile {
                    shared_containers,
                    profile: profile.clone(),
                    webkit_store: state.engine_profile(profile),
                    folder,
                    engine_profile: (!shared).then_some(current_engine).flatten(),
                    shared_engine: shared.then_some(current_engine).flatten(),
                }
            }
            Action::DeleteContainer { profile, container } => {
                let state = coordinator.store.snapshot();
                Intent::DeleteContainer(coordinator.container_data(&state, profile, container))
            }
            Action::ShareProfileData { profile, .. } => {
                let state = coordinator.store.snapshot();
                let previous_key = state.engine_profile(profile);
                let previous_folder = crate::reconcile::canonical_profile_folder(&state, profile);
                let engine = coordinator.engine();
                let previous_engine = coordinator.engine_profile(profile).or_else(|| {
                    coordinator
                        .bridge
                        .lock()
                        .lifecycle
                        .profiles
                        .orphaned
                        .iter()
                        .find(|(other, _)| {
                            crate::idle_profiles::same_folder(
                                other,
                                &previous_folder,
                                engine.as_deref(),
                            )
                        })
                        .map(|(_, id)| *id)
                });
                Intent::ShareProfileData {
                    profile: profile.clone(),
                    previous_key,
                    previous_folder,
                    previous_engine,
                }
            }
            _ => Intent::None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClosingPages {
    pub removed: Vec<TabId>,
    pub unloaded: Vec<TabId>,
}

impl ClosingPages {
    pub fn all(&self) -> Vec<TabId> {
        self.removed.iter().chain(&self.unloaded).cloned().collect()
    }
}

fn plugin_route(
    v3: Option<&Arc<crate::plugins::v3::Manager>>,
) -> crate::plugins::v3::settings_route::Route<'_> {
    crate::plugins::v3::settings_route::Route { v3 }
}

fn same_tabs(left: &[TabId], right: &[TabId]) -> bool {
    let left: HashSet<&TabId> = left.iter().collect();
    let right: HashSet<&TabId> = right.iter().collect();
    left == right
}

fn dispatched_counts(action: &Action) -> Vec<(&'static str, u64)> {
    match action {
        Action::ToggleSidebar { .. } => vec![("auto_hide_tabs_toggles", 1)],
        Action::NewTab { tab, .. } if tab.url.as_deref() == Some("chrome://settings") => {
            vec![("chrome_settings_opens", 1)]
        }
        Action::MoveBookmarks { ids, .. } if !ids.is_empty() => {
            vec![("bookmark_moves", 1), ("bookmarks_moved", ids.len() as u64)]
        }
        Action::UpdateSettings {
            patch,
            from_sync: false,
        } => match patch
            .get("busyTabWarnings")
            .and_then(serde_json::Value::as_bool)
        {
            Some(true) => vec![("busy_tab_warnings_turned_on", 1)],
            Some(false) => vec![("busy_tab_warnings_turned_off", 1)],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

pub fn action_name(action: &Action) -> String {
    let shown = format!("{action:?}");
    let end = shown.find([' ', '{', '(']).unwrap_or(shown.len());
    shown[..end].to_owned()
}

fn press_clock_seconds() -> f64 {
    #[cfg(target_os = "macos")]
    {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        if unsafe { libc::clock_gettime(libc::CLOCK_UPTIME_RAW, &mut now) } == 0 {
            return now.tv_sec as f64 + now.tv_nsec as f64 / 1e9;
        }
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1.0, |d| d.as_secs_f64())
}

impl AppCoordinator {
    fn clear_site_data_of(&self, tab: TabId) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        let Some(origin) = ardia_ui::content::toolbar_menus::site_origin(&listed.url) else {
            return;
        };
        let host = origin.split("://").nth(1).unwrap_or(&origin).to_owned();
        let answer = self.ask_in_window(
            &listed.window_id,
            ardia_ui::Confirmation {
                title: format!("Clear cookies and site data for {host}?"),
                message: "You'll be signed out of this site, and its offline data will be deleted."
                    .to_owned(),
                confirm: "Clear".to_owned(),
                destructive: true,
            },
        );
        let profile = listed.profile_id.clone();
        let container = listed.container_id.as_ref().map(ToString::to_string);
        let me = self.me.clone();
        self.spawn(async move {
            if !answer.await.unwrap_or(false) {
                return;
            }
            let Some(me) = me.upgrade() else {
                return;
            };
            let Some(engine) = me.engine() else {
                return;
            };
            let carry_profile = me.store.snapshot().engine_profile(&profile);
            let outcome = match me.service_profile_dir(&profile) {
                Some(dir) => {
                    me.clear_site_of(
                        engine,
                        &profile,
                        container.as_deref(),
                        dir,
                        carry_profile,
                        &origin,
                    )
                    .await
                }
                None => None,
            };
            let (note, complete) = crate::site::site_clear_note(outcome.as_ref());
            if !complete {
                log::warn!("site data for {origin} was only partially cleared");
            }
            let now = me.store.snapshot();
            let same = now.tab(tab.as_str()).is_some_and(|t| {
                let current_container = t.container_id.as_ref().map(ToString::to_string);
                t.profile_id == profile
                    && current_container.as_deref() == container.as_deref()
                    && ardia_ui::content::toolbar_menus::site_origin(&t.url)
                        .is_some_and(|current_origin| current_origin == origin)
            });
            if same {
                if outcome.is_some() {
                    me.send(HostCommand::Reload(tab.clone(), false));
                }
                me.note_site_cleared(&tab, note);
            }
        });
    }

    fn note_leaving_new_tab(&self, tab: &TabId) {
        let from_new_tab = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| t.url.is_empty());
        let mut bridge = self.bridge.lock();
        let runtime = bridge.runtime_mut(tab);
        let shown = runtime.new_tab_shown.take().is_some();
        runtime.back_to_new_tab |= from_new_tab || shown;
    }

    fn show_new_tab_behind(&self, tab: &TabId) -> bool {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return false;
        };
        let mut bridge = self.bridge.lock();
        let Some(runtime) = bridge.tab_runtime.get_mut(tab) else {
            return false;
        };
        if listed.live.can_go_back
            || listed.url.is_empty()
            || runtime.new_tab_shown.is_some()
            || !runtime.back_to_new_tab
        {
            return false;
        }
        runtime.new_tab_shown = Some((
            listed.url.clone(),
            listed.title.clone(),
            listed.favicon.clone(),
        ));
        drop(bridge);
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(String::new()),
                title: Some(String::new()),
                favicon: Some(None),
                ..PageUpdate::default()
            },
        });
        true
    }

    fn hide_new_tab(&self, tab: &TabId) -> bool {
        let Some((url, title, favicon)) = self
            .bridge
            .lock()
            .tab_runtime
            .get_mut(tab)
            .and_then(|runtime| runtime.new_tab_shown.take())
        else {
            return false;
        };
        self.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some(url),
                title: Some(title),
                favicon: Some(favicon),
                ..PageUpdate::default()
            },
        });
        true
    }
}

impl AppCoordinator {
    fn answer_password_prompt(
        &self,
        tab: TabId,
        generation: Option<u64>,
        action: PasswordPromptAction,
        username: Option<String>,
        password: Option<String>,
    ) {
        if self.webkit_resolve_password(&tab, action, username.as_deref(), password.as_deref()) {
            if self.bridge.lock().prompts.clear_password(&tab) {
                self.publish_prompts(&tab);
            }
            return;
        }
        let Some(shown) = self.bridge.lock().prompts.shown_password(&tab) else {
            log::info!("{tab} shows no password prompt to answer");
            return;
        };
        if generation.is_some_and(|clicked| clicked != shown.generation()) {
            ardia_telemetry::counts::count("prompt_answers_refused");
            log::info!("{tab}'s password prompt changed before the answer arrived");
            return;
        }
        if self.engine_tab_refuses(&tab, "answer the password prompt", |engine, id| {
            engine.resolve_shown_password_prompt(
                id,
                &shown,
                action,
                username.as_deref(),
                password.as_deref(),
            )
        }) {
            ardia_telemetry::counts::count("prompt_answers_refused");
            return;
        }
        if self.bridge.lock().prompts.clear_password(&tab) {
            self.publish_prompts(&tab);
        }
    }
}

impl AppCoordinator {
    fn sleep_tabs_from_menu(&self, tabs: Vec<TabId>) {
        self.bridge.lock().lifecycle.note_menu_sleeps(
            &tabs,
            ardia_state::store::now_ms(),
            crate::counted::token(),
        );
        self.dispatch(Action::SleepTabs { tabs });
    }

    fn go_back(&self, tab: TabId) {
        if self.back_from_internal_page(&tab) || self.go_back_across_engines(&tab) {
            return;
        }
        if self.show_new_tab_behind(&tab) {
            return;
        }
        if self.webkit_go_back(&tab) {
            return;
        }
        self.with_engine_tab(&tab, "go back", |engine, id| engine.go_back(id));
    }

    fn reload(&self, tab: TabId, ignore_cache: bool) {
        if self.reload_internal_page(&tab) {
            return;
        }
        self.note_reload(&tab);
        if self.webkit_reload(&tab, ignore_cache) {
            return;
        }
        let Some(engine_tab) = self.engine_tab(&tab) else {
            self.retry_unmaterialized_tab(&tab, ignore_cache);
            return;
        };
        let Some(engine) = self.engine() else {
            log::debug!("{tab} has no page yet to reload");
            return;
        };
        let result = if ignore_cache {
            engine.reload_ignoring_cache(engine_tab)
        } else {
            engine.reload(engine_tab)
        };
        match result {
            Ok(()) => {
                self.bridge.lock().set_hard_reload_on_bind(&tab, false);
            }
            Err(ardia_engine::EngineError::Failed(message))
                if message.contains("still opening") =>
            {
                self.bridge
                    .lock()
                    .set_hard_reload_on_bind(&tab, ignore_cache);
            }
            Err(problem) if problem.is_gone() => {
                let eligible = self.store.read(|state| {
                    state.tab(tab.as_str()).is_some_and(|listed| {
                        !listed.page.is_asleep()
                            && !matches!(
                                listed.page.kind,
                                ardia_state::model::PageKind::Frozen { .. }
                            )
                    })
                });
                self.bridge
                    .lock()
                    .set_hard_reload_on_bind(&tab, ignore_cache && eligible);
            }
            Err(problem) => {
                log::warn!("{tab} couldn't reload: {problem}");
            }
        }
    }

    fn find_in_page(&self, tab: TabId, query: String, forward: bool) {
        let state = self.store.snapshot();
        let current = state
            .tab(tab.as_str())
            .map(|t| t.live.find.clone())
            .unwrap_or_default();
        let fresh = current.query != query;
        self.dispatch(Action::SetFind {
            tab: tab.clone(),
            find: FindState {
                open: true,
                query: query.clone(),
                count: if fresh { None } else { current.count },
                ..current
            },
        });
        if self.webkit_find(&tab, &query, forward) {
        } else if query.is_empty() {
            self.with_engine_tab(&tab, "stop finding", |engine, id| engine.stop_finding(id));
        } else {
            self.with_engine_tab(&tab, "find", |engine, id| engine.find(id, &query, forward));
        }
    }

    fn stop_finding(&self, tab: TabId) {
        if !self.webkit_stop_finding(&tab) {
            self.with_engine_tab(&tab, "stop finding", |engine, id| engine.stop_finding(id));
        }
        self.dispatch(Action::SetFind {
            tab,
            find: FindState::default(),
        });
    }

    fn toggle_devtools(&self, tab: TabId) {
        if self.runs_in_webkit(&tab) {
            let _ = crate::app_commands::show_web_inspector(
                &tab,
                crate::webkit::page_file::InspectorPanel::Toggle,
            );
            return;
        }
        let open = self.devtools_open(&tab);
        self.with_engine_tab(&tab, "toggle DevTools", |engine, id| {
            if open {
                engine.close_devtools(id)
            } else {
                engine.show_devtools(id)
            }
        });
    }

    fn enter_pip(&self, tab: TabId) {
        if self.webkit_set_pip(&tab, true, false) {
            return;
        }
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab), self.engine()) else {
            return;
        };
        let reply = engine.enter_pip(engine_tab, press_clock_seconds());
        self.spawn(async move {
            if let Err(problem) = reply.await {
                log::debug!("picture in picture didn't start: {problem}");
            }
        });
    }

    fn share_tab(&self, tab: TabId) {
        let state = self.store.snapshot();
        let Some(url) = state
            .tab(tab.as_str())
            .map(|t| t.url.clone())
            .filter(|url| !url.is_empty())
        else {
            return;
        };
        self.share_url(&tab, &url);
    }

    fn download_command(&self, download_id: String, command: DownloadCommand) {
        let profile_dir = self
            .store
            .snapshot()
            .downloads
            .get(&download_id)
            .and_then(|d| d.profile.clone())
            .unwrap_or_default();
        self.command_download(download_id, profile_dir, command);
    }

    fn resolve_autofill_prompt(&self, tab: TabId, prompt_id: i64, action: AutofillPromptAction) {
        if self.webkit_resolve_autofill(&tab, prompt_id, action) {
            return;
        }
        if self.engine_tab_refuses(&tab, "answer autofill", |engine, id| {
            engine.resolve_autofill_prompt(id, prompt_id, action)
        }) {
            ardia_telemetry::counts::count("prompt_answers_refused");
            return;
        }
        if self
            .bridge
            .lock()
            .prompts
            .clear_autofill(&tab, Some(prompt_id))
        {
            self.publish_prompts(&tab);
        }
    }

    fn exit_page_full_screen(&self, tab_id: TabId) {
        if crate::webkit::page::has(&tab_id) {
            crate::webkit::page::exit_fullscreen(&tab_id);
            return;
        }
        self.with_engine_tab(&tab_id, "leave full screen", |engine, tab| {
            engine.tab_command(tab, ardia_engine::TabCommand::ExitFullscreen)
        });
    }
}

impl UiHost for AppCoordinator {
    fn store(&self) -> &Arc<BrowserStore> {
        &self.store
    }

    fn dispatch(&self, action: Action) {
        if let Action::SetPopover {
            window,
            popover: Some(_),
        } = &action
        {
            self.close_popup(window);
        }
        if let Action::ActivateTab { tab } = &action {
            crate::launch_journey::note_switch_asked(&self.store.snapshot(), tab);
        }
        let asked_at = ardia_telemetry::ids::now_ms();
        let blank_tab = matches!(&action, Action::NewTab { tab, .. } if tab.url.is_none());
        let name = action_name(&action);
        match self.dispatch_action(action) {
            Ok(outcome) if blank_tab => {
                if let Some(tab) = outcome.tab {
                    ardia_telemetry::journeys::begin_new_tab(
                        tab.as_str(),
                        asked_at,
                        ardia_telemetry::ids::now_ms(),
                    );
                }
            }
            Ok(_) => {}
            Err(problem) => log::debug!("{name} changed nothing: {problem}"),
        }
    }

    fn pop_out_top_app(&self, source: Arc<ardia_state::tabs::Tab>) {
        top_app::pop_out(self, source);
    }

    fn send(&self, cmd: HostCommand) {
        match cmd {
            HostCommand::SleepTabsFromMenu(tabs) => self.sleep_tabs_from_menu(tabs),
            HostCommand::Navigate(_window, tab, input) => {
                ardia_telemetry::journeys::begin_navigate(
                    tab.as_str(),
                    ardia_telemetry::ids::now_ms(),
                );
                if let Some(runtime) = self.bridge.lock().tab_runtime.get_mut(&tab) {
                    runtime.new_tab_shown = None;
                }
                self.dispatch(Action::Navigate { tab, input });
            }
            HostCommand::GoBack(tab) => self.go_back(tab),
            HostCommand::GoForward(tab) => {
                if self.hide_new_tab(&tab) || self.webkit_go_forward(&tab) {
                    return;
                }
                self.with_engine_tab(&tab, "go forward", |engine, id| engine.go_forward(id));
            }
            HostCommand::GoToOffset(tab, offset) => self.go_to_offset_in(&tab, offset),
            HostCommand::Reload(tab, ignore_cache) => self.reload(tab, ignore_cache),
            HostCommand::StopLoading(tab) => {
                self.bridge.lock().set_hard_reload_on_bind(&tab, false);
                if self.internal_page_of(&tab).is_some() || self.webkit_stop(&tab) {
                    return;
                }
                self.with_engine_tab(&tab, "stop", |engine, id| engine.stop(id));
            }
            HostCommand::RecoverCrashedPage(tab) => {
                self.recover_crashed(&tab);
                self.reload(tab, false);
            }
            HostCommand::ResolveUnresponsive(tab, exit) => self.resolve_unresponsive_in(&tab, exit),
            HostCommand::SetMuted(tab, muted) => self.dispatch(Action::SetMuted { tab, muted }),
            HostCommand::SetZoom(tab, factor) => {
                self.dispatch(Action::SetZoom { tab, zoom: factor })
            }
            HostCommand::ZoomStep(tab, direction) => {
                let direction = direction.clamp(-1, 1);
                if self.webkit_zoom_step(&tab, direction) {
                    return;
                }
                self.with_engine_tab(&tab, "zoom", |engine, id| engine.zoom_step(id, direction));
            }
            HostCommand::FindInPage {
                tab,
                query,
                forward,
            } => self.find_in_page(tab, query, forward),
            HostCommand::ReplaceInPage {
                tab,
                query,
                replacement,
                all,
            } => self.replace_in_tab(tab, query, replacement, all),
            HostCommand::StopFinding(tab) => self.stop_finding(tab),
            HostCommand::ToggleDevTools(tab) => self.toggle_devtools(tab),
            HostCommand::ShowDevToolsPanel(tab, panel) => {
                if let Err(problem) = self.show_devtools_for(&tab, panel) {
                    log::debug!("DevTools didn't open its panel: {problem}");
                }
            }
            HostCommand::EnterPip(tab) => self.enter_pip(tab),
            HostCommand::ToggleMediaPip(tab) => self.toggle_pip_for(tab),
            HostCommand::Media(tab, action) => self.run_media_action(tab, action),
            HostCommand::DismissPlayer(tab) => self.dismiss_media_player(&tab),
            HostCommand::ShareTab(tab) => self.share_tab(tab),
            HostCommand::CopyScreenshot(tab) => {
                if let Err(why) = self.capture_visible_page_in(&tab) {
                    log::warn!("copy screenshot refused: {why}");
                }
            }
            HostCommand::Download(id, command) => self.download_command(id, command),
            HostCommand::OpenDownload(path) => drop(self.open_download_file(&path)),
            HostCommand::ToggleOpenWhenDone(id) => self.toggle_opening_when_done(id),
            HostCommand::RevealPath(path) => {
                crate::native_ui::reveal_path(&path);
            }
            HostCommand::OpenPath(path) => {
                self.open_file_path(&path);
            }
            HostCommand::OpenFile(window) => {
                if let Err(problem) = self.choose_files_to_open(Some(window)) {
                    log::debug!("Open File didn't start: {problem}");
                }
            }
            HostCommand::ResolvePermission {
                request,
                result,
                remember,
            } => self.resolve_request(&request, result, remember),
            HostCommand::ResolvePasswordPrompt {
                tab,
                generation,
                action,
                username,
                password,
            } => self.answer_password_prompt(tab, generation, action, username, password),
            HostCommand::ResolveAutofillPrompt {
                tab,
                prompt,
                action,
            } => self.resolve_autofill_prompt(tab, prompt, action),
            HostCommand::Page(tab, command) => {
                if let Err(problem) = self.run_page_command(&tab, command) {
                    log::debug!("{command:?} didn't run: {problem}");
                }
            }
            HostCommand::JumpToSelection(tab) => self.jump_to_selection_in(&tab),
            HostCommand::ClearSiteData(tab) => self.clear_site_data_of(tab),
            HostCommand::ExitPageFullScreen(tab) => self.exit_page_full_screen(tab),
            HostCommand::RunBookmarklet(tab, url) => self.run_bookmarklet_in(&tab, &url),
            HostCommand::RefreshSitePanel(tab) => self.refresh_site_panel_for(tab),
            HostCommand::SiteAnswer(tab, answer) => self.site_answer_for(tab, answer),
            HostCommand::ToggleReader(tab) => self.toggle_reader_in(&tab),
        }
    }

    fn note_typed_navigation(&self, tab: &TabId, url: &str) {
        self.note_typed_intent(tab, url);
    }

    fn note_bar_load(&self, tab: &TabId) {
        self.note_load_focus(tab, crate::load_focus::LoadFrom::Bar);
    }

    fn is_launch_card(&self, tab: &TabId) -> bool {
        self.bridge.lock().runtime(tab).launch_card
    }

    fn page_holds_pointer(&self, tab_id: &TabId) -> bool {
        self.engine_tab(tab_id).is_some_and(|tab| {
            crate::pointer_hold::HOLDS
                .lock()
                .is_ok_and(|holds| holds.holds(tab))
        })
    }

    fn back_to_new_tab(&self, tab_id: &TabId) -> bool {
        self.bridge.lock().runtime(tab_id).back_to_new_tab
    }

    fn page_full_screen_takes_window(&self, tab_id: &TabId) -> bool {
        !crate::webkit::page::has(tab_id)
    }

    fn window_transitions(&self, window_id: &WindowId) -> u64 {
        self.engine_window(window_id)
            .and_then(|engine_window| self.hosted_native_window(engine_window))
            .map_or(0, |native| {
                crate::acted_full_screen::transitions(native.handle())
            })
    }

    fn cover_page(
        &self,
        tab_id: TabId,
        keep_shape: bool,
    ) -> futures::channel::oneshot::Receiver<Option<u64>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab_id), self.engine()) else {
            let _ = tx.send(None);
            return rx;
        };
        let reply = engine.cover_page(engine_tab, keep_shape);
        self.spawn(async move {
            let _ = tx.send(reply.await.ok().flatten());
        });
        rx
    }

    fn uncover_page(&self, tab_id: TabId, cover: u64, fade: bool) {
        if let (Some(engine_tab), Some(engine)) = (self.engine_tab(&tab_id), self.engine()) {
            let _ = engine.uncover_page(engine_tab, cover, fade);
        }
    }

    fn page_draw_state(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<ardia_ui::host::PageDrawState>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let reply = self.evaluate_page(&tab_id, PAGE_DRAW_STATE_SCRIPT);
        self.spawn(async move {
            let drawn = reply.await.and_then(|value| {
                let list = value.as_array()?;
                Some(ardia_ui::host::PageDrawState {
                    width: list.first()?.as_f64()?,
                    height: list.get(1)?.as_f64()?,
                    full_screen: list.get(2)?.as_bool()?,
                })
            });
            let _ = tx.send(drawn);
        });
        rx
    }

    fn move_window_to_display(&self, window_id: WindowId, display: String) {
        if !self.config.hosts_native_windows {
            return;
        }
        let (Some(engine_window), Some(engine)) = (self.engine_window(&window_id), self.engine())
        else {
            return;
        };
        if let Ok(native) = engine.native_window_handle(engine_window) {
            crate::acted_full_screen::move_to_display(native.handle(), display);
        }
    }

    fn act_window_full_screen(&self, window_id: WindowId, on: bool) {
        let (Some(engine_window), Some(engine)) = (self.engine_window(&window_id), self.engine())
        else {
            return;
        };
        if let Err(problem) = engine.set_acted_fullscreen(engine_window, on) {
            log::debug!("{window_id} couldn't act out full screen: {problem}");
        }
        if self.config.hosts_native_windows
            && let Ok(native) = engine.native_window_handle(engine_window)
        {
            crate::acted_full_screen::act(native.handle(), on);
        }
    }

    fn new_tab_shown(&self, tab_id: &TabId) -> bool {
        self.bridge.lock().runtime(tab_id).new_tab_shown.is_some()
    }

    fn replace_note(&self, tab: &TabId) -> Option<ardia_ui::host::ReplaceNote> {
        self.replace_note_of(tab)
    }

    fn run_app_command(&self, window: WindowId, command: &str) {
        if let Err(problem) = self.run_command_at(command, None, Some(window), None) {
            log::debug!("{command} didn't run: {problem}");
        }
    }

    fn page_engine_command(&self, command: ardia_ui::host::PageEngineCommand) {
        use ardia_ui::host::PageEngineCommand;
        match command {
            PageEngineCommand::OpenIn { tab, engine } => {
                self.open_page_in_engine(&tab, engine, Some(Some(engine)), true);
            }
            PageEngineCommand::Toggle(tab) => self.toggle_engine_of(&tab),
            PageEngineCommand::Reset(tab) => {
                let state = self.store.snapshot();
                let url = state
                    .tab(tab.as_str())
                    .map(|tab| ardia_state::engines::current_url(tab).to_owned())
                    .unwrap_or_default();
                let engine = ardia_state::engines::recommended_engine_for(&state.settings, &url);
                self.open_page_in_engine(&tab, engine, Some(None), true);
            }
            PageEngineCommand::SetMode(mode) => self.change_engine_mode(mode),
        }
    }

    fn retiring_page(&self, tab_id: TabId) -> Option<ardia_ui::host::RetiringPage> {
        self.retiring_page_of(&tab_id)
    }

    fn resize_ack_latency(&self, tab_id: &TabId) -> Option<std::time::Duration> {
        let bridge = self.bridge.lock();
        bridge.resize_acks.latest(*bridge.tabs.by_left(tab_id)?)
    }

    fn engine_mode_switching(&self) -> bool {
        self.engine_mode_pending().is_some()
    }

    fn offers_engine_choice(&self) -> bool {
        self.offers_webkit()
    }

    fn offers_calendar(&self) -> bool {
        crate::calendar::has_system_source()
    }

    fn offers_global_shortcut(&self) -> bool {
        crate::global_hotkey::WORKS_FROM_OTHER_APPS
    }

    fn webkit_passkey_access(&self) -> ardia_ui::settings::engines::PasskeyAccess {
        self.webkit_passkey_access_now()
    }

    fn request_webkit_passkey_access(&self) {
        self.request_passkey_access();
    }

    fn webkit_passkey_requesting(&self) -> bool {
        self.passkey_request_pending()
    }

    fn tab_native_views(&self, tab_id: TabId) -> Option<HostTabView> {
        self.tab_views(&tab_id)
    }

    fn tracks_page_slots(&self) -> bool {
        self.engine()
            .is_some_and(|engine| engine.app_owns_windows())
    }

    fn page_slots(
        &self,
        window: WindowId,
        frames: Vec<(TabId, Rect)>,
        holes: Vec<(TabId, ardia_engine::PageHole)>,
    ) {
        if self.is_shutting_down() || self.store.snapshot().window(window.as_str()).is_none() {
            return;
        }
        let holes = if self.engine().is_some_and(|engine| {
            matches!(
                engine.backend(),
                ardia_engine::EngineBackend::Windows | ardia_engine::EngineBackend::Linux
            )
        }) {
            holes
        } else {
            Vec::new()
        };
        let mut bridge = self.bridge.lock();
        let same_holes = bridge
            .page_holes
            .get(&window)
            .map_or(holes.is_empty(), |known| known == &holes);
        if bridge.page_slots.get(&window) == Some(&frames) && same_holes {
            return;
        }
        bridge.page_slots.insert(window.clone(), frames);
        if holes.is_empty() {
            bridge.page_holes.remove(&window);
        } else {
            bridge.page_holes.insert(window, holes);
        }
        drop(bridge);
        self.mark_dirty();
    }

    fn set_mounted_viewports(&self, window: WindowId, mut tabs: Vec<TabId>) {
        if self.is_shutting_down() {
            return;
        }
        let mut seen = std::collections::HashSet::new();
        tabs.retain(|tab| seen.insert(tab.clone()));
        tabs.truncate(ardia_ui::window::viewports::MAX_VIEWPORTS_PER_WINDOW);
        let mut bridge = self.bridge.lock();
        let known = bridge.mounted_viewports.get(&window);
        if known.map_or(tabs.is_empty(), |known| *known == tabs) {
            return;
        }
        if tabs.is_empty() {
            bridge.mounted_viewports.remove(&window);
        } else {
            bridge.mounted_viewports.insert(window, tabs);
        }
        drop(bridge);
        self.mark_dirty();
    }

    fn set_chrome_recoverable(&self, window: WindowId, recoverable: bool) {
        if self.is_shutting_down() {
            return;
        }
        let mut bridge = self.bridge.lock();
        if recoverable {
            bridge.chrome_recoverable.insert(window);
        } else {
            bridge.chrome_recoverable.remove(&window);
        }
    }

    fn devtools_layout(
        &self,
        tab_id: TabId,
        size: [f32; 2],
    ) -> Option<ardia_engine::DevToolsLayout> {
        if !self.devtools_open(&tab_id) {
            return None;
        }
        let engine_tab = self.engine_tab(&tab_id)?;
        let engine = self.engine()?;
        engine
            .devtools_layout(
                engine_tab,
                ardia_engine::Size {
                    width: f64::from(size[0]),
                    height: f64::from(size[1]),
                },
            )
            .ok()
    }

    fn page_frame(&self, tab_id: &TabId) -> Option<ardia_engine::PageFrame> {
        if let Some(frame) = crate::webkit::page::page_frame(tab_id) {
            return Some(frame);
        }
        if self.backend != EngineBackend::Mac {
            return None;
        }
        let engine_tab = self.engine_tab(tab_id)?;
        let side = self.side.get()?;
        let engine = self.engine()?;
        let side = side.borrow();
        let view = side.views.get(&engine_tab)?;
        engine.page_frame(view).ok()
    }

    fn icon_theme_for(&self, tab_id: TabId) -> Option<IconTheme> {
        let state = self.store.snapshot();
        let tab = state.tab(tab_id.as_str())?;
        let face = ardia_ui::primitives::favicon::pinned_tile_face(tab);
        if let Some(theme) = self.resting_icon_theme(tab, face.as_ref()) {
            return Some(theme);
        }
        if face.is_some() {
            return Some(IconTheme::Default);
        }
        let cached = self.bridge.lock().tab_icon_theme(&tab_id);
        cached.or(tab.live.icon_theme)
    }

    fn toast_command(&self, command: &str) -> bool {
        if command == ardia_ui::popovers::toast::ENGINE_VIDEO_SETTINGS_ACTION {
            crate::webkit::telemetry::note_engine_mode_video_notice(true);
            self.effect(ShellEffect::OpenSettings(Some(
                ardia_ui::settings::SettingsDestination::pane(
                    ardia_ui::settings::rows::Pane::General,
                ),
            )));
            return true;
        }
        crate::config_problems::toast_command(command)
            || crate::gpu_access::toast_command(self, command)
            || self.password_app_toast_command(command)
            || self.busy_toast_command(command)
            || self.quote_link_command(command)
            || self.capture_toast_command(command)
    }

    fn toast_copied_url(&self, tab: TabId, message: String) -> bool {
        self.toast_copied_url_of(tab, message)
    }

    fn awaits_first_page(&self, tab: &TabId) -> bool {
        let shown = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| !t.url.is_empty() && t.url != "about:blank");
        shown
            && self
                .engine_tab(tab)
                .zip(self.engine())
                .and_then(|(engine_tab, engine)| engine.tab_info(engine_tab).ok())
                .is_some_and(|info| info.loading && info.committed_initial)
    }

    fn extension_command(&self, command: ardia_ui::host::ExtensionCommand) {
        use ardia_ui::host::ExtensionCommand;
        match command {
            ExtensionCommand::ExecuteAction { tab, extension_id } => {
                self.run_extension_action(&tab, &extension_id);
            }
            ExtensionCommand::SetPinned {
                window,
                extension_id,
                pinned,
            } => self.pin_extension(&window, &extension_id, pinned),
            ExtensionCommand::ClosePopup(window) => self.close_popup(&window),
            ExtensionCommand::Remove {
                window,
                extension_id,
            } => self.uninstall_extension(&window, &extension_id),
            ExtensionCommand::Move {
                window,
                extension_id,
                to,
            } => self.reorder_extension(&window, &extension_id, to),
            ExtensionCommand::ToggleSidePanel {
                window,
                extension_id,
            } => self.flip_side_panel(&window, &extension_id),
            ExtensionCommand::CloseSidePanel(window) => self.close_side_panel_on_tab(&window),
            ExtensionCommand::ResolveInstall {
                request_id,
                accepted,
            } => self.answer_install(&request_id, accepted),
            ExtensionCommand::SetPinDialog { window, open } => {
                let changed = {
                    let mut bridge = self.bridge.lock();
                    if open {
                        bridge.pin_dialogs.insert(window)
                    } else {
                        bridge.pin_dialogs.remove(&window)
                    }
                };
                if changed {
                    self.signal.emit(HostTopics::EXTENSIONS);
                }
            }
            ExtensionCommand::InstallCrx { window, path } => {
                self.install_dropped_crx(&window, &path);
            }
        }
    }

    fn open_little_ardia_in_main(&self, window_id: WindowId) {
        self.dispatch(Action::PromoteLittleArdia { window: window_id });
    }

    fn open_onboarding_picker(&self) {
        self.effect(ShellEffect::OpenOnboardingPicker);
    }

    fn open_utility_window(&self, kind: UtilityWindowKind) {
        self.effect(ShellEffect::OpenUtility(kind));
    }

    fn request_window_close(&self, window_id: WindowId) {
        self.dispatch(Action::CloseWindow { window: window_id });
    }

    fn favicon_image(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        AppCoordinator::favicon_image(self, profile, url)
    }

    fn pinned_backdrop(
        &self,
        icon: &ardia_ui::primitives::favicon::Favicon,
        look: ardia_ui::host::PinnedBackdrop,
    ) -> Option<Arc<gpui::RenderImage>> {
        AppCoordinator::pinned_backdrop(self, icon, look)
    }

    fn warm_pinned_backdrop(&self, icon: &ardia_ui::primitives::favicon::Favicon, dark: bool) {
        AppCoordinator::warm_pinned_backdrop(self, icon, dark)
    }

    fn has_retired_backdrops(&self) -> bool {
        AppCoordinator::has_retired_backdrops(self)
    }

    fn take_retired_backdrops(&self) -> Vec<Arc<gpui::RenderImage>> {
        AppCoordinator::take_retired_backdrops(self)
    }

    fn favicon_inker(&self, url: &str) -> Option<ardia_ui::primitives::favicon::FaviconInker> {
        AppCoordinator::favicon_inker(self, url)
    }

    fn live(&self) -> Option<Arc<ardia_state::live::LiveState>> {
        crate::live::hub().map(|hub| hub.snapshot())
    }

    fn live_command(&self, command: ardia_state::live::LiveCommand) {
        if let Some(hub) = crate::live::hub() {
            hub.command(command);
        }
    }

    fn report(&self) -> Option<Arc<ardia_ui::report::state::ReportView>> {
        crate::report::hub().map(|hub| hub.view())
    }

    fn report_command(&self, command: ardia_ui::report::state::ReportCommand) {
        self.start_report().command(command);
    }

    fn report_record(&self, window: &mut gpui::Window, cx: &mut gpui::App) {
        let hub = std::sync::Arc::clone(self.start_report());
        let Some(me) = self.weak().upgrade() else {
            return;
        };
        let host: std::sync::Arc<dyn ardia_ui::host::UiHost> = me;
        #[cfg(target_os = "macos")]
        crate::recorder::start(&hub, host, window, cx);
        #[cfg(not(target_os = "macos"))]
        let _ = (hub, host, window, cx);
    }

    fn report_player(&self, path: Option<&str>) -> Option<ardia_engine::NativeViewHandle> {
        #[cfg(target_os = "macos")]
        {
            match path {
                Some(path) => crate::recorder::open_player(path),
                None => {
                    crate::recorder::close_player();
                    None
                }
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            None
        }
    }

    fn calendar(&self) -> Option<Arc<ardia_ui::live::CalendarView>> {
        crate::calendar::hub().map(|hub| hub.view())
    }

    fn calendar_command(&self, command: ardia_ui::live::CalendarCommand) {
        if let Some(hub) = crate::calendar::hub() {
            hub.command(command);
        }
    }

    fn live_status_text(&self, folder: &str) -> String {
        crate::live::hub().map_or_else(String::new, |hub| hub.status_text(folder))
    }

    fn symbol_image(
        &self,
        request: ardia_ui::icon_picker::symbols::SymbolRequest<'_>,
    ) -> Option<Arc<gpui::Image>> {
        crate::symbols::symbol_image(request)
    }

    fn start_dictation(&self) {
        crate::ntp_extras::start_dictation();
    }

    fn power_up_frame(
        &self,
        request: &ardia_ui::ntp::power_up::PowerUpRequest,
    ) -> Option<ardia_ui::ntp::power_up::PowerUpFrame> {
        crate::power_up::frame(request)
    }

    fn search_suggestions(
        &self,
        profile_id: ProfileId,
        url: String,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        self.fetch_search_suggestions(&profile_id, url)
    }

    fn ntp_extras(&self) -> ardia_state::ntp_extras::NtpExtras {
        self.config
            .data_dir
            .as_deref()
            .map(crate::ntp_extras::extras)
            .unwrap_or_default()
    }

    fn sharing(&self) -> bool {
        self.config
            .data_dir
            .as_deref()
            .is_some_and(crate::ntp_extras::sharing)
    }

    fn set_sharing(
        &self,
        on: bool,
        source: ardia_telemetry::SharingSource,
        placement: Option<ardia_telemetry::AskPlacement>,
    ) {
        crate::webkit::telemetry::set_allowed(on);
        if let Some(dir) = self.config.data_dir.as_deref() {
            crate::ntp_extras::set_sharing(dir, on, source, placement);
        }
    }

    fn default_browser(&self) -> Option<bool> {
        let coordinator = self.weak();
        crate::system_probe::cached_default_browser(move || {
            if let Some(coordinator) = coordinator.upgrade() {
                coordinator.post(|coordinator| {
                    coordinator
                        .signal
                        .emit(ardia_ui::host_data::HostTopics::SYNC);
                });
            }
        })
    }

    fn make_default_browser(&self) {
        let consent = ardia_telemetry::counts::consent_in_scope();
        ardia_telemetry::counts::add_for(consent.as_ref(), "default_browser_prompts_opened", 1);
        if !self.config.background {
            let coordinator = self.weak();
            crate::system_probe::make_default_browser(move || {
                if crate::system_probe::reprobe_default_browser() {
                    ardia_telemetry::counts::add_for(
                        consent.as_ref(),
                        "default_browser_prompts_accepted",
                        1,
                    );
                }
                if let Some(coordinator) = coordinator.upgrade() {
                    coordinator.post(|coordinator| {
                        coordinator
                            .signal
                            .emit(ardia_ui::host_data::HostTopics::SYNC);
                    });
                }
            });
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
    }

    fn open_at_login(&self) -> Option<ardia_ui::LoginItemState> {
        let coordinator = self.weak();
        let item = crate::system_probe::cached_login_item(move || {
            if let Some(coordinator) = coordinator.upgrade() {
                coordinator.post(|coordinator| {
                    coordinator
                        .signal
                        .emit(ardia_ui::host_data::HostTopics::SYNC);
                });
            }
        })?;
        Some(ardia_ui::LoginItemState {
            on: item.shown_on(),
            needs_approval: item == crate::system_probe::LoginItem::RequiresApproval,
        })
    }

    fn settings_value(
        &self,
        query: &ardia_ui::settings::data::SettingsQuery,
    ) -> Option<serde_json::Value> {
        self.settings_value_of(query)
    }

    fn settings_revision(&self, query: &ardia_ui::settings::data::SettingsQuery) -> Option<u64> {
        self.settings_revision_of(query)
    }

    fn settings_call(
        &self,
        call: ardia_ui::settings::data::SettingsCall,
    ) -> ardia_ui::settings::data::CallReply {
        self.run_settings_call(call)
    }

    fn app_icon_count(&self) -> usize {
        crate::app_icon_choice::VARIANTS.len()
    }

    fn app_icons(&self) -> Vec<ardia_ui::AppIconChoice> {
        crate::app_icon_choice::VARIANTS
            .iter()
            .map(|variant| ardia_ui::AppIconChoice {
                id: variant.id.to_owned(),
                name: variant.name.to_owned(),
                flat: variant.flat,
                preview: crate::app_icon_choice::preview(variant.id),
            })
            .collect()
    }

    fn current_app_icon(&self) -> Option<String> {
        Some(crate::app_icon_choice::current().to_owned())
    }

    fn set_app_icon(&self, id: String) {
        crate::app_icon_choice::set(&id, true);
        #[cfg(not(target_os = "macos"))]
        self.effect(ShellEffect::ApplyAppIcon);
        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
    }

    fn app_icon_note(&self) -> Option<&'static str> {
        crate::app_icon_choice::note()
    }

    fn about(&self) -> Option<ardia_ui::AboutInfo> {
        Some(ardia_ui::AboutInfo {
            app_version: crate::cli::current_app_version(),
            chromium_version: self
                .engine()
                .and_then(|engine| engine.chromium_version().ok()),
        })
    }

    fn profile_flags(&self, profile: &ProfileId) -> Option<ardia_ui::ProfileFlags> {
        self.engine_profile_flags(profile)
    }

    fn set_profile_flag(&self, profile: ProfileId, flag: ardia_ui::ProfileFlagKind, on: bool) {
        self.write_profile_flag(&profile, flag, on);
    }

    fn plugin_folder(&self) -> Option<String> {
        let manager = self.plugins_v3()?;
        let [_, (config_root, _)] = manager.roots();
        Some(config_root.to_string_lossy().into_owned())
    }

    fn access_disclosures(&self) -> Vec<ardia_ui::plugins::disclosure::AccessDisclosure> {
        self.plugins_v3()
            .map(|manager| manager.disclosures())
            .unwrap_or_default()
    }

    fn set_access_toggle(&self, change: ardia_ui::plugins::disclosure::AccessChange) {
        if let Some(manager) = self.plugins_v3() {
            manager.set_toggle(&change.plugin, change.toggle, change.on, &change.reviewed);
        }
    }

    fn plugin_rows(&self) -> Vec<ardia_ui::host::PluginRow> {
        let v3 = self.plugins_v3();
        let route = plugin_route(v3.as_ref());
        route
            .user_plugins()
            .into_iter()
            .filter_map(|name| route.detail(&name))
            .map(|detail| ardia_ui::host::PluginRow {
                name: detail.name,
                active: detail.active,
                problems: detail.problems,
            })
            .collect()
    }

    fn turn_plugin_off(&self, name: String) {
        let controls = self.is_control_plugin(&name);
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).turn_off(&name);
        if controls {
            self.stop_program_control_now();
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
    }

    fn turn_plugin_on(&self, name: String, reviewed: String) {
        let v3 = self.plugins_v3();
        if self.is_control_plugin(&name) {
            if v3.is_some_and(|manager| manager.turn_on_installed_official(&name, Some(&reviewed)))
            {
                self.set_control_by_user(true);
                self.sync_control_server();
            }
        } else {
            plugin_route(v3.as_ref()).turn_on(&name, &reviewed);
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
    }

    fn plugin_programs(&self) -> Vec<ardia_ui::plugins::model::PluginPrograms> {
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).plugin_programs()
    }

    fn relink_programs(&self, plugin: &str) -> Result<(), String> {
        let v3 = self.plugins_v3();
        let outcome = plugin_route(v3.as_ref()).relink_programs(plugin);
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
        outcome
    }

    fn download_settings(&self, profile: &ProfileId) -> Option<ardia_ui::DownloadSettings> {
        self.cached_download_settings(profile)
    }

    fn set_download_settings(
        &self,
        profiles: Vec<ProfileId>,
        folder: Option<String>,
        ask_where_to_save: Option<bool>,
    ) {
        self.write_download_settings(profiles, folder, ask_where_to_save);
    }

    fn app_links(
        &self,
        profile: &ProfileId,
    ) -> Option<Vec<ardia_ui::settings::automations::AppLink>> {
        self.app_links_for(profile)
    }

    fn remove_app_link(&self, profile: ProfileId, origin: String, scheme: String) {
        self.drop_app_link(profile, origin, scheme);
    }

    fn recent_source_apps(&self) -> Vec<ardia_state::air_traffic::SourceApp> {
        self.recent_link_apps()
    }

    fn live_connect(
        &self,
        request: ardia_ui::settings::automations::LiveConnect,
    ) -> futures::channel::mpsc::UnboundedReceiver<ardia_ui::settings::automations::ConnectProgress>
    {
        self.start_live_connect(request)
    }

    fn cancel_live_connect(&self) {
        self.stop_live_connect();
    }

    fn automation_rules(&self) -> ardia_ui::settings::automations::AutomationRulesView {
        self.automation_rules_view()
    }

    fn approve_automation_rule(&self, key: String) {
        self.approve_rule(&key);
    }

    fn revoke_automation_rule(&self, key: String) {
        self.revoke_approved_rule(&key);
    }

    fn automation_approved(&self, key: &str) -> bool {
        self.is_automation_approved(key)
    }

    fn hook_omnibox_providers(&self) -> Vec<ardia_state::omnibox::providers::PluginProvider> {
        self.hook_providers()
    }

    fn query_hook_omnibox_provider(
        &self,
        id: &str,
        text: &str,
    ) -> futures::channel::oneshot::Receiver<Vec<ardia_state::omnibox::providers::ProviderRow>>
    {
        self.query_hook_provider(id, text)
    }

    fn set_open_at_login(&self, on: bool) {
        if !self.config.background && !self.config.scratch {
            crate::system_probe::set_open_at_login(on);
        } else {
            log::info!("open-at-login: refused in a background or scratch instance");
        }
        crate::system_probe::reprobe_login_item();
        self.signal.emit(ardia_ui::host_data::HostTopics::SYNC);
    }

    fn change_ntp_extras(&self, change: ardia_state::ntp_extras::NtpExtrasChange) {
        if let Some(dir) = self.config.data_dir.as_deref() {
            crate::ntp_extras::change(dir, change);
        }
    }

    fn export_bookmarks(&self, window_id: WindowId, profile_id: ProfileId) {
        self.export_bookmarks_of(&window_id, &profile_id);
    }

    fn confirm_in_window(
        &self,
        window_id: WindowId,
        question: ardia_ui::Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.ask_in_window(&window_id, question)
    }

    fn confirm_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: ardia_ui::Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.ask_attached(window, cx, question)
    }

    fn clear_browsing_data(
        &self,
        profile_id: ProfileId,
        request: ardia_ui::ClearBrowsingData,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.clear_browsing_data_for(profile_id, request)
    }

    fn clear_container_data(
        &self,
        profile_id: ProfileId,
        container: ardia_state::ContainerId,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.clear_container_data_for(profile_id, container)
    }

    fn show_menu(
        &self,
        items: Vec<ardia_ui::NativeMenuItem>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        cfg!(target_os = "macos").then(|| self.native_menu(items))
    }

    fn native_menus(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn native_popovers(&self) -> bool {
        crate::native_popover::available() && !self.config.background
    }

    fn show_popover(
        &self,
        json: String,
    ) -> Option<futures::channel::mpsc::UnboundedReceiver<ardia_ui::native_popover::PopoverEvent>>
    {
        self.native_popovers()
            .then(|| crate::native_popover::show(&json))
            .flatten()
    }

    fn update_popover(&self, json: String) {
        crate::native_popover::update(&json);
    }

    fn close_popover(&self) {
        crate::native_popover::close();
    }

    fn prompt_in_window(
        &self,
        window: WindowId,
        prompt: ardia_ui::TextPrompt,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        Some(self.prompt_in(&window, prompt))
    }

    fn arc_themes(&self) -> futures::channel::oneshot::Receiver<Vec<ardia_ui::ArcThemeChoice>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let home = crate::import::user_home();
        let spawned = std::thread::Builder::new()
            .name("arc-themes".into())
            .spawn(move || {
                let spaces = home
                    .map(|home| crate::arc_themes::read_spaces(&home))
                    .unwrap_or_default();
                let choices = spaces
                    .into_iter()
                    .map(|space| ardia_ui::ArcThemeChoice {
                        title: space.title(),
                        swatch: crate::arc_themes::accent_rgb(&space.theme),
                        id: space.id,
                        theme: space.theme,
                    })
                    .collect();
                let _ = answer.send(choices);
            });
        if let Err(error) = spawned {
            log::warn!("couldn't start the Arc theme reader: {error}");
        }
        reply
    }

    fn page_favicon(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        AppCoordinator::page_favicon(self, profile, url)
    }

    fn page_favicon_inker(
        &self,
        profile: &ProfileId,
        url: &str,
    ) -> Option<ardia_ui::primitives::favicon::FaviconInker> {
        AppCoordinator::page_favicon_inker(self, profile, url)
    }

    fn file_icon(&self, path: &str, points: f32) -> Option<Arc<gpui::Image>> {
        self.cached_file_icon(path, points)
    }

    fn move_to_trash(
        &self,
        request: ardia_state::downloads::TrashRequest,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.trash_download(request)
    }

    fn opens_when_done(&self, download_id: &str) -> bool {
        self.opening_when_done(download_id)
    }

    fn scrolled_down(&self, tab_id: &TabId) -> bool {
        self.bridge.lock().runtime(tab_id).scrolled_down
    }

    fn reveal_toolbar(&self, tab_id: &TabId) {
        if self
            .bridge
            .lock()
            .tab_runtime
            .get_mut(tab_id)
            .is_some_and(|runtime| std::mem::take(&mut runtime.scrolled_down))
        {
            crate::telemetry_events::note_toolbar_shown(tab_id.as_str());
            self.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
        }
    }

    fn media_session(&self, tab_id: &TabId) -> Option<ardia_ui::media::session::Session> {
        self.media_session_of(tab_id)
    }

    fn menu_bar_shown_over(&self, window: &gpui::Window) -> bool {
        let me = self.weak();
        crate::full_screen_menu_bar::shown_over(window, move || {
            if let Some(me) = me.upgrade() {
                me.signal.emit(ardia_ui::host_data::HostTopics::MENU_BAR);
            }
        })
    }

    fn window_corner(&self, window: &gpui::Window) -> Option<ardia_ui::WindowCorner> {
        crate::window_corner::corner(window)
    }

    fn shows_mini_player(&self, tab_id: &TabId) -> bool {
        self.shows_mini_player_for(tab_id)
    }

    fn hover_player_waits_for_playback(&self, tab_id: &TabId) -> bool {
        self.hover_player_waits_for_playback_for(tab_id)
    }

    fn page_editing_text(&self, tab_id: &TabId) -> Option<bool> {
        let engine_tab = self.engine_tab(tab_id)?;
        let engine = self.engine()?;
        let side = self.side()?.borrow();
        let view = side.views.get(&engine_tab)?;
        engine
            .page_view(view, ardia_engine::PageViewQuery::IsEditingText)
            .ok()
    }

    fn sidebar_player_tab(&self, window_id: &WindowId, profile_id: &ProfileId) -> Option<TabId> {
        self.sidebar_player_for(window_id, profile_id)
    }

    fn sidebar_player_tabs(&self, window_id: &WindowId, profile_id: &ProfileId) -> Vec<TabId> {
        self.sidebar_players_for(window_id, profile_id)
    }

    fn choose_sidebar_player(&self, window_id: &WindowId, profile_id: &ProfileId, tab: TabId) {
        self.choose_sidebar_player_for(window_id, profile_id, &tab);
    }

    fn media_artwork(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::Image>> {
        AppCoordinator::media_artwork(self, profile, url)
    }

    fn media_pip_open(&self, tab_id: &TabId) -> bool {
        self.media_pip_open_for(tab_id)
    }

    fn pip_window_is_key(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn ardia_pip_window_is_key() -> bool;
            }
            unsafe { ardia_pip_window_is_key() }
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    fn display_request(&self, tab_id: &TabId) -> Option<ardia_ui::media::share::DisplayRequest> {
        self.display_request_for(tab_id)
    }

    fn screen_share_command(&self, command: ardia_ui::host::ScreenShareCommand) {
        self.run_screen_share_command(command);
    }

    fn display_sources(&self) -> Vec<ardia_ui::media::share::DisplaySource> {
        let me = self.weak();
        crate::screen_capture::sources_with(std::sync::Arc::new(move || {
            if let Some(me) = me.upgrade() {
                me.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
            }
        }))
    }

    fn screen_recording_allowed(&self) -> bool {
        crate::screen_capture::screen_recording_allowed()
    }

    fn native_display_picker(&self, tab_id: &TabId) -> bool {
        AppCoordinator::native_display_picker(self, tab_id)
    }

    fn display_thumbnails(
        &self,
        ids: &[String],
        width: f64,
        picker: &str,
    ) -> std::collections::HashMap<String, std::sync::Arc<gpui::Image>> {
        let me = self.weak();
        crate::screen_capture::thumbnails(
            ids,
            width,
            picker,
            std::sync::Arc::new(move || {
                if let Some(me) = me.upgrade() {
                    me.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
                }
            }),
        )
    }

    fn share_bar(&self, tab_id: &TabId) -> Option<(TabId, ardia_ui::media::share::TabShare)> {
        self.share_bar_for(tab_id)
    }

    fn media_access(&self, tab_id: &TabId) -> ardia_ui::host_data::MediaCapture {
        let access = self
            .bridge
            .lock()
            .runtime(tab_id)
            .media_access
            .unwrap_or_default();
        ardia_ui::host_data::MediaCapture {
            camera: access.camera,
            microphone: access.microphone,
            screen: access.screen || self.shows_popup_screen_capture(tab_id),
        }
    }

    fn content_blocker(&self) -> Option<ardia_ui::site::model::ContentBlockerView> {
        self.content_blocker_view()
    }

    fn content_blocker_command(&self, command: ardia_ui::site::model::ContentBlockerCommand) {
        drop(AppCoordinator::content_blocker_command(self, command));
    }

    fn site_page(&self, tab_id: &TabId) -> Option<ardia_ui::site::SitePage> {
        self.site_page_for(tab_id)
    }

    fn site_panel(&self, tab_id: &TabId) -> ardia_ui::site::SitePanel {
        self.site_panel_for(tab_id)
    }

    fn page_selection(&self, tab_id: &TabId) -> Option<ardia_ui::site::model::PageSelection> {
        self.page_selection_for(tab_id)
    }

    fn selection_for_find(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        self.selection_for_find_of(tab_id)
    }

    fn translate_view(&self, tab_id: &TabId) -> ardia_ui::site::model::TranslateView {
        self.translate_view_for(tab_id)
    }

    fn translate_languages(&self, tab_id: &TabId) -> Vec<ardia_ui::site::model::TranslateLanguage> {
        self.translate_languages_for(tab_id)
    }

    fn reader_status(&self, tab_id: &TabId) -> ardia_ui::ReaderStatus {
        self.reader_status_of(tab_id)
    }

    fn installed_app(&self, tab_id: &TabId) -> Option<String> {
        self.installed_app_for(tab_id).map(|app| app.name)
    }

    fn note_system_dark(&self, dark: bool) {
        self.note_reader_system_dark(dark);
        self.theme_stale();
    }

    fn onboarding_record(&self) -> Option<ardia_ui::OnboardingRecord> {
        crate::onboarding_doc::read(self.config.data_dir.as_deref()?)
    }

    fn save_onboarding(&self, record: ardia_ui::OnboardingRecord) {
        if let Some(dir) = self.config.data_dir.clone() {
            std::thread::spawn(move || crate::onboarding_doc::write(&dir, &record));
        }
    }

    fn open_meadow(&self, night: bool, creeper: bool) -> Option<ardia_engine::NativeViewHandle> {
        #[cfg(target_os = "macos")]
        {
            let page = crate::meadow::write_page(self.config.data_dir.as_deref()?)?;
            let meadow = crate::meadow::mac::create(&page, night, creeper)?;
            let handle = ardia_engine::NativeViewHandle(meadow.view_ptr());
            *crate::meadow::shown().lock() = Some(crate::meadow::Shown(meadow));
            Some(handle)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (night, creeper);
            None
        }
    }

    fn meadow_events(&self) -> Vec<String> {
        crate::meadow::drain()
    }

    fn set_meadow_alpha(&self, alpha: f64) {
        #[cfg(target_os = "macos")]
        if let Some(shown) = crate::meadow::shown().lock().as_ref() {
            shown.0.set_alpha(alpha);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = alpha;
    }

    fn close_meadow(&self) {
        #[cfg(target_os = "macos")]
        crate::meadow::shown().lock().take();
    }

    fn cover_screen(&self, window: &gpui::Window) {
        #[cfg(target_os = "macos")]
        crate::meadow::mac::cover_screen(window);
        #[cfg(not(target_os = "macos"))]
        let _ = window;
    }

    fn watch_sidebar_edge(
        &self,
        window: &gpui::Window,
        window_id: WindowId,
        watch: Option<(
            ardia_ui::sidebar::edge_peek::SidebarEdgeWatch,
            ardia_ui::sidebar::edge_peek::SidebarEdgeSink,
        )>,
    ) {
        crate::sidebar_edge::watch(window, window_id, watch, self.config.background);
    }

    fn app_active(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            crate::main_thread::mac::app_active()
        }
        #[cfg(not(target_os = "macos"))]
        {
            true
        }
    }

    fn intro_music(&self, command: ardia_ui::host::IntroMusicCommand) {
        use ardia_ui::host::IntroMusicCommand;
        match command {
            IntroMusicCommand::Play { muted } => {
                crate::intro_music::play(muted, self.config.background);
            }
            IntroMusicCommand::SetMuted(muted) => crate::intro_music::set_muted(muted),
            IntroMusicCommand::Stop { fade } => crate::intro_music::stop(fade),
            IntroMusicCommand::SaveMuted(muted) => {
                if let Some(dir) = self.config.data_dir.clone() {
                    std::thread::spawn(move || {
                        crate::onboarding_doc::save_intro_music_muted(&dir, muted)
                    });
                }
            }
        }
    }

    fn intro_music_muted(&self) -> bool {
        self.config
            .data_dir
            .as_deref()
            .is_some_and(crate::onboarding_doc::intro_music_muted)
    }

    fn install_id(&self) -> String {
        let dir = self.config.data_dir.as_deref();
        dir.and_then(crate::telemetry::shown)
            .and_then(|shown| shown.install_id)
            .or_else(|| dir.and_then(crate::sharing_doc::install_id))
            .unwrap_or_else(crate::sharing_doc::upcoming_install_id)
    }

    fn icon_theme_of(&self, bytes: &[u8]) -> ardia_theme::IconTheme {
        crate::favicons::theme_for_bytes(bytes)
    }

    fn onboarding_system(&self) -> ardia_ui::OnboardingSystem {
        #[cfg(target_os = "macos")]
        {
            crate::system_setup::probe(&crate::system_setup::PlatformSystem)
        }
        #[cfg(any(target_os = "linux", windows))]
        {
            crate::system_setup::background::probed()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            ardia_ui::OnboardingSystem::default()
        }
    }

    fn apply_onboarding_system(&self, choice: ardia_ui::OnboardingSystemChoice) {
        let allowed = !self.config.background && !self.config.scratch;
        let dir = self.config.data_dir.clone();
        #[cfg(any(target_os = "linux", windows))]
        crate::system_setup::background::apply(choice, allowed, dir);
        #[cfg(target_os = "macos")]
        {
            let calls = crate::system_setup::PlatformSystem;
            let before = crate::system_setup::probe(&calls);
            let applied = crate::system_setup::apply(&calls, choice, before, allowed);
            if applied.became_default
                && choice.trial
                && let Some(dir) = dir
            {
                crate::onboarding_doc::record_trial(&dir, ardia_state::store::now_ms());
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            let _ = (choice, allowed, dir);
        }
    }

    fn page_overlay(&self, tab_id: &TabId) -> ardia_ui::window::page_overlays::PageOverlay {
        self.page_overlay_of(tab_id)
    }

    fn frozen_picture(&self, window_id: &WindowId) -> Option<Arc<gpui::Image>> {
        self.frozen_picture_in(window_id)
    }

    fn frozen_picture_for_tab(
        &self,
        _window_id: &WindowId,
        tab_id: &TabId,
    ) -> Option<Arc<gpui::Image>> {
        self.frozen_picture_of_tab(tab_id)
    }

    fn tab_picture(&self, tab_id: &TabId) -> Option<Arc<gpui::RenderImage>> {
        self.picture_of(tab_id)
    }

    fn remember_tab_picture(&self, tab_id: &TabId) {
        self.remember_picture(tab_id);
    }

    fn settle_tab_picture(&self, tab_id: &TabId) {
        self.settle_picture(tab_id);
    }

    fn has_retired_tab_pictures(&self) -> bool {
        self.has_retired_pictures()
    }

    fn take_page_press(&self, window: &WindowId) -> bool {
        self.bridge.lock().page_presses.remove(window)
    }

    fn take_pages_to_refocus(&self, window: &WindowId) -> Vec<TabId> {
        self.bridge
            .lock()
            .pages_to_refocus
            .remove(window)
            .unwrap_or_default()
    }

    fn native_menu_open(&self) -> bool {
        crate::menu_tracking::is_tracking()
    }

    fn set_page_inert(&self, window: WindowId, inert: bool) {
        #[cfg(windows)]
        {
            let mut bridge = self.bridge.lock();
            if inert {
                bridge.page_inert_wanted.insert(window.clone());
            } else {
                bridge.page_inert_wanted.remove(&window);
            }
            drop(bridge);
            if inert {
                self.hold_page(&window);
            } else {
                crate::page_inert::release(&window);
            }
        }
        #[cfg(not(windows))]
        let _ = (window, inert);
    }

    fn take_retired_tab_pictures(&self) -> Vec<Arc<gpui::RenderImage>> {
        self.take_retired_pictures()
    }

    fn tab_switch_ticket(&self, window_id: &WindowId, tab_id: &TabId) -> u64 {
        self.tab_switch_ticket_for(window_id, tab_id)
    }

    fn finish_tab_switch(&self, window_id: &WindowId, tab_id: &TabId, ticket: u64) {
        let window_id = window_id.clone();
        let tab_id = tab_id.clone();
        self.post(move |coordinator| {
            coordinator.release_tab_switch(&window_id, &tab_id, ticket);
        });
    }

    fn capture_shown(
        &self,
        window_id: &WindowId,
    ) -> Option<ardia_ui::window::capture::CaptureShown> {
        self.capture_shown_in(window_id)
    }

    fn start_capture(&self, window_id: &WindowId, tab_id: &TabId) -> bool {
        self.start_capture_in(window_id, tab_id)
    }

    fn capture_command(&self, command: ardia_ui::host::CaptureCommand) {
        use ardia_ui::host::CaptureCommand;
        match command {
            CaptureCommand::End(window) => self.end_capture_in(&window),
            CaptureCommand::Scrolled(window) => self.capture_scrolled_in(&window),
            CaptureCommand::Refresh(window) => self.refresh_capture_in(&window),
            CaptureCommand::Lookup { window, ask, point } => {
                self.capture_lookup_in(&window, ask, point);
            }
        }
    }

    fn capture_area(
        &self,
        window_id: &WindowId,
        frame: u64,
        area: ardia_ui::window::capture::CaptureRect,
    ) -> bool {
        self.copy_shown_capture_in(window_id, frame, area, crate::capture::OF_AREAS)
    }

    fn capture_block(
        &self,
        window_id: &WindowId,
        frame: u64,
        block: ardia_ui::window::capture::CaptureRect,
    ) -> bool {
        self.copy_shown_capture_in(window_id, frame, block, crate::capture::OF_BLOCKS)
    }

    fn switcher_keys_held(&self, binding: ardia_state::shortcuts::Modifiers) -> bool {
        crate::synthetic_input::enabled()
            || self
                .linux_page_keys_held(binding)
                .unwrap_or_else(|| crate::menu_tracking::switcher_keys_held(binding))
    }

    fn video_tour(&self) -> bool {
        crate::app_commands::video_tour_url().is_some()
    }

    fn navigation_steps(
        &self,
        tab_id: &TabId,
    ) -> Vec<ardia_ui::window::page_overlays::NavigationStep> {
        self.navigation_steps_of(tab_id)
    }

    fn program_control(&self) -> ardia_ui::window::page_overlays::ProgramControl {
        self.program_control_view()
    }

    fn stop_program_control(&self) {
        self.stop_program_control_now();
    }

    fn program_control_note(&self) -> Option<String> {
        AppCoordinator::program_control_note(self)
    }

    fn dismiss_control_pill(&self) {
        self.dismiss_control_pill_now();
    }

    fn answer_handoff(&self, tab: TabId, id: String, done: bool) {
        self.answer_handoff_now(&tab, &id, done);
    }

    fn take_over_handoff(&self, tab: TabId, id: String) {
        self.take_over_handoff_now(&tab, &id);
    }

    fn agent_holds(&self, tab_id: &TabId) -> bool {
        self.agent_marks(tab_id)
    }

    fn focus_page(&self, tab_id: TabId) -> Option<bool> {
        log::debug!("focusing the page of {tab_id}");
        if crate::webkit::page::has(&tab_id) {
            return crate::webkit::page::focus(&tab_id);
        }
        self.with_engine_tab(&tab_id, "focus", |engine, id| engine.focus(id));
        None
    }

    fn note_usable_window(&self) {
        crate::telemetry_events::launch_mark_arrived();
    }

    fn register_gpui_window(&self, window_id: WindowId, handle: AnyWindowHandle) {
        crate::telemetry_events::mark_first_window();
        self.post(|c| c.release_approval_notices());
        {
            let mut bridge = self.bridge.lock();
            bridge.gpui_requested.remove(&window_id);
            bridge.gpui.insert(window_id.clone(), handle);
        }
        let kind = self
            .store
            .snapshot()
            .window(window_id.as_str())
            .map(|w| w.kind);
        if kind.is_some_and(|k| k.has_tabs()) && !self.launch_actions_ran.load(Ordering::Acquire) {
            self.post(AppCoordinator::note_launch_window);
        }
        let little = kind == Some(ardia_state::windows::WindowKind::LittleArdia);
        if little
            && let Some(native) = self
                .engine_window(&window_id)
                .and_then(|engine_window| self.hosted_native_window(engine_window))
        {
            crate::acted_full_screen::join_full_screen_spaces(native.handle());
        }
    }

    fn host_signal(&self) -> Option<&HostSignal> {
        Some(&self.signal)
    }

    fn updater(&self) -> Option<ardia_ui::host::UpdaterState> {
        let (scratch, background) = (self.config.scratch, self.config.background);
        Some(crate::updater::with(scratch, background, |updater| {
            updater.state()
        }))
    }

    fn update_command(&self, command: ardia_ui::host::UpdateCommand) {
        use ardia_ui::host::UpdateCommand;
        let (scratch, background) = (self.config.scratch, self.config.background);
        crate::updater::with(scratch, background, |updater| match command {
            UpdateCommand::SetAutomatic(on) => updater.set_automatic(on),
            UpdateCommand::SetChannel(channel) => updater.set_channel(channel),
            UpdateCommand::Check => updater.check_now(),
            UpdateCommand::Install => updater.install_now(),
        });
    }

    fn pending_update(&self) -> Option<ardia_ui::host::PendingUpdate> {
        crate::updater::pending_update()
    }

    fn plugin_detail(&self, name: &str) -> Option<ardia_ui::host::PluginDetail> {
        let v3 = self.plugins_v3();
        let mut detail = plugin_route(v3.as_ref()).detail(name)?;
        if name == crate::plugins::v3::CONTROL_PLUGIN && detail.official {
            let control_on = self.program_control_on();
            if control_on && !detail.enabled && !detail.active && detail.problems.is_empty() {
                detail.problems.push(
                    "Control is on, but the plugin is disabled. Turn Command Line off and on to restart it."
                        .to_owned(),
                );
            }
            detail.enabled = control_on;
        }
        Some(detail)
    }

    fn plugin_removal_identity(
        &self,
        name: &str,
    ) -> Option<ardia_ui::plugins::model::RemovalIdentity> {
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).removal_identity(name)
    }

    fn remove_confirmed_plugin(
        &self,
        name: &str,
        confirmed: &ardia_ui::plugins::model::RemovalIdentity,
    ) -> ardia_ui::plugins::model::PluginRemoval {
        let controls = self.is_control_plugin(name);
        let v3 = self.plugins_v3();
        let removal = plugin_route(v3.as_ref()).remove(name, confirmed);
        if removal.removed && controls {
            self.stop_program_control_now();
        }
        self.signal.emit(ardia_ui::host_data::HostTopics::PLUGINS);
        removal
    }

    fn plugin_command(&self, name: &str, command: ardia_ui::host::PluginCommand) {
        match command {
            ardia_ui::host::PluginCommand::Remove => {
                let removed = self
                    .plugin_removal_identity(name)
                    .is_some_and(|identity| self.remove_confirmed_plugin(name, &identity).removed);
                if removed {
                    ardia_telemetry::counts::count("plugin_removals");
                }
            }
            ardia_ui::host::PluginCommand::Restart | ardia_ui::host::PluginCommand::ShowLog => {}
        }
    }

    fn official_plugins(&self) -> Option<Vec<ardia_ui::host::OfficialPlugin>> {
        self.plugins_v3().map(|manager| manager.official_plugins())
    }

    fn install_official_plugin(
        &self,
        name: String,
    ) -> Option<futures::channel::oneshot::Receiver<Result<(), String>>> {
        let manager = self
            .plugins_v3()
            .filter(|manager| manager.serves_official(&name))?;
        let fresh = !manager.owns_official(&name) && !manager.awaiting_v3_upgrade(&name);
        let control_request = if fresh && name == crate::plugins::v3::CONTROL_PLUGIN {
            self.control_install_request()
        } else {
            None
        };
        let delivered = crate::plugins::v3::deliver_official_in_background(&manager, &name, fresh);
        let (answer, reply) = futures::channel::oneshot::channel();
        let weak = self.weak();
        self.spawn(async move {
            let outcome = delivered
                .await
                .unwrap_or_else(|_| Err("The plugin installer stopped. Try again.".into()));
            if let Err(problem) = &outcome {
                log::warn!("Couldn't install {name}: {problem}");
            }
            if let Ok(activated) = &outcome
                && name == crate::plugins::v3::CONTROL_PLUGIN
                && let Some(coordinator) = weak.upgrade()
            {
                if *activated && let Some(request) = control_request {
                    coordinator.enable_control_after_install(request);
                } else if coordinator.program_control_on() {
                    coordinator.sync_control_server();
                }
            }
            let _ = answer.send(outcome.map(|_| ()));
        });
        Some(reply)
    }

    fn cancel_official_install(&self, name: String) {
        if let Some(manager) = self.plugins_v3() {
            manager.cancel_official_install(&name);
        }
    }

    fn linked_programs(&self, plugin: String) -> Vec<ardia_ui::host::LinkedProgram> {
        let v3 = self.plugins_v3();
        plugin_route(v3.as_ref()).linked_programs(&plugin)
    }

    fn extensions(&self, window_id: &WindowId) -> ExtensionList {
        self.extension_list(window_id)
    }

    fn new_tab_home(&self, window_id: &WindowId) -> ardia_state::new_tab_extensions::NewTabChoice {
        self.new_tab_page_choice(window_id)
    }

    fn extension_new_tab_page(&self, window_id: &WindowId, tab_id: &TabId) -> Option<String> {
        self.extension_new_tab_page_in(window_id, tab_id)
    }

    fn opened_new_tab_home(
        &self,
        tab_id: &TabId,
        home: &ardia_state::new_tab_extensions::NewTabChoice,
    ) {
        self.note_new_tab_page_opened(tab_id, home);
    }

    fn settle_new_tab_home(&self, window_id: &WindowId, tab_id: &TabId) {
        self.settle_new_tab_page(window_id, tab_id);
    }

    fn cancel_late_new_tab_home(&self, tab_id: &TabId) {
        self.cancel_late_new_tab_page(tab_id);
    }

    fn open_home_window(&self, profile: Option<ProfileId>) {
        self.open_home_window_now(profile);
    }

    fn extension_popup(&self, window_id: &WindowId) -> Option<ExtensionPopupView> {
        self.popup_view(window_id)
    }

    fn cast_panel(&self, tab_id: &TabId) -> Option<CastPanel> {
        self.cast_panel_for(tab_id)
    }

    fn cast_command(&self, command: ardia_ui::host::CastCommand) {
        use ardia_ui::host::CastCommand;
        match command {
            CastCommand::Show(tab) => {
                self.with_engine_tab(&tab, "cast", |engine, id| {
                    engine.show_cast_dialog(id).map(|_| ())
                });
            }
            CastCommand::Start { tab, device } => self.cast_to(&tab, &device),
            CastCommand::Stop { tab, device } => self.stop_cast(&tab, &device),
            CastCommand::Source { tab, screen } => self.choose_cast_source(&tab, screen),
            CastCommand::StopRoute(route_id) => {
                let Some(engine) = self.engine() else {
                    return;
                };
                if let Err(problem) =
                    engine.global(ardia_engine::GlobalCommand::TerminateCastRoute {
                        route_id: route_id.clone(),
                    })
                {
                    log::warn!("casting to {route_id} didn't stop: {problem}");
                }
            }
        }
    }

    fn cast_routes(&self, _window_id: &WindowId) -> Vec<ardia_ui::host_data::CastRouteInfo> {
        self.bridge
            .lock()
            .cast_routes
            .iter()
            .map(|route| ardia_ui::host_data::CastRouteInfo {
                id: route.id.clone(),
                sink: route.sink.clone(),
                description: route.description.clone(),
            })
            .collect()
    }

    fn side_panel(&self, window_id: &WindowId) -> Option<ardia_ui::host_data::SidePanelView> {
        self.side_panel_view(window_id)
    }

    fn side_panel_wanted(&self, window_id: &WindowId) -> bool {
        AppCoordinator::side_panel_wanted(self, window_id)
    }

    fn extension_install(
        &self,
        window_id: &WindowId,
    ) -> Option<ardia_ui::host_data::ExtensionInstallView> {
        self.install_prompt_for(window_id)
    }

    fn tab_capture(&self, tab_id: &TabId) -> Option<ardia_ui::host_data::CaptureBadge> {
        if self.shared_tab(tab_id) {
            return Some(ardia_ui::host_data::CaptureBadge::Screen);
        }
        let access = self
            .bridge
            .lock()
            .runtime(tab_id)
            .media_access
            .unwrap_or_default();
        let screen = access.screen || self.shows_popup_screen_capture(tab_id);
        ardia_ui::host_data::capture_badge(access.camera, access.microphone, screen)
    }

    fn pin_dialog_open(&self, window_id: &WindowId) -> bool {
        self.bridge.lock().pin_dialogs.contains(window_id)
    }

    fn import_progress(&self) -> Option<ImportProgress> {
        AppCoordinator::import_progress(self)
    }

    fn import_browsers(&self) -> Option<Vec<ardia_ui::host_data::ImportBrowser>> {
        self.bridge.lock().import_browsers.clone()
    }

    fn import_command(&self, command: ardia_ui::host::ImportCommand) {
        use ardia_ui::host::ImportCommand;
        match command {
            ImportCommand::Start { source, profile } => crate::import::start(self, source, profile),
            ImportCommand::RefreshBrowsers => crate::import::refresh_browsers(self),
            ImportCommand::Run(plan) => crate::import::run_plan(self, *plan),
            ImportCommand::Cancel => self.abort_import(),
            ImportCommand::ForgetKeys => self.forget_unlocked_keys(),
            ImportCommand::OpenFullDiskAccess => {
                crate::import_readers::open_full_disk_access_settings();
            }
            ImportCommand::OpenExtensionStorePages { profile, urls } => {
                self.open_store_pages(&profile, &urls);
            }
            ImportCommand::NoteStorePagesOpened => self.mark_store_pages_opened(),
        }
    }

    fn unlock_import(
        &self,
        browser_id: String,
        browser_name: String,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        self.unlock_browser(browser_id, browser_name)
    }

    fn browser_icon(&self, browser_id: &str, points: f32) -> Option<Arc<gpui::Image>> {
        let path = crate::app_icons::browser_app_path(browser_id)?;
        self.file_icon(&path, points)
    }

    fn app_icon_for_pid(&self, pid: i32, points: f32) -> Option<Arc<gpui::Image>> {
        crate::app_icons::running_app_icon(pid, points)
    }

    fn tab_preview(&self, tab_id: &TabId, priority: bool) -> Option<Arc<gpui::Image>> {
        self.tab_preview_for(tab_id, priority)
    }

    fn safari_access(&self) -> bool {
        cfg!(target_os = "macos")
            && std::env::var_os("HOME").is_some_and(|home| {
                crate::import_readers::safari_has_access(std::path::Path::new(&home))
            })
    }

    fn note_theme_preset(&self, event: ardia_ui::ThemePresetEvent) {
        crate::theme_preset_counts::note(event);
    }

    fn sync_status(&self) -> SyncStatus {
        crate::sync_engine::ui_bridge::status(self)
    }

    fn sync_command(&self, command: ardia_ui::host::SyncCommand) {
        use ardia_ui::host::SyncCommand;
        match command {
            SyncCommand::Refresh => {
                if crate::sync_engine::ui_bridge::running(self).is_none() {
                    self.post(|coordinator| {
                        crate::sync_engine::ui_bridge::engine(coordinator);
                    });
                }
                self.bridge.lock().sync_folder_probe.mark_stale();
                self.refresh_sync();
            }
            SyncCommand::SetType { data_type, on } => self.write_sync_type(&data_type, on),
            SyncCommand::SetOpenTabs(on) => self.write_open_tabs_synced(on),
            SyncCommand::SetProfile { profile, on } => self.write_profile_synced(profile, on),
            SyncCommand::SetProfileTabs { profile, on } => {
                self.write_profile_tabs_synced(profile, on);
            }
        }
    }

    fn sync_action(&self, action: ardia_ui::sync_api::SyncAction) -> ardia_ui::sync_api::SyncReply {
        crate::sync_engine::ui_bridge::action(self, action)
    }

    fn haptic_alignment(&self) {
        crate::profile_sync::haptic_alignment();
    }

    fn take_page_swipes(
        &self,
        window_id: &WindowId,
    ) -> Vec<ardia_ui::window::swipe_overlay::PageSwipe> {
        self.take_page_swipes_of(window_id)
    }

    fn note_swipe_list(&self, window_id: &WindowId, open: bool) {
        self.note_swipe_list_of(window_id, open);
    }

    fn take_user_zooms(&self, window_id: &WindowId) -> Vec<TabId> {
        crate::scroll_zoom::take_user_zooms(&self.store.snapshot(), window_id)
    }

    fn swipe_haptic(&self, haptic: ardia_ui::window::swipe_overlay::SwipeHaptic) {
        crate::page_swipe::haptic(haptic);
    }

    fn page_scroll(
        &self,
        window_id: &WindowId,
        tab_id: Option<&TabId>,
        input: ardia_ui::window::swipe_tracker::ScrollInput,
    ) -> bool {
        self.page_scroll_from_gpui(window_id, tab_id, input)
    }

    fn raise_window(&self, window_id: WindowId) {
        self.effect(ShellEffect::FocusWindow { window: window_id });
    }

    fn settings_pane_shown(&self, pane: Option<&'static str>) {
        crate::webui_pages::settings_shown(pane);
    }

    fn unregister_gpui_window(&self, window_id: WindowId) {
        #[cfg(windows)]
        {
            self.bridge.lock().page_inert_wanted.remove(&window_id);
            crate::page_inert::forget(&window_id);
            let handle = self.bridge.lock().gpui.get(&window_id).copied();
            if let Some(handle) = handle {
                crate::page_keys::forget(handle);
            }
        }
        self.end_capture_in(&window_id);
        let removed = self.bridge.lock().gpui.remove(&window_id).is_some();
        if !removed || self.config.hosts_native_windows || self.is_shutting_down() {
            return;
        }
        if self.store.snapshot().window(window_id.as_str()).is_none() {
            return;
        }
        self.post(move |coordinator| {
            let open = coordinator
                .store
                .snapshot()
                .window(window_id.as_str())
                .is_some();
            if open
                && !coordinator.is_shutting_down()
                && coordinator.gpui_window(&window_id).is_none()
            {
                coordinator.dispatch(Action::CloseWindow { window: window_id });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::mock::MockCall;
    use ardia_engine::{
        EngineEvent, EngineTabId, GlobalCommand, HostPolicy, MockBrowserEngine, PromptKey,
    };
    use ardia_state::settings::SettingsPatch;
    use ardia_state::windows::WindowKind;

    fn unstarted_app(launch: &str) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
        unstarted_app_with(launch, CoordinatorConfig::default())
    }

    fn unstarted_app_with(
        launch: &str,
        config: CoordinatorConfig,
    ) -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
        let store = Arc::new(BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch(launch),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let app = AppCoordinator::new(store, engine, config);
        (app, mock)
    }

    #[cfg(not(target_os = "macos"))]
    fn boot_applies_app_icon(saved: Option<&str>) -> bool {
        let _scope = crate::control_scope::ControlScope::isolated();
        let dir = tempfile::tempdir().expect("dir");
        if let Some(icon) = saved {
            std::fs::write(
                dir.path().join("app-icon.json"),
                serde_json::json!({ "icon": icon }).to_string(),
            )
            .expect("saved icon");
        }
        let (app, _mock) = unstarted_app_with(
            "app-icon-boot",
            CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                ..CoordinatorConfig::default()
            },
        );
        app.start();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        assert!(crate::app_icon_choice::loaded_by(deadline));
        app.take_effects()
            .iter()
            .any(|effect| matches!(effect, ShellEffect::ApplyAppIcon))
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn booting_applies_the_app_icon_only_when_a_saved_pick_changes_it() {
        assert!(!boot_applies_app_icon(None));
        assert!(!boot_applies_app_icon(Some("default")));
        assert!(!boot_applies_app_icon(Some("not-an-icon")));
        assert!(boot_applies_app_icon(Some("plum-flat")));
    }

    fn plain_app() -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
        let (app, mock) = unstarted_app("unit");
        app.start();
        app.pump();
        app.take_effects();
        (app, mock)
    }

    #[test]
    fn host_commands_route_find_to_the_bound_page_and_reset_the_tab() {
        use ardia_engine::TabCommand;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab = app.active_tab().expect("active tab");
        let page = app.engine_tab(&tab).expect("bound page");
        let host: &dyn UiHost = app.as_ref();
        host.send(HostCommand::FindInPage {
            tab: tab.clone(),
            query: "needle".into(),
            forward: false,
        });
        let find = || {
            host.store()
                .read(|state| state.tab(tab.as_str()).expect("tab").live.find.clone())
        };
        assert!(find().open);
        let query = TabCommand::Find {
            text: "needle".into(),
            forward: false,
        };
        assert!(mock.calls().contains(&MockCall::Tab(page, query)));
        host.send(HostCommand::StopFinding(tab.clone()));
        assert_eq!(find(), FindState::default());
        assert!(
            mock.calls()
                .contains(&MockCall::Tab(page, TabCommand::StopFinding))
        );
    }

    fn open_window(
        app: &AppCoordinator,
        kind: WindowKind,
        profile: Option<ProfileId>,
        url: Option<&str>,
    ) -> WindowId {
        app.dispatch_action(Action::OpenWindow {
            kind,
            profile,
            url: url.map(str::to_owned),
            frame: None,
        })
        .expect("window")
        .window
        .expect("window id")
    }

    fn opened_windows(app: &AppCoordinator) -> Vec<WindowId> {
        app.take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                ShellEffect::OpenBrowserWindow { window, .. } => Some(window),
                _ => None,
            })
            .collect()
    }

    fn first_engine_window(app: &AppCoordinator) -> EngineWindowId {
        *app.bridge
            .lock()
            .windows
            .iter()
            .next()
            .expect("engine window")
            .1
    }

    fn downloading(app: &AppCoordinator, id: &str) {
        let row: ardia_state::downloads::Download = serde_json::from_value(serde_json::json!({
            "id": id,
            "url": "https://files.test/big.zip",
            "filename": "big.zip",
            "state": "downloading",
        }))
        .expect("row");
        app.dispatch_action(Action::UpsertDownload {
            download: Box::new(row),
        })
        .expect("listed");
    }

    fn download_questions(app: &AppCoordinator) -> Vec<(u32, bool)> {
        app.take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                ShellEffect::ConfirmQuitWithDownloads { count, .. } => Some((count, true)),
                ShellEffect::ConfirmCloseWithDownloads {
                    count, quitting, ..
                } => Some((count, quitting)),
                _ => None,
            })
            .collect()
    }

    fn quitting_app() -> (Arc<AppCoordinator>, Arc<MockBrowserEngine>) {
        let (app, mock) = plain_app();
        open_window(&app, WindowKind::Main, None, None);
        app.pump();
        downloading(&app, &format!("{}1", crate::webkit::downloads::ID_PREFIX));
        app.take_effects();
        (app, mock)
    }

    fn system_quit() -> EngineEvent {
        EngineEvent::MenuCommand {
            command: "terminateRequested".into(),
            arg: None,
        }
    }

    fn system_quit_attempt(command: &str, attempt: &str) -> EngineEvent {
        EngineEvent::MenuCommand {
            command: command.into(),
            arg: Some(attempt.into()),
        }
    }

    fn emit_confirm_downloads(mock: &MockBrowserEngine, window: EngineWindowId, request: u64) {
        mock.emit(EngineEvent::ConfirmCloseWithDownloads {
            window,
            count: 1,
            request,
        });
    }

    fn emit_overflow(mock: &MockBrowserEngine, base: u64) {
        for n in 0..(ardia_engine::DEFAULT_EVENT_CAPACITY as u64 * 4 + 8) {
            mock.emit(EngineEvent::TabWillClose {
                tab: EngineTabId::from_raw(base + n).expect("tab"),
            });
        }
    }

    fn holds_terminate(app: &Arc<AppCoordinator>) -> bool {
        crate::policy::AppPolicy::new(Arc::downgrade(app), Vec::new()).holds_terminate()
    }

    fn terminate_attempts(mock: &MockBrowserEngine) -> Vec<(bool, Option<String>)> {
        mock.calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Global(GlobalCommand::AnswerTerminate { quit, attempt }) => {
                    Some((quit, attempt))
                }
                _ => None,
            })
            .collect()
    }

    fn terminate_answers(mock: &MockBrowserEngine) -> Vec<bool> {
        terminate_attempts(mock)
            .into_iter()
            .map(|(quit, _)| quit)
            .collect()
    }

    fn has_resolved_downloads(mock: &MockBrowserEngine, request: u64) -> bool {
        mock.calls().contains(&MockCall::Global(
            GlobalCommand::ResolveCloseWithDownloads {
                request,
                close_anyway: true,
            },
        ))
    }

    fn current_attempt(app: &AppCoordinator) -> u64 {
        app.quit_attempt.lock().map_or(0, |attempt| attempt.id)
    }

    fn quits(app: &AppCoordinator) -> bool {
        app.take_effects().contains(&ShellEffect::Quit)
    }

    fn background_tab(app: &AppCoordinator, window: &WindowId, url: &str) -> TabId {
        app.dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: ardia_state::NewTab {
                url: Some(url.into()),
                background: true,
                ..ardia_state::NewTab::default()
            },
        })
        .unwrap()
        .tab
        .unwrap()
    }

    fn setup_rejected_update(with_copy: bool) -> tempfile::TempDir {
        let caches = tempfile::tempdir().unwrap();
        if with_copy {
            let copy = caches.path().join("abc").join("Ardia.app");
            std::fs::create_dir_all(copy.join("Contents")).unwrap();
            std::fs::write(
                copy.join("Contents/Info.plist"),
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
                 <plist version=\"1.0\"><dict>\
                 <key>CFBundleVersion</key><string>100</string>\
                 </dict></plist>",
            )
            .unwrap();
        }
        crate::updater::staged_copies::under_for_test(caches.path().to_path_buf());
        crate::updater::reject_staged_for_test("100");
        caches
    }

    #[test]
    fn action_names_and_replay_tab_equality() {
        assert_eq!(
            action_name(&Action::OpenLastWindowOrNew),
            "OpenLastWindowOrNew"
        );
        assert_eq!(
            action_name(&Action::ActivateTab {
                tab: TabId::new("t")
            }),
            "ActivateTab"
        );
        let tabs = |ids: &[&str]| ids.iter().map(|id| TabId::new(*id)).collect::<Vec<_>>();
        assert!(same_tabs(&tabs(&["a", "b"]), &tabs(&["b", "a"])));
        assert!(!same_tabs(&tabs(&["a", "b"]), &tabs(&["a"])));
        assert!(!same_tabs(&tabs(&["a"]), &tabs(&["c"])));
        let pages = ClosingPages {
            removed: tabs(&["a"]),
            unloaded: tabs(&["p"]),
        };
        assert_eq!(pages.all(), tabs(&["a", "p"]));
    }

    #[test]
    fn launch_ordering_waits_for_focused_window_profile_and_plugin_discovery() {
        let (app, mock) = unstarted_app("unit");
        app.show_windows_before_tabs();
        let ran = Arc::new(AtomicUsize::new(0));
        let tabs_when_ran = Arc::new(Mutex::new(None));
        {
            let (ran, tabs_when_ran, mock) = (ran.clone(), tabs_when_ran.clone(), mock.clone());
            app.after_first_windows(move |_| {
                ran.fetch_add(1, Ordering::SeqCst);
                *tabs_when_ran.lock() = Some(mock.live_tabs().len());
            });
        }
        let restored = open_window(
            &app,
            WindowKind::Main,
            None,
            Some("https://restored.example/"),
        );
        assert!(mock.live_tabs().is_empty());
        app.start();
        assert!(opened_windows(&app).contains(&restored));
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        app.pump();
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        assert!(tabs_when_ran.lock().is_some_and(|tabs| tabs > 0));
        app.pump();
        app.pump();
        assert_eq!(ran.load(Ordering::SeqCst), 1);

        let (app, mock) = unstarted_app("unit-multi");
        app.show_windows_before_tabs();
        let first = open_window(&app, WindowKind::Main, None, Some("https://first.example/"));
        let second = open_window(
            &app,
            WindowKind::Main,
            None,
            Some("https://second.example/"),
        );
        assert_eq!(app.focused_window().as_ref(), Some(&second));
        assert!(app.should_focus_browser_window(&second));
        assert!(!app.should_focus_browser_window(&first));
        app.start();
        assert_eq!(opened_windows(&app), vec![second]);
        assert!(mock.live_tabs().is_empty());
        app.pump();
        assert_eq!(opened_windows(&app), vec![first]);
        assert_eq!(mock.live_tabs().len(), 1);
        app.pump();
        assert_eq!(mock.live_tabs().len(), 2);

        let (app, _) = unstarted_app("unit-primary-hold");
        app.show_windows_before_tabs();
        let work = app
            .dispatch_action(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .unwrap()
            .profile
            .unwrap();
        let first = open_window(&app, WindowKind::Main, None, Some("https://first.example/"));
        let second = open_window(
            &app,
            WindowKind::Main,
            Some(work.clone()),
            Some("https://second.example/"),
        );
        assert_eq!(app.focused_window().as_ref(), Some(&second));
        app.bridge.lock().profile_waits.insert(work, 1);
        app.start();
        assert_eq!(opened_windows(&app), vec![second]);
        for _ in 0..3 {
            app.mark_dirty();
            app.pump();
            assert!(opened_windows(&app).is_empty());
        }
        assert!(!app.first_window_tabs_shown.load(Ordering::Acquire));
        *app.first_window_hold_since.lock() =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
        app.mark_dirty();
        app.pump();
        assert_eq!(opened_windows(&app), vec![first]);
        assert!(app.first_window_tabs_shown.load(Ordering::Acquire));
    }

    #[test]
    fn switching_to_a_tab_in_another_window_and_closing_after_asking() {
        let (app, _) = plain_app();
        let here = open_window(&app, WindowKind::Main, None, Some("https://here.example/"));
        let there = open_window(&app, WindowKind::Main, None, Some("https://x.example/"));
        app.dispatch_action(Action::FocusWindow { window: here })
            .unwrap();
        let x = app
            .store
            .snapshot()
            .active_tab(there.as_str())
            .map(|t| t.id.clone())
            .unwrap();
        app.take_effects();
        ardia_ui::switch_tab::switch_to_tab(app.as_ref(), x);
        assert_eq!(app.store.snapshot().focus_order.first(), Some(&there));
        assert!(
            app.take_effects()
                .iter()
                .any(|e| matches!(e, ShellEffect::FocusWindow { window } if *window == there))
        );

        let (app, _) = plain_app();
        let window = app.focused_window().unwrap();
        let source = background_tab(&app, &window, "https://source.example/");
        let other = background_tab(&app, &window, "https://other.example/");
        let peek = app
            .dispatch_action(Action::OpenPeek {
                window: window.clone(),
                url: "https://peek.example/".into(),
                source: Some(source.clone()),
            })
            .unwrap()
            .tab
            .unwrap();
        assert!(
            app.pages_closed_by(&Action::CloseTabs {
                tabs: vec![source.clone()],
                last_closes_window: false,
            })
            .all()
            .contains(&peek)
        );
        let chosen = app
            .closing_after_asking(
                Action::CloseTabs {
                    tabs: vec![source.clone(), other.clone(), peek.clone()],
                    last_closes_window: false,
                },
                &[source.clone(), other.clone()],
                std::slice::from_ref(&peek),
                false,
            )
            .expect("other tab can close");
        let closes = app.pages_closed_by(&chosen).all();
        assert!(!closes.contains(&peek) && !closes.contains(&source) && closes.contains(&other));

        let first = background_tab(&app, &window, "https://first.example/");
        let second = background_tab(&app, &window, "https://second.example/");
        let group = app
            .dispatch_action(Action::CreateGroup {
                tabs: vec![first.clone(), second.clone()],
                name: "Pair".into(),
            })
            .unwrap()
            .group
            .unwrap();
        let chosen = app
            .closing_after_asking(
                Action::CloseGroup {
                    group: group.clone(),
                },
                std::slice::from_ref(&first),
                std::slice::from_ref(&second),
                false,
            )
            .expect("rest of group closes");
        assert_eq!(chosen, Action::CloseGroup { group });
        assert_eq!(app.pages_closed_by(&chosen).all(), vec![first]);
        assert!(app.store().snapshot().group_of(second.as_str()).is_none());

        let little = open_window(
            &app,
            WindowKind::LittleArdia,
            None,
            Some("https://form.example/"),
        );
        let page = app
            .store()
            .snapshot()
            .active_tab(little.as_str())
            .unwrap()
            .id
            .clone();
        let gone = Action::SwitchProfile {
            window: little,
            profile: ProfileId::new("deleted-while-asking"),
        };
        assert_eq!(
            app.closing_after_asking(gone, std::slice::from_ref(&page), &[], false),
            None
        );
    }

    #[test]
    fn a_page_that_stays_cancels_a_container_change_instead_of_closing_its_siblings() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, _) = plain_app();
        let window = app.focused_window().unwrap();
        let home = app.store().snapshot().profile_order[0].clone();
        let work = app.store().snapshot().profiles[&home].containers[1]
            .id
            .clone();
        let asks = background_tab(&app, &window, "https://form.example/");
        let quiet = background_tab(&app, &window, "https://quiet.example/");
        for tab in [&asks, &quiet] {
            app.dispatch_action(Action::MoveTabToContainer {
                tab: tab.clone(),
                container: Some(work.clone()),
            })
            .unwrap();
        }
        let delete = Action::DeleteContainer {
            profile: home,
            container: work.clone(),
        };
        let mut both = vec![asks.clone(), quiet.clone()];
        both.sort();
        assert_eq!(app.pages_closed_by(&delete).unloaded, both);
        assert_eq!(
            app.closing_after_asking(
                delete.clone(),
                std::slice::from_ref(&quiet),
                std::slice::from_ref(&asks),
                false
            ),
            None
        );
        assert_eq!(
            app.closing_after_asking(delete.clone(), &both, &[], false),
            Some(delete.clone())
        );
        app.finish_closing(
            delete,
            both,
            std::slice::from_ref(&asks),
            Vec::new(),
            &HashSet::new(),
        );
        let snapshot = app.store().snapshot();
        assert!(
            snapshot.tab(quiet.as_str()).is_some(),
            "staying closes nothing"
        );
        assert_eq!(snapshot.tabs[&quiet].container_id, Some(work.clone()));
        assert!(
            snapshot.profiles[&snapshot.tabs[&quiet].profile_id]
                .container(&work)
                .is_some(),
            "and deletes nothing"
        );
    }

    #[test]
    fn user_and_system_quit_download_prompts_and_plugin_shutdown() {
        let (app, _) = quitting_app();
        app.request_quit_from_user();
        app.request_quit_from_user();
        app.request_quit();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, _) = quitting_app();
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("warnBeforeQuitting", true),
            from_sync: false,
        })
        .unwrap();
        app.take_effects();
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(!app.is_shutting_down() && terminate_answers(&mock).is_empty());
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert_eq!(terminate_answers(&mock), [true]);
        assert!(!mock.calls().contains(&MockCall::Quit));

        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_declined(current_attempt(&app));
        assert_eq!(terminate_answers(&mock), [false]);
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_declined(current_attempt(&app));
        app.hold_for_quit();
        emit_confirm_downloads(&mock, first_engine_window(&app), 9);
        app.pump();
        assert_eq!(download_questions(&app), [(2, true)]);

        let (app, mock) = quitting_app();
        assert!(!app.bridge.lock().windows.is_empty());
        downloading(&app, "chromium-download-1");
        app.take_effects();
        app.request_quit();
        assert_eq!(download_questions(&app), [(2, true)]);
        assert!(!app.is_shutting_down());
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert!(app.is_shutting_down());
        let window = first_engine_window(&app);
        emit_confirm_downloads(&mock, window, 7);
        app.pump();
        assert_eq!(download_questions(&app), []);
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        app.hold_for_quit();
        emit_confirm_downloads(&mock, window, 8);
        app.pump();
        assert_eq!(download_questions(&app), [(2, true)]);
    }

    #[test]
    fn a_relaunch_belongs_to_the_quit_that_asked_for_it() {
        let (app, _) = plain_app();
        app.request_quit_to_relaunch();
        assert!(quits(&app));
        assert!(app.quit_relaunches(), "a quit nothing held up relaunches");

        let (app, _) = quitting_app();
        app.request_quit_to_relaunch();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(
            !app.quit_relaunches(),
            "nothing relaunches while it still asks"
        );
        app.quit_with_downloads_declined(current_attempt(&app));
        assert!(!app.quit_relaunches());
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert!(app.is_shutting_down());
        assert!(
            !app.quit_relaunches(),
            "a later ordinary quit doesn't relaunch after the relaunch was declined"
        );

        let (app, _) = quitting_app();
        app.request_quit_to_relaunch();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert!(
            app.quit_relaunches(),
            "confirming however late still relaunches"
        );

        let (app, mock) = plain_app();
        app.request_quit_to_relaunch();
        assert!(app.quit_relaunches());
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        assert!(!app.is_shutting_down());
        assert!(
            !app.quit_relaunches(),
            "a quit the engine cancelled doesn't relaunch"
        );
        app.request_quit_from_user();
        assert!(quits(&app));
        assert!(!app.quit_relaunches());
    }

    #[test]
    fn system_quit_overflows_resyncs_and_in_flight_cancel_ordering() {
        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        emit_overflow(&mock, 1_000_000);
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(holds_terminate(&app));
        app.quit_with_downloads_declined(current_attempt(&app));
        assert_eq!(terminate_answers(&mock), [false]);
        assert!(mock.events().open_prompts().is_empty());

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert!(app.is_shutting_down());
        mock.emit(EngineEvent::QuitCancelled);
        emit_overflow(&mock, 2_000_000);
        app.pump();
        assert!(!app.is_shutting_down() && current_attempt(&app) == 0);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        mock.emit(system_quit_attempt("terminateUnanswered", "1"));
        emit_overflow(&mock, 3_000_000);
        app.pump();
        assert_eq!(current_attempt(&app), 0);
        assert!(!app.holds_system_quit());
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        emit_overflow(&mock, 4_000_000);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(app.holds_system_quit());
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

        let (app, mock) = quitting_app();
        mock.emit(EngineEvent::WillShutDown);
        emit_overflow(&mock, 5_000_000);
        app.pump();
        assert_eq!(
            *app.system_quit.lock(),
            crate::system_quit::SystemQuit::ShuttingDown { attempt: None }
        );
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert!(download_questions(&app).is_empty());
        assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        app.quit_with_downloads_confirmed(current_attempt(&app));
        download_questions(&app);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        drop(app.feed.take_counted());
        *app.events_ahead.lock() = VecDeque::from([EngineEvent::QuitCancelled]);
        app.resync();
        assert_eq!(terminate_attempts(&mock), [(true, Some("1".into()))]);
        app.events_ahead.lock().clear();
        app.quit_cancelled_by_engine();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(EngineEvent::WillShutDown);
        mock.emit(EngineEvent::QuitCancelled);
        drop(app.feed.take_counted());
        *app.events_ahead.lock() = VecDeque::from([EngineEvent::WillShutDown]);
        app.resync();
        app.apply_counted_events(vec![crate::counted::Counted::new(
            EngineEvent::WillShutDown,
        )]);
        assert!(!app.is_shutting_down());
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        drop(app.feed.take_counted());
        *app.events_ahead.lock() = VecDeque::from([EngineEvent::QuitCancelled]);
        app.quit_cancelled_by_engine();
        assert!(download_questions(&app).is_empty());
        app.events_ahead.lock().clear();
        app.quit_cancelled_by_engine();
        assert_eq!(download_questions(&app), [(1, true)]);
    }

    #[test]
    fn system_quit_refused_answers_and_superseded_attempts() {
        let (app, mock) = quitting_app();
        assert!(!holds_terminate(&app));
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(holds_terminate(&app));
        mock.refuse_terminate_answers(true);
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert!(!holds_terminate(&app));
        mock.refuse_terminate_answers(false);
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(holds_terminate(&app));
        app.quit_with_downloads_declined(current_attempt(&app));
        assert!(!holds_terminate(&app));

        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        assert!(
            download_questions(&app).is_empty()
                && !app.is_shutting_down()
                && terminate_answers(&mock).is_empty()
        );
        mock.emit(system_quit_attempt("terminateRequested", "4"));
        mock.emit(system_quit_attempt("terminateUnanswered", "4"));
        app.pump();
        assert!(
            download_questions(&app).is_empty()
                && !app.is_shutting_down()
                && terminate_answers(&mock).is_empty()
        );

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        mock.emit(system_quit_attempt("terminateUnanswered", "1"));
        app.pump();
        assert_eq!(current_attempt(&app), 0);
        assert!(
            app.take_effects()
                .contains(&ShellEffect::DismissQuitQuestion { attempt: first })
        );
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_confirmed(first);
        assert!(terminate_attempts(&mock).is_empty());
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        mock.emit(system_quit_attempt("terminateUnanswered", "1"));
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert!(!app.is_shutting_down() && terminate_attempts(&mock).is_empty());
        app.pump();
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(terminate_attempts(&mock).is_empty());

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        mock.events().settle_prompt(&PromptKey::Terminate);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert_ne!(current_attempt(&app), first);
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        mock.refuse_terminate_answers(true);
        app.quit_with_downloads_confirmed(current_attempt(&app));
        mock.refuse_terminate_answers(false);
        assert!(!app.is_shutting_down() && current_attempt(&app) == 0);
        mock.emit(system_quit_attempt("terminateUnanswered", "1"));
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(
            terminate_attempts(&mock)
                .iter()
                .all(|(_, a)| a.as_deref() != Some("2"))
        );

        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        mock.emit(EngineEvent::MenuCommand {
            command: "terminateUnanswered".into(),
            arg: None,
        });
        app.pump();
        assert_eq!(current_attempt(&app), 0);
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        app.quit_with_downloads_confirmed(first);
        assert!(terminate_answers(&mock).is_empty());

        let (app, mock) = quitting_app();
        mock.emit(EngineEvent::WillShutDown);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert!(!app.is_shutting_down());
        assert_eq!(download_questions(&app), [(1, true)]);
        assert!(terminate_attempts(&mock).is_empty());
    }

    #[test]
    fn unnumbered_automatic_joined_and_cancelled_system_quits() {
        for confirm_old in [true, false] {
            let (app, mock) = quitting_app();
            mock.emit(system_quit());
            app.pump();
            assert_eq!(download_questions(&app), [(1, true)]);
            let first = current_attempt(&app);
            mock.emit(EngineEvent::QuitCancelled);
            mock.emit(system_quit());
            if confirm_old {
                app.quit_with_downloads_confirmed(first);
                assert!(!app.is_shutting_down());
            } else {
                app.quit_with_downloads_declined(first);
            }
            assert!(terminate_attempts(&mock).is_empty());
            app.pump();
            assert_eq!(download_questions(&app), [(1, true)]);
            if confirm_old {
                app.quit_with_downloads_confirmed(current_attempt(&app));
                assert_eq!(terminate_attempts(&mock), [(true, Some("~2".into()))]);
            }
        }

        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        app.pump();
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert_eq!(terminate_attempts(&mock), [(true, Some("~1".into()))]);
        download_questions(&app);
        mock.emit(system_quit());
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit());
        app.pump();
        assert_eq!(terminate_attempts(&mock), [(true, Some("~1".into()))]);
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        mock.emit(EngineEvent::WillShutDown);
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert_ne!(current_attempt(&app), first);
        app.quit_with_downloads_confirmed(first);
        app.quit_with_downloads_declined(first);
        assert!(terminate_attempts(&mock).is_empty());
        app.quit_with_downloads_confirmed(current_attempt(&app));
        assert_eq!(terminate_attempts(&mock), [(true, Some("2".into()))]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        app.quit_with_downloads_confirmed(current_attempt(&app));
        mock.refuse_terminate_answers(true);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        mock.refuse_terminate_answers(false);
        assert!(!app.is_shutting_down());
        app.take_effects();
        mock.emit(system_quit_attempt("terminateUnanswered", "2"));
        mock.emit(system_quit_attempt("terminateRequested", "3"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        app.quit_with_downloads_confirmed(current_attempt(&app));
        mock.emit(EngineEvent::WillShutDown);
        app.pump();
        mock.refuse_terminate_answers(true);
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        mock.refuse_terminate_answers(false);
        assert!(app.is_shutting_down());
        let count_2 = |only_yes: bool| {
            terminate_attempts(&mock)
                .iter()
                .filter(|(q, a)| (!only_yes || *q) && a.as_deref() == Some("2"))
                .count()
        };
        let before = count_2(false);
        mock.emit(EngineEvent::EventsDropped {
            count: 1,
            resync: true,
        });
        app.pump();
        assert!(count_2(true) > before);

        let (app, mock) = quitting_app();
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        app.request_quit_from_user();
        assert!(download_questions(&app).is_empty());
        mock.emit(system_quit_attempt("terminateRequested", "2"));
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        assert_ne!(current_attempt(&app), first);
        app.quit_with_downloads_confirmed(first);
        app.quit_with_downloads_declined(first);
        assert!(terminate_attempts(&mock).is_empty());

        let (app, mock) = quitting_app();
        mock.emit(system_quit());
        app.pump();
        assert_eq!(download_questions(&app), [(1, true)]);
        let first = current_attempt(&app);
        app.quit_with_downloads_declined(first);
        assert_eq!(terminate_answers(&mock), [false]);
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);
        let second = current_attempt(&app);
        assert_ne!(first, second);
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        app.quit_with_downloads_declined(first);
        app.quit_with_downloads_confirmed(first);
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), []);
        assert!(!app.is_shutting_down());
        app.quit_with_downloads_confirmed(second);
        assert!(quits(&app));

        let (app, mock) = quitting_app();
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);
        let own = current_attempt(&app);
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert!(download_questions(&app).is_empty());
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        assert_eq!(current_attempt(&app), own);
        app.quit_with_downloads_confirmed(own);
        assert!(quits(&app) && terminate_answers(&mock).is_empty());

        let (app, mock) = quitting_app();
        app.request_quit_from_user();
        assert_eq!(download_questions(&app), [(1, true)]);
        let own = current_attempt(&app);
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        mock.emit(EngineEvent::QuitCancelled);
        mock.emit(EngineEvent::WillShutDown);
        app.pump();
        app.quit_with_downloads_confirmed(own);
        assert!(!quits(&app));

        for end_via_unanswered in [false, true] {
            let (app, mock) = quitting_app();
            let id = if end_via_unanswered { "11" } else { "9" };
            mock.emit(system_quit_attempt("terminateRequested", id));
            app.pump();
            assert_eq!(download_questions(&app), [(1, true)]);
            let answered = current_attempt(&app);
            app.quit_with_downloads_confirmed(answered);
            assert_eq!(terminate_attempts(&mock), [(true, Some(id.into()))]);
            assert!(app.is_shutting_down());
            if end_via_unanswered {
                mock.emit(system_quit_attempt("terminateUnanswered", id));
            } else {
                mock.emit(EngineEvent::QuitCancelled);
            }
            app.pump();
            assert!(!app.is_shutting_down());
            app.request_quit_from_user();
            assert_ne!(current_attempt(&app), answered);
            assert_eq!(download_questions(&app), [(1, true)]);
        }
    }

    #[test]
    fn rejected_update_holds_quits_and_download_confirmations() {
        let caches = setup_rejected_update(true);
        let (app, _) = plain_app();
        let asked = std::time::Instant::now();
        app.request_quit_from_user();
        assert!(!quits(&app));
        let attempt = current_attempt(&app);
        assert!(matches!(
            crate::updater::answer_for_staged("100", "1.0", None, false),
            crate::updater::StagedAnswer::Skip
        ));
        crate::updater::wait_for_skip_probe_for_test();
        app.check_update_hold(attempt, asked);
        assert!(!quits(&app));
        std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
        crate::updater::recheck_skip_probe_for_test();
        app.check_update_hold(attempt, asked);
        assert!(quits(&app));
        assert!(!crate::updater::rejected_update_outstanding());

        let _caches = setup_rejected_update(false);
        let (app, _) = plain_app();
        app.request_quit_from_user();
        let attempt = current_attempt(&app);
        app.check_update_hold(attempt, std::time::Instant::now());
        assert!(!quits(&app));
        let past = std::time::Instant::now() + crate::updater::REJECTED_UPDATE_HOLD;
        app.check_update_hold(attempt, past);
        assert!(quits(&app));
        app.check_update_hold(attempt, past);
        assert!(!quits(&app));

        let _caches = setup_rejected_update(false);
        let (app, _) = plain_app();
        app.request_quit_from_user();
        let ended = current_attempt(&app);
        app.end_quit_attempt(ended);
        app.request_quit_from_user();
        let next = current_attempt(&app);
        assert_ne!(next, ended);
        crate::updater::answer_for_staged("100", "1.0", None, false);
        crate::updater::wait_for_skip_probe_for_test();
        app.check_update_hold(ended, std::time::Instant::now());
        assert!(!quits(&app));
        app.check_update_hold(next, std::time::Instant::now());
        assert!(quits(&app));

        let caches = setup_rejected_update(true);
        let (app, mock) = plain_app();
        let asked = std::time::Instant::now();
        mock.emit(system_quit_attempt("terminateRequested", "7"));
        app.pump();
        assert!(app.holds_system_quit() && terminate_attempts(&mock).is_empty());
        let attempt = current_attempt(&app);
        assert!(matches!(
            crate::updater::answer_for_staged("100", "1.0", None, false),
            crate::updater::StagedAnswer::Skip
        ));
        crate::updater::wait_for_skip_probe_for_test();
        app.check_update_hold(attempt, asked);
        assert!(terminate_attempts(&mock).is_empty());
        std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
        crate::updater::recheck_skip_probe_for_test();
        app.check_update_hold(attempt, asked);
        assert_eq!(terminate_attempts(&mock), [(true, Some("7".into()))]);

        let caches = setup_rejected_update(true);
        let (app, mock) = quitting_app();
        let window = first_engine_window(&app);
        emit_confirm_downloads(&mock, window, 41);
        app.pump();
        app.answer_close_with_downloads(41, true);
        assert!(has_resolved_downloads(&mock, 41));
        app.hold_for_quit();
        emit_confirm_downloads(&mock, window, 42);
        app.pump();
        let asked = std::time::Instant::now();
        app.answer_close_with_downloads(42, true);
        assert!(!has_resolved_downloads(&mock, 42));
        assert!(matches!(
            crate::updater::answer_for_staged("100", "1.0", None, false),
            crate::updater::StagedAnswer::Skip
        ));
        crate::updater::wait_for_skip_probe_for_test();
        app.check_download_quit_hold(42, asked);
        assert!(!has_resolved_downloads(&mock, 42));
        std::fs::remove_dir_all(caches.path().join("abc")).unwrap();
        crate::updater::recheck_skip_probe_for_test();
        app.check_download_quit_hold(42, asked);
        assert!(has_resolved_downloads(&mock, 42));

        let _caches = setup_rejected_update(false);
        let (app, mock) = quitting_app();
        let window = first_engine_window(&app);
        app.hold_for_quit();
        emit_confirm_downloads(&mock, window, 55);
        app.pump();
        app.answer_close_with_downloads(55, true);
        mock.emit(EngineEvent::QuitCancelled);
        app.pump();
        crate::updater::answer_for_staged("100", "1.0", None, false);
        crate::updater::wait_for_skip_probe_for_test();
        app.check_download_quit_hold(55, std::time::Instant::now());
        assert!(!has_resolved_downloads(&mock, 55));

        let _caches = setup_rejected_update(false);
        let (app, mock) = quitting_app();
        let window = first_engine_window(&app);
        app.hold_for_quit();
        emit_confirm_downloads(&mock, window, 56);
        app.pump();
        assert_eq!(download_questions(&app), [(2, true)]);
        app.answer_close_with_downloads(56, true);
        app.resync();
        assert!(download_questions(&app).is_empty());

        let _caches = setup_rejected_update(false);
        let (app, mock) = quitting_app();
        let window = first_engine_window(&app);
        emit_confirm_downloads(&mock, window, 57);
        app.pump();
        assert_eq!(download_questions(&app), [(1, false)]);
        app.hold_for_quit();
        app.answer_close_with_downloads(57, true);
        assert!(has_resolved_downloads(&mock, 57));

        let _caches = setup_rejected_update(true);
        assert!(matches!(
            crate::updater::answer_for_staged("100", "1.0", None, false),
            crate::updater::StagedAnswer::Skip
        ));
        crate::updater::wait_for_skip_probe_for_test();
        assert!(crate::updater::rejected_update_outstanding());
        crate::updater::on_staged("101", "1.1", None);
        assert!(!crate::updater::rejected_update_outstanding());
    }

    #[test]
    fn answering_an_ordinary_quit_warning_after_a_joined_system_quit_ended_frees_subsequent_quits()
    {
        let warnings = crate::close_warnings::WarningCaptureGuard::new();
        let (app, mock) = plain_app();
        app.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set("warnBeforeQuitting", true),
            from_sync: false,
        })
        .unwrap();
        app.take_effects();

        app.request_quit_from_user();
        let first_attempt = current_attempt(&app);
        assert_ne!(first_attempt, 0);
        let first_reply = warnings.take_reply().expect("quit warning");
        mock.emit(system_quit_attempt("terminateRequested", "1"));
        app.pump();
        assert!(warnings.take_reply().is_none() && current_attempt(&app) == first_attempt);

        let confirm = || crate::close_warnings::WarningAnswer {
            confirmed: true,
            suppressed: false,
            dismissed: false,
        };
        mock.emit(EngineEvent::QuitCancelled);
        first_reply.send(confirm()).unwrap();
        app.poll_parked();
        assert!(!quits(&app) && terminate_attempts(&mock).is_empty() && current_attempt(&app) == 0);
        app.pump();
        assert_eq!(current_attempt(&app), 0);

        app.request_quit_from_user();
        let second_attempt = current_attempt(&app);
        assert!(second_attempt != 0 && second_attempt != first_attempt);
        warnings.take_reply().unwrap().send(confirm()).unwrap();
        app.poll_parked();
        assert!(quits(&app));
    }

    #[test]
    fn pump_skips_reconcile_and_profile_info_on_scroll_and_progress_events() {
        use ardia_engine::{EngineError, EngineEvent, PageMessage, PageScrollAck, ViewToken};

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        app.start();
        app.pump();
        let tab = app.active_tab().expect("active tab");
        let engine_tab = app.engine_tab(&tab).expect("bound engine tab");
        let profile = app.store().snapshot().profile_order[0].clone();
        let engine_profile = app.engine_profile(&profile).expect("bound engine profile");
        let _cached_dir = app
            .service_profile_dir(&profile)
            .expect("cached profile dir");

        mock.fail_profile_info(
            engine_profile,
            Some(EngineError::UnknownProfile(engine_profile)),
        );

        let reconciles_before = app.reconcile_runs.load(Ordering::Relaxed);
        let view = ViewToken::from_raw(1).expect("view token");
        for i in 0..100 {
            mock.emit(EngineEvent::PageScroll {
                view,
                ack: PageScrollAck::Update,
                consumed: true,
            });
            mock.emit(EngineEvent::PageOverscroll {
                view,
                allows_horizontal: true,
            });
            mock.emit(EngineEvent::StatusText {
                tab: engine_tab,
                text: format!("https://link-{i}.example/"),
            });
            mock.emit(EngineEvent::ProgressChanged {
                tab: engine_tab,
                progress: f64::from(i) / 100.0,
            });
            mock.emit(EngineEvent::PageMessage {
                tab: engine_tab,
                message: PageMessage {
                    kind: "scroll".into(),
                    json: r#"{"y":120}"#.into(),
                    frame_id: String::new(),
                    origin: Some("https://example.com".into()),
                    main_frame: true,
                },
            });
            let report = app.pump();
            assert_eq!(report.events, 5);
        }
        assert_eq!(
            app.reconcile_runs.load(Ordering::Relaxed),
            reconciles_before,
            "pure scroll, overscroll, status, progress, and page messages must not trigger reconcile"
        );
        assert_eq!(
            app.engine_profile(&profile),
            Some(engine_profile),
            "pump must not call profile_info on already-watched profiles during scroll and progress ticks"
        );

        mock.fail_profile_info(engine_profile, None);
        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: "https://structural.example/".into(),
        });
        app.pump();
        assert!(
            app.reconcile_runs.load(Ordering::Relaxed) > reconciles_before,
            "structural engine events must still trigger reconcile"
        );
    }

    #[test]
    fn a_peek_that_learns_its_first_url_still_closes_on_back_once_expanded() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let source = app.active_tab().expect("active tab");
        let window = app
            .store()
            .snapshot()
            .tab(source.as_str())
            .expect("source")
            .window_id
            .clone();
        let peek = app
            .dispatch_action(Action::OpenPeek {
                window: window.clone(),
                url: "https://peek.example/article".into(),
                source: Some(source),
            })
            .unwrap()
            .tab
            .expect("peek tab");
        app.pump();
        app.dispatch_action(Action::UpdatePage {
            tab: peek.clone(),
            update: PageUpdate {
                url: Some(String::new()),
                ..PageUpdate::default()
            },
        })
        .unwrap();
        let engine_peek = app.engine_tab(&peek).expect("bound peek");
        mock.emit(EngineEvent::UrlChanged {
            tab: engine_peek,
            url: "https://peek.example/article".into(),
        });
        app.pump();
        assert!(!UiHost::back_to_new_tab(&*app, &peek));
        app.dispatch_action(Action::PromotePeek { window }).unwrap();
        app.pump();
        let state = app.store().snapshot();
        let expanded = state.tab(peek.as_str()).expect("expanded peek");
        assert!(!expanded.live.peek);
        let history = ardia_ui::content::nav_buttons::history_of(&state, expanded, &*app);
        assert!(history.back && history.back_closes);
    }

    #[test]
    fn same_url_title_updates_keep_history_searchable_without_duplicating_visits_or_chasing_churn()
    {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab = app.active_tab().expect("active tab");
        let engine_tab = app.engine_tab(&tab).expect("bound tab");
        let profile = app
            .store()
            .snapshot()
            .tab(tab.as_str())
            .expect("tab")
            .profile_id
            .clone();
        let url = "https://stream.example/live";
        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Loading channel...".into(),
        });
        app.pump();

        let state = app.store().snapshot();
        let engine_profile = state.engine_profile(&profile);
        let initial_entry = state
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url)
            .expect("visit");
        assert_eq!(initial_entry.visits, 1);
        assert_eq!(initial_entry.title, "Loading channel...");
        assert_eq!(initial_entry.favicon, None);

        let rev_before_dup = app.store().current().0;
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Loading channel...".into(),
        });
        app.pump();
        assert_eq!(app.store().current().0, rev_before_dup);

        let icon = "https://stream.example/favicon.ico";
        mock.emit(EngineEvent::FaviconChanged {
            tab: engine_tab,
            url: Some(icon.into()),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Streamer - Live".into(),
        });
        app.pump();
        let after_hydrate = app.store().snapshot();
        let hydrated_history =
            Arc::clone(after_hydrate.history.get(&engine_profile).expect("history"));
        let hydrated = hydrated_history.get(url).expect("visit");
        assert_eq!(hydrated.visits, 1);
        assert_eq!(hydrated.title, "Streamer - Live");
        assert_eq!(hydrated.favicon.as_deref(), Some(icon));

        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "(1) Streamer - Live".into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "(2) Streamer - Live".into(),
        });
        app.pump();
        let during_churn = app.store().snapshot();
        assert_eq!(
            during_churn.tab(tab.as_str()).expect("tab").title,
            "(2) Streamer - Live"
        );
        assert!(Arc::ptr_eq(
            &hydrated_history,
            during_churn.history.get(&engine_profile).expect("history")
        ));
        assert_eq!(
            during_churn
                .history
                .get(&engine_profile)
                .expect("history")
                .get(url)
                .expect("visit")
                .visits,
            1
        );

        mock.emit(EngineEvent::LoadingChanged {
            tab: engine_tab,
            loading: false,
        });
        app.pump();
        let after_settle = app.store().snapshot();
        let settled = after_settle
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url)
            .expect("visit");
        assert_eq!(settled.visits, 1);
        assert_eq!(settled.title, "(2) Streamer - Live");

        mock.emit(EngineEvent::DocumentCommitted { tab: engine_tab });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "(2) Streamer - Live".into(),
        });
        app.pump();
        let after_reload = app.store().snapshot();
        assert_eq!(
            after_reload
                .history
                .get(&engine_profile)
                .expect("history")
                .get(url)
                .expect("visit")
                .visits,
            2
        );

        let next_url = "https://stream.example/other";
        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: next_url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Other - Live".into(),
        });
        app.pump();
        let after_nav = app.store().snapshot();
        assert_eq!(
            after_nav
                .history
                .get(&engine_profile)
                .expect("history")
                .get(next_url)
                .expect("visit")
                .visits,
            1
        );
    }

    #[test]
    fn deferred_title_from_an_older_tab_never_overwrites_a_newer_visit_to_the_same_url() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab_a = app.active_tab().expect("active tab");
        let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
        let state = app.store().snapshot();
        let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
        let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
        let engine_profile = state.engine_profile(&profile);
        let tab_b = app
            .store()
            .dispatch(Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab::default(),
            })
            .expect("new tab b")
            .tab
            .expect("tab b id");
        app.reconcile();
        let engine_b = app.engine_tab(&tab_b).expect("bound tab b");
        let url = "https://stream.example/room/42";

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_a,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "Initial A".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "Hydrated A".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "(5) Stale A".into(),
        });
        app.pump();
        assert!(
            app.bridge
                .lock()
                .recorded_visit_pages
                .get(&tab_a)
                .and_then(|r| r.deferred.as_ref())
                .is_some()
        );

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_b,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_b,
            title: "Fresh Title B".into(),
        });
        app.pump();

        app.clear_recorded_visit(&tab_a);
        let after = app.store().snapshot();
        let entry = after
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url)
            .expect("visit");
        assert_eq!(entry.visits, 2);
        assert_eq!(entry.title, "Fresh Title B");
    }

    #[test]
    fn title_updates_from_an_older_tab_after_a_newer_visit_never_replace_saved_title() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab_a = app.active_tab().expect("active tab");
        let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
        let state = app.store().snapshot();
        let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
        let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
        let engine_profile = state.engine_profile(&profile);
        let tab_b = app
            .store()
            .dispatch(Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab::default(),
            })
            .expect("new tab b")
            .tab
            .expect("tab b id");
        app.reconcile();
        let engine_b = app.engine_tab(&tab_b).expect("bound tab b");
        let url = "https://stream.example/room/99";

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_a,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "Initial A".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "Hydrated A".into(),
        });
        app.pump();

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_b,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_b,
            title: "Fresh Title B".into(),
        });
        app.pump();

        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "(12) Late Deferred A".into(),
        });
        app.pump();
        assert!(
            app.bridge
                .lock()
                .recorded_visit_pages
                .get(&tab_a)
                .and_then(|r| r.deferred.as_ref())
                .is_none()
        );
        app.flush_deferred_visit(&tab_a, None);

        if let Some(recorded) = app.bridge.lock().recorded_visit_pages.get_mut(&tab_a) {
            recorded.last_meta_at = None;
        }
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_a,
            title: "(13) Late Immediate A".into(),
        });
        app.pump();

        let after = app.store().snapshot();
        let entry = after
            .history
            .get(&engine_profile)
            .expect("history")
            .get(url)
            .expect("visit");
        assert_eq!(entry.visits, 2);
        assert_eq!(entry.title, "Fresh Title B");
    }

    #[test]
    fn deferred_visit_timer_generation_ignores_stale_arms_and_flushes_on_quit() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab = app.active_tab().expect("active tab");
        let engine_tab = app.engine_tab(&tab).expect("bound tab");
        let state = app.store().snapshot();
        let profile = state.tab(tab.as_str()).expect("tab").profile_id.clone();
        let engine_profile = state.engine_profile(&profile);
        let url_a = "https://stream.example/a";
        let url_b = "https://stream.example/b";

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: url_a.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "A1".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "A2".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "A3".into(),
        });
        app.pump();
        let gen_a = app
            .bridge
            .lock()
            .recorded_visit_pages
            .get(&tab)
            .and_then(|r| r.timer_gen)
            .expect("page A armed a timer");

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: url_b.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "B1".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "B2".into(),
        });
        app.pump();
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "B3".into(),
        });
        app.pump();
        let gen_b = app
            .bridge
            .lock()
            .recorded_visit_pages
            .get(&tab)
            .and_then(|r| r.timer_gen)
            .expect("page B armed a timer");
        assert_ne!(gen_a, gen_b);

        app.flush_deferred_visit(&tab, Some(gen_a));
        {
            let bridge = app.bridge.lock();
            let recorded = bridge.recorded_visit_pages.get(&tab).expect("recorded B");
            assert_eq!(recorded.timer_gen, Some(gen_b));
            assert!(recorded.deferred.is_some());
        }
        assert_eq!(
            app.store()
                .snapshot()
                .history
                .get(&engine_profile)
                .expect("history")
                .get(url_b)
                .expect("visit B")
                .title,
            "B2"
        );

        app.hold_for_quit();
        assert_eq!(
            app.store()
                .snapshot()
                .history
                .get(&engine_profile)
                .expect("history")
                .get(url_b)
                .expect("visit B")
                .title,
            "B3"
        );
    }

    #[test]
    fn a_tab_keeps_retitling_its_history_entry_after_a_merged_visit_lands_for_the_same_page() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab = app.active_tab().expect("active tab");
        let engine_tab = app.engine_tab(&tab).expect("bound tab");
        let state = app.store().snapshot();
        let profile = state.tab(tab.as_str()).expect("tab").profile_id.clone();
        let engine_profile = state.engine_profile(&profile);
        let url = "https://stream.example/live";
        let entry = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .history
                .get(&engine_profile)
                .and_then(|history| history.get(url).cloned())
                .expect("visit")
        };

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_tab,
            url: url.into(),
        });
        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Loading channel...".into(),
        });
        app.pump();
        app.store()
            .dispatch(Action::RecordVisit {
                profile,
                url: url.into(),
                title: String::new(),
                favicon: None,
            })
            .expect("merged visit");
        assert_eq!(entry(&app).visits, 2);

        mock.emit(EngineEvent::TitleChanged {
            tab: engine_tab,
            title: "Streamer - Live".into(),
        });
        app.pump();
        assert_eq!(
            entry(&app).title,
            "Streamer - Live",
            "a visit merged in from the engine or sync doesn't freeze the tab's title"
        );
        assert_eq!(entry(&app).visits, 2);
    }

    #[test]
    fn an_older_tab_writes_titles_again_once_the_newer_tab_on_its_page_closes() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab_a = app.active_tab().expect("active tab");
        let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
        let state = app.store().snapshot();
        let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
        let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
        let engine_profile = state.engine_profile(&profile);
        let tab_b = app
            .store()
            .dispatch(Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab::default(),
            })
            .expect("new tab b")
            .tab
            .expect("tab b id");
        app.reconcile();
        let engine_b = app.engine_tab(&tab_b).expect("bound tab b");
        let url = "https://mail.example/inbox";
        let title_of = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .history
                .get(&engine_profile)
                .and_then(|history| history.get(url).map(|entry| entry.title.clone()))
                .expect("visit")
        };
        let title = |engine_tab, text: &str| {
            mock.emit(EngineEvent::TitleChanged {
                tab: engine_tab,
                title: text.into(),
            });
            app.pump();
        };

        mock.emit(EngineEvent::UrlChanged {
            tab: engine_a,
            url: url.into(),
        });
        title(engine_a, "Inbox");
        mock.emit(EngineEvent::UrlChanged {
            tab: engine_b,
            url: url.into(),
        });
        title(engine_b, "Inbox (B)");
        title(engine_a, "(1) Inbox");
        assert_eq!(title_of(&app), "Inbox (B)");

        app.clear_recorded_visit(&tab_b);
        title(engine_a, "(2) Inbox");
        assert_eq!(
            title_of(&app),
            "(2) Inbox",
            "with the newer tab gone the older tab's titles reach History again"
        );
    }

    #[test]
    fn closing_the_newest_of_three_tabs_only_releases_the_next_newest_tab() {
        use ardia_engine::EngineEvent;

        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, mock) = plain_app();
        let tab_a = app.active_tab().expect("active tab");
        let engine_a = app.engine_tab(&tab_a).expect("bound tab a");
        let state = app.store().snapshot();
        let window = state.tab(tab_a.as_str()).expect("tab a").window_id.clone();
        let profile = state.tab(tab_a.as_str()).expect("tab a").profile_id.clone();
        let engine_profile = state.engine_profile(&profile);
        let new_tab = |app: &AppCoordinator| {
            let tab = app
                .store()
                .dispatch(Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::actions::NewTab::default(),
                })
                .expect("new tab")
                .tab
                .expect("tab id");
            app.reconcile();
            let engine = app.engine_tab(&tab).expect("bound tab");
            (tab, engine)
        };
        let (tab_b, engine_b) = new_tab(&app);
        let (tab_c, engine_c) = new_tab(&app);
        let url = "https://mail.example/inbox/three";
        let title_of = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .history
                .get(&engine_profile)
                .and_then(|history| history.get(url).map(|entry| entry.title.clone()))
                .expect("visit")
        };
        let visit = |engine_tab, text: &str| {
            mock.emit(EngineEvent::UrlChanged {
                tab: engine_tab,
                url: url.into(),
            });
            mock.emit(EngineEvent::TitleChanged {
                tab: engine_tab,
                title: text.into(),
            });
            app.pump();
        };
        let title = |engine_tab, text: &str| {
            mock.emit(EngineEvent::TitleChanged {
                tab: engine_tab,
                title: text.into(),
            });
            app.pump();
        };

        visit(engine_a, "Title A");
        visit(engine_b, "Title B");
        visit(engine_c, "Title C");
        assert_eq!(title_of(&app), "Title C");

        app.clear_recorded_visit(&tab_c);
        title(engine_a, "Stale A");
        assert_eq!(
            title_of(&app),
            "Title C",
            "closing C keeps A superseded while B is still open"
        );
        title(engine_b, "Title B2");
        assert_eq!(
            title_of(&app),
            "Title B2",
            "closing C releases only the next newest tab B"
        );
        title(engine_a, "Still Stale A");
        assert_eq!(title_of(&app), "Title B2");

        app.clear_recorded_visit(&tab_b);
        title(engine_a, "Title A2");
        assert_eq!(
            title_of(&app),
            "Title A2",
            "closing B releases the remaining tab A"
        );
    }
}
