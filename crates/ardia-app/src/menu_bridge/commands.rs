use ardia_state::actions::{Action, NewTab};
use ardia_state::commands::Command;
use ardia_state::model::TabPin;
use ardia_state::windows::{CommandBarPlacementState, CommandBarState, NewTabTarget, WindowKind};
use ardia_state::{BrowserState, EntryId, ProfileId, TabId, WindowId};
use ardia_ui::{UiHost, UtilityWindowKind};

use super::{
    BridgeCommand, CommandOutcome, focused_window, newest_closed_window_in, profile_neighbor,
    recently_closed_groups_in, recently_closed_in,
};
use crate::coordinator::{AppCoordinator, ShellEffect};

mod content;

struct CommandTarget<'a> {
    state: &'a BrowserState,
    window: Option<WindowId>,
    tab: Option<TabId>,
    aimed_elsewhere: Option<TabId>,
    untargeted: bool,
}

impl AppCoordinator {
    fn menu_action(&self, action: Action) -> Result<CommandOutcome, String> {
        self.dispatch_action(action)
            .map(|_| CommandOutcome::Ran)
            .map_err(|e| e.to_string())
    }

    fn fallback_command(
        &self,
        parsed: Command,
        command: &str,
        arg: Option<&str>,
        window: Option<WindowId>,
    ) -> Result<CommandOutcome, String> {
        let spec = parsed.spec();
        if let Some(key) = spec.toggles {
            return self.toggle_setting(key);
        }
        if let Some(key) = spec.chooses {
            return self.choose_setting(key, arg);
        }
        match ardia_ui::window::command_home::home(parsed) {
            ardia_ui::window::command_home::CommandHome::Window => {
                self.for_ui(window, command, arg)
            }
            _ => Err(format!("{command} has no handler here")),
        }
    }

    pub fn run_command(&self, command: &str, arg: Option<&str>) -> Result<CommandOutcome, String> {
        self.run_command_at(command, arg, None, None)
    }

    pub(crate) fn run_command_at(
        &self,
        command: &str,
        arg: Option<&str>,
        target_window: Option<WindowId>,
        target_tab: Option<TabId>,
    ) -> Result<CommandOutcome, String> {
        let mut on_peek = false;
        let outcome = self.run_command_here(command, arg, target_window, target_tab, &mut on_peek);
        if on_peek && matches!(outcome, Ok(CommandOutcome::Ran)) {
            ardia_telemetry::counts::count("peek_page_commands");
        }
        outcome
    }

    fn run_command_here(
        &self,
        command: &str,
        arg: Option<&str>,
        target_window: Option<WindowId>,
        target_tab: Option<TabId>,
        on_peek: &mut bool,
    ) -> Result<CommandOutcome, String> {
        let (command, arg) = match (command.split_once(':'), arg) {
            (Some((name, inline)), None) if !command.starts_with("std:") && !inline.is_empty() => {
                (name, Some(inline))
            }
            _ => (command, arg),
        };
        let ran = Ok(CommandOutcome::Ran);
        let state = self.store().snapshot();
        let window = target_window.or_else(|| focused_window(&state));
        let untargeted = target_tab.is_none();
        let peek_page = window
            .as_ref()
            .filter(|_| Command::from_key(command).is_some_and(|c| c.acts_on_peek()))
            .and_then(|w| state.shown_peek(w.as_str()))
            .map(|card| card.tab_id.clone());
        let front_page = peek_page.clone().or_else(|| {
            window
                .as_ref()
                .and_then(|w| state.active_tab(w.as_str()))
                .map(|t| t.id.clone())
        });
        let aimed_elsewhere = target_tab
            .as_ref()
            .filter(|aimed| front_page.as_ref() != Some(*aimed))
            .cloned();
        *on_peek = untargeted && peek_page.is_some();
        let tab = target_tab.or(front_page);
        let run_window = window.clone();
        let need_window = || window.clone().ok_or_else(|| "there's no window".to_owned());
        let need_tab = || tab.clone().ok_or_else(|| "there's no tab".to_owned());
        let act = |action| self.menu_action(action);
        let Some(parsed) = BridgeCommand::parse(command) else {
            let Some((parsed, _)) = Command::parse_id(command) else {
                return Err(format!("{command} isn't a command"));
            };
            return self.fallback_command(parsed, command, arg, run_window);
        };
        match parsed {
            BridgeCommand::App(Command::Quit) => {
                self.request_quit_from_user();
                ran
            }
            BridgeCommand::About => self.show_about(),
            BridgeCommand::RestartArdia => {
                if self.bridge.lock().relaunch.is_none() {
                    return Err("Ardia can't restart this launch".to_owned());
                }
                ardia_telemetry::counts::count("page_launch_failed_restarts_chosen");
                self.request_quit_to_relaunch();
                ran
            }
            BridgeCommand::App(Command::MinimizeAll) => {
                self.arrange_windows(ShellEffect::MinimizeAll)
            }
            BridgeCommand::App(Command::ArrangeInFront) => {
                self.arrange_windows(ShellEffect::ArrangeInFront)
            }
            BridgeCommand::ToggleKeepOnTop => self.toggle_keep_on_top(run_window),
            BridgeCommand::App(Command::CopyLastFreeze) => {
                self.copy_text(crate::app_commands::NO_FREEZE_RECORDS.to_owned());
                ran
            }
            BridgeCommand::App(Command::VideoTour) => self.open_video_tour(run_window),
            BridgeCommand::UndoAction => {
                self.undo_or_reopen_closed_tab();
                ran
            }
            BridgeCommand::RedoAction => {
                self.redo_or_close_reopened_tab();
                ran
            }
            BridgeCommand::App(Command::OpenSettings) => {
                let profile = run_window
                    .as_ref()
                    .and_then(|w| state.window(w.as_str()))
                    .map(|w| w.profile_id.clone());
                match arg {
                    Some(section) => {
                        let destination =
                            ardia_ui::settings::SettingsDestination::from_section(section, profile);
                        self.effect(ShellEffect::open_settings(destination));
                    }
                    None => self.effect(ShellEffect::OpenUtility(UtilityWindowKind::Settings)),
                }
                ran
            }
            BridgeCommand::App(Command::ImportBrowserData) => {
                self.effect(ShellEffect::OpenUtility(UtilityWindowKind::Import));
                ran
            }
            BridgeCommand::App(Command::ShowOnboarding) => {
                self.effect(ShellEffect::OpenUtility(UtilityWindowKind::Onboarding));
                ran
            }
            BridgeCommand::App(Command::NewTab) => {
                let window = need_window()?;
                let outcome = self
                    .dispatch_action(Action::NewTab {
                        window: window.clone(),
                        tab: NewTab::default(),
                    })
                    .map_err(|e| e.to_string())?;
                if let Some(created) = outcome.tab {
                    self.dispatch_quietly(Action::SetCommandBar {
                        window,
                        state: CommandBarState {
                            open: true,
                            initial_text: String::new(),
                            new_tab: Some(NewTabTarget::Into(created)),
                            placement: CommandBarPlacementState::Centred,
                        },
                    });
                }
                ran
            }
            BridgeCommand::App(Command::NewWindow) => {
                self.open_home_window_now(
                    arg.map(ProfileId::new)
                        .filter(|p| state.profile(p.as_str()).is_some()),
                );
                ran
            }
            BridgeCommand::App(Command::NewIncognitoWindow) => act(Action::OpenWindow {
                kind: WindowKind::Incognito,
                profile: None,
                url: None,
                frame: None,
            }),
            BridgeCommand::App(Command::NewLittleArdia) => act(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: arg.map(ProfileId::new),
                url: None,
                frame: None,
            }),
            BridgeCommand::App(Command::ToggleOpenLinksInLittleArdia) => {
                self.toggle_setting("openLinksInLittleArdia")
            }
            BridgeCommand::App(Command::SearchWithLittleArdia) => {
                self.toggle_little_search();
                ran
            }
            BridgeCommand::App(Command::CloseTab) => {
                let window = need_window()?;
                if untargeted
                    && state
                        .window(window.as_str())
                        .is_some_and(|w| w.chrome.command_bar.open)
                {
                    self.dismiss_command_bar_to_close(window);
                    return ran;
                }
                if untargeted && state.shown_peek(window.as_str()).is_some() {
                    ardia_telemetry::counts::count("close_tab_closed_peek");
                    return act(Action::ClosePeek { window });
                }
                if state
                    .window(window.as_str())
                    .is_some_and(|w| w.kind == WindowKind::LittleArdia)
                {
                    self.request_window_close(window);
                    return ran;
                }
                let tab = need_tab()?;
                let leaves_empty = crate::close_warnings::leaves_empty_window(&state, &tab);
                if leaves_empty {
                    ardia_telemetry::counts::count("close_tab_menu_kept_window");
                }
                act(Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: !leaves_empty,
                })
            }
            BridgeCommand::App(Command::CloseAllTabs) => {
                let window = need_window()?;
                let tabs: Vec<TabId> = state
                    .view_tabs(window.as_str(), None)
                    .into_iter()
                    .filter(|t| !t.is_pinned())
                    .map(|t| t.id.clone())
                    .collect();
                act(Action::CloseTabs {
                    tabs,
                    last_closes_window: false,
                })
            }
            BridgeCommand::App(Command::CloseWindow) => {
                self.request_window_close(need_window()?);
                ran
            }
            BridgeCommand::App(Command::ReopenClosedTab) => act(Action::ReopenClosed { window }),
            BridgeCommand::App(Command::ReopenClosedWindow) => {
                let entry = newest_closed_window_in(&state, window.as_ref())
                    .cloned()
                    .ok_or("no window was closed")?;
                act(Action::RestoreClosed {
                    id: entry,
                    window: None,
                })
            }
            BridgeCommand::App(Command::RestoreClosed) => {
                let id = EntryId::new(arg.ok_or("which entry?")?);
                let offered = recently_closed_in(&state, window.as_ref())
                    .iter()
                    .chain(recently_closed_groups_in(&state, window.as_ref()).iter())
                    .any(|(entry, _)| entry == &id);
                if !offered {
                    return Err("that entry can't be reopened in this window".into());
                }
                act(Action::RestoreClosed { id, window })
            }
            BridgeCommand::App(Command::FocusCommandBar) => self.for_ui(run_window, command, arg),
            BridgeCommand::App(Command::ToggleSidebar) => act(Action::ToggleSidebar {
                window: need_window()?,
            }),
            BridgeCommand::App(Command::CleanUpTabs) => act(Action::ClearUnpinned {
                window: need_window()?,
            }),
            BridgeCommand::App(Command::UndoClearTabs) => {
                let window = need_window()?;
                ardia_ui::sidebar::overflow_menu::note_clear_undone();
                act(Action::UndoClear { window })
            }
            BridgeCommand::App(Command::NextTab) => act(Action::CycleTab {
                window: need_window()?,
                delta: 1,
            }),
            BridgeCommand::App(Command::PreviousTab) => act(Action::CycleTab {
                window: need_window()?,
                delta: -1,
            }),
            BridgeCommand::App(Command::SelectTab) => {
                let n: usize = arg
                    .and_then(|n| n.parse().ok())
                    .filter(|n| *n > 0)
                    .ok_or("which tab?")?;
                act(Action::SelectTabAt {
                    window: need_window()?,
                    index: Some(n - 1),
                })
            }
            BridgeCommand::App(Command::SelectLastTab) => act(Action::SelectTabAt {
                window: need_window()?,
                index: None,
            }),
            BridgeCommand::App(Command::TogglePin) if arg == Some("tile") => {
                let tab = need_tab()?;
                let pinned_row = state
                    .tab(tab.as_str())
                    .is_some_and(|t| t.pin.as_ref().is_some_and(|pin| !pin.is_tile()));
                if !pinned_row {
                    return ran;
                }
                act(Action::PinTabs {
                    tabs: vec![tab],
                    pin: Some(TabPin::TILE),
                })
            }
            BridgeCommand::App(cmd @ (Command::TogglePin | Command::TogglePinnedRow)) => {
                let tab = need_tab()?;
                let current = state.tab(tab.as_str()).and_then(|t| t.pin.clone());
                let wanted = match cmd {
                    Command::TogglePin => TabPin::TILE,
                    _ => TabPin::Row,
                };
                let pin = match current {
                    Some(_) if cmd == Command::TogglePinnedRow => None,
                    Some(pin) if pin.is_tile() == wanted.is_tile() => None,
                    _ => Some(wanted),
                };
                act(Action::PinTabs {
                    tabs: vec![tab],
                    pin,
                })
            }
            BridgeCommand::App(Command::DuplicateTab) => act(Action::DuplicateTab {
                tab: need_tab()?,
                background: false,
            }),
            BridgeCommand::App(Command::NewGroupWithTabs) => {
                let window = need_window()?;
                let selected = state
                    .window(window.as_str())
                    .map(|w| w.chrome.selection.clone())
                    .filter(|selection| !selection.is_empty());
                act(Action::GroupTabs {
                    tabs: selected.unwrap_or(vec![need_tab()?]),
                    name: String::new(),
                    pinned: true,
                })
            }
            BridgeCommand::App(Command::CloseTabGroup) => {
                let tab = need_tab()?;
                let group = state
                    .group_of(tab.as_str())
                    .map(|g| g.id.clone())
                    .ok_or("the tab isn't in a group")?;
                act(Action::CloseGroup { group })
            }
            BridgeCommand::App(Command::ReturnToPinnedUrl) => {
                act(Action::ReturnToPinnedUrl { tab: need_tab()? })
            }
            BridgeCommand::App(cmd @ (Command::MoveTabDown | Command::MoveTabUp)) => {
                let window = need_window()?;
                let tab = need_tab()?;
                let ids = state
                    .window(window.as_str())
                    .map(|w| w.tab_ids.clone())
                    .unwrap_or_default();
                let at = ids
                    .iter()
                    .position(|t| *t == tab)
                    .ok_or("the tab isn't listed")?;
                let index = match cmd {
                    Command::MoveTabDown => (at + 1).min(ids.len().saturating_sub(1)),
                    _ => at.saturating_sub(1),
                };
                act(Action::MoveTab { tab, window, index })
            }
            BridgeCommand::App(Command::MoveTabToWindow) => {
                let tab = need_tab()?;
                let target = match arg {
                    Some("new") | None => {
                        let outcome = self
                            .dispatch_action(Action::OpenWindow {
                                kind: WindowKind::Main,
                                profile: state.tab(tab.as_str()).map(|t| t.profile_id.clone()),
                                url: None,
                                frame: None,
                            })
                            .map_err(|e| e.to_string())?;
                        outcome.window.ok_or("no window opened")?
                    }
                    Some(id) => WindowId::new(id),
                };
                let blank: Vec<TabId> = self
                    .store()
                    .snapshot()
                    .view_tabs(target.as_str(), None)
                    .into_iter()
                    .filter(|t| t.url.is_empty() && !t.is_pinned() && t.id != tab)
                    .map(|t| t.id.clone())
                    .collect();
                act(Action::MoveTab {
                    tab,
                    window: target,
                    index: usize::MAX,
                })?;
                if !blank.is_empty() && arg.is_none_or(|a| a == "new") {
                    self.dispatch_quietly(Action::CloseTabs {
                        tabs: blank,
                        last_closes_window: false,
                    });
                }
                ran
            }
            BridgeCommand::App(Command::MergeAllWindows) => {
                let target = need_window()?;
                let moving: Vec<TabId> = state
                    .window_order
                    .iter()
                    .filter(|w| **w != target)
                    .filter_map(|w| state.window(w.as_str()))
                    .filter(|w| w.kind == WindowKind::Main)
                    .flat_map(|w| w.tab_ids.clone())
                    .collect();
                for tab in moving {
                    self.dispatch_quietly(Action::MoveTab {
                        tab,
                        window: target.clone(),
                        index: usize::MAX,
                    });
                }
                ran
            }
            BridgeCommand::App(Command::SwitchProfile) => act(Action::SwitchProfile {
                window: need_window()?,
                profile: ProfileId::new(arg.ok_or("which profile?")?),
            }),
            BridgeCommand::App(cmd @ (Command::NextProfile | Command::PreviousProfile)) => {
                let window = need_window()?;
                let current = state
                    .window(window.as_str())
                    .map(|w| w.profile_id.clone())
                    .ok_or("there's no window")?;
                let step = match cmd {
                    Command::NextProfile => 1,
                    _ => -1,
                };
                let profile =
                    profile_neighbor(&state, &current, step).ok_or("there's one profile")?;
                act(Action::SwitchProfile { window, profile })
            }
            BridgeCommand::CheckForUpdates => {
                self.check_for_updates_now();
                ran
            }
            BridgeCommand::App(other) => self.run_content_command(
                other,
                command,
                arg,
                CommandTarget {
                    state: &state,
                    window,
                    tab,
                    aimed_elsewhere,
                    untargeted,
                },
            ),
        }
    }
}
