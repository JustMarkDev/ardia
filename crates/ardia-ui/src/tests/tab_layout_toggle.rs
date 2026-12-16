use std::sync::Arc;

use ardia_state::commands::{COMMANDS, Command};
use ardia_state::model::TabLayout;
use ardia_state::shortcuts::{Platform, ShiftLayer, Shortcut, default_sources};
use ardia_state::windows::WindowKind;
use gpui::{SharedString, TestAppContext};

use super::support::settings_window;
use super::support::{Browser, OpenWindow};
use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::popovers::context_menu::{MenuEntry, find};
use crate::sidebar::app_menu::app_menu;
use crate::{UiHost, bind_global_keybindings};

const TOGGLE: &str = "toggleTabLayout";

fn layout(browser: &Browser) -> TabLayout {
    browser.state().tab_layout(browser.window.as_str())
}

#[gpui::test]
fn the_layout_shortcut_and_command_flip_between_the_sidebar_and_top_tabs(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    assert_eq!(layout(&browser), TabLayout::Sidebar);
    browser.keys(cx, "shift-cmd-s");
    assert_eq!(layout(&browser), TabLayout::Top);
    assert!(browser.bounds(cx, "tab-strip").is_some());
    assert!(browser.bounds(cx, "sidebar").is_none());
    browser.keys(cx, "shift-cmd-s");
    assert_eq!(layout(&browser), TabLayout::Sidebar);
    assert!(browser.bounds(cx, "sidebar").is_some());
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::command(TOGGLE), window, cx)
    });
    cx.run_until_parked();
    assert_eq!(layout(&browser), TabLayout::Top);
}

#[test]
fn every_platform_binds_the_layout_toggle_to_one_unshared_chord() {
    let expected = Shortcut::parse_glyphs("⇧⌘S").expect("keys");
    for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
        let sources = default_sources(platform, &[]);
        let map = crate::keybindings::resolve_bindings_on(
            &sources,
            std::iter::empty(),
            &ShiftLayer::us(),
        );
        let bound = *map
            .primary(TOGGLE)
            .unwrap_or_else(|| panic!("{platform:?} binds {TOGGLE}"));
        assert!(
            map.layer().same_press(bound, expected),
            "{platform:?} binds {TOGGLE} to {}",
            bound.format(platform)
        );
        let sharing: Vec<&str> = sources
            .iter()
            .map(|source| source.id.as_str())
            .filter(|id| *id != TOGGLE)
            .filter(|id| {
                map.bindings(id)
                    .iter()
                    .any(|other| map.layer().same_press(*other, bound))
            })
            .collect();
        assert!(
            sharing.is_empty(),
            "{platform:?}: {sharing:?} share {TOGGLE}'s chord"
        );
    }
}

fn commands(entries: &[MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .flat_map(|entry| match entry {
            MenuEntry::Item(item) => vec![item.key.to_string()],
            MenuEntry::Submenu(sub) => commands(&sub.children),
            _ => Vec::new(),
        })
        .collect()
}

#[gpui::test]
fn the_windows_and_linux_app_menu_offers_browser_layout_with_the_toggle_hint(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let state = browser.state();
    let window = state
        .window(browser.window.as_str())
        .map(|window| window.as_ref().clone())
        .expect("window");
    let menu = app_menu(&state, &window);
    let listed = commands(&menu);
    for command in [
        Command::NewTab,
        Command::NewWindow,
        Command::NewIncognitoWindow,
        Command::OpenSettings,
        Command::ShowHistory,
        Command::Downloads,
        Command::ManageExtensions,
        Command::Quit,
    ] {
        assert!(
            listed.iter().any(|id| id == command.id()),
            "{} is missing from {listed:?}",
            command.id()
        );
    }
    let Some(MenuEntry::Submenu(layout)) = find(&menu, &["Browser Layout"]) else {
        panic!("the app menu has Browser Layout");
    };
    let item = |key: &str| {
        layout
            .children
            .iter()
            .find_map(|entry| match entry {
                MenuEntry::Item(item) if item.key.as_ref() == key => Some(item.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Browser Layout lists {key}"))
    };
    let hint = crate::keybindings::hint(&state, TOGGLE).expect("the toggle has a shortcut");
    assert!(item("layout:sidebarLeft").checked);
    assert_eq!(item("layout:top").shortcut.as_deref(), Some(hint.as_str()));
    assert!(
        item("layout:top")
            .msgs
            .contains(&Msg::Command(SharedString::from("setTabLayout:top")))
    );
}

#[gpui::test]
fn settings_shortcuts_list_the_layout_toggle_and_other_hidden_menu_commands(
    cx: &mut TestAppContext,
) {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    handle.read_view(cx, |view, _| {
        let rows = crate::settings::panes::shortcut_entries(view);
        let platform = Platform::current();
        let map = view.state.shortcut_map(platform);
        let row = rows
            .iter()
            .find(|row| row.id.as_ref() == TOGGLE)
            .expect("Settings › Shortcuts lists Show Tabs in Sidebar");
        assert_eq!(row.title.as_ref(), "Show Tabs in Sidebar");
        assert_eq!(
            row.shown,
            map.primary(TOGGLE).expect("bound").format(platform)
        );
        if platform.is_mac() {
            assert_eq!(row.menu, "View");
            assert_eq!(row.submenu, "Browser Layout");
        }
        for hidden in [
            Command::EmailPageLocation,
            Command::MoveTabUp,
            Command::MoveTabDown,
        ] {
            assert!(
                rows.iter().any(|row| row.id.as_ref() == hidden.id()),
                "Settings › Shortcuts lists {}",
                hidden.id()
            );
        }
        assert!(COMMANDS.iter().any(|spec| spec.command.id() == TOGGLE));
    });
}
