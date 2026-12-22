use std::sync::Weak;

use ardia_engine::{
    ArmedPanel, DefaultPolicy, EngineProfileId, EngineTabId, EngineWindowId, FileChooserAsk,
    FilePanelAsk, HostPolicy, KeyChord, NewBrowserKind, NewBrowserWindow,
};
use ardia_state::WindowId;
use ardia_state::windows::WindowKind;
use ardia_ui::keybindings::PageKeyReach;

use crate::coordinator::AppCoordinator;
use crate::maps::ProfileOwner;

#[path = "policy/new_browser.rs"]
mod new_browser;

pub use ardia_ui::keybindings::MENU_RESERVED as RESERVED_COMMANDS;

pub struct AppPolicy {
    coordinator: Weak<AppCoordinator>,
    keys: DefaultPolicy,
    page_full_screen_keys: DefaultPolicy,
}

pub fn page_full_screen_chords() -> Vec<KeyChord> {
    use ardia_engine::Modifiers;
    vec![
        KeyChord::new("q", Modifiers::COMMAND),
        KeyChord::new("f", Modifiers::COMMAND | Modifiers::CONTROL),
        KeyChord::new("f", Modifiers::FUNCTION),
        mac_safe_mode_chord(),
    ]
}

pub fn safe_mode_page_keys(keys: &[String], little_ardia: bool) -> bool {
    let chord = ardia_ui::keybindings::safe_mode_keys_on(ardia_state::shortcuts::Platform::Linux);
    !little_ardia && keys.iter().any(|key| key.eq_ignore_ascii_case(chord))
}

pub fn page_key_reaches_ardia(page_full_screen: bool, safe_mode_keys: bool) -> bool {
    safe_mode_keys || !page_full_screen
}

impl std::fmt::Debug for AppPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppPolicy")
            .field("reserved", &self.keys.reserved_shortcut_count())
            .finish()
    }
}

impl AppPolicy {
    pub fn new(
        coordinator: Weak<AppCoordinator>,
        reserved: impl IntoIterator<Item = KeyChord>,
    ) -> Self {
        let keys = DefaultPolicy::new();
        keys.set_reserved_shortcuts(reserved);
        let page_full_screen_keys = DefaultPolicy::new();
        page_full_screen_keys.set_reserved_shortcuts(page_full_screen_chords());
        Self {
            coordinator,
            keys,
            page_full_screen_keys,
        }
    }
}

impl HostPolicy for AppPolicy {
    fn new_browser_window(
        &self,
        profile: Option<EngineProfileId>,
        kind: NewBrowserKind,
    ) -> NewBrowserWindow {
        match kind {
            NewBrowserKind::Popup => self
                .coordinator
                .upgrade()
                .filter(|coordinator| coordinator.popups_open_as_tabs())
                .and_then(|coordinator| coordinator.window_for_new_tabs(profile))
                .map_or(NewBrowserWindow::Create, NewBrowserWindow::Use),
            NewBrowserKind::Normal => self
                .coordinator
                .upgrade()
                .and_then(|coordinator| coordinator.window_for_new_browser(profile))
                .map_or(NewBrowserWindow::Create, NewBrowserWindow::Use),
            NewBrowserKind::App | NewBrowserKind::Devtools | NewBrowserKind::Other => {
                NewBrowserWindow::Refuse
            }
        }
    }

    fn is_reserved_key(&self, chord: &KeyChord) -> bool {
        let page_full_screen = self
            .coordinator
            .upgrade()
            .is_some_and(|coordinator| coordinator.focused_page_full_screen());
        if page_full_screen {
            self.page_full_screen_keys.is_reserved_key(chord)
        } else {
            self.keys.is_reserved_key(chord)
        }
    }

    fn pre_handle_key(&self, window: EngineWindowId, event: &ardia_engine::KeyEvent) -> bool {
        self.coordinator.upgrade().is_some_and(|coordinator| {
            coordinator.take_mac_safe_mode_key(window, event)
                || coordinator.take_mac_page_key(window, event, PageKeyReach::Reserved)
                || coordinator.take_linux_page_shortcut(window, event)
        })
    }

    fn handle_key(&self, window: EngineWindowId, event: &ardia_engine::KeyEvent) -> bool {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return false;
        };
        if is_unmodified_escape(coordinator.backend(), event) {
            return coordinator.handle_unclaimed_escape(window);
        }
        coordinator.run_page_key(window, event, PageKeyReach::Unhandled)
    }

    fn window_should_close(&self, window: EngineWindowId) -> bool {
        if let Some(coordinator) = self.coordinator.upgrade() {
            crate::little_handoff::engine_close_asked(&coordinator, window);
            coordinator.engine_window_closing(window);
        }
        true
    }

    fn menu_item_enabled(&self, command: &str, arg: Option<&str>) -> bool {
        self.coordinator
            .upgrade()
            .is_none_or(|coordinator| coordinator.command_enabled(command, arg))
    }

    fn armed_file_panel(&self, window: EngineWindowId, ask: &FilePanelAsk) -> ArmedPanel {
        self.coordinator
            .upgrade()
            .map_or(ArmedPanel::NotArmed, |coordinator| {
                coordinator.answer_armed_panel(window, ask)
            })
    }

    fn armed_file_chooser(&self, tab: EngineTabId, ask: &FileChooserAsk) -> ArmedPanel {
        self.coordinator
            .upgrade()
            .map_or(ArmedPanel::NotArmed, |coordinator| {
                coordinator.answer_armed_chooser(tab, ask)
            })
    }

    fn dialog_parent(&self) -> Option<u64> {
        self.coordinator.upgrade()?.front_windows.lock().front()
    }

    fn holds_terminate(&self) -> bool {
        self.coordinator
            .upgrade()
            .is_some_and(|coordinator| coordinator.holds_system_quit())
    }

    fn context_menu_items(
        &self,
        tab: EngineTabId,
        target: &ardia_engine::ContextMenuTarget,
    ) -> Vec<ardia_engine::ContextMenuItem> {
        self.coordinator
            .upgrade()
            .map(|coordinator| coordinator.context_menu_items_for(tab, target))
            .unwrap_or_default()
    }

    fn link_to_copy(&self, tab: EngineTabId, link: &str) -> Option<String> {
        let _ = tab;
        crate::webkit::link_menu::page_menu_link_copy(link)
    }

    fn run_context_menu(
        &self,
        tab: EngineTabId,
        menu: &serde_json::Value,
    ) -> Option<serde_json::Value> {
        if let Some(coordinator) = self.coordinator.upgrade()
            && let Some(state_tab) = coordinator.state_tab(tab)
        {
            coordinator.note_context_menu_point(tab);
            let items = menu
                .get("items")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            crate::control_events::note_page_menu(
                &coordinator.store().snapshot(),
                &state_tab,
                items,
            );
            let test = std::env::var(crate::control_peer::TEST_ENV).ok();
            let file = crate::menu_test::page_menu_test_file(
                coordinator.config.scratch,
                coordinator.config.data_dir.as_deref(),
                test.as_deref(),
            );
            if let Some((picked, label)) =
                file.and_then(|file| crate::menu_test::page_menu_answer(menu, &file))
            {
                if label == crate::content_blocker::menu_pick::MENU_TITLE {
                    coordinator.post(|me| me.hide_element_menu_picked());
                }
                return Some(picked);
            }
        }
        None
    }
}

const MAC_ESCAPE_KEY_CODE: u16 = 53;
const VIRTUAL_ESCAPE_KEY_CODE: u16 = 0x1b;

fn escape_key_code(backend: ardia_engine::EngineBackend) -> u16 {
    match backend {
        ardia_engine::EngineBackend::Mac => MAC_ESCAPE_KEY_CODE,
        ardia_engine::EngineBackend::Mock if ardia_platform::OsKind::current().is_mac() => {
            MAC_ESCAPE_KEY_CODE
        }
        _ => VIRTUAL_ESCAPE_KEY_CODE,
    }
}

fn page_escape_feeds_recovery(
    backend: ardia_engine::EngineBackend,
    has_gpui: bool,
    chrome_recoverable: bool,
) -> bool {
    has_gpui && chrome_recoverable && backend != ardia_engine::EngineBackend::Windows
}

fn is_unmodified_escape(
    backend: ardia_engine::EngineBackend,
    event: &ardia_engine::KeyEvent,
) -> bool {
    if event.kind != ardia_engine::KeyEventKind::Down {
        return false;
    }
    let blocked = ardia_engine::Modifiers::COMMAND
        | ardia_engine::Modifiers::OPTION
        | ardia_engine::Modifiers::CONTROL
        | ardia_engine::Modifiers::SHIFT;
    crate::popup_host::plain_escape(
        event.key_code == escape_key_code(backend)
            || event.characters_ignoring_modifiers == "\u{1b}",
        event.is_repeat,
        || (event.modifiers.0 & blocked.0) != 0,
    )
}

fn little_ardia_full_screen(
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Option<bool> {
    let browser = state.window(window.as_str())?;
    (browser.kind == WindowKind::LittleArdia)
        .then(|| browser.is_full_screen() || state.fullscreen_tab(window.as_str()).is_some())
}

fn little_ardia_ask_waits(
    bridge: &crate::coordinator::Bridge,
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Option<bool> {
    if little_ardia_full_screen(state, window) != Some(false) {
        return None;
    }
    let Some(tab) = state.active_tab(window.as_str()) else {
        return Some(false);
    };
    let page = crate::site::SitePageSources::read(bridge, &tab.id).page(|_| None);
    Some(ardia_ui::site::prompts::page_ask_waits_on_screen(
        &page,
        tab,
        || bridge.runtime(&tab.id).new_tab_shown.is_some(),
    ))
}

pub fn mac_safe_mode_chord() -> KeyChord {
    use ardia_engine::Modifiers;
    KeyChord::new(
        "r",
        Modifiers::COMMAND | Modifiers::OPTION | Modifiers::SHIFT,
    )
    .normalized()
}

pub fn is_mac_safe_mode_key(event: &ardia_engine::KeyEvent) -> bool {
    event.kind == ardia_engine::KeyEventKind::Down
        && !event.is_repeat
        && event.chord() == mac_safe_mode_chord()
}

pub fn popups_open_as_tabs_in(enabled: bool, front: Option<WindowKind>) -> bool {
    enabled && front != Some(WindowKind::LittleArdia)
}

#[cfg(test)]
use crate::mac_switcher_keys::mac_key_event_shortcut;
pub use crate::mac_switcher_keys::window_cycle_claimed;

impl AppCoordinator {
    fn take_mac_page_key(
        &self,
        engine_window: EngineWindowId,
        event: &ardia_engine::KeyEvent,
        reach: PageKeyReach,
    ) -> bool {
        use ardia_engine::{EngineBackend, KeyEventKind};

        if self.backend() != EngineBackend::Mac || event.kind != KeyEventKind::Down {
            return false;
        }
        let Some(window) = self.engine_windows.get(&engine_window) else {
            return false;
        };
        let state = self.store().snapshot();
        let Some(kind) = state.window(window.as_str()).map(|w| w.kind) else {
            return false;
        };
        if !kind.has_tabs() || state.fullscreen_tab(window.as_str()).is_some() {
            return false;
        }
        let Some(command) =
            crate::mac_switcher_keys::mac_page_command(self, &state, &window, event, reach, || {
                self.docked_devtools_focused(engine_window)
            })
        else {
            return false;
        };
        if kind == WindowKind::LittleArdia && !ardia_ui::little_ardia::handles_command(&command) {
            return false;
        }
        if command.starts_with("tabSwitcher:") {
            ardia_telemetry::counts::count("mac_page_tab_switcher_taken");
        }
        self.effect(crate::coordinator::ShellEffect::RunCommand {
            window,
            window_number: None,
            command,
            mouse_flags: None,
        });
        true
    }

    pub fn take_mac_safe_mode_key(
        &self,
        engine_window: EngineWindowId,
        event: &ardia_engine::KeyEvent,
    ) -> bool {
        if self.backend() != ardia_engine::EngineBackend::Mac || !is_mac_safe_mode_key(event) {
            return false;
        }
        let Some(window) = self.engine_windows.get(&engine_window) else {
            return false;
        };
        ardia_telemetry::counts::count("mac_page_safe_mode_taken");
        self.effect(crate::coordinator::ShellEffect::RunCommand {
            window,
            window_number: None,
            command: ardia_ui::keybindings::SAFE_MODE_COMMAND.to_owned(),
            mouse_flags: None,
        });
        true
    }

    pub fn take_linux_page_shortcut(
        &self,
        engine_window: EngineWindowId,
        event: &ardia_engine::KeyEvent,
    ) -> bool {
        if self.backend() != ardia_engine::EngineBackend::Linux {
            return false;
        }
        if event.kind == ardia_engine::KeyEventKind::Up {
            if let Some(released) = crate::linux_page_keys::released_modifier(event.key_code) {
                self.linux_page_holds.lock().release(released);
            }
            return false;
        }
        self.run_page_key(engine_window, event, PageKeyReach::Reserved)
    }

    fn run_page_key(
        &self,
        engine_window: EngineWindowId,
        event: &ardia_engine::KeyEvent,
        reach: PageKeyReach,
    ) -> bool {
        use ardia_engine::EngineBackend;
        use ardia_state::shortcuts::Platform;

        let platform = match self.backend() {
            EngineBackend::Windows => Platform::Windows,
            EngineBackend::Linux => Platform::Linux,
            EngineBackend::Mac => {
                return event.modifiers.contains(ardia_engine::Modifiers::OPTION)
                    && self.take_mac_page_key(engine_window, event, reach);
            }
            EngineBackend::Mock => return false,
        };
        let keys = crate::linux_page_keys::keystrokes(event);
        if keys.is_empty() {
            return false;
        }
        let Some(window) = self.engine_windows.get(&engine_window) else {
            return false;
        };
        let state = self.store().snapshot();
        let Some(kind) = state.window(window.as_str()).map(|shown| shown.kind) else {
            return false;
        };
        let little_ardia = kind == WindowKind::LittleArdia;
        if !page_key_reaches_ardia(
            self.focused_page_full_screen(),
            safe_mode_page_keys(&keys, little_ardia),
        ) {
            return false;
        }
        let Some(command) = ardia_ui::keybindings::page_command_for_keys_on(
            platform,
            &state,
            &keys,
            little_ardia,
            reach,
        ) else {
            return false;
        };
        if platform == Platform::Windows {
            if ardia_ui::keybindings::is_reserved_on(platform, &command) {
                return false;
            }
            ardia_telemetry::counts::count("windows_page_unhandled_shortcuts_taken");
            self.effect(crate::coordinator::ShellEffect::RunCommand {
                window,
                window_number: None,
                command,
                mouse_flags: None,
            });
            return true;
        }
        if reach == PageKeyReach::Unhandled
            && crate::linux_page_keys::chromium_keeps_unhandled(&command)
        {
            return false;
        }
        let hold = self.linux_page_holds.lock().take(event.modifiers);
        ardia_telemetry::counts::count(match reach {
            PageKeyReach::Reserved => "linux_page_shortcuts_taken",
            PageKeyReach::Unhandled => "linux_page_unhandled_shortcuts_taken",
        });
        self.effect(crate::coordinator::ShellEffect::RunPageShortcut {
            window,
            command,
            hold,
        });
        true
    }

    pub fn step_linux_page_hold(&self, hold: u64, step: crate::linux_page_keys::HoldStep) {
        let mut holds = self.linux_page_holds.lock();
        match step {
            crate::linux_page_keys::HoldStep::Activate { window_active } => {
                holds.activate(hold, window_active)
            }
            crate::linux_page_keys::HoldStep::Finish => holds.finish(hold),
        }
    }

    pub fn linux_page_keys_held(&self, binding: ardia_state::shortcuts::Modifiers) -> Option<bool> {
        let held = self.linux_page_holds.lock().active()?;
        Some(crate::linux_page_keys::switcher_keys_held(binding, held))
    }

    pub fn handle_unclaimed_escape(&self, engine_window: EngineWindowId) -> bool {
        let Some(state_window) = self.engine_windows.get(&engine_window) else {
            return false;
        };
        self.handle_unclaimed_escape_in_window(state_window)
    }

    pub fn handle_unclaimed_escape_in_window(&self, state_window: ardia_state::WindowId) -> bool {
        let crate::coordinator::EscapeFacts {
            popup_tab,
            has_gpui,
            chrome_recoverable,
            overlay_generation,
        } = self.escape_facts.get(&state_window).unwrap_or_default();
        let generation = overlay_generation.filter(|_| has_gpui);
        let state = self.store().snapshot();
        let Some(browser) = state.window(state_window.as_str()) else {
            return false;
        };
        if page_escape_feeds_recovery(self.backend(), has_gpui, chrome_recoverable) {
            self.effect(crate::coordinator::ShellEffect::RunCommand {
                window: state_window.clone(),
                window_number: None,
                command: ardia_ui::keybindings::PAGE_ESCAPE_COMMAND.to_owned(),
                mouse_flags: None,
            });
        }
        if let Some(consumed) =
            self.dismiss_popup_on_escape(&state_window, popup_tab, &browser.chrome, generation)
        {
            return consumed;
        }
        if let Some(peek) = state.shown_peek(state_window.as_str()) {
            let peek_tab = peek.tab_id.clone();
            if state
                .tab(peek_tab.as_str())
                .is_some_and(|tab| tab.live.fullscreen)
            {
                return false;
            }
            if state
                .tab(peek_tab.as_str())
                .is_some_and(|tab| tab.live.find.open)
            {
                self.post(move |coordinator| {
                    coordinator.close_find_bar(peek_tab);
                });
                return true;
            }
            if has_gpui {
                self.post(move |coordinator| {
                    let _ = coordinator.for_ui(Some(state_window), "closePeek", None);
                });
            } else {
                self.post(move |coordinator| {
                    let _ = coordinator.dispatch_action(ardia_state::Action::ClosePeek {
                        window: state_window,
                    });
                });
            }
            return true;
        }
        if let Some(active) = state.active_tab(state_window.as_str())
            && active.live.find.open
        {
            let tab_id = active.id.clone();
            self.post(move |coordinator| {
                coordinator.close_find_bar(tab_id);
            });
            return true;
        }
        if browser.kind == WindowKind::LittleArdia {
            return self.escape_closes_little_ardia(state_window);
        }
        false
    }

    fn escape_closes_little_ardia(&self, window: ardia_state::WindowId) -> bool {
        let state = self.store().snapshot();
        if little_ardia_full_screen(&state, &window) != Some(false) {
            return false;
        }
        let Some(bridge) = self.bridge.try_lock() else {
            self.post(move |coordinator| {
                let state = coordinator.store().snapshot();
                let waits = little_ardia_ask_waits(&coordinator.bridge.lock(), &state, &window);
                if waits == Some(false) {
                    coordinator.close_little_ardia_on_escape(window);
                }
            });
            return true;
        };
        let waits = little_ardia_ask_waits(&bridge, &state, &window);
        drop(bridge);
        if waits != Some(false) {
            return false;
        }
        self.post(move |coordinator| coordinator.close_little_ardia_on_escape(window));
        true
    }

    fn close_little_ardia_on_escape(&self, window: ardia_state::WindowId) {
        ardia_telemetry::counts::count("little_ardia_escape_closes");
        ardia_ui::host::UiHost::request_window_close(self, window);
    }

    fn close_find_bar(&self, tab: ardia_state::TabId) {
        let find = self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .map(|entry| entry.live.find.clone())
            .unwrap_or_default();
        ardia_ui::host::UiHost::send(self, ardia_ui::HostCommand::StopFinding(tab.clone()));
        self.forget_find_field(&tab);
        self.dispatch_quietly(ardia_state::Action::SetFind {
            tab,
            find: ardia_state::tabs::FindState {
                open: false,
                count: None,
                active: 0,
                ..find
            },
        });
    }
    pub fn popups_open_as_tabs(&self) -> bool {
        let state = self.store().snapshot();
        let front = state
            .focus_order
            .first()
            .and_then(|id| state.window(id.as_str()))
            .map(|w| w.kind);
        popups_open_as_tabs_in(state.settings.popups_open_as_tabs, front)
    }

    pub fn focused_page_full_screen(&self) -> bool {
        let state = self.store().snapshot();
        state
            .focus_order
            .first()
            .is_some_and(|window| state.fullscreen_tab(window.as_str()).is_some())
    }

    pub fn window_for_new_tabs(&self, profile: Option<EngineProfileId>) -> Option<EngineWindowId> {
        self.windows_for_new_tabs(profile)
            .iter()
            .filter_map(|window| self.engine_windows.left(window))
            .find(|window| !self.closing_engine_windows.contains_key(window))
    }

    fn windows_for_new_tabs(&self, profile: Option<EngineProfileId>) -> Vec<WindowId> {
        let state = self.store().snapshot();
        let profiles = &self.engine_profiles;
        let owner = profile.and_then(|profile| profiles.owner(profile));
        if profile.is_some() && owner.is_none() {
            return Vec::new();
        }
        state
            .focus_order
            .iter()
            .chain(state.window_order.iter())
            .filter_map(|id| state.window(id.as_str()))
            .filter(|w| match &owner {
                None => w.kind == WindowKind::Main,
                Some(ProfileOwner::Private(_)) => {
                    w.kind == WindowKind::Incognito && profiles.engine_of(&w.profile_id) == profile
                }
                Some(ProfileOwner::Regular(owner)) => {
                    w.kind == WindowKind::Main
                        && (&w.profile_id == owner
                            || profiles.engine_of(&w.profile_id) == profile
                            || (!w.profile_id.is_incognito()
                                && state.profiles.contains_key(owner)
                                && state.profiles.contains_key(&w.profile_id)
                                && crate::reconcile::canonical_profile_folder(
                                    &state,
                                    &w.profile_id,
                                ) == crate::reconcile::canonical_profile_folder(&state, owner))
                            || !state.view_tabs(w.id.as_str(), Some(owner)).is_empty())
                }
            })
            .map(|w| w.id.clone())
            .collect()
    }

    pub fn engine_window_closing(&self, window: EngineWindowId) {
        if self.engine_windows.get(&window).is_some() {
            self.closing_engine_windows
                .insert(window, crate::counted::token());
        }
    }

    pub fn command_enabled(&self, command: &str, arg: Option<&str>) -> bool {
        let state = self.shown_state();
        let window = self.command_window(&state);
        let marks = self.menu_marks(&state);
        self.command_enabled_in(&state, window.as_ref(), &marks, command, arg)
    }

    pub(crate) fn command_enabled_in(
        &self,
        state: &ardia_state::BrowserState,
        window: Option<&WindowId>,
        marks: &crate::menu_marks::MenuMarks,
        command: &str,
        arg: Option<&str>,
    ) -> bool {
        let peek = window
            .and_then(|w| state.shown_peek(w.as_str()))
            .and_then(|card| state.tab(card.tab_id.as_str()))
            .filter(|_| {
                ardia_state::commands::Command::from_key(command).is_some_and(|c| c.acts_on_peek())
            });
        let tab = peek.or_else(|| window.and_then(|w| state.active_tab(w.as_str())));
        if crate::app_commands::is_settings_menu_command(command, arg) && self.settings_is_key() {
            return true;
        }
        if marks.is_disabled(command, arg) {
            return false;
        }
        match command {
            "noop" => false,
            "addFolderToSidebar" | "restoreArcFolders" => window
                .and_then(|id| state.window(id.as_str()))
                .is_some_and(|window| window.kind.shows_sidebar()),
            "togglePin" if arg == Some("tile") => {
                tab.is_some_and(|t| t.pin.as_ref().is_some_and(|pin| !pin.is_tile()))
            }
            "reopenClosedTab" => state.newest_closed(window).is_some(),
            "reopenClosedWindow" => {
                crate::menu_bridge::newest_closed_window_in(state, window).is_some()
            }
            "clearRecentlyClosed" => {
                !ardia_state::closed::recently_closed_to_clear(state, window).is_empty()
            }
            "closeTab" | "duplicateTab" | "togglePin" | "togglePinnedRow" | "reload"
            | "forceReload" | "stop" | "copyUrl" | "copyUrlAsMarkdown" | "share" | "toggleMute"
            | "findInPage" | "zoomIn" | "zoomOut" | "zoomReset" | "devTools" | "toggleDevTools"
            | "viewSource" | "print" | "savePage" => tab.is_some(),
            "installPageAsApp" => tab.is_some_and(|t| {
                !t.profile_id.is_incognito()
                    && self.internal_page_of(&t.id).is_none()
                    && (t.url.starts_with("http://") || t.url.starts_with("https://"))
            }),
            "openInApp" => tab.is_some_and(|t| {
                !t.profile_id.is_incognito() && self.shown_installed_app(&t.id).is_some()
            }),
            "capture" | "captureVisiblePage" => tab.is_some_and(|t| {
                crate::capture::captures_frames(&t.url) && self.engine_tab(&t.id).is_some()
            }),
            "captureFullPage" => tab.is_some_and(|t| {
                crate::capture::captures_page(&t.url) && self.engine_tab(&t.id).is_some()
            }),
            "back" => {
                tab.is_some_and(|t| ardia_ui::content::nav_buttons::history_of(state, t, self).back)
            }
            "forward" => tab.is_some_and(|t| t.live.can_go_forward),
            "returnToPinnedUrl" => tab.is_some_and(|t| ardia_state::actions::left_home(t)),
            "toggleReader" => tab.is_some_and(|t| {
                let reader = self.reader_status_of(&t.id);
                reader.active || reader.available
            }),
            "closeTabGroup" => tab.is_some_and(|t| state.group_of(t.id.as_str()).is_some()),
            "switchProfile" => arg.is_some_and(|profile| state.profile(profile).is_some()),
            "nextProfile" | "previousProfile" => state.profile_order.len() > 1,
            "findNext" | "findPrevious" => tab.is_some_and(|t| !t.live.find.query.is_empty()),
            "togglePageEngine" => tab
                .is_some_and(|t| ardia_state::engines::switchable_engine(&state.settings, &t.url)),
            "toggleAdaptiveDarkModeForSite" => tab.is_some_and(|t| {
                ardia_ui::site::model::adaptive_dark_offered(
                    state,
                    t,
                    state.app_dark(self.system_dark()),
                )
            }),
            _ => true,
        }
    }
}

#[cfg(test)]
mod safe_mode_key_tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|key| (*key).to_owned()).collect()
    }

    #[test]
    fn the_safe_mode_chord_reaches_ardia_over_a_full_screen_page_with_no_plugin_chrome() {
        let chord = keys(&["ctrl-alt-shift-r"]);
        assert!(safe_mode_page_keys(&chord, false));
        assert!(safe_mode_page_keys(&keys(&["CTRL-ALT-SHIFT-R"]), false));
        assert!(page_key_reaches_ardia(
            true,
            safe_mode_page_keys(&chord, false)
        ));
        assert!(page_key_reaches_ardia(
            false,
            safe_mode_page_keys(&chord, false)
        ));
        let other = keys(&["ctrl-t"]);
        assert!(!safe_mode_page_keys(&other, false));
        assert!(
            !page_key_reaches_ardia(true, safe_mode_page_keys(&other, false)),
            "every other shortcut still belongs to a full screen page"
        );
        assert!(page_key_reaches_ardia(false, false));
        assert!(
            !safe_mode_page_keys(&chord, true),
            "Little Ardia has no plugin chrome to recover"
        );
        assert!(page_full_screen_chords().contains(&mac_safe_mode_chord()));
    }
}

#[cfg(test)]
mod popup_tests {
    use super::*;

    #[test]
    fn pop_ups_open_as_tabs_only_when_chosen_and_never_from_little_ardia() {
        assert!(!popups_open_as_tabs_in(false, Some(WindowKind::Main)));
        assert!(popups_open_as_tabs_in(true, Some(WindowKind::Main)));
        assert!(popups_open_as_tabs_in(true, None));
        assert!(popups_open_as_tabs_in(true, Some(WindowKind::Incognito)));
        assert!(!popups_open_as_tabs_in(true, Some(WindowKind::LittleArdia)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_down(key_code: u16, characters: &str) -> ardia_engine::KeyEvent {
        ardia_engine::KeyEvent {
            kind: ardia_engine::KeyEventKind::Down,
            key_code,
            modifiers: ardia_engine::Modifiers::NONE,
            characters: characters.into(),
            characters_ignoring_modifiers: characters.into(),
            is_repeat: false,
        }
    }

    #[test]
    fn a_linux_five_key_never_counts_as_escape_but_its_virtual_escape_does() {
        use ardia_engine::EngineBackend;
        for backend in [EngineBackend::Linux, EngineBackend::Windows] {
            assert!(
                !is_unmodified_escape(backend, &key_down(53, "5")),
                "{backend:?}: virtual key 53 is the 5 key"
            );
            assert!(is_unmodified_escape(backend, &key_down(0x1b, "")));
            assert!(is_unmodified_escape(backend, &key_down(0, "\u{1b}")));
        }
        assert!(is_unmodified_escape(EngineBackend::Mac, &key_down(53, "")));
        assert!(!is_unmodified_escape(
            EngineBackend::Mac,
            &key_down(0x1b, "5")
        ));
        let mut shifted = key_down(0x1b, "\u{1b}");
        shifted.modifiers = ardia_engine::Modifiers::SHIFT;
        assert!(!is_unmodified_escape(EngineBackend::Linux, &shifted));
    }

    #[test]
    fn a_windows_page_escape_is_counted_once_by_the_key_hook_not_again_here() {
        use ardia_engine::EngineBackend;
        assert!(page_escape_feeds_recovery(EngineBackend::Mac, true, true));
        assert!(page_escape_feeds_recovery(EngineBackend::Linux, true, true));
        assert!(!page_escape_feeds_recovery(
            EngineBackend::Windows,
            true,
            true
        ));
        assert!(!page_escape_feeds_recovery(
            EngineBackend::Linux,
            true,
            false
        ));
        assert!(!page_escape_feeds_recovery(
            EngineBackend::Linux,
            false,
            true
        ));
    }

    fn started_app(launch: &str) -> (std::sync::Arc<AppCoordinator>, WindowId) {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch(launch),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let window = app
            .store()
            .snapshot()
            .window_order
            .first()
            .cloned()
            .expect("window");
        (app, window)
    }

    #[test]
    fn a_new_normal_browser_gets_its_own_window_when_the_front_one_already_hosts_its_profile() {
        let (app, window) = started_app("normal-browser-window");
        let tab = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://hosted.example/".into()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("tab");
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        let engine = app.engine().expect("engine");
        let engine_window = app.engine_window(&window).expect("engine window");
        let profile = engine
            .tab_info(app.engine_tab(&tab).expect("engine tab"))
            .unwrap()
            .profile
            .expect("profile");
        assert_eq!(app.window_for_new_tabs(Some(profile)), Some(engine_window));
        assert!(app.window_hosts_engine_profile(engine_window, profile));
        let policy = AppPolicy::new(std::sync::Arc::downgrade(&app), Vec::new());
        assert_eq!(
            policy.new_browser_window(Some(profile), NewBrowserKind::Normal),
            NewBrowserWindow::Create,
            "ArdiaCore refuses a second browser of one profile in a window, so reusing it would fall back to a raw Chromium window"
        );
        assert_eq!(
            policy.new_browser_window(None, NewBrowserKind::Normal),
            NewBrowserWindow::Create
        );
        assert_eq!(
            policy.new_browser_window(Some(profile), NewBrowserKind::App),
            NewBrowserWindow::Refuse
        );
    }

    #[test]
    fn a_popup_passes_over_an_attaching_front_window_and_a_new_browser_does_not() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let (app, window) = started_app("attaching-front-window");
        app.dispatch_action(ardia_state::Action::NewTab {
            window: window.clone(),
            tab: ardia_state::actions::NewTab {
                url: Some("https://hosted.example/".into()),
                ..ardia_state::actions::NewTab::default()
            },
        })
        .unwrap();
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        let engine_window = app.engine_window(&window).expect("engine window");
        let profile = app
            .engine_profile(&ardia_state::ProfileId::default_profile())
            .expect("engine profile");
        app.dispatch_action(ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("popupsOpenAsTabs", true),
            from_sync: false,
        })
        .unwrap();
        let attaching = app
            .dispatch_action(ardia_state::Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap()
            .window
            .expect("a second window");
        assert_eq!(
            app.store().snapshot().focus_order.first(),
            Some(&attaching),
            "the new window is in front"
        );
        app.bridge.lock().windows.remove_left(&attaching);
        let policy = AppPolicy::new(std::sync::Arc::downgrade(&app), Vec::new());
        assert_eq!(
            policy.new_browser_window(Some(profile), NewBrowserKind::Popup),
            NewBrowserWindow::Use(engine_window),
            "a popup set to open as a tab joins the window that can take it"
        );
        app.bridge.lock().tabs.clear();
        assert!(
            !app.window_hosts_engine_profile(engine_window, profile),
            "nothing bound in the older window says it hosts the profile"
        );
        assert_eq!(
            policy.new_browser_window(Some(profile), NewBrowserKind::Normal),
            NewBrowserWindow::Create,
            "a new browser never joins an older window, even one whose page has yet to bind"
        );
    }

    #[test]
    fn new_tab_placement_and_window_closing_never_give_up_while_the_bridge_is_busy() {
        let (app, window) = started_app("busy-bridge-new-tabs");
        let tab = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://hosted.example/".into()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("tab");
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        let engine = app.engine().expect("engine");
        let engine_window = app.engine_window(&window).expect("engine window");
        let profile = engine
            .tab_info(app.engine_tab(&tab).expect("engine tab"))
            .unwrap()
            .profile
            .expect("profile");
        let busy = app.bridge.lock();
        assert_eq!(
            app.window_for_new_tabs(Some(profile)),
            Some(engine_window),
            "a page-opened tab lands in the front window even while a reconcile holds the bridge"
        );
        assert_eq!(app.window_for_new_tabs(None), Some(engine_window));
        assert!(app.window_hosts_engine_profile(engine_window, profile));
        app.engine_window_closing(engine_window);
        drop(busy);
        assert!(
            app.bridge
                .lock()
                .closing_windows
                .contains_key(&engine_window),
            "a window the engine closes while the bridge is busy is still marked closing"
        );
    }

    #[test]
    fn escape_closes_a_peek_and_dismisses_an_extension_popup_while_the_bridge_is_busy() {
        let (app, window) = started_app("busy-bridge-escape");
        let source = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://source.example/".into()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("source tab");
        app.dispatch_action(ardia_state::Action::OpenPeek {
            window: window.clone(),
            url: "https://peek.example/article".into(),
            source: Some(source.clone()),
        })
        .unwrap();
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        let engine_window = app.engine_window(&window).expect("engine window");
        let busy = app.bridge.lock();
        assert!(
            app.handle_unclaimed_escape(engine_window),
            "an Escape the page left closes the Peek even while a reconcile holds the bridge"
        );
        drop(busy);
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        assert!(app.store().snapshot().shown_peek(window.as_str()).is_none());
        let popup = EngineTabId::from_raw(4242).unwrap();
        {
            let mut bridge = app.bridge.lock();
            bridge.popups.insert(
                window.clone(),
                crate::extensions::PopupEntry {
                    extension_id: "sample".into(),
                    anchor: None,
                    name: "Sample".into(),
                    engine_tab: popup,
                    opened_on: source,
                    size: (200.0, 300.0),
                    content_scale: None,
                    sized: true,
                },
            );
            bridge.mirror_escape_facts(&window);
        }
        let busy = app.bridge.lock();
        assert_eq!(
            app.escape_facts
                .get(&window)
                .and_then(|facts| facts.popup_tab),
            Some(popup),
            "the popup an Escape would dismiss is readable without the bridge"
        );
        assert!(app.handle_unclaimed_escape_in_window(window.clone()));
        drop(busy);
        for _ in 0..24 {
            if app.pump().rounds == 0 && app.poll_parked() == 0 {
                break;
            }
        }
        assert!(
            !app.bridge.lock().popups.contains_key(&window),
            "the Escape taken while the bridge was busy closes the popup once it is free"
        );
        assert_eq!(
            app.escape_facts
                .get(&window)
                .and_then(|facts| facts.popup_tab),
            None
        );
    }

    fn go_back_enabled(app: &AppCoordinator, window: &WindowId) -> bool {
        app.command_enabled_in(
            &app.store().snapshot(),
            Some(window),
            &crate::menu_marks::MenuMarks::default(),
            "back",
            None,
        )
    }

    #[test]
    fn go_back_is_enabled_when_back_closes_a_shown_or_expanded_peek() {
        let (app, window) = started_app("peek-back-menu");
        let source = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://source.example/".into()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("source tab");
        assert!(!go_back_enabled(&app, &window));
        let peek = app
            .dispatch_action(ardia_state::Action::OpenPeek {
                window: window.clone(),
                url: "https://peek.example/article".into(),
                source: Some(source),
            })
            .unwrap()
            .tab
            .expect("peek tab");
        assert!(go_back_enabled(&app, &window));
        app.dispatch_action(ardia_state::Action::PromotePeek {
            window: window.clone(),
        })
        .unwrap();
        let state = app.store().snapshot();
        assert_eq!(
            state.active_tab(window.as_str()).map(|t| t.id.clone()),
            Some(peek.clone())
        );
        assert!(!state.tab(peek.as_str()).expect("expanded").live.can_go_back);
        assert!(go_back_enabled(&app, &window));
    }

    #[test]
    fn return_to_pinned_url_refuses_a_blank_home() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("pin-blank-home"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let window = app
            .store()
            .snapshot()
            .window_order
            .first()
            .cloned()
            .expect("window");
        let page = "https://mail.example/inbox";
        let pinned = app
            .dispatch_action(ardia_state::Action::NewTab {
                window,
                tab: ardia_state::actions::NewTab {
                    url: Some(page.into()),
                    pin: Some(ardia_state::model::TabPin::TILE),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("pinned tab");
        let mut state = (*app.store().snapshot()).clone();
        std::sync::Arc::make_mut(
            std::sync::Arc::make_mut(&mut state.tabs)
                .get_mut(&pinned)
                .unwrap(),
        )
        .pinned_url = Some(ardia_state::tabs::BLANK_ADDRESS.into());
        app.store().replace(state);

        assert!(
            app.dispatch_action(ardia_state::Action::ReturnToPinnedUrl {
                tab: pinned.clone()
            })
            .is_err()
        );
        let state = app.store().snapshot();
        assert_eq!(state.tab(pinned.as_str()).unwrap().url, page);
    }

    #[test]
    fn return_to_pinned_url_menu_command_uses_alias_aware_same_page() {
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("pin-menu"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let window = app
            .store()
            .snapshot()
            .window_order
            .first()
            .cloned()
            .expect("window");
        let pinned = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("ardia://flags".into()),
                    pin: Some(ardia_state::model::TabPin::TILE),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("pinned tab");
        app.dispatch_action(ardia_state::Action::UpdatePage {
            tab: pinned.clone(),
            update: ardia_state::actions::PageUpdate {
                url: Some("chrome://flags/".into()),
                ..ardia_state::actions::PageUpdate::default()
            },
        })
        .unwrap();
        let marks = crate::menu_marks::MenuMarks::default();
        assert!(!app.command_enabled_in(
            &app.store().snapshot(),
            Some(&window),
            &marks,
            "returnToPinnedUrl",
            None,
        ));
        app.dispatch_action(ardia_state::Action::UpdatePage {
            tab: pinned,
            update: ardia_state::actions::PageUpdate {
                url: Some("chrome://settings/cookies".into()),
                ..ardia_state::actions::PageUpdate::default()
            },
        })
        .unwrap();
        assert!(app.command_enabled_in(
            &app.store().snapshot(),
            Some(&window),
            &marks,
            "returnToPinnedUrl",
            None,
        ));
    }

    #[test]
    fn install_page_as_app_policy_matches_installable_pages() {
        let _scope = crate::control_scope::ControlScope::isolated();
        let store = std::sync::Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("install-policy"),
        ));
        let engine: std::sync::Arc<dyn ardia_engine::BrowserEngine> =
            std::sync::Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let window = app
            .store()
            .snapshot()
            .window_order
            .first()
            .cloned()
            .expect("window");
        let marks = crate::menu_marks::MenuMarks::default();
        let web = app
            .dispatch_action(ardia_state::Action::NewTab {
                window: window.clone(),
                tab: ardia_state::actions::NewTab {
                    url: Some("https://example.com".into()),
                    ..ardia_state::actions::NewTab::default()
                },
            })
            .unwrap()
            .tab
            .expect("web tab");
        assert!(app.command_enabled_in(
            &app.store().snapshot(),
            Some(&window),
            &marks,
            "installPageAsApp",
            None,
        ));
        app.dispatch_action(ardia_state::Action::Navigate {
            tab: web,
            input: "ardia://history".into(),
        })
        .unwrap();
        assert!(!app.command_enabled_in(
            &app.store().snapshot(),
            Some(&window),
            &marks,
            "installPageAsApp",
            None,
        ));
        let incognito = app
            .dispatch_action(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Incognito,
                profile: None,
                url: Some("https://example.com".into()),
                frame: None,
            })
            .unwrap()
            .window
            .expect("incognito window");
        assert!(!app.command_enabled_in(
            &app.store().snapshot(),
            Some(&incognito),
            &marks,
            "installPageAsApp",
            None,
        ));
        let incognito_tab = app
            .store()
            .snapshot()
            .tabs
            .values()
            .find(|t| t.window_id == incognito)
            .map(|t| t.id.clone())
            .expect("incognito tab");
        assert!(
            app.run_page_command(&incognito_tab, ardia_ui::PageCommand::InstallPageAsApp)
                .is_err()
        );
        assert!(!app.command_enabled_in(
            &app.store().snapshot(),
            Some(&incognito),
            &marks,
            "openInApp",
            None,
        ));
        assert!(
            app.run_page_command(&incognito_tab, ardia_ui::PageCommand::OpenInApp)
                .is_err(),
            "an incognito page never reaches the engine's reparent command"
        );
    }

    #[test]
    fn window_cycle_claimed_tracks_rebound_backtick_and_layout_keys() {
        use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
        use ardia_state::shortcuts::{
            Key, Modifiers, Platform, Shortcut, ShortcutMap, default_sources, set_override,
        };

        let sources = default_sources(Platform::Mac, &[]);
        let defaults = ShortcutMap::resolve(&sources, &Default::default());
        assert_eq!(window_cycle_claimed(&defaults, Some('`')), (false, false));

        let mut overrides = Default::default();
        set_override(
            &mut overrides,
            SWITCHER_FORWARD,
            Some(&Shortcut::new(Key::Char('`'), Modifiers::COMMAND)),
        );
        let forward_only = ShortcutMap::resolve(&sources, &overrides);
        assert_eq!(
            window_cycle_claimed(&forward_only, Some('`')),
            (true, false)
        );

        set_override(
            &mut overrides,
            SWITCHER_BACKWARD,
            Some(&Shortcut::new(
                Key::Char('`'),
                Modifiers {
                    command: true,
                    shift: true,
                    ..Modifiers::NONE
                },
            )),
        );
        let both = ShortcutMap::resolve(&sources, &overrides);
        assert_eq!(window_cycle_claimed(&both, Some('`')), (true, true));

        let mut iso_overrides = Default::default();
        set_override(
            &mut iso_overrides,
            SWITCHER_FORWARD,
            Some(&Shortcut::new(Key::Char('§'), Modifiers::COMMAND)),
        );
        let iso = ShortcutMap::resolve(&sources, &iso_overrides);
        assert_eq!(window_cycle_claimed(&iso, Some('`')), (false, false));
        assert_eq!(window_cycle_claimed(&iso, Some('§')), (true, false));
    }

    #[test]
    fn mac_key_event_shortcut_normalizes_backtab_shifted_symbols_and_function_keys() {
        use ardia_engine::{KeyEvent, KeyEventKind, Modifiers as EngineModifiers};
        use ardia_state::shortcuts::{Key, Modifiers, Shortcut};

        let key = |characters: &str, modifiers| KeyEvent {
            kind: KeyEventKind::Down,
            characters_ignoring_modifiers: characters.to_owned(),
            modifiers,
            ..KeyEvent::default()
        };
        assert_eq!(
            mac_key_event_shortcut(&key("\u{19}", EngineModifiers::CONTROL)),
            Some(Shortcut::new(
                Key::Tab,
                Modifiers {
                    control: true,
                    shift: true,
                    ..Modifiers::NONE
                },
            ))
        );
        assert_eq!(
            mac_key_event_shortcut(&key(
                "\u{F703}",
                EngineModifiers::COMMAND | EngineModifiers::OPTION | EngineModifiers::FUNCTION
            )),
            Some(Shortcut::new(
                Key::Right,
                Modifiers {
                    command: true,
                    option: true,
                    ..Modifiers::NONE
                },
            ))
        );
        assert_eq!(
            mac_key_event_shortcut(&key("\u{F709}", EngineModifiers::FUNCTION)),
            Some(Shortcut::new(Key::Function(6), Modifiers::NONE))
        );
        assert_eq!(
            mac_key_event_shortcut(&key("", EngineModifiers::COMMAND)),
            None
        );
    }
}
