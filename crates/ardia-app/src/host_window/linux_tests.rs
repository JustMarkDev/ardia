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

#[gpui::test]
fn linux_maximize_wakes_the_pump_and_a_plain_resize_does_not(cx: &mut gpui::TestAppContext) {
    use ardia_ui::UiHost;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let app = coordinator("hw-linux-look");
    let id = app.focused_window().expect("initial window");
    let handle = cx.update(|cx| {
        let handle =
            crate::shell::open_placeholder(cx, &app, Some(id.clone()), "Ardia", None).unwrap();
        app.register_gpui_window(id.clone(), handle);
        host_window::backend::observe(&app, &id, handle, cx);
        handle
    });
    let wakes = std::sync::Arc::new(AtomicUsize::new(0));
    let counted = wakes.clone();
    app.set_waker(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    wakes.store(0, Ordering::SeqCst);
    cx.simulate_window_resize(handle, gpui::size(gpui::px(900.), gpui::px(600.)));
    assert_eq!(wakes.load(Ordering::SeqCst), 0);
    cx.update(|cx| {
        handle
            .update(cx, |_, window, _| window.zoom_window())
            .unwrap()
    });
    cx.simulate_window_resize(handle, gpui::size(gpui::px(1600.), gpui::px(1000.)));
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    assert!(host_window::geometry(&app, &id).unwrap().flags.is_zoomed());
}
