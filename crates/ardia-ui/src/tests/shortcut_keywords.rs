use std::sync::Arc;
use std::time::Duration;

use ardia_state::omnibox::bar_keywords::command_bar_keywords;
use ardia_state::windows::WindowKind;
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle};

use crate::mock::MockUiHost;
use crate::settings::SettingsWindowView;
use crate::settings::panes::{ShortcutHit, shortcut_hit};
use crate::{UiHost, bind_global_keybindings, open_settings_window};

fn auto_hide_tabs(query: &str) -> Option<ShortcutHit> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let named = ["Auto-Hide Tabs", "View", "⌘S", ""]
        .join("\n")
        .to_lowercase();
    let keywords = command_bar_keywords("toggleSidebar")
        .join("\n")
        .to_lowercase();
    shortcut_hit(&words, &named, &keywords)
}

#[test]
fn keyboard_shortcuts_finds_auto_hide_tabs_by_the_words_the_command_bar_knows_it_by() {
    for query in [
        "sidebar",
        "toggle sidebar",
        "hide sidebar",
        "show sidebar",
        "Hide Sidebar",
        "focus mode",
    ] {
        assert_eq!(auto_hide_tabs(query), Some(ShortcutHit::Keyword), "{query}");
    }
}

#[test]
fn a_commands_own_title_menu_and_keys_still_match_first_and_unrelated_words_dont() {
    assert_eq!(auto_hide_tabs("auto-hide"), Some(ShortcutHit::Named));
    assert_eq!(auto_hide_tabs("view tabs"), Some(ShortcutHit::Named));
    assert_eq!(auto_hide_tabs("⌘S"), Some(ShortcutHit::Named));
    assert_eq!(auto_hide_tabs("view sidebar"), Some(ShortcutHit::Keyword));
    assert_eq!(auto_hide_tabs("bookmarks"), None);
    let print = ["Print…", "File", "⌘P"].join("\n").to_lowercase();
    let print_words = command_bar_keywords("print").join("\n");
    assert_eq!(shortcut_hit(&["sidebar"], &print, &print_words), None);
}

fn settings(cx: &mut TestAppContext) -> WindowHandle<SettingsWindowView> {
    cx.update(bind_global_keybindings);
    let host = MockUiHost::fresh();
    host.open_window(WindowKind::Main, Some("https://example.com"))
        .expect("a main window");
    let shared: Arc<dyn UiHost> = host;
    let handle = cx
        .update(|cx| open_settings_window(shared, cx))
        .expect("settings open")
        .downcast::<SettingsWindowView>()
        .expect("a settings window");
    cx.run_until_parked();
    handle
}

fn on_screen(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) -> Option<gpui::Bounds<gpui::Pixels>> {
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    visual.debug_bounds(selector)
}

fn click(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    selector: &'static str,
) {
    let at = on_screen(cx, handle, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
}

fn search(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>, text: &str) {
    handle
        .update(cx, |view, _, cx| {
            view.shortcut_search
                .update(cx, |input, cx| input.set_text("", false, cx))
        })
        .expect("open");
    cx.simulate_input(handle.into(), text);
    cx.run_until_parked();
}

#[gpui::test]
fn searching_sidebar_lists_auto_hide_tabs_and_counts_one_keyword_find_once_settled(
    cx: &mut TestAppContext,
) {
    let sharing = crate::tests::sharing::on("shortcut-keywords");
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    search(cx, handle, "sidebar");
    assert!(on_screen(cx, handle, "shortcut:toggleSidebar").is_some());
    assert!(on_screen(cx, handle, "shortcut:newTab").is_none());
    let _ = sharing.taken("shortcuts_keyword_finds");
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS - 100,
    ));
    cx.run_until_parked();
    assert_eq!(
        sharing.taken("shortcuts_keyword_finds"),
        0,
        "not settled yet"
    );
    cx.executor().advance_clock(Duration::from_millis(200));
    cx.run_until_parked();
    assert_eq!(sharing.taken("shortcuts_keyword_finds"), 1);

    search(cx, handle, "auto-hide");
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS + 100,
    ));
    cx.run_until_parked();
    assert!(on_screen(cx, handle, "shortcut:toggleSidebar").is_some());
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    let field = |name: &str| {
        counts
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    assert_eq!(
        field("shortcuts_keyword_finds"),
        0,
        "a title match is no keyword find"
    );
    assert_eq!(
        field("shortcuts_key_searches_typed"),
        0,
        "words are no key search"
    );
}

#[gpui::test]
fn a_keyword_search_cancelled_before_it_settles_counts_nothing(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("shortcut-keyword-cancel");
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    search(cx, handle, "sidebar");
    let _ = sharing.taken("shortcuts_keyword_finds");
    cx.simulate_keystrokes(handle.into(), "escape");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS + 100,
    ));
    cx.run_until_parked();
    assert_eq!(sharing.taken("shortcuts_keyword_finds"), 0);
}

#[gpui::test]
fn a_keyword_search_cancelled_in_one_settings_window_leaves_anothers_find_counted(
    cx: &mut TestAppContext,
) {
    let sharing = crate::tests::sharing::on("shortcut-keyword-two-windows");
    let first = settings(cx);
    let second = settings(cx);
    for handle in [first, second] {
        click(cx, handle, "settings-pane:Shortcuts");
        click(cx, handle, "shortcuts-search");
    }
    search(cx, first, "sidebar");
    let _ = sharing.taken("shortcuts_keyword_finds");
    search(cx, second, "sidebar");
    cx.simulate_keystrokes(second.into(), "escape");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS + 100,
    ));
    cx.run_until_parked();
    assert_eq!(
        sharing.taken("shortcuts_keyword_finds"),
        1,
        "the first window's find counts though the second window's search was cancelled"
    );
}

fn listed(cx: &mut TestAppContext, handle: WindowHandle<SettingsWindowView>) -> Vec<String> {
    handle
        .update(cx, |view, _, _| {
            crate::settings::panes::shortcut_entries(view)
                .into_iter()
                .map(|entry| entry.id.to_string())
                .collect()
        })
        .expect("open")
}

#[gpui::test]
fn typing_a_combo_in_words_finds_the_command_bound_to_it(cx: &mut TestAppContext) {
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    for query in ["cmd+option+n", "cmd+opt+n", "cmd option n", "⌥⌘N"] {
        search(cx, handle, query);
        assert_eq!(listed(cx, handle), ["newLittleArdia"], "{query}");
        assert!(on_screen(cx, handle, "shortcut:newLittleArdia").is_some());
    }
    for query in ["ctrl+tab", "ctrl tab"] {
        search(cx, handle, query);
        let found = listed(cx, handle);
        assert!(
            !found.is_empty() && found.iter().all(|id| id.starts_with("tabSwitcher")),
            "{query}: {found:?}"
        );
    }
}

#[gpui::test]
fn the_settings_search_finds_a_command_by_a_combo_typed_in_words(cx: &mut TestAppContext) {
    let handle = settings(cx);
    for query in ["cmd+option+n", "cmd option n", "⌥⌘N"] {
        let hits = handle
            .update(cx, |view, _, _| {
                view.query = query.into();
                crate::settings::panes::key_hits(view)
                    .into_iter()
                    .map(|hit| hit.id.to_string())
                    .collect::<Vec<_>>()
            })
            .expect("open");
        assert_eq!(hits, ["newLittleArdia"], "{query}");
    }
    for (query, expected) in [
        ("ctrl tab", "tabSwitcher:forward"),
        ("ctrl+tab", "tabSwitcher:forward"),
        ("ctrl+shift+tab", "tabSwitcher:backward"),
        ("ctrl shift tab", "tabSwitcher:backward"),
    ] {
        let hits = handle
            .update(cx, |view, _, _| {
                view.query = query.into();
                crate::settings::panes::key_hits(view)
                    .into_iter()
                    .map(|hit| hit.id.to_string())
                    .collect::<Vec<_>>()
            })
            .expect("open");
        assert_eq!(hits, [expected], "{query}");
    }
    let hits = handle
        .update(cx, |view, _, _| {
            view.query = "new tab".into();
            crate::settings::panes::key_hits(view)
        })
        .expect("open");
    assert!(hits.is_empty());
}

#[gpui::test]
fn select_tab_one_to_eight_are_listed_with_their_keys_and_found_by_them(cx: &mut TestAppContext) {
    use ardia_state::shortcuts::Platform;

    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    let platform = Platform::current();
    handle
        .read_with(cx, |view, _| {
            let rows: Vec<_> = crate::settings::panes::shortcut_entries(view)
                .into_iter()
                .filter(|row| row.id.starts_with("selectTab"))
                .collect();
            assert_eq!(rows.len(), 8);
            for (n, row) in (1..=8).zip(rows) {
                assert_eq!(row.id.as_ref(), format!("selectTab:{n}"));
                assert_eq!(row.title.as_ref(), format!("Select Tab {n}"));
                let key = ardia_state::shortcuts::Shortcut::parse_glyphs(&format!("⌘{n}"))
                    .expect("numbered tab shortcut");
                assert_eq!(row.shown, key.format(platform));
                #[cfg(target_os = "macos")]
                assert_eq!(row.menu, "Tabs");
            }
        })
        .expect("open");

    click(cx, handle, "shortcuts-search");
    for query in ["cmd+1", "cmd 1", "⌘1"] {
        search(cx, handle, query);
        assert_eq!(listed(cx, handle), ["selectTab:1"], "{query}");
        assert_eq!(key_hit_ids(cx, handle, query), ["selectTab:1"], "{query}");
    }

    search(cx, handle, "select tab 2");
    assert_eq!(listed(cx, handle), ["selectTab:2"]);
    click(cx, handle, "shortcut:selectTab:2");
    cx.simulate_keystrokes(handle.into(), &crate::tests::support::chord("cmd-alt-2"));
    cx.run_until_parked();
    handle
        .read_with(cx, |view, _| {
            let map = view.state.shortcut_map(platform);
            let rebound = ardia_state::shortcuts::Shortcut::parse_glyphs("⌥⌘2").expect("new key");
            assert_eq!(map.command_for(&rebound), Some("selectTab:2"));
            assert_eq!(map.primary("selectTab:2"), Some(&rebound));
        })
        .expect("open");

    crate::tests::support::send_settings_command(cx, handle, "settings:clearShortcut:selectTab:3");
    handle
        .read_with(cx, |view, _| {
            let map = view.state.shortcut_map(platform);
            assert!(map.primary("selectTab:3").is_none());
            assert!(map.primary("selectTab:4").is_some());
        })
        .expect("open");
}

#[gpui::test]
fn words_that_name_a_bare_key_still_search_command_names(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("shortcut-bare-key-words");
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    for (query, expected) in [
        ("t", "newTab"),
        ("n", "newTab"),
        ("tab", "newTab"),
        ("new tab", "newTab"),
        ("left", "moveSplitPaneLeft"),
        ("tab switcher", "tabSwitcher"),
        ("copy url", "copyUrl"),
    ] {
        search(cx, handle, query);
        let found = listed(cx, handle);
        assert!(
            found
                .iter()
                .any(|id| id.split(':').next() == Some(expected)),
            "{query} lists {expected}: {found:?}"
        );
    }
    let _ = sharing.taken("shortcuts_key_searches_typed");
    for query in ["n", "tab", "left", "new tab", "delete", "home", "shift"] {
        search(cx, handle, query);
        cx.executor().advance_clock(Duration::from_millis(
            crate::settings::KEYWORD_SETTLE_MS + 100,
        ));
        cx.run_until_parked();
        assert_eq!(
            sharing.taken("shortcuts_key_searches_typed"),
            0,
            "{query} is a word search"
        );
    }
}

#[gpui::test]
fn a_combo_typed_in_words_counts_as_a_key_search_once_settled(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("shortcut-typed-combo");
    let handle = settings(cx);
    click(cx, handle, "settings-pane:Shortcuts");
    click(cx, handle, "shortcuts-search");
    let _ = sharing.taken("shortcuts_key_searches_typed");
    search(cx, handle, "cmd+option+n");
    cx.executor().advance_clock(Duration::from_millis(
        crate::settings::KEYWORD_SETTLE_MS + 100,
    ));
    cx.run_until_parked();
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    let field = |name: &str| {
        counts
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    };
    assert_eq!(field("shortcuts_key_searches_typed"), 1);
    assert_eq!(field("shortcuts_key_searches_empty"), 0);
}

fn key_hit_ids(
    cx: &mut TestAppContext,
    handle: WindowHandle<SettingsWindowView>,
    query: &str,
) -> Vec<String> {
    handle
        .update(cx, |view, _, _| {
            view.query = query.into();
            crate::settings::panes::key_hits(view)
                .into_iter()
                .map(|hit| hit.id.to_string())
                .collect()
        })
        .expect("open")
}

#[gpui::test]
fn the_settings_search_finds_every_bound_command_by_its_own_keys(cx: &mut TestAppContext) {
    use ardia_state::shortcuts::{Key, Modifiers, Platform, default_sources};
    let handle = settings(cx);
    let platform = Platform::current();
    let profiles = handle
        .update(cx, |view, _, _| view.state.profile_order.clone())
        .expect("open");
    for source in default_sources(platform, &profiles) {
        for key in source
            .keys
            .iter()
            .filter(|key| key.modifiers != Modifiers::NONE || matches!(key.key, Key::Function(_)))
        {
            let label = key.format(platform);
            let hits = key_hit_ids(cx, handle, &label);
            assert!(
                hits.contains(&source.id),
                "{label} finds {}: {hits:?}",
                source.id
            );
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn the_settings_search_finds_desktop_only_commands_by_their_keys(cx: &mut TestAppContext) {
    let handle = settings(cx);
    for (query, expected) in [
        ("F11", "std:toggleFullScreen:"),
        ("f11", "std:toggleFullScreen:"),
        ("ctrl+shift+q", "std:quit:"),
        ("Ctrl+Shift+Q", "std:quit:"),
        ("ctrl tab", "tabSwitcher:forward"),
        ("ctrl+shift+tab", "tabSwitcher:backward"),
    ] {
        assert_eq!(key_hit_ids(cx, handle, query), [expected], "{query}");
    }
}
