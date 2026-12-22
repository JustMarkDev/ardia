use crate::window::swipe_overlay::{DetentWeight, PageSwipe, SwipeHaptic, SwipeList};
use std::sync::Arc;

use ardia_engine::{
    AutofillPromptAction, DownloadCommand, NativeViewHandle, PasswordPromptAction, PermissionResult,
};
use ardia_state::new_tab_extensions::NewTabChoice;
use ardia_state::{Action, BrowserStore, ProfileId, TabId, WindowId};
use ardia_theme::IconTheme;
use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, ExternalWindowHandle, Image, Window};

pub use crate::onboarding::OnboardingRecord;
use crate::pages::reader::ReaderStatus;
pub use dispatched_new_tab::DispatchedNewTab;
pub use window_corner::WindowCorner;

mod dispatched_new_tab;
mod window_corner;

pub type PipTabs = smallvec::SmallVec<[TabId; 1]>;

pub const SETTINGS_WINDOW_ID: &str = "settings";

use crate::host_data::{
    CastPanel, ExtensionList, ExtensionPopupView, HostSignal, ImportProgress, SyncStatus,
};

#[derive(Clone, Debug)]
pub struct HostTabView {
    pub tab_id: TabId,
    pub page_view: Option<NativeViewHandle>,
    pub devtools_view: Option<NativeViewHandle>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RetiringPage {
    pub view: NativeViewHandle,
    pub above: bool,
}

#[derive(Clone, Debug, Default)]
pub struct OpenWindowTarget {
    pub window_id: WindowId,
    pub host_window: Option<ExternalWindowHandle>,
    pub background: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CastCommand {
    Show(TabId),
    Start { tab: TabId, device: String },
    Stop { tab: TabId, device: String },
    Source { tab: TabId, screen: bool },
    StopRoute(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IntroMusicCommand {
    Play { muted: bool },
    SetMuted(bool),
    Stop { fade: f64 },
    SaveMuted(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateCommand {
    SetAutomatic(bool),
    SetChannel(UpdateChannel),
    Check,
    PrepareInstall,
    Install,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageEngineCommand {
    OpenIn {
        tab: TabId,
        engine: ardia_state::model::PageEngine,
    },
    Toggle(TabId),
    Reset(TabId),
    SetMode(ardia_state::settings::EngineMode),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportCommand {
    Start {
        source: String,
        profile: ProfileId,
    },
    RefreshBrowsers,
    Run(Box<crate::host_data::ImportPlan>),
    Cancel,
    ForgetKeys,
    OpenFullDiskAccess,
    OpenExtensionStorePages {
        profile: ProfileId,
        urls: Vec<String>,
    },
    NoteStorePagesOpened,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtensionCommand {
    ExecuteAction {
        tab: TabId,
        extension_id: String,
    },
    SetPinned {
        window: WindowId,
        extension_id: String,
        pinned: bool,
    },
    ClosePopup(WindowId),
    FocusExtensionView(WindowId, ardia_engine::ViewToken),
    Remove {
        window: WindowId,
        extension_id: String,
    },
    Move {
        window: WindowId,
        extension_id: String,
        to: usize,
    },
    ToggleSidePanel {
        window: WindowId,
        extension_id: String,
    },
    CloseSidePanel(WindowId),
    ResolveInstall {
        request_id: String,
        accepted: bool,
    },
    SetPinDialog {
        window: WindowId,
        open: bool,
    },
    InstallCrx {
        window: WindowId,
        path: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenShareCommand {
    AnswerRequest {
        tab: TabId,
        request: String,
        source: Option<String>,
        audio: bool,
    },
    ShareTabWith {
        tab: TabId,
        request: String,
        shared: TabId,
        audio: bool,
    },
    RequestRecording,
    StopSharing {
        capturer: TabId,
        share: crate::media::share::TabShare,
    },
    ShareInstead {
        capturer: TabId,
        share: crate::media::share::TabShare,
        tab: TabId,
    },
    DismissBar {
        capturer: TabId,
        share: crate::media::share::TabShare,
        tab: TabId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncCommand {
    Refresh,
    SetType { data_type: String, on: bool },
    SetOpenTabs(bool),
    SetProfile { profile: ProfileId, on: bool },
    SetProfileTabs { profile: ProfileId, on: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum CaptureCommand {
    End(WindowId),
    Scrolled(WindowId),
    Refresh(WindowId),
    Lookup {
        window: WindowId,
        ask: u64,
        point: (f32, f32),
    },
}

pub enum HostCommand {
    SleepTabsFromMenu(Vec<TabId>),
    Navigate(WindowId, TabId, String),
    GoBack(TabId),
    GoForward(TabId),
    GoToOffset(TabId, i32),
    Reload(TabId, bool),
    StopLoading(TabId),
    RecoverCrashedPage(TabId),
    ResolveUnresponsive(TabId, bool),
    SetMuted(TabId, bool),
    SetZoom(TabId, f64),
    ZoomStep(TabId, i32),
    FindInPage {
        tab: TabId,
        query: String,
        forward: bool,
    },
    ReplaceInPage {
        tab: TabId,
        query: String,
        replacement: String,
        all: bool,
    },
    StopFinding(TabId),
    ToggleDevTools(TabId),
    DevToolsTool(TabId, DevToolsTool),
    ShowDevToolsPanel(TabId, DevToolsPanel),
    EnterPip(TabId),
    ToggleMediaPip(TabId),
    Media(TabId, crate::media::session::MediaAction),
    DismissPlayer(TabId),
    ShareTab(TabId),
    CopyScreenshot(TabId),
    Download(String, DownloadCommand),
    OpenDownload(String),
    ToggleOpenWhenDone(String),
    RevealPath(String),
    OpenPath(String),
    OpenFile(WindowId),
    ResolvePermission {
        request: String,
        result: PermissionResult,
        remember: bool,
    },
    ResolvePasswordPrompt {
        tab: TabId,
        generation: Option<u64>,
        action: PasswordPromptAction,
        username: Option<String>,
        password: Option<String>,
    },
    ResolveAutofillPrompt {
        tab: TabId,
        prompt: i64,
        action: AutofillPromptAction,
    },
    Page(TabId, PageCommand),
    JumpToSelection(TabId),
    ClearSiteData(TabId),
    ExitPageFullScreen(TabId),
    RunBookmarklet(TabId, String),
    RefreshSitePanel(TabId),
    SiteAnswer(TabId, crate::site::SiteAnswer),
    ToggleReader(TabId),
}

pub type ConditionalDispatch =
    Box<dyn FnOnce(Action, Box<dyn FnOnce(&ardia_state::BrowserState) -> bool>) -> bool>;

pub trait UiHost: Send + Sync + 'static {
    fn store(&self) -> &Arc<BrowserStore>;
    fn dispatch(&self, action: Action);
    fn conditional_dispatch(&self) -> ConditionalDispatch {
        let store = Arc::clone(self.store());
        Box::new(move |action, commits| matches!(store.dispatch_if(action, commits), Ok(Some(_))))
    }
    fn dispatch_new_tab(
        &self,
        window: WindowId,
        tab: ardia_state::NewTab,
    ) -> Option<DispatchedNewTab> {
        self.dispatch(Action::NewTab { window, tab });
        None
    }
    fn pop_out_top_app(&self, source: Arc<ardia_state::tabs::Tab>);
    fn send(&self, cmd: HostCommand);
    fn note_typed_navigation(&self, _tab_id: &TabId, _url: &str) {}
    fn opens_as_child_popup(&self, _window: &WindowId) -> bool {
        false
    }
    fn note_bar_load(&self, _tab_id: &TabId) {}
    fn is_launch_card(&self, _tab_id: &TabId) -> bool {
        false
    }
    fn tab_native_views(&self, tab_id: TabId) -> Option<HostTabView>;
    fn resize_ack_latency(&self, _tab_id: &TabId) -> Option<std::time::Duration> {
        None
    }
    fn tracks_page_slots(&self) -> bool {
        false
    }
    fn page_views_never_attach(&self) -> bool {
        false
    }
    fn set_mounted_viewports(&self, _window: WindowId, _tabs: Vec<TabId>) {}
    fn set_chrome_recoverable(&self, _window: WindowId, _recoverable: bool) {}
    fn page_slots(
        &self,
        _window: WindowId,
        _frames: Vec<(TabId, ardia_engine::Rect)>,
        _holes: Vec<(TabId, ardia_engine::PageHole)>,
    ) {
    }
    fn devtools_layout(
        &self,
        _tab_id: TabId,
        _size: [f32; 2],
    ) -> Option<ardia_engine::DevToolsLayout> {
        None
    }
    fn icon_theme_for(&self, tab_id: TabId) -> Option<IconTheme>;
    fn toast_command(&self, _command: &str) -> bool {
        false
    }
    fn toast_copied_url(&self, _tab: TabId, _message: String) -> bool {
        false
    }
    fn awaits_first_page(&self, _tab: &TabId) -> bool {
        false
    }
    fn extension_command(&self, _command: ExtensionCommand) {}
    fn open_little_ardia_in_main(&self, window_id: WindowId);
    fn open_utility_window(&self, kind: UtilityWindowKind);
    fn open_onboarding_picker(&self);
    fn intro_closed(&self, was_active: bool);
    fn request_window_close(&self, window_id: WindowId);
    fn note_usable_window(&self) {}
    fn register_gpui_window(&self, window_id: WindowId, handle: AnyWindowHandle);
    fn unregister_gpui_window(&self, window_id: WindowId);
    fn raise_window(&self, _window_id: WindowId) {}
    fn settings_pane_shown(&self, _pane: Option<&'static str>) {}

    fn replace_note(&self, _tab_id: &TabId) -> Option<ReplaceNote> {
        None
    }

    fn host_signal(&self) -> Option<&HostSignal> {
        None
    }

    fn extensions(&self, _window_id: &WindowId) -> ExtensionList {
        ExtensionList::default()
    }

    fn new_tab_home(&self, _window_id: &WindowId) -> NewTabChoice {
        NewTabChoice::without_extensions(&self.store().snapshot().settings)
    }

    fn extension_new_tab_page(&self, _window_id: &WindowId, _tab_id: &TabId) -> Option<String> {
        None
    }

    fn opened_new_tab_home(&self, _tab_id: &TabId, _home: &NewTabChoice) {}

    fn settle_new_tab_home(&self, _window_id: &WindowId, _tab_id: &TabId) {}

    fn cancel_late_new_tab_home(&self, _tab_id: &TabId) {}

    fn open_home_window(&self, profile: Option<ProfileId>) {
        self.dispatch(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile,
            url: NewTabChoice::without_extensions(&self.store().snapshot().settings).url,
            frame: None,
        });
    }

    fn extension_popup(&self, _window_id: &WindowId) -> Option<ExtensionPopupView> {
        None
    }

    fn cast_panel(&self, _tab_id: &TabId) -> Option<CastPanel> {
        None
    }

    fn cast_command(&self, _command: CastCommand) {}

    fn casting(&self, window_id: &WindowId) -> bool {
        !self.cast_routes(window_id).is_empty()
    }

    fn cast_routes(&self, _window_id: &WindowId) -> Vec<crate::host_data::CastRouteInfo> {
        Vec::new()
    }

    fn side_panel(&self, _window_id: &WindowId) -> Option<crate::host_data::SidePanelView> {
        None
    }

    fn side_panel_wanted(&self, window_id: &WindowId) -> bool {
        self.side_panel(window_id).is_some()
    }

    fn extension_install(
        &self,
        _window_id: &WindowId,
    ) -> Option<crate::host_data::ExtensionInstallView> {
        None
    }

    fn pin_dialog_open(&self, _window_id: &WindowId) -> bool {
        false
    }

    fn tab_capture(&self, _tab_id: &TabId) -> Option<crate::host_data::CaptureBadge> {
        None
    }

    fn media_session(&self, _tab_id: &TabId) -> Option<crate::media::session::Session> {
        None
    }

    fn hover_player_waits_for_playback(&self, _tab_id: &TabId) -> bool {
        false
    }

    fn menu_bar_shown_over(&self, _window: &gpui::Window) -> bool {
        false
    }

    fn window_corner(&self, _window: &gpui::Window) -> Option<WindowCorner> {
        None
    }

    fn page_editing_text(&self, _tab_id: &TabId) -> Option<bool> {
        None
    }

    fn shows_mini_player(&self, _tab_id: &TabId) -> bool {
        false
    }

    fn sidebar_player_tab(&self, _window_id: &WindowId, _profile_id: &ProfileId) -> Option<TabId> {
        None
    }

    fn sidebar_player_tabs(&self, window_id: &WindowId, profile_id: &ProfileId) -> Vec<TabId> {
        self.sidebar_player_tab(window_id, profile_id)
            .into_iter()
            .collect()
    }

    fn choose_sidebar_player(&self, _window_id: &WindowId, _profile_id: &ProfileId, _tab: TabId) {}

    fn media_artwork(&self, _profile: &ProfileId, _url: &str) -> Option<Arc<Image>> {
        None
    }

    fn media_pip_tabs(&self) -> PipTabs;

    fn media_pip_open(&self, _tab_id: &TabId) -> bool {
        false
    }

    fn display_request(&self, _tab_id: &TabId) -> Option<crate::media::share::DisplayRequest> {
        None
    }

    fn screen_share_command(&self, _command: ScreenShareCommand) {}

    fn display_sources(&self) -> Vec<crate::media::share::DisplaySource> {
        Vec::new()
    }

    fn screen_recording_allowed(&self) -> bool {
        false
    }

    fn native_display_picker(&self, _tab_id: &TabId) -> bool {
        false
    }

    fn display_thumbnails(
        &self,
        _ids: &[String],
        _width: f64,
        _picker: &str,
    ) -> std::collections::HashMap<String, Arc<Image>> {
        std::collections::HashMap::new()
    }

    fn share_bar(&self, _tab_id: &TabId) -> Option<(TabId, crate::media::share::TabShare)> {
        None
    }

    fn pip_window_is_key(&self) -> bool {
        false
    }

    fn import_progress(&self) -> Option<ImportProgress> {
        None
    }

    fn import_browsers(&self) -> Option<Vec<crate::host_data::ImportBrowser>> {
        Some(Vec::new())
    }

    fn import_command(&self, _command: ImportCommand) {}

    fn safari_access(&self) -> bool {
        false
    }

    fn unlock_import(
        &self,
        browser_id: String,
        browser_name: String,
    ) -> futures::channel::oneshot::Receiver<Result<(), String>> {
        let _ = (browser_id, browser_name);
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(Ok(()));
        reply
    }

    fn browser_icon(&self, browser_id: &str, points: f32) -> Option<Arc<Image>> {
        let _ = (browser_id, points);
        None
    }

    fn app_icon_for_pid(&self, pid: i32, points: f32) -> Option<Arc<Image>> {
        let _ = (pid, points);
        None
    }

    fn tab_preview(&self, tab_id: &TabId, priority: bool) -> Option<Arc<Image>> {
        let _ = (tab_id, priority);
        None
    }

    fn note_theme_preset(&self, event: ThemePresetEvent) {
        let _ = event;
    }

    fn sync_status(&self) -> SyncStatus {
        SyncStatus::default()
    }

    fn sync_command(&self, _command: SyncCommand) {}

    fn sync_action(&self, action: crate::sync_api::SyncAction) -> crate::sync_api::SyncReply {
        let _ = action;
        crate::sync_api::answered(crate::sync_api::SyncAnswer::Failed(
            "unavailable".to_owned(),
        ))
    }

    fn haptic_alignment(&self) {}
    fn favicon_image(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        let _ = (profile, url);
        None
    }

    fn favicon_revision(&self) -> u64 {
        0
    }

    fn pinned_backdrop(
        &self,
        icon: &crate::primitives::favicon::Favicon,
        look: PinnedBackdrop,
    ) -> Option<Arc<gpui::RenderImage>> {
        let _ = (icon, look);
        None
    }

    fn warm_pinned_backdrop(&self, icon: &crate::primitives::favicon::Favicon, dark: bool) {
        let _ = (icon, dark);
    }

    fn has_retired_backdrops(&self) -> bool {
        false
    }

    fn take_retired_backdrops(&self) -> Vec<Arc<gpui::RenderImage>> {
        Vec::new()
    }

    fn favicon_inker(&self, url: &str) -> Option<crate::primitives::favicon::FaviconInker> {
        let _ = url;
        None
    }

    fn run_app_command(&self, window_id: WindowId, command: &str) {
        let _ = (window_id, command);
    }

    fn open_in_little_ardia(&self, url: String) {
        let _ = url;
    }

    fn back_to_new_tab(&self, tab_id: &TabId) -> bool {
        let _ = tab_id;
        false
    }

    fn page_holds_pointer(&self, tab_id: &TabId) -> bool {
        let _ = tab_id;
        false
    }

    fn page_full_screen_takes_window(&self, _tab_id: &TabId) -> bool {
        true
    }

    fn act_window_full_screen(&self, _window_id: WindowId, _on: bool) {}

    fn move_window_to_display(&self, window_id: WindowId, display: String) {
        let _ = (window_id, display);
    }

    fn can_exit_page_full_screen(&self, _window: &gpui::Window) -> bool {
        true
    }

    fn will_exit_page_full_screen(&self) {}

    fn window_transitions(&self, _window_id: &WindowId) -> u64 {
        0
    }

    fn cover_page(
        &self,
        tab_id: TabId,
        keep_shape: bool,
    ) -> futures::channel::oneshot::Receiver<Option<u64>> {
        let _ = (tab_id, keep_shape);
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = tx.send(None);
        rx
    }

    fn uncover_page(&self, tab_id: TabId, cover: u64, fade: bool) {
        let _ = (tab_id, cover, fade);
    }

    fn page_frame(&self, tab_id: &TabId) -> Option<ardia_engine::PageFrame> {
        let _ = tab_id;
        None
    }

    fn page_draw_state(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<PageDrawState>> {
        let _ = tab_id;
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = tx.send(None);
        rx
    }

    fn new_tab_shown(&self, tab_id: &TabId) -> bool {
        let _ = tab_id;
        false
    }

    fn scrolled_down(&self, tab_id: &TabId) -> bool {
        let _ = tab_id;
        false
    }

    fn reveal_toolbar(&self, tab_id: &TabId) {
        let _ = tab_id;
    }

    fn media_access(&self, tab_id: &TabId) -> crate::host_data::MediaCapture {
        let _ = tab_id;
        crate::host_data::MediaCapture::default()
    }

    fn start_dictation(&self) {}

    fn power_up_frame(
        &self,
        request: &crate::ntp::power_up::PowerUpRequest,
    ) -> Option<crate::ntp::power_up::PowerUpFrame> {
        let _ = request;
        None
    }

    fn search_suggestions(
        &self,
        profile_id: ProfileId,
        request: ardia_state::omnibox::SuggestRequest,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let _ = (profile_id, request);
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(None);
        reply
    }

    fn ntp_extras(&self) -> ardia_state::ntp_extras::NtpExtras {
        ardia_state::ntp_extras::NtpExtras::default()
    }

    fn change_ntp_extras(&self, _change: ardia_state::ntp_extras::NtpExtrasChange) {}

    fn export_bookmarks(&self, window_id: WindowId, profile_id: ProfileId) {
        let _ = (window_id, profile_id);
    }

    fn profile_data_stays(&self, profile: &ProfileId) -> futures::channel::oneshot::Receiver<bool>;

    fn confirm_attached(
        &self,
        window: &mut gpui::Window,
        cx: &mut App,
        question: Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        prompt_confirmation(window, cx, &question)
    }

    fn confirm_in_window(
        &self,
        window_id: WindowId,
        question: Confirmation,
    ) -> futures::channel::oneshot::Receiver<bool> {
        let _ = (window_id, question);
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(false);
        reply
    }

    fn clear_browsing_data(
        &self,
        profile_id: ProfileId,
        request: ClearBrowsingData,
    ) -> futures::channel::oneshot::Receiver<bool> {
        let _ = (profile_id, request);
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(false);
        reply
    }

    fn clear_container_data(
        &self,
        profile_id: ProfileId,
        container: ardia_state::ContainerId,
    ) -> futures::channel::oneshot::Receiver<bool> {
        let _ = (profile_id, container);
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(false);
        reply
    }

    fn show_menu(
        &self,
        items: Vec<NativeMenuItem>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        let _ = items;
        None
    }

    fn show_popup_menu(
        &self,
        items: Vec<NativeMenuItem>,
        _bounds: gpui::Bounds<gpui::Pixels>,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        self.show_menu(items)
    }

    fn native_menus(&self) -> bool {
        false
    }

    fn native_popovers(&self) -> bool {
        false
    }

    fn prepare_native_popovers(&self) -> bool {
        self.native_popovers()
    }

    fn show_popover(
        &self,
        json: String,
    ) -> Option<futures::channel::mpsc::UnboundedReceiver<crate::native_popover::PopoverEvent>>
    {
        let _ = json;
        None
    }

    fn update_popover(&self, json: String) {
        let _ = json;
    }

    fn close_popover(&self) {}

    fn prompt_in_window(
        &self,
        window_id: WindowId,
        prompt: TextPrompt,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<futures::channel::oneshot::Receiver<Option<String>>> {
        let _ = (window_id, prompt, window, cx);
        None
    }

    fn arc_themes(&self) -> futures::channel::oneshot::Receiver<Vec<ArcThemeChoice>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(Vec::new());
        reply
    }

    fn page_favicon(&self, profile: &ProfileId, url: &str) -> Option<Arc<gpui::RenderImage>> {
        let _ = (profile, url);
        None
    }

    fn page_favicon_inker(
        &self,
        profile: &ProfileId,
        url: &str,
    ) -> Option<crate::primitives::favicon::FaviconInker> {
        let _ = (profile, url);
        None
    }

    fn file_icon(&self, path: &str, points: f32) -> Option<Arc<Image>> {
        let _ = (path, points);
        None
    }

    fn move_to_trash(
        &self,
        request: ardia_state::downloads::TrashRequest,
    ) -> futures::channel::oneshot::Receiver<bool> {
        let _ = request;
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(false);
        reply
    }

    fn opens_when_done(&self, download_id: &str) -> bool {
        let _ = download_id;
        false
    }

    fn site_page(&self, tab_id: &TabId) -> Option<crate::site::SitePage> {
        let _ = tab_id;
        None
    }

    fn site_panel(&self, tab_id: &TabId) -> crate::site::SitePanel {
        let _ = tab_id;
        crate::site::SitePanel::default()
    }

    fn page_selection(&self, tab_id: &TabId) -> Option<crate::site::model::PageSelection> {
        let _ = tab_id;
        None
    }

    fn selection_for_find(
        &self,
        tab_id: TabId,
    ) -> futures::channel::oneshot::Receiver<Option<String>> {
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(self.page_selection(&tab_id).map(|selection| selection.text));
        reply
    }

    fn translate_view(&self, tab_id: &TabId) -> crate::site::model::TranslateView {
        let _ = tab_id;
        crate::site::model::TranslateView::default()
    }

    fn translate_languages(&self, tab_id: &TabId) -> Vec<crate::site::model::TranslateLanguage> {
        let _ = tab_id;
        Vec::new()
    }

    fn content_blocker(&self) -> Option<crate::site::model::ContentBlockerView> {
        None
    }

    fn content_blocker_command(&self, command: crate::site::model::ContentBlockerCommand) {
        let _ = command;
    }

    fn reader_status(&self, tab_id: &TabId) -> ReaderStatus {
        let _ = tab_id;
        ReaderStatus::default()
    }

    fn installed_app(&self, tab_id: &TabId) -> Option<String> {
        let _ = tab_id;
        None
    }

    fn note_system_dark(&self, dark: bool) {
        let _ = dark;
    }

    fn live(&self) -> Option<Arc<ardia_state::live::LiveState>> {
        None
    }

    #[cfg(test)]
    fn staged_live_feed(&self) -> Option<Arc<crate::sidebar::live_folders::LiveFeed>> {
        None
    }

    fn live_command(&self, command: ardia_state::live::LiveCommand) {
        let _ = command;
    }

    fn report(&self) -> Option<Arc<crate::report::state::ReportView>> {
        None
    }

    fn report_command(&self, command: crate::report::state::ReportCommand) {
        let _ = command;
    }

    fn report_record(&self, window: &mut gpui::Window, cx: &mut App) {
        let _ = (window, cx);
    }

    fn report_player(&self, path: Option<&str>) -> Option<ardia_engine::NativeViewHandle> {
        let _ = path;
        None
    }

    fn calendar(&self) -> Option<Arc<crate::live::CalendarView>> {
        None
    }

    fn calendar_command(&self, command: crate::live::CalendarCommand) {
        let _ = command;
    }

    fn live_status_text(&self, folder: &str) -> String {
        let _ = folder;
        String::new()
    }

    fn symbol_image(
        &self,
        request: crate::icon_picker::symbols::SymbolRequest<'_>,
    ) -> Option<Arc<Image>> {
        let _ = request;
        None
    }

    fn take_page_swipes(&self, _window_id: &WindowId) -> Vec<PageSwipe> {
        Vec::new()
    }

    fn cancel_pending_page_swipes(&self, _: &WindowId) {}

    fn note_swipe_list(&self, _: &WindowId, _: SwipeList) {}

    fn take_user_zooms(&self, _window_id: &WindowId) -> Vec<TabId> {
        Vec::new()
    }

    fn page_scroll(
        &self,
        _window_id: &WindowId,
        _tab_id: Option<&TabId>,
        _input: crate::window::swipe_tracker::ScrollInput,
    ) -> bool {
        false
    }

    fn swipe_haptic(&self, _haptic: SwipeHaptic) {}

    fn detent_haptic(&self, _fallback: SwipeHaptic, _weight: DetentWeight) {}

    fn frozen_picture(&self, _window_id: &WindowId) -> Option<Arc<Image>> {
        None
    }

    fn frozen_picture_for_tab(&self, _window_id: &WindowId, _tab_id: &TabId) -> Option<Arc<Image>> {
        None
    }

    fn tab_picture(&self, _tab_id: &TabId) -> Option<Arc<gpui::RenderImage>> {
        None
    }

    fn remember_tab_picture(&self, _tab_id: &TabId) {}

    fn settle_tab_picture(&self, tab_id: &TabId) {
        self.remember_tab_picture(tab_id);
    }

    fn has_retired_tab_pictures(&self) -> bool {
        false
    }

    fn take_page_press(&self, _window: &WindowId) -> bool {
        false
    }

    fn take_pages_to_refocus(&self, _window: &WindowId) -> Vec<TabId> {
        Vec::new()
    }

    fn native_menu_open(&self) -> bool {
        false
    }

    fn set_page_inert(&self, _window: WindowId, _inert: bool) {}

    fn take_retired_tab_pictures(&self) -> Vec<Arc<gpui::RenderImage>> {
        Vec::new()
    }

    fn tab_switch_ticket(&self, _window_id: &WindowId, _tab_id: &TabId) -> u64 {
        0
    }

    fn finish_tab_switch(&self, _window_id: &WindowId, _tab_id: &TabId, _ticket: u64) {}

    fn capture_shown(&self, _window_id: &WindowId) -> Option<crate::window::capture::CaptureShown> {
        None
    }

    fn start_capture(&self, _window_id: &WindowId, _tab_id: &TabId) -> bool {
        false
    }

    fn capture_command(&self, _command: CaptureCommand) {}

    fn capture_area(
        &self,
        _window_id: &WindowId,
        _frame: u64,
        _area: crate::window::capture::CaptureRect,
    ) -> bool {
        false
    }

    fn capture_block(
        &self,
        _window_id: &WindowId,
        _frame: u64,
        _block: crate::window::capture::CaptureRect,
    ) -> bool {
        false
    }

    fn switcher_keys_held(&self, _binding: ardia_state::shortcuts::Modifiers) -> bool {
        true
    }

    fn video_tour(&self) -> bool {
        false
    }

    fn page_overlay(&self, tab_id: &TabId) -> crate::window::page_overlays::PageOverlay {
        let _ = tab_id;
        crate::window::page_overlays::PageOverlay::default()
    }

    fn navigation_steps(
        &self,
        tab_id: &TabId,
    ) -> Vec<crate::window::page_overlays::NavigationStep> {
        let _ = tab_id;
        Vec::new()
    }

    fn program_control(&self) -> crate::window::page_overlays::ProgramControl {
        crate::window::page_overlays::ProgramControl::default()
    }

    fn stop_program_control(&self) {}

    fn program_control_note(&self) -> Option<String> {
        None
    }

    fn dismiss_control_pill(&self) {}

    fn answer_handoff(&self, tab: TabId, id: String, done: bool);

    fn take_over_handoff(&self, _tab: TabId, _id: String) {}

    fn agent_holds_in(&self, _state: &ardia_state::BrowserState, tab_id: &TabId) -> bool {
        self.agent_holds(tab_id)
    }

    fn agent_holds(&self, _tab_id: &TabId) -> bool {
        false
    }

    fn take_keyboard_from_page(&self, _window: AnyWindowHandle) {}

    fn focus_page(&self, tab_id: TabId) -> Option<bool> {
        let _ = tab_id;
        None
    }

    fn open_meadow(&self, night: bool, creeper: bool) -> Option<ardia_engine::NativeViewHandle> {
        let _ = (night, creeper);
        None
    }

    fn meadow_events(&self) -> Vec<String> {
        Vec::new()
    }

    fn set_meadow_alpha(&self, _alpha: f64) {}

    fn close_meadow(&self) {}

    fn app_active(&self) -> bool {
        true
    }

    fn window_activation_changed(&self) {}

    fn watch_sidebar_edge(
        &self,
        window: &gpui::Window,
        window_id: WindowId,
        watch: Option<(
            crate::sidebar::edge_peek::SidebarEdgeWatch,
            crate::sidebar::edge_peek::SidebarEdgeSink,
        )>,
    ) {
        let _ = (window, window_id, watch);
    }

    fn cover_screen(&self, window: &gpui::Window) {
        let _ = window;
    }

    fn intro_music(&self, command: IntroMusicCommand) {
        let _ = command;
    }

    fn intro_music_muted(&self) -> bool {
        false
    }

    fn official_plugins(&self) -> Option<Vec<OfficialPlugin>> {
        None
    }

    fn updater(&self) -> Option<UpdaterState> {
        None
    }

    fn update_command(&self, _command: UpdateCommand) {}

    fn pending_update(&self) -> Option<PendingUpdate> {
        None
    }

    fn plugin_detail(&self, name: &str) -> Option<PluginDetail> {
        let _ = name;
        None
    }

    fn plugin_command(&self, name: &str, command: PluginCommand) {
        let _ = (name, command);
    }

    fn plugin_removal_identity(
        &self,
        name: &str,
    ) -> Option<crate::plugins::model::RemovalIdentity> {
        let _ = name;
        None
    }

    fn remove_confirmed_plugin(
        &self,
        name: &str,
        confirmed: &crate::plugins::model::RemovalIdentity,
    ) -> crate::plugins::model::PluginRemoval {
        let _ = (name, confirmed);
        crate::plugins::model::PluginRemoval::default()
    }

    fn install_official_plugin(
        &self,
        name: String,
    ) -> Option<futures::channel::oneshot::Receiver<Result<(), String>>> {
        let _ = name;
        None
    }

    fn cancel_official_install(&self, name: String) {
        let _ = name;
    }

    fn official_install_progress(&self, name: String) -> Option<OfficialInstallPhase> {
        let _ = name;
        None
    }

    fn linked_programs(&self, plugin: String) -> Vec<LinkedProgram> {
        let _ = plugin;
        Vec::new()
    }

    fn install_id(&self) -> String {
        "00000000-0000-4000-8000-000000000000".to_owned()
    }

    fn icon_theme_of(&self, bytes: &[u8]) -> ardia_theme::IconTheme {
        let _ = bytes;
        ardia_theme::IconTheme::Default
    }

    fn onboarding_record(&self) -> Option<OnboardingRecord> {
        None
    }

    fn save_onboarding(&self, record: OnboardingRecord) {
        let _ = record;
    }

    fn onboarding_system(&self) -> OnboardingSystem {
        OnboardingSystem::default()
    }

    fn apply_onboarding_system(&self, choice: OnboardingSystemChoice) {
        let _ = choice;
    }

    fn sharing(&self) -> bool {
        false
    }

    fn set_sharing(
        &self,
        on: bool,
        source: ardia_telemetry::SharingSource,
        placement: Option<ardia_telemetry::AskPlacement>,
    ) {
        let _ = (on, source, placement);
    }

    fn default_browser(&self) -> Option<bool> {
        None
    }

    fn make_default_browser(&self) {}

    fn open_at_login(&self) -> Option<LoginItemState> {
        None
    }

    fn set_open_at_login(&self, on: bool) {
        let _ = on;
    }

    fn app_icons(&self) -> Vec<AppIconChoice> {
        Vec::new()
    }

    fn app_icon_count(&self) -> usize {
        self.app_icons().len()
    }

    fn current_app_icon(&self) -> Option<String> {
        None
    }

    fn set_app_icon(&self, id: String) {
        let _ = id;
    }

    fn app_icon_note(&self) -> Option<&'static str> {
        None
    }

    fn about(&self) -> Option<AboutInfo> {
        None
    }

    fn page_engine_command(&self, command: PageEngineCommand) {
        let _ = command;
    }

    fn retiring_page(&self, tab_id: TabId) -> Option<RetiringPage> {
        let _ = tab_id;
        None
    }

    fn engine_mode_switching(&self) -> bool {
        false
    }

    fn webkit_passkeys_entitled(&self) -> bool {
        false
    }

    fn webkit_passkey_access(&self) -> crate::settings::engines::PasskeyAccess {
        if self.webkit_passkeys_entitled() {
            crate::settings::engines::PasskeyAccess::AUTHORIZED
        } else {
            crate::settings::engines::PasskeyAccess::default()
        }
    }

    fn request_webkit_passkey_access(&self) {}

    fn webkit_passkey_requesting(&self) -> bool {
        false
    }

    fn offers_engine_choice(&self) -> bool {
        false
    }

    fn offers_calendar(&self) -> bool {
        false
    }

    fn offers_global_shortcut(&self) -> bool {
        false
    }

    fn settings_value(
        &self,
        query: &crate::settings::data::SettingsQuery,
    ) -> Option<serde_json::Value> {
        let _ = query;
        None
    }

    fn settings_revision(&self, query: &crate::settings::data::SettingsQuery) -> Option<u64> {
        let _ = query;
        None
    }

    fn settings_call(
        &self,
        call: crate::settings::data::SettingsCall,
    ) -> crate::settings::data::CallReply {
        let _ = call;
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(Err("unavailable".to_owned()));
        reply
    }

    fn profile_flags(&self, profile: &ProfileId) -> Option<ProfileFlags> {
        let _ = profile;
        None
    }

    fn set_profile_flag(&self, profile: ProfileId, flag: ProfileFlagKind, on: bool) {
        let _ = (profile, flag, on);
    }

    fn plugin_rows(&self) -> Vec<PluginRow> {
        Vec::new()
    }

    fn access_disclosures(&self) -> Vec<crate::plugins::disclosure::AccessDisclosure> {
        Vec::new()
    }

    fn set_access_toggle(&self, change: crate::plugins::disclosure::AccessChange) {
        let _ = change;
    }

    fn plugin_folder(&self) -> Option<String> {
        None
    }

    fn turn_plugin_off(&self, name: String) {
        let _ = name;
    }

    fn turn_plugin_on(&self, name: String, reviewed: String) {
        let _ = (name, reviewed);
    }

    fn plugin_programs(&self) -> Vec<crate::plugins::model::PluginPrograms> {
        Vec::new()
    }

    fn relink_programs(&self, plugin: &str) -> Result<(), String> {
        let _ = plugin;
        Err("This plugin has no programs.".to_owned())
    }

    fn download_settings(&self, profile: &ProfileId) -> Option<DownloadSettings> {
        let _ = profile;
        None
    }

    fn set_download_settings(
        &self,
        profiles: Vec<ProfileId>,
        folder: Option<String>,
        ask_where_to_save: Option<bool>,
    ) {
        let _ = (profiles, folder, ask_where_to_save);
    }

    fn app_links(&self, profile: &ProfileId) -> Option<Vec<crate::settings::automations::AppLink>> {
        let _ = profile;
        None
    }

    fn remove_app_link(&self, profile: ProfileId, origin: String, scheme: String) {
        let _ = (profile, origin, scheme);
    }

    fn recent_source_apps(&self) -> Vec<ardia_state::air_traffic::SourceApp> {
        Vec::new()
    }

    fn live_connect(
        &self,
        request: crate::settings::automations::LiveConnect,
    ) -> futures::channel::mpsc::UnboundedReceiver<crate::settings::automations::ConnectProgress>
    {
        let _ = request;
        let (sender, receiver) = futures::channel::mpsc::unbounded();
        let _ = sender.unbounded_send(crate::settings::automations::ConnectProgress::Done(Err(
            "Couldn't connect".into(),
        )));
        receiver
    }

    fn cancel_live_connect(&self) {}

    fn automation_rules(&self) -> crate::settings::automations::AutomationRulesView {
        crate::settings::automations::AutomationRulesView::default()
    }

    fn approve_automation_rule(&self, key: String) {
        let _ = key;
    }

    fn revoke_automation_rule(&self, key: String) {
        let _ = key;
    }

    fn automation_approved(&self, key: &str) -> bool {
        let _ = key;
        false
    }

    fn hook_omnibox_providers(&self) -> Vec<ardia_state::omnibox::providers::PluginProvider> {
        Vec::new()
    }

    fn query_hook_omnibox_provider(
        &self,
        id: &str,
        text: &str,
    ) -> futures::channel::oneshot::Receiver<Vec<ardia_state::omnibox::providers::ProviderRow>>
    {
        let _ = (id, text);
        let (answer, reply) = futures::channel::oneshot::channel();
        let _ = answer.send(Vec::new());
        reply
    }
}

#[derive(Clone, Debug)]
pub struct AppIconChoice {
    pub id: String,
    pub name: String,
    pub flat: bool,
    pub preview: Option<Arc<Image>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AboutInfo {
    pub app_version: String,
    pub chromium_version: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProfileFlags {
    pub passwords_offered: bool,
    pub addresses_autofilled: bool,
    pub cards_autofilled: bool,
    pub preload_pages: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileFlagKind {
    PasswordsOffered,
    AddressesAutofilled,
    CardsAutofilled,
    PreloadPages,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginRow {
    pub name: String,
    pub active: bool,
    pub problems: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadSettings {
    pub folder: String,
    pub ask_where_to_save: bool,
    pub managed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginItemState {
    pub on: bool,
    pub needs_approval: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnboardingSystem {
    pub is_default: bool,
    pub in_dock: bool,
    pub dock_available: bool,
    pub login_enabled: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnboardingSystemChoice {
    pub set_default: bool,
    pub trial: bool,
    pub login: Option<bool>,
    pub dock: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmation {
    pub title: String,
    pub message: String,
    pub confirm: String,
    pub destructive: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmationPrompt<'a> {
    pub level: gpui::PromptLevel,
    pub detail: Option<&'a str>,
    pub buttons: [gpui::PromptButton; 2],
}

impl ConfirmationPrompt<'_> {
    pub fn show(&self, window: &mut Window, cx: &mut App, title: &str) -> oneshot::Receiver<usize> {
        window.prompt(self.level, title, self.detail, &self.buttons, cx)
    }
}

pub fn confirmation_prompt<'a>(
    destructive: bool,
    message: &'a str,
    confirm: &str,
    cancel: &str,
) -> ConfirmationPrompt<'a> {
    ConfirmationPrompt {
        level: if destructive {
            gpui::PromptLevel::Critical
        } else {
            gpui::PromptLevel::Warning
        },
        detail: (!message.is_empty()).then_some(message),
        buttons: [
            gpui::PromptButton::ok(confirm.to_owned()),
            gpui::PromptButton::cancel(cancel.to_owned()),
        ],
    }
}

pub fn prompt_confirmation(
    window: &mut Window,
    cx: &mut App,
    question: &Confirmation,
) -> oneshot::Receiver<bool> {
    let shown = confirmation_prompt(
        question.destructive,
        &question.message,
        &question.confirm,
        "Cancel",
    );
    let choice = shown.show(window, cx, &question.title);
    let (answer, reply) = oneshot::channel();
    cx.foreground_executor()
        .spawn(async move {
            let _ = answer.send(choice.await.is_ok_and(|chosen| chosen == 0));
        })
        .detach();
    reply
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemePresetEvent {
    Edited,
    Reset,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArcThemeChoice {
    pub id: String,
    pub title: String,
    pub swatch: u32,
    pub theme: ardia_theme::ProfileTheme,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextPrompt {
    pub title: String,
    pub message: String,
    pub value: String,
    pub placeholder: String,
    pub confirm: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeMenuItem {
    pub id: String,
    pub title: String,
    pub image: Option<Arc<Image>>,
    pub state_symbol: Option<&'static str>,
    pub symbol: Option<String>,
    pub swatch: Option<u32>,
    pub enabled: bool,
    pub checked: bool,
    pub alternate: bool,
    pub separator: bool,
    pub key: String,
    pub modifiers: Vec<String>,
    pub children: Vec<NativeMenuItem>,
}

impl NativeMenuItem {
    pub fn new(id: &str, title: impl Into<String>, symbol: &str) -> Self {
        NativeMenuItem {
            id: id.to_owned(),
            title: title.into(),
            symbol: (!symbol.is_empty()).then(|| symbol.to_owned()),
            enabled: true,
            ..NativeMenuItem::default()
        }
    }

    pub fn separator() -> Self {
        NativeMenuItem {
            separator: true,
            ..NativeMenuItem::default()
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn alternate(mut self) -> Self {
        self.alternate = true;
        self
    }

    pub fn swatch(mut self, rgb: u32) -> Self {
        self.swatch = Some(rgb);
        self
    }

    pub fn children(mut self, children: Vec<NativeMenuItem>) -> Self {
        self.children = children;
        self
    }

    pub fn key_equivalent(mut self, key: impl Into<String>, modifiers: &[&str]) -> Self {
        self.key = key.into();
        self.modifiers = modifiers.iter().map(|m| (*m).to_owned()).collect();
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClearBrowsingData {
    pub history: bool,
    pub site_data: bool,
    pub since: Option<i64>,
    pub started_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficialPluginState {
    Available,
    Installed,
    ComingSoon,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedProgram {
    pub program: String,
    pub version: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfficialInstallPhase {
    Downloading { received: u64, total: u64 },
    Asking,
    Installing,
}

impl OfficialInstallPhase {
    pub fn status(&self) -> Option<String> {
        match self {
            OfficialInstallPhase::Downloading { received, total } if *total > 0 => Some(format!(
                "Downloading\u{2026} {}%",
                (received.saturating_mul(100) / total).min(100)
            )),
            OfficialInstallPhase::Downloading { .. } => Some("Downloading\u{2026}".to_owned()),
            OfficialInstallPhase::Asking => None,
            OfficialInstallPhase::Installing => Some("Installing\u{2026}".to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfficialPlugin {
    pub name: String,
    pub title: String,
    pub blurb: String,
    pub icon: String,
    pub state: OfficialPluginState,
    pub version: Option<String>,
    pub update: Option<String>,
    pub example: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DevToolsTool {
    Console,
    Network,
    Inspect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DevToolsPanel {
    Console,
    Inspect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageCommand {
    Print,
    PrintWithSystemDialog,
    SavePage,
    InstallPageAsApp,
    OpenInApp,
    ViewSource,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageDrawState {
    pub width: f64,
    pub height: f64,
    pub full_screen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UtilityWindowKind {
    Settings,
    Import,
    Onboarding,
    Intro,
    PluginInspector,
}

impl UtilityWindowKind {
    pub fn from_app_url(url: &str) -> Option<Self> {
        let page = url
            .strip_prefix("ardia://")?
            .split(['/', '?', '#'])
            .next()?;
        match page {
            "import" => Some(Self::Import),
            "onboarding" | "welcome" => Some(Self::Onboarding),
            _ => None,
        }
    }
}

pub fn bind_global_keybindings(cx: &mut App) {
    crate::keybindings::follow_platform_shift_layer(cx);
    crate::keybindings::bind_defaults(cx);
}

pub const REPLACE_NOTE_MS: i64 = 2200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceNote {
    pub text: String,
    pub error: bool,
    pub at_ms: i64,
}

impl ReplaceNote {
    pub fn of(field: bool, count: u32, all: bool, at_ms: i64) -> Option<ReplaceNote> {
        if !field {
            return Some(ReplaceNote {
                text: "Not in a text field".to_owned(),
                error: true,
                at_ms,
            });
        }
        if !all && count > 0 {
            return None;
        }
        Some(ReplaceNote {
            text: if count > 0 {
                format!("{count} replaced")
            } else {
                "No matches".to_owned()
            },
            error: count == 0,
            at_ms,
        })
    }

    pub fn shown_at(&self, now_ms: i64) -> bool {
        now_ms >= self.at_ms && now_ms - self.at_ms < REPLACE_NOTE_MS
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinnedBackdrop {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub stroke: f32,
    pub dark: bool,
    pub glass: bool,
    pub scale: f32,
}

pub use crate::updater_types::{
    PendingUpdate, SwitchPhase, UpdateChannel, UpdateStage, UpdaterReport,
};

#[derive(Clone, Debug, PartialEq)]
pub struct UpdaterState {
    pub configured: bool,
    pub automatic_checks: bool,
    pub automatic_downloads: bool,
    pub can_check: bool,
    pub session_in_progress: bool,
    pub last_check_ms: Option<f64>,
    pub version: String,
    pub display_version: String,
    pub channel: UpdateChannel,
    pub switch_check: Option<UpdaterReport>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginLine {
    pub icon: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginDetail {
    pub name: String,
    pub title: String,
    pub version: Option<String>,
    pub description: String,
    pub icon: Option<String>,
    pub loads: bool,
    pub official: bool,
    pub ignores_user_folder: bool,
    pub active: bool,
    pub enabled: bool,
    pub needs_review: bool,
    pub status: Option<String>,
    pub program: Option<(String, String)>,
    pub programs: Vec<String>,
    pub full_control: bool,
    pub consent: Vec<PluginLine>,
    pub problems: Vec<String>,
    pub password_manager: bool,
    pub plugins_folder: String,
    pub unsaved: bool,
    pub auto_update: Option<(String, String)>,
    pub removable: bool,
    pub access_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginCommand {
    Restart,
    ShowLog,
    Remove,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Blank;

    impl gpui::Render for Blank {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            gpui::Empty
        }
    }

    fn remove_question() -> Confirmation {
        Confirmation {
            title: "Remove “Dark Reader”?".to_owned(),
            message: String::new(),
            confirm: "Remove".to_owned(),
            destructive: true,
        }
    }

    #[test]
    fn a_destructive_confirmation_is_critical_with_cancel_as_the_enter_answer() {
        let shown = confirmation_prompt(true, "", "Delete", "Cancel");
        assert_eq!(shown.level, gpui::PromptLevel::Critical);
        assert_eq!(shown.detail, None);
        assert_eq!(gpui::default_prompt_answer(shown.level, &shown.buttons), 1);
        let shown = confirmation_prompt(false, "It reloads.", "Open", "Stay on Page");
        assert_eq!(shown.level, gpui::PromptLevel::Warning);
        assert_eq!(shown.detail, Some("It reloads."));
        assert_eq!(gpui::default_prompt_answer(shown.level, &shown.buttons), 0);
    }

    #[gpui::test]
    fn an_attached_confirmation_asks_in_the_window_and_answers_with_the_button_chosen(
        cx: &mut gpui::TestAppContext,
    ) {
        let (_, cx) = cx.add_window_view(|_, _| Blank);
        let mut confirmed =
            cx.update(|window, cx| prompt_confirmation(window, cx, &remove_question()));
        cx.run_until_parked();
        assert_eq!(
            cx.pending_prompt(),
            Some(("Remove “Dark Reader”?".to_owned(), String::new())),
            "the question shows in the window instead of being answered for the person"
        );
        assert_eq!(
            confirmed.try_recv(),
            Ok(None),
            "nothing is decided before a click"
        );
        cx.simulate_prompt_answer("Remove");
        cx.run_until_parked();
        assert_eq!(confirmed.try_recv(), Ok(Some(true)));

        let mut declined = cx.update(|window, cx| {
            prompt_confirmation(
                window,
                cx,
                &Confirmation {
                    message: "Its data goes too.".to_owned(),
                    ..remove_question()
                },
            )
        });
        cx.run_until_parked();
        assert_eq!(
            cx.pending_prompt(),
            Some((
                "Remove “Dark Reader”?".to_owned(),
                "Its data goes too.".to_owned()
            ))
        );
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(declined.try_recv(), Ok(Some(false)));
    }
}
