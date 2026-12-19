use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use ardia_engine::macos::menu::{
    MenuBar, MenuBookmark, MenuBookmarks, MenuContext, MenuEntry, ProfileEntry, dia_menu_bar,
};
use ardia_state::{BrowserState, TabId};

use crate::coordinator::AppCoordinator;
use crate::menu_bridge::{focused_window, recently_closed_groups_in};

mod keys;
#[cfg(test)]
mod tests;
pub use keys::{
    apply_shortcuts, apply_shortcuts_on, commands_with_keys, keystroke, pressed_with_shift,
    shift_alias, standard_command, standard_items,
};

pub(crate) fn share_url(app: &AppCoordinator, tab: &TabId, url: &str) -> bool {
    use ardia_engine::macos::dialogs::{ShareItem, share};
    let anchor = app
        .window_of(tab)
        .and_then(|window| app.engine_window(&window))
        .and_then(|window| app.engine()?.window_host_view(window).ok());
    if let Some(anchor) = anchor {
        let rect = ardia_engine::Rect::new(0.0, 0.0, 1.0, 1.0);
        if let Err(problem) = share(&[ShareItem::Url(url.to_owned())], &anchor, rect) {
            log::warn!("the share sheet didn't open: {problem}");
        }
        return true;
    }
    false
}

impl AppCoordinator {
    pub(crate) fn menu_extensions(&self, state: &BrowserState) -> Vec<MenuEntry> {
        let Some(window) = focused_window(state) else {
            return Vec::new();
        };
        let Some((profile, private)) = self.extension_profile(&window) else {
            return Vec::new();
        };
        let bridge = self.bridge.lock();
        bridge
            .extension_lists
            .get(&profile)
            .into_iter()
            .flat_map(|items| items.iter())
            .filter(|(item, incognito)| item.enabled && item.has_action && (!private || *incognito))
            .map(|(item, _)| MenuEntry {
                id: item.id.clone(),
                title: item.name.clone(),
                current: false,
            })
            .collect()
    }
}

fn menu_bookmark_rows(
    tree: &ardia_state::bookmarks::BookmarkTree,
    folder: &str,
    depth: usize,
) -> Vec<MenuBookmark> {
    use ardia_state::bookmarks::BookmarkNode;
    tree.children(folder)
        .iter()
        .filter_map(|id| tree.get(id.as_str()))
        .map(|node| match node {
            BookmarkNode::Url { id, url, .. } => MenuBookmark {
                id: id.to_string(),
                title: node.label().to_owned(),
                url: Some(url.clone()),
                children: None,
            },
            BookmarkNode::Folder { id, .. } => MenuBookmark {
                id: id.to_string(),
                title: node.label().to_owned(),
                url: None,
                children: Some(if depth < ardia_state::bookmarks::MAX_BOOKMARK_DEPTH {
                    menu_bookmark_rows(tree, id.as_str(), depth + 1)
                } else {
                    Vec::new()
                }),
            },
        })
        .collect()
}

pub const RECENT_BOOKMARKS_SHOWN: usize = 5;

pub fn menu_bookmarks(state: &BrowserState) -> MenuBookmarks {
    use ardia_state::bookmarks::BookmarkNode;
    let window = focused_window(state);
    let profile = crate::menu_marks::bookmark_profile(state, window.as_ref());
    let Some(tree) = state.bookmarks_of(&profile) else {
        return MenuBookmarks::default();
    };
    let (bar, other) = (tree.bar(), tree.other());
    let mut recent: Vec<(ardia_state::Millis, MenuBookmark)> = tree
        .nodes()
        .filter_map(|node| match node {
            BookmarkNode::Url {
                id, url, added_at, ..
            } if tree
                .ancestors(id.as_str())
                .iter()
                .any(|a| *a == bar || *a == other) =>
            {
                Some((
                    *added_at,
                    MenuBookmark {
                        id: id.to_string(),
                        title: node.label().to_owned(),
                        url: Some(url.clone()),
                        children: None,
                    },
                ))
            }
            _ => None,
        })
        .collect();
    recent.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    MenuBookmarks {
        recent: recent
            .into_iter()
            .take(RECENT_BOOKMARKS_SHOWN)
            .map(|(_, row)| row)
            .collect(),
        bar: menu_bookmark_rows(tree, bar.as_str(), 0),
        other: menu_bookmark_rows(tree, other.as_str(), 0),
    }
}

pub fn menu_context(
    state: &BrowserState,
    recently_closed: &[(ardia_state::EntryId, String)],
) -> MenuContext {
    use ardia_state::windows::WindowKind;
    let focused = focused_window(state);
    let focused_window = focused.as_ref().and_then(|w| state.window(w.as_str()));
    let current_profile = focused_window.map(|w| w.profile_id.clone());
    let in_private = focused_window.is_some_and(|w| w.kind == WindowKind::Incognito);
    MenuContext {
        app_name: "Ardia".into(),
        profiles: ardia_ui::primitives::pop_up_menu::profile_menu_rows(state)
            .map(|row| ProfileEntry {
                id: row.id.to_string(),
                title: row.title.to_owned(),
                current: current_profile.as_ref() == Some(row.id),
                swatch: row.accent.to_u32() >> 8,
            })
            .collect(),
        windows: if in_private {
            Vec::new()
        } else {
            state
                .window_order
                .iter()
                .filter_map(|id| state.window(id.as_str()))
                .filter(|w| w.kind == WindowKind::Main && focused.as_ref() != Some(&w.id))
                .map(|w| MenuEntry {
                    id: w.id.to_string(),
                    title: ardia_ui::popovers::menu_items::window_title(state, w),
                    current: false,
                })
                .collect()
        },
        recently_closed: recently_closed
            .iter()
            .map(|(id, title)| MenuEntry {
                id: id.to_string(),
                title: title.clone(),
                current: false,
            })
            .collect(),
        recently_closed_groups: recently_closed_groups_in(state, focused.as_ref())
            .into_iter()
            .map(|(id, title)| MenuEntry {
                id: id.to_string(),
                title,
                current: false,
            })
            .collect(),
        extensions: Vec::new(),
        bookmarks: if state.settings.show_bookmarks {
            menu_bookmarks(state)
        } else {
            MenuBookmarks::default()
        },
        bookmarks_hidden: !state.settings.show_bookmarks,
        show_onboarding: cfg!(debug_assertions),
        video_tour: crate::app_commands::video_tour_url().is_some(),
    }
}

pub fn signature(context: &MenuContext) -> u64 {
    let mut hasher = DefaultHasher::new();
    context.profiles.hash(&mut hasher);
    context.windows.hash(&mut hasher);
    context.recently_closed.hash(&mut hasher);
    context.recently_closed_groups.hash(&mut hasher);
    context.extensions.hash(&mut hasher);
    context.bookmarks.hash(&mut hasher);
    context.bookmarks_hidden.hash(&mut hasher);
    hasher.finish()
}

pub fn marks_signature(marks: &crate::menu_marks::MenuMarks) -> u64 {
    let mut hasher = DefaultHasher::new();
    marks.hash(&mut hasher);
    hasher.finish()
}

pub fn apply_marks(bar: &mut MenuBar, marks: &crate::menu_marks::MenuMarks) {
    use ardia_engine::macos::menu::MenuItem;
    fn walk(items: &mut [MenuItem], marks: &crate::menu_marks::MenuMarks) {
        for item in items {
            match item {
                MenuItem::Command(command) => {
                    let arg = command.arg.as_deref();
                    if marks.is_checked(&command.command, arg) {
                        command.checked = true;
                    }
                    let follows_key_window = command.command == "findInPage" && arg.is_none();
                    if !follows_key_window && marks.is_disabled(&command.command, arg) {
                        command.enabled = false;
                        if crate::menu_marks::HIDDEN_WHEN_DISABLED
                            .contains(&command.command.as_str())
                        {
                            command.hidden = true;
                        }
                    }
                    if let Some(title) = marks.title(&command.command, arg) {
                        command.title = title.to_owned();
                    }
                }
                MenuItem::Submenu(menu) => walk(&mut menu.items, marks),
                _ => {}
            }
        }
    }
    for menu in &mut bar.menus {
        walk(&mut menu.items, marks);
    }
}

pub fn availability_signature(
    bar: &MenuBar,
    available: &dyn Fn(&str, Option<&str>) -> bool,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    for command in bar.commands() {
        if !available(&command.command, command.arg.as_deref()) {
            command.command.hash(&mut hasher);
            command.arg.hash(&mut hasher);
        }
    }
    hasher.finish()
}

pub fn apply_availability(bar: &mut MenuBar, available: &dyn Fn(&str, Option<&str>) -> bool) {
    use ardia_engine::macos::menu::MenuItem;
    fn walk(items: &mut [MenuItem], available: &dyn Fn(&str, Option<&str>) -> bool) {
        for item in items {
            match item {
                MenuItem::Command(command) => {
                    if command.enabled && !available(&command.command, command.arg.as_deref()) {
                        command.enabled = false;
                    }
                }
                MenuItem::Submenu(menu) => walk(&mut menu.items, available),
                _ => {}
            }
        }
    }
    for menu in &mut bar.menus {
        walk(&mut menu.items, available);
    }
}

pub fn titled_signature(context: &MenuContext, titles: &[(&str, &str)]) -> u64 {
    let mut hasher = DefaultHasher::new();
    signature(context).hash(&mut hasher);
    titles.hash(&mut hasher);
    hasher.finish()
}

pub const TILE_PIN_TITLE: &str = "Move Pinned Tab to Top Apps";

pub fn add_tile_pin_item(bar: &mut MenuBar, shown: bool) {
    use ardia_engine::macos::menu::MenuItem;
    fn walk(items: &mut Vec<MenuItem>, shown: bool) -> bool {
        let at = items.iter().position(|item| {
            matches!(item, MenuItem::Command(command) if command.command == "togglePin" && command.arg.is_none())
        });
        if let Some(at) = at {
            if let MenuItem::Command(command) = &items[at] {
                let mut tile = command.clone();
                tile.title = TILE_PIN_TITLE.to_owned();
                tile.arg = Some("tile".to_owned());
                tile.shortcut = None;
                tile.hidden = !shown;
                tile.enabled = shown;
                items.insert(at + 1, MenuItem::Command(tile));
            }
            return true;
        }
        items.iter_mut().any(|item| match item {
            MenuItem::Submenu(menu) => walk(&mut menu.items, shown),
            _ => false,
        })
    }
    for menu in &mut bar.menus {
        if walk(&mut menu.items, shown) {
            return;
        }
    }
}

pub fn route_undo(bar: &mut MenuBar) {
    use ardia_engine::macos::menu::{CommandItem, MenuItem};
    fn walk(items: &mut [MenuItem]) {
        for item in items {
            match item {
                MenuItem::Standard(standard) => {
                    let command = match standard.action.as_str() {
                        "undo:" => "undo",
                        "redo:" => "redo",
                        _ => continue,
                    };
                    *item = MenuItem::Command(CommandItem {
                        title: standard.title.clone(),
                        command: command.to_owned(),
                        arg: None,
                        shortcut: standard.shortcut.clone(),
                        hidden: standard.hidden,
                        alternate: standard.alternate,
                        enabled: true,
                        checked: false,
                        swatch: None,
                    });
                }
                MenuItem::Submenu(menu) => walk(&mut menu.items),
                _ => {}
            }
        }
    }
    for menu in &mut bar.menus {
        walk(&mut menu.items);
    }
}

pub fn retitle(bar: &mut MenuBar, titles: &[(&str, &str)]) {
    fn walk(items: &mut [ardia_engine::macos::menu::MenuItem], titles: &[(&str, &str)]) {
        for item in items {
            match item {
                ardia_engine::macos::menu::MenuItem::Command(command) => {
                    if let Some((_, title)) = titles.iter().find(|(id, _)| *id == command.command) {
                        command.title = (*title).to_owned();
                    }
                }
                ardia_engine::macos::menu::MenuItem::Submenu(menu) => walk(&mut menu.items, titles),
                _ => {}
            }
        }
    }
    for menu in &mut bar.menus {
        walk(&mut menu.items, titles);
    }
}

pub fn menu_bar(context: &MenuContext) -> MenuBar {
    dia_menu_bar(context)
}

#[test]
fn the_menu_does_not_queue_work_for_an_unloaded_extension_list() {
    use ardia_state::ids::IdGen;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use std::sync::Arc;

    let state = ardia_state::BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        1_795_000_000_000,
    );
    let store = Arc::new(ardia_state::BrowserStore::in_memory(
        state,
        IdGen::with_launch("menu-extension-list"),
    ));
    let engine = Arc::new(ardia_engine::MockBrowserEngine::started());
    let coordinator = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    coordinator.set_waker(|| {});
    coordinator.start();
    for _ in 0..12 {
        coordinator.poll_parked();
        if coordinator.pump().rounds == 0 && coordinator.poll_parked() == 0 {
            break;
        }
    }
    let state = coordinator.store.snapshot();
    assert!(crate::menu_bridge::focused_window(&state).is_some());
    coordinator.bridge.lock().extension_lists.clear();

    assert!(coordinator.menu_extensions(&state).is_empty());
    assert!(coordinator.bridge.lock().snapshots_pending.is_empty());
}
