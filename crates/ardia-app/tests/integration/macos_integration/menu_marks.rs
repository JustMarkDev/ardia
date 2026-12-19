use std::sync::Arc;

use ardia_state::BrowserState;
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};

use crate::common::Harness;
use ardia_app::menu_bridge::native;
use ardia_engine::macos::menu::{MenuBar, MenuItem};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, ProfileId};

fn find<'a>(
    items: &'a [MenuItem],
    command: &str,
    arg: Option<&str>,
) -> Option<&'a ardia_engine::macos::menu::CommandItem> {
    items.iter().find_map(|item| match item {
        MenuItem::Command(c) if c.command == command && c.arg.as_deref() == arg => Some(c),
        MenuItem::Submenu(menu) => find(&menu.items, command, arg),
        _ => None,
    })
}

fn built(h: &Harness) -> MenuBar {
    let state = h.state();
    let context = native::menu_context(&state, &h.app.recently_closed());
    let mut bar = native::menu_bar(&context);
    native::apply_marks(&mut bar, &h.app.menu_marks(&state));
    bar
}

fn command<'a>(
    bar: &'a MenuBar,
    command: &str,
    arg: Option<&str>,
) -> &'a ardia_engine::macos::menu::CommandItem {
    bar.menus
        .iter()
        .find_map(|menu| find(&menu.items, command, arg))
        .unwrap_or_else(|| panic!("{command} is in the menu bar"))
}

#[test]
fn the_built_bar_carries_checks_disabled_items_and_titles() {
    let h = Harness::new("menu-marks");
    h.settings(SettingsPatch::new().set("minimalismMode", true));
    let bar = built(&h);
    assert!(command(&bar, "toggleMinimalism", None).checked);
    assert!(command(&bar, "setAppearance", Some("auto")).checked);
    assert!(!command(&bar, "setAppearance", Some("dark")).checked);
    assert!(!command(&bar, "mergeAllWindows", None).enabled);
    assert!(command(&bar, "togglePinnedFold", None).hidden);
    assert_eq!(
        command(&bar, "togglePinnedRow", None).title,
        "Move to Pinned in Personal"
    );
}

#[test]
fn move_to_window_lists_only_the_other_windows() {
    let h = Harness::new("menu-marks");
    let first = h.window();
    h.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap();
    h.pump();
    let state = h.state();
    let focused = ardia_app::menu_bridge::focused_window(&state).unwrap();
    let context = native::menu_context(&state, &[]);
    assert_eq!(context.windows.len(), 1);
    assert!(
        context
            .windows
            .iter()
            .all(|entry| entry.id != focused.to_string())
    );
    assert!(context.windows.iter().all(|entry| !entry.current));
    assert!(context.windows[0].title.starts_with("Personal — "));
    assert!(h.windows(WindowKind::Main).contains(&first));
}

#[test]
fn closed_groups_get_their_own_history_section() {
    let h = Harness::new("menu-marks");
    let a = h.open_active("https://a.example/");
    let b = h.open_active("https://b.example/");
    let group = h
        .app
        .dispatch_action(Action::CreateGroup {
            tabs: vec![a, b],
            name: "Trip".into(),
        })
        .unwrap()
        .group
        .unwrap();
    h.pump();
    let name = h
        .state()
        .groups
        .get(&group)
        .map(|g| g.name.clone())
        .expect("the group");
    let expected = format!("{name} (2 Tabs)");
    h.app
        .store()
        .dispatch(Action::CloseGroup { group })
        .unwrap();
    h.pump();
    let state = h.state();
    let context = native::menu_context(&state, &h.app.recently_closed());
    assert_eq!(
        context
            .recently_closed_groups
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>(),
        [expected.as_str()]
    );
    let bar = native::menu_bar(&context);
    let entry = &context.recently_closed_groups[0];
    assert_eq!(
        command(&bar, "restoreClosed", Some(entry.id.as_str())).title,
        expected
    );
    h.app
        .run_command("restoreClosed", Some(entry.id.as_str()))
        .unwrap();
    h.pump();
    assert!(h.state().groups.values().any(|g| g.name == name));
}

#[test]
fn hidden_bookmarks_hide_the_bookmarks_menu_and_its_items() {
    let h = Harness::new("menu-marks");
    let shown = native::menu_bar(&native::menu_context(&h.state(), &[]));
    let bookmarks = shown.menus.iter().find(|m| m.title == "Bookmarks").unwrap();
    assert!(!bookmarks.hidden);
    assert!(
        bookmarks
            .items
            .iter()
            .any(|item| matches!(item, MenuItem::Submenu(menu) if menu.title == "Bookmarks Bar"))
    );
    assert!(
        bookmarks
            .items
            .iter()
            .any(|item| matches!(item, MenuItem::Submenu(menu) if menu.title == "Other Bookmarks"))
    );

    h.settings(SettingsPatch::new().set("showBookmarks", false));
    let hidden = native::menu_bar(&native::menu_context(&h.state(), &[]));
    assert!(
        hidden
            .menus
            .iter()
            .find(|m| m.title == "Bookmarks")
            .unwrap()
            .hidden
    );
    let tabs = hidden.menus.iter().find(|m| m.title == "Tabs").unwrap();
    assert!(find(&tabs.items, "bookmarkPage", None).is_none());
}

#[test]
fn a_drawn_menu_bar_greys_what_cannot_run() {
    let h = Harness::new("menu-marks");
    h.open_active("https://no-history.example/");
    let app = h.app.clone();
    let available = move |command: &str, arg: Option<&str>| app.command_enabled(command, arg);
    let mut bar = built(&h);
    assert!(
        command(&bar, "back", None).enabled,
        "marks alone leave Back on"
    );
    native::apply_availability(&mut bar, &available);
    assert!(
        !command(&bar, "back", None).enabled,
        "no history to go back to"
    );
    assert!(
        !command(&bar, "reopenClosedTab", None).enabled,
        "nothing was closed"
    );
    assert_ne!(
        native::availability_signature(&built(&h), &available),
        native::availability_signature(&built(&h), &|_, _| true),
        "availability changes the menu signature"
    );
}

#[test]
fn deep_bookmark_folders_keep_their_bookmarks_in_the_menu() {
    let now = 1_795_000_000_000;
    let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), now);
    let key = state.engine_profile(&ProfileId::new("default"));
    let ids = IdGen::with_launch("deep-bookmark-menu");
    let mut tree = ardia_state::bookmarks::BookmarkTree::new(&key, now);
    let mut parent = tree.bar();
    for level in 0..9 {
        parent = tree
            .add_folder(&ids, &parent, None, &format!("Level {level}"), now)
            .unwrap();
    }
    tree.add_url(&ids, &parent, None, "Deep", "https://deep.example/", now)
        .unwrap();
    Arc::make_mut(&mut state.bookmarks).insert(key, Arc::new(tree));
    let context = native::menu_context(&state, &[]);
    let mut rows = &context.bookmarks.bar;
    for level in 0..9 {
        let folder = rows
            .iter()
            .find(|row| row.title == format!("Level {level}"))
            .unwrap_or_else(|| panic!("folder {level} is listed"));
        rows = folder
            .children
            .as_ref()
            .expect("a folder lists its children");
    }
    assert!(
        rows.iter()
            .any(|row| row.url.as_deref() == Some("https://deep.example/")),
        "a bookmark nine folders down is in the menu: {rows:?}"
    );
}

#[test]
fn show_onboarding_is_only_in_debug_builds() {
    let h = Harness::new("menu-marks");
    let context = native::menu_context(&h.state(), &[]);
    assert_eq!(context.show_onboarding, cfg!(debug_assertions));
}
