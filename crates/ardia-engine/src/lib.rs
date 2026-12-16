pub mod abi;
pub mod bridge_event;
pub mod capture;
pub mod commands;
pub mod desktop;
pub mod engine_api;
pub mod error;
mod event_weight;
pub mod events;
pub mod launch;
pub mod loader;
pub mod mock;
pub mod mock_gate;
mod page_script;
pub mod policy;
pub mod recent;
pub mod reply;
pub mod services;
pub mod types;
mod wire_engine;

#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
mod platform;
pub use platform::host::*;

use std::{path::PathBuf, sync::Arc, time::Duration};

use serde_json::Value;
use zeroize::Zeroizing;

pub use bridge_event::LinkActivation;
pub use capture::{CaptureArea, CaptureFrame, CapturedImage};
pub use commands::{
    EngineQuery, GlobalCommand, ProfileCommand, TabAction, TabCommand, WindowCommand,
};
pub use error::{EngineError, EngineResult};
pub use events::{
    DEFAULT_EVENT_CAPACITY, EXTENSION_ACTIVATION, EngineEvent, EventBus, EventStamp,
    EventSubscription, OPEN_PROMPT_LIMIT, PromptKey, UrlSender,
};
pub use launch::{LaunchOptions, is_background, merge_feature_lists};
pub use mock::MockBrowserEngine;
pub use page_script::{PAGE_SCRIPT, page_script_block};
pub use policy::{
    ArmedPanel, DefaultPolicy, FileChooserAsk, FilePanelAsk, HostPolicy, NewBrowserWindow,
};
pub use reply::{Reply, Responder};
pub use services::{DownloadCommand, SecretValue, ServiceName, Services};
pub use types::*;

pub const KEPT_ALREADY_ASLEEP: i32 = -1;
pub const KEPT_SLEPT_PAST_SOFT_KEEPS: i32 = 200;

pub const fn engine_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub trait BrowserEngine {
    fn backend(&self) -> EngineBackend;
    fn events(&self) -> &EventBus;
    fn set_policy(&self, policy: Arc<dyn HostPolicy>);

    fn subscribe(&self) -> EventSubscription {
        self.events().subscribe()
    }

    fn open_prompts(&self) -> Vec<EngineEvent> {
        self.events().open_prompts()
    }

    fn open_prompts_stamped(&self) -> Vec<(EngineEvent, EventStamp)> {
        self.events().open_prompts_stamped()
    }

    fn run_with_args(&self, args: &[String]) -> EngineResult<i32>;
    fn is_started(&self) -> bool;
    fn quit(&self) -> EngineResult<()>;
    fn query(&self, query: EngineQuery) -> EngineResult<Value>;
    fn set_page_script(&self, script: Option<&str>) -> EngineResult<()>;
    fn global(&self, command: GlobalCommand) -> EngineResult<()>;

    fn begin_tracing(&self) -> Reply<bool>;

    fn end_tracing(&self, keep: bool) -> Reply<Option<String>>;

    fn pick_native_display_source(&self, window: bool) -> Reply<Option<String>> {
        let _ = window;
        Reply::err(EngineError::Unsupported("pick in macOS's share picker"))
    }

    fn read_clipboard_text(&self) -> Reply<String> {
        Reply::err(EngineError::Unsupported("read the clipboard"))
    }

    fn default_profile(&self) -> EngineResult<EngineProfileId>;
    fn load_profile(&self, directory_name: &str) -> Reply<EngineProfileId>;
    fn off_the_record_profile(&self, profile: EngineProfileId) -> Reply<EngineProfileId>;
    fn profile_info(&self, profile: EngineProfileId) -> EngineResult<ProfileInfo>;
    fn profile_command(
        &self,
        profile: EngineProfileId,
        command: ProfileCommand,
    ) -> EngineResult<()>;
    fn load_component_extension(
        &self,
        profile: EngineProfileId,
        path: &str,
    ) -> Reply<Option<String>>;
    fn sleep_idle_profile(
        &self,
        profile: EngineProfileId,
        hosted_tabs: &[EngineTabId],
    ) -> EngineResult<Option<String>>;
    fn hold_tabs_for_cli(&self, holds: &[CliHold]) -> EngineResult<CliHoldsKept>;
    fn unload_idle_profile(&self, profile: EngineProfileId) -> EngineResult<String>;
    fn fetch_icon(
        &self,
        profile: EngineProfileId,
        url: &str,
        max_bytes: usize,
    ) -> Reply<Option<Vec<u8>>>;
    fn clear_browsing_data(
        &self,
        profile: EngineProfileId,
        kinds: &[BrowsingDataKind],
        since_ms: Option<f64>,
    ) -> Reply<()>;
    fn clear_container(
        &self,
        profile: EngineProfileId,
        container: &str,
        kinds: &[BrowsingDataKind],
        since_ms: Option<f64>,
        origin: Option<&str>,
    ) -> Reply<()>;
    fn delete_container(&self, profile: EngineProfileId, container: &str) -> Reply<()>;

    fn create_window(&self, frame: Rect) -> EngineResult<EngineWindowId>;
    fn app_owns_windows(&self) -> bool {
        false
    }
    fn attach_app_window(
        &self,
        native: NativeWindowHandle,
        content: Option<Rect>,
    ) -> EngineResult<EngineWindowId> {
        let _ = (native, content);
        Err(EngineError::Unsupported(
            "attach app windows: this engine makes its own",
        ))
    }
    fn detach_app_window(&self, _window: EngineWindowId) {}
    fn app_window_closed(&self, _native: u64) {}
    fn presents_extension_windows(&self) -> bool;
    fn set_tab_slot(
        &self,
        _window: EngineWindowId,
        _tab: EngineTabId,
        _frame: Option<Rect>,
        _holes: &[PageHole],
    ) -> EngineResult<()> {
        Err(EngineError::Unsupported(
            "placing tabs in app-owned windows",
        ))
    }
    fn set_tab_slot_rounded(
        &self,
        window: EngineWindowId,
        tab: EngineTabId,
        frame: Option<Rect>,
        holes: &[PageHole],
        _radius: f64,
        _top_radius: f64,
    ) -> EngineResult<()> {
        self.set_tab_slot(window, tab, frame, holes)
    }
    fn window_info(&self, window: EngineWindowId) -> EngineResult<WindowInfo>;
    fn native_window_handle(&self, window: EngineWindowId) -> EngineResult<NativeWindow>;
    fn window_host_view(&self, window: EngineWindowId) -> EngineResult<NativeView>;
    fn window_command(&self, window: EngineWindowId, command: WindowCommand) -> EngineResult<()>;
    fn open_tab(&self, window: EngineWindowId, request: OpenTab) -> EngineResult<EngineTabId>;
    fn open_extension_view(
        &self,
        window: EngineWindowId,
        source: EngineTabId,
        url: &str,
        profile: EngineProfileId,
        kind: ExtensionViewKind,
    ) -> EngineResult<Option<EngineTabId>>;
    fn restore_tab(
        &self,
        window: EngineWindowId,
        state: Option<&str>,
        profile: EngineProfileId,
        foreground: bool,
        container: Option<&str>,
    ) -> EngineResult<Option<EngineTabId>>;
    fn duplicate_tab(
        &self,
        window: EngineWindowId,
        source: EngineTabId,
        profile: EngineProfileId,
        foreground: bool,
        container: Option<&str>,
    ) -> EngineResult<Option<EngineTabId>>;
    fn adopt_tab(&self, window: EngineWindowId, tab: EngineTabId) -> EngineResult<Adoption>;
    fn can_adopt_tab(&self, window: EngineWindowId, tab: EngineTabId) -> EngineResult<Adoption>;
    fn tabs_for_profile(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> EngineResult<Vec<EngineTabId>>;
    fn chrome_window_id(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
    ) -> EngineResult<i32>;
    fn execute_chrome_command(
        &self,
        window: EngineWindowId,
        command: i32,
        profile: EngineProfileId,
    ) -> EngineResult<bool>;

    fn tab_info(&self, tab: EngineTabId) -> EngineResult<TabInfo>;
    fn native_view_handle(&self, tab: EngineTabId) -> EngineResult<NativeView>;
    fn devtools_view_handle(&self, tab: EngineTabId) -> EngineResult<Option<NativeView>>;
    fn navigation_entries(&self, tab: EngineTabId) -> EngineResult<Vec<NavigationEntry>>;
    fn security_info(&self, tab: EngineTabId) -> EngineResult<SecurityInfo>;
    fn password_prompt(&self, tab: EngineTabId) -> EngineResult<Option<PasswordPrompt>>;
    fn autofill_prompt(&self, tab: EngineTabId) -> EngineResult<Option<AutofillPrompt>>;
    fn tab_command(&self, tab: EngineTabId, command: TabCommand) -> EngineResult<()>;
    fn tab_action(&self, tab: EngineTabId, action: TabAction) -> EngineResult<bool>;
    fn adopt_offer(&self, window: EngineWindowId, offer: &str) -> EngineResult<EngineTabId> {
        let _ = (window, offer);
        Err(EngineError::Unsupported("adopt engine tabs"))
    }
    fn refuse_offer(&self, offer: &str) -> EngineResult<()> {
        let _ = offer;
        Err(EngineError::Unsupported("refuse engine tabs"))
    }
    fn sleep_if_hidden(&self, tab: EngineTabId, seconds: f64) -> EngineResult<Vec<i32>>;
    fn sleep_if_unused(&self, tab: EngineTabId, seconds: f64) -> EngineResult<Vec<i32>>;
    fn wake_if_sleeping(&self, tab: EngineTabId) -> EngineResult<bool>;
    fn execute_extension_action(
        &self,
        tab: EngineTabId,
        extension_id: &str,
    ) -> EngineResult<String>;
    fn extension_action_states(
        &self,
        tab: EngineTabId,
        extension_ids: &[String],
    ) -> EngineResult<ExtensionActionStates>;
    fn side_panel_url(&self, tab: EngineTabId, extension_id: &str) -> EngineResult<Option<String>>;
    fn page_window_drag_document_current(&self, _tab: EngineTabId, _press: f64) -> bool {
        false
    }

    fn page_window_drag_hit(&self, _tab: EngineTabId, _press: f64, _code: &str) -> Reply<bool> {
        Reply::ok(false)
    }

    fn evaluate_js(&self, tab: EngineTabId, code: &str) -> Reply<Option<Value>>;
    fn ask_before_leaving(&self, tab: EngineTabId) -> Reply<bool>;
    fn choose_files_to_open(&self, window: Option<EngineWindowId>) -> Reply<Vec<PathBuf>> {
        let _ = window;
        Reply::err(EngineError::Unsupported("choose files on this platform"))
    }
    fn enter_pip(&self, tab: EngineTabId, click_time: f64) -> Reply<PipEntry>;
    fn cover_page(&self, tab: EngineTabId, keep_shape: bool) -> Reply<Option<u64>> {
        let _ = (tab, keep_shape);
        Reply::err(EngineError::Unsupported("cover pages on this platform"))
    }
    fn uncover_page(&self, tab: EngineTabId, cover: u64, fade: bool) -> EngineResult<()> {
        let _ = (tab, cover, fade);
        Err(EngineError::Unsupported("cover pages on this platform"))
    }
    fn capture_frame(&self, tab: EngineTabId) -> Reply<Option<CaptureFrame>> {
        let _ = tab;
        Reply::err(EngineError::Unsupported("capture pages on this platform"))
    }
    fn copy_capture(&self, frame: u64, area: CaptureArea) -> Reply<CapturedImage> {
        let _ = (frame, area);
        Reply::err(EngineError::Unsupported("capture pages on this platform"))
    }
    fn copy_capture_image(
        &self,
        png: Vec<u8>,
        points: (f64, f64),
        job: u64,
    ) -> Reply<CapturedImage> {
        let _ = (png, points, job);
        Reply::err(EngineError::Unsupported("capture pages on this platform"))
    }
    fn begin_capture_copy(&self, tab: EngineTabId, job: u64) -> bool {
        let _ = (tab, job);
        false
    }
    fn cancel_capture_copy(&self, job: u64) {
        let _ = job;
    }
    fn capture_copy_is_live(&self, job: u64) -> bool {
        let _ = job;
        false
    }
    fn release_capture(&self, frame: u64) {
        let _ = frame;
    }
    fn devtools_call(
        &self,
        tab: EngineTabId,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Reply<Value>;

    fn devtools_layout(&self, tab: EngineTabId, size: Size) -> EngineResult<DevToolsLayout>;

    fn call_service(&self, name: &str, profile_dir: &str, args_json: &str) -> Reply<Value>;

    fn call_service_raw(&self, name: &str, profile_dir: &str, args_json: &str) -> Reply<Vec<u8>>;

    fn call_service_secret(
        &self,
        name: &str,
        profile_dir: &str,
        args_json: Zeroizing<String>,
    ) -> Reply<SecretValue>;

    fn page_view(&self, view: &NativeView, query: PageViewQuery) -> EngineResult<bool>;
    fn page_frame(&self, view: &NativeView) -> EngineResult<PageFrame> {
        let _ = view;
        Ok(PageFrame::default())
    }
    fn set_scroll_observer(&self, enabled: bool) -> EngineResult<()>;

    fn services<'a>(&'a self, profile_dir: &'a str) -> Services<'a, Self>
    where
        Self: Sized,
    {
        Services::new(self, profile_dir)
    }

    fn chromium_version(&self) -> EngineResult<String> {
        Ok(self
            .query(EngineQuery::ChromiumVersion)?
            .as_str()
            .unwrap_or_default()
            .to_owned())
    }

    fn set_auto_pip(&self, enabled: bool) -> EngineResult<()> {
        self.global(GlobalCommand::SetAutoPictureInPicture { enabled })
    }

    fn set_pip_close_pauses_video(&self, pauses: bool) -> EngineResult<()> {
        self.global(GlobalCommand::SetPictureInPictureClosePausesVideo { pauses })
    }

    fn set_pip_glass(&self, glass: bool) -> EngineResult<()> {
        self.global(GlobalCommand::SetPictureInPictureGlass { glass })
    }

    fn set_video_upscaling(&self, enabled: bool) -> EngineResult<()> {
        self.global(GlobalCommand::SetVideoUpscaling { enabled })
    }

    fn set_pages_peeking_other_sites(&self, _pages: &[EngineTabId]) -> EngineResult<()> {
        Err(EngineError::Unsupported("peek links to other sites"))
    }

    fn set_link_keys(&self, _peek: &str, _split: &str) -> EngineResult<()> {
        Err(EngineError::Unsupported("set the link peek keys"))
    }

    fn resolve_permission(
        &self,
        request_id: &str,
        result: PermissionResult,
        remember: bool,
    ) -> EngineResult<()> {
        self.global(GlobalCommand::ResolvePermission {
            request_id: request_id.to_owned(),
            result,
            remember,
        })
    }

    fn resolve_extension_install(&self, request_id: &str, accepted: bool) -> EngineResult<()> {
        self.global(GlobalCommand::ResolveExtensionInstall {
            request_id: request_id.to_owned(),
            accepted,
        })
    }

    fn resolve_external_app(
        &self,
        request_id: &str,
        open: bool,
        remember: bool,
    ) -> EngineResult<()> {
        self.global(GlobalCommand::ResolveExternalApp {
            request_id: request_id.to_owned(),
            open,
            remember,
        })
    }

    fn select_device(&self, chooser_id: i32, index: i32) -> EngineResult<()> {
        self.global(GlobalCommand::SelectDevice { chooser_id, index })
    }

    fn start_casting(&self, dialog_id: i32, sink_id: &str, mode: i32) -> EngineResult<()> {
        self.global(GlobalCommand::StartCasting {
            dialog_id,
            sink_id: sink_id.to_owned(),
            mode,
        })
    }

    fn stop_casting(&self, dialog_id: i32, route_id: &str) -> EngineResult<()> {
        self.global(GlobalCommand::StopCasting {
            dialog_id,
            route_id: route_id.to_owned(),
        })
    }

    fn allow_desktop_capture(
        &self,
        source_id: &str,
        tab: EngineTabId,
        frame: Option<&str>,
        origin: Option<&str>,
        audio: Option<&str>,
    ) -> EngineResult<()> {
        self.global(GlobalCommand::AllowDesktopCapture {
            source_id: source_id.to_owned(),
            tab,
            frame: frame.map(str::to_owned),
            origin: origin.map(str::to_owned),
            audio: audio.map(str::to_owned),
        })
    }

    fn ask_before_terminating(&self) -> EngineResult<()> {
        self.global(GlobalCommand::AskBeforeTerminating)
    }

    fn answer_terminate(&self, quit: bool) -> EngineResult<()> {
        self.answer_terminate_attempt(quit, None)
    }

    fn answer_terminate_attempt(&self, quit: bool, attempt: Option<&str>) -> EngineResult<()> {
        self.global(GlobalCommand::AnswerTerminate {
            quit,
            attempt: attempt.map(str::to_owned),
        })
    }

    fn resolve_close_with_downloads(&self, request: u64, close_anyway: bool) -> EngineResult<()> {
        self.global(GlobalCommand::ResolveCloseWithDownloads {
            request,
            close_anyway,
        })
    }

    fn release_profile(&self, profile: EngineProfileId) -> EngineResult<()> {
        self.profile_command(profile, ProfileCommand::Release)
    }

    fn set_profile_flag(
        &self,
        profile: EngineProfileId,
        flag: ProfileFlag,
        on: bool,
    ) -> EngineResult<()> {
        self.profile_command(profile, ProfileCommand::SetFlag { flag, on })
    }

    fn set_active_profile(
        &self,
        window: EngineWindowId,
        profile: Option<EngineProfileId>,
    ) -> EngineResult<()> {
        self.window_command(window, WindowCommand::SetActiveProfile { profile })
    }

    fn activate_tab(&self, window: EngineWindowId, tab: EngineTabId) -> EngineResult<()> {
        self.window_command(window, WindowCommand::ActivateTab { tab })
    }

    fn place_tab(
        &self,
        window: EngineWindowId,
        tab: EngineTabId,
        index: i32,
        pinned: bool,
    ) -> EngineResult<()> {
        self.window_command(window, WindowCommand::PlaceTab { tab, index, pinned })
    }

    fn show_inactive(&self, window: EngineWindowId) -> EngineResult<()> {
        self.window_command(window, WindowCommand::ShowInactive)
    }

    fn set_acted_fullscreen(&self, window: EngineWindowId, on: bool) -> EngineResult<()> {
        self.window_command(window, WindowCommand::SetActedFullScreen { on })
    }

    fn close_window(&self, window: EngineWindowId) -> EngineResult<()> {
        self.window_command(window, WindowCommand::Close)
    }

    fn load_url(&self, tab: EngineTabId, url: &str, user_initiated: bool) -> EngineResult<()> {
        self.tab_command(
            tab,
            TabCommand::LoadUrl {
                url: url.to_owned(),
                user_initiated,
            },
        )
    }

    fn go_back(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::GoBack)
    }

    fn go_forward(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::GoForward)
    }

    fn reload(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::Reload)
    }

    fn reload_ignoring_cache(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::ReloadIgnoringCache)
    }

    fn stop(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::Stop)
    }

    fn go_to_offset(&self, tab: EngineTabId, offset: i32) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::GoToOffset { offset })
    }

    fn focus(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::Focus)
    }

    fn close(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::Close)
    }

    fn close_now(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::CloseNow)
    }

    fn find(&self, tab: EngineTabId, text: &str, forward: bool) -> EngineResult<()> {
        self.tab_command(
            tab,
            TabCommand::Find {
                text: text.to_owned(),
                forward,
            },
        )
    }

    fn stop_finding(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::StopFinding)
    }

    fn set_muted(&self, tab: EngineTabId, muted: bool) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::SetMuted { muted })
    }

    fn set_zoom(&self, tab: EngineTabId, factor: f64) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::SetZoom { factor })
    }

    fn zoom_step(&self, tab: EngineTabId, direction: i32) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::ZoomStep { direction })
    }

    fn discard(&self, tab: EngineTabId) -> EngineResult<bool> {
        self.tab_action(tab, TabAction::Discard)
    }

    fn show_devtools(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::ShowDevTools)
    }

    fn show_devtools_panel(&self, tab: EngineTabId, panel: &str) -> EngineResult<()> {
        self.tab_command(
            tab,
            TabCommand::ShowDevToolsPanel {
                panel: panel.to_owned(),
            },
        )
    }

    fn close_devtools(&self, tab: EngineTabId) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::CloseDevTools)
    }

    fn call_page(&self, tab: EngineTabId, kind: &str, json: &str) -> EngineResult<()> {
        self.tab_command(
            tab,
            TabCommand::CallPage {
                kind: kind.to_owned(),
                json: json.to_owned(),
            },
        )
    }

    fn call_frame(
        &self,
        tab: EngineTabId,
        frame: &str,
        kind: &str,
        json: &str,
    ) -> EngineResult<()> {
        self.tab_command(
            tab,
            TabCommand::CallFrame {
                frame: frame.to_owned(),
                kind: kind.to_owned(),
                json: json.to_owned(),
            },
        )
    }

    fn show_cast_dialog(&self, tab: EngineTabId) -> EngineResult<bool> {
        self.tab_action(tab, TabAction::ShowCastDialog)
    }

    fn share_tab_instead(&self, target: EngineTabId, capturer: EngineTabId) -> EngineResult<bool> {
        self.tab_action(target, TabAction::ShareThisTabInsteadFor { capturer })
    }

    fn resolve_password_prompt(
        &self,
        tab: EngineTabId,
        action: PasswordPromptAction,
        username: Option<&str>,
        password: Option<&str>,
    ) -> EngineResult<()>;

    fn resolve_shown_password_prompt(
        &self,
        tab: EngineTabId,
        _shown: &PasswordPrompt,
        action: PasswordPromptAction,
        username: Option<&str>,
        password: Option<&str>,
    ) -> EngineResult<()> {
        self.resolve_password_prompt(tab, action, username, password)
    }

    fn resolve_autofill_prompt(
        &self,
        tab: EngineTabId,
        prompt_id: i64,
        action: AutofillPromptAction,
    ) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::ResolveAutofillPrompt { prompt_id, action })
    }

    fn open_blocked_popup(
        &self,
        tab: EngineTabId,
        popup_id: &str,
        always: bool,
    ) -> EngineResult<()> {
        self.tab_command(
            tab,
            TabCommand::OpenBlockedPopup {
                popup_id: popup_id.to_owned(),
                always,
            },
        )
    }

    fn note_shown(&self, tab: EngineTabId, shown: bool) -> EngineResult<()> {
        self.tab_command(tab, TabCommand::NoteShown { shown })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_version_is_the_workspace_version() {
        assert_eq!(engine_version(), env!("CARGO_PKG_VERSION"));
        assert!(!engine_version().is_empty());
    }

    #[test]
    fn the_trait_is_object_safe() {
        let engine: std::rc::Rc<dyn BrowserEngine> = std::rc::Rc::new(MockBrowserEngine::new());
        assert_eq!(engine.backend(), EngineBackend::Mock);
        let services = Services::new(engine.as_ref(), "");
        assert_eq!(services.profile_dir(), "");
    }
}
