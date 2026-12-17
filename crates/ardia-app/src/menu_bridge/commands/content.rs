use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::commands::Command;
use ardia_state::model::TabLayout;
use ardia_state::splits::{PaneDirection, SplitSide};
use ardia_state::windows::{Popover, WindowKind};
use ardia_ui::pages::PageKind;
use ardia_ui::{HostCommand, PageCommand, UiHost};

use super::CommandTarget;
use crate::coordinator::AppCoordinator;
use crate::menu_bridge::{
    CommandOutcome, IDC_CARET_BROWSING_TOGGLE, IDC_TASK_MANAGER, REPORT_PROBLEM_URL,
};
use crate::webkit::page_file::InspectorPanel;

impl AppCoordinator {
    pub(super) fn run_content_command(
        &self,
        parsed: Command,
        command: &str,
        arg: Option<&str>,
        target: CommandTarget<'_>,
    ) -> Result<CommandOutcome, String> {
        let CommandTarget {
            state,
            window,
            tab,
            aimed_elsewhere,
            untargeted,
        } = target;
        let ran = Ok(CommandOutcome::Ran);
        let act = |action| self.menu_action(action);
        let need_window = || window.clone().ok_or_else(|| "there's no window".to_owned());
        let need_tab = || tab.clone().ok_or_else(|| "there's no tab".to_owned());
        match parsed {
            Command::OpenSplitPane | Command::OpenSplitPaneBelow
                if ardia_ui::content::split_view::split_maxed_out(
                    state,
                    need_window()?.as_str(),
                ) =>
            {
                act(ardia_ui::content::split_view::maxed_out_toast(
                    &need_window()?,
                ))
            }
            cmd @ (Command::OpenSplitPane | Command::OpenSplitPaneBelow) => {
                act(Action::OpenSplitPane {
                    window: need_window()?,
                    side: match cmd {
                        Command::OpenSplitPane => SplitSide::Right,
                        _ => SplitSide::Bottom,
                    },
                    url: None,
                })
            }
            cmd @ (Command::FocusNextPane | Command::FocusPreviousPane) => act(Action::FocusPane {
                window: need_window()?,
                delta: match cmd {
                    Command::FocusNextPane => 1,
                    _ => -1,
                },
            }),
            cmd @ (Command::MoveSplitPaneLeft
            | Command::MoveSplitPaneRight
            | Command::MoveSplitPaneUp
            | Command::MoveSplitPaneDown) => {
                let direction = match cmd {
                    Command::MoveSplitPaneLeft => PaneDirection::Left,
                    Command::MoveSplitPaneRight => PaneDirection::Right,
                    Command::MoveSplitPaneUp => PaneDirection::Up,
                    _ => PaneDirection::Down,
                };
                act(Action::MovePane {
                    tab: need_tab()?,
                    direction,
                })
            }
            Command::SetTabLayout => match arg {
                Some("top") => act(Action::SetTabLayout {
                    window: None,
                    layout: TabLayout::Top,
                }),
                Some(side @ ("sidebarLeft" | "sidebarRight")) => {
                    act(Action::SetTabLayout {
                        window: None,
                        layout: TabLayout::Sidebar,
                    })?;
                    let side = if side == "sidebarLeft" {
                        "left"
                    } else {
                        "right"
                    };
                    self.choose_setting("sidebarSide", Some(side))
                }
                _ => Err("which layout?".into()),
            },
            Command::ToggleTabLayout => {
                let current = window.as_ref().map_or(state.settings.tab_layout, |id| {
                    state.tab_layout(id.as_str())
                });
                let layout = match current {
                    TabLayout::Sidebar => TabLayout::Top,
                    TabLayout::Top => TabLayout::Sidebar,
                };
                act(Action::SetTabLayout {
                    window: None,
                    layout,
                })
            }
            Command::ToggleSidebarSide => {
                let side = match state.settings.sidebar_side {
                    ardia_state::model::SidebarSide::Left => "right",
                    ardia_state::model::SidebarSide::Right => "left",
                };
                self.choose_setting("sidebarSide", Some(side))
            }
            Command::ToggleMute => {
                let tab = need_tab()?;
                for action in ardia_state::mute::toggle(state, &tab, arg == Some("site")) {
                    act(action)?;
                }
                ran
            }
            Command::Downloads => self.toggle_popover(need_window()?, Popover::Downloads),
            Command::ShowHistory => {
                let window = need_window()?;
                self.open_internal_page(&window, PageKind::History)?;
                ardia_ui::pages::history::request_search_focus(&window);
                self.touch(window);
                self.wake();
                ran
            }
            Command::ManageBookmarks => self
                .open_internal_page(&need_window()?, PageKind::Bookmarks)
                .map(|()| CommandOutcome::Ran),
            Command::ClearBrowsingData => {
                let window = need_window()?;
                self.open_internal_page(&window, PageKind::History)?;
                ardia_ui::pages::history::request_clear_data(&window);
                self.touch(window);
                self.wake();
                ran
            }
            Command::ToggleReader => {
                self.toggle_reader_in(&need_tab()?);
                ran
            }
            Command::CaptureVisiblePage => {
                self.capture_visible_page_in(&need_tab()?)?;
                ran
            }
            Command::CaptureFullPage => {
                self.capture_full_page_in(&need_tab()?);
                ran
            }
            Command::OpenFile => {
                if let Some(window) = window.clone() {
                    if state.shown_peek(window.as_str()).is_some() {
                        let animates = state
                            .window(window.as_str())
                            .is_some_and(|w| w.kind == WindowKind::Main)
                            && self.gpui_window(&window).is_some();
                        if animates {
                            return self.for_ui(Some(window), command, arg);
                        }
                        return act(Action::PromotePeek { window });
                    }
                    let little = state
                        .window(window.as_str())
                        .is_some_and(|w| w.kind == WindowKind::LittleArdia);
                    if little {
                        return act(Action::PromoteLittleArdia { window });
                    }
                }
                self.choose_files_to_open(window)
                    .map(|()| CommandOutcome::Ran)
            }
            Command::Reload => {
                self.send(HostCommand::Reload(need_tab()?, false));
                ran
            }
            Command::ForceReload => {
                self.send(HostCommand::Reload(need_tab()?, true));
                ran
            }
            Command::Stop => {
                self.send(HostCommand::StopLoading(need_tab()?));
                ran
            }
            Command::Back => {
                self.send(HostCommand::GoBack(need_tab()?));
                ran
            }
            Command::Forward => {
                self.send(HostCommand::GoForward(need_tab()?));
                ran
            }
            cmd @ (Command::InspectElements | Command::JavaScriptConsole) => {
                let panel = match cmd {
                    Command::InspectElements => ardia_ui::DevToolsPanel::Inspect,
                    _ => ardia_ui::DevToolsPanel::Console,
                };
                self.show_devtools_for(&need_tab()?, panel)
                    .map(|()| CommandOutcome::Ran)
            }
            Command::DevTools => {
                let tab = need_tab()?;
                if self.runs_in_webkit(&tab) {
                    return crate::app_commands::show_web_inspector(&tab, InspectorPanel::Show)
                        .map(|()| CommandOutcome::Ran);
                }
                let (Some(engine), Some(engine_tab)) = (self.engine(), self.engine_tab(&tab))
                else {
                    return Err("the page isn't open in the engine".into());
                };
                engine
                    .show_devtools(engine_tab)
                    .map(|()| CommandOutcome::Ran)
                    .map_err(|e| e.to_string())
            }
            Command::ToggleDevTools => {
                self.send(HostCommand::ToggleDevTools(need_tab()?));
                ran
            }
            Command::FindInPage => {
                need_tab()?;
                self.for_ui(window, command, aimed_elsewhere.as_ref().map(TabId::as_str))
            }
            Command::FindAndReplace | Command::UseSelectionForFind => {
                self.for_ui(window, command, aimed_elsewhere.as_ref().map(TabId::as_str))
            }
            cmd @ (Command::FindNext | Command::FindPrevious) => {
                let tab = need_tab()?;
                let query = state
                    .tab(tab.as_str())
                    .map(|t| t.live.find.query.clone())
                    .filter(|query| !query.is_empty())
                    .ok_or("there's nothing to find")?;
                self.send(HostCommand::FindInPage {
                    tab,
                    query,
                    forward: cmd == Command::FindNext,
                });
                ran
            }
            cmd @ (Command::ZoomIn | Command::ZoomOut | Command::ZoomReset) if !untargeted => {
                let direction = match cmd {
                    Command::ZoomIn => 1,
                    Command::ZoomOut => -1,
                    _ => 0,
                };
                self.send(HostCommand::ZoomStep(need_tab()?, direction));
                ran
            }
            cmd @ (Command::Print
            | Command::PrintWithSystemDialog
            | Command::SavePage
            | Command::InstallPageAsApp
            | Command::OpenInApp
            | Command::ViewSource) => {
                let page_command = match cmd {
                    Command::Print => PageCommand::Print,
                    Command::PrintWithSystemDialog => PageCommand::PrintWithSystemDialog,
                    Command::SavePage => PageCommand::SavePage,
                    Command::InstallPageAsApp => PageCommand::InstallPageAsApp,
                    Command::OpenInApp => PageCommand::OpenInApp,
                    _ => PageCommand::ViewSource,
                };
                self.run_page_command(&need_tab()?, page_command)
                    .map(|()| CommandOutcome::Ran)
            }
            Command::EmailPageLocation => self.email_page_location(&need_tab()?),
            Command::TaskManager => self.chrome_command(window, IDC_TASK_MANAGER),
            Command::CaretBrowsing => self.chrome_command(window, IDC_CARET_BROWSING_TOGGLE),
            Command::Cast => {
                self.cast_command(ardia_ui::host::CastCommand::Show(need_tab()?));
                ran
            }
            Command::Share => {
                self.send(HostCommand::ShareTab(need_tab()?));
                ran
            }
            cmd @ (Command::CopyUrl | Command::CopyUrlAsMarkdown) => {
                let tab = need_tab()?;
                let listed = state.tab(tab.as_str()).ok_or("there's no tab")?;
                if listed.url.is_empty() {
                    return Err("the tab has no address".into());
                }
                let text = match cmd {
                    Command::CopyUrl => listed.url.clone(),
                    _ => format!(
                        "[{}]({})",
                        listed.display_title().replace(['[', ']'], ""),
                        listed.url
                    ),
                };
                self.copy_text(text);
                ran
            }
            Command::CopyDiagnostics => {
                self.copy_text(self.diagnostics());
                ran
            }
            Command::ReleaseNotes => self.open_release_notes(window),
            Command::ReportProblem => {
                if crate::report::hub().is_some() {
                    return self.for_ui(window, command, arg);
                }
                self.open_in_tab(REPORT_PROBLEM_URL)?;
                ran
            }
            other => self.fallback_command(other, command, arg, window),
        }
    }
}
