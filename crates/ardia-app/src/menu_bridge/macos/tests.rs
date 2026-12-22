use crate::menu_bridge::tests::{routed_app, unrouted};
use crate::menu_bridge::*;
use ardia_state::commands::Command;

#[test]
fn untitled_bookmarks_and_folders_keep_a_name_in_the_bookmarks_menu() {
    let store =
        crate::test_fixtures::fresh_store(ardia_state::ids::IdGen::with_launch("menu-untitled"));
    let profile = ardia_state::ProfileId::new(&store.snapshot().settings.default_profile_id);
    store
        .dispatch(ardia_state::Action::AddBookmarkAt {
            profile: profile.clone(),
            parent: None,
            index: None,
            title: "  ".to_owned(),
            url: "https://solo.example/".to_owned(),
        })
        .unwrap();
    store
        .dispatch(ardia_state::Action::AddBookmarkFolder {
            profile,
            parent: None,
            title: String::new(),
            index: None,
        })
        .unwrap();
    let menu = native::menu_bookmarks(&store.snapshot());
    assert_eq!(menu.recent[0].title, "https://solo.example/");
    let titles: Vec<&str> = menu.bar.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "https://solo.example/",
            ardia_state::bookmarks::UNTITLED_FOLDER
        ]
    );
}

#[test]
fn every_menu_item_is_a_command_or_one_the_app_runs_itself() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_ui::window::command_home::APP_MENU_COMMANDS;
    let bar = native::menu_bar(&MenuContext {
        app_name: "Ardia".into(),
        ..MenuContext::default()
    });
    let app = routed_app();
    let mut missing = Vec::new();
    for item in bar.commands() {
        let id = item.command.as_str();
        if id == "noop" {
            continue;
        }
        let joined = match &item.arg {
            Some(arg) => format!("{id}:{arg}"),
            None => id.to_owned(),
        };
        let known = Command::parse_id(&joined).is_some() || APP_MENU_COMMANDS.contains(&id);
        if !known {
            missing.push(id.to_owned());
            continue;
        }
        if APP_MENU_COMMANDS.contains(&id) && id != "quit" {
            let result = app.run_command(id, item.arg.as_deref());
            if unrouted(&result) {
                missing.push(id.to_owned());
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "menu items without a handler: {missing:?}"
    );
}

#[test]
fn the_tile_pin_item_sits_under_move_to_top_apps_and_hides_when_disabled() {
    use ardia_engine::macos::menu::{MenuContext, MenuItem};
    type Listed = Vec<(String, Option<String>, bool)>;
    fn find(items: &[MenuItem]) -> Option<(usize, Listed)> {
        for item in items {
            if let MenuItem::Submenu(menu) = item
                && let Some(found) = find(&menu.items)
            {
                return Some(found);
            }
        }
        let listed: Listed = items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Command(c) => Some((c.command.clone(), c.arg.clone(), c.hidden)),
                _ => None,
            })
            .collect();
        listed
            .iter()
            .position(|(command, arg, _)| command == "togglePin" && arg.is_none())
            .map(|at| (at, listed))
    }
    for shown in [false, true] {
        let mut bar = native::menu_bar(&MenuContext::default());
        native::add_tile_pin_item(&mut bar, shown);
        let (at, listed) = bar
            .menus
            .iter()
            .find_map(|menu| find(&menu.items))
            .expect("Move to Top Apps is in the menu bar");
        assert_eq!(
            listed[at + 1],
            ("togglePin".to_owned(), Some("tile".to_owned()), !shown)
        );
    }
}

#[test]
fn window_items_reach_the_dispatch_in_the_gpui_menu_and_its_keys() {
    use ardia_engine::macos::menu::MenuContext;
    assert_eq!(
        native::standard_command("performZoom:").as_deref(),
        Some("std:performZoom:")
    );
    assert_eq!(
        native::standard_command("arrangeInFront:").as_deref(),
        Some("std:arrangeWindowsInFront:")
    );
    assert_eq!(native::standard_command("copy:"), None);
    let bar = native::menu_bar(&MenuContext::default());
    let window = crate::shell::gpui_menus(&bar)
        .into_iter()
        .find(|menu| menu.name.as_ref() == "Window")
        .expect("a Window menu");
    let commands: Vec<String> = window
        .items
        .iter()
        .filter_map(|item| match item {
            gpui::MenuItem::Action { action, .. } => action
                .as_any()
                .downcast_ref::<crate::shell::MenuCommand>()
                .map(|c| c.command.clone()),
            _ => None,
        })
        .collect();
    for wanted in [
        "std:performMiniaturize:",
        "std:miniaturizeAll:",
        "std:performZoom:",
        "std:arrangeWindowsInFront:",
    ] {
        assert!(
            commands.iter().any(|c| c == wanted),
            "{wanted} is in the Window menu: {commands:?}"
        );
    }
    let keyed = native::commands_with_keys(&bar);
    assert!(
        keyed
            .iter()
            .any(|(command, _, keys)| command == "std:miniaturizeAll:" && keys == "alt-cmd-m")
    );
    assert!(!keyed.iter().any(|(command, _, _)| command == "std:copy:"));
}

#[test]
fn appkit_shortcuts_become_gpui_keystrokes() {
    use ardia_engine::Modifiers;
    use ardia_engine::macos::menu::Shortcut;
    let shortcut = |key: &str, modifiers: Modifiers| Shortcut::new(key, modifiers);
    assert_eq!(
        native::keystroke(&shortcut("t", Modifiers::COMMAND)).as_deref(),
        Some("cmd-t")
    );
    assert_eq!(
        native::keystroke(&shortcut(
            "\u{F703}",
            Modifiers::OPTION | Modifiers::COMMAND
        ))
        .as_deref(),
        Some("alt-cmd-right")
    );
    assert_eq!(
        native::keystroke(&shortcut("\u{8}", Modifiers::SHIFT | Modifiers::COMMAND)).as_deref(),
        Some("shift-cmd-backspace")
    );
    assert_eq!(
        native::keystroke(&shortcut("\u{F70F}", Modifiers::NONE)).as_deref(),
        Some("f12")
    );
    assert_eq!(
        native::keystroke(&shortcut("-", Modifiers::COMMAND)).as_deref(),
        Some("cmd--")
    );
    let bar = native::menu_bar(&ardia_engine::macos::menu::MenuContext::default());
    let keyed = native::commands_with_keys(&bar);
    assert!(
        keyed
            .iter()
            .any(|(command, _, keys)| command == "newTab" && keys == "cmd-t")
    );
    assert!(
        keyed
            .iter()
            .any(|(command, arg, keys)| command == "selectTab"
                && arg.as_deref() == Some("1")
                && keys == "cmd-1")
    );
}

#[test]
fn mac_menu_commands_keep_their_primary_and_every_resolved_alias() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, ShortcutMap, default_sources};

    let map = ShortcutMap::resolve(&default_sources(Platform::Mac, &[]), &Default::default());
    let mut bar = native::menu_bar(&MenuContext::default());
    native::apply_shortcuts(&mut bar, &map);
    assert!(
        bar.shortcut_conflicts().is_empty(),
        "{:?}",
        bar.shortcut_conflicts()
    );
    for id in [
        "back",
        "forward",
        "toggleSidebar",
        "zoomIn",
        "nextTab",
        "previousTab",
        "downloads",
        "focusCommandBar",
        "newTabInGroup",
        "newGroupWithTabs",
        "openSplitPane",
        "openSplitPaneBelow",
        "focusNextPane",
        "focusPreviousPane",
    ] {
        let commands = bar.commands();
        let items: Vec<_> = commands.iter().filter(|item| item.command == id).collect();
        assert!(items.len() > 1, "{id}");
        let resolved = map.bindings(id).len();
        assert!(items.len() >= resolved, "{id}");
        let generated: Vec<Option<String>> = items[resolved..]
            .iter()
            .map(|item| {
                assert!(item.hidden && !item.alternate, "{id}: {item:?}");
                item.shortcut.as_ref().and_then(native::keystroke)
            })
            .collect();
        let expected: &[&str] = match id {
            "zoomIn" => &["shift-cmd-+"],
            "nextTab" => &["shift-cmd-}"],
            "previousTab" => &["shift-cmd-{"],
            "openSplitPane" => &["ctrl-shift-+"],
            "openSplitPaneBelow" => &["ctrl-shift-_"],
            "focusNextPane" => &["ctrl-shift-}"],
            "focusPreviousPane" => &["ctrl-shift-{"],
            _ => &[],
        };
        assert_eq!(
            generated,
            expected
                .iter()
                .map(|keys| Some((*keys).to_owned()))
                .collect::<Vec<_>>(),
            "{id}"
        );
        assert!(!items[0].hidden, "{id}");
        for (index, (item, key)) in items.iter().zip(map.bindings(id)).enumerate() {
            let shortcut = item.shortcut.as_ref().unwrap();
            assert_eq!(shortcut.key, key.key.appkit(), "{id}");
            assert_eq!(
                native::keystroke(shortcut),
                ardia_ui::keybindings::keystroke(key),
                "{id}"
            );
            assert_eq!(item.hidden, index > 0, "{id}");
            assert!(!item.alternate, "{id}");
        }
    }
    let reserved = crate::policy::reserved_chords(&bar);
    for (id, expected) in [("back", false), ("forward", false), ("nextTab", true)] {
        for item in bar.commands().into_iter().filter(|item| item.command == id) {
            let shortcut = item.shortcut.as_ref().unwrap();
            assert_eq!(
                reserved.contains(&ardia_engine::KeyChord::new(
                    &shortcut.key,
                    ardia_engine::Modifiers(shortcut.modifiers)
                )),
                expected,
                "{id}"
            );
        }
    }
}

fn page_menu(
    layer: &ardia_state::shortcuts::ShiftLayer,
    keys: &[(&str, Option<&str>)],
) -> ardia_engine::macos::menu::MenuBar {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, Shortcut, ShortcutMap, default_sources, set_override};

    let mut overrides = Default::default();
    for (id, glyphs) in keys {
        set_override(
            &mut overrides,
            id,
            glyphs.and_then(Shortcut::parse_glyphs).as_ref(),
        );
    }
    let map = ShortcutMap::resolve_on(&default_sources(Platform::Mac, &[]), &overrides, layer);
    let mut bar = native::menu_bar(&MenuContext::default());
    native::apply_shortcuts_on(&mut bar, &map, layer, false);
    assert!(
        bar.shortcut_conflicts().is_empty(),
        "{:?}",
        bar.shortcut_conflicts()
    );
    bar
}

fn page_scan(
    bar: &ardia_engine::macos::menu::MenuBar,
    chars: &str,
    modifiers: ardia_engine::Modifiers,
) -> Vec<String> {
    use ardia_engine::{KeyChord, KeyEvent, Modifiers};

    let pressed = KeyEvent {
        characters: chars.to_owned(),
        characters_ignoring_modifiers: chars.to_owned(),
        modifiers,
        ..KeyEvent::default()
    }
    .chord();
    let mut found: Vec<String> = bar
        .commands()
        .into_iter()
        .filter(|item| item.enabled)
        .filter(|item| {
            item.shortcut.as_ref().is_some_and(|shortcut| {
                KeyChord::new(shortcut.key.clone(), Modifiers(shortcut.modifiers)).normalized()
                    == pressed
            })
        })
        .map(|item| match &item.arg {
            Some(arg) => format!("{}:{arg}", item.command),
            None => item.command.clone(),
        })
        .collect();
    found.dedup();
    found
}

fn norwegian() -> ardia_state::shortcuts::ShiftLayer {
    ardia_state::shortcuts::ShiftLayer::from_keys([
        ('1', '!'),
        ('7', '/'),
        ('0', '='),
        ('+', '?'),
        ('-', '_'),
    ])
}

#[test]
fn a_focused_page_finds_every_shortcut_typed_with_shift() {
    use ardia_engine::Modifiers;
    use ardia_state::shortcuts::ShiftLayer;

    let us = ShiftLayer::us();
    let cmd = Modifiers::COMMAND;
    let shift_cmd = Modifiers::SHIFT | cmd;
    let numpad_cmd = Modifiers::NUMERIC_PAD | cmd;
    let ctrl_shift = Modifiers::CONTROL | Modifiers::SHIFT;
    let defaults = page_menu(&us, &[]);
    for (chars, modifiers, expected, how) in [
        ("+", shift_cmd, "zoomIn", "⌘⇧= on a US layout"),
        ("+", cmd, "zoomIn", "⌘+ on a layout with its own + key"),
        ("+", numpad_cmd, "zoomIn", "⌘ and the keypad +"),
        ("=", cmd, "zoomIn", "⌘="),
        ("-", cmd, "zoomOut", "⌘-"),
        ("-", numpad_cmd, "zoomOut", "⌘ and the keypad -"),
        ("0", cmd, "zoomReset", "⌘0"),
        ("0", numpad_cmd, "zoomReset", "⌘ and the keypad 0"),
        ("{", shift_cmd, "previousTab", "⇧⌘[ on a US layout"),
        ("}", shift_cmd, "nextTab", "⇧⌘] on a US layout"),
        ("_", ctrl_shift, "openSplitPaneBelow", "⌃⇧- on a US layout"),
        ("@", shift_cmd, "capture", "⇧⌘2 on a US layout"),
        ("!", shift_cmd, "captureVisiblePage", "⇧⌘1 on a US layout"),
        (
            "t",
            shift_cmd,
            "reopenClosedTab",
            "letters keep their own Shift rule",
        ),
        ("1", cmd, "selectTab:1", "⌘1"),
        ("7", cmd, "selectTab:7", "⌘7"),
    ] {
        assert_eq!(page_scan(&defaults, chars, modifiers), [expected], "{how}");
    }
    assert!(
        page_scan(&defaults, "7", shift_cmd).is_empty(),
        "a US layout types ⌘7 without Shift, so ⇧⌘7 stays the page's"
    );

    let rebound = page_menu(&us, &[("zoomOut", Some("⌘_"))]);
    assert_eq!(page_scan(&rebound, "_", shift_cmd), ["zoomOut"]);

    let taken = page_menu(&us, &[("downloads", Some("⇧⌘["))]);
    assert_eq!(
        page_scan(&taken, "{", shift_cmd),
        ["downloads"],
        "an explicit ⇧⌘[ keeps that press from Previous Tab's ⌘{{"
    );
    assert!(page_scan(&taken, "[", shift_cmd).contains(&"downloads".to_owned()));

    let exact = page_menu(
        &us,
        &[("downloads", Some("⇧⌘[")), ("searchTabs", Some("⇧⌘{"))],
    );
    assert_eq!(
        page_scan(&exact, "{", shift_cmd),
        ["searchTabs"],
        "Search Tabs' own ⇧⌘{{ keeps that press over Downloads' ⇧⌘["
    );

    let plus_taken = page_menu(&us, &[("bookmarkPage", Some("⇧⌘="))]);
    assert_eq!(page_scan(&plus_taken, "+", shift_cmd), ["bookmarkPage"]);
    assert_eq!(page_scan(&plus_taken, "=", cmd), ["zoomIn"]);

    let unbound = page_menu(&us, &[("zoomIn", None)]);
    assert!(page_scan(&unbound, "+", shift_cmd).is_empty());
    assert!(page_scan(&unbound, "+", cmd).is_empty());
    assert!(page_scan(&unbound, "=", cmd).is_empty());

    let norwegian = norwegian();
    let slash = page_menu(&norwegian, &[("downloads", Some("⌘/"))]);
    assert_eq!(
        page_scan(&slash, "/", shift_cmd),
        ["downloads"],
        "a Norwegian layout types / with Shift"
    );
    assert_eq!(page_scan(&slash, "/", cmd), ["downloads"]);
    assert!(
        page_scan(
            &page_menu(&us, &[("downloads", Some("⌘/"))]),
            "/",
            shift_cmd
        )
        .is_empty(),
        "a US layout types / without Shift"
    );
    assert!(
        page_scan(&page_menu(&norwegian, &[]), "+", shift_cmd).is_empty(),
        "a Norwegian layout has its own + key, so ⌘+ gets no Shift alias"
    );

    let azerty =
        ShiftLayer::from_keys([('&', '1'), ('é', '2'), ('è', '7'), ('-', '_'), ('=', '+')]);
    let azerty_menu = page_menu(&azerty, &[]);
    assert_eq!(
        page_scan(&azerty_menu, "1", shift_cmd),
        ["captureVisiblePage"],
        "Capture Visible Page's own ⇧⌘1 keeps the press ⌘1 shares with it on AZERTY"
    );
    assert_eq!(
        page_scan(&azerty_menu, "7", shift_cmd),
        ["selectTab:7"],
        "AZERTY types 7 with Shift on è"
    );
    assert_eq!(
        page_scan(&azerty_menu, "2", shift_cmd),
        ["capture"],
        "Capture's own ⇧⌘2 keeps the press ⌘2 shares with it on AZERTY"
    );

    let both = page_menu(
        &norwegian,
        &[("downloads", Some("⇧⌘7")), ("bookmarkPage", Some("⌘/"))],
    );
    assert_eq!(
        page_scan(&both, "/", shift_cmd),
        ["downloads"],
        "the explicit ⇧⌘7 keeps its press from ⌘/"
    );
}

#[test]
fn option_characters_are_resolved_without_a_menu_equivalent() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, Shortcut, set_override};

    let mut state = ardia_state::BrowserState::default();
    let shortcuts = &mut std::sync::Arc::make_mut(&mut state.settings).shortcuts;
    let letter = Shortcut::parse_glyphs("⌥L").unwrap();
    set_override(shortcuts, "toggleSidebar", Some(&letter));
    set_override(
        shortcuts,
        "std:copy:",
        Shortcut::parse_glyphs("⌥C").as_ref(),
    );
    let map = state.shortcut_map(Platform::Mac);
    assert_eq!(map.command_for(&letter), Some("toggleSidebar"));
    let mut bar = native::menu_bar(&MenuContext::default());
    native::apply_shortcuts(&mut bar, &map);
    let keys = native::commands_with_keys(&bar);
    assert!(!keys.iter().any(|(_, _, chord)| chord == "alt-l"));
    assert!(keys.iter().any(|(_, _, chord)| chord == "cmd-l"));
    assert!(native::standard_items(&bar).iter().any(|item| {
        item.action == "copy:"
            && item
                .shortcut
                .as_ref()
                .and_then(native::keystroke)
                .as_deref()
                == Some("alt-c")
    }));
}

#[test]
fn keys_moved_in_settings_move_in_the_menu_a_focused_page_uses() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, Shortcut, set_override};

    let mut state = ardia_state::BrowserState::default();
    let shortcuts = &mut std::sync::Arc::make_mut(&mut state.settings).shortcuts;
    set_override(shortcuts, "bookmarkPage", None);
    for (id, glyphs) in [("duplicateTab", "⌘D"), ("searchTabs", "⇧⌘E")] {
        set_override(shortcuts, id, Shortcut::parse_glyphs(glyphs).as_ref());
    }
    let mut bar = native::menu_bar(&MenuContext::default());
    native::apply_shortcuts(&mut bar, &state.shortcut_map(Platform::Mac));
    let keyed = native::commands_with_keys(&bar);
    let holders = |keys: &str| -> Vec<&str> {
        keyed
            .iter()
            .filter(|(_, _, held)| held == keys)
            .map(|(command, _, _)| command.as_str())
            .collect()
    };
    assert_eq!(holders("cmd-d"), ["duplicateTab"]);
    assert_eq!(holders("shift-cmd-e"), ["searchTabs"]);
    assert!(
        holders("shift-cmd-a").is_empty(),
        "{:?}",
        holders("shift-cmd-a")
    );
    let bookmark_rows: Vec<_> = bar
        .commands()
        .into_iter()
        .filter(|item| item.command == "bookmarkPage")
        .collect();
    assert!(!bookmark_rows.is_empty());
    assert!(bookmark_rows.iter().all(|item| item.shortcut.is_none()));
    let reserved = crate::policy::reserved_chords(&bar);
    let chord = |key: &str| {
        ardia_engine::KeyChord::new(
            key,
            ardia_engine::Modifiers::SHIFT | ardia_engine::Modifiers::COMMAND,
        )
    };
    assert!(reserved.contains(&chord("e")));
    assert!(!reserved.contains(&chord("a")));
    assert!(
        bar.shortcut_conflicts().is_empty(),
        "{:?}",
        bar.shortcut_conflicts()
    );
}

#[test]
fn custom_keys_replace_aliases_and_can_claim_another_commands_default() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, Shortcut, ShortcutMap, default_sources, set_override};

    let mut overrides = Default::default();
    for (id, key) in [
        ("back", Some("⌥⌘B")),
        ("forward", None),
        ("downloads", Some("⇧⌘L")),
        ("nextTab", Some("⌥⌘T")),
        ("std:copy:", Some("⌃⌘X")),
    ] {
        set_override(
            &mut overrides,
            id,
            key.and_then(Shortcut::parse_glyphs).as_ref(),
        );
    }
    let mut bar = native::menu_bar(&MenuContext::default());
    native::apply_shortcuts(
        &mut bar,
        &ShortcutMap::resolve(&default_sources(Platform::Mac, &[]), &overrides),
    );
    for (id, expected) in [
        ("back", vec![Some("alt-cmd-b")]),
        ("forward", vec![None]),
        ("downloads", vec![Some("shift-cmd-l")]),
        ("toggleSidebar", vec![Some("cmd-s"), Some("shift-cmd-f")]),
        ("nextTab", vec![Some("alt-cmd-t")]),
        ("newTabInGroup", vec![Some("ctrl-cmd-c")]),
    ] {
        let shortcuts: Vec<_> = bar
            .commands()
            .into_iter()
            .filter(|item| item.command == id)
            .map(|item| item.shortcut.as_ref().and_then(native::keystroke))
            .collect();
        assert_eq!(
            shortcuts.iter().map(Option::as_deref).collect::<Vec<_>>(),
            expected,
            "{id}"
        );
    }
    let copy = native::standard_items(&bar)
        .into_iter()
        .find(|item| item.action == "copy:")
        .unwrap();
    assert_eq!(
        copy.shortcut
            .as_ref()
            .and_then(native::keystroke)
            .as_deref(),
        Some("ctrl-cmd-x")
    );
    assert!(ardia_ui::keybindings::handled_by_platform("std:copy:"));
    assert!(
        bar.shortcut_conflicts().is_empty(),
        "{:?}",
        bar.shortcut_conflicts()
    );
}

#[test]
fn every_command_reaches_the_menu_bar_once_it_has_a_key() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, Shortcut, ShortcutMap, default_sources, set_override};

    let sources = default_sources(Platform::Mac, &[ardia_state::ProfileId::new("work")]);
    let key = Shortcut::parse_glyphs("⌃⌥⇧⌘Y").unwrap();
    let keys = ardia_ui::keybindings::keystroke(&key);
    let wrong: Vec<&str> = sources
        .iter()
        .map(|source| source.id.as_str())
        .filter(|id| *id != "tabSwitcher")
        .filter(|id| {
            let mut overrides = Default::default();
            set_override(&mut overrides, id, Some(&key));
            let mut bar = native::menu_bar(&MenuContext::default());
            native::apply_shortcuts(&mut bar, &ShortcutMap::resolve(&sources, &overrides));
            let keyed = |shortcut: &Option<ardia_engine::macos::menu::Shortcut>| {
                shortcut.as_ref().and_then(native::keystroke) == keys
            };
            let mut rows: Vec<String> = bar
                .commands()
                .into_iter()
                .filter(|item| keyed(&item.shortcut))
                .map(|item| match (item.command.as_str(), item.arg.as_deref()) {
                    ("quit", None) => "std:quit:".to_owned(),
                    ("closeWindow", None) => "std:closeWindow:".to_owned(),
                    (command, Some(arg)) => format!("{command}:{arg}"),
                    (command, None) => command.to_owned(),
                })
                .chain(
                    native::standard_items(&bar)
                        .into_iter()
                        .filter(|item| keyed(&item.shortcut))
                        .map(|item| match item.action.as_str() {
                            "arrangeInFront:" => "std:arrangeWindowsInFront:".to_owned(),
                            action => format!("std:{action}"),
                        }),
                )
                .collect();
            rows.dedup();
            rows != [*id]
        })
        .collect();
    assert_eq!(wrong, Vec::<&str>::new());
}

#[test]
fn duplicate_menu_rows_share_one_hidden_alias_per_key() {
    use ardia_engine::macos::menu::MenuContext;
    use ardia_state::shortcuts::{Platform, Shortcut, ShortcutMap, default_sources};

    let mut sources = default_sources(Platform::Mac, &[]);
    let bookmark = sources
        .iter_mut()
        .find(|source| source.id == "bookmarkPage")
        .unwrap();
    let alias = Shortcut::parse_glyphs("⌃⌘B").unwrap();
    bookmark.keys.extend([alias, alias]);
    let map = ShortcutMap::resolve(&sources, &Default::default());
    let mut bar = native::menu_bar(&MenuContext::default());
    native::apply_shortcuts(&mut bar, &map);
    let items: Vec<_> = bar
        .commands()
        .into_iter()
        .filter(|item| item.command == "bookmarkPage")
        .collect();
    assert_eq!(items.iter().filter(|item| !item.hidden).count(), 2);
    let aliases: Vec<_> = items.iter().filter(|item| item.hidden).collect();
    assert_eq!(aliases.len(), 1);
    assert_eq!(
        aliases[0]
            .shortcut
            .as_ref()
            .and_then(native::keystroke)
            .as_deref(),
        Some("ctrl-cmd-b")
    );
}

#[test]
fn a_focused_page_never_takes_the_old_apps_reserved_shortcuts() {
    use crate::policy::{mac_safe_mode_chord, reserved_chords};
    use ardia_engine::{KeyChord, Modifiers};
    let bar = ardia_engine::macos::menu::dia_menu_bar(&Default::default());
    let reserved = reserved_chords(&bar);
    for (chord, what) in [
        (KeyChord::new("\u{9}", Modifiers::CONTROL), "⌃Tab"),
        (
            KeyChord::new("\u{9}", Modifiers::CONTROL | Modifiers::SHIFT),
            "⌃⇧Tab",
        ),
        (
            KeyChord::new("c", Modifiers::SHIFT | Modifiers::COMMAND),
            "⇧⌘C",
        ),
        (
            KeyChord::new("a", Modifiers::SHIFT | Modifiers::COMMAND),
            "⇧⌘A",
        ),
        (mac_safe_mode_chord(), "⌥⇧⌘R"),
    ] {
        assert!(
            reserved.contains(&chord),
            "{what} isn't reserved: {reserved:?}"
        );
    }
}
