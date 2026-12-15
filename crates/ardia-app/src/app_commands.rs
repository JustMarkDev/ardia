mod devtools;

use ardia_engine::TabAction;
use ardia_state::commands::Command;
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use ardia_ui::window::command_home::{CommandHome, home};
use ardia_ui::{DevToolsPanel, UtilityWindowKind};

use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::menu_bridge::{CommandOutcome, focused_window};
use crate::webkit::page_file::InspectorPanel;

pub const IDC_DEV_TOOLS_CONSOLE: i32 = 40005;
pub const IDC_DEV_TOOLS_INSPECT: i32 = 40023;
pub const NO_FREEZE_RECORDS: &str = "Freeze records aren't kept on this platform.";
pub const REPOSITORY: &str = "https://github.com/ardia-browser/ardia";
pub const ABOUT_NOTICE: &str = "© 2026 Mantra Patel. Ardia is free software under the GNU General Public License v3, with ABSOLUTELY NO WARRANTY. Its source is at the link below. It's built on Chromium and uBlock Origin, each under its own license.";

pub const JUMP_TO_SELECTION_SCRIPT: &str = r#"(() => {
  const focused = () => {
    let el = document.activeElement;
    for (;;) {
      if (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
      else if (el && el.tagName === "IFRAME") {
        try { el = el.contentDocument.activeElement; } catch (e) { return el; }
      } else return el;
    }
  };
  const isTextField = (el) => !!el && !el.readOnly && !el.disabled &&
    (el.tagName === "TEXTAREA" || (el.tagName === "INPUT" && /^(text|search|url|email|tel|)$/i.test(el.getAttribute("type") || "")));
  const el = focused();
  if (isTextField(el)) {
    const [start, end] = [el.selectionStart, el.selectionEnd];
    el.scrollIntoView({ block: "center", inline: "nearest" });
    el.setSelectionRange(end, end);
    el.setSelectionRange(start, end);
    if (el.tagName === "TEXTAREA") {
      const style = getComputedStyle(el);
      const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.2;
      const line = el.value.slice(0, start).split("\n").length - 1;
      el.scrollTop = Math.max(0, line * lineHeight - el.clientHeight / 2);
    }
    return post("result", "true");
  }
  const win = el ? el.ownerDocument.defaultView : window;
  const sel = win.getSelection();
  if (!sel || !sel.rangeCount || (sel.isCollapsed && !(el && el.isContentEditable))) return post("result", "false");
  const range = sel.getRangeAt(0);
  const node = range.startContainer.nodeType === 1 ? range.startContainer : range.startContainer.parentElement;
  node.scrollIntoView({ block: "center", inline: "nearest" });
  const r = range.getBoundingClientRect();
  if (r.height && (r.top < 0 || r.bottom > win.innerHeight)) win.scrollBy(0, r.top + r.height / 2 - win.innerHeight / 2);
  post("result", "true");
})()"#;

pub fn display_version(version: &str) -> String {
    match version.rsplit_once("-nightly.") {
        Some((base, number))
            if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) =>
        {
            format!("{base} Nightly {number}")
        }
        _ => version.to_owned(),
    }
}

pub fn about_links(version: &str) -> [(&'static str, String); 3] {
    [
        ("Source code", format!("{REPOSITORY}/tree/v{version}")),
        ("License", format!("{REPOSITORY}/blob/v{version}/LICENSE")),
        ("Credits", format!("{REPOSITORY}/blob/v{version}/NOTICE")),
    ]
}

pub const RELEASE_NOTES_KEY: &str = "ACReleaseNotesURL";
pub const VIDEO_TOUR_KEY: &str = "ACVideoTourURL";

pub fn video_tour_url_of(raw: Option<&str>) -> Option<String> {
    let url = raw?.trim();
    let lower = url.to_ascii_lowercase();
    let scheme_ends = lower.find("://")?;
    (lower[..scheme_ends].starts_with("http") && url.len() > scheme_ends + 3)
        .then(|| url.to_owned())
}

pub fn video_tour_url() -> Option<String> {
    static URL: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    URL.get_or_init(|| video_tour_url_of(info_string(VIDEO_TOUR_KEY).as_deref()))
        .clone()
}

#[cfg(target_os = "macos")]
fn info_string(key: &str) -> Option<String> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let bundle = bundle?;
    let key = NSString::from_str(key);
    let value: Option<Retained<AnyObject>> =
        unsafe { msg_send![&*bundle, objectForInfoDictionaryKey: &*key] };
    let value = value?;
    let is_string: bool = unsafe { msg_send![&*value, isKindOfClass: class!(NSString)] };
    if !is_string {
        return None;
    }
    let text: Retained<NSString> = unsafe { Retained::cast_unchecked(value) };
    Some(text.to_string())
}

#[cfg(not(target_os = "macos"))]
fn info_string(_key: &str) -> Option<String> {
    None
}

pub fn configured_release_notes_page() -> Option<String> {
    info_string(RELEASE_NOTES_KEY)
}

pub fn release_notes_url(page: &str, version: &str) -> Option<String> {
    let mut parsed = url::Url::parse(page.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none_or(str::is_empty) {
        return None;
    }
    if !version.is_empty() {
        if version.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return None;
        }
        parsed.set_fragment(Some(version));
    }
    Some(parsed.into())
}

pub fn configured_release_notes_url(
    configured_page: Option<&str>,
    version: &str,
) -> Option<String> {
    configured_page
        .and_then(|page| release_notes_url(page, version))
        .or_else(|| release_notes_url(crate::menu_bridge::RELEASE_NOTES_URL, version))
}

pub fn should_open_release_notes_after_update(
    updated: bool,
    first_run: bool,
    dev_build: bool,
    isolated_instance: bool,
    force_release_notes: bool,
) -> bool {
    if !updated || first_run {
        return false;
    }
    force_release_notes || (!dev_build && !isolated_instance)
}

fn main_window_for_release_notes(state: &ardia_state::BrowserState) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter().rev())
        .find(|id| {
            state
                .window(id.as_str())
                .is_some_and(|w| w.kind == WindowKind::Main)
        })
        .cloned()
}

fn window_matches_profile(
    state: &ardia_state::BrowserState,
    window: &WindowId,
    profile: &ardia_state::ProfileId,
) -> bool {
    state
        .window(window.as_str())
        .is_some_and(|w| w.kind == WindowKind::Main && &w.profile_id == profile)
}

fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn email_page_link(title: Option<&str>, url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https:") || lower.starts_with("http:")) {
        return None;
    }
    let clean = ardia_state::omnibox::url::clean_url(url);
    let subject = crate::context_menu_share::clean_link_title(title, url)
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| clean.clone());
    Some(format!(
        "mailto:?subject={}&body={}",
        encode_component(&subject),
        encode_component(&clean)
    ))
}

pub fn show_web_inspector(tab: &TabId, panel: InspectorPanel) -> Result<(), String> {
    crate::webkit::page_file::show_inspector(tab, panel)
        .then_some(())
        .ok_or_else(|| "Web Inspector isn't available for this page".into())
}

pub fn chrome_command_for_panel(panel: DevToolsPanel) -> i32 {
    match panel {
        DevToolsPanel::Console => IDC_DEV_TOOLS_CONSOLE,
        DevToolsPanel::Inspect => IDC_DEV_TOOLS_INSPECT,
    }
}

fn joined(command: &str, arg: Option<&str>) -> String {
    match arg {
        Some(arg) => format!("{command}:{arg}"),
        None => command.to_owned(),
    }
}

pub fn leaves_webkit_full_screen(command: Command) -> bool {
    use Command::*;
    matches!(
        command,
        NewTab
            | NewWindow
            | NewIncognitoWindow
            | NewLittleArdia
            | ReopenClosedTab
            | FocusCommandBar
            | CloseTab
            | CloseAllTabs
            | CloseDuplicateTabs
            | CloseTabGroup
            | CloseWindow
            | NextTab
            | PreviousTab
            | SelectTab
            | SelectLastTab
            | DuplicateTab
            | RenameTab
            | ChangeTabIcon
            | TabSwitcher
            | SearchTabs
            | NewTabInGroup
            | ToggleSidebar
            | ToggleFullScreen
            | OpenSplitPane
            | OpenSplitPaneBelow
            | FocusNextPane
            | FocusPreviousPane
            | FindInPage
            | FindNext
            | FindPrevious
            | FindAndReplace
            | DevTools
            | ToggleDevTools
            | JavaScriptConsole
            | InspectElements
            | ViewSource
            | OpenSettings
            | ImportBrowserData
            | ShowHistory
            | ClearBrowsingData
            | ManageBookmarks
            | Downloads
            | KeyboardShortcuts
            | ShowOnboarding
            | ToolTour
            | ManageExtensions
            | ManagePlugins
            | Autofill
            | ReportProblem
            | SwitchProfile
            | NextProfile
            | PreviousProfile
            | NewProfile
            | OpenProfileMenu
            | Minimize
            | Print
            | PrintWithSystemDialog
            | SavePage
            | OpenFile
    )
}

pub fn defers_until_webkit_full_screen_exits(command: Command) -> bool {
    use Command::*;
    matches!(
        command,
        NewWindow
            | NewIncognitoWindow
            | NewLittleArdia
            | CloseWindow
            | OpenSettings
            | ImportBrowserData
            | KeyboardShortcuts
            | ShowOnboarding
            | ManageExtensions
            | ManagePlugins
            | Autofill
            | Minimize
            | Print
            | PrintWithSystemDialog
            | SavePage
            | OpenFile
    )
}

pub fn deferred_fullscreen_deadline_fires(any_still_in_fullscreen: bool) -> bool {
    !any_still_in_fullscreen
}

pub fn is_settings_menu_command(command: &str, arg: Option<&str>) -> bool {
    arg.is_none()
        && matches!(
            command,
            "findInPage"
                | "focusCommandBar"
                | "searchTabs"
                | "closeTab"
                | "closeWindow"
                | "std:closeWindow:"
        )
}

impl AppCoordinator {
    pub fn run_menu_command(
        &self,
        command: &str,
        arg: Option<&str>,
    ) -> Result<CommandOutcome, String> {
        if is_settings_menu_command(command, arg) && self.settings_is_key() {
            if command == Command::FindInPage.id() {
                ardia_telemetry::counts::count("menu_find_in_settings");
            }
            self.effect(ShellEffect::UtilityCommand {
                kind: UtilityWindowKind::Settings,
                command: command.to_owned(),
            });
            return Ok(CommandOutcome::Ran);
        }
        if let Some(field) =
            crate::menu_marks::menu_list_field(&self.store().snapshot(), command, arg)
        {
            ardia_telemetry::counts::count(field);
        }
        let full_id = joined(command, arg);
        let parsed = Command::parse_id(&full_id).map(|(cmd, _)| cmd);
        match self.window_for_menu(&full_id) {
            Some(window) => {
                if let Some(cmd) = parsed
                    && leaves_webkit_full_screen(cmd)
                {
                    let exited_tabs = self.leave_webkit_full_screen_in(&window);
                    if !exited_tabs.is_empty() {
                        ardia_telemetry::counts::count("webkit_fullscreen_exited_for_command");
                        if cmd == Command::ToggleFullScreen {
                            self.effect(ShellEffect::FocusWindow { window });
                            return Ok(CommandOutcome::Ran);
                        }
                        if defers_until_webkit_full_screen_exits(cmd) {
                            ardia_telemetry::counts::count("menu_commands_run_in_window");
                            self.run_after_webkit_full_screen_exits(
                                window,
                                exited_tabs,
                                command.to_owned(),
                                arg.map(str::to_owned),
                            );
                            return Ok(CommandOutcome::ForUi);
                        }
                        self.effect(ShellEffect::FocusWindow {
                            window: window.clone(),
                        });
                    }
                }
                ardia_telemetry::counts::count("menu_commands_run_in_window");
                self.for_ui(Some(window), command, arg)
            }
            None => self.run_command(command, arg),
        }
    }

    fn leave_webkit_full_screen_in(&self, window_id: &WindowId) -> Vec<TabId> {
        let state = self.store().snapshot();
        let Some(window) = state.window(window_id.as_str()) else {
            return Vec::new();
        };
        let mut exited = Vec::new();
        for tab in crate::reconcile::shown_tabs(&state, window) {
            if crate::webkit::page::exit_fullscreen(&tab) {
                exited.push(tab);
            }
        }
        exited
    }

    fn run_after_webkit_full_screen_exits(
        &self,
        window: WindowId,
        tabs: Vec<TabId>,
        command: String,
        arg: Option<String>,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Weak};

        type Pending = Arc<
            parking_lot::Mutex<Option<(Weak<AppCoordinator>, WindowId, String, Option<String>)>>,
        >;

        let pending: Pending = Arc::new(parking_lot::Mutex::new(Some((
            self.weak(),
            window,
            command,
            arg,
        ))));
        let watched_tabs = Arc::new(tabs);
        let fire = {
            let watched_tabs = watched_tabs.clone();
            move |pending: &Pending| {
                let Some((weak, window, command, arg)) = pending.lock().take() else {
                    return;
                };
                if let Some(coordinator) = weak.upgrade() {
                    let check_tabs = watched_tabs.clone();
                    crate::webkit::services::later(
                        &coordinator,
                        std::time::Duration::ZERO,
                        move |coordinator| {
                            if !check_tabs.iter().any(crate::webkit::page::is_in_fullscreen)
                                && coordinator
                                    .store()
                                    .snapshot()
                                    .window(window.as_str())
                                    .is_some()
                            {
                                let _ = coordinator.for_ui(Some(window), &command, arg.as_deref());
                            }
                        },
                    );
                }
            }
        };
        let remaining = Arc::new(AtomicUsize::new(0));
        for tab in watched_tabs.iter() {
            remaining.fetch_add(1, Ordering::AcqRel);
            let pending_cb = pending.clone();
            let remaining_cb = remaining.clone();
            let fire_cb = fire.clone();
            let registered = crate::webkit::page::when_fullscreen_exits(tab, move || {
                if remaining_cb.fetch_sub(1, Ordering::AcqRel) == 1 {
                    fire_cb(&pending_cb);
                }
            });
            if !registered {
                remaining.fetch_sub(1, Ordering::AcqRel);
            }
        }
        if remaining.load(Ordering::Acquire) == 0 {
            fire(&pending);
            return;
        }
        let deadline_tabs = watched_tabs;
        crate::webkit::services::later(
            self,
            std::time::Duration::from_millis(1500),
            move |coordinator| {
                let still_full_screen: Vec<TabId> = deadline_tabs
                    .iter()
                    .filter(|tab| crate::webkit::page::is_in_fullscreen(tab))
                    .cloned()
                    .collect();
                if deferred_fullscreen_deadline_fires(!still_full_screen.is_empty()) {
                    fire(&pending);
                    return;
                }
                if pending.lock().is_none() {
                    return;
                }
                for tab in &still_full_screen {
                    let _ = crate::webkit::page::exit_fullscreen(tab);
                }
                crate::webkit::services::later(
                    coordinator,
                    std::time::Duration::from_millis(1500),
                    move |_| {
                        let still_full_screen = deadline_tabs
                            .iter()
                            .any(crate::webkit::page::is_in_fullscreen);
                        if deferred_fullscreen_deadline_fires(still_full_screen) {
                            fire(&pending);
                        } else {
                            let _ = pending.lock().take();
                        }
                    },
                );
            },
        );
    }

    fn window_for_menu(&self, id: &str) -> Option<WindowId> {
        let (command, _) = Command::parse_id(id)?;
        if home(command) != CommandHome::Window {
            return None;
        }
        let state = self.store().snapshot();
        let window = focused_window(&state)?;
        let runs_in_view = match state.window(window.as_str())?.kind {
            WindowKind::Main | WindowKind::Incognito => true,
            WindowKind::LittleArdia => command == Command::CopyUrl,
            _ => false,
        };
        (runs_in_view && self.gpui_window(&window).is_some()).then_some(window)
    }

    pub fn show_devtools_for(&self, tab: &TabId, panel: DevToolsPanel) -> Result<(), String> {
        self.bridge.lock().runtime_mut(tab).engine.devtools_tool = None;
        if self.runs_in_webkit(tab) {
            let panel = match panel {
                DevToolsPanel::Console => InspectorPanel::Console,
                DevToolsPanel::Inspect => InspectorPanel::Inspect,
            };
            return show_web_inspector(tab, panel);
        }
        let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(tab)) else {
            return Err("the page isn't open in the engine".into());
        };
        ardia_telemetry::counts::count(match panel {
            DevToolsPanel::Console => "devtools_console_opens",
            DevToolsPanel::Inspect => "devtools_inspect_opens",
        });
        let ran = engine
            .tab_action(
                engine_tab,
                TabAction::ExecuteChromeCommand {
                    command: chrome_command_for_panel(panel),
                },
            )
            .unwrap_or(false);
        if ran {
            return Ok(());
        }
        let name = match panel {
            DevToolsPanel::Console => "console",
            DevToolsPanel::Inspect => "elements",
        };
        engine
            .show_devtools_panel(engine_tab, name)
            .map_err(|e| e.to_string())
    }

    pub fn jump_to_selection_in(&self, tab: &TabId) {
        let ran = self.evaluate_page(tab, JUMP_TO_SELECTION_SCRIPT);
        self.spawn(async move {
            if ran.await.is_none() {
                log::debug!("jump to selection got no answer from the page");
            }
        });
    }

    pub(crate) fn email_page_location(&self, tab: &TabId) -> Result<CommandOutcome, String> {
        let state = self.store().snapshot();
        let page = state.tab(tab.as_str()).ok_or("there's no tab")?;
        let title = page
            .custom_title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&page.title);
        let Some(link) = email_page_link(Some(title), &page.url) else {
            return Ok(CommandOutcome::Ran);
        };
        ardia_telemetry::counts::count("page_links_emailed");
        open_external(&link, self.config().background);
        Ok(CommandOutcome::Ran)
    }

    pub(crate) fn release_notes_url_for_app(&self) -> Option<String> {
        let page = self
            .config()
            .release_notes_page
            .clone()
            .or_else(configured_release_notes_page);
        let version = self
            .config()
            .app_version
            .clone()
            .unwrap_or_else(crate::cli::current_app_version);
        configured_release_notes_url(page.as_deref(), &version)
    }

    pub(crate) fn open_release_notes(
        &self,
        window: Option<WindowId>,
    ) -> Result<CommandOutcome, String> {
        let url = self
            .release_notes_url_for_app()
            .ok_or("release notes aren't set for this build")?;
        ardia_telemetry::counts::count("release_notes_opens_from_menu");
        self.open_in_tab_of(window, &url)?;
        Ok(CommandOutcome::Ran)
    }

    fn save_release_notes_in_background(
        &self,
        plan: ardia_state::ntp_extras::InspectedReleaseNotes,
    ) {
        let (true, Some(dir)) = (plan.needs_save, self.config().data_dir.clone()) else {
            return;
        };
        let carried = crate::counted::carried();
        let saving = std::thread::Builder::new()
            .name("ardia-release-notes-save".into())
            .spawn(move || {
                let _counting = carried.enter();
                crate::ntp_extras::save_release_notes_for_launch(&dir, &plan.doc);
            });
        match saving {
            Err(problem) => log::warn!("couldn't save the release-notes marker: {problem}"),
            Ok(saving) if cfg!(test) => {
                let _ = saving.join();
            }
            Ok(_) => {}
        }
    }

    pub fn receive_release_notes_launch(
        &self,
        plan: ardia_state::ntp_extras::InspectedReleaseNotes,
    ) {
        if self.is_started() {
            self.handle_release_notes_launch(plan);
        } else {
            self.note_release_notes_launch(plan);
        }
    }

    pub(crate) fn schedule_release_notes_after_update(&self) {
        let Some(plan) = self.take_release_notes_launch() else {
            return;
        };
        plan.run(|plan| self.handle_release_notes_launch(plan));
    }

    fn handle_release_notes_launch(&self, plan: ardia_state::ntp_extras::InspectedReleaseNotes) {
        if self.is_shutting_down() {
            return;
        }
        let config = self.config();
        let isolated = config.scratch || config.background;
        if !should_open_release_notes_after_update(
            true,
            false,
            config.dev_build,
            isolated,
            config.force_release_notes,
        ) {
            return;
        }
        if !plan.updated {
            self.save_release_notes_in_background(plan);
            return;
        }
        if config.onboarding {
            ardia_telemetry::counts::count("release_notes_held_for_first_run");
            self.save_release_notes_in_background(plan);
            return;
        }
        self.after_first_windows(move |coordinator| {
            coordinator.open_release_notes_after_update(plan);
        });
    }

    pub(crate) fn open_release_notes_after_update(
        &self,
        plan: ardia_state::ntp_extras::InspectedReleaseNotes,
    ) {
        if self.is_shutting_down() {
            return;
        }
        let state = self.store().snapshot();
        let Some(window) = main_window_for_release_notes(&state) else {
            return;
        };
        let Some(profile) = state.window(window.as_str()).map(|w| w.profile_id.clone()) else {
            return;
        };
        let Some(url) = self.release_notes_url_for_app() else {
            return;
        };
        drop(state);
        let carried = crate::counted::carried();
        let ask = crate::control_decide::OpeningAsk {
            url: url.clone(),
            via: "newTab",
            window: Some(window.clone()),
            tab: None,
            profile: Some(profile.clone()),
        };
        self.decide_opening_then(ask, move |coordinator, verdict| {
            let _counting = carried.enter();
            let final_url = match verdict {
                Some(crate::control_decide::Opening::Cancel) => return,
                Some(crate::control_decide::Opening::Url(target)) => target,
                None => url,
            };
            coordinator.finish_open_release_notes_after_update(window, profile, final_url, plan);
        });
    }

    fn finish_open_release_notes_after_update(
        &self,
        window: WindowId,
        profile: ardia_state::ProfileId,
        url: String,
        plan: ardia_state::ntp_extras::InspectedReleaseNotes,
    ) {
        let opened = !self.is_shutting_down()
            && window_matches_profile(&self.store().snapshot(), &window, &profile)
            && crate::control_decide::passing_gate(|| {
                self.dispatch_action(ardia_state::Action::NewTab {
                    window,
                    tab: ardia_state::NewTab {
                        url: Some(url),
                        profile: Some(profile),
                        ..ardia_state::NewTab::default()
                    },
                })
            })
            .is_ok_and(|out| out.tab.is_some());
        if opened {
            ardia_telemetry::counts::count("release_notes_opens_after_update");
            self.save_release_notes_in_background(plan);
        }
    }

    pub(crate) fn open_video_tour(
        &self,
        window: Option<WindowId>,
    ) -> Result<CommandOutcome, String> {
        let url = video_tour_url().ok_or("there's no video tour for this build")?;
        self.open_in_tab_of(window, &url)?;
        Ok(CommandOutcome::Ran)
    }

    pub(crate) fn toggle_keep_on_top(
        &self,
        window: Option<WindowId>,
    ) -> Result<CommandOutcome, String> {
        let window = window.ok_or("there's no window to keep on top")?;
        ardia_telemetry::counts::count("keep_on_top_toggles");
        self.effect(ShellEffect::ToggleKeepOnTop { window });
        Ok(CommandOutcome::Ran)
    }

    pub(crate) fn arrange_windows(&self, effect: ShellEffect) -> Result<CommandOutcome, String> {
        ardia_telemetry::counts::count(match effect {
            ShellEffect::MinimizeAll => "windows_minimized_all",
            _ => "windows_arranged_in_front",
        });
        self.effect(effect);
        Ok(CommandOutcome::Ran)
    }

    pub(crate) fn show_about(&self) -> Result<CommandOutcome, String> {
        ardia_telemetry::counts::count("about_panel_opens");
        self.effect(ShellEffect::ShowAbout);
        Ok(CommandOutcome::Ran)
    }
}

#[cfg(target_os = "macos")]
fn open_external(url: &str, background: bool) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSString, NSURL};
    if background {
        log::info!("an external link wasn't opened in background mode");
        return;
    }
    let Some(target) = NSURL::URLWithString(&NSString::from_str(url)) else {
        return;
    };
    unsafe {
        let workspace: *mut AnyObject = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        let _: bool = msg_send![workspace, openURL: &*target];
    }
}

#[cfg(not(target_os = "macos"))]
fn open_external(url: &str, background: bool) {
    let _ = (url, background);
    log::info!("external links open only on macOS here");
}

pub fn arrange_in_front(cx: &mut gpui::App) {
    #[cfg(target_os = "macos")]
    unsafe {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let none: *mut AnyObject = std::ptr::null_mut();
        let _: () = msg_send![app, arrangeInFront: none];
        let _ = cx;
    }
    #[cfg(not(target_os = "macos"))]
    for handle in cx.windows() {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
}

pub fn show_about_panel(background: bool) {
    #[cfg(target_os = "macos")]
    if !background {
        native::show_about();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = background;
}

#[cfg(target_os = "macos")]
pub mod native {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::{NSAttributedString, NSMutableAttributedString, NSString};

    pub const NORMAL_LEVEL: isize = 0;
    pub const FLOATING_LEVEL: isize = 3;

    fn ns_window_of(window: &mut gpui::Window) -> Option<Retained<AnyObject>> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        unsafe {
            let ns_window: *mut AnyObject = msg_send![view, window];
            Retained::retain(ns_window)
        }
    }

    pub fn toggle_keep_on_top(window: &mut gpui::Window) -> Option<bool> {
        let ns = ns_window_of(window)?;
        let level: isize = unsafe { msg_send![&*ns, level] };
        let on = level != FLOATING_LEVEL;
        let next = if on { FLOATING_LEVEL } else { NORMAL_LEVEL };
        let _: () = unsafe { msg_send![&*ns, setLevel: next] };
        Some(on)
    }

    pub fn check_command(bar: &mut ardia_engine::macos::menu::MenuBar, id: &str, on: bool) {
        use ardia_engine::macos::menu::MenuItem;
        fn walk(items: &mut [MenuItem], id: &str, on: bool) {
            for item in items {
                match item {
                    MenuItem::Command(command) if command.command == id => command.checked = on,
                    MenuItem::Submenu(menu) => walk(&mut menu.items, id, on),
                    _ => {}
                }
            }
        }
        for menu in &mut bar.menus {
            walk(&mut menu.items, id, on);
        }
    }

    fn ns(text: &str) -> Retained<NSString> {
        NSString::from_str(text)
    }

    pub fn about_credits(version: &str) -> Option<Retained<NSMutableAttributedString>> {
        use objc2::AnyThread;
        use objc2_app_kit::NSTextAlignment;
        unsafe {
            let small: f64 = msg_send![objc2::class!(NSFont), smallSystemFontSize];
            let font: *mut AnyObject = msg_send![objc2::class!(NSFont), systemFontOfSize: small];
            let color: *mut AnyObject = msg_send![objc2::class!(NSColor), secondaryLabelColor];
            let centered: Retained<AnyObject> =
                msg_send![objc2::class!(NSMutableParagraphStyle), new];
            let _: () = msg_send![&*centered, setAlignment: NSTextAlignment::Center];
            let plain: Retained<AnyObject> = msg_send![objc2::class!(NSMutableDictionary), new];
            let _: () = msg_send![&*plain, setObject: font, forKey: &*ns("NSFont")];
            let _: () = msg_send![&*plain, setObject: color, forKey: &*ns("NSColor")];
            let _: () = msg_send![&*plain, setObject: &*centered, forKey: &*ns("NSParagraphStyle")];
            let opening = ns(&format!("{}\n\n", super::ABOUT_NOTICE));
            let credits: Option<Retained<NSMutableAttributedString>> = msg_send![
                NSMutableAttributedString::alloc(),
                initWithString: &*opening,
                attributes: &*plain
            ];
            let credits = credits?;
            let append = |text: &str, attributes: &AnyObject| {
                let part: Option<Retained<NSAttributedString>> = msg_send![
                    NSAttributedString::alloc(),
                    initWithString: &*ns(text),
                    attributes: attributes
                ];
                if let Some(part) = part {
                    credits.appendAttributedString(&part);
                }
            };
            for (index, (title, url)) in super::about_links(version).iter().enumerate() {
                if index > 0 {
                    append("  ·  ", &plain);
                }
                let linked: Retained<AnyObject> = msg_send![&*plain, mutableCopy];
                let _: () = msg_send![&*linked, setObject: &*ns(url), forKey: &*ns("NSLink")];
                append(title, &linked);
            }
            Some(credits)
        }
    }

    pub fn show_about() {
        let version = crate::cli::current_app_version();
        let Some(credits) = about_credits(&version) else {
            return;
        };
        unsafe {
            let options: Retained<AnyObject> = msg_send![objc2::class!(NSMutableDictionary), new];
            let shown = ns(&super::display_version(&version));
            let _: () =
                msg_send![&*options, setObject: &*shown, forKey: &*ns("ApplicationVersion")];
            let _: () = msg_send![&*options, setObject: &*credits, forKey: &*ns("Credits")];
            let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, orderFrontStandardAboutPanelWithOptions: &*options];
        }
    }

    #[cfg(test)]
    mod tests {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use objc2_app_kit::NSTextAlignment;

        #[test]
        fn every_line_of_the_about_credits_is_centered_on_this_architecture() {
            let credits = super::about_credits("0.9.0").expect("credits");
            let text = super::ns("NSParagraphStyle");
            let length = credits.length();
            assert!(length > 0);
            let mut at = 0;
            while at < length {
                let mut range = objc2_foundation::NSRange::new(0, 0);
                let style: *mut AnyObject = unsafe {
                    msg_send![&*credits, attribute: &*text, atIndex: at, effectiveRange: &mut range]
                };
                assert!(!style.is_null(), "character {at} has no paragraph style");
                let alignment: NSTextAlignment = unsafe { msg_send![style, alignment] };
                assert_eq!(alignment, NSTextAlignment::Center, "character {at}");
                assert_ne!(alignment, NSTextAlignment::Right, "character {at}");
                at = (range.location + range.length).max(at + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nightly_versions_read_like_the_old_about_panel() {
        assert_eq!(display_version("0.9.0-nightly.12"), "0.9.0 Nightly 12");
        assert_eq!(display_version("0.9.0"), "0.9.0");
        assert_eq!(display_version("0.9.0-nightly."), "0.9.0-nightly.");
    }

    #[test]
    fn release_notes_point_at_this_version() {
        assert_eq!(
            release_notes_url("https://ardia.dev/release-notes", "0.9.1").as_deref(),
            Some("https://ardia.dev/release-notes#0.9.1")
        );
        assert_eq!(
            release_notes_url("https://ardia.dev/release-notes#old", "0.9.1").as_deref(),
            Some("https://ardia.dev/release-notes#0.9.1")
        );
        assert_eq!(
            release_notes_url("https://ardia.dev/release-notes", "").as_deref(),
            Some("https://ardia.dev/release-notes")
        );
        assert_eq!(release_notes_url("ftp://x/notes", "0.9.1"), None);
        assert_eq!(release_notes_url("https://", "0.9.1"), None);
        assert_eq!(release_notes_url("https://?x", "0.9.1"), None);
        assert_eq!(
            release_notes_url("https://ardia.dev/release-notes", "0.9.1\nbad"),
            None
        );
        assert_eq!(
            release_notes_url("https://ardia.dev/release-notes", "0.9.1\n"),
            None
        );
        assert_eq!(
            release_notes_url("https://ardia.dev/release-notes", " 0.9.1 "),
            None
        );
        assert_eq!(
            configured_release_notes_url(None, "0.2.50-nightly.3").as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        assert_eq!(
            configured_release_notes_url(Some("   "), "0.2.50-nightly.3").as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        assert_eq!(
            configured_release_notes_url(
                Some("https://nightly.ardia.dev/notes#intro"),
                "0.2.50-nightly.3",
            )
            .as_deref(),
            Some("https://nightly.ardia.dev/notes#0.2.50-nightly.3")
        );
        assert_eq!(
            configured_release_notes_url(Some("https://?x"), "0.2.50-nightly.3").as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        assert_eq!(
            configured_release_notes_url(Some("javascript:alert(1)"), "0.2.50-nightly.3")
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
    }

    #[test]
    fn should_open_release_notes_after_update_gates_first_run_dev_and_isolated_instances() {
        assert!(should_open_release_notes_after_update(
            true, false, false, false, false
        ));
        assert!(!should_open_release_notes_after_update(
            false, false, false, false, false
        ));
        assert!(!should_open_release_notes_after_update(
            false, false, false, false, true
        ));
        assert!(!should_open_release_notes_after_update(
            true, true, false, false, false
        ));
        assert!(!should_open_release_notes_after_update(
            true, true, false, false, true
        ));
        assert!(!should_open_release_notes_after_update(
            true, false, true, false, false
        ));
        assert!(!should_open_release_notes_after_update(
            true, false, false, true, false
        ));
        assert!(should_open_release_notes_after_update(
            true, false, true, true, true
        ));
    }

    fn build_release_notes_coordinator(
        dir: &std::path::Path,
        version: &str,
        has_saved_session: bool,
        restored_url: &str,
        mut config: crate::CoordinatorConfig,
    ) -> (
        std::sync::Arc<AppCoordinator>,
        std::sync::mpsc::Receiver<()>,
    ) {
        use std::sync::Arc;

        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        let launch =
            crate::ntp_extras::inspect_release_notes_for_launch(dir, version, has_saved_session);
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("release-notes-test"),
        ));
        store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some(restored_url.to_owned()),
                frame: None,
            })
            .expect("restored window");
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        config.data_dir = Some(dir.to_path_buf());
        config.release_notes_launch = Some(launch);
        config.app_version = Some(version.to_owned());
        let app = AppCoordinator::new(store, engine, config);
        let (tx, rx) = std::sync::mpsc::channel();
        app.set_waker(move || {
            let _ = tx.send(());
        });
        (app, rx)
    }

    fn marker(data: &ardia_state::DataDir) -> Option<String> {
        ardia_state::ntp_extras::load_release_notes(data).map(|doc| doc.last_version)
    }

    fn wait_for_marker(data: &ardia_state::DataDir, version: &str) {
        let tracked = || {
            ardia_state::ntp_extras::load_release_notes(data)
                .filter(|doc| doc.version_tracked)
                .map(|doc| doc.last_version)
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while tracked().as_deref() != Some(version) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(tracked().as_deref(), Some(version));
    }

    fn settle_release_notes(app: &AppCoordinator, wakes: &std::sync::mpsc::Receiver<()>) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        app.pump();
        while app.queued_jobs() > 0 {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(
                !left.is_zero(),
                "queued release-notes work did not finish in time"
            );
            let _ = wakes.recv_timeout(left.min(std::time::Duration::from_millis(25)));
            app.pump();
        }
    }

    fn coordinator_for_release_notes(
        dir: &std::path::Path,
        version: &str,
        has_saved_session: bool,
        restored_url: &str,
        config: crate::CoordinatorConfig,
    ) -> std::sync::Arc<AppCoordinator> {
        let (app, wakes) =
            build_release_notes_coordinator(dir, version, has_saved_session, restored_url, config);
        app.start();
        settle_release_notes(&app, &wakes);
        app
    }

    #[test]
    fn version_bump_opens_release_notes_foreground_tab_without_clobbering_restored_tabs() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let app = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let state = app.store().snapshot();
        let window = app.focused_window().expect("window");
        let urls: Vec<String> = state
            .view_tabs(window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://restored.example/".to_owned(),
                "https://ardia.dev/release-notes#0.2.50-nightly.3".to_owned(),
            ]
        );
        assert_eq!(
            state.active_tab(window.as_str()).map(|t| t.url.as_str()),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("release_notes_opens_after_update")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );
        wait_for_marker(&data, "0.2.50-nightly.3");

        let relaunch = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let relaunch_state = relaunch.store().snapshot();
        let relaunch_window = relaunch.focused_window().expect("window");
        let relaunch_urls: Vec<String> = relaunch_state
            .view_tabs(relaunch_window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(relaunch_urls, vec!["https://restored.example/".to_owned()]);
    }

    #[test]
    fn custom_release_notes_url_replaces_fragment_and_malformed_override_falls_back() {
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let app = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                release_notes_page: Some("https://nightly.ardia.dev/release-notes#old".into()),
                ..crate::CoordinatorConfig::default()
            },
        );
        let window = app.focused_window().expect("window");
        assert_eq!(
            app.store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://nightly.ardia.dev/release-notes#0.2.50-nightly.3")
        );
        app.open_release_notes(Some(window.clone())).expect("menu");
        let urls: Vec<String> = app
            .store()
            .snapshot()
            .view_tabs(window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(
            urls,
            vec![
                "https://restored.example/".to_owned(),
                "https://nightly.ardia.dev/release-notes#0.2.50-nightly.3".to_owned(),
                "https://nightly.ardia.dev/release-notes#0.2.50-nightly.3".to_owned(),
            ]
        );

        let fallback_dir = tempfile::tempdir().expect("dir");
        let fallback_data = ardia_state::DataDir::new(fallback_dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &fallback_data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let fallback = coordinator_for_release_notes(
            fallback_dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                release_notes_page: Some("https://?x".into()),
                ..crate::CoordinatorConfig::default()
            },
        );
        let fw = fallback.focused_window().expect("window");
        assert_eq!(
            fallback
                .store()
                .snapshot()
                .active_tab(fw.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
    }

    #[test]
    fn transition_from_legacy_crate_version_opens_for_both_nightly_and_real_0_3_0_once() {
        for next_version in ["0.2.50-nightly.4", "0.3.0"] {
            let dir = tempfile::tempdir().expect("dir");
            let data = ardia_state::DataDir::new(dir.path());
            assert!(ardia_state::ntp_extras::save_release_notes(
                &data,
                &ardia_state::ntp_extras::ReleaseNotesDoc {
                    last_version: ardia_state::ntp_extras::LEGACY_CRATE_VERSION.to_owned(),
                    pending: None,
                    version_tracked: false,
                },
            ));
            let app = coordinator_for_release_notes(
                dir.path(),
                next_version,
                true,
                "https://restored.example/",
                crate::CoordinatorConfig {
                    dev_build: false,
                    ..crate::CoordinatorConfig::default()
                },
            );
            let window = app.focused_window().expect("window");
            assert_eq!(
                app.store()
                    .snapshot()
                    .active_tab(window.as_str())
                    .map(|t| t.url.clone()),
                Some(format!("https://ardia.dev/release-notes#{next_version}"))
            );
            wait_for_marker(&data, next_version);
            assert_eq!(
                ardia_state::ntp_extras::load_release_notes(&data)
                    .map(|doc| (doc.last_version, doc.version_tracked)),
                Some((next_version.to_owned(), true))
            );

            let second = coordinator_for_release_notes(
                dir.path(),
                next_version,
                true,
                "https://restored.example/",
                crate::CoordinatorConfig {
                    dev_build: false,
                    ..crate::CoordinatorConfig::default()
                },
            );
            let second_window = second.focused_window().expect("window");
            let second_urls: Vec<String> = second
                .store()
                .snapshot()
                .view_tabs(second_window.as_str(), None)
                .into_iter()
                .map(|tab| tab.url.clone())
                .collect();
            assert_eq!(second_urls, vec!["https://restored.example/".to_owned()]);
        }
    }

    #[test]
    fn downgrade_does_not_open_release_notes() {
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.3".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let app = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.2",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let window = app.focused_window().expect("window");
        let urls: Vec<String> = app
            .store()
            .snapshot()
            .view_tabs(window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(urls, vec!["https://restored.example/".to_owned()]);
        wait_for_marker(&data, "0.2.50-nightly.2");
    }

    #[test]
    fn a_newer_marker_never_opens_release_notes() {
        let newer_dir = tempfile::tempdir().expect("dir");
        std::fs::write(
            newer_dir
                .path()
                .join(ardia_state::ntp_extras::RELEASE_NOTES_DOC),
            r#"{"lastVersion":"0.2.50-nightly.2","pending":null,"version":99}"#,
        )
        .expect("newer doc");
        let newer = coordinator_for_release_notes(
            newer_dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let nw = newer.focused_window().expect("window");
        let newer_urls: Vec<String> = newer
            .store()
            .snapshot()
            .view_tabs(nw.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(newer_urls, vec!["https://restored.example/".to_owned()]);
    }

    #[test]
    fn background_or_interrupted_launch_and_closed_main_window_preserve_marker_for_next_launch() {
        let bg_dir = tempfile::tempdir().expect("dir");
        let bg_data = ardia_state::DataDir::new(bg_dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &bg_data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let bg = coordinator_for_release_notes(
            bg_dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: false,
                background: true,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let bw = bg.focused_window().expect("window");
        assert_eq!(
            bg.store()
                .snapshot()
                .view_tabs(bw.as_str(), None)
                .into_iter()
                .map(|tab| tab.url.clone())
                .collect::<Vec<_>>(),
            vec!["https://restored.example/".to_owned()]
        );
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&bg_data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.2".into())
        );
        let fg = coordinator_for_release_notes(
            bg_dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: false,
                background: false,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let fw = fg.focused_window().expect("window");
        assert_eq!(
            fg.store()
                .snapshot()
                .active_tab(fw.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );

        let closed_dir = tempfile::tempdir().expect("dir");
        let closed_data = ardia_state::DataDir::new(closed_dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &closed_data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let (interrupted, interrupted_wakes) = build_release_notes_coordinator(
            closed_dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        interrupted.show_windows_before_tabs();
        interrupted.start();
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&closed_data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.2".into())
        );
        let window = interrupted.focused_window().expect("window");
        interrupted
            .dispatch_action(ardia_state::Action::CloseWindow { window })
            .expect("closed");
        settle_release_notes(&interrupted, &interrupted_wakes);
        assert!(
            interrupted.store().snapshot().windows.is_empty(),
            "closing the last main window before the launch tail does not reopen a surprise window"
        );
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&closed_data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.2".into())
        );

        let recovered = coordinator_for_release_notes(
            closed_dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let rw = recovered.focused_window().expect("window");
        assert_eq!(
            recovered
                .store()
                .snapshot()
                .active_tab(rw.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
    }

    #[test]
    fn first_run_holds_release_notes_and_records_telemetry_count() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let app = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                onboarding: true,
                dev_build: false,
                force_release_notes: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        let window = app.focused_window().expect("window");
        let urls: Vec<String> = app
            .store()
            .snapshot()
            .view_tabs(window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(urls, vec!["https://restored.example/".to_owned()]);
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("release_notes_held_for_first_run")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );
        assert_eq!(counts.get("release_notes_opens_after_update"), None);
    }

    #[test]
    fn isolated_and_dev_instances_skip_release_notes_unless_forced() {
        for config in [
            crate::CoordinatorConfig {
                dev_build: true,
                scratch: false,
                background: false,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: true,
                background: false,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: false,
                background: true,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        ] {
            let dir = tempfile::tempdir().expect("dir");
            let data = ardia_state::DataDir::new(dir.path());
            assert!(ardia_state::ntp_extras::save_release_notes(
                &data,
                &ardia_state::ntp_extras::ReleaseNotesDoc {
                    last_version: "0.2.50-nightly.2".into(),
                    pending: None,
                    version_tracked: true,
                },
            ));
            let app = coordinator_for_release_notes(
                dir.path(),
                "0.2.50-nightly.3",
                true,
                "https://restored.example/",
                config,
            );
            let window = app.focused_window().expect("window");
            let urls: Vec<String> = app
                .store()
                .snapshot()
                .view_tabs(window.as_str(), None)
                .into_iter()
                .map(|tab| tab.url.clone())
                .collect();
            assert_eq!(urls, vec!["https://restored.example/".to_owned()]);
        }

        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let forced = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: true,
                scratch: true,
                background: true,
                force_release_notes: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        let window = forced.focused_window().expect("window");
        assert_eq!(
            forced
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
    }

    #[test]
    fn missing_release_notes_doc_with_existing_session_opens_release_notes_once() {
        let dir = tempfile::tempdir().expect("dir");
        let app = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let window = app.focused_window().expect("window");
        assert_eq!(
            app.store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        wait_for_marker(&ardia_state::DataDir::new(dir.path()), "0.2.50-nightly.3");
        let second = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let second_window = second.focused_window().expect("window");
        let urls: Vec<String> = second
            .store()
            .snapshot()
            .view_tabs(second_window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(urls, vec!["https://restored.example/".to_owned()]);
    }

    fn write_approved_hooks(dir: &std::path::Path, hooks_json: serde_json::Value) {
        std::fs::create_dir_all(dir.join("config")).expect("config dir");
        std::fs::write(dir.join("config/hooks.json"), hooks_json.to_string()).expect("hooks");
        let mut approvals = ardia_state::automation_rules::Approvals::default();
        for hook in ardia_state::automation_rules::parse_hooks_document(&hooks_json).hooks {
            if let Some(rule) = ardia_state::automation_rules::approval_for(&hook) {
                approvals.approve(rule, 1.0);
            }
        }
        std::fs::write(
            dir.join(ardia_state::automation_rules::APPROVALS_DOC),
            approvals.to_value().to_string(),
        )
        .expect("approvals");
    }

    #[test]
    fn tab_opening_cancel_rule_preserves_release_notes_marker_and_rewrite_opens_rewritten_url() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        write_approved_hooks(
            dir.path(),
            serde_json::json!({
                "hooks": [
                    {
                        "name": "BlockReleaseNotes",
                        "on": "tab.opening",
                        "match": ["*://ardia.dev/release-notes*"],
                        "cancel": true
                    }
                ]
            }),
        );
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let cancelled = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: true,
                force_release_notes: true,
                reads_config_at_launch: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        let cw = cancelled.focused_window().expect("window");
        let cancelled_urls: Vec<String> = cancelled
            .store()
            .snapshot()
            .view_tabs(cw.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(cancelled_urls, vec!["https://restored.example/".to_owned()]);
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.2".into())
        );
        let cancelled_counts =
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            cancelled_counts
                .get("release_notes_opens_after_update")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            0
        );

        write_approved_hooks(
            dir.path(),
            serde_json::json!({
                "hooks": [
                    {
                        "name": "RewriteReleaseNotes",
                        "on": "tab.opening",
                        "match": ["*://ardia.dev/release-notes*"],
                        "rewrite": [
                            {
                                "match": "*://ardia.dev/release-notes*",
                                "to": "https://mirror.ardia.dev/notes"
                            }
                        ]
                    }
                ]
            }),
        );
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let rewritten = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: true,
                force_release_notes: true,
                reads_config_at_launch: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        let rw = rewritten.focused_window().expect("window");
        assert_eq!(
            rewritten
                .store()
                .snapshot()
                .active_tab(rw.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://mirror.ardia.dev/notes")
        );
        wait_for_marker(&data, "0.2.50-nightly.3");
        let rewritten_counts =
            ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            rewritten_counts
                .get("release_notes_opens_after_update")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );
        assert_eq!(
            rewritten_counts
                .get("cli_decide_rules_applied")
                .and_then(serde_json::Value::as_u64),
            Some(1)
        );
    }

    #[test]
    fn dev_launch_against_installed_profile_preserves_release_notes_marker_for_release_launch() {
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let dev = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: true,
                scratch: false,
                background: false,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let dw = dev.focused_window().expect("window");
        let dev_urls: Vec<String> = dev
            .store()
            .snapshot()
            .view_tabs(dw.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(dev_urls, vec!["https://restored.example/".to_owned()]);
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.2".into())
        );

        let release = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                scratch: false,
                background: false,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let rw = release.focused_window().expect("window");
        assert_eq!(
            release
                .store()
                .snapshot()
                .active_tab(rw.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        wait_for_marker(&data, "0.2.50-nightly.3");

        let dev_downgrade = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.2",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: true,
                scratch: false,
                background: false,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let ddw = dev_downgrade.focused_window().expect("window");
        assert_eq!(
            dev_downgrade
                .store()
                .snapshot()
                .view_tabs(ddw.as_str(), None)
                .into_iter()
                .map(|tab| tab.url.clone())
                .collect::<Vec<_>>(),
            vec!["https://restored.example/".to_owned()]
        );
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.3".into())
        );
    }

    #[test]
    fn background_release_notes_delivery_after_start_opens_release_notes_tab() {
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let store = std::sync::Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("release-notes-async-test"),
        ));
        store
            .dispatch(ardia_state::Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://restored.example/".to_owned()),
                frame: None,
            })
            .expect("window");
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig {
                data_dir: Some(dir.path().to_path_buf()),
                dev_build: false,
                app_version: Some("0.2.50-nightly.3".into()),
                ..crate::CoordinatorConfig::default()
            },
        );
        let (tx, wakes) = std::sync::mpsc::channel();
        app.set_waker(move || {
            let _ = tx.send(());
        });
        app.start();
        app.pump();
        let inspected = crate::ntp_extras::inspect_release_notes_for_launch(
            dir.path(),
            "0.2.50-nightly.3",
            true,
        );
        app.receive_release_notes_launch(inspected);
        settle_release_notes(&app, &wakes);
        let window = app.focused_window().expect("window");
        assert_eq!(
            app.store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        wait_for_marker(&data, "0.2.50-nightly.3");
    }

    #[test]
    fn background_launch_with_incomplete_onboarding_never_advances_release_notes_marker() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let app = coordinator_for_release_notes(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                onboarding: true,
                dev_build: false,
                scratch: false,
                background: true,
                force_release_notes: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        let window = app.focused_window().expect("window");
        let urls: Vec<String> = app
            .store()
            .snapshot()
            .view_tabs(window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(urls, vec!["https://restored.example/".to_owned()]);
        assert_eq!(
            ardia_state::ntp_extras::load_release_notes(&data).map(|doc| doc.last_version),
            Some("0.2.50-nightly.2".into())
        );
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("release_notes_held_for_first_run")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            0
        );
    }

    #[test]
    fn closing_or_switching_the_pinned_window_profile_keeps_the_marker_for_next_launch() {
        let _started = crate::telemetry::test_client::start_isolated(true);
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let plan = crate::ntp_extras::inspect_release_notes_for_launch(
            dir.path(),
            "0.2.50-nightly.3",
            true,
        );
        assert!(plan.updated && plan.needs_save);
        let (app, wakes) = build_release_notes_coordinator(
            dir.path(),
            "0.2.50-nightly.2",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        app.start();
        settle_release_notes(&app, &wakes);
        let pinned_window = app.focused_window().expect("window");
        let pinned_profile = app
            .store()
            .snapshot()
            .window(pinned_window.as_str())
            .expect("window state")
            .profile_id
            .clone();
        let other_profile = app
            .dispatch_action(ardia_state::Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .expect("work profile")
            .profile
            .expect("profile id");
        let other_window = app
            .dispatch_action(ardia_state::Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(other_profile.clone()),
                url: Some("https://work.example/".into()),
                frame: None,
            })
            .expect("work window")
            .window
            .expect("work window id");
        crate::close_warnings::without_warnings(|| {
            app.dispatch_action(ardia_state::Action::CloseWindow {
                window: pinned_window.clone(),
            })
        })
        .expect("closed pinned window");
        app.pump();

        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        app.finish_open_release_notes_after_update(
            pinned_window,
            pinned_profile,
            "https://ardia.dev/release-notes#0.2.50-nightly.3".into(),
            plan.clone(),
        );
        settle_release_notes(&app, &wakes);
        let work_urls: Vec<String> = app
            .store()
            .snapshot()
            .view_tabs(other_window.as_str(), None)
            .into_iter()
            .map(|tab| tab.url.clone())
            .collect();
        assert_eq!(work_urls, vec!["https://work.example/".to_owned()]);

        app.dispatch_action(ardia_state::Action::SwitchProfile {
            window: other_window.clone(),
            profile: ardia_state::ProfileId::new("default"),
        })
        .expect("switched profile");
        app.finish_open_release_notes_after_update(
            other_window,
            other_profile,
            "https://ardia.dev/release-notes#0.2.50-nightly.3".into(),
            plan,
        );
        settle_release_notes(&app, &wakes);
        assert_eq!(marker(&data).as_deref(), Some("0.2.50-nightly.2"));
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(counts.get("release_notes_opens_after_update"), None);
    }

    #[test]
    fn toggling_telemetry_sharing_on_mid_launch_does_not_retroactively_count_release_notes() {
        let started = crate::telemetry::test_client::start_isolated(false);
        let dir = tempfile::tempdir().expect("dir");
        let data = ardia_state::DataDir::new(dir.path());
        assert!(ardia_state::ntp_extras::save_release_notes(
            &data,
            &ardia_state::ntp_extras::ReleaseNotesDoc {
                last_version: "0.2.50-nightly.2".into(),
                pending: None,
                version_tracked: true,
            },
        ));
        let (app, wakes) = build_release_notes_coordinator(
            dir.path(),
            "0.2.50-nightly.3",
            true,
            "https://restored.example/",
            crate::CoordinatorConfig {
                dev_build: false,
                ..crate::CoordinatorConfig::default()
            },
        );
        app.show_windows_before_tabs();
        app.start();
        started
            .client
            .set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        settle_release_notes(&app, &wakes);
        let window = app.focused_window().expect("window");
        assert_eq!(
            app.store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.url.clone())
                .as_deref(),
            Some("https://ardia.dev/release-notes#0.2.50-nightly.3")
        );
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("release_notes_opens_after_update")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
            0
        );
    }

    #[test]
    fn the_video_tour_shows_only_for_a_web_address_like_the_old_menu() {
        assert_eq!(
            video_tour_url_of(Some("https://diabrowser.com/tour")).as_deref(),
            Some("https://diabrowser.com/tour")
        );
        assert_eq!(
            video_tour_url_of(Some(" HTTP://ardia.dev/tour ")).as_deref(),
            Some("HTTP://ardia.dev/tour")
        );
        assert_eq!(video_tour_url_of(Some("")), None);
        assert_eq!(video_tour_url_of(None), None);
        assert_eq!(video_tour_url_of(Some("file:///tmp/tour.mp4")), None);
        assert_eq!(video_tour_url_of(Some("javascript:alert(1)")), None);
        assert_eq!(video_tour_url_of(Some("https://")), None);
    }

    #[test]
    fn an_emailed_page_carries_a_clean_link_and_its_title() {
        let link = email_page_link(
            Some("Docs & more"),
            "https://example.com/a?utm_source=news&id=7",
        )
        .expect("a web page can be emailed");
        assert_eq!(
            link,
            "mailto:?subject=Docs%20%26%20more&body=https%3A%2F%2Fexample.com%2Fa%3Fid%3D7"
        );
        assert_eq!(email_page_link(Some("Settings"), "ardia://settings"), None);
        let untitled = email_page_link(None, "https://example.com/").expect("a link");
        assert!(untitled.starts_with("mailto:?subject=https%3A%2F%2Fexample.com%2F&body="));
    }

    #[test]
    fn the_console_and_inspect_commands_run_the_old_apps_chrome_commands() {
        use std::sync::Arc;

        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, MockBrowserEngine};

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("devtools-panels"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        app.dispatch_action(ardia_state::Action::NewTab {
            window,
            tab: ardia_state::NewTab {
                url: Some("https://devtools.example/".into()),
                ..ardia_state::NewTab::default()
            },
        })
        .expect("a page");
        app.pump();
        for (command, id) in [
            ("javaScriptConsole", IDC_DEV_TOOLS_CONSOLE),
            ("inspectElements", IDC_DEV_TOOLS_INSPECT),
        ] {
            app.run_command(command, None).expect("ran");
            let sent = engine.calls().into_iter().any(|call| {
                matches!(
                    call,
                    MockCall::TabAction(_, TabAction::ExecuteChromeCommand { command }) if command == id
                )
            });
            assert!(sent, "{command} runs Chrome command {id}");
        }
    }

    mod in_a_window {
        use std::sync::Arc;

        use ardia_state::Action;
        use ardia_state::settings::SettingsPatch;
        use ardia_state::windows::NewTabTarget;
        use ardia_ui::{OpenWindowTarget, UiHost};

        use crate::AppCoordinator;
        use crate::menu_bridge::CommandOutcome;

        fn opened(cx: &mut gpui::TestAppContext) -> (Arc<AppCoordinator>, ardia_state::WindowId) {
            let (app, window, _) = opened_with_engine(cx);
            (app, window)
        }

        fn opened_with_engine(
            cx: &mut gpui::TestAppContext,
        ) -> (
            Arc<AppCoordinator>,
            ardia_state::WindowId,
            Arc<ardia_engine::MockBrowserEngine>,
        ) {
            cx.update(ardia_ui::bind_global_keybindings);
            let store = Arc::new(ardia_state::BrowserStore::in_memory(
                ardia_state::BrowserState::from_session(
                    ardia_state::persistence::session::SessionData::fresh(Default::default()),
                    1_795_000_000_000,
                ),
                ardia_state::ids::IdGen::with_launch("menu-window"),
            ));
            let mock = Arc::new(ardia_engine::MockBrowserEngine::started());
            let engine: Arc<dyn ardia_engine::BrowserEngine> = mock.clone();
            let app = AppCoordinator::new(
                store,
                engine,
                crate::CoordinatorConfig {
                    background: true,
                    scratch: true,
                    ..crate::CoordinatorConfig::default()
                },
            );
            app.start();
            app.pump();
            let window = app.focused_window().expect("a window");
            let host: Arc<dyn UiHost> = app.clone();
            cx.update(|cx| {
                ardia_ui::open_browser_window(
                    host,
                    OpenWindowTarget {
                        window_id: window.clone(),
                        ..OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("the window opens");
            settle(&app, cx);
            (app, window, mock)
        }

        fn settle(app: &AppCoordinator, cx: &mut gpui::TestAppContext) {
            for _ in 0..3 {
                app.pump();
                cx.run_until_parked();
            }
        }

        fn menu(app: &AppCoordinator, cx: &mut gpui::TestAppContext, command: &str) {
            assert!(matches!(
                app.run_menu_command(command, None),
                Ok(CommandOutcome::ForUi)
            ));
            settle(app, cx);
        }

        fn settings(app: &AppCoordinator, cx: &mut gpui::TestAppContext, patch: SettingsPatch) {
            app.dispatch_action(Action::UpdateSettings {
                patch,
                from_sync: false,
            })
            .expect("saved");
            settle(app, cx);
        }

        fn tabs(app: &AppCoordinator, window: &ardia_state::WindowId) -> usize {
            app.store()
                .snapshot()
                .view_tabs(window.as_str(), None)
                .len()
        }

        #[gpui::test]
        fn devtools_tool_step_reaches_the_engine_and_resets_on_close(
            cx: &mut gpui::TestAppContext,
        ) {
            use ardia_engine::{BrowserEngine, TabCommand, mock::MockCall};
            use ardia_ui::DevToolsTool::{Console, Network};

            let _scope = crate::control_scope::ControlScope::isolated();
            let (app, window, engine) = opened_with_engine(cx);
            app.dispatch_action(Action::NewTab {
                window: window.clone(),
                tab: ardia_state::NewTab {
                    url: Some("https://devtools.example/".into()),
                    ..Default::default()
                },
            })
            .unwrap();
            settle(&app, cx);
            let tab = app
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .unwrap()
                .id
                .clone();
            let id = app.engine_tab(&tab).unwrap();
            let pick = |tool| app.send(ardia_ui::HostCommand::DevToolsTool(tab.clone(), tool));
            pick(Console);
            settle(&app, cx);
            engine.take_calls();
            pick(Network);
            assert!(engine.take_calls().contains(&MockCall::Tab(
                id,
                TabCommand::ShowDevToolsPanel {
                    panel: "network".into()
                }
            )));
            pick(Network);
            assert!(
                engine
                    .take_calls()
                    .contains(&MockCall::Tab(id, TabCommand::CloseDevTools))
            );
            settle(&app, cx);
            pick(Network);
            settle(&app, cx);
            engine.close_devtools(id).unwrap();
            settle(&app, cx);
            engine.show_devtools(id).unwrap();
            settle(&app, cx);
            pick(Network);
            settle(&app, cx);
            assert!(app.devtools_open(&tab));
        }

        #[gpui::test]
        fn menu_copy_url_copies_the_clean_link_like_the_shortcut(cx: &mut gpui::TestAppContext) {
            let (app, window) = opened(cx);
            app.dispatch_action(Action::NewTab {
                window,
                tab: ardia_state::NewTab {
                    url: Some("https://shop.example/item?utm_source=mail&id=7".into()),
                    ..ardia_state::NewTab::default()
                },
            })
            .expect("a page");
            settle(&app, cx);
            menu(&app, cx, "copyUrl");
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some("https://shop.example/item?id=7"));
        }

        #[gpui::test]
        fn menu_copy_url_in_little_ardia_copies_the_clean_link_and_toasts(
            cx: &mut gpui::TestAppContext,
        ) {
            let (app, _) = opened(cx);
            let little = app
                .dispatch_action(Action::OpenWindow {
                    kind: ardia_state::windows::WindowKind::LittleArdia,
                    profile: None,
                    url: Some("https://shop.example/item?utm_source=mail&id=7".into()),
                    frame: None,
                })
                .expect("a Little Ardia window")
                .window
                .expect("its id");
            let host: Arc<dyn UiHost> = app.clone();
            cx.update(|cx| {
                ardia_ui::open_little_ardia_window(
                    host,
                    OpenWindowTarget {
                        window_id: little.clone(),
                        ..OpenWindowTarget::default()
                    },
                    cx,
                )
            })
            .expect("Little Ardia opens");
            settle(&app, cx);
            assert_eq!(app.focused_window().as_ref(), Some(&little));
            menu(&app, cx, "copyUrl");
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some("https://shop.example/item?id=7"));
            let state = app.store().snapshot();
            let toasts: Vec<&str> = state
                .window(little.as_str())
                .expect("Little Ardia")
                .chrome
                .toasts
                .iter()
                .map(|toast| toast.message.as_str())
                .collect();
            assert_eq!(toasts, ["Copied a clean link without trackers"]);
        }

        #[gpui::test]
        fn menu_copy_url_copies_the_peek_over_the_tab_under_it(cx: &mut gpui::TestAppContext) {
            let (app, window) = opened(cx);
            let source = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: ardia_state::NewTab {
                        url: Some("https://source.example/".into()),
                        ..ardia_state::NewTab::default()
                    },
                })
                .expect("a page")
                .tab
                .expect("a tab");
            settle(&app, cx);
            app.dispatch_action(Action::OpenPeek {
                window,
                url: "https://peek.example/page".into(),
                source: Some(source),
            })
            .expect("a peek");
            settle(&app, cx);
            assert!(app.command_enabled("copyUrl", None));
            menu(&app, cx, "copyUrl");
            let copied = cx.read_from_clipboard().and_then(|item| item.text());
            assert_eq!(copied.as_deref(), Some("https://peek.example/page"));
        }

        #[gpui::test]
        fn copying_the_url_of_a_page_still_waiting_for_its_first_document_is_counted(
            cx: &mut gpui::TestAppContext,
        ) {
            let _started = crate::telemetry::test_client::start(true);
            let (app, window, mock) = opened_with_engine(cx);
            let tab = app
                .dispatch_action(Action::NewTab {
                    window,
                    tab: ardia_state::NewTab {
                        url: Some("https://slow.example/".into()),
                        ..ardia_state::NewTab::default()
                    },
                })
                .expect("a page")
                .tab
                .expect("a tab");
            settle(&app, cx);
            let taken = || {
                ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
                    .get("url_copies_while_pending")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0)
            };
            let _ = taken();
            menu(&app, cx, "copyUrl");
            assert_eq!(taken(), 0);
            mock.set_awaiting_first_document(app.engine_tab(&tab).expect("a live tab"), true);
            menu(&app, cx, "copyUrl");
            assert_eq!(taken(), 1);
        }

        #[gpui::test]
        fn menu_new_tab_opens_the_new_tab_bar_when_that_is_the_setting(
            cx: &mut gpui::TestAppContext,
        ) {
            let (app, window) = opened(cx);
            settings(
                &app,
                cx,
                SettingsPatch::new().set("newTabOpens", "commandBar"),
            );
            let before = tabs(&app, &window);
            menu(&app, cx, "newTab");
            assert_eq!(
                tabs(&app, &window),
                before,
                "no tab until something is typed"
            );
            let bar = app
                .store()
                .snapshot()
                .window(window.as_str())
                .map(|w| w.chrome.command_bar.clone())
                .expect("a window");
            assert!(bar.open);
            assert!(matches!(
                bar.new_tab,
                Some(NewTabTarget::List | NewTabTarget::Into(_))
            ));
        }

        #[gpui::test]
        fn menu_new_tab_opens_the_custom_new_tab_page(cx: &mut gpui::TestAppContext) {
            let (app, window) = opened(cx);
            settings(
                &app,
                cx,
                SettingsPatch::new()
                    .set("newTabOpens", "page")
                    .set("newTabUrl", "https://home.example/"),
            );
            menu(&app, cx, "newTab");
            let shown = app
                .store()
                .snapshot()
                .active_tab(window.as_str())
                .map(|t| t.url.clone());
            assert_eq!(shown.as_deref(), Some("https://home.example/"));
        }

        #[test]
        fn navigation_and_tab_commands_leave_webkit_full_screen_while_playback_commands_stay() {
            use super::super::{defers_until_webkit_full_screen_exits, leaves_webkit_full_screen};
            use ardia_state::commands::Command;
            assert!(leaves_webkit_full_screen(Command::NewTab));
            assert!(leaves_webkit_full_screen(Command::FocusCommandBar));
            assert!(leaves_webkit_full_screen(Command::CloseTab));
            assert!(leaves_webkit_full_screen(Command::CloseWindow));
            assert!(leaves_webkit_full_screen(Command::NextTab));
            assert!(leaves_webkit_full_screen(Command::SelectTab));
            assert!(leaves_webkit_full_screen(Command::RenameTab));
            assert!(leaves_webkit_full_screen(Command::ChangeTabIcon));
            assert!(leaves_webkit_full_screen(Command::ToggleSidebar));
            assert!(leaves_webkit_full_screen(Command::ToggleFullScreen));
            assert!(leaves_webkit_full_screen(Command::FindInPage));
            assert!(leaves_webkit_full_screen(Command::OpenSettings));
            assert!(!leaves_webkit_full_screen(Command::ToggleMute));
            assert!(!leaves_webkit_full_screen(Command::Reload));
            assert!(!leaves_webkit_full_screen(Command::CopyUrl));
            assert!(!leaves_webkit_full_screen(Command::ZoomIn));
            assert!(defers_until_webkit_full_screen_exits(Command::NewWindow));
            assert!(defers_until_webkit_full_screen_exits(
                Command::NewIncognitoWindow
            ));
            assert!(defers_until_webkit_full_screen_exits(
                Command::NewLittleArdia
            ));
            assert!(defers_until_webkit_full_screen_exits(Command::OpenSettings));
            assert!(defers_until_webkit_full_screen_exits(
                Command::ImportBrowserData
            ));
            assert!(defers_until_webkit_full_screen_exits(
                Command::KeyboardShortcuts
            ));
            assert!(defers_until_webkit_full_screen_exits(Command::CloseWindow));
            assert!(defers_until_webkit_full_screen_exits(Command::Minimize));
            assert!(!defers_until_webkit_full_screen_exits(Command::NewTab));
            assert!(!defers_until_webkit_full_screen_exits(
                Command::FocusCommandBar
            ));
            assert!(!defers_until_webkit_full_screen_exits(Command::CloseTab));
            assert!(!defers_until_webkit_full_screen_exits(
                Command::ToggleFullScreen
            ));
            assert!(super::super::deferred_fullscreen_deadline_fires(false));
            assert!(!super::super::deferred_fullscreen_deadline_fires(true));
        }
    }
}
