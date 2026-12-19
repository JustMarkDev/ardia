use ardia_state::ProfileId;
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::TabPin;
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::WindowKind;
use ardia_ui::UiHost;

use crate::common::Harness;

#[test]
fn page_command_marks_read_the_peek_when_commands_target_it() {
    let h = Harness::new("menu-marks");
    let window = h.window();
    h.open_active("ardia://history");
    h.app
        .dispatch_action(Action::OpenPeek {
            window,
            url: "https://peeked.example/".into(),
            source: None,
        })
        .unwrap();
    h.pump();

    assert!(h.app.command_enabled("hideElement", None));
    assert!(!h.app.command_enabled("showHiddenElements", None));
}

#[test]
fn settings_choices_and_toggles_are_checked_in_the_menu() {
    let h = Harness::new("menu-marks");
    let marks = h.app.menu_marks(&h.state());
    assert!(marks.is_checked("setAppearance", Some("auto")));
    assert!(!marks.is_checked("setAppearance", Some("dark")));
    assert!(marks.is_checked("setTabLayout", Some("sidebarLeft")));
    assert!(marks.is_checked("toggleTabLayout", None));
    assert!(marks.is_checked("setBookmarksBar", Some("never")));
    assert!(!marks.is_checked("toggleMinimalism", None));
    assert!(!marks.is_checked("toggleSidebar", None));

    h.settings(
        SettingsPatch::new()
            .set("appearance", "dark")
            .set("minimalismMode", true)
            .set("showFullUrl", true)
            .set("bookmarksBar", "always")
            .set("sidebarSide", "right"),
    );
    let marks = h.app.menu_marks(&h.state());
    assert!(marks.is_checked("setAppearance", Some("dark")));
    assert!(!marks.is_checked("setAppearance", Some("auto")));
    assert!(marks.is_checked("toggleMinimalism", None));
    assert!(marks.is_checked("toggleFullUrl", None));
    assert!(marks.is_checked("setBookmarksBar", Some("always")));
    assert!(marks.is_checked("setTabLayout", Some("sidebarRight")));
    assert!(!marks.is_checked("setTabLayout", Some("sidebarLeft")));

    h.settings(SettingsPatch::new().set("tabLayout", "top"));
    let marks = h.app.menu_marks(&h.state());
    assert!(marks.is_checked("setTabLayout", Some("top")));
    assert!(!marks.is_checked("toggleTabLayout", None));
    assert!(marks.is_disabled("toggleAddressBar", None));
}

#[test]
fn merge_all_windows_is_disabled_when_incognito_is_key() {
    let h = Harness::new("menu-marks");
    for kind in [WindowKind::Main, WindowKind::Incognito] {
        h.app
            .dispatch_action(Action::OpenWindow {
                kind,
                profile: None,
                url: None,
                frame: None,
            })
            .unwrap();
        h.pump();
    }
    assert!(h.windows(WindowKind::Main).len() >= 2);
    assert!(!h.app.command_enabled("mergeAllWindows", None));
}

#[test]
fn per_site_adaptive_dark_mode_is_disabled_when_incognito_is_key() {
    let h = Harness::new("menu-marks");
    h.settings(SettingsPatch::new().set("appearance", "dark"));
    for kind in [WindowKind::Main, WindowKind::Incognito] {
        h.app
            .dispatch_action(Action::OpenWindow {
                kind,
                profile: None,
                url: Some("https://example.com/".into()),
                frame: None,
            })
            .unwrap();
        h.pump();
        let command = "toggleAdaptiveDarkModeForSite";
        let private = kind == WindowKind::Incognito;
        assert_eq!(
            h.app.menu_marks(&h.state()).is_disabled(command, None),
            private
        );
        assert_eq!(h.app.command_enabled(command, None), !private);
    }
}

#[test]
fn per_site_adaptive_dark_mode_is_checked_where_the_site_adapts() {
    let h = Harness::new("menu-marks");
    h.settings(SettingsPatch::new().set("appearance", "dark"));
    h.app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://example.com/".into()),
            frame: None,
        })
        .unwrap();
    h.pump();
    let command = "toggleAdaptiveDarkModeForSite";
    assert!(!h.app.menu_marks(&h.state()).is_checked(command, None));
    h.settings(SettingsPatch::new().set(
        "adaptiveDarkModeSites",
        serde_json::json!({"example.com": true}),
    ));
    assert!(h.app.menu_marks(&h.state()).is_checked(command, None));
    h.settings(SettingsPatch::new().set("adaptiveDarkMode", true).set(
        "adaptiveDarkModeSites",
        serde_json::json!({"example.com": false}),
    ));
    assert!(!h.app.menu_marks(&h.state()).is_checked(command, None));
}

#[test]
fn page_and_window_commands_grey_out_where_they_cannot_run() {
    let h = Harness::new("menu-marks");
    assert!(!h.app.command_enabled("mergeAllWindows", None));
    assert!(!h.app.command_enabled("focusNextPane", None));
    assert!(!h.app.command_enabled("moveSplitPaneLeft", None));
    assert!(!h.app.command_enabled("stop", None));
    assert!(!h.app.command_enabled("togglePinnedFold", None));

    let empty = h
        .app
        .dispatch_action(Action::NewTab {
            window: h.window(),
            tab: NewTab::default(),
        })
        .unwrap()
        .tab
        .unwrap();
    h.app
        .dispatch_action(Action::ActivateTab { tab: empty })
        .unwrap();
    h.pump();
    assert!(!h.app.command_enabled("reload", None));
    assert!(!h.app.command_enabled("copyUrl", None));
    assert!(!h.app.command_enabled("hideElement", None));

    let page = h.open_active("https://example.com/");
    assert!(h.app.command_enabled("reload", None));
    assert!(h.app.command_enabled("copyUrl", None));
    assert!(h.app.command_enabled("hideElement", None));
    let profile = h.state().tab(page.as_str()).unwrap().profile_id.to_string();
    assert!(
        !h.app
            .command_enabled("moveTabToProfile", Some(profile.as_str()))
    );

    h.open_active("ardia://history");
    assert!(!h.app.command_enabled("reload", None));
    assert!(h.app.command_enabled("copyUrl", None));

    h.settings(SettingsPatch::new().set("showBookmarks", false));
    assert!(!h.app.command_enabled("bookmarkPage", None));
    assert!(!h.app.command_enabled("manageBookmarks", None));
}

#[test]
fn titles_follow_the_active_tab() {
    let h = Harness::new("menu-marks");
    let tab = h.open_active("https://pinned.example/");
    let marks = h.app.menu_marks(&h.state());
    assert_eq!(marks.title("togglePin", None), None);
    assert_eq!(
        marks.title("togglePinnedRow", None),
        Some("Move to Pinned in Personal")
    );

    h.app
        .dispatch_action(Action::SetPin {
            tab,
            pin: Some(TabPin::Row),
        })
        .unwrap();
    h.pump();
    let marks = h.app.menu_marks(&h.state());
    assert_eq!(marks.title("togglePin", None), Some("Unpin"));
    assert_eq!(
        marks.title("togglePin", Some("tile")),
        Some("Move to Top Apps")
    );
    assert_eq!(
        marks.title("togglePinnedRow", None),
        Some("Move out of Pinned")
    );
    assert!(h.app.command_enabled("togglePinnedFold", None));

    let bookmarks = h.state().bookmarks_of(&ProfileId::new("default")).cloned();
    if bookmarks.is_some() {
        h.app
            .dispatch_action(Action::AddBookmark {
                profile: ProfileId::new("default"),
                parent: None,
                title: "Pinned".into(),
                url: "https://pinned.example/".into(),
            })
            .unwrap();
        h.pump();
        let marks = h.app.menu_marks(&h.state());
        assert_eq!(marks.title("bookmarkPage", None), Some("Edit Bookmark…"));
    }
}

#[test]
fn with_a_peek_open_close_tab_closes_the_peek_and_page_marks_follow_the_tab_under_it() {
    let h = Harness::new("menu-marks");
    let under = h.open_active("https://under.example/");
    h.app
        .dispatch_action(Action::AddBookmark {
            profile: ProfileId::new("default"),
            parent: None,
            title: "Under".into(),
            url: "https://under.example/".into(),
        })
        .unwrap();
    h.app
        .dispatch_action(Action::OpenPeek {
            window: h.window(),
            url: "https://peeked.example/".into(),
            source: None,
        })
        .unwrap();
    h.pump();
    assert!(h.state().shown_peek(h.window().as_str()).is_some());
    let marks = h.app.menu_marks(&h.state());
    assert_eq!(marks.title("closeTab", None), Some("Close Peek"));
    if h.state().bookmarks_of(&ProfileId::new("default")).is_some() {
        assert_eq!(
            marks.title("bookmarkPage", None),
            Some("Edit Bookmark…"),
            "Bookmark This Page acts on the tab under the Peek, so its title does too"
        );
    }

    h.app.run_command("closeTab", None).unwrap();
    h.pump();
    let state = h.state();
    assert!(
        state.shown_peek(h.window().as_str()).is_none(),
        "the Peek closes"
    );
    assert!(
        state.tab(under.as_str()).is_some(),
        "the tab under it stays"
    );
}

#[test]
fn close_peek_names_the_close_only_while_the_peek_is_shown_and_the_bar_is_shut() {
    let h = Harness::new("menu-marks");
    let other = h.open_active("https://other.example/");
    let source = h.open_active("https://source.example/");
    h.app
        .dispatch_action(Action::OpenPeek {
            window: h.window(),
            url: "https://peeked.example/".into(),
            source: Some(source),
        })
        .unwrap();
    h.pump();
    assert!(h.state().shown_peek(h.window().as_str()).is_some());
    assert_eq!(
        h.app.menu_marks(&h.state()).title("closeTab", None),
        Some("Close Peek")
    );

    h.app
        .dispatch_action(Action::SetCommandBar {
            window: h.window(),
            state: ardia_state::windows::CommandBarState {
                open: true,
                ..ardia_state::windows::CommandBarState::default()
            },
        })
        .unwrap();
    h.pump();
    assert_ne!(
        h.app.menu_marks(&h.state()).title("closeTab", None),
        Some("Close Peek"),
        "Close Tab dismisses the open command bar, not the Peek"
    );
    h.app
        .dispatch_action(Action::SetCommandBar {
            window: h.window(),
            state: ardia_state::windows::CommandBarState::default(),
        })
        .unwrap();

    h.app
        .dispatch_action(Action::ActivateTab { tab: other })
        .unwrap();
    h.pump();
    assert!(h.state().shown_peek(h.window().as_str()).is_none());
    let marks = h.app.menu_marks(&h.state());
    assert_ne!(
        marks.title("closeTab", None),
        Some("Close Peek"),
        "a Peek hidden behind another tab doesn't rename Close Tab"
    );
    assert_ne!(marks.title("openFile", None), Some("Open Peek as Tab"));
}

#[test]
fn menu_folder_actions_need_a_browser_window() {
    let h = Harness::new("menu-marks");
    let window = h.window();
    assert!(h.app.command_enabled("addFolderToSidebar", Some("folder")));
    assert!(h.app.command_enabled("restoreArcFolders", Some("folder")));
    h.app
        .store()
        .dispatch(Action::CloseWindow { window })
        .unwrap();
    h.pump();
    assert!(h.windows(WindowKind::Main).is_empty());
    assert!(!h.app.command_enabled("addFolderToSidebar", Some("folder")));
    assert!(!h.app.command_enabled("restoreArcFolders", Some("folder")));
}

#[test]
fn menu_folder_actions_are_disabled_in_little_ardia() {
    let h = Harness::new("menu-marks");
    let main = h.window();
    let little = h
        .app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://little.example/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    h.app
        .store()
        .dispatch(Action::CloseWindow { window: main })
        .unwrap();
    h.pump();
    assert_eq!(h.app.command_window(&h.state()), Some(little));
    assert!(!h.app.command_enabled("addFolderToSidebar", Some("folder")));
    assert!(!h.app.command_enabled("restoreArcFolders", Some("folder")));
}

#[test]
fn menu_reopens_a_window_beyond_the_recent_history_limit() {
    let h = Harness::new("menu-marks");
    let first = h.window();
    h.app.run_command("newWindow", None).unwrap();
    h.pump();
    let closed_window = h
        .windows(WindowKind::Main)
        .into_iter()
        .find(|id| *id != first)
        .unwrap();
    h.app
        .dispatch_action(Action::NewTab {
            window: closed_window.clone(),
            tab: NewTab {
                url: Some("https://closed-window.example/".into()),
                ..NewTab::default()
            },
        })
        .unwrap();
    h.app.request_window_close(closed_window);
    h.pump();
    let closed = h
        .state()
        .closed
        .windows
        .last()
        .expect("the closed window")
        .clone();
    for offset in 1..=11 {
        let tab = h.open_active(&format!("https://closed-tab-{offset}.example/"));
        h.app
            .store()
            .dispatch_at(
                Action::CloseTabs {
                    tabs: vec![tab],
                    last_closes_window: false,
                },
                closed.closed_at + offset,
            )
            .unwrap();
    }
    h.pump();
    let state = h.state();
    let history = ardia_app::menu_bridge::recently_closed_in(&state, Some(&first));
    assert_eq!(history.len(), 10);
    assert!(history.iter().all(|(id, _)| *id != closed.id));
    assert!(h.app.command_enabled("reopenClosedWindow", None));
    h.app.run_command("reopenClosedWindow", None).unwrap();
    h.pump();
    assert!(
        h.state()
            .tabs
            .values()
            .any(|tab| tab.url == "https://closed-window.example/")
    );
}
