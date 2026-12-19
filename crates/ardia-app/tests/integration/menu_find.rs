use ardia_state::windows::Popover;

use crate::common::Harness;

#[test]
fn the_find_menu_hands_the_window_its_find_so_the_field_takes_the_keyboard() {
    let h = Harness::new("menufind");
    let window = h.window();
    let tab = h.open(&window, "https://find.example");
    h.app.run_command("findInPage", None).unwrap();
    h.pump();
    let state = h.app.store().snapshot();
    assert_eq!(
        state.window(window.as_str()).unwrap().chrome.popover,
        Some(Popover::Custom("command:findInPage".into()))
    );
    assert!(!state.tab(tab.as_str()).unwrap().live.find.open);
}

#[test]
fn the_split_menu_says_when_the_split_is_full() {
    let h = Harness::new("menufind");
    let window = h.window();
    for _ in 0..2 {
        h.app.run_command("openSplitPane", None).unwrap();
        h.pump();
    }
    let state = h.app.store().snapshot();
    let active = state.active_tab(window.as_str()).expect("a tab").id.clone();
    assert_eq!(
        state.split_of(active.as_str()).map(|s| s.pane_count()),
        Some(3)
    );
    h.app.run_command("openSplitPaneBelow", None).unwrap();
    h.pump();
    let state = h.app.store().snapshot();
    assert_eq!(
        state.split_of(active.as_str()).map(|s| s.pane_count()),
        Some(3)
    );
    assert!(
        state
            .window(window.as_str())
            .unwrap()
            .chrome
            .toasts
            .iter()
            .any(|toast| toast.message.starts_with("Cannot Add New Pane"))
    );
}

#[test]
fn find_from_the_menu_with_settings_in_front_goes_to_the_settings_search() {
    let h = Harness::new("menufind");
    let window = h.window();
    h.open(&window, "https://behind-settings.example");
    h.app.take_effects();
    h.app
        .follow_key_utility(Some(ardia_ui::UtilityWindowKind::Settings));
    assert!(h.app.command_enabled("findInPage", None));
    h.app.run_menu_command("findInPage", None).unwrap();
    h.pump();
    assert!(
        h.app
            .take_effects()
            .contains(&ardia_app::ShellEffect::UtilityCommand {
                kind: ardia_ui::UtilityWindowKind::Settings,
                command: "findInPage".into(),
            }),
        "Find goes to the Settings window, as in 0.2.49"
    );
    let state = h.app.store().snapshot();
    assert_eq!(
        state.window(window.as_str()).unwrap().chrome.popover,
        None,
        "the browser window behind Settings doesn't open its find"
    );

    h.app.follow_key_utility(None);
    h.app.run_menu_command("findInPage", None).unwrap();
    h.pump();
    assert!(
        !h.app
            .take_effects()
            .iter()
            .any(|e| matches!(e, ardia_app::ShellEffect::UtilityCommand { .. })),
        "with a browser window in front, Find stays there"
    );
}
