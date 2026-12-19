use crate::common::Harness;

#[test]
fn the_built_find_menu_keeps_settings_search_available_over_internal_pages() {
    use ardia_app::menu_bridge::native;

    let h = Harness::new("menufind");
    h.open(&h.window(), "ardia://history");
    let state = h.app.store().snapshot();
    let marks = h.app.menu_marks(&state);
    assert!(marks.is_disabled("findInPage", None));

    let context = native::menu_context(&state, &[]);
    let mut hosted = native::menu_bar(&context);
    native::apply_marks(&mut hosted, &marks);
    let find_is_enabled = |bar: &ardia_engine::macos::menu::MenuBar| {
        bar.commands()
            .into_iter()
            .any(|item| item.command == "findInPage" && item.arg.is_none() && item.enabled)
    };
    assert!(find_is_enabled(&hosted));

    let mut standalone = hosted.clone();
    native::apply_availability(&mut standalone, &|command, arg| {
        h.app.command_enabled(command, arg)
    });
    assert!(!find_is_enabled(&standalone));

    h.app
        .follow_key_utility(Some(ardia_ui::UtilityWindowKind::Settings));
    native::apply_availability(&mut hosted, &|command, arg| {
        h.app.command_enabled(command, arg)
    });
    assert!(find_is_enabled(&hosted));
}
