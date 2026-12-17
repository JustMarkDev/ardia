use ardia_state::commands::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandHome {
    Window,
    App,
    Platform,
}

pub const APP_MENU_COMMANDS: &[&str] = &[
    "about",
    "checkForUpdates",
    "toggleKeepOnTop",
    "undo",
    "redo",
    "quit",
    "closeWindow",
];

pub fn home(command: Command) -> CommandHome {
    home_on(ardia_state::platform::Platform::current(), command)
}

pub fn home_on(platform: ardia_state::platform::Platform, command: Command) -> CommandHome {
    use Command::*;
    match command {
        Quit
        | ReopenClosedWindow
        | RestoreClosed
        | CopyDiagnostics
        | CopyLastFreeze
        | VideoTour
        | ReleaseNotes
        | TaskManager
        | CaretBrowsing
        | EmailPageLocation
        | MinimizeAll
        | ArrangeInFront
        | CaptureVisiblePage
        | CaptureFullPage
        | SearchWithLittleArdia => CommandHome::App,
        Undo | Redo
            if ardia_state::platform::PlatformProfile::for_os(platform)
                .capabilities
                .app_handles_undo_redo() =>
        {
            CommandHome::App
        }
        Undo | Redo | Cut | Copy | Paste | PasteAndMatchStyle | SelectAll => CommandHome::Platform,
        NewTab
        | NewWindow
        | NewIncognitoWindow
        | NewLittleArdia
        | ToggleOpenLinksInLittleArdia
        | ReopenClosedTab
        | ClearRecentlyClosed
        | FocusCommandBar
        | CloseTab
        | CloseAllTabs
        | CloseDuplicateTabs
        | Print
        | CopyUrl
        | CopyUrlAsMarkdown
        | FindInPage
        | FindNext
        | FindPrevious
        | HideElement
        | ShowHiddenElements
        | Capture
        | SetAppearance
        | Reload
        | ForceReload
        | ToggleTabLayout
        | SetTabLayout
        | ToggleSidebarSide
        | ToggleSidebar
        | ToggleCompactToolbar
        | TogglePinnedFold
        | OpenSplitPane
        | OpenSplitPaneBelow
        | UseSelectionForFind
        | FindAndReplace
        | JumpToSelection
        | FocusNextPane
        | FocusPreviousPane
        | MoveSplitPaneLeft
        | MoveSplitPaneRight
        | MoveSplitPaneUp
        | MoveSplitPaneDown
        | ToggleFullUrl
        | ToggleJavaScriptFromAppleEvents
        | ToggleAddressBar
        | ToggleMinimalism
        | Cast
        | ZoomReset
        | ZoomIn
        | ZoomOut
        | DevTools
        | ToggleDevTools
        | JavaScriptConsole
        | InspectElements
        | ViewSource
        | Back
        | Forward
        | NextTab
        | PreviousTab
        | SelectTab
        | SelectLastTab
        | TogglePin
        | TogglePinnedRow
        | DuplicateTab
        | MoveTabToProfile
        | MoveTabToWindow
        | BookmarkPage
        | AddBookmarkToFolder
        | OpenBookmark
        | AddFolderToSidebar
        | RestoreArcFolders
        | ToggleMute
        | TogglePageEngine
        | ToggleReader
        | ToggleAdaptiveDarkMode
        | ToggleAdaptiveDarkModeForSite
        | Downloads
        | MergeAllWindows
        | SwitchProfile
        | NextProfile
        | PreviousProfile
        | NewProfile
        | OpenSettings
        | ImportBrowserData
        | ShowHistory
        | ClearBrowsingData
        | ManageBookmarks
        | ExportBookmarks
        | BookmarkAllTabs
        | SetBookmarksBar
        | ToggleBookmarksBar
        | NewTabInGroup
        | NewGroupWithTabs
        | CleanUpTabs
        | TidyPins
        | SortTabs
        | SearchTabs
        | RenameTab
        | ChangeTabIcon
        | ReturnToPinnedUrl
        | TabSwitcher
        | Share
        | ReportProblem
        | KeyboardShortcuts
        | ShowOnboarding
        | ToolTour
        | OpenExtension
        | AddExtension
        | ManageExtensions
        | PinExtensions
        | ManagePlugins
        | PluginInspector
        | Autofill
        | OpenFile
        | SavePage
        | InstallPageAsApp
        | OpenInApp
        | PrintWithSystemDialog
        | Stop
        | MoveTabDown
        | MoveTabUp
        | CloseTabGroup
        | OpenProfileMenu
        | OpenPeekAsTab
        | ClosePeek
        | UndoClearTabs
        | Hide
        | HideOthers
        | ShowAll
        | CloseWindow
        | ToggleFullScreen
        | Minimize
        | Zoom => CommandHome::Window,
    }
}

pub fn home_of(id: &str) -> Option<CommandHome> {
    home_of_on(ardia_state::platform::Platform::current(), id)
}

pub fn home_of_on(platform: ardia_state::platform::Platform, id: &str) -> Option<CommandHome> {
    Command::parse_id(id).map(|(command, _)| home_on(platform, command))
}
