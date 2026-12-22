#![deny(clippy::wildcard_enum_match_arm)]

use ardia_state::{BrowserState, GroupId, ProfileId, TabId, WindowId};

use crate::host::UiHost;
use crate::msg::MenuTarget;
use crate::site::menus::SiteMenu;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Subject<'a> {
    Window,
    Tab(&'a TabId),
    Group(&'a GroupId),
    Profile(&'a ProfileId),
    Download(&'a str),
    Extension(&'a str),
    TileFolder(&'a str),
    LiveFolder(&'a str),
    LiveItem { folder: &'a str, item: &'a str },
}

fn subject(target: &MenuTarget) -> Subject<'_> {
    match target {
        MenuTarget::App
        | MenuTarget::SidebarOverflow
        | MenuTarget::StripOverflow
        | MenuTarget::Profile
        | MenuTarget::LittleProfile
        | MenuTarget::NewTab
        | MenuTarget::Extensions
        | MenuTarget::CastRoutes
        | MenuTarget::DownloadsButton
        | MenuTarget::Site(SiteMenu::AddExtension) => Subject::Window,
        MenuTarget::Page(tab)
        | MenuTarget::Tab(tab)
        | MenuTarget::Reload(tab)
        | MenuTarget::UrlBar(tab, _)
        | MenuTarget::ToolbarExtensions(tab, _)
        | MenuTarget::SplitPane(tab)
        | MenuTarget::CastSource(tab)
        | MenuTarget::Site(
            SiteMenu::Permission { tab, .. }
            | SiteMenu::Translate(tab)
            | SiteMenu::Engine(tab)
            | SiteMenu::AutoPip(tab)
            | SiteMenu::Connection(tab)
            | SiteMenu::More(tab),
        ) => Subject::Tab(tab),
        MenuTarget::PaneToolbar(menu) => Subject::Tab(&menu.tab),
        MenuTarget::Group(group) | MenuTarget::StripFolder(group) => Subject::Group(group),
        MenuTarget::ProfileItem(profile) => Subject::Profile(profile),
        MenuTarget::Download(id) => Subject::Download(id),
        MenuTarget::Extension(id) => Subject::Extension(id),
        MenuTarget::TileFolder(folder) | MenuTarget::TileFolderActions(folder) => {
            Subject::TileFolder(folder)
        }
        MenuTarget::LiveFolder(folder) => Subject::LiveFolder(folder),
        MenuTarget::LiveItem {
            folder,
            item,
            tab: _,
        } => Subject::LiveItem { folder, item },
    }
}

fn exists(
    subject: Subject<'_>,
    host: &dyn UiHost,
    state: &BrowserState,
    window: &WindowId,
) -> bool {
    match subject {
        Subject::Window => true,
        Subject::Tab(tab) => state.tab(tab.as_str()).is_some(),
        Subject::Group(group) => state.group(group.as_str()).is_some(),
        Subject::Profile(profile) => state.profile(profile.as_str()).is_some(),
        Subject::Download(id) => state.downloads.get(id).is_some(),
        Subject::Extension(id) => {
            let list = host.extensions(window);
            !list.loaded || list.find(id).is_some()
        }
        Subject::TileFolder(folder) => {
            crate::popovers::pin_prompts::tile_folder_of(state, window, folder).is_some()
        }
        Subject::LiveFolder(folder) => host
            .live()
            .is_some_and(|live| live.folders.contains_key(folder)),
        Subject::LiveItem { folder, item } => host
            .live()
            .is_some_and(|live| live.folder_item(folder, item).is_some()),
    }
}

pub fn drop_menu_without_target<At>(
    host: &dyn UiHost,
    state: &BrowserState,
    window: &WindowId,
    menu: &mut Option<(MenuTarget, At)>,
) -> bool {
    menu.take_if(|(target, _)| !exists(subject(target), host, state, window))
        .is_some()
}

pub fn drop_menu_outside_window<At>(
    host: &dyn UiHost,
    state: &BrowserState,
    window: &WindowId,
    menu: &mut Option<(MenuTarget, At)>,
) -> bool {
    menu.take_if(|(target, _)| {
        let subject = subject(target);
        !exists(subject, host, state, window)
            || matches!(subject, Subject::Tab(tab)
                if state.tab(tab.as_str()).is_none_or(|tab| tab.window_id != *window))
    })
    .is_some()
}
