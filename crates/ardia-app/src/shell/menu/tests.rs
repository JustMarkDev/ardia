#[gpui::test]
fn opening_during_the_pump_leaves_menu_sync_for_the_next_turn(cx: &mut gpui::TestAppContext) {
    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(0);
    let app = &world.app;
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    app.take_effects();
    let window = app.store().snapshot().window_order[0].clone();
    app.post(move |app| {
        app.effect(crate::ShellEffect::OpenBrowserWindow {
            window,
            kind: ardia_state::windows::WindowKind::Main,
            host: None,
        });
    });
    assert!(cx.update(|cx| shell.run_pump(cx)));
    assert_eq!(shell.menu_rebuilds(), 0);
    assert!(!cx.update(|cx| shell.run_pump(cx)));
    assert_eq!(shell.menu_rebuilds(), 1);
}

#[gpui::test]
fn a_paused_pager_only_holds_the_menu_while_its_window_is_on_screen(cx: &mut gpui::TestAppContext) {
    use crate::host_window::fake::{DesktopProfile, FakeHostWindowBridge, FakeWindowEntry};
    use ardia_platform::{LogicalRect, WindowStateFlag};
    use ardia_ui::sidebar::pager::with_pager;

    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(0);
    let mut shell = super::Shell::new(world.app.clone(), super::ShellMode::Hosted);
    let state = world.app.store().snapshot();
    let window = &state.window_order[0];
    let bridge = FakeHostWindowBridge::for_profile(DesktopProfile::MacOs);
    let _bridge = crate::host_window::install_test_bridge(bridge.clone());
    let mut entry = FakeWindowEntry::visible(1, LogicalRect::new(0.0, 0.0, 800.0, 600.0));
    bridge.set_window(window.clone(), entry.clone());
    let key = shell.menu_sync_key(0, &state);
    with_pager(window.as_str(), |pager| {
        pager.page_to(
            &ardia_state::ProfileId::new("work"),
            1,
            std::time::Instant::now(),
            true,
        );
    });
    assert!(cx.update(|cx| shell.menu_waits_for_pager(&key, &state, cx)));
    entry.geometry.flags = entry
        .geometry
        .flags
        .with(WindowStateFlag::ShownOnScreen, false);
    bridge.set_window(window.clone(), entry);
    assert!(!cx.update(|cx| shell.menu_waits_for_pager(&key, &state, cx)));
    with_pager(window.as_str(), |pager| *pager = Default::default());
}

#[gpui::test]
fn hosted_menu_restores_option_shortcuts_when_no_page_can_receive_keys(
    cx: &mut gpui::TestAppContext,
) {
    use ardia_state::actions::Action;
    use ardia_state::shortcuts::Shortcut;

    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(0);
    let app = &world.app;
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Hosted);
    app.dispatch_action(Action::SetShortcut {
        id: "newWindow".into(),
        shortcut: Shortcut::parse_glyphs("⌥N"),
    })
    .unwrap();
    let reject_next = std::cell::Cell::new(false);
    let mut check = |cx: &mut gpui::TestAppContext, active_has_key_window, windowless| {
        let mut offered = None;
        cx.update(|cx| {
            shell.sync_menu_with(cx, active_has_key_window, |bar, _, changed, _| {
                assert!(changed);
                let keys = crate::menu_bridge::native::commands_with_keys(bar);
                offered = Some(
                    keys.iter()
                        .any(|(id, _, key)| id == "newWindow" && key == "alt-n"),
                );
                !reject_next.replace(false)
            })
        });
        assert_eq!(offered, Some(windowless));
    };
    check(cx, None, false);
    for (has_key, windowless) in [(false, true), (true, false)] {
        reject_next.set(true);
        check(cx, Some(has_key), windowless);
        check(cx, Some(has_key), windowless);
    }
    for kind in [
        ardia_ui::UtilityWindowKind::Settings,
        ardia_ui::UtilityWindowKind::PluginInspector,
    ] {
        app.follow_key_utility(Some(kind));
        check(cx, Some(true), true);
        app.follow_key_utility(None);
        check(cx, Some(true), false);
    }
    let window = app.store().snapshot().window_order[0].clone();
    app.dispatch_action(Action::CloseWindow { window }).unwrap();
    world.pump();
    assert!(app.store().snapshot().window_order.is_empty());
    check(cx, None, true);
    app.dispatch_action(Action::OpenWindow {
        kind: ardia_state::windows::WindowKind::Main,
        profile: None,
        url: None,
        frame: None,
    })
    .unwrap();
    check(cx, None, false);
}

#[gpui::test]
fn hosted_menu_coalesces_switches_and_reuses_only_current_shortcuts(cx: &mut gpui::TestAppContext) {
    use ardia_state::actions::{Action, PageUpdate};
    use ardia_state::settings::SettingsPatch;
    use std::time::Duration;

    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(10);
    let app = &world.app;
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Hosted);
    let installs = std::cell::Cell::new(0);
    let sync = |shell: &mut super::Shell, cx: &mut gpui::TestAppContext| {
        cx.update(|cx| {
            shell.sync_menu_with(cx, None, |bar, _, changed, _| {
                assert_eq!(changed, installs.get() != 1);
                let stop = bar
                    .commands()
                    .into_iter()
                    .find(|item| item.command == "stop")
                    .unwrap();
                assert_eq!(stop.enabled, installs.get() > 0);
                installs.set(installs.get() + 1);
                true
            })
        });
        cx.run_until_parked();
    };
    let (sender, mut wakes) = crate::shell::wake_channel();
    let flush = |shell: &mut super::Shell,
                 cx: &mut gpui::TestAppContext,
                 wakes: &mut super::WakeReceiver| {
        use futures::FutureExt as _;
        shell
            .wait_for_pump(wakes, |shell| sync(shell, cx))
            .now_or_never()
    };
    let advance = |cx: &mut gpui::TestAppContext, ms| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
    };
    sync(&mut shell, cx);
    assert_eq!(installs.get(), 1);
    for (i, tab) in world.hidden.into_iter().enumerate() {
        app.dispatch_quietly(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                loading: Some(i % 2 == 1),
                ..PageUpdate::default()
            },
        });
        app.dispatch_action(Action::ActivateTab { tab }).unwrap();
        sync(&mut shell, cx);
        advance(cx, 40);
        assert_eq!(flush(&mut shell, cx, &mut wakes), None);
    }
    advance(cx, 109);
    assert_eq!(flush(&mut shell, cx, &mut wakes), None);
    assert_eq!(installs.get(), 1);
    advance(cx, 1);
    sender.try_send(()).unwrap();
    assert_eq!(flush(&mut shell, cx, &mut wakes), Some(true));
    assert_eq!(installs.get(), 1);
    assert_eq!(flush(&mut shell, cx, &mut wakes), None);
    assert_eq!(installs.get(), 2);
    assert_eq!(shell.menus.shortcut_resolutions, 1);
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("shortcuts", serde_json::json!({"newTab": [""]})),
        from_sync: false,
    })
    .unwrap();
    sync(&mut shell, cx);
    advance(cx, 50);
    assert_eq!(flush(&mut shell, cx, &mut wakes), None);
    assert_eq!(shell.menus.shortcut_resolutions, 2);
    assert!(
        shell
            .menus
            .shortcuts
            .as_ref()
            .unwrap()
            .1
            .bindings("newTab")
            .is_empty()
    );
    crate::global_hotkey::input_source_changed(app);
    sync(&mut shell, cx);
    advance(cx, 50);
    assert_eq!(flush(&mut shell, cx, &mut wakes), None);
    assert_eq!(shell.menus.shortcut_resolutions, 3);
    assert_eq!(installs.get(), 4);
}

#[gpui::test]
fn a_pump_coalesces_tab_switches_into_the_final_tabs_menu(cx: &mut gpui::TestAppContext) {
    use ardia_state::actions::{Action, PageUpdate};

    let _scope = crate::control_scope::ControlScope::isolated();
    let world = crate::tab_lifecycle::tests::World::new(2);
    let app = &world.app;
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    app.dispatch_quietly(Action::UpdatePage {
        tab: world.hidden[1].clone(),
        update: PageUpdate {
            loading: Some(true),
            ..PageUpdate::default()
        },
    });
    cx.update(|cx| shell.run_pump(cx));
    cx.update(|cx| shell.run_pump(cx));
    let before = shell.menu_rebuilds();
    let signature = shell.menus.signature;
    for tab in world.hidden {
        app.post(move |app| {
            app.dispatch_action(Action::ActivateTab { tab }).unwrap();
        });
    }
    cx.update(|cx| shell.run_pump(cx));
    assert_eq!(shell.menu_rebuilds(), before + 1);
    assert_ne!(shell.menus.signature, signature);
    let menus = cx.update(|cx| cx.get_menus().expect("installed menu bar"));
    let stop_disabled = menus.iter().flat_map(|menu| &menu.items).find_map(|item| {
        let gpui::OwnedMenuItem::Action {
            action, disabled, ..
        } = item
        else {
            return None;
        };
        let command = action.as_any().downcast_ref::<super::MenuCommand>()?;
        (command.command == "stop").then_some(*disabled)
    });
    assert_eq!(stop_disabled, Some(false));
    cx.update(|cx| shell.run_pump(cx));
    assert_eq!(shell.menu_rebuilds(), before + 1);
}

#[gpui::test]
fn sync_menu_skips_scroll_progress_ticks_and_updates_on_real_changes(
    cx: &mut gpui::TestAppContext,
) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine, PageScrollAck, ViewToken};
    use ardia_state::actions::{Action, PageUpdate};
    use ardia_state::settings::SettingsPatch;

    let _scope = crate::control_scope::ControlScope::isolated();
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("menu-gate"),
    ));
    let mock = Arc::new(MockBrowserEngine::started());
    let engine: Arc<dyn BrowserEngine> = mock.clone();
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.start();
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });
    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let profile = app.store().snapshot().profile_order[0].clone();
    let bar = app
        .store()
        .snapshot()
        .bookmarks_of(&profile)
        .expect("bookmark tree")
        .bar();
    for i in 0..100 {
        app.dispatch_action(Action::AddBookmark {
            profile: profile.clone(),
            parent: Some(bar.clone()),
            title: format!("Bookmark {i}"),
            url: format!("https://bm{i}.example/"),
        })
        .expect("bookmark added");
    }
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });
    let after_setup = shell.menu_rebuilds();
    assert!(after_setup >= 1);

    let view = ViewToken::from_raw(1).expect("view token");
    for i in 0..200 {
        mock.emit(EngineEvent::PageScroll {
            view,
            ack: PageScrollAck::Update,
            consumed: true,
        });
        mock.emit(EngineEvent::StatusText {
            tab: engine_tab,
            text: format!("https://hover{i}.example/"),
        });
        mock.emit(EngineEvent::ProgressChanged {
            tab: engine_tab,
            progress: f64::from(i % 100) / 100.0,
        });
        cx.update(|cx| {
            let _ = shell.run_pump(cx);
        });
    }
    assert_eq!(
        shell.menu_rebuilds(),
        after_setup,
        "scroll, status text, and progress ticks must not rebuild menus"
    );

    app.dispatch_action(Action::AddBookmark {
        profile: profile.clone(),
        parent: Some(bar),
        title: "Fresh Bookmark".into(),
        url: "https://fresh.example/".into(),
    })
    .expect("fresh bookmark");
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });
    let after_bookmark = shell.menu_rebuilds();
    assert_eq!(
        after_bookmark,
        after_setup + 1,
        "adding a bookmark must rebuild menus immediately"
    );

    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("showBookmarks", false),
        from_sync: false,
    })
    .expect("settings update");
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });
    let after_setting = shell.menu_rebuilds();
    assert_eq!(
        after_setting,
        after_bookmark + 1,
        "settings changes must rebuild menus immediately"
    );

    app.dispatch_quietly(Action::UpdatePage {
        tab,
        update: PageUpdate {
            loading: Some(true),
            ..PageUpdate::default()
        },
    });
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });
    let after_loading = shell.menu_rebuilds();
    assert_eq!(
        after_loading,
        after_setting + 1,
        "loading state change must rebuild menus immediately"
    );

    app.follow_key_utility(Some(ardia_ui::UtilityWindowKind::Settings));
    cx.update(|cx| {
        shell.sync_menu(cx);
    });
    let after_settings_key = shell.menu_rebuilds();
    assert_eq!(
        after_settings_key,
        after_loading + 1,
        "settings utility focus must rebuild menus immediately"
    );
    app.follow_key_utility(None);
    cx.update(|cx| {
        shell.sync_menu(cx);
    });
    let after_unfocus_settings = shell.menu_rebuilds();
    assert_eq!(after_unfocus_settings, after_settings_key + 1);

    {
        let mut bridge = app.bridge.lock();
        bridge.extension_lists.insert(profile, Vec::new());
        bridge.extension_lists_revision = bridge.extension_lists_revision.wrapping_add(1);
    }
    cx.update(|cx| {
        shell.sync_menu(cx);
    });
    let after_ext = shell.menu_rebuilds();
    assert_eq!(
        after_ext,
        after_unfocus_settings + 1,
        "extension list changes must rebuild menus immediately"
    );

    app.effect(crate::ShellEffect::InstallMenu);
    cx.update(|cx| {
        let _ = shell.run_pump(cx);
    });
    assert_eq!(
        shell.menu_rebuilds(),
        after_ext + 1,
        "InstallMenu must force a menu rebuild"
    );

    let before_stale_check = shell.menu_rebuilds();
    let stale_rev = app.menu_revision().saturating_sub(1);
    let snap = app.store().snapshot();
    let stale_key = shell.menu_sync_key(stale_rev, &snap);
    assert_eq!(
        stale_key.menu_revision, stale_rev,
        "menu_sync_key must store the pre-snapshot revision"
    );
    shell.menus.sync_key = Some(stale_key);
    cx.update(|cx| {
        shell.sync_menu(cx);
    });
    assert_eq!(
        shell.menu_rebuilds(),
        before_stale_check + 1,
        "a cached key with an older revision must trigger a rebuild on the next sync"
    );

    let key_off = super::MenuSyncKey {
        menu_revision: 1,
        live_revision: 1,
        extension_lists_revision: 0,
        shift_layer_epoch: 1,
        focused_window: None,
        command_window: None,
        active_tab: None,
        settings_is_key: false,
        on_top: false,
        active_bound: false,
        peek_bound: false,
        active_reader: None,
        peek_reader: None,
        locale: ardia_ui::i18n::Locale::English,
    };
    let key_on = super::MenuSyncKey {
        on_top: true,
        ..key_off.clone()
    };
    assert_ne!(key_off, key_on);
}

#[test]
fn localize_menus_translates_marked_and_tile_pin_items_and_keeps_user_names() {
    use ardia_engine::macos::menu::{
        MenuBookmark, MenuBookmarks, MenuContext, MenuItem, ProfileEntry,
    };
    use ardia_ui::i18n::{Locale, with_locale};

    fn find_command_title(items: &[MenuItem], command: &str, arg: Option<&str>) -> Option<String> {
        for item in items {
            match item {
                MenuItem::Command(c) if c.command == command && c.arg.as_deref() == arg => {
                    return Some(c.title.clone());
                }
                MenuItem::Submenu(sub) => {
                    if let Some(found) = find_command_title(&sub.items, command, arg) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn find_submenu_title(items: &[MenuItem], wanted: &str) -> Option<String> {
        for item in items {
            if let MenuItem::Submenu(sub) = item {
                if sub.title == wanted {
                    return Some(sub.title.clone());
                }
                if let Some(found) = find_submenu_title(&sub.items, wanted) {
                    return Some(found);
                }
            }
        }
        None
    }

    with_locale(Locale::SimplifiedChinese, || {
        let context = MenuContext {
            profiles: vec![
                ProfileEntry {
                    id: "p1".into(),
                    title: "General".into(),
                    current: true,
                    swatch: 0x112233,
                },
                ProfileEntry {
                    id: "p2".into(),
                    title: "Work".into(),
                    current: false,
                    swatch: 0x778899,
                },
            ],
            bookmarks: MenuBookmarks {
                recent: Vec::new(),
                bar: vec![MenuBookmark {
                    id: "folder-1".into(),
                    title: "General".into(),
                    url: None,
                    children: Some(vec![MenuBookmark {
                        id: "bm-1".into(),
                        title: "General".into(),
                        url: Some("https://example.com".into()),
                        children: None,
                    }]),
                }],
                other: Vec::new(),
            },
            ..MenuContext::default()
        };
        let mut bar = crate::menu_bridge::native::menu_bar(&context);
        crate::menu_bridge::native::add_tile_pin_item(&mut bar, true);
        let mut marks = crate::menu_marks::MenuMarks::default();
        marks.titles.push(("togglePin".into(), "Unpin".into()));
        marks
            .titles
            .push(("bookmarkPage".into(), "Edit Bookmark\u{2026}".into()));
        crate::menu_bridge::native::apply_marks(&mut bar, &marks);
        super::localize_menus(&mut bar.menus);

        let gpui = super::gpui_menus(&bar);
        let windows_menus: Vec<&str> = gpui
            .iter()
            .filter(|menu| menu.is_windows_menu)
            .map(|menu| menu.name.as_ref())
            .collect();
        assert_eq!(windows_menus, vec!["窗口"]);

        let all: Vec<MenuItem> = bar.menus.into_iter().map(MenuItem::Submenu).collect();
        assert_eq!(
            find_command_title(&all, "togglePin", None).as_deref(),
            Some("取消置顶")
        );
        assert_eq!(
            find_command_title(&all, "togglePin", Some("tile")).as_deref(),
            Some("将置顶标签页移至顶部应用")
        );
        assert_eq!(
            find_command_title(&all, "bookmarkPage", None).as_deref(),
            Some("编辑书签\u{2026}")
        );
        assert_eq!(
            find_command_title(&all, "switchProfile", Some("p1")).as_deref(),
            Some("General")
        );
        assert_eq!(
            find_command_title(&all, "moveTabToProfile", Some("p1")).as_deref(),
            Some("General")
        );
        assert_eq!(
            find_command_title(&all, "openBookmark", Some("bm-1")).as_deref(),
            Some("General")
        );
        assert_eq!(
            find_command_title(&all, "addFolderToSidebar", Some("folder-1")).as_deref(),
            Some("作为分组添加到侧边栏")
        );
        assert_eq!(
            find_submenu_title(&all, "General").as_deref(),
            Some("General")
        );
        assert_eq!(
            find_submenu_title(&all, "书签栏").as_deref(),
            Some("书签栏")
        );
        assert_eq!(
            find_command_title(&all, "moveTabToWindow", Some("new")).as_deref(),
            Some("新建窗口")
        );
    });
}

#[gpui::test]
fn sync_menu_defers_while_native_menu_tracks_and_flushes_after_end(cx: &mut gpui::TestAppContext) {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, EngineEvent, MockBrowserEngine, PageScrollAck, ViewToken};
    use ardia_state::actions::Action;
    use ardia_state::settings::SettingsPatch;

    fn menus_contain_title(menus: &[gpui::OwnedMenu], needle: &str) -> bool {
        fn item_contains(item: &gpui::OwnedMenuItem, needle: &str) -> bool {
            match item {
                gpui::OwnedMenuItem::Action { name, .. } => name.as_str() == needle,
                gpui::OwnedMenuItem::Submenu(sub) => {
                    sub.name.as_str() == needle
                        || sub.items.iter().any(|child| item_contains(child, needle))
                }
                gpui::OwnedMenuItem::Separator | gpui::OwnedMenuItem::SystemMenu(_) => false,
            }
        }
        menus.iter().any(|menu| {
            menu.name.as_str() == needle
                || menu.items.iter().any(|item| item_contains(item, needle))
        })
    }

    let _scope = crate::control_scope::ControlScope::isolated();
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("menu-tracking-defer"),
    ));
    let mock = Arc::new(MockBrowserEngine::started());
    let engine: Arc<dyn BrowserEngine> = mock.clone();
    let app = crate::AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    let (sender, mut wakes) = futures::channel::mpsc::unbounded::<()>();
    let test_thread = std::thread::current().id();
    app.set_waker(move || {
        if std::thread::current().id() == test_thread {
            let _ = sender.unbounded_send(());
        }
    });
    let mut take_wakes = move || {
        let mut taken = 0;
        while wakes.try_recv().is_ok() {
            taken += 1;
        }
        taken
    };
    crate::popup_host::install(&app);
    app.start();
    let mut shell = super::Shell::new(app.clone(), super::ShellMode::Standalone);
    fn pump_until_idle(cx: &mut gpui::TestAppContext, shell: &mut super::Shell) {
        for _ in 0..32 {
            cx.run_until_parked();
            let opened = cx.update(|cx| shell.run_pump(cx));
            cx.run_until_parked();
            let reopened = cx.update(|cx| shell.run_pump(cx));
            cx.run_until_parked();
            if !opened && !reopened {
                return;
            }
        }
        panic!("the shell pump never went idle");
    }
    pump_until_idle(cx, &mut shell);
    app.dispatch_action(Action::UpdateSettings {
        patch: SettingsPatch::new().set("showBookmarks", true),
        from_sync: false,
    })
    .expect("settings updated");
    pump_until_idle(cx, &mut shell);
    take_wakes();
    let initial_rebuilds = shell.menu_rebuilds();
    assert!(initial_rebuilds >= 1);
    assert!(!shell.menu_sync_deferred());

    let tab = app.active_tab().expect("active tab");
    let engine_tab = app.engine_tab(&tab).expect("bound tab");
    let profile = app.store().snapshot().profile_order[0].clone();
    let bar = app
        .store()
        .snapshot()
        .bookmarks_of(&profile)
        .expect("bookmark tree")
        .bar();
    let menu_bar_root = 0x1000;
    let popup_root = 0x2000;

    crate::menu_tracking::note_begin(menu_bar_root);
    let view = ViewToken::from_raw(1).expect("view token");
    mock.emit(EngineEvent::PageScroll {
        view,
        ack: PageScrollAck::Update,
        consumed: true,
    });
    mock.emit(EngineEvent::ProgressChanged {
        tab: engine_tab,
        progress: 0.5,
    });
    pump_until_idle(cx, &mut shell);
    take_wakes();
    assert_eq!(shell.menu_rebuilds(), initial_rebuilds);
    assert!(
        !shell.menu_sync_deferred(),
        "unchanged menu state during tracking must not mark a deferred sync"
    );

    app.dispatch_action(Action::AddBookmark {
        profile,
        parent: Some(bar),
        title: "Deferred Menu Bookmark".into(),
        url: "https://deferred.example/".into(),
    })
    .expect("bookmark added");
    assert!(take_wakes() >= 1, "a bookmark change must wake the shell");
    pump_until_idle(cx, &mut shell);
    take_wakes();
    cx.update(|cx| {
        let installed = cx.get_menus().unwrap_or_default();
        assert!(
            !menus_contain_title(&installed, "Deferred Menu Bookmark"),
            "open native menu must not be replaced while tracking"
        );
    });
    assert_eq!(
        shell.menu_rebuilds(),
        initial_rebuilds,
        "sync_menu must not rebuild or install while a native menu is tracking"
    );
    assert!(shell.menu_sync_deferred());

    crate::menu_tracking::note_begin(popup_root);
    assert!(!crate::menu_tracking::note_end(popup_root));
    assert_eq!(
        take_wakes(),
        0,
        "closing an inner menu while the menu bar stays open must not wake a flush"
    );
    assert!(crate::popup_host::menu_open());

    assert!(crate::menu_tracking::note_end(menu_bar_root));
    assert!(
        take_wakes() >= 1,
        "ending outermost menu tracking must wake the shell to flush deferred sync"
    );
    pump_until_idle(cx, &mut shell);
    take_wakes();
    cx.update(|cx| {
        let installed = cx.get_menus().unwrap_or_default();
        assert!(
            menus_contain_title(&installed, "Deferred Menu Bookmark"),
            "the wake from the menu close must install the deferred change"
        );
    });
    assert_eq!(shell.menu_rebuilds(), initial_rebuilds + 1);
    assert!(!shell.menu_sync_deferred());

    pump_until_idle(cx, &mut shell);
    take_wakes();
    assert_eq!(
        shell.menu_rebuilds(),
        initial_rebuilds + 1,
        "flushed sync must not trigger another rebuild on the next pump"
    );

    let before_layout = ardia_state::shortcuts::ShiftLayer::from_keys([('1', '!')]);
    let after_layout = ardia_state::shortcuts::ShiftLayer::from_keys([('1', '"')]);
    crate::global_hotkey::hold_shift_layer(before_layout.clone());
    cx.update(|cx| {
        ardia_ui::keybindings::set_shift_layer(before_layout, cx);
        cx.set_menus(Vec::new());
    });
    crate::menu_tracking::note_begin(menu_bar_root);
    crate::global_hotkey::input_source_changed(&app);
    assert!(
        take_wakes() >= 1,
        "an input source change must wake the shell"
    );
    crate::global_hotkey::hold_shift_layer(after_layout);
    pump_until_idle(cx, &mut shell);
    take_wakes();
    cx.update(|cx| {
        assert_eq!(
            ardia_ui::keybindings::shift_layer(cx).typed_with_shift('1'),
            Some('"'),
            "GPUI key handling must take the new layout while a native menu tracks"
        );
        assert!(
            cx.get_menus().unwrap_or_default().is_empty(),
            "an input source change must not reinstall the open menu bar"
        );
    });
    assert!(crate::popup_host::menu_open());
    assert!(shell.menu_sync_deferred());

    assert!(crate::menu_tracking::note_end(menu_bar_root));
    assert!(take_wakes() >= 1);
    pump_until_idle(cx, &mut shell);
    take_wakes();
    cx.update(|cx| {
        assert!(
            menus_contain_title(
                &cx.get_menus().unwrap_or_default(),
                "Deferred Menu Bookmark"
            ),
            "a layout-only change must reinstall the menu bar once tracking ends"
        );
    });
    assert!(!shell.menu_sync_deferred());
}
