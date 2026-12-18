use ardia_state::actions::{Action, NewTab};
use ardia_state::commands::Command;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{BrowserState, EntryId, ProfileId, TabId, WindowId};
use serde_json::Value;

use crate::coordinator::{AppCoordinator, ShellEffect};

mod commands;
#[cfg(target_os = "macos")]
#[path = "menu_bridge/macos/mod.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
#[path = "menu_bridge/portable.rs"]
mod native;

pub const IDC_VIEW_SOURCE: i32 = 35002;
pub const IDC_PRINT: i32 = 35003;
pub const IDC_SAVE_PAGE: i32 = 35004;
pub const IDC_BASIC_PRINT: i32 = 35007;
pub const IDC_TASK_MANAGER: i32 = 40006;
pub const IDC_INSTALL_PWA: i32 = 40254;
pub const IDC_OPEN_IN_PWA_WINDOW: i32 = 34055;
pub const IDC_CARET_BROWSING_TOGGLE: i32 = 40260;

pub const RELEASE_NOTES_URL: &str = "https://ardia.dev/release-notes";
pub const REPORT_PROBLEM_URL: &str = "https://github.com/ardia-browser/ardia/issues/new";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BridgeCommand {
    App(Command),
    About,
    ToggleKeepOnTop,
    UndoAction,
    RedoAction,
    CheckForUpdates,
    RestartArdia,
}

impl BridgeCommand {
    fn parse(id: &str) -> Option<Self> {
        match id {
            "quit" => Some(Self::App(Command::Quit)),
            "closeWindow" => Some(Self::App(Command::CloseWindow)),
            "about" => Some(Self::About),
            "toggleKeepOnTop" => Some(Self::ToggleKeepOnTop),
            "undo" | "std:undo:" => Some(Self::UndoAction),
            "redo" | "std:redo:" => Some(Self::RedoAction),
            "checkForUpdates" => Some(Self::CheckForUpdates),
            ardia_ui::window::page_overlays::RESTART_ARDIA => Some(Self::RestartArdia),
            other => Command::from_key(other).map(Self::App),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandOutcome {
    Ran,
    ForUi,
}

pub const RECENTLY_CLOSED_SHOWN: usize = 10;

pub fn closed_window_title(tabs: usize) -> String {
    match tabs {
        0 => "Window (Pinned Tabs)".to_owned(),
        1 => "Window (1 Tab)".to_owned(),
        count => format!("Window ({count} Tabs)"),
    }
}

pub(crate) fn newest_closed_window_in<'a>(
    state: &'a ardia_state::BrowserState,
    window: Option<&WindowId>,
) -> Option<&'a EntryId> {
    let listed = closed_profile_filter(state, window);
    state
        .closed
        .windows
        .iter()
        .rev()
        .find(|closed| listed(closed.window.profile_id.as_ref(), None))
        .map(|closed| &closed.id)
}

fn closed_profile_filter<'a>(
    state: &'a BrowserState,
    window: Option<&WindowId>,
) -> impl Fn(Option<&ProfileId>, Option<&WindowId>) -> bool + 'a {
    let target = window.and_then(|id| state.window(id.as_str()));
    let every_profile =
        target.is_none_or(|w| w.kind == WindowKind::Incognito || w.profile_id.is_incognito());
    move |profile, closed_in| {
        !profile.is_some_and(ProfileId::is_incognito)
            && (every_profile
                || target.is_some_and(|w| state.lists_closed_in(w, profile, closed_in)))
    }
}

pub fn recently_closed_in(
    state: &BrowserState,
    window: Option<&WindowId>,
) -> Vec<(EntryId, String)> {
    let listed = closed_profile_filter(state, window);
    let mut entries: Vec<(ardia_state::Millis, EntryId, String)> = Vec::new();
    for closed in state.closed.tabs.iter() {
        let profile = &closed.tab.profile_id;
        if !listed(Some(profile), Some(&closed.window_id)) {
            continue;
        }
        let title = if closed.tab.title.is_empty() {
            let mut shown = ardia_state::tabs::Tab::new(
                TabId::new(closed.id.as_str()),
                closed.window_id.clone(),
                profile.clone(),
                &closed.tab.url,
                0,
            );
            shown.custom_title = closed.tab.custom_title.clone();
            shown.label()
        } else {
            closed.tab.title.clone()
        };
        entries.push((closed.closed_at, closed.id.clone(), title));
    }
    for closed in state.closed.windows.iter() {
        let profile = closed.window.profile_id.as_ref();
        if !listed(profile, None) {
            continue;
        }
        entries.push((
            closed.closed_at,
            closed.id.clone(),
            closed_window_title(closed.tabs.len()),
        ));
    }
    entries.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    entries
        .into_iter()
        .take(RECENTLY_CLOSED_SHOWN)
        .map(|(_, id, title)| (id, title))
        .collect()
}

pub const RECENTLY_CLOSED_GROUPS_SHOWN: usize = 10;

fn tabs_word(count: usize) -> String {
    if count == 1 {
        "1 Tab".to_owned()
    } else {
        format!("{count} Tabs")
    }
}

pub fn recently_closed_groups_in(
    state: &BrowserState,
    window: Option<&WindowId>,
) -> Vec<(EntryId, String)> {
    let target = window.and_then(|id| state.window(id.as_str()));
    let every_profile = target.is_none_or(|w| w.kind == WindowKind::Incognito);
    let mut groups: Vec<_> = state
        .closed
        .groups
        .iter()
        .filter(|closed| {
            every_profile || target.is_some_and(|w| state.lists_closed_group_in(w, closed))
        })
        .collect();
    groups.sort_by_key(|closed| std::cmp::Reverse(closed.closed_at));
    groups
        .into_iter()
        .take(RECENTLY_CLOSED_GROUPS_SHOWN)
        .map(|closed| {
            (
                closed.id.clone(),
                format!("{} ({})", closed.group.name, tabs_word(closed.tabs.len())),
            )
        })
        .collect()
}

pub fn focused_window(state: &BrowserState) -> Option<WindowId> {
    state
        .focus_order
        .iter()
        .chain(state.window_order.iter().rev())
        .find(|id| state.window(id.as_str()).is_some_and(|w| w.kind.has_tabs()))
        .cloned()
}

fn profile_neighbor(state: &BrowserState, current: &ProfileId, step: isize) -> Option<ProfileId> {
    let order = &state.profile_order;
    let at = order.iter().position(|p| p == current)? as isize;
    let len = order.len() as isize;
    (len > 1).then(|| order[(at + step).rem_euclid(len) as usize].clone())
}

impl AppCoordinator {
    pub fn focused_window(&self) -> Option<WindowId> {
        focused_window(&self.store().snapshot())
    }

    pub fn active_tab(&self) -> Option<TabId> {
        let state = self.store().snapshot();
        let window = focused_window(&state)?;
        state.active_tab(window.as_str()).map(|t| t.id.clone())
    }

    fn chrome_command(
        &self,
        window: Option<WindowId>,
        command: i32,
    ) -> Result<CommandOutcome, String> {
        let state = self.store().snapshot();
        let window = window.ok_or("there's no window")?;
        let win = state.window(window.as_str()).ok_or("there's no window")?;
        let (Some(engine), Some(engine_window), Some(engine_profile)) = (
            self.engine(),
            self.engine_window(&window),
            self.engine_profile(&win.profile_id),
        ) else {
            return Err("the page isn't open in the engine".into());
        };
        match engine.execute_chrome_command(engine_window, command, engine_profile) {
            Ok(true) => Ok(CommandOutcome::Ran),
            Ok(false) => Err("the window can't do that right now".into()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn toggle_setting(&self, key: &str) -> Result<CommandOutcome, String> {
        let current = self
            .store()
            .snapshot()
            .settings
            .get(key)
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        self.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set(key, !current),
            from_sync: false,
        })
        .map(|_| CommandOutcome::Ran)
        .map_err(|e| e.to_string())
    }

    fn choose_setting(&self, key: &str, arg: Option<&str>) -> Result<CommandOutcome, String> {
        let value = arg.ok_or_else(|| format!("{key} needs a choice"))?;
        self.dispatch_action(Action::UpdateSettings {
            patch: SettingsPatch::new().set(key, Value::from(value)),
            from_sync: false,
        })
        .map(|_| CommandOutcome::Ran)
        .map_err(|e| e.to_string())
    }

    pub(crate) fn for_ui(
        &self,
        window: Option<WindowId>,
        command: &str,
        arg: Option<&str>,
    ) -> Result<CommandOutcome, String> {
        let window = window.ok_or("there's no window to show it in")?;
        let name = match arg {
            Some(arg) => format!("command:{command}:{arg}"),
            None => format!("command:{command}"),
        };
        self.dispatch_quietly(Action::SetPopover {
            window,
            popover: Some(Popover::Custom(name)),
        });
        Ok(CommandOutcome::ForUi)
    }

    fn toggle_popover(&self, window: WindowId, popover: Popover) -> Result<CommandOutcome, String> {
        let shown = self
            .store()
            .snapshot()
            .window(window.as_str())
            .and_then(|w| w.chrome.popover.clone());
        let next = (shown.as_ref() != Some(&popover)).then_some(popover);
        self.dispatch_quietly(Action::SetPopover {
            window,
            popover: next,
        });
        Ok(CommandOutcome::Ran)
    }

    pub fn copy_text(&self, text: String) {
        self.effect(ShellEffect::Copy(text));
    }

    pub fn diagnostics(&self) -> String {
        let state = self.store().snapshot();
        format!(
            "Ardia {}\nengine: {:?}\nwindows: {}\ntabs: {}\nprofiles: {}\n{}",
            crate::cli::current_app_version(),
            self.backend(),
            state.windows.len(),
            state.tabs.len(),
            state.profiles.len(),
            self.bridge.lock().media.webkit_faults.line()
        )
    }

    fn dismiss_command_bar_to_close(&self, window: WindowId) {
        ardia_telemetry::counts::count("close_tab_menu_dismissed_command_bar");
        if self.gpui_window(&window).is_some() {
            self.effect(ShellEffect::RunCommand {
                window,
                window_number: None,
                command: "closeTab".into(),
                mouse_flags: None,
            });
        } else {
            self.dispatch_quietly(Action::SetCommandBar {
                window,
                state: ardia_state::windows::CommandBarState::default(),
            });
        }
    }

    pub fn check_for_updates_now(&self) {
        crate::updater::check_for_updates_from_menu(self);
    }

    fn open_in_tab(&self, url: &str) -> Result<(), String> {
        self.open_in_tab_of(None, url)
    }

    pub(crate) fn open_in_tab_of(&self, window: Option<WindowId>, url: &str) -> Result<(), String> {
        let shown = window.filter(|w| {
            self.store()
                .snapshot()
                .window(w.as_str())
                .is_some_and(|w| w.kind == WindowKind::Main || w.kind == WindowKind::Incognito)
        });
        match shown.or_else(|| self.focused_window()) {
            Some(window) => self
                .dispatch_action(Action::NewTab {
                    window,
                    tab: NewTab {
                        url: Some(url.to_owned()),
                        ..NewTab::default()
                    },
                })
                .map(|_| ())
                .map_err(|e| e.to_string()),
            None => self
                .dispatch_action(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some(url.to_owned()),
                    frame: None,
                })
                .map(|_| ())
                .map_err(|e| e.to_string()),
        }
    }

    pub(crate) fn share_url(&self, tab: &TabId, url: &str) {
        if native::share_url(self, tab, url) {
            return;
        }
        if let Some(window) = self.window_of(tab) {
            self.dispatch_quietly(Action::SetPopover {
                window,
                popover: Some(Popover::Share),
            });
        }
    }

    pub fn recently_closed(&self) -> Vec<(EntryId, String)> {
        let state = self.store().snapshot();
        recently_closed_in(&state, focused_window(&state).as_ref())
    }
}

#[cfg(test)]
mod tests;
