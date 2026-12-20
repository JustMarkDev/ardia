use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageUpdate {
    pub new_tab_home: Option<Option<crate::new_tab_home::NewTabHome>>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub favicon: Option<Option<String>>,
    pub favicon_navigation: Option<u64>,
    pub loading: Option<bool>,
    pub progress: Option<f32>,
    pub can_go_back: Option<bool>,
    pub can_go_forward: Option<bool>,
    pub audible: Option<bool>,
    pub discarded: Option<bool>,
    pub theme_color: Option<Option<RgbaColor>>,
    pub icon_theme: Option<Option<IconTheme>>,
    pub security: Option<SecurityState>,
    pub unread_count: Option<u32>,
    pub blocked_requests: Option<u32>,
    pub engine_tab_id: Option<Option<String>>,
    pub fullscreen: Option<bool>,
    pub requested: Option<String>,
}

mod group_patch;
pub use group_patch::GroupPatch;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfilePatch {
    pub name: Option<String>,
    pub color: Option<ProfileColor>,
    pub icon: Option<Option<String>>,
    pub theme: Option<Option<Arc<ProfileTheme>>>,
    pub pinned_collapsed: Option<bool>,
    pub share_top_apps: Option<bool>,
    pub sync_tabs: Option<bool>,
    pub password_manager: Option<Option<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewTab {
    pub url: Option<String>,
    pub profile: Option<ProfileId>,
    pub opener: Option<TabId>,
    pub background: bool,
    pub index: Option<usize>,
    pub after: Option<TabId>,
    pub pin: Option<TabPin>,
    pub group: Option<GroupId>,
    pub pinned_url: Option<String>,
    pub snapshot: Option<Box<TabSnapshot>>,
    pub require_profile: Option<ProfileId>,
    pub opens_split: bool,
    pub container: Option<ContainerId>,
    pub by_page: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileLane {
    List(Option<GroupId>),
    Row,
    Tile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupPlace {
    pub before: Option<TabId>,
    pub pinned: bool,
    pub parent: Option<GroupId>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    OpenWindow {
        kind: WindowKind,
        profile: Option<ProfileId>,
        url: Option<String>,
        frame: Option<Frame>,
    },
    OpenBackgroundWindow {
        kind: WindowKind,
        profile: ProfileId,
        url: String,
    },
    CloseWindow {
        window: WindowId,
    },
    TearOffTabs {
        tabs: Vec<TabId>,
        frame: Option<Frame>,
    },
    OpenLastWindowOrNew,
    FocusWindow {
        window: WindowId,
    },
    SetWindowFrame {
        window: WindowId,
        frame: Option<Frame>,
        maximized: bool,
        fitted: bool,
    },
    SetFullScreen {
        window: WindowId,
        on: bool,
        display: Option<String>,
    },
    ToggleSidebar {
        window: WindowId,
    },
    SetSidebarPeeking {
        window: WindowId,
        peeking: bool,
    },
    SetLastTabKeepsWindow {
        keeps: bool,
    },
    SetTabLayout {
        window: Option<WindowId>,
        layout: TabLayout,
    },
    Dock {
        window: WindowId,
        op: crate::docks::DockOp,
    },
    SwitchProfile {
        window: WindowId,
        profile: ProfileId,
    },
    PromoteLittleArdia {
        window: WindowId,
    },
    NewTab {
        window: WindowId,
        tab: NewTab,
    },
    ActivateTab {
        tab: TabId,
    },
    SelectTabAt {
        window: WindowId,
        index: Option<usize>,
    },
    CycleTab {
        window: WindowId,
        delta: i32,
    },
    CloseTabs {
        tabs: Vec<TabId>,
        last_closes_window: bool,
    },
    CloseSyncedTabs {
        tabs: Vec<TabId>,
    },
    CloseTabsClosedElsewhere {
        tabs: Vec<TabId>,
    },
    ForgetTabs {
        tabs: Vec<TabId>,
    },
    CancelFreshTab {
        tab: TabId,
        previous: TabId,
    },
    ReopenClosed {
        window: Option<WindowId>,
    },
    RestoreClosed {
        id: EntryId,
        window: Option<WindowId>,
    },
    RestoreLayout {
        window: WindowId,
        layout: Box<crate::saved_layout::SavedLayout>,
        close_others: bool,
    },
    ClearRecentlyClosed {
        window: Option<WindowId>,
    },
    MoveTab {
        tab: TabId,
        window: WindowId,
        index: usize,
    },
    MoveTabs {
        tabs: Vec<TabId>,
        window: WindowId,
        before: Option<TabId>,
    },
    SetPin {
        tab: TabId,
        pin: Option<TabPin>,
    },
    DropPinnedRows {
        tabs: Vec<TabId>,
        before: Option<TabId>,
    },
    PinTabs {
        tabs: Vec<TabId>,
        pin: Option<TabPin>,
    },
    MoveTabsToProfile {
        tabs: Vec<TabId>,
        profile: ProfileId,
        before: Option<TabId>,
        background: bool,
    },
    DropTabsInProfile {
        tabs: Vec<TabId>,
        profile: ProfileId,
        before: Option<TabId>,
        lane: ProfileLane,
    },
    RenameTab {
        tab: TabId,
        title: Option<String>,
    },
    SetTileLetters {
        tab: TabId,
        letters: Option<String>,
    },
    SetTabLiveItem {
        tab: TabId,
        live_item: Option<crate::model::LiveItem>,
        home: Option<Option<String>>,
    },
    SetTabIcon {
        tab: TabId,
        icon: Option<String>,
    },
    SetMuted {
        tab: TabId,
        muted: bool,
    },
    SetSiteMuted {
        tab: TabId,
        muted: bool,
    },
    SetZoom {
        tab: TabId,
        zoom: f64,
    },
    SetEngine {
        tab: TabId,
        engine: Option<PageEngine>,
    },
    MovePage {
        tab: TabId,
        engine: PageEngine,
    },
    MarkPageMade {
        tab: TabId,
        engine: Option<PageEngine>,
    },
    RequestAgain {
        tab: TabId,
    },
    Navigate {
        tab: TabId,
        input: String,
    },
    UpdatePage {
        tab: TabId,
        update: PageUpdate,
    },
    SetPrompts {
        tab: TabId,
        prompts: Vec<SitePrompt>,
    },
    SleepTabs {
        tabs: Vec<TabId>,
    },
    UnloadTopApp {
        tab: TabId,
    },
    PopOutTopApp {
        tab: TabId,
    },
    ForgetPages {
        tabs: Vec<TabId>,
    },
    DuplicateTab {
        tab: TabId,
        background: bool,
    },
    SelectTabs {
        window: WindowId,
        tabs: Vec<TabId>,
    },
    ReturnToPinnedUrl {
        tab: TabId,
    },
    SetPinnedUrl {
        tab: TabId,
        url: Option<String>,
    },
    ToggleReopenAtPinnedUrl {
        tab: TabId,
    },
    ClearUnpinned {
        window: WindowId,
    },
    CloseDuplicateTabs {
        window: WindowId,
    },
    ArrangeTabs {
        window: WindowId,
        tabs: Vec<TabId>,
        moved: Vec<TabId>,
    },
    CleanUpTabs {
        tabs: Vec<TabId>,
    },
    TidyTabs {
        window: WindowId,
        profile: Option<ProfileId>,
    },
    TidyPins {
        window: WindowId,
    },
    UntidyTabs {
        tidied: crate::tidy::Tidied,
    },
    Rearrange {
        from: Box<crate::arrangement::Arrangement>,
        to: Box<crate::arrangement::Arrangement>,
    },
    UndoClear {
        window: WindowId,
    },
    RemoveClosedPin {
        tab: TabId,
    },
    CreateGroup {
        tabs: Vec<TabId>,
        name: String,
    },
    GroupTabs {
        tabs: Vec<TabId>,
        name: String,
        pinned: bool,
    },
    UpdateGroup {
        group: GroupId,
        patch: GroupPatch,
    },
    AddToGroup {
        group: GroupId,
        tabs: Vec<TabId>,
    },
    DropIntoGroup {
        group: GroupId,
        tabs: Vec<TabId>,
    },
    RemoveFromGroups {
        tabs: Vec<TabId>,
    },
    Ungroup {
        group: GroupId,
    },
    CloseGroup {
        group: GroupId,
    },
    DeleteGroup {
        group: GroupId,
    },
    DuplicateGroup {
        group: GroupId,
    },
    NewNestedGroup {
        parent: GroupId,
    },
    MoveGroupToWindow {
        group: GroupId,
        window: WindowId,
    },
    MoveGroupToProfile {
        group: GroupId,
        profile: ProfileId,
        background: bool,
        place: Option<GroupPlace>,
    },
    SplitTabs {
        tabs: Vec<TabId>,
        orientation: Orientation,
    },
    OpenSplitPane {
        window: WindowId,
        side: SplitSide,
        url: Option<String>,
    },
    RemoveFromSplit {
        tab: TabId,
    },
    Unsplit {
        split: SplitId,
    },
    SwapPanes {
        a: TabId,
        b: TabId,
    },
    ResizeSplit {
        split: SplitId,
        sizes: Vec<f64>,
    },
    RestackSplit {
        split: SplitId,
        stack_sizes: [f64; 2],
    },
    FlipSplit {
        split: SplitId,
    },
    ReverseSplit {
        split: SplitId,
    },
    FocusPane {
        window: WindowId,
        delta: i32,
    },
    MovePane {
        tab: TabId,
        direction: PaneDirection,
    },
    DropIntoSplit {
        tab: TabId,
        anchor: TabId,
        side: SplitSide,
    },
    SplitLinkTab {
        tab: TabId,
        page: TabId,
    },
    MoveGroup {
        group: GroupId,
        before: Option<TabId>,
        pinned: bool,
        parent: Option<GroupId>,
    },
    AddToTileFolder {
        tabs: Vec<TabId>,
        onto: TabId,
        before: Option<TabId>,
    },
    LeaveTileFolder {
        tabs: Vec<TabId>,
    },
    RenameTileFolder {
        window: WindowId,
        folder: String,
        name: String,
    },
    ReplaceSplitPane {
        pane: TabId,
        tab: TabId,
    },
    PutTabInPane {
        pane: TabId,
        tab: TabId,
    },
    RemoveEmptySplitPane {
        tab: TabId,
    },
    CreateProfile {
        name: String,
        color: Option<ProfileColor>,
        icon: Option<String>,
    },
    CreateProfileAs {
        id: ProfileId,
        name: String,
        color: Option<ProfileColor>,
        icon: Option<String>,
    },
    SetSyncMark {
        mark: String,
    },
    RememberFolderLooks {
        looks: Vec<(BookmarkId, FolderLook)>,
    },
    ForgetFolderLooks {
        engine: String,
        folders: Vec<BookmarkId>,
    },
    ForgetSyncRetired {
        profiles: Vec<String>,
    },
    UpdateProfile {
        profile: ProfileId,
        patch: ProfilePatch,
    },
    ShareProfileData {
        profile: ProfileId,
        with: ProfileId,
    },
    DeleteProfile {
        profile: ProfileId,
    },
    CreateContainer {
        profile: ProfileId,
        name: String,
        color: ColorChoice,
        icon: Option<String>,
    },
    UpdateContainer {
        profile: ProfileId,
        container: ContainerId,
        name: String,
        color: ColorChoice,
        icon: Option<String>,
    },
    DeleteContainer {
        profile: ProfileId,
        container: ContainerId,
    },
    OpenInContainer {
        profile: ProfileId,
        container: Option<ContainerId>,
        window: Option<WindowId>,
        url: Option<String>,
        new_window: bool,
    },
    MoveTabToContainer {
        tab: TabId,
        container: Option<ContainerId>,
    },
    ReorderProfiles {
        order: Vec<ProfileId>,
    },
    UpdateSettings {
        patch: SettingsPatch,
        from_sync: bool,
    },
    ApplySyncedSettings {
        patch: SettingsPatch,
        choice_revisions: Vec<(String, u64)>,
    },
    InferSettings {
        patch: SettingsPatch,
    },
    SetShortcut {
        id: String,
        shortcut: Option<Shortcut>,
    },
    ResetShortcut {
        id: String,
    },
    SetFind {
        tab: TabId,
        find: FindState,
    },
    SetPopover {
        window: WindowId,
        popover: Option<Popover>,
    },
    SetCommandBar {
        window: WindowId,
        state: CommandBarState,
    },
    OpenPeek {
        window: WindowId,
        url: String,
        source: Option<TabId>,
    },
    ClosePeek {
        window: WindowId,
    },
    OpenPeekAt {
        window: WindowId,
        url: String,
        source: Option<TabId>,
        click_px: [f32; 2],
    },
    PromotePeek {
        window: WindowId,
    },
    PromotePeekBehind {
        window: WindowId,
    },
    PushToast {
        window: WindowId,
        toast: Toast,
    },
    DismissToast {
        window: WindowId,
        id: u64,
    },
    UpsertDownload {
        download: Box<Download>,
    },
    RemoveDownload {
        id: String,
    },
    ClearDownloads {
        window: Option<WindowId>,
    },
    RecordVisit {
        profile: ProfileId,
        url: String,
        title: String,
        favicon: Option<String>,
    },
    UpdateVisit {
        profile: ProfileId,
        url: String,
        title: String,
        favicon: Option<String>,
    },
    RemoveHistory {
        profile: ProfileId,
        url: String,
    },
    RemoveHistoryPages {
        profile: ProfileId,
        urls: Vec<String>,
    },
    ClearHistory {
        profile: ProfileId,
        since: Option<Millis>,
        until: Millis,
    },
    RecordTypedRedirect {
        profile: ProfileId,
        url: String,
        target_url: String,
        title: String,
        favicon: Option<String>,
        counts_visit: bool,
    },
    ReplaceHistory {
        profile: ProfileId,
        entries: Vec<crate::history::HistoryEntry>,
    },
    AddBookmark {
        profile: ProfileId,
        parent: Option<BookmarkId>,
        title: String,
        url: String,
    },
    RemoveBookmark {
        profile: ProfileId,
        id: BookmarkId,
    },
    MoveBookmark {
        profile: ProfileId,
        id: BookmarkId,
        parent: BookmarkId,
        index: Option<usize>,
    },
    SetAirTraffic {
        config: AirTrafficConfig,
    },
    RenameBookmark {
        profile: ProfileId,
        id: BookmarkId,
        title: String,
    },
    UpdateBookmark {
        profile: ProfileId,
        id: BookmarkId,
        title: Option<String>,
        url: Option<String>,
    },
    AddBookmarkFolder {
        profile: ProfileId,
        parent: Option<BookmarkId>,
        title: String,
        index: Option<usize>,
    },
    AddBookmarkAt {
        profile: ProfileId,
        parent: Option<BookmarkId>,
        index: Option<usize>,
        title: String,
        url: String,
    },
    MoveBookmarks {
        profile: ProfileId,
        ids: Vec<BookmarkId>,
        parent: BookmarkId,
        index: Option<usize>,
    },
    RemoveBookmarks {
        profile: ProfileId,
        ids: Vec<BookmarkId>,
    },
    RestoreBookmarks {
        profile: ProfileId,
        removed: crate::bookmarks::RemovedBookmarks,
    },
}

#[cfg(test)]
mod tests {
    use crate::windows::WindowKind;
    use crate::{Action, ActionError, BrowserState, IdGen, NewTab, ProfileId};

    fn synced(require_profile: &ProfileId, window: &crate::WindowId) -> Action {
        Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some("https://example.com/synced".into()),
                require_profile: Some(require_profile.clone()),
                ..NewTab::default()
            },
        }
    }

    #[test]
    fn a_new_tab_that_requires_a_profile_opens_nothing_once_the_window_shows_another() {
        let ids = IdGen::with_launch("require");
        let mut s = BrowserState::default();
        let window = s
            .apply(
                Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://example.com/first".into()),
                    frame: None,
                },
                0,
                &ids,
            )
            .unwrap()
            .window
            .unwrap();
        let first = s.windows[&window].profile_id.clone();
        let work = ProfileId::new("work");
        s.apply(
            Action::CreateProfileAs {
                id: work.clone(),
                name: "Work".into(),
                color: None,
                icon: None,
            },
            0,
            &ids,
        )
        .unwrap();
        s.apply(
            Action::SwitchProfile {
                window: window.clone(),
                profile: work.clone(),
            },
            0,
            &ids,
        )
        .unwrap();
        assert_eq!(s.windows[&window].profile_id, work);
        let tabs = s.tabs.len();
        let strip = s.windows[&window].tab_ids.clone();
        let refused = s.apply(synced(&first, &window), 0, &ids);
        assert!(
            matches!(refused, Err(ActionError::Invalid(_))),
            "{refused:?}"
        );
        assert_eq!(s.tabs.len(), tabs, "a refused tab opens nothing");
        assert_eq!(s.windows[&window].tab_ids, strip);
        assert!(
            s.tabs
                .values()
                .all(|t| t.url != "https://example.com/synced")
        );

        let opened = s
            .apply(synced(&work, &window), 0, &ids)
            .unwrap()
            .tab
            .unwrap();
        assert_eq!(s.tabs[&opened].profile_id, work);
        assert_eq!(s.tabs[&opened].url, "https://example.com/synced");
    }
}
