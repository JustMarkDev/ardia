use std::rc::Rc;

use ardia_engine::{AutofillPromptAction, DownloadCommand, PasswordPromptAction, PermissionResult};
use ardia_state::windows::Popover;
use ardia_state::{Action, GroupId, ProfileId, SplitId, TabId, WindowId};
use gpui::{App, ClickEvent, Context, Pixels, Point, SharedString, WeakEntity, Window};

use crate::host::{CastCommand, ExtensionCommand, HostCommand, UiHost, UtilityWindowKind};
use crate::settings::rows::Pane;
use crate::window::layout::Rect;

mod targets;

pub use targets::{MenuTarget, RenameTarget};

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Count(&'static str),
    CountBy(&'static str, u64),
    PeekChrome(Box<Msg>),
    Store(Action),
    Stores(Vec<Action>),
    SleepFromMenu(Vec<TabId>),
    SwitchToTab(TabId),
    SplitEmpty {
        tab: TabId,
        msg: crate::content::split_empty::SplitEmptyMsg,
    },
    Command(SharedString),
    Navigate {
        tab: TabId,
        input: String,
    },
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
        step: i32,
    },
    DevToolsTool(TabId, crate::host::DevToolsTool),
    DevTools(TabId, Option<crate::host::DevToolsPanel>),
    Pip(TabId),
    ExitPip(TabId),
    EditPinnedUrl(TabId),
    NewTileFolder(TabId),
    RenameTileFolder(String),
    Cast(CastCommand),
    Share(TabId),
    CopyScreenshot(TabId),
    CopyTabUrl {
        tab: TabId,
        markdown: bool,
    },
    Download {
        id: String,
        command: DownloadCommand,
    },
    Reveal(String),
    OpenDownload(String),
    MoveGroupToWindow {
        group: GroupId,
        window: Option<WindowId>,
    },
    GroupToBookmarksBar(GroupId),
    BookmarkTabsToNewFolder(Vec<TabId>),
    MoveTabsToWindow {
        tabs: Vec<TabId>,
        window: Option<WindowId>,
    },
    TearOff {
        tabs: Vec<TabId>,
        at: (f32, f32),
    },
    ToggleOpenWhenDone(String),
    TrashDownload(Box<ardia_state::downloads::TrashRequest>),
    Permission {
        request: String,
        result: PermissionResult,
        remember: bool,
    },
    Password {
        tab: TabId,
        generation: u64,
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
    ExtensionAt {
        tab: TabId,
        extension: String,
        anchor: Rect,
    },
    PinExtension {
        extension: String,
        pinned: bool,
    },
    CloseExtensionPopup,
    RemoveExtension(String),
    AskRemoveExtension(String),
    MoveExtension {
        extension: String,
        to: usize,
    },
    ToggleSidePanel(String),
    ResolveInstall {
        request: String,
        accepted: bool,
    },
    PinDialog(bool),
    DropFiles(Vec<String>),
    CloseSidePanel,
    Utility(UtilityWindowKind),
    SettingsAt(Pane),
    SettingsTo(crate::settings::SettingsDestination),
    ProfileSettings(ardia_state::ProfileId),
    Import {
        source: String,
        profile: ProfileId,
    },
    Copy(String),
    ClearSiteData(TabId),
    PickTab {
        tab: TabId,
        toggle: bool,
        range: bool,
    },
    PopOutTopApp(TabId),
    PickTabIntoGroup(TabId),
    OfferHoverFieldFocus(gpui::FocusHandle),
    ReturnHoverFieldFocus(gpui::FocusHandle),
    CloseTab(TabId),
    PressTabClose(TabId),
    MiddlePressTab(TabId),
    MiddleReleaseTab {
        tab: TabId,
        direct_close: bool,
    },
    MiddleCancelTab(TabId),
    ClearUnpinned,
    UndoClear,
    DismissToast(u64),
    RestoreMenuFocus,
    FocusPanePage,
    EditPaneAddress,
    OpenCommandPanel {
        new_tab: bool,
        text: Option<String>,
    },
    TogglePopover(Popover),
    ToggleToolbarPopover {
        tab: TabId,
        popover: Popover,
        anchor: crate::window::hover_hold::ToolbarPopoverAnchor,
    },
    PickSuggestion(usize),
    Panel(crate::omnibox::PanelMsg),
    NewTabInGroup(GroupId),
    NewGroupWithTabs(Vec<TabId>),
    ConfirmClose(bool),
    ToastAction {
        id: u64,
        command: SharedString,
    },
    ToastHeld {
        id: u64,
        by: crate::popovers::toast::HoldBy,
        held: bool,
    },
    SubmitPanel {
        alternate: bool,
    },
    UrlHover(bool),
    ToolbarUrlHover(TabId, bool),
    UrlButtonsHover(bool),
    CloseOverlays,
    Menu(Option<(MenuTarget, Point<Pixels>)>),
    RefineMenu {
        open: (MenuTarget, Point<Pixels>),
        into: (MenuTarget, Point<Pixels>),
    },
    NativeMenuClosed,
    NativePopoverClosed(u64),
    Rename(Option<RenameTarget>),
    TileLetters(Option<TabId>),
    HoverTab(Option<TabId>),
    EdgeHover(bool),
    EdgeLeftOuterEdge,
    PaneHover(Option<TabId>),
    PeekHover(bool),
    SidebarWidth(f32),
    SidebarResized,
    SplitDrag {
        split: SplitId,
        handle: usize,
        fraction: f32,
    },
    DropTab {
        tab: TabId,
        before: Option<TabId>,
        group: Option<GroupId>,
        pin: Option<bool>,
    },
    Find(FindMsg),
    FindIn(TabId, FindMsg),
    Capture(crate::window::capture::CaptureMsg),
    SettingsPane(usize),
    OpenSettingsUrl {
        url: String,
        profile: Option<ProfileId>,
    },
    Recording(Option<SharedString>),
    PaneOverlay(crate::window::page_overlays::PaneOverlayMsg),
    DropInBar(TabId, Vec<String>),
    People(crate::profiles::layer::PeopleMsg),
    Site(crate::site::SiteMsg),
    Live(ardia_state::live::LiveCommand),
    Calendar(crate::live::CalendarCommand),
    Report(crate::report::state::ReportCommand),
    Noop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FindMsg {
    Open,
    OpenWith(String),
    OpenReplace,
    Replace { all: bool },
    Close,
    Next,
    Previous,
}

impl Msg {
    pub const OPEN_COMMAND_BAR: Msg = Msg::OpenCommandPanel {
        new_tab: false,
        text: None,
    };

    pub fn command(id: &'static str) -> Msg {
        Msg::Command(SharedString::new_static(id))
    }

    pub(crate) fn at_extension_anchor(self, anchor: Rect) -> Self {
        match self {
            Self::Extension { tab, extension } | Self::ExtensionAt { tab, extension, .. } => {
                Self::ExtensionAt {
                    tab,
                    extension,
                    anchor,
                }
            }
            other => other,
        }
    }

    pub fn deliver(
        self,
        host: &dyn UiHost,
        window: Option<&WindowId>,
        cx: &mut App,
    ) -> Option<Msg> {
        match self {
            Msg::Count(field) => ardia_telemetry::counts::count(field),
            Msg::CountBy(field, by) => ardia_telemetry::counts::add(field, by),
            Msg::Store(action) => {
                if matches!(action, Action::MovePane { .. }) {
                    ardia_telemetry::counts::count("split_pane_menu_moves");
                }
                host.dispatch(action)
            }
            Msg::Stores(actions) => {
                for action in actions {
                    host.dispatch(action);
                }
            }
            Msg::SleepFromMenu(tabs) => host.send(HostCommand::SleepTabsFromMenu(tabs)),
            Msg::SwitchToTab(tab) => crate::switch_tab::switch_to_tab(host, tab),
            Msg::Navigate { tab, input } => match window {
                Some(window) => host.send(HostCommand::Navigate(window.clone(), tab, input)),
                None => return Some(Msg::Navigate { tab, input }),
            },
            Msg::Back(tab) => host.send(HostCommand::GoBack(tab)),
            Msg::Forward(tab) => host.send(HostCommand::GoForward(tab)),
            Msg::Reload { tab, hard } => host.send(HostCommand::Reload(tab, hard)),
            Msg::Stop(tab) => host.send(HostCommand::StopLoading(tab)),
            Msg::Mute { tab, muted } => host.send(HostCommand::SetMuted(tab, muted)),
            Msg::Zoom { tab, step } => host.send(HostCommand::ZoomStep(tab, step.signum())),
            Msg::DevToolsTool(tab, tool) => host.send(HostCommand::DevToolsTool(tab, tool)),
            Msg::DevTools(tab, None) => host.send(HostCommand::ToggleDevTools(tab)),
            Msg::DevTools(tab, Some(panel)) => {
                host.send(HostCommand::ShowDevToolsPanel(tab, panel))
            }
            Msg::Pip(tab) => host.send(HostCommand::ToggleMediaPip(tab)),
            Msg::ExitPip(tab) => {
                if host.media_pip_open(&tab) {
                    host.send(HostCommand::ToggleMediaPip(tab));
                }
            }
            Msg::Cast(command) => host.cast_command(command),
            Msg::Share(tab) => host.send(HostCommand::ShareTab(tab)),
            Msg::CopyScreenshot(tab) => host.send(HostCommand::CopyScreenshot(tab)),
            Msg::Download { id, command } => host.send(HostCommand::Download(id, command)),
            Msg::Reveal(path) => host.send(HostCommand::RevealPath(path)),
            Msg::OpenDownload(path) => host.send(HostCommand::OpenDownload(path)),
            Msg::ToggleOpenWhenDone(id) => host.send(HostCommand::ToggleOpenWhenDone(id)),
            Msg::TrashDownload(request) => {
                crate::pages::downloads::trash_download(host, *request, cx);
            }
            Msg::Permission {
                request,
                result,
                remember,
            } => host.send(HostCommand::ResolvePermission {
                request,
                result,
                remember,
            }),
            Msg::Password {
                tab,
                generation,
                action,
                username,
            } => host.send(HostCommand::ResolvePasswordPrompt {
                tab,
                generation: Some(generation),
                action,
                username,
                password: None,
            }),
            Msg::Autofill {
                tab,
                prompt,
                action,
            } => host.send(HostCommand::ResolveAutofillPrompt {
                tab,
                prompt,
                action,
            }),
            Msg::Extension { tab, extension } => {
                host.extension_command(ExtensionCommand::ExecuteAction {
                    tab,
                    extension_id: extension,
                    anchor: None,
                });
            }
            Msg::ExtensionAt {
                tab,
                extension,
                anchor,
            } => {
                host.extension_command(ExtensionCommand::ExecuteAction {
                    tab,
                    extension_id: extension,
                    anchor: Some(anchor),
                });
            }
            Msg::PinExtension { extension, pinned } => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::SetPinned {
                        window: window.clone(),
                        extension_id: extension,
                        pinned,
                    });
                }
                None => return Some(Msg::PinExtension { extension, pinned }),
            },
            Msg::ResolveInstall { request, accepted } => {
                host.extension_command(crate::host::ExtensionCommand::ResolveInstall {
                    request_id: request,
                    accepted,
                });
            }
            Msg::DropFiles(paths) => match window {
                Some(window) => {
                    for path in crate::host_data::looks_like_crx_paths(&paths) {
                        host.extension_command(crate::host::ExtensionCommand::InstallCrx {
                            window: window.clone(),
                            path,
                        });
                    }
                }
                None => return Some(Msg::DropFiles(paths)),
            },
            Msg::PinDialog(open) => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::SetPinDialog {
                        window: window.clone(),
                        open,
                    });
                }
                None => return Some(Msg::PinDialog(open)),
            },
            Msg::MoveExtension { extension, to } => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::Move {
                        window: window.clone(),
                        extension_id: extension,
                        to,
                    });
                }
                None => return Some(Msg::MoveExtension { extension, to }),
            },
            Msg::ToggleSidePanel(extension) => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::ToggleSidePanel {
                        window: window.clone(),
                        extension_id: extension,
                    });
                }
                None => return Some(Msg::ToggleSidePanel(extension)),
            },
            Msg::CloseSidePanel => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::CloseSidePanel(
                        window.clone(),
                    ));
                }
                None => return Some(Msg::CloseSidePanel),
            },
            Msg::RemoveExtension(extension) => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::Remove {
                        window: window.clone(),
                        extension_id: extension,
                    });
                }
                None => return Some(Msg::RemoveExtension(extension)),
            },
            Msg::CloseExtensionPopup => match window {
                Some(window) => {
                    host.extension_command(crate::host::ExtensionCommand::ClosePopup(
                        window.clone(),
                    ));
                }
                None => return Some(Msg::CloseExtensionPopup),
            },
            Msg::Utility(kind) => host.open_utility_window(kind),
            Msg::SettingsAt(pane) => {
                crate::settings::request_pane(pane, cx);
                host.open_utility_window(UtilityWindowKind::Settings);
            }
            Msg::SettingsTo(destination) => {
                crate::settings::request(destination, cx);
                host.open_utility_window(UtilityWindowKind::Settings);
            }
            Msg::ProfileSettings(profile) => {
                ardia_telemetry::counts::count("settings_profile_menu_opens");
                crate::settings::request_profile_settings(profile, cx);
                host.open_utility_window(UtilityWindowKind::Settings);
            }
            Msg::Import { source, profile } => {
                host.import_command(crate::host::ImportCommand::Start { source, profile });
            }
            Msg::Live(command) => host.live_command(command),
            Msg::Calendar(command) => host.calendar_command(command),
            Msg::Report(command) => host.report_command(command),
            Msg::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            Msg::ClearSiteData(tab) => host.send(HostCommand::ClearSiteData(tab)),
            Msg::Noop => {}
            Msg::TileLetters(tab) => match window {
                Some(window) => crate::sidebar::tile_letters::open(window.as_str(), tab),
                None => return Some(Msg::TileLetters(tab)),
            },
            other => return Some(other),
        }
        None
    }
}

type Sink = Rc<dyn Fn(Msg, &mut Window, &mut App)>;

#[derive(Clone)]
pub struct Emit(Sink);

impl PartialEq for Emit {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Emit {
    pub fn new<V: 'static>(
        view: WeakEntity<V>,
        handle: fn(&mut V, Msg, &mut Window, &mut Context<V>),
    ) -> Self {
        Emit(Rc::new(move |msg, window, cx| {
            if view
                .update(cx, |view, cx| handle(view, msg, window, cx))
                .is_err()
            {
                log::debug!("a message reached a closed window");
            }
        }))
    }

    #[cfg(test)]
    pub fn inert() -> Self {
        Emit(Rc::new(|_, _, _| {}))
    }

    #[cfg(test)]
    pub fn recording() -> (Self, Rc<std::cell::RefCell<Vec<Msg>>>) {
        let sent = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = Rc::clone(&sent);
        (
            Emit(Rc::new(move |msg, _, _| sink.borrow_mut().push(msg))),
            sent,
        )
    }

    pub fn send(&self, msg: Msg, window: &mut Window, cx: &mut App) {
        (self.0)(msg, window, cx);
    }

    pub fn open_url_bar_menu(
        &self,
        tab: TabId,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let sink = Rc::clone(&self.0);
        let opened = (MenuTarget::UrlBar(tab.clone(), None), position);
        let answered = Rc::new(std::cell::Cell::new(false));
        let opened_without_paste = Rc::new(std::cell::Cell::new(false));
        let (answer, refine) = (Rc::clone(&answered), Rc::clone(&opened_without_paste));
        let open = opened.clone();
        crate::primitives::text_input::with_clipboard_text(window, cx, move |text, window, cx| {
            answer.set(true);
            let paste = text.and_then(|text| ardia_state::omnibox::classify_paste(&text));
            let into = (MenuTarget::UrlBar(tab, paste), position);
            let msg = if refine.get() {
                Msg::RefineMenu { open, into }
            } else {
                Msg::Menu(Some(into))
            };
            sink(msg, window, cx);
        });
        if !answered.get() {
            opened_without_paste.set(true);
            (self.0)(Msg::Menu(Some(opened)), window, cx);
        }
    }

    pub fn defer(&self, msg: Msg, window: &mut Window, cx: &mut App) {
        let sink = Rc::clone(&self.0);
        window.defer(cx, move |window, cx| sink(msg, window, cx));
    }

    pub fn dismiss(&self, msg: Msg) -> impl Fn(&mut Window, &mut App) + 'static {
        let sink = Rc::clone(&self.0);
        move |window, cx| sink(msg.clone(), window, cx)
    }

    pub fn click(&self, msg: Msg) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let sink = Rc::clone(&self.0);
        move |_, window, cx| sink(msg.clone(), window, cx)
    }

    pub fn on<E: ?Sized>(&self, msg: Msg) -> impl Fn(&E, &mut Window, &mut App) + 'static {
        let sink = Rc::clone(&self.0);
        move |_, window, cx| sink(msg.clone(), window, cx)
    }

    pub fn with<T: 'static>(
        &self,
        make: impl Fn(T) -> Msg + 'static,
    ) -> impl Fn(T, &mut Window, &mut App) + 'static {
        let sink = Rc::clone(&self.0);
        move |value, window, cx| sink(make(value), window, cx)
    }
}
