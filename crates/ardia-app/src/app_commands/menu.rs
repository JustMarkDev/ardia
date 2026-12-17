use ardia_state::commands::Command;
use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use ardia_ui::UtilityWindowKind;
use ardia_ui::window::command_home::{CommandHome, home};

use crate::coordinator::{AppCoordinator, ShellEffect};
use crate::menu_bridge::{CommandOutcome, focused_window};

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
}
