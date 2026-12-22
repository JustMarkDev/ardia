use ardia_state::{GroupId, ProfileId, TabId};
use gpui::{Pixels, Point};

#[derive(Clone, Debug, PartialEq)]
pub enum MenuTarget {
    Page(TabId),
    App,
    SidebarOverflow,
    StripOverflow,
    Tab(TabId),
    Group(GroupId),
    StripFolder(GroupId),
    Profile,
    NewTab,
    CastSource(TabId),
    Extensions,
    ToolbarExtensions(TabId, Point<Pixels>),
    Extension(String),
    CastRoutes,
    Download(String),
    DownloadsButton,
    ProfileItem(ProfileId),
    LiveFolder(String),
    LiveItem {
        folder: String,
        item: String,
        tab: Option<TabId>,
    },
    Reload(TabId),
    SplitPane(TabId),
    PaneToolbar(crate::content::toolbar_menus::PaneMenu),
    UrlBar(TabId, Option<ardia_state::omnibox::PasteAction>),
    Site(crate::site::menus::SiteMenu),
    LittleProfile,
    TileFolder(String),
    TileFolderActions(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenameTarget {
    Tab(TabId),
    Group(GroupId),
}
