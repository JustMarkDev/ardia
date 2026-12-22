use std::collections::BTreeSet;

use ardia_state::commands::{COMMANDS, Command, InLittleArdia, Scope};
use ardia_state::model::{PageEngine, TabLayout};
use ardia_state::settings::AddressBar;
use ardia_state::splits::PaneDirection;
use ardia_state::tabs::Tab;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, ProfileId, TabId, WindowId};

pub const BOOKMARK_COMMANDS: &[&str] = &[
    "bookmarkPage",
    "addBookmarkToFolder",
    "openBookmark",
    "manageBookmarks",
    "exportBookmarks",
    "bookmarkAllTabs",
    "setBookmarksBar",
    "toggleBookmarksBar",
    "addFolderToSidebar",
    "restoreArcFolders",
];

const PRIVATE_WINDOW_OFF: &[&str] = &[
    "mergeAllWindows",
    "moveTabToProfile",
    "moveTabToWindow",
    "switchProfile",
    "nextProfile",
    "previousProfile",
    "setBookmarksBar",
    "toggleBookmarksBar",
    "toggleAdaptiveDarkModeForSite",
];

const SPLIT_PANE_MOVES: &[(&str, PaneDirection)] = &[
    ("moveSplitPaneLeft", PaneDirection::Left),
    ("moveSplitPaneRight", PaneDirection::Right),
    ("moveSplitPaneUp", PaneDirection::Up),
    ("moveSplitPaneDown", PaneDirection::Down),
];

pub const HIDDEN_WHEN_DISABLED: &[&str] = &["togglePinnedFold"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MenuMarks {
    pub checked: BTreeSet<String>,
    pub disabled: BTreeSet<String>,
    pub titles: Vec<(String, String)>,
}

pub fn state_key(command: &str, arg: Option<&str>) -> String {
    match arg {
        Some(arg) => format!("{command}:{arg}"),
        None => command.to_owned(),
    }
}

impl MenuMarks {
    pub fn is_disabled(&self, command: &str, arg: Option<&str>) -> bool {
        self.disabled.contains(command) || self.disabled.contains(&state_key(command, arg))
    }

    pub fn is_checked(&self, command: &str, arg: Option<&str>) -> bool {
        self.checked.contains(&state_key(command, arg))
    }

    pub fn title(&self, command: &str, arg: Option<&str>) -> Option<&str> {
        let key = state_key(command, arg);
        self.titles
            .iter()
            .find(|(id, _)| *id == key)
            .map(|(_, title)| title.as_str())
    }

    fn disable(&mut self, commands: impl IntoIterator<Item = impl Into<String>>) {
        self.disabled.extend(commands.into_iter().map(Into::into));
    }

    fn retitle(&mut self, key: &str, title: impl Into<String>) {
        self.titles.retain(|(id, _)| id != key);
        self.titles.push((key.to_owned(), title.into()));
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

pub fn toggle_pin_title(tab: &Tab) -> &'static str {
    match &tab.pin {
        Some(pin) if pin.is_row() => "Unpin",
        Some(_) => "Unpin from Top Apps",
        None => "Move to Top Apps",
    }
}

pub fn move_pinned_title(state: &BrowserState, tab: &Tab) -> String {
    if tab.pin.is_some() {
        return "Move out of Pinned".to_owned();
    }
    let name = state
        .profile(tab.profile_id.as_str())
        .map_or_else(|| "Profile".to_owned(), |p| p.name.clone());
    format!("Move to Pinned in {name}")
}

pub fn bookmark_profile(state: &BrowserState, window: Option<&WindowId>) -> ProfileId {
    let profile = window
        .and_then(|id| state.window(id.as_str()))
        .map(|w| match w.kind {
            WindowKind::Incognito => w.profile_id.incognito_original(),
            _ => w.profile_id.clone(),
        });
    profile
        .filter(|p| state.profile(p.as_str()).is_some())
        .unwrap_or_else(|| ProfileId::new(&state.settings.default_profile_id))
}

fn selected_tab_ids(state: &BrowserState, window: &WindowId) -> Vec<TabId> {
    let Some(w) = state.window(window.as_str()) else {
        return Vec::new();
    };
    let view: Vec<TabId> = state
        .view_tabs(window.as_str(), None)
        .into_iter()
        .map(|t| t.id.clone())
        .collect();
    let picked: Vec<TabId> = view
        .iter()
        .filter(|id| w.chrome.selection.contains(id))
        .cloned()
        .collect();
    if !picked.is_empty() {
        return picked;
    }
    state
        .active_tab(window.as_str())
        .map(|t| vec![t.id.clone()])
        .unwrap_or_default()
}

fn has_collapsible_pinned(
    state: &BrowserState,
    window: &WindowId,
    live_folders_in: &dyn Fn(&ProfileId) -> bool,
) -> bool {
    let Some(w) = state.window(window.as_str()) else {
        return false;
    };
    if state.profile(w.profile_id.as_str()).is_none()
        || state.tab_layout(window.as_str()) != TabLayout::Sidebar
    {
        return false;
    }
    if w.kind != WindowKind::Incognito && live_folders_in(&w.profile_id) {
        return true;
    }
    w.tab_ids
        .iter()
        .filter_map(|id| state.tab(id.as_str()))
        .any(|tab| {
            if tab.profile_id != w.profile_id {
                return false;
            }
            if tab.pin.as_ref().is_some_and(|pin| pin.is_row()) {
                return true;
            }
            tab.pin.is_none()
                && tab.live_item.is_none()
                && state
                    .group_of(tab.id.as_str())
                    .is_some_and(|g| g.pinned && g.parent_id.is_none())
                && !state.is_empty_card_tab(tab)
        })
}

fn can_hide_elements(state: &BrowserState, tab: &Tab) -> bool {
    ardia_ui::site::model::hiding_host(&tab.url).is_some()
        && ardia_state::engines::tab_engine(state, tab.id.as_str()) != PageEngine::Webkit
}

fn setting_checks(state: &BrowserState, marks: &mut MenuMarks) {
    for spec in COMMANDS {
        let id = spec.command.id();
        let value = spec
            .toggles
            .or(spec.chooses)
            .and_then(|key| state.settings.get(key));
        match (spec.toggles.is_some(), value) {
            (true, Some(value)) if value.as_bool() == Some(true) => {
                marks.checked.insert(id.to_owned());
            }
            (false, Some(value)) if value.is_string() => {
                marks.checked.insert(state_key(id, value.as_str()));
            }
            _ => {}
        }
    }
}

pub fn menu_marks(
    state: &BrowserState,
    window: Option<&WindowId>,
    live_folders_in: &dyn Fn(&ProfileId) -> bool,
) -> MenuMarks {
    let mut marks = MenuMarks::default();
    marks.disable(
        COMMANDS
            .iter()
            .filter(|spec| spec.command.refusal().is_some())
            .map(|spec| spec.command.id()),
    );
    let w = window.and_then(|id| state.window(id.as_str()));
    let window = w.map(|w| w.id.clone());
    let tab = window
        .as_ref()
        .and_then(|id| state.active_tab(id.as_str()))
        .cloned();
    let peek = w
        .and_then(|w| state.shown_peek(w.id.as_str()))
        .and_then(|card| state.tab(card.tab_id.as_str()))
        .cloned();
    let page = |command: Command| {
        peek.as_ref()
            .filter(|_| command.acts_on_peek())
            .or(tab.as_ref())
    };
    let settings = &state.settings;

    let split = tab.as_ref().and_then(|t| state.split_of(t.id.as_str()));
    if split.is_none() {
        marks.disable(["focusNextPane", "focusPreviousPane"]);
    }
    for (command, direction) in SPLIT_PANE_MOVES {
        let neighbor = split
            .zip(tab.as_ref())
            .and_then(|(split, tab)| split.neighbor(tab.id.as_str(), *direction));
        if neighbor.is_none() {
            marks.disable([*command]);
        }
    }
    let in_sidebar = window
        .as_ref()
        .is_none_or(|id| state.tab_layout(id.as_str()) == TabLayout::Sidebar);
    if !in_sidebar {
        marks.disable(["toggleAddressBar", "toggleSidebarSide"]);
    }
    if settings.minimalism_mode {
        marks.disable(["toggleAddressBar"]);
    }
    if settings.minimalism_mode || (in_sidebar && settings.address_bar == AddressBar::Sidebar) {
        marks.disable(["toggleCompactToolbar"]);
    }
    match w {
        None => marks.disable(
            COMMANDS
                .iter()
                .filter(|spec| spec.scope != Scope::App)
                .map(|spec| spec.command.id()),
        ),
        Some(w) => {
            marks.disable(
                COMMANDS
                    .iter()
                    .filter(|spec| spec.scope == Scope::Page)
                    .filter(|spec| {
                        page(spec.command).is_none_or(|p| {
                            p.url.is_empty()
                                || (!spec.on_internal_pages && ardia_ui::pages::is_internal(&p.url))
                        })
                    })
                    .map(|spec| spec.command.id()),
            );
            if !page(Command::Stop).is_some_and(|p| p.live.loading) {
                marks.disable(["stop"]);
            }
            if w.kind == WindowKind::Incognito {
                marks.disable(PRIVATE_WINDOW_OFF.iter().copied());
            } else if let Some(tab) = &tab {
                marks.disable([state_key("moveTabToProfile", Some(tab.profile_id.as_str()))]);
            }
            let regular = state
                .window_order
                .iter()
                .filter_map(|id| state.window(id.as_str()))
                .filter(|w| w.kind == WindowKind::Main)
                .count();
            if regular < 2 {
                marks.disable(["mergeAllWindows"]);
            }
        }
    }
    if !settings.show_bookmarks {
        marks.disable(BOOKMARK_COMMANDS.iter().copied());
    }

    setting_checks(state, &mut marks);
    if settings.address_bar == AddressBar::Sidebar {
        marks.checked.insert("toggleAddressBar".into());
    }
    let right = settings.sidebar_side == ardia_state::model::SidebarSide::Right;
    if right {
        marks.checked.insert("toggleSidebarSide".into());
    }
    let layout = window
        .as_ref()
        .map_or(settings.tab_layout, |id| state.tab_layout(id.as_str()));
    if layout == TabLayout::Sidebar {
        marks.checked.insert("toggleTabLayout".into());
        marks.checked.insert(state_key(
            "setTabLayout",
            Some(if right { "sidebarRight" } else { "sidebarLeft" }),
        ));
    } else {
        marks.checked.insert("setTabLayout:top".into());
    }
    if let Some(id) = &window
        && !crate::control_ops::windows::tabs_shown_in(state, id.as_str())
    {
        marks.checked.insert("toggleSidebar".into());
    }

    if let Some(tab) = &tab {
        if tab.pin.is_some() {
            marks.retitle("togglePin", toggle_pin_title(tab));
        }
        if tab.pin.as_ref().is_some_and(|pin| pin.is_row()) {
            marks.retitle("togglePin:tile", "Move to Top Apps");
        }
    }
    if page(Command::ToggleAdaptiveDarkModeForSite).is_some_and(|p| {
        ardia_state::adaptive_dark::site_of(&p.url).is_some()
            && ardia_state::adaptive_dark::chosen_for(state, &p.url)
    }) {
        marks
            .checked
            .insert(Command::ToggleAdaptiveDarkModeForSite.id().into());
    }
    if let Some(page) = page(Command::BookmarkPage)
        && !page.url.is_empty()
        && state
            .bookmarks_of(&bookmark_profile(state, window.as_ref()))
            .is_some_and(|tree| tree.find_url(&page.url).is_some())
    {
        marks.retitle("bookmarkPage", "Edit Bookmark…");
    }
    if !settings.open_links_in_little_ardia {
        marks.retitle(
            "toggleOpenLinksInLittleArdia",
            "Open Links from Other Apps in Little Ardia",
        );
    }
    for command in [Command::HideElement, Command::ShowHiddenElements] {
        if !page(command).is_some_and(|p| can_hide_elements(state, p)) {
            marks.disable([command.id()]);
        }
    }

    if let (Some(id), Some(w)) = (&window, w) {
        if let Some(tab) = &tab {
            marks.retitle("togglePinnedRow", move_pinned_title(state, tab));
        }
        let selected = selected_tab_ids(state, id);
        let for_group = selected
            .iter()
            .filter(|id| {
                state
                    .tab(id.as_str())
                    .is_none_or(|t| !t.pin.as_ref().is_some_and(|pin| pin.is_tile()))
            })
            .count();
        if for_group == 0 {
            marks.disable(["newGroupWithTabs"]);
        }
        if for_group > 1 {
            marks.retitle(
                "newGroupWithTabs",
                format!("New Group with {}", plural(for_group, "Tab")),
            );
        }
        let bar = &w.chrome.command_bar;
        if selected.len() > 1 && !bar.open && bar.new_tab.is_none() {
            marks.retitle(
                "closeTab",
                format!("Close {}", plural(selected.len(), "Tab")),
            );
        }
        if !has_collapsible_pinned(state, id, live_folders_in) {
            marks.disable(["togglePinnedFold"]);
        } else if state
            .profile(w.profile_id.as_str())
            .and_then(|p| p.pinned_collapsed)
            .unwrap_or(false)
        {
            marks.retitle("togglePinnedFold", "Expand Pinned Tabs");
        }
    } else {
        marks.disable(["togglePinnedFold"]);
    }
    if peek.is_some() {
        marks.retitle("openFile", "Open Peek as Tab");
        if !w.is_some_and(|w| w.chrome.command_bar.open) {
            marks.retitle("closeTab", "Close Peek");
        }
    }
    if w.is_some_and(|w| w.kind == WindowKind::LittleArdia) {
        marks.disable(
            COMMANDS
                .iter()
                .filter(|spec| spec.little_ardia == InLittleArdia::Off)
                .map(|spec| spec.command.id()),
        );
        marks.retitle("openFile", "Open in Ardia");
    }
    marks
}

pub fn menu_list_field(
    state: &BrowserState,
    command: &str,
    arg: Option<&str>,
) -> Option<&'static str> {
    match command {
        "openBookmark" => Some("menu_bar_bookmark_opens"),
        "addFolderToSidebar" | "restoreArcFolders" => Some("menu_bar_bookmark_folder_adds"),
        "openExtension" => Some("menu_bar_extension_opens"),
        "restoreClosed"
            if arg.is_some_and(|id| state.closed.groups.iter().any(|g| g.id.as_str() == id)) =>
        {
            Some("menu_bar_closed_group_restores")
        }
        _ => None,
    }
}

impl crate::AppCoordinator {
    pub fn menu_marks(&self, state: &BrowserState) -> MenuMarks {
        let window = self.command_window(state);
        let live = crate::live::hub().map(|hub| hub.snapshot());
        let live_folders_in = |profile: &ProfileId| {
            live.as_ref().is_some_and(|live| {
                live.folder_order.iter().any(|id| {
                    live.folders
                        .get(id)
                        .is_some_and(|folder| folder.profile_id == profile.as_str())
                })
            })
        };
        menu_marks(state, window.as_ref(), &live_folders_in)
    }
}
