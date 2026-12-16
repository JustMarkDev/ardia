mod extensions;
pub(crate) mod keyboard;
mod menus;
mod site_icons;

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;

use ardia_engine::{
    AutofillPromptAction, DownloadCommand, NativeViewHandle, PasswordPromptAction, PermissionResult,
};
use ardia_state::ids::IdGen;
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, BrowserStore, PageUpdate, ProfileId, TabId, WindowId};
use ardia_theme::IconTheme;
use gpui::{AnyWindowHandle, Image};
use parking_lot::Mutex;

use crate::host::{
    CastCommand, ClearBrowsingData, Confirmation, HostCommand, HostTabView, ImportCommand,
    NativeMenuItem, PageCommand, PageEngineCommand, UiHost, UpdateCommand, UtilityWindowKind,
};
use crate::host_data::{
    CastDeviceState, CastPanel, ExtensionInstallView, ExtensionItem, ExtensionList,
    ExtensionPopupView, HostSignal, HostTopics, ImportProgress, ImportStage, StageState,
    SyncStatus,
};
use crate::pages::reader::ReaderStatus;

mod find;
mod new_tab;
mod plugins;

pub const ZOOM_LEVELS: [f64; 17] = [
    0.25,
    1.0 / 3.0,
    0.5,
    2.0 / 3.0,
    0.75,
    0.8,
    0.9,
    1.0,
    1.1,
    1.25,
    1.5,
    1.75,
    2.0,
    2.5,
    3.0,
    4.0,
    5.0,
];

pub fn zoom_after(current: f64, direction: i32) -> f64 {
    let at = ZOOM_LEVELS
        .iter()
        .position(|level| (level - current).abs() < 0.005)
        .unwrap_or_else(|| {
            ZOOM_LEVELS
                .iter()
                .position(|level| *level > current)
                .unwrap_or(ZOOM_LEVELS.len() - 1)
        });
    let next = match direction.signum() {
        1 => (at + 1).min(ZOOM_LEVELS.len() - 1),
        -1 => at.saturating_sub(1),
        _ => return 1.0,
    };
    ZOOM_LEVELS[next]
}

#[derive(Clone, Debug, PartialEq)]
pub enum HostCall {
    HapticAlignment,
    RaiseWindow(WindowId),
    Report(crate::report::state::ReportCommand),
    Live(ardia_state::live::LiveCommand),
    Settings(crate::settings::data::SettingsCall),
    SiteAnswer(TabId, crate::site::SiteAnswer),
    ContentBlocker(crate::site::model::ContentBlockerCommand),
    Update(UpdateCommand),
    PluginCommand(String, crate::host::PluginCommand),
    TurnPluginOff(String),
    TurnPluginOn(String),
    RefreshSitePanel(TabId),
    Replace {
        tab: TabId,
        query: String,
        replacement: String,
        all: bool,
    },
    Navigate {
        window: WindowId,
        tab: TabId,
        input: String,
    },
    TypedNavigation {
        tab: TabId,
        url: String,
    },
    BarLoad(TabId),
    Back(TabId),
    Forward(TabId),
    Reload {
        tab: TabId,
        hard: bool,
    },
    Stop(TabId),
    Mute {
        tab: TabId,
        muted: bool,
    },
    Zoom {
        tab: TabId,
        factor: f64,
    },
    ZoomStep {
        tab: TabId,
        direction: i32,
    },
    Find {
        tab: TabId,
        query: String,
        forward: bool,
    },
    StopFinding(TabId),
    DevTools(TabId),
    DevToolsTool(TabId, crate::host::DevToolsTool),
    DevToolsPanel(TabId, crate::host::DevToolsPanel),
    JumpToSelection(TabId),
    AppCommand {
        window: WindowId,
        command: String,
    },
    EnterPip(TabId),
    Pip(TabId),
    Cast(TabId),
    Share(TabId),
    CopyScreenshot(TabId),
    Download {
        id: String,
        command: DownloadCommand,
    },
    Reveal(String),
    Permission {
        request: String,
        result: PermissionResult,
        remember: bool,
    },
    Password {
        tab: TabId,
        action: PasswordPromptAction,
        username: Option<String>,
    },
    Autofill {
        tab: TabId,
        prompt: i64,
        action: AutofillPromptAction,
    },
    Extension {
        tab: TabId,
        extension: String,
    },
    LittleToMain(WindowId),
    Utility(UtilityWindowKind),
    IntroClosed {
        was_active: bool,
    },
    Import {
        source: String,
        profile: ProfileId,
    },
    CloseWindow(WindowId),
    Register(WindowId),
    Unregister(WindowId),
    PinExtension {
        window: WindowId,
        extension: String,
        pinned: bool,
    },
    CloseExtensionPopup(WindowId),
    FocusExtensionView(WindowId, ardia_engine::ViewToken),
    RemoveExtension {
        window: WindowId,
        extension: String,
    },
    StartCasting {
        tab: TabId,
        device: String,
        mode: i32,
    },
    CastSource {
        tab: TabId,
        screen: bool,
    },
    StopCasting {
        tab: TabId,
        device: String,
    },
    RefreshSync,
    SyncType {
        data_type: String,
        on: bool,
    },
    RunImport(crate::host_data::ImportPlan),
    CancelImport,
    ForgetImportKeys,
    RefreshImportBrowsers,
    OpenFile(WindowId),
    Dictate,
    Confirm {
        window: WindowId,
        question: Confirmation,
    },
    ClearBrowsingData {
        profile: ProfileId,
        request: ClearBrowsingData,
    },
    ClearContainerData {
        profile: ProfileId,
        container: ardia_state::ContainerId,
    },
    ShowMenu(Vec<NativeMenuItem>),
    ShowPopover(String),
    UpdatePopover(String),
    ClosePopover,
    SetDownloads {
        profiles: Vec<ProfileId>,
        folder: Option<String>,
        ask_where_to_save: Option<bool>,
    },
    Prompt(crate::host::TextPrompt),
    OpenPath(String),
    OpenDownload(String),
    Trash(String),
    OpenWhenDone(String),
    ToggleReader(TabId),
    PageEngine(PageEngineCommand),
    PageCommand {
        tab: TabId,
        command: PageCommand,
    },
    MediaAction {
        tab: TabId,
        action: crate::media::session::MediaAction,
    },
    DismissPlayer(TabId),
    ChooseSidebarPlayer(TabId),
    AnswerDisplay {
        tab: TabId,
        source: Option<String>,
        audio: bool,
    },
    ShareTabWith {
        tab: TabId,
        shared: TabId,
        audio: bool,
    },
    InstallCrx {
        window: WindowId,
        path: String,
    },
    SaveOnboarding(crate::host::OnboardingRecord),
    OnboardingSystem(crate::host::OnboardingSystemChoice),
    Sharing(bool),
    ProfileSynced(ProfileId, bool),
    ProfileTabsSynced(ProfileId, bool),
    StartCapture {
        window: WindowId,
        tab: TabId,
    },
    EndCapture(WindowId),
    CaptureArea {
        window: WindowId,
        frame: u64,
        area: crate::window::capture::CaptureRect,
    },
    CaptureScrolled(WindowId),
    RefreshCapture(WindowId),
    CaptureLookup {
        window: WindowId,
        ask: u64,
        point: (f32, f32),
    },
    CaptureBlock {
        window: WindowId,
        frame: u64,
        block: crate::window::capture::CaptureRect,
    },
    StopProgramControl,
    DismissControlPill,
    ResolveUnresponsive(TabId, bool),
    ResolveInstall(String, bool),
    AnswerHandoff {
        tab: TabId,
        id: String,
        done: bool,
    },
    TakeOverHandoff {
        tab: TabId,
        id: String,
    },
    TakeKeyboardFromPage(gpui::WindowId),
    FocusPage {
        tab: TabId,
    },
}

use extensions::PopupRecord;
type SidePanelRecord = (String, String, Option<Arc<Image>>, usize, u64);

pub struct HookAsk {
    pub id: String,
    pub text: String,
    pub answer:
        futures::channel::oneshot::Sender<Vec<ardia_state::omnibox::providers::ProviderRow>>,
}

pub struct SuggestionAsk {
    pub url: String,
    pub answer: futures::channel::oneshot::Sender<Option<String>>,
}

#[derive(Clone, Default)]
pub struct Staged {
    pub video_tour: bool,
    pub ntp_extras: Option<ardia_state::ntp_extras::NtpExtras>,
    pub navigation: HashMap<TabId, Vec<crate::window::page_overlays::NavigationStep>>,
    pub program_control: Option<crate::window::page_overlays::ProgramControl>,
    pub program_control_note: Option<String>,
    pub official_installing: Vec<String>,
    pub open_at_login: Option<crate::host::LoginItemState>,
    pub app_icons: Vec<crate::host::AppIconChoice>,
    pub app_icon_note: Option<&'static str>,
    pub file_icons: HashMap<String, Arc<gpui::Image>>,
    pub calendar: Option<Arc<crate::live::CalendarView>>,
    pub frozen_picture: Option<Arc<gpui::Image>>,
    pub frozen_tab_pictures: HashMap<TabId, Arc<gpui::Image>>,
    pub live: Option<Arc<ardia_state::live::LiveState>>,
    #[cfg(test)]
    pub live_feed: Option<Arc<crate::sidebar::live_folders::LiveFeed>>,
}

#[derive(Default)]
struct Recorded {
    tracks_page_slots: bool,
    page_views_never_attach: bool,
    window_corner: Option<crate::host::WindowCorner>,
    editing_pages: HashMap<TabId, Option<bool>>,
    page_slots: Vec<(TabId, ardia_engine::Rect)>,
    page_holes: Vec<(TabId, ardia_engine::PageHole)>,
    page_radius: f64,
    page_top_radius: f64,
    mounted_viewports: HashMap<WindowId, Vec<TabId>>,
    page_presses: std::collections::HashSet<WindowId>,
    swipe_lists: Vec<(WindowId, crate::window::swipe_overlay::SwipeList)>,
    agent_tabs: std::collections::HashSet<TabId>,
    inert_pages: std::collections::HashSet<WindowId>,
    tab_pictures: HashMap<TabId, Arc<gpui::RenderImage>>,
    retired_tab_pictures: Vec<Arc<gpui::RenderImage>>,
    wanted_pictures: Vec<TabId>,
    media_access: HashMap<TabId, crate::host_data::MediaCapture>,
    media_pips: HashSet<TabId>,
    remembered_pictures: Vec<TabId>,
    finished_tab_switches: Vec<(WindowId, TabId)>,
    switcher_keys_up: bool,
    launch_cards: std::collections::HashSet<TabId>,
    user_zooms: Vec<(WindowId, TabId)>,
    sidebar_edges: HashMap<WindowId, crate::sidebar::edge_peek::SidebarEdgeSink>,
    calls: Vec<HostCall>,
    #[cfg(any(test, feature = "preview"))]
    onboarding_record: Option<crate::host::OnboardingRecord>,
    #[cfg(test)]
    new_tab_hooks: new_tab::NewTabHooks,
    report: Option<Arc<crate::report::state::ReportView>>,
    official_plugins: Option<Vec<crate::host::OfficialPlugin>>,
    official_plugins_calls: usize,
    updater: Option<crate::host::UpdaterState>,
    pending_update: Option<crate::host::PendingUpdate>,
    staged: Staged,
    plugin_details: Vec<crate::host::PluginDetail>,
    access_disclosures: Vec<crate::plugins::disclosure::AccessDisclosure>,
    plugin_programs: Vec<crate::plugins::model::PluginPrograms>,
    official_failure: Option<String>,
    site_pages: HashMap<TabId, crate::site::SitePage>,
    site_panels: HashMap<TabId, crate::site::SitePanel>,
    selections: HashMap<TabId, crate::site::model::PageSelection>,
    live_selections: HashMap<TabId, String>,
    replace_notes: HashMap<TabId, crate::host::ReplaceNote>,
    hook_providers: Vec<ardia_state::omnibox::providers::PluginProvider>,
    hook_lookups: usize,
    hook_asks: Vec<HookAsk>,
    content_blocker: Option<crate::site::model::ContentBlockerView>,
    views: HashMap<TabId, (usize, usize)>,
    retiring_pages: HashMap<TabId, (usize, bool)>,
    resize_acks: HashMap<TabId, std::time::Duration>,
    devtools_layouts: HashMap<TabId, ardia_engine::DevToolsLayout>,
    #[cfg(test)]
    devtools_sizes: Vec<[f32; 2]>,
    page_focus_refused: std::collections::HashSet<TabId>,
    page_focus_asks: Vec<TabId>,
    keyboard: keyboard::KeyboardHolder,
    pages_to_refocus: Vec<(WindowId, TabId)>,
    page_frames: HashMap<TabId, ardia_engine::PageFrame>,
    page_overlays: HashMap<TabId, crate::window::page_overlays::PageOverlay>,
    icon_themes: HashMap<TabId, IconTheme>,
    find_matches: u32,
    installs: HashMap<WindowId, ExtensionInstallView>,
    pin_dialog: Option<WindowId>,
    extensions: Vec<ExtensionItem>,
    extension_new_tab_page: Option<String>,
    extension_new_tab_tabs: HashMap<TabId, String>,
    popups: HashMap<WindowId, PopupRecord>,
    last_extension_anchor: Option<crate::window::layout::Rect>,
    side_panels: HashMap<WindowId, SidePanelRecord>,
    casts: HashMap<TabId, CastPanel>,
    import: Option<ImportProgress>,
    imports: u64,
    sync: SyncStatus,
    browsers: Option<Vec<crate::host_data::ImportBrowser>>,
    favicons: HashMap<String, Arc<gpui::RenderImage>>,
    artworks: HashMap<String, Arc<Image>>,
    page_favicons: HashMap<String, Arc<gpui::RenderImage>>,
    page_favicon_addresses: HashMap<String, String>,
    inkers: HashMap<String, crate::primitives::favicon::FaviconInker>,
    backdrop: Option<Arc<gpui::RenderImage>>,
    retired_backdrops: Vec<Arc<gpui::RenderImage>>,
    backdrop_warms: Vec<(crate::primitives::favicon::Favicon, bool)>,
    backdrop_asks: Vec<(
        crate::primitives::favicon::Favicon,
        crate::host::PinnedBackdrop,
    )>,
    readers: HashMap<TabId, ReaderStatus>,
    installed_apps: HashMap<TabId, String>,
    confirm_answer: bool,
    sync_actions: Vec<crate::sync_api::SyncAction>,
    sync_answers: std::collections::VecDeque<crate::sync_api::SyncAnswer>,
    settings_values: HashMap<crate::settings::data::SettingsQuery, serde_json::Value>,
    settings_revisions: HashMap<crate::settings::data::SettingsQuery, u64>,
    settings_revision: u64,
    settings_replies: Vec<(String, Result<serde_json::Value, String>)>,
    settings_held:
        Option<Vec<futures::channel::oneshot::Sender<Result<serde_json::Value, String>>>>,
    profile_flags: HashMap<ProfileId, crate::host::ProfileFlags>,
    menus: menus::Menus,
    popover_events:
        Option<futures::channel::mpsc::UnboundedSender<crate::native_popover::PopoverEvent>>,
    prompt_answer: Option<Option<String>>,
    arc_themes: Vec<crate::host::ArcThemeChoice>,
    open_when_done: Vec<String>,
    webkit: bool,
    no_calendar_source: bool,
    no_global_shortcut: bool,
    engine_switching: bool,
    passkeys_entitled: bool,
    held_covers: Option<Vec<futures::channel::oneshot::Sender<Option<u64>>>>,
    covers_made: u64,
    cover_asks: Vec<(TabId, bool)>,
    uncovered: Vec<(TabId, u64)>,
    before_covers_settle: Option<Box<dyn FnOnce() + Send>>,
    unanswered_draw_probes:
        Option<Vec<futures::channel::oneshot::Sender<Option<crate::host::PageDrawState>>>>,
    approves_automation: bool,
    suggestion_asks: Vec<SuggestionAsk>,
    downloads: Option<crate::host::DownloadSettings>,
    capture_shown: Option<crate::window::capture::CaptureShown>,
    #[cfg(test)]
    scrolled_down: std::collections::HashSet<TabId>,
    native_display_picker: bool,
    display_sources_calls: usize,
    display_thumbnails_calls: usize,
}

pub struct MockUiHost {
    store: Arc<BrowserStore>,
    recorded: Mutex<Recorded>,
    signal: HostSignal,
    media: Mutex<crate::media::session::MediaBook>,
    display: Mutex<HashMap<TabId, crate::media::share::DisplayRequest>>,
    shares: Mutex<HashMap<TabId, (TabId, crate::media::share::TabShare)>>,
    unlock_refused: Mutex<bool>,
    native_popovers: Mutex<bool>,
}

thread_local! {
    static HOSTS_MADE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

fn next_launch_ids() -> IdGen {
    let made = HOSTS_MADE.with(|made| {
        made.set(made.get() + 1);
        made.get()
    });
    IdGen::with_launch(format!("mock{made}"))
}

pub fn fresh_state() -> BrowserState {
    BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        ardia_state::store::now_ms(),
    )
}

impl MockUiHost {
    pub fn native_sidebar_edge(
        &self,
        window: &WindowId,
        event: crate::sidebar::edge_peek::SidebarEdgeEvent,
    ) -> bool {
        let sink = self.recorded.lock().sidebar_edges.get(window).cloned();
        sink.map(|sink| sink(event)).is_some()
    }

    pub fn enable_page_slots(&self) {
        self.recorded.lock().tracks_page_slots = true;
    }

    pub fn enable_viewless_page_slots(&self) {
        let mut recorded = self.recorded.lock();
        recorded.tracks_page_slots = true;
        recorded.page_views_never_attach = true;
    }

    pub fn mounted_viewports(&self, window: &WindowId) -> Vec<TabId> {
        self.recorded
            .lock()
            .mounted_viewports
            .get(window)
            .cloned()
            .unwrap_or_default()
    }

    pub fn measured_page_slots(&self) -> Vec<(TabId, ardia_engine::Rect)> {
        self.recorded.lock().page_slots.clone()
    }
    pub fn measured_page_radius(&self) -> f64 {
        self.recorded.lock().page_radius
    }
    pub fn measured_page_top_radius(&self) -> f64 {
        self.recorded.lock().page_top_radius
    }

    pub fn measured_page_holes_for(&self, tab: &TabId) -> Vec<ardia_engine::PageHole> {
        self.recorded
            .lock()
            .page_holes
            .iter()
            .filter(|(cut, _)| cut == tab)
            .map(|(_, hole)| *hole)
            .collect()
    }

    pub fn set_tab_picture(&self, tab: &TabId, picture: Arc<gpui::RenderImage>) {
        {
            let mut recorded = self.recorded.lock();
            let replaced = recorded.tab_pictures.insert(tab.clone(), picture);
            recorded.retired_tab_pictures.extend(replaced);
        }
        self.signal.emit(HostTopics::PICTURES);
    }

    pub fn wanted_pictures(&self) -> Vec<TabId> {
        self.recorded.lock().wanted_pictures.clone()
    }

    fn retire_closed_tab_pictures(&self) {
        let state = self.store.snapshot();
        let mut recorded = self.recorded.lock();
        let closed: Vec<TabId> = recorded
            .tab_pictures
            .keys()
            .filter(|tab| state.tab(tab.as_str()).is_none())
            .cloned()
            .collect();
        for tab in closed {
            let retired = recorded.tab_pictures.remove(&tab);
            recorded.retired_tab_pictures.extend(retired);
        }
    }

    pub fn set_capture_shown(&self, shown: Option<crate::window::capture::CaptureShown>) {
        self.recorded.lock().capture_shown = shown;
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    pub fn answer_capture_lookup(&self, lookup: crate::window::capture::CaptureLookup) {
        if let Some(shown) = self.recorded.lock().capture_shown.as_mut() {
            shown.lookup = Some(lookup);
        }
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    fn close_capture(&self, call: HostCall) {
        {
            let mut recorded = self.recorded.lock();
            recorded.capture_shown = None;
            recorded.calls.push(call);
        }
        self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
    }

    pub fn remembered_pictures(&self) -> Vec<TabId> {
        self.recorded.lock().remembered_pictures.clone()
    }

    pub fn take_finished_tab_switches(&self) -> Vec<(WindowId, TabId)> {
        std::mem::take(&mut self.recorded.lock().finished_tab_switches)
    }

    pub fn close_menu(&self, keys_up: bool) {
        let mut recorded = self.recorded.lock();
        recorded.switcher_keys_up = keys_up;
        recorded.menus.native_menu_open = false;
        drop(recorded);
        self.signal.emit(HostTopics::MENU_CLOSED);
    }

    pub fn set_native_menu_open(&self, open: bool) {
        self.recorded.lock().menus.native_menu_open = open;
    }

    pub fn note_launch(&self) {
        let state = self.store.snapshot();
        self.recorded.lock().launch_cards = state
            .window_order
            .iter()
            .filter_map(|window| state.active_tab(window.as_str()))
            .map(|tab| tab.id.clone())
            .collect();
    }

    #[cfg(test)]
    pub fn scroll_toolbar_down(&self, tab: &TabId) {
        self.recorded.lock().scrolled_down.insert(tab.clone());
        self.signal.emit(HostTopics::PAGE);
    }

    pub fn set_settings_value(
        &self,
        query: crate::settings::data::SettingsQuery,
        value: serde_json::Value,
    ) {
        let mut recorded = self.recorded.lock();
        recorded.settings_revision += 1;
        let revision = recorded.settings_revision;
        recorded.settings_revisions.insert(query.clone(), revision);
        recorded.settings_values.insert(query, value);
    }

    pub fn set_profile_flags(&self, profile: ProfileId, flags: crate::host::ProfileFlags) {
        self.recorded.lock().profile_flags.insert(profile, flags);
    }

    pub fn reply_to_settings(&self, variant: &str, value: serde_json::Value) {
        self.recorded
            .lock()
            .settings_replies
            .push((variant.to_owned(), Ok(value)));
    }

    pub fn refuse_settings(&self, variant: &str, problem: &str) {
        self.recorded
            .lock()
            .settings_replies
            .push((variant.to_owned(), Err(problem.to_owned())));
    }

    pub fn hold_settings(&self) {
        self.recorded.lock().settings_held = Some(Vec::new());
    }

    pub fn answer_held_settings(&self, at: usize, answer: Result<serde_json::Value, String>) {
        if let Some(held) = &mut self.recorded.lock().settings_held {
            let _ = held.remove(at).send(answer);
        }
    }

    pub fn settings_calls(&self) -> Vec<crate::settings::data::SettingsCall> {
        self.recorded
            .lock()
            .calls
            .iter()
            .filter_map(|call| match call {
                HostCall::Settings(call) => Some(call.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn set_site_page(&self, tab: TabId, page: Option<crate::site::SitePage>) {
        let mut recorded = self.recorded.lock();
        match page {
            Some(page) => recorded.site_pages.insert(tab, page),
            None => recorded.site_pages.remove(&tab),
        };
    }

    pub fn set_content_blocker(&self, view: Option<crate::site::model::ContentBlockerView>) {
        self.recorded.lock().content_blocker = view;
    }

    pub fn set_site_panel(&self, tab: TabId, panel: crate::site::SitePanel) {
        self.recorded.lock().site_panels.insert(tab, panel);
    }

    pub fn set_page_selection(
        &self,
        tab: TabId,
        selection: Option<crate::site::model::PageSelection>,
    ) {
        let mut recorded = self.recorded.lock();
        match selection {
            Some(selection) => recorded.selections.insert(tab, selection),
            None => recorded.selections.remove(&tab),
        };
    }

    pub fn set_hook_providers(
        &self,
        providers: Vec<ardia_state::omnibox::providers::PluginProvider>,
    ) {
        self.recorded.lock().hook_providers = providers;
    }

    pub fn hook_lookups(&self) -> usize {
        self.recorded.lock().hook_lookups
    }

    pub fn take_hook_asks(&self) -> Vec<HookAsk> {
        std::mem::take(&mut self.recorded.lock().hook_asks)
    }

    pub fn set_live_selection(&self, tab: TabId, text: &str) {
        self.recorded
            .lock()
            .live_selections
            .insert(tab, text.to_owned());
    }

    pub fn new(store: Arc<BrowserStore>) -> Arc<Self> {
        Arc::new(MockUiHost {
            store,
            recorded: Mutex::new(Recorded {
                find_matches: 3,
                ..Recorded::default()
            }),
            signal: HostSignal::new(),
            media: Mutex::new(crate::media::session::MediaBook::default()),
            display: Mutex::new(HashMap::new()),
            shares: Mutex::new(HashMap::new()),
            unlock_refused: Mutex::new(false),
            native_popovers: Mutex::new(false),
        })
    }

    pub fn refuse_unlock(&self, refused: bool) {
        *self.unlock_refused.lock() = refused;
    }

    pub fn set_display_request(&self, tab: &TabId, request: crate::media::share::DisplayRequest) {
        self.display.lock().insert(tab.clone(), request);
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn set_native_display_picker(&self, enabled: bool) {
        self.recorded.lock().native_display_picker = enabled;
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn display_sources_calls(&self) -> usize {
        self.recorded.lock().display_sources_calls
    }

    pub fn display_thumbnails_calls(&self) -> usize {
        self.recorded.lock().display_thumbnails_calls
    }

    pub fn set_share_bar(
        &self,
        tab: &TabId,
        capturer: &TabId,
        share: crate::media::share::TabShare,
    ) {
        self.shares
            .lock()
            .insert(tab.clone(), (capturer.clone(), share));
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn clear_share_bar(&self, tab: &TabId) {
        self.shares.lock().remove(tab);
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn set_media_access(&self, tab: &TabId, access: crate::host_data::MediaCapture) {
        self.recorded
            .lock()
            .media_access
            .insert(tab.clone(), access);
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn set_media_pip_open(&self, tab: &TabId, open: bool) {
        if open {
            self.recorded.lock().media_pips.insert(tab.clone());
        } else {
            self.recorded.lock().media_pips.remove(tab);
        }
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn set_now_playing(
        &self,
        tab: &TabId,
        report: Option<crate::media::session::NowPlaying>,
        now_ms: f64,
    ) {
        let state = self.store.snapshot();
        self.media.lock().apply(&state, tab, report, now_ms);
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    pub fn set_updater(&self, updater: Option<crate::host::UpdaterState>) {
        self.recorded.lock().updater = updater;
    }

    pub fn set_pending_update(&self, pending: Option<crate::host::PendingUpdate>) {
        self.recorded.lock().pending_update = pending;
        self.signal.emit(crate::host_data::HostTopics::UPDATES);
    }

    pub fn stage(&self, edit: impl FnOnce(&mut Staged)) {
        edit(&mut self.recorded.lock().staged);
        self.signal.emit(crate::host_data::HostTopics::PAGE);
    }

    fn staged(&self) -> Staged {
        self.recorded.lock().staged.clone()
    }

    pub fn fresh() -> Arc<Self> {
        Self::new(Arc::new(BrowserStore::in_memory(
            fresh_state(),
            next_launch_ids(),
        )))
    }

    pub fn set_webkit(&self, offered: bool, switching: bool, passkeys_entitled: bool) {
        let mut recorded = self.recorded.lock();
        recorded.webkit = offered;
        recorded.engine_switching = switching;
        recorded.passkeys_entitled = passkeys_entitled;
    }

    pub fn set_calendar_source(&self, offered: bool) {
        self.recorded.lock().no_calendar_source = !offered;
    }

    pub fn set_global_shortcut(&self, offered: bool) {
        self.recorded.lock().no_global_shortcut = !offered;
    }

    pub fn set_live(&self, live: ardia_state::live::LiveState) {
        self.stage(|staged| staged.live = Some(Arc::new(live)));
    }

    pub fn sync_live(&self, live: ardia_state::live::LiveState) {
        self.recorded.lock().staged.live = Some(Arc::new(live));
        self.signal.emit(crate::host_data::HostTopics::PEOPLE);
    }

    #[cfg(test)]
    pub fn set_live_folder(
        &self,
        folder: crate::sidebar::live_folders::rows::Folder,
        data: crate::sidebar::live_folders::rows::FolderData,
    ) {
        self.stage(|staged| {
            staged.live_feed = Some(Arc::new(crate::sidebar::live_folders::LiveFeed {
                folders: vec![(folder, data)],
                ..Default::default()
            }));
        });
    }

    pub fn calls(&self) -> Vec<HostCall> {
        self.recorded.lock().calls.clone()
    }

    pub fn take_calls(&self) -> Vec<HostCall> {
        std::mem::take(&mut self.recorded.lock().calls)
    }

    pub fn set_icon_theme(&self, tab: TabId, theme: IconTheme) {
        self.recorded.lock().icon_themes.insert(tab, theme);
    }

    pub fn hold_covers(&self) {
        self.recorded.lock().held_covers = Some(Vec::new());
    }

    pub fn approve_automation(&self) {
        self.recorded.lock().approves_automation = true;
    }

    pub fn take_suggestion_asks(&self) -> Vec<SuggestionAsk> {
        std::mem::take(&mut self.recorded.lock().suggestion_asks)
    }

    pub fn leave_draw_probes_unanswered(&self) {
        self.recorded.lock().unanswered_draw_probes = Some(Vec::new());
    }

    pub fn release_covers(&self) {
        let held = {
            let mut recorded = self.recorded.lock();
            let held = recorded.held_covers.take().unwrap_or_default();
            let first = recorded.covers_made + 1;
            recorded.covers_made += held.len() as u64;
            held.into_iter().zip(first..)
        };
        for (cover, id) in held {
            let _ = cover.send(Some(id));
        }
    }

    pub fn uncovered(&self) -> Vec<(TabId, u64)> {
        self.recorded.lock().uncovered.clone()
    }

    pub fn take_cover_asks(&self) -> Vec<(TabId, bool)> {
        std::mem::take(&mut self.recorded.lock().cover_asks)
    }

    pub fn before_covers_settle(&self, run: impl FnOnce() + Send + 'static) {
        self.recorded.lock().before_covers_settle = Some(Box::new(run));
    }

    pub fn set_page_editing_text(&self, tab: &TabId, editing: Option<bool>) {
        self.recorded
            .lock()
            .editing_pages
            .insert(tab.clone(), editing);
    }

    pub fn set_window_corner(&self, corner: Option<crate::host::WindowCorner>) {
        self.recorded.lock().window_corner = corner;
    }

    pub fn set_native_views(
        &self,
        tab: TabId,
        page: Option<NativeViewHandle>,
        devtools: Option<NativeViewHandle>,
    ) {
        let page = page.map_or(0, |view| view.as_ptr() as usize);
        let devtools = devtools.map_or(0, |view| view.as_ptr() as usize);
        self.recorded.lock().views.insert(tab, (page, devtools));
    }

    #[cfg(test)]
    pub(crate) fn set_retiring_page(&self, tab: TabId, view: NativeViewHandle, above: bool) {
        self.recorded
            .lock()
            .retiring_pages
            .insert(tab, (view.as_ptr() as usize, above));
    }

    pub fn set_resize_ack_latency(&self, tab: TabId, latency: Option<std::time::Duration>) {
        let mut recorded = self.recorded.lock();
        match latency {
            Some(latency) => recorded.resize_acks.insert(tab, latency),
            None => recorded.resize_acks.remove(&tab),
        };
    }

    pub fn set_devtools_layout(&self, tab: TabId, layout: Option<ardia_engine::DevToolsLayout>) {
        let mut recorded = self.recorded.lock();
        match layout {
            Some(layout) => recorded.devtools_layouts.insert(tab, layout),
            None => recorded.devtools_layouts.remove(&tab),
        };
    }

    pub fn set_page_frame(&self, tab: TabId, frame: Option<ardia_engine::PageFrame>) {
        let mut recorded = self.recorded.lock();
        match frame {
            Some(frame) => recorded.page_frames.insert(tab, frame),
            None => recorded.page_frames.remove(&tab),
        };
    }

    pub fn set_page_overlay(&self, tab: TabId, overlay: crate::window::page_overlays::PageOverlay) {
        self.recorded.lock().page_overlays.insert(tab, overlay);
        self.signal.emit(HostTopics::PAGE);
    }

    pub fn set_agent_holds(&self, tab: TabId, held: bool) {
        if held {
            self.recorded.lock().agent_tabs.insert(tab);
        } else {
            self.recorded.lock().agent_tabs.remove(&tab);
        }
        self.signal.emit(HostTopics::PAGE);
    }

    pub fn refuse_page_focus(&self, tab: TabId) {
        self.recorded.lock().page_focus_refused.insert(tab);
    }

    pub fn page_focus_asks(&self) -> Vec<TabId> {
        self.recorded.lock().page_focus_asks.clone()
    }

    pub fn commit_document(&self, window: WindowId, tab: TabId) {
        self.recorded.lock().pages_to_refocus.push((window, tab));
        self.signal.emit(HostTopics::PAGE);
    }

    pub fn open_window(&self, kind: WindowKind, url: Option<&str>) -> Option<WindowId> {
        self.store
            .dispatch(Action::OpenWindow {
                kind,
                profile: None,
                url: url.map(str::to_owned),
                frame: None,
            })
            .ok()
            .and_then(|outcome| outcome.window)
    }

    pub fn signal(&self) -> &HostSignal {
        &self.signal
    }

    pub fn zoom_by_user(&self, window: WindowId, tab: TabId) {
        self.recorded.lock().user_zooms.push((window, tab));
        self.signal.emit(HostTopics::PAGE);
    }

    pub fn set_cast_panel(&self, tab: TabId, panel: Option<CastPanel>) {
        {
            let mut recorded = self.recorded.lock();
            match panel {
                Some(panel) => recorded.casts.insert(tab, panel),
                None => recorded.casts.remove(&tab),
            };
        }
        self.signal.emit(HostTopics::CAST);
    }

    pub fn set_import_progress(&self, progress: Option<ImportProgress>) {
        self.recorded.lock().import = progress;
        self.signal.emit(HostTopics::IMPORT);
    }

    pub fn update_import(&self, change: impl FnOnce(&mut ImportProgress)) {
        let changed = {
            let mut recorded = self.recorded.lock();
            recorded.import.as_mut().map(change).is_some()
        };
        if changed {
            self.signal.emit(HostTopics::IMPORT);
        }
    }

    pub fn set_import_browsers(&self, browsers: Option<Vec<crate::host_data::ImportBrowser>>) {
        self.recorded.lock().browsers = browsers;
        self.signal.emit(HostTopics::IMPORT);
    }

    pub fn sync_actions(&self) -> Vec<crate::sync_api::SyncAction> {
        self.recorded.lock().sync_actions.clone()
    }

    pub fn queue_sync_answer(&self, answer: crate::sync_api::SyncAnswer) {
        self.recorded.lock().sync_answers.push_back(answer);
    }

    pub fn set_sync_status(&self, status: SyncStatus) {
        self.recorded.lock().sync = status;
        self.signal.emit(HostTopics::SYNC);
    }

    fn change_cast(
        &self,
        tab: &TabId,
        device: &str,
        change: impl FnOnce(&mut crate::host_data::CastDevice),
    ) {
        let changed = {
            let mut recorded = self.recorded.lock();
            recorded
                .casts
                .get_mut(tab)
                .and_then(|panel| panel.devices.iter_mut().find(|d| d.id == device))
                .map(change)
                .is_some()
        };
        if changed {
            self.signal.emit(HostTopics::CAST);
        }
    }

    pub fn set_downloads(&self, downloads: Option<crate::host::DownloadSettings>) {
        self.recorded.lock().downloads = downloads;
    }

    pub fn set_native_popovers(&self, on: bool) {
        *self.native_popovers.lock() = on;
    }

    pub fn popover_event(&self, event: crate::native_popover::PopoverEvent) {
        if let Some(events) = &self.recorded.lock().popover_events {
            let _ = events.unbounded_send(event);
        }
    }

    pub fn set_prompt_answer(&self, answer: Option<Option<String>>) {
        self.recorded.lock().prompt_answer = answer;
    }

    pub fn set_confirm_answer(&self, answer: bool) {
        self.recorded.lock().confirm_answer = answer;
    }

    pub fn set_pinned_backdrop(&self, image: Option<Arc<gpui::RenderImage>>) {
        self.recorded.lock().backdrop = image;
    }

    pub fn retire_backdrop(&self, image: Arc<gpui::RenderImage>) {
        self.recorded.lock().retired_backdrops.push(image);
    }

    pub fn retired_backdrops_left(&self) -> usize {
        self.recorded.lock().retired_backdrops.len()
    }

    pub fn set_report(&self, report: Option<crate::report::state::ReportView>) {
        self.recorded.lock().report = report.map(Arc::new);
    }

    pub fn pinned_backdrop_warms(&self) -> Vec<(crate::primitives::favicon::Favicon, bool)> {
        self.recorded.lock().backdrop_warms.clone()
    }

    pub fn pinned_backdrop_asks(
        &self,
    ) -> Vec<(
        crate::primitives::favicon::Favicon,
        crate::host::PinnedBackdrop,
    )> {
        self.recorded.lock().backdrop_asks.clone()
    }

    pub fn set_favicon_inker(&self, url: &str, inker: crate::primitives::favicon::FaviconInker) {
        self.recorded.lock().inkers.insert(url.to_owned(), inker);
    }

    pub fn set_favicon_image(&self, url: &str, image: Arc<gpui::RenderImage>) {
        self.recorded.lock().favicons.insert(url.to_owned(), image);
    }

    pub fn set_media_artwork(&self, url: &str, image: Arc<Image>) {
        self.recorded.lock().artworks.insert(url.to_owned(), image);
    }

    pub fn set_page_favicon(&self, page: &str, image: Arc<gpui::RenderImage>) {
        self.recorded
            .lock()
            .page_favicons
            .insert(page.to_owned(), image);
    }

    pub fn set_reader(&self, tab: TabId, reader: ReaderStatus) {
        self.recorded.lock().readers.insert(tab, reader);
    }

    pub fn set_installed_app(&self, tab: TabId, name: Option<String>) {
        let mut recorded = self.recorded.lock();
        match name {
            Some(name) => recorded.installed_apps.insert(tab, name),
            None => recorded.installed_apps.remove(&tab),
        };
    }

    fn record(&self, call: HostCall) {
        self.recorded.lock().calls.push(call);
    }

    fn act(&self, action: Action) {
        if let Action::Navigate { tab, input } = &action {
            let mut recorded = self.recorded.lock();
            let typed_home =
                |page: &str| ardia_state::new_tab_extensions::same_page_address(input, page);
            let typed = recorded
                .extension_new_tab_tabs
                .get(tab)
                .is_some_and(|page| typed_home(page))
                || recorded
                    .extension_new_tab_page
                    .as_deref()
                    .is_some_and(typed_home);
            if typed {
                recorded.extension_new_tab_tabs.remove(tab);
            }
        }
        if let Err(error) = self.store.dispatch(action) {
            log::debug!("mock host action failed: {error}");
        }
    }
}

impl MockUiHost {
    fn navigate(&self, window: WindowId, tab: TabId, input: String) {
        self.record(HostCall::Navigate {
            window,
            tab: tab.clone(),
            input: input.clone(),
        });
        self.act(Action::Navigate {
            tab: tab.clone(),
            input,
        });
        let pending = self.store.read(|state| {
            state
                .tab(tab.as_str())
                .and_then(|t| t.live.navigation.clone())
        });
        if let Some(url) = pending {
            self.act(Action::UpdatePage {
                tab,
                update: PageUpdate {
                    url: Some(url),
                    loading: Some(false),
                    progress: Some(1.0),
                    ..PageUpdate::default()
                },
            });
        }
    }

    fn zoom_step(&self, tab: TabId, direction: i32) {
        self.record(HostCall::ZoomStep {
            tab: tab.clone(),
            direction,
        });
        let (current, default) = self.store.read(|state| {
            (
                state.tab(tab.as_str()).map_or(1.0, |t| t.zoom),
                state.settings.page_zoom(),
            )
        });
        let zoom = if direction == 0 {
            default
        } else {
            zoom_after(current, direction)
        };
        self.act(Action::SetZoom { tab, zoom });
    }

    fn toggle_open_when_done(&self, download_id: String) {
        self.record(HostCall::OpenWhenDone(download_id.clone()));
        let mut recorded = self.recorded.lock();
        if let Some(at) = recorded
            .open_when_done
            .iter()
            .position(|id| *id == download_id)
        {
            recorded.open_when_done.remove(at);
        } else {
            recorded.open_when_done.push(download_id);
        }
    }
}

impl UiHost for MockUiHost {
    fn watch_sidebar_edge(
        &self,
        _window: &gpui::Window,
        window_id: WindowId,
        watch: Option<(
            crate::sidebar::edge_peek::SidebarEdgeWatch,
            crate::sidebar::edge_peek::SidebarEdgeSink,
        )>,
    ) {
        let mut recorded = self.recorded.lock();
        match watch {
            Some((_, sink)) => recorded.sidebar_edges.insert(window_id, sink),
            None => recorded.sidebar_edges.remove(&window_id),
        };
    }

    fn live_command(&self, command: ardia_state::live::LiveCommand) {
        self.record(HostCall::Live(command));
    }

    fn haptic_alignment(&self) {
        self.record(HostCall::HapticAlignment);
    }

    fn take_user_zooms(&self, window_id: &WindowId) -> Vec<TabId> {
        let mut recorded = self.recorded.lock();
        let (taken, kept) = std::mem::take(&mut recorded.user_zooms)
            .into_iter()
            .partition::<Vec<_>, _>(|(window, _)| window == window_id);
        recorded.user_zooms = kept;
        taken.into_iter().map(|(_, tab)| tab).collect()
    }

    fn report(&self) -> Option<Arc<crate::report::state::ReportView>> {
        self.recorded.lock().report.clone()
    }

    fn report_command(&self, command: crate::report::state::ReportCommand) {
        self.record(HostCall::Report(command));
    }

    fn updater(&self) -> Option<crate::host::UpdaterState> {
        self.recorded.lock().updater.clone()
    }

    fn ntp_extras(&self) -> ardia_state::ntp_extras::NtpExtras {
        self.staged().ntp_extras.unwrap_or_default()
    }

    fn navigation_steps(
        &self,
        tab_id: &TabId,
    ) -> Vec<crate::window::page_overlays::NavigationStep> {
        self.staged()
            .navigation
            .get(tab_id)
            .cloned()
            .unwrap_or_default()
    }

    fn program_control(&self) -> crate::window::page_overlays::ProgramControl {
        self.staged().program_control.unwrap_or_default()
    }

    fn program_control_note(&self) -> Option<String> {
        self.staged().program_control_note
    }

    fn official_install_progress(&self, name: String) -> Option<crate::host::OfficialInstallPhase> {
        let installing = self.staged().official_installing.contains(&name);
        installing.then_some(crate::host::OfficialInstallPhase::Installing)
    }

    fn stop_program_control(&self) {
        self.record(HostCall::StopProgramControl);
    }

    fn dismiss_control_pill(&self) {
        self.record(HostCall::DismissControlPill);
    }

    fn answer_handoff(&self, tab: TabId, id: String, done: bool) {
        self.record(HostCall::AnswerHandoff { tab, id, done });
    }

    fn take_over_handoff(&self, tab: TabId, id: String) {
        self.record(HostCall::TakeOverHandoff { tab, id });
    }

    fn agent_holds(&self, tab_id: &TabId) -> bool {
        self.recorded.lock().agent_tabs.contains(tab_id)
    }

    fn file_icon(&self, path: &str, _points: f32) -> Option<Arc<gpui::Image>> {
        self.staged().file_icons.get(path).cloned()
    }

    fn open_at_login(&self) -> Option<crate::host::LoginItemState> {
        self.staged().open_at_login
    }

    fn app_icons(&self) -> Vec<crate::host::AppIconChoice> {
        self.staged().app_icons
    }

    fn app_icon_note(&self) -> Option<&'static str> {
        self.staged().app_icon_note
    }

    fn calendar(&self) -> Option<Arc<crate::live::CalendarView>> {
        self.staged().calendar
    }

    fn frozen_picture(&self, _window_id: &WindowId) -> Option<Arc<gpui::Image>> {
        self.staged().frozen_picture
    }

    fn frozen_picture_for_tab(
        &self,
        _window_id: &WindowId,
        tab_id: &TabId,
    ) -> Option<Arc<gpui::Image>> {
        self.recorded
            .lock()
            .staged
            .frozen_tab_pictures
            .get(tab_id)
            .cloned()
    }

    fn tab_picture(&self, tab_id: &TabId) -> Option<Arc<gpui::RenderImage>> {
        let mut recorded = self.recorded.lock();
        recorded.wanted_pictures.push(tab_id.clone());
        recorded.tab_pictures.get(tab_id).cloned()
    }

    fn has_retired_tab_pictures(&self) -> bool {
        self.retire_closed_tab_pictures();
        !self.recorded.lock().retired_tab_pictures.is_empty()
    }

    fn take_retired_tab_pictures(&self) -> Vec<Arc<gpui::RenderImage>> {
        self.retire_closed_tab_pictures();
        std::mem::take(&mut self.recorded.lock().retired_tab_pictures)
    }

    fn remember_tab_picture(&self, tab_id: &TabId) {
        self.recorded
            .lock()
            .remembered_pictures
            .push(tab_id.clone());
    }

    fn finish_tab_switch(&self, window_id: &WindowId, tab_id: &TabId, _ticket: u64) {
        self.recorded
            .lock()
            .finished_tab_switches
            .push((window_id.clone(), tab_id.clone()));
    }

    fn capture_shown(&self, _window_id: &WindowId) -> Option<crate::window::capture::CaptureShown> {
        self.recorded.lock().capture_shown.clone()
    }

    fn start_capture(&self, window_id: &WindowId, tab_id: &TabId) -> bool {
        self.record(HostCall::StartCapture {
            window: window_id.clone(),
            tab: tab_id.clone(),
        });
        true
    }

    fn capture_command(&self, command: crate::host::CaptureCommand) {
        use crate::host::CaptureCommand;
        match command {
            CaptureCommand::End(window) => {
                self.close_capture(HostCall::EndCapture(window));
            }
            CaptureCommand::Scrolled(window) => {
                if let Some(shown) = self.recorded.lock().capture_shown.as_mut() {
                    shown.current = false;
                }
                self.record(HostCall::CaptureScrolled(window));
            }
            CaptureCommand::Refresh(window) => {
                self.record(HostCall::RefreshCapture(window));
            }
            CaptureCommand::Lookup { window, ask, point } => {
                self.record(HostCall::CaptureLookup { window, ask, point });
            }
        }
    }

    fn capture_area(
        &self,
        window_id: &WindowId,
        frame: u64,
        area: crate::window::capture::CaptureRect,
    ) -> bool {
        self.close_capture(HostCall::CaptureArea {
            window: window_id.clone(),
            frame,
            area,
        });
        true
    }

    fn capture_block(
        &self,
        window_id: &WindowId,
        frame: u64,
        block: crate::window::capture::CaptureRect,
    ) -> bool {
        let accepted = {
            let mut recorded = self.recorded.lock();
            let accepted = recorded
                .capture_shown
                .as_ref()
                .is_some_and(|shown| shown.frame == frame);
            recorded.calls.push(HostCall::CaptureBlock {
                window: window_id.clone(),
                frame,
                block,
            });
            if accepted {
                recorded.capture_shown = None;
            }
            accepted
        };
        if accepted {
            self.signal.emit(HostTopics::PAGE | HostTopics::PICTURES);
        }
        accepted
    }

    fn switcher_keys_held(&self, _binding: ardia_state::shortcuts::Modifiers) -> bool {
        !self.recorded.lock().switcher_keys_up
    }

    fn video_tour(&self) -> bool {
        self.staged().video_tour
    }

    fn live(&self) -> Option<Arc<ardia_state::live::LiveState>> {
        self.staged().live
    }

    #[cfg(test)]
    fn staged_live_feed(&self) -> Option<Arc<crate::sidebar::live_folders::LiveFeed>> {
        self.recorded.lock().staged.live_feed.clone()
    }

    fn update_command(&self, command: UpdateCommand) {
        self.recorded.lock().calls.push(HostCall::Update(command));
    }

    fn pending_update(&self) -> Option<crate::host::PendingUpdate> {
        self.recorded.lock().pending_update.clone()
    }

    fn plugin_rows(&self) -> Vec<crate::host::PluginRow> {
        self.recorded
            .lock()
            .plugin_details
            .iter()
            .map(|detail| crate::host::PluginRow {
                name: detail.name.clone(),
                active: detail.active,
                problems: detail.problems.clone(),
            })
            .collect()
    }

    fn plugin_detail(&self, name: &str) -> Option<crate::host::PluginDetail> {
        self.recorded
            .lock()
            .plugin_details
            .iter()
            .find(|detail| detail.name == name)
            .cloned()
    }

    fn plugin_command(&self, name: &str, command: crate::host::PluginCommand) {
        self.recorded
            .lock()
            .calls
            .push(HostCall::PluginCommand(name.to_owned(), command));
    }

    fn turn_plugin_off(&self, name: String) {
        self.recorded
            .lock()
            .calls
            .push(HostCall::TurnPluginOff(name));
    }

    fn turn_plugin_on(&self, name: String, reviewed: String) {
        let _ = reviewed;
        self.recorded
            .lock()
            .calls
            .push(HostCall::TurnPluginOn(name));
    }

    fn plugin_programs(&self) -> Vec<crate::plugins::model::PluginPrograms> {
        self.recorded.lock().plugin_programs.clone()
    }

    fn access_disclosures(&self) -> Vec<crate::plugins::disclosure::AccessDisclosure> {
        self.recorded.lock().access_disclosures.clone()
    }

    fn official_plugins(&self) -> Option<Vec<crate::host::OfficialPlugin>> {
        let mut recorded = self.recorded.lock();
        recorded.official_plugins_calls += 1;
        recorded.official_plugins.clone()
    }

    fn install_official_plugin(
        &self,
        name: String,
    ) -> Option<futures::channel::oneshot::Receiver<Result<(), String>>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let result = {
            let mut recorded = self.recorded.lock();
            let result = recorded.official_failure.clone().map_or(Ok(()), Err);
            let plugins = recorded.official_plugins.iter_mut().flatten();
            for plugin in plugins.filter(|p| result.is_ok() && p.name == name) {
                plugin.state = crate::host::OfficialPluginState::Installed;
            }
            result
        };
        if result.is_ok() {
            self.signal.emit(crate::host_data::HostTopics::PLUGINS);
        }
        let _ = answer.send(result);
        Some(reply)
    }

    fn store(&self) -> &Arc<BrowserStore> {
        &self.store
    }

    fn media_pip_tabs(&self) -> crate::host::PipTabs {
        self.recorded.lock().media_pips.iter().cloned().collect()
    }

    fn media_pip_open(&self, tab_id: &TabId) -> bool {
        self.recorded.lock().media_pips.contains(tab_id)
    }

    fn media_access(&self, tab_id: &TabId) -> crate::host_data::MediaCapture {
        self.recorded
            .lock()
            .media_access
            .get(tab_id)
            .copied()
            .unwrap_or_default()
    }

    fn media_session(&self, tab_id: &TabId) -> Option<crate::media::session::Session> {
        self.media.lock().session(tab_id).cloned()
    }

    fn display_request(&self, tab_id: &TabId) -> Option<crate::media::share::DisplayRequest> {
        self.display.lock().get(tab_id).cloned()
    }

    fn native_display_picker(&self, _tab_id: &TabId) -> bool {
        self.recorded.lock().native_display_picker
    }

    fn display_sources(&self) -> Vec<crate::media::share::DisplaySource> {
        self.recorded.lock().display_sources_calls += 1;
        Vec::new()
    }

    fn display_thumbnails(
        &self,
        _ids: &[String],
        _width: f64,
        _picker: &str,
    ) -> HashMap<String, Arc<gpui::Image>> {
        self.recorded.lock().display_thumbnails_calls += 1;
        HashMap::new()
    }

    fn screen_share_command(&self, command: crate::host::ScreenShareCommand) {
        use crate::host::ScreenShareCommand;
        match command {
            ScreenShareCommand::AnswerRequest {
                tab, source, audio, ..
            } => {
                self.display.lock().remove(&tab);
                self.record(HostCall::AnswerDisplay { tab, source, audio });
            }
            ScreenShareCommand::ShareTabWith {
                tab, shared, audio, ..
            } => {
                self.display.lock().remove(&tab);
                self.record(HostCall::ShareTabWith { tab, shared, audio });
            }
            ScreenShareCommand::RequestRecording
            | ScreenShareCommand::StopSharing { .. }
            | ScreenShareCommand::ShareInstead { .. } => {}
            ScreenShareCommand::DismissBar { tab, .. } => {
                if let Some((_, share)) = self.shares.lock().get_mut(&tab) {
                    share.dismissed.insert(tab);
                }
            }
        }
    }

    fn share_bar(&self, tab_id: &TabId) -> Option<(TabId, crate::media::share::TabShare)> {
        self.shares
            .lock()
            .get(tab_id)
            .filter(|(_, share)| !share.dismissed.contains(tab_id))
            .cloned()
    }

    fn tab_capture(&self, tab_id: &TabId) -> Option<crate::host_data::CaptureBadge> {
        self.shares
            .lock()
            .iter()
            .any(|(shared, (capturer, _))| shared == tab_id || capturer == tab_id)
            .then_some(crate::host_data::CaptureBadge::Screen)
    }

    fn unlock_import(
        &self,
        _browser_id: String,
        browser_name: String,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let outcome = if *self.unlock_refused.lock() {
            Err(format!(
                "macOS didn't allow access to {browser_name}'s keychain item. Try again, or skip the encrypted data."
            ))
        } else {
            Ok(())
        };
        let _ = answer.send(outcome);
        reply
    }

    fn shows_mini_player(&self, tab_id: &TabId) -> bool {
        let state = self.store.snapshot();
        self.media.lock().shows_mini_player(&state, tab_id)
    }

    fn window_corner(&self, _window: &gpui::Window) -> Option<crate::host::WindowCorner> {
        self.recorded.lock().window_corner
    }

    fn page_editing_text(&self, tab_id: &TabId) -> Option<bool> {
        self.recorded
            .lock()
            .editing_pages
            .get(tab_id)
            .copied()
            .unwrap_or(Some(false))
    }

    fn hover_player_waits_for_playback(&self, tab_id: &TabId) -> bool {
        let state = self.store.snapshot();
        self.media
            .lock()
            .hover_player_waits_for_playback(&state, tab_id)
    }

    fn sidebar_player_tab(&self, window_id: &WindowId, profile_id: &ProfileId) -> Option<TabId> {
        let state = self.store.snapshot();
        self.media
            .lock()
            .sidebar_player_tab(&state, window_id, profile_id)
    }

    fn sidebar_player_tabs(&self, window_id: &WindowId, profile_id: &ProfileId) -> Vec<TabId> {
        let state = self.store.snapshot();
        self.media
            .lock()
            .sidebar_player_tabs(&state, window_id, profile_id)
    }

    fn choose_sidebar_player(&self, window_id: &WindowId, profile_id: &ProfileId, tab: TabId) {
        let state = self.store.snapshot();
        self.media
            .lock()
            .choose_sidebar_player(&state, window_id, profile_id, &tab);
        self.record(HostCall::ChooseSidebarPlayer(tab));
    }

    fn dispatch(&self, action: Action) {
        self.dispatch_impl(action);
    }

    fn dispatch_new_tab(
        &self,
        window: WindowId,
        tab: ardia_state::NewTab,
    ) -> Option<crate::host::DispatchedNewTab> {
        self.dispatch_new_tab_impl(window, tab)
    }

    fn pop_out_top_app(&self, source: Arc<ardia_state::tabs::Tab>) {
        self.act(Action::PopOutTopApp {
            tab: source.id.clone(),
        });
    }

    fn send(&self, cmd: HostCommand) {
        match cmd {
            HostCommand::SleepTabsFromMenu(tabs) => self.dispatch(Action::SleepTabs { tabs }),
            HostCommand::Navigate(window, tab, input) => self.navigate(window, tab, input),
            HostCommand::GoBack(tab) => self.record(HostCall::Back(tab)),
            HostCommand::GoForward(tab) => self.record(HostCall::Forward(tab)),
            HostCommand::Reload(tab, ignore_cache) => self.record(HostCall::Reload {
                tab,
                hard: ignore_cache,
            }),
            HostCommand::StopLoading(tab) => self.record(HostCall::Stop(tab)),
            HostCommand::RecoverCrashedPage(tab) => {
                self.record(HostCall::Reload { tab, hard: false })
            }
            HostCommand::SetMuted(tab, muted) => {
                self.record(HostCall::Mute {
                    tab: tab.clone(),
                    muted,
                });
                self.act(Action::SetMuted { tab, muted });
            }
            HostCommand::SetZoom(tab, factor) => {
                self.record(HostCall::Zoom {
                    tab: tab.clone(),
                    factor,
                });
                self.act(Action::SetZoom { tab, zoom: factor });
            }
            HostCommand::ZoomStep(tab, direction) => self.zoom_step(tab, direction),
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
            } => self.record(HostCall::Replace {
                tab,
                query,
                replacement,
                all,
            }),
            HostCommand::StopFinding(tab) => self.record(HostCall::StopFinding(tab)),
            HostCommand::DevToolsTool(tab, tool) => self.record(HostCall::DevToolsTool(tab, tool)),
            HostCommand::ToggleDevTools(tab) => self.record(HostCall::DevTools(tab)),
            HostCommand::ShowDevToolsPanel(tab, panel) => {
                self.record(HostCall::DevToolsPanel(tab, panel))
            }
            HostCommand::EnterPip(tab) => self.record(HostCall::EnterPip(tab)),
            HostCommand::ToggleMediaPip(tab) => self.record(HostCall::Pip(tab)),
            HostCommand::Media(tab, action) => {
                self.media
                    .lock()
                    .action(&tab, action, crate::media::mini_player::now_ms());
                self.record(HostCall::MediaAction { tab, action });
            }
            HostCommand::DismissPlayer(tab) => {
                self.media.lock().dismiss(&tab);
                self.record(HostCall::DismissPlayer(tab));
            }
            HostCommand::ShareTab(tab) => self.record(HostCall::Share(tab)),
            HostCommand::CopyScreenshot(tab) => self.record(HostCall::CopyScreenshot(tab)),
            HostCommand::Download(id, command) => self.record(HostCall::Download { id, command }),
            HostCommand::OpenDownload(path) => self.record(HostCall::OpenDownload(path)),
            HostCommand::ToggleOpenWhenDone(id) => self.toggle_open_when_done(id),
            HostCommand::RevealPath(path) => self.record(HostCall::Reveal(path)),
            HostCommand::OpenPath(path) => self.record(HostCall::OpenPath(path)),
            HostCommand::OpenFile(window) => self.record(HostCall::OpenFile(window)),
            HostCommand::ResolvePermission {
                request,
                result,
                remember,
            } => self.record(HostCall::Permission {
                request,
                result,
                remember,
            }),
            HostCommand::ResolvePasswordPrompt {
                tab,
                action,
                username,
                ..
            } => self.record(HostCall::Password {
                tab,
                action,
                username,
            }),
            HostCommand::ResolveAutofillPrompt {
                tab,
                prompt,
                action,
            } => self.record(HostCall::Autofill {
                tab,
                prompt,
                action,
            }),
            HostCommand::Page(tab, command) => self.record(HostCall::PageCommand { tab, command }),
            HostCommand::JumpToSelection(tab) => self.record(HostCall::JumpToSelection(tab)),
            HostCommand::RefreshSitePanel(tab) => self.record(HostCall::RefreshSitePanel(tab)),
            HostCommand::SiteAnswer(tab, answer) => self.record(HostCall::SiteAnswer(tab, answer)),
            HostCommand::ToggleReader(tab) => self.record(HostCall::ToggleReader(tab)),
            HostCommand::ClearSiteData(_)
            | HostCommand::ExitPageFullScreen(_)
            | HostCommand::RunBookmarklet(..)
            | HostCommand::GoToOffset(..) => {}
            HostCommand::ResolveUnresponsive(tab, exit) => {
                self.record(HostCall::ResolveUnresponsive(tab, exit))
            }
        }
    }

    fn note_typed_navigation(&self, tab: &TabId, url: &str) {
        self.record(HostCall::TypedNavigation {
            tab: tab.clone(),
            url: url.to_owned(),
        });
    }

    fn note_bar_load(&self, tab: &TabId) {
        self.record(HostCall::BarLoad(tab.clone()));
    }

    fn is_launch_card(&self, tab: &TabId) -> bool {
        self.recorded.lock().launch_cards.contains(tab)
    }

    fn replace_note(&self, tab: &TabId) -> Option<crate::host::ReplaceNote> {
        self.recorded.lock().replace_notes.get(tab).cloned()
    }

    #[cfg(test)]
    fn scrolled_down(&self, tab_id: &TabId) -> bool {
        self.recorded.lock().scrolled_down.contains(tab_id)
    }

    #[cfg(test)]
    fn reveal_toolbar(&self, tab_id: &TabId) {
        if self.recorded.lock().scrolled_down.remove(tab_id) {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    fn retiring_page(&self, tab_id: TabId) -> Option<crate::host::RetiringPage> {
        let (view, above) = *self.recorded.lock().retiring_pages.get(&tab_id)?;
        Some(crate::host::RetiringPage {
            view: NativeViewHandle(view as *mut c_void),
            above,
        })
    }

    fn resize_ack_latency(&self, tab_id: &TabId) -> Option<std::time::Duration> {
        self.recorded.lock().resize_acks.get(tab_id).copied()
    }

    fn tab_native_views(&self, tab_id: TabId) -> Option<HostTabView> {
        let (page, devtools) = *self.recorded.lock().views.get(&tab_id)?;
        let handle = |raw: usize| (raw != 0).then_some(NativeViewHandle(raw as *mut c_void));
        Some(HostTabView {
            tab_id,
            page_view: handle(page),
            devtools_view: handle(devtools),
        })
    }

    fn tracks_page_slots(&self) -> bool {
        self.recorded.lock().tracks_page_slots
    }

    fn page_views_never_attach(&self) -> bool {
        self.recorded.lock().page_views_never_attach
    }

    fn set_mounted_viewports(&self, window: WindowId, tabs: Vec<TabId>) {
        let mut recorded = self.recorded.lock();
        if tabs.is_empty() {
            recorded.mounted_viewports.remove(&window);
        } else {
            recorded.mounted_viewports.insert(window, tabs);
        }
    }

    fn take_page_press(&self, window: &WindowId) -> bool {
        self.recorded.lock().page_presses.remove(window)
    }

    fn note_swipe_list(&self, window: &WindowId, list: crate::window::swipe_overlay::SwipeList) {
        self.recorded
            .lock()
            .swipe_lists
            .push((window.clone(), list));
    }

    fn take_pages_to_refocus(&self, window_id: &WindowId) -> Vec<TabId> {
        let mut recorded = self.recorded.lock();
        let (taken, kept) = std::mem::take(&mut recorded.pages_to_refocus)
            .into_iter()
            .partition::<Vec<_>, _>(|(window, _)| window == window_id);
        recorded.pages_to_refocus = kept;
        taken.into_iter().map(|(_, tab)| tab).collect()
    }

    fn set_page_inert(&self, window: WindowId, inert: bool) {
        let mut recorded = self.recorded.lock();
        if inert {
            recorded.inert_pages.insert(window);
        } else {
            recorded.inert_pages.remove(&window);
        }
    }

    fn page_slots(
        &self,
        _: WindowId,
        frames: Vec<(TabId, ardia_engine::Rect)>,
        holes: Vec<(TabId, ardia_engine::PageHole)>,
    ) {
        let mut recorded = self.recorded.lock();
        recorded.page_slots = frames;
        recorded.page_holes = holes;
        recorded.page_radius = 0.0;
        recorded.page_top_radius = 0.0;
    }

    fn page_slots_with_radius(
        &self,
        _: WindowId,
        frames: Vec<(TabId, ardia_engine::Rect)>,
        holes: Vec<(TabId, ardia_engine::PageHole)>,
        radius: f64,
        top_radius: f64,
    ) {
        let mut recorded = self.recorded.lock();
        recorded.page_slots = frames;
        recorded.page_holes = holes;
        recorded.page_radius = radius;
        recorded.page_top_radius = top_radius;
    }

    fn devtools_layout(
        &self,
        tab_id: TabId,
        _size: [f32; 2],
    ) -> Option<ardia_engine::DevToolsLayout> {
        #[cfg(test)]
        self.recorded.lock().devtools_sizes.push(_size);
        self.recorded.lock().devtools_layouts.get(&tab_id).copied()
    }

    fn take_keyboard_from_page(&self, window: AnyWindowHandle) {
        self.recorded.lock().keyboard = keyboard::KeyboardHolder::Ardia;
        self.record(HostCall::TakeKeyboardFromPage(window.window_id()));
    }

    fn focus_page(&self, tab_id: TabId) -> Option<bool> {
        let (page, refused) = {
            let mut recorded = self.recorded.lock();
            recorded.page_focus_asks.push(tab_id.clone());
            recorded.keyboard = keyboard::KeyboardHolder::Page;
            let (page, _) = *recorded.views.get(&tab_id)?;
            (page, recorded.page_focus_refused.contains(&tab_id))
        };
        self.record(HostCall::FocusPage { tab: tab_id });
        (page != 0).then_some(!refused)
    }

    fn icon_theme_for(&self, tab_id: TabId) -> Option<IconTheme> {
        let recorded = self.recorded.lock().icon_themes.get(&tab_id).copied();
        recorded.or_else(|| {
            self.store
                .read(|state| state.tab(tab_id.as_str()).and_then(|t| t.live.icon_theme))
        })
    }

    fn extension_install(&self, window_id: &WindowId) -> Option<ExtensionInstallView> {
        self.recorded.lock().installs.get(window_id).cloned()
    }

    fn pin_dialog_open(&self, window_id: &WindowId) -> bool {
        self.recorded.lock().pin_dialog.as_ref() == Some(window_id)
    }

    fn extension_command(&self, command: crate::host::ExtensionCommand) {
        use crate::host::ExtensionCommand;
        match command {
            ExtensionCommand::ExecuteAction {
                tab,
                extension_id,
                anchor,
            } => {
                self.recorded.lock().last_extension_anchor = anchor;
                self.record(HostCall::Extension {
                    tab,
                    extension: extension_id,
                });
            }
            ExtensionCommand::SetPinned {
                window,
                extension_id,
                pinned,
            } => {
                self.record(HostCall::PinExtension {
                    window,
                    extension: extension_id.clone(),
                    pinned,
                });
                let changed = {
                    let mut recorded = self.recorded.lock();
                    let next = recorded
                        .extensions
                        .iter()
                        .filter_map(|item| item.pinned_index)
                        .max()
                        .map_or(0, |last| last + 1);
                    recorded
                        .extensions
                        .iter_mut()
                        .find(|item| item.id == extension_id)
                        .map(|item| {
                            item.pinned = pinned;
                            item.pinned_index = pinned.then_some(next);
                        })
                        .is_some()
                };
                if changed {
                    self.signal.emit(HostTopics::EXTENSIONS);
                }
            }
            ExtensionCommand::ClosePopup(window) => {
                self.record(HostCall::CloseExtensionPopup(window.clone()));
                if self.recorded.lock().popups.remove(&window).is_some() {
                    self.signal.emit(HostTopics::EXTENSIONS);
                }
            }
            ExtensionCommand::FocusExtensionView(on, view) => {
                self.record(HostCall::FocusExtensionView(on, view))
            }
            ExtensionCommand::Remove {
                window,
                extension_id,
            } => {
                self.record(HostCall::RemoveExtension {
                    window,
                    extension: extension_id.clone(),
                });
                self.recorded
                    .lock()
                    .extensions
                    .retain(|item| item.id != extension_id);
                self.signal.emit(HostTopics::EXTENSIONS);
            }
            ExtensionCommand::InstallCrx { window, path } => {
                self.record(HostCall::InstallCrx { window, path });
            }
            ExtensionCommand::Move { .. }
            | ExtensionCommand::ToggleSidePanel { .. }
            | ExtensionCommand::CloseSidePanel(_) => {}
            ExtensionCommand::ResolveInstall {
                request_id,
                accepted,
            } => {
                self.recorded
                    .lock()
                    .installs
                    .retain(|_, install| install.request_id != request_id);
                self.record(HostCall::ResolveInstall(request_id, accepted));
                self.signal.emit(HostTopics::EXTENSIONS);
            }
            ExtensionCommand::SetPinDialog { window, open } => {
                self.recorded.lock().pin_dialog = open.then_some(window);
                self.signal.emit(HostTopics::EXTENSIONS);
            }
        }
    }

    fn open_little_ardia_in_main(&self, window_id: WindowId) {
        self.record(HostCall::LittleToMain(window_id.clone()));
        self.act(Action::PromoteLittleArdia { window: window_id });
    }

    fn open_utility_window(&self, kind: UtilityWindowKind) {
        self.record(HostCall::Utility(kind));
    }

    fn open_onboarding_picker(&self) {
        self.open_utility_window(UtilityWindowKind::Onboarding);
    }

    fn intro_closed(&self, was_active: bool) {
        self.record(HostCall::IntroClosed { was_active });
    }

    fn automation_approved(&self, _key: &str) -> bool {
        self.recorded.lock().approves_automation
    }

    fn search_suggestions(
        &self,
        _profile_id: ardia_state::ProfileId,
        request: ardia_state::omnibox::SuggestRequest,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        self.recorded.lock().suggestion_asks.push(SuggestionAsk {
            url: request.into_url(),
            answer,
        });
        reply
    }

    fn page_overlay(&self, tab_id: &TabId) -> crate::window::page_overlays::PageOverlay {
        self.recorded
            .lock()
            .page_overlays
            .get(tab_id)
            .cloned()
            .unwrap_or_default()
    }

    fn page_frame(&self, tab_id: &TabId) -> Option<ardia_engine::PageFrame> {
        self.recorded.lock().page_frames.get(tab_id).copied()
    }

    fn page_draw_state(
        &self,
        _tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<crate::host::PageDrawState>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        match self.recorded.lock().unanswered_draw_probes.as_mut() {
            Some(held) => held.push(tx),
            None => drop(tx.send(None)),
        }
        rx
    }

    fn cover_page(
        &self,
        tab_id: TabId,
        keep_shape: bool,
    ) -> futures::channel::oneshot::Receiver<Option<u64>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let mut recorded = self.recorded.lock();
        recorded.cover_asks.push((tab_id, keep_shape));
        match recorded.held_covers.as_mut() {
            Some(held) => held.push(tx),
            None => drop(tx.send(None)),
        }
        rx
    }

    fn uncover_page(&self, tab_id: TabId, cover: u64, _fade: bool) {
        self.recorded.lock().uncovered.push((tab_id, cover));
    }

    fn window_transitions(&self, _window_id: &WindowId) -> u64 {
        let run = self.recorded.lock().before_covers_settle.take();
        if let Some(run) = run {
            run();
        }
        0
    }

    fn raise_window(&self, window_id: WindowId) {
        self.record(HostCall::RaiseWindow(window_id));
    }

    fn request_window_close(&self, window_id: WindowId) {
        self.record(HostCall::CloseWindow(window_id.clone()));
        self.act(Action::CloseWindow { window: window_id });
    }

    fn register_gpui_window(&self, window_id: WindowId, _handle: AnyWindowHandle) {
        self.record(HostCall::Register(window_id));
    }

    fn unregister_gpui_window(&self, window_id: WindowId) {
        self.record(HostCall::Unregister(window_id));
    }

    fn host_signal(&self) -> Option<&HostSignal> {
        Some(&self.signal)
    }

    fn extensions(&self, window_id: &WindowId) -> ExtensionList {
        let profile = self.store.read(|state| {
            state
                .window(window_id.as_str())
                .map(|w| w.profile_id.clone())
        });
        ExtensionList {
            profile,
            loaded: true,
            items: Arc::new(self.recorded.lock().extensions.clone()),
        }
    }

    fn extension_new_tab_page(&self, _window_id: &WindowId, tab_id: &TabId) -> Option<String> {
        let recorded = self.recorded.lock();
        recorded
            .extension_new_tab_page
            .as_ref()
            .and_then(|_| recorded.extension_new_tab_tabs.get(tab_id).cloned())
    }

    fn opened_new_tab_home(
        &self,
        tab_id: &TabId,
        home: &ardia_state::new_tab_extensions::NewTabChoice,
    ) {
        let Some(url) = &home.url else { return };
        self.act(NewTabHome::opening(tab_id.clone()));
        if home.via == Some(ardia_state::new_tab_extensions::NewTabVia::Override) {
            self.recorded
                .lock()
                .extension_new_tab_tabs
                .insert(tab_id.clone(), url.clone());
        }
    }

    fn extension_popup(&self, window_id: &WindowId) -> Option<ExtensionPopupView> {
        self.extension_popup_view(window_id)
    }

    fn side_panel(&self, window_id: &WindowId) -> Option<crate::host_data::SidePanelView> {
        let (extension_id, title, icon, view, opened) =
            self.recorded.lock().side_panels.get(window_id).cloned()?;
        Some(crate::host_data::SidePanelView {
            extension_id,
            title,
            icon,
            view: (view != 0).then_some(NativeViewHandle(view as *mut c_void)),
            opened,
        })
    }

    fn casting(&self, _window_id: &WindowId) -> bool {
        self.recorded
            .lock()
            .casts
            .values()
            .any(|panel| panel.devices.iter().any(|device| device.casting()))
    }

    fn cast_panel(&self, tab_id: &TabId) -> Option<CastPanel> {
        self.recorded.lock().casts.get(tab_id).cloned()
    }

    fn cast_command(&self, command: CastCommand) {
        match command {
            CastCommand::Show(tab) => self.record(HostCall::Cast(tab)),
            CastCommand::Start {
                tab: tab_id,
                device: device_id,
            } => {
                let choice = {
                    let recorded = self.recorded.lock();
                    recorded.casts.get(&tab_id).and_then(|panel| {
                        panel
                            .devices
                            .iter()
                            .find(|device| device.id == device_id)
                            .map(|device| {
                                crate::host_data::cast_mode::click(device.modes, panel.screen)
                            })
                    })
                };
                match choice {
                    Some(crate::host_data::cast_mode::CastClick::Start(mode)) => {
                        self.record(HostCall::StartCasting {
                            tab: tab_id.clone(),
                            device: device_id.clone(),
                            mode,
                        });
                        self.change_cast(&tab_id, &device_id, |device| {
                            device.state = CastDeviceState::Connected;
                            device.route_id = format!("route-{}", device.id);
                        });
                    }
                    Some(crate::host_data::cast_mode::CastClick::ShowScreenSource) => {
                        self.cast_command(CastCommand::Source {
                            tab: tab_id,
                            screen: true,
                        });
                    }
                    _ => {}
                }
            }
            CastCommand::Source {
                tab: tab_id,
                screen,
            } => {
                self.record(HostCall::CastSource {
                    tab: tab_id.clone(),
                    screen,
                });
                let changed = self
                    .recorded
                    .lock()
                    .casts
                    .get_mut(&tab_id)
                    .map(|panel| panel.screen = screen)
                    .is_some();
                if changed {
                    self.signal.emit(HostTopics::CAST);
                }
            }
            CastCommand::Stop {
                tab: tab_id,
                device: device_id,
            } => {
                self.record(HostCall::StopCasting {
                    tab: tab_id.clone(),
                    device: device_id.clone(),
                });
                self.change_cast(&tab_id, &device_id, |device| {
                    device.state = CastDeviceState::Available;
                    device.route_id.clear();
                });
            }
            CastCommand::StopRoute(_) => {}
        }
    }

    fn import_progress(&self) -> Option<ImportProgress> {
        self.recorded.lock().import.clone()
    }

    fn import_browsers(&self) -> Option<Vec<crate::host_data::ImportBrowser>> {
        self.recorded.lock().browsers.clone()
    }

    fn import_command(&self, command: ImportCommand) {
        match command {
            ImportCommand::Start { source, profile } => {
                self.record(HostCall::Import {
                    source: source.clone(),
                    profile,
                });
                let (browser, data) = source.split_once(':').unwrap_or((source.as_str(), ""));
                let stages = data
                    .split(',')
                    .filter(|key| !key.is_empty())
                    .map(|key| ImportStage::new(key, key))
                    .collect();
                let run = {
                    let mut recorded = self.recorded.lock();
                    recorded.imports += 1;
                    recorded.imports
                };
                let mut progress = ImportProgress::new(run, browser, stages);
                if let Some(first) = progress.stages.first_mut() {
                    first.state = StageState::Running;
                }
                self.set_import_progress(Some(progress));
            }
            ImportCommand::RefreshBrowsers => self.record(HostCall::RefreshImportBrowsers),
            ImportCommand::Run(plan) => {
                self.record(HostCall::RunImport((*plan).clone()));
                let stages = plan
                    .kinds
                    .iter()
                    .map(|key| ImportStage::new(key, key))
                    .collect();
                let run = {
                    let mut recorded = self.recorded.lock();
                    recorded.imports += 1;
                    recorded.imports
                };
                let mut progress = ImportProgress::new(run, &plan.source_name, stages);
                progress.preparing = plan.profiles.len().max(1);
                if let Some(first) = progress.stages.first_mut() {
                    first.state = StageState::Running;
                }
                self.set_import_progress(Some(progress));
            }
            ImportCommand::Cancel => self.record(HostCall::CancelImport),
            ImportCommand::ForgetKeys => self.record(HostCall::ForgetImportKeys),
            ImportCommand::OpenFullDiskAccess
            | ImportCommand::OpenExtensionStorePages { .. }
            | ImportCommand::NoteStorePagesOpened => {}
        }
    }

    fn sync_status(&self) -> SyncStatus {
        self.recorded.lock().sync.clone()
    }

    fn sync_command(&self, command: crate::host::SyncCommand) {
        use crate::host::SyncCommand;
        match command {
            SyncCommand::Refresh => self.record(HostCall::RefreshSync),
            SyncCommand::SetType { data_type, on } => {
                self.record(HostCall::SyncType {
                    data_type: data_type.clone(),
                    on,
                });
                let mut status = self.recorded.lock().sync.clone();
                status.data_types.insert(data_type, on);
                self.set_sync_status(status);
            }
            SyncCommand::SetOpenTabs(_) => {}
            SyncCommand::SetProfile { profile, on } => {
                self.record(HostCall::ProfileSynced(profile, on));
            }
            SyncCommand::SetProfileTabs { profile, on } => {
                self.record(HostCall::ProfileTabsSynced(profile, on));
            }
        }
    }

    fn sync_action(&self, action: crate::sync_api::SyncAction) -> crate::sync_api::SyncReply {
        let mut recorded = self.recorded.lock();
        let answer = match &action {
            crate::sync_api::SyncAction::FolderInfo(_)
                if !matches!(
                    recorded.sync_answers.front(),
                    Some(crate::sync_api::SyncAnswer::Folder(_))
                ) =>
            {
                crate::sync_api::SyncAnswer::Folder(None)
            }
            _ => recorded
                .sync_answers
                .pop_front()
                .unwrap_or(crate::sync_api::SyncAnswer::Done),
        };
        recorded.sync_actions.push(action);
        crate::sync_api::answered(answer)
    }

    fn favicon_image(&self, _profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        self.recorded.lock().favicons.get(url).cloned()
    }

    fn media_artwork(&self, _profile: &ProfileId, url: &str) -> Option<Arc<Image>> {
        self.recorded.lock().artworks.get(url).cloned()
    }

    fn pinned_backdrop(
        &self,
        icon: &crate::primitives::favicon::Favicon,
        look: crate::host::PinnedBackdrop,
    ) -> Option<Arc<gpui::RenderImage>> {
        let mut recorded = self.recorded.lock();
        recorded.backdrop_asks.push((icon.clone(), look));
        recorded.backdrop.clone()
    }

    fn warm_pinned_backdrop(&self, icon: &crate::primitives::favicon::Favicon, dark: bool) {
        self.recorded
            .lock()
            .backdrop_warms
            .push((icon.clone(), dark));
    }

    fn has_retired_backdrops(&self) -> bool {
        !self.recorded.lock().retired_backdrops.is_empty()
    }

    fn take_retired_backdrops(&self) -> Vec<Arc<gpui::RenderImage>> {
        std::mem::take(&mut self.recorded.lock().retired_backdrops)
    }

    fn favicon_inker(&self, url: &str) -> Option<crate::primitives::favicon::FaviconInker> {
        self.recorded.lock().inkers.get(url).cloned()
    }

    fn page_favicon(&self, _profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        self.recorded.lock().page_favicons.get(url).cloned()
    }

    fn start_dictation(&self) {
        self.record(HostCall::Dictate);
    }

    fn settings_value(
        &self,
        query: &crate::settings::data::SettingsQuery,
    ) -> Option<serde_json::Value> {
        self.recorded.lock().settings_values.get(query).cloned()
    }

    fn profile_flags(&self, profile: &ProfileId) -> Option<crate::host::ProfileFlags> {
        self.recorded.lock().profile_flags.get(profile).copied()
    }

    fn settings_revision(&self, query: &crate::settings::data::SettingsQuery) -> Option<u64> {
        self.recorded.lock().settings_revisions.get(query).copied()
    }

    fn settings_call(
        &self,
        call: crate::settings::data::SettingsCall,
    ) -> crate::settings::data::CallReply {
        let variant = format!("{call:?}");
        let variant = variant
            .split(['(', ' ', '{'])
            .next()
            .unwrap_or_default()
            .to_owned();
        self.record(HostCall::Settings(call));
        let reply = {
            let mut recorded = self.recorded.lock();
            let at = recorded
                .settings_replies
                .iter()
                .position(|(name, _)| *name == variant);
            at.map(|at| recorded.settings_replies.remove(at).1)
        };
        let (answer, receiver) = futures::channel::oneshot::channel();
        if let Some(held) = &mut self.recorded.lock().settings_held {
            held.push(answer);
            return receiver;
        }
        let _ = answer.send(reply.unwrap_or_else(|| Ok(serde_json::json!({}))));
        receiver
    }

    fn profile_data_stays(&self, profile: &ProfileId) -> futures::channel::oneshot::Receiver<bool> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(self.store.snapshot().engine_profile(profile).is_empty());
        reply
    }

    fn confirm_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
        question: Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        let _ = (window, cx);
        self.confirm_in_window(WindowId::new(crate::host::SETTINGS_WINDOW_ID), question)
    }

    fn confirm_in_window(
        &self,
        window_id: WindowId,
        question: Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.record(HostCall::Confirm {
            window: window_id,
            question,
        });
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(self.recorded.lock().confirm_answer);
        reply
    }

    fn clear_browsing_data(
        &self,
        profile_id: ProfileId,
        request: ClearBrowsingData,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.record(HostCall::ClearBrowsingData {
            profile: profile_id.clone(),
            request,
        });
        if request.history {
            self.act(Action::ClearHistory {
                profile: profile_id,
                since: request.since,
                until: request.started_at,
            });
        }
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(true);
        reply
    }

    fn clear_container_data(
        &self,
        profile_id: ProfileId,
        container: ardia_state::ContainerId,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.record(HostCall::ClearContainerData {
            profile: profile_id,
            container,
        });
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(true);
        reply
    }

    fn download_settings(&self, _profile: &ProfileId) -> Option<crate::host::DownloadSettings> {
        self.recorded.lock().downloads.clone()
    }

    fn set_download_settings(
        &self,
        profiles: Vec<ProfileId>,
        folder: Option<String>,
        ask_where_to_save: Option<bool>,
    ) {
        self.record(HostCall::SetDownloads {
            profiles,
            folder,
            ask_where_to_save,
        });
    }

    fn show_menu(
        &self,
        items: Vec<NativeMenuItem>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let mut recorded = self.recorded.lock();
        if let Some(held) = recorded.menus.held_menus.as_mut() {
            held.push(answer);
            recorded.menus.native_menu_open = true;
            recorded.calls.push(HostCall::ShowMenu(items));
            return Some(reply);
        }
        let pick = recorded.menus.menu_pick.clone()?;
        recorded.calls.push(HostCall::ShowMenu(items));
        let _ = answer.send(pick);
        Some(reply)
    }

    fn show_popup_menu(
        &self,
        items: Vec<NativeMenuItem>,
        _bounds: gpui::Bounds<gpui::Pixels>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        #[cfg(all(feature = "preview", target_os = "macos"))]
        if self.recorded.lock().menus.preview_popups {
            return Some(menus::show_popup(items, _bounds));
        }
        self.show_menu(items)
    }

    fn native_menus(&self) -> bool {
        let recorded = self.recorded.lock();
        recorded.menus.preview_popups
            || recorded.menus.menu_pick.is_some()
            || recorded.menus.held_menus.is_some()
    }

    fn native_menu_open(&self) -> bool {
        self.recorded.lock().menus.native_menu_open
    }

    fn native_popovers(&self) -> bool {
        *self.native_popovers.lock()
    }

    fn show_popover(
        &self,
        json: String,
    ) -> Option<futures::channel::mpsc::UnboundedReceiver<crate::native_popover::PopoverEvent>>
    {
        if !*self.native_popovers.lock() {
            return None;
        }
        let mut recorded = self.recorded.lock();
        let (events, reply) = futures::channel::mpsc::unbounded();
        recorded.popover_events = Some(events);
        recorded.calls.push(HostCall::ShowPopover(json));
        Some(reply)
    }

    fn update_popover(&self, json: String) {
        self.record(HostCall::UpdatePopover(json));
    }

    fn close_popover(&self) {
        let mut recorded = self.recorded.lock();
        recorded.popover_events = None;
        recorded.calls.push(HostCall::ClosePopover);
    }

    fn prompt_in_window(
        &self,
        _: WindowId,
        prompt: crate::host::TextPrompt,
        _: &mut gpui::Window,
        _: &mut gpui::App,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        let answer = self.recorded.lock().prompt_answer.clone()?;
        self.record(HostCall::Prompt(prompt));
        let (tx, reply) = futures::channel::oneshot::channel();
        let _ = tx.send(answer);
        Some(reply)
    }

    fn arc_themes(&self) -> futures::channel::oneshot::Receiver<Vec<crate::host::ArcThemeChoice>> {
        let themes = self.recorded.lock().arc_themes.clone();
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(themes);
        reply
    }

    fn move_to_trash(
        &self,
        request: ardia_state::downloads::TrashRequest,
    ) -> futures::channel::oneshot::Receiver<bool> {
        self.record(HostCall::Trash(request.download.path));
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(true);
        reply
    }

    fn opens_when_done(&self, download_id: &str) -> bool {
        self.recorded
            .lock()
            .open_when_done
            .iter()
            .any(|id| id == download_id)
    }

    fn run_app_command(&self, window_id: WindowId, command: &str) {
        self.record(HostCall::AppCommand {
            window: window_id,
            command: command.to_owned(),
        });
    }

    fn reader_status(&self, tab_id: &TabId) -> ReaderStatus {
        self.recorded
            .lock()
            .readers
            .get(tab_id)
            .copied()
            .unwrap_or_default()
    }

    fn installed_app(&self, tab_id: &TabId) -> Option<String> {
        self.recorded.lock().installed_apps.get(tab_id).cloned()
    }

    fn page_engine_command(&self, command: PageEngineCommand) {
        self.record(HostCall::PageEngine(command));
    }

    fn engine_mode_switching(&self) -> bool {
        self.recorded.lock().engine_switching
    }

    fn webkit_passkeys_entitled(&self) -> bool {
        self.recorded.lock().passkeys_entitled
    }

    fn offers_engine_choice(&self) -> bool {
        self.recorded.lock().webkit
    }

    fn offers_calendar(&self) -> bool {
        !self.recorded.lock().no_calendar_source
    }

    fn offers_global_shortcut(&self) -> bool {
        !self.recorded.lock().no_global_shortcut
    }

    fn site_page(&self, tab_id: &TabId) -> Option<crate::site::SitePage> {
        self.recorded.lock().site_pages.get(tab_id).cloned()
    }

    fn site_panel(&self, tab_id: &TabId) -> crate::site::SitePanel {
        self.recorded
            .lock()
            .site_panels
            .get(tab_id)
            .cloned()
            .unwrap_or_default()
    }

    fn translate_view(&self, tab_id: &TabId) -> crate::site::model::TranslateView {
        self.recorded
            .lock()
            .site_panels
            .get(tab_id)
            .map(|panel| panel.translate.clone())
            .unwrap_or_default()
    }

    fn page_selection(&self, tab_id: &TabId) -> Option<crate::site::model::PageSelection> {
        self.recorded.lock().selections.get(tab_id).cloned()
    }

    fn hook_omnibox_providers(&self) -> Vec<ardia_state::omnibox::providers::PluginProvider> {
        let mut recorded = self.recorded.lock();
        recorded.hook_lookups += 1;
        recorded.hook_providers.clone()
    }

    fn query_hook_omnibox_provider(
        &self,
        id: &str,
        text: &str,
    ) -> futures::channel::oneshot::Receiver<Vec<ardia_state::omnibox::providers::ProviderRow>>
    {
        let (answer, reply) = futures::channel::oneshot::channel();
        self.recorded.lock().hook_asks.push(HookAsk {
            id: id.to_owned(),
            text: text.to_owned(),
            answer,
        });
        reply
    }

    fn selection_for_find(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        self.selection_for_find_impl(tab_id)
    }

    fn content_blocker(&self) -> Option<crate::site::model::ContentBlockerView> {
        self.recorded.lock().content_blocker.clone()
    }

    fn content_blocker_command(&self, command: crate::site::model::ContentBlockerCommand) {
        self.record(HostCall::ContentBlocker(command));
    }

    #[cfg(any(test, feature = "preview"))]
    fn onboarding_record(&self) -> Option<crate::host::OnboardingRecord> {
        self.recorded.lock().onboarding_record.clone()
    }

    fn save_onboarding(&self, record: crate::host::OnboardingRecord) {
        self.save_onboarding_impl(record);
    }

    fn apply_onboarding_system(&self, choice: crate::host::OnboardingSystemChoice) {
        self.record(HostCall::OnboardingSystem(choice));
    }

    fn set_sharing(
        &self,
        on: bool,
        _source: ardia_telemetry::SharingSource,
        _placement: Option<ardia_telemetry::AskPlacement>,
    ) {
        self.record(HostCall::Sharing(on));
    }
}

#[cfg(test)]
mod test_hooks {
    use super::*;
    use crate::window::swipe_overlay::SwipeList;

    impl MockUiHost {
        pub(crate) fn measured_page_holes(&self) -> Vec<ardia_engine::PageHole> {
            self.recorded
                .lock()
                .page_holes
                .iter()
                .map(|(_, hole)| *hole)
                .collect()
        }

        pub(crate) fn page_is_inert(&self, window: &WindowId) -> bool {
            self.recorded.lock().inert_pages.contains(window)
        }

        pub(crate) fn press_page(&self, window: &WindowId) {
            self.recorded.lock().page_presses.insert(window.clone());
            self.signal.emit(HostTopics::PAGE_PRESSED);
        }

        pub(crate) fn take_devtools_sizes(&self) -> Vec<[f32; 2]> {
            std::mem::take(&mut self.recorded.lock().devtools_sizes)
        }

        pub(crate) fn swipe_list_notes(&self, window: &WindowId) -> Vec<SwipeList> {
            let recorded = self.recorded.lock();
            let notes = recorded.swipe_lists.iter().filter(|(w, _)| w == window);
            notes.map(|(_, list)| *list).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_commands_preserve_recovery_and_player_fallbacks() {
        let mock = MockUiHost::fresh();
        let host: &dyn UiHost = mock.as_ref();
        let tab = TabId::from("tab");
        host.send(HostCommand::Reload(tab.clone(), true));
        host.send(HostCommand::RecoverCrashedPage(tab.clone()));
        host.send(HostCommand::ToggleMediaPip(tab.clone()));
        assert_eq!(
            mock.calls(),
            vec![
                HostCall::Reload {
                    tab: tab.clone(),
                    hard: true
                },
                HostCall::Reload {
                    tab: tab.clone(),
                    hard: false
                },
                HostCall::Pip(tab),
            ]
        );
    }

    #[test]
    fn zoom_steps_and_mock_host_updates() {
        assert_eq!(zoom_after(1.0, 1), 1.1);
        assert_eq!(zoom_after(1.0, -1), 0.9);
        assert_eq!(zoom_after(5.0, 1), 5.0);
        assert_eq!(zoom_after(0.25, -1), 0.25);
        assert_eq!(zoom_after(1.3, 0), 1.0);
        assert_eq!(zoom_after(zoom_after(2.0 / 3.0, 1), -1), 2.0 / 3.0);
        assert_eq!(zoom_after(0.75, -1), 2.0 / 3.0);
        let host = MockUiHost::fresh();
        let window = host
            .open_window(WindowKind::Main, Some("https://example.com"))
            .expect("a window");
        let tab = host
            .store()
            .read(|s| s.active_tab(window.as_str()).map(|t| t.id.clone()))
            .expect("a tab");
        host.send(HostCommand::ZoomStep(tab.clone(), 1));
        host.send(HostCommand::SetMuted(tab.clone(), true));
        host.send(HostCommand::FindInPage {
            tab: tab.clone(),
            query: "ardia".into(),
            forward: true,
        });
        let state = host.store().snapshot();
        let shown = state.tab(tab.as_str()).expect("the tab");
        assert_eq!(
            (shown.zoom, shown.muted, shown.live.find.count),
            (1.1, true, Some(3))
        );
        assert_eq!(host.calls().len(), 3);
        host.request_window_close(window.clone());
        assert!(host.store().snapshot().window(window.as_str()).is_none());
    }
}
