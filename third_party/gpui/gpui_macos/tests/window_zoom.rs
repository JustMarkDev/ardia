#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use gpui::{
        Bounds, EmptyView, Platform, TitlebarOptions, WindowHandle, WindowId, WindowKind,
        WindowParams, point, px, size,
    };
    use gpui_macos::MacPlatform;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSView, NSWindowStyleMask};
    use raw_window_handle::RawWindowHandle;

    let _app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    let platform = MacPlatform::new(false);
    let window = platform
        .open_window(
            WindowHandle::<EmptyView>::new(WindowId::from(1u64)).into(),
            WindowParams {
                bounds: Bounds::new(point(px(80.), px(80.)), size(px(640.), px(480.))),
                titlebar: Some(TitlebarOptions {
                    appears_transparent: true,
                    ..Default::default()
                }),
                kind: WindowKind::Normal,
                is_movable: true,
                app_owns_titlebar_drag: false,
                is_resizable: true,
                is_minimizable: true,
                focus: false,
                show: false,
                icon: None,
                display_id: None,
                app_id: None,
                window_min_size: None,
                tabbing_identifier: None,
                use_display_p3: false,
                deep_color: false,
                host_window: None,
            },
        )
        .unwrap();
    let RawWindowHandle::AppKit(handle) = window.window_handle().unwrap().as_raw() else {
        panic!("expected an AppKit window");
    };
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let native = view.window().unwrap();
    assert!(
        native
            .styleMask()
            .contains(NSWindowStyleMask::FullSizeContentView)
    );
    let work_area = native.screen().unwrap().visibleFrame();
    let mut shorter = work_area;
    shorter.origin.y += 2.;
    shorter.size.height -= 2.;
    let mut offset = work_area;
    offset.origin.x += 20.;
    let mut mismatches = Vec::new();
    for style in [native.styleMask(), NSWindowStyleMask::Borderless] {
        native.setStyleMask(style);
        for frame in [shorter, offset] {
            native.setFrame_display(frame, false);
            let maximized = window.is_maximized();
            let zoomed = native.isZoomed();
            println!(
                "{style:?} {:?} GPUI={maximized} AppKit={zoomed}",
                native.frame()
            );
            if maximized != zoomed {
                mismatches.push((style, native.frame(), maximized, zoomed));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}
