use crate::host_window::{self, conformance::coordinator};

#[gpui::test]
fn linux_geometry_follows_gpui_bounds_and_visibility(cx: &mut gpui::TestAppContext) {
    use ardia_ui::UiHost;

    let app = coordinator("hw-linux");
    let id = app.focused_window().expect("initial window");
    let handle = cx.update(|cx| {
        let handle =
            crate::shell::open_placeholder(cx, &app, Some(id.clone()), "Ardia", None).unwrap();
        app.register_gpui_window(id.clone(), handle);
        host_window::backend::observe(&app, &id, handle, cx);
        handle
    });
    assert!(host_window::is_visible(&app, &id));
    cx.simulate_window_resize(handle, gpui::size(gpui::px(910.), gpui::px(641.)));
    let frame = host_window::geometry(&app, &id).unwrap().frame;
    assert_eq!((frame.width, frame.height), (910., 641.));
    cx.simulate_window_visibility_change(handle, gpui::WindowVisibility::Hidden);
    assert!(!host_window::is_visible(&app, &id));
    cx.simulate_window_visibility_change(handle, gpui::WindowVisibility::Visible);
    assert!(host_window::is_visible(&app, &id));
    app.unregister_gpui_bridge(&id);
    assert!(host_window::geometry(&app, &id).is_none());
}
