use std::sync::Arc;

use ardia_engine::{BrowserEngine, MockBrowserEngine};
use ardia_platform::{
    CallerApp, FrameOpError, HostCapabilities, HostWindowHandle, LogicalRect, WindowRole,
    WindowStateFlag,
};
use ardia_state::ids::IdGen;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, WindowId};

use super::fake::{DesktopProfile, FakeHostWindowBridge, FakeWindowEntry};
use super::windows_frame::{WindowBorderOffset, client_pixels};
use super::{HostWindowBridge, NativeHostWindowBridge, install_test_bridge, linux_corner_sample};
use crate::coordinator::{AppCoordinator, CoordinatorConfig};

fn coordinator(tag: &str) -> Arc<AppCoordinator> {
    let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(tag)));
    let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
    let app = AppCoordinator::new(store, engine, CoordinatorConfig::default());
    app.start();
    app.pump();
    app
}

#[test]
fn windows_frames_round_trip_with_non_client_borders_and_display_scaling() {
    let frame = LogicalRect::new(-600.0, 200.0, 500.0, 400.0);
    for (scale, width, height, expected) in [
        (1.5, 0, 0, [-900, 300, 750, 600]),
        (1.0, 16, 8, [-608, 196, 516, 408]),
        (1.5, 23, 13, [-911, 294, 773, 613]),
    ] {
        let border = WindowBorderOffset { width, height };
        let outer = border.window_pixels(client_pixels(frame, scale));
        assert_eq!(outer, expected);
        assert_eq!(border.logical(outer, scale), frame);
    }
}

#[test]
fn desktop_profiles_match_capability_matrix() {
    for profile in DesktopProfile::ALL {
        let bridge = FakeHostWindowBridge::for_profile(profile);
        let caps = bridge.capabilities();
        assert_eq!(bridge.profile(), profile);
        assert_eq!(caps.quits_with_last_window(), !profile.os().is_mac());
        assert_eq!(caps.can_handoff_caller_app(), profile.os().is_mac());
        assert_eq!(caps.can_join_fullscreen_spaces(), profile.os().is_mac());
        assert_eq!(
            caps.can_set_window_origin(),
            matches!(
                profile,
                DesktopProfile::MacOs | DesktopProfile::Windows | DesktopProfile::LinuxX11
            ),
            "{profile:?}"
        );
        assert_eq!(
            caps.can_keep_on_top(),
            profile != DesktopProfile::LinuxTilingWm,
            "{profile:?}"
        );
    }
}

#[test]
fn visibility_contract_holds_across_all_desktop_profiles() {
    let app = coordinator("hw-vis");
    let open = app.focused_window().expect("initial window");
    let missing = WindowId::new("missing-window");

    for profile in DesktopProfile::ALL {
        let bridge = FakeHostWindowBridge::for_profile(profile);
        assert!(!bridge.is_visible(&app, &missing), "{profile:?}");

        bridge.set_window(
            open.clone(),
            FakeWindowEntry::visible(101, LogicalRect::new(40.0, 40.0, 1000.0, 700.0)),
        );
        assert!(
            bridge.is_visible(&app, &open),
            "visible window on {profile:?} must never report unseen"
        );

        let mut minimized =
            FakeWindowEntry::visible(101, LogicalRect::new(40.0, 40.0, 1000.0, 700.0));
        minimized.geometry.flags = minimized
            .geometry
            .flags
            .with(WindowStateFlag::Miniaturized, true);
        bridge.set_window(open.clone(), minimized);
        assert!(!bridge.is_visible(&app, &open), "{profile:?}");
    }
}

#[test]
fn set_frame_and_zoom_enforce_capabilities_across_all_desktop_profiles() {
    let app = coordinator("hw-frame");
    let window = app.focused_window().expect("initial window");
    let missing = WindowId::new("missing");
    let target = LogicalRect::new(100.0, 80.0, 900.0, 640.0);
    let offscreen = LogicalRect::new(5000.0, 5000.0, 800.0, 600.0);
    let invalid = LogicalRect::new(0.0, 0.0, -10.0, 600.0);

    for profile in DesktopProfile::ALL {
        let bridge = FakeHostWindowBridge::for_profile(profile);
        bridge.set_displays(vec![
            LogicalRect::new(0.0, 0.0, 1440.0, 900.0),
            LogicalRect::new(1440.0, 0.0, 1920.0, 1080.0),
        ]);
        assert_eq!(
            bridge.set_frame(&app, &missing, target),
            Err(FrameOpError::NotOnScreen),
            "{profile:?}"
        );
        assert_eq!(
            bridge.set_zoomed(&app, &missing, true),
            Err(FrameOpError::NotOnScreen),
            "{profile:?}"
        );

        bridge.set_window(
            window.clone(),
            FakeWindowEntry::visible(202, LogicalRect::new(20.0, 20.0, 800.0, 600.0)),
        );
        assert_eq!(
            bridge.set_frame(&app, &window, invalid),
            Err(FrameOpError::InvalidFrame),
            "{profile:?}"
        );

        if bridge.capabilities().can_set_window_origin() {
            assert_eq!(
                bridge.set_frame(&app, &window, offscreen),
                Err(FrameOpError::Offscreen),
                "{profile:?}"
            );
            let moved = bridge
                .set_frame(&app, &window, target)
                .expect("origin-capable profile moves window");
            assert_eq!(moved.frame, target, "{profile:?}");
        } else {
            assert_eq!(
                bridge.set_frame(&app, &window, target),
                Err(FrameOpError::Unsupported),
                "{profile:?}"
            );
        }

        if profile.is_tiling_wm() {
            assert_eq!(
                bridge.set_zoomed(&app, &window, true),
                Err(FrameOpError::Unsupported),
                "{profile:?}"
            );
        } else {
            let zoomed = bridge
                .set_zoomed(&app, &window, true)
                .expect("floating profile zooms window");
            assert!(zoomed.is_zoomed(), "{profile:?}");
            let restored = bridge
                .set_zoomed(&app, &window, false)
                .expect("floating profile unzooms window");
            assert!(!restored.is_zoomed(), "{profile:?}");
        }

        let mut fullscreen = FakeWindowEntry::visible(202, target);
        fullscreen.geometry.flags = fullscreen
            .geometry
            .flags
            .with(WindowStateFlag::FullScreen, true);
        bridge.set_window(window.clone(), fullscreen);
        assert_eq!(
            bridge.set_frame(&app, &window, target),
            Err(FrameOpError::FullScreen),
            "{profile:?}"
        );
        assert_eq!(
            bridge.set_zoomed(&app, &window, false),
            Err(FrameOpError::FullScreen),
            "{profile:?}"
        );

        let mut attached = FakeWindowEntry::visible(202, target);
        attached.has_parent = true;
        bridge.set_window(window.clone(), attached);
        assert_eq!(
            bridge.set_frame(&app, &window, target),
            Err(FrameOpError::HasParent),
            "{profile:?}"
        );
    }
}

#[test]
fn linux_corner_sample_tracks_per_window_identity_and_squares_maximized_or_tiled() {
    let first = HostWindowHandle::from_raw(11);
    let second = HostWindowHandle::from_raw(22);

    let floating = linux_corner_sample(
        first,
        false,
        false,
        gpui::Decorations::Client {
            tiling: gpui::Tiling::default(),
        },
    );
    assert_eq!(floating.window, first);
    assert!(!floating.square_now);

    let maximized = linux_corner_sample(
        first,
        false,
        true,
        gpui::Decorations::Client {
            tiling: gpui::Tiling::default(),
        },
    );
    assert!(maximized.square_now);

    let half_tiled = linux_corner_sample(
        second,
        false,
        false,
        gpui::Decorations::Client {
            tiling: gpui::Tiling {
                left: true,
                ..gpui::Tiling::default()
            },
        },
    );
    assert_eq!(half_tiled.window, second);
    assert!(half_tiled.square_now);

    let fully_tiled = linux_corner_sample(
        second,
        false,
        false,
        gpui::Decorations::Client {
            tiling: gpui::Tiling::tiled(),
        },
    );
    assert!(fully_tiled.square_now);
}

#[test]
fn roles_and_caller_handoff_respect_platform_capabilities() {
    let app = coordinator("hw-roles");
    let window = app.focused_window().expect("initial window");

    for profile in DesktopProfile::ALL {
        let bridge = FakeHostWindowBridge::for_profile(profile);
        let handle = HostWindowHandle::from_raw(77);
        bridge.set_window(
            window.clone(),
            FakeWindowEntry::visible(77, LogicalRect::new(0.0, 0.0, 600.0, 400.0)),
        );
        bridge.set_title_text(&window, "Ardia Browser");
        bridge.set_caller_app(Some(CallerApp::new("com.apple.mail", Some(42))));
        bridge.set_window_role(handle, WindowRole::Floating);
        bridge.set_window_accessibility_title(handle);

        let _guard = install_test_bridge(bridge.clone());
        if profile.os().is_mac() {
            assert_eq!(
                super::accessibility_subrole(handle).as_deref(),
                Some("AXFloatingWindow")
            );
            assert_eq!(
                super::accessibility_title(handle).as_deref(),
                Some("Ardia Browser")
            );
            assert_eq!(
                super::caller_app_for_link(None),
                Some(CallerApp::new("com.apple.mail", Some(42)))
            );
        } else {
            assert_eq!(super::accessibility_subrole(handle), None);
            assert_eq!(super::accessibility_title(handle), None);
            assert_eq!(super::caller_app_for_link(None), None);
        }
        bridge.remove_window(&window);
        assert_eq!(bridge.geometry(&app, &window), None);
    }
}

#[test]
fn native_bridge_conforms_for_absent_windows_and_current_capabilities() {
    let app = coordinator("hw-native");
    let bridge = NativeHostWindowBridge;
    assert_eq!(bridge.capabilities(), HostCapabilities::current());
    let missing = WindowId::new("does-not-exist");
    assert_eq!(bridge.native_handle(&app, &missing), None);
    assert_eq!(bridge.geometry(&app, &missing), None);
    assert!(!bridge.is_visible(&app, &missing));
    assert_eq!(
        bridge.set_frame(&app, &missing, LogicalRect::new(0.0, 0.0, 800.0, 600.0)),
        Err(FrameOpError::NotOnScreen)
    );
    assert_eq!(
        bridge.set_zoomed(&app, &missing, true),
        Err(FrameOpError::NotOnScreen)
    );

    let little = app
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://example.test/".into()),
            frame: None,
        })
        .expect("little opens")
        .window
        .expect("little id");
    app.pump();
    app.close_little_ardia_for_app_link(&little);
    app.pump();
    assert!(
        app.store().snapshot().window(little.as_str()).is_none(),
        "close_little_ardia_for_app_link works cross-platform"
    );
}

#[test]
fn app_window_handles_stay_isolated_per_coordinator_and_clear_on_close() {
    let first = coordinator("hw-bridge-a");
    let second = coordinator("hw-bridge-b");
    let w = WindowId::new("shared-id");
    let handle = HostWindowHandle::new(0x1234).expect("valid handle");

    first.register_app_window(&w, Some(handle));
    assert_eq!(first.registered_app_window(&w), Some(handle));
    assert_eq!(second.registered_app_window(&w), None);

    first.forget_closed_window(&w);
    assert_eq!(first.registered_app_window(&w), None);

    first.register_app_window(&w, Some(handle));
    first.unregister_app_window(&w);
    assert_eq!(first.registered_app_window(&w), None);
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn linux_geometry_follows_gpui_bounds_and_visibility(cx: &mut gpui::TestAppContext) {
    use ardia_ui::UiHost;

    let app = coordinator("hw-linux");
    let id = app.focused_window().expect("initial window");
    let handle = cx.update(|cx| {
        let handle =
            crate::shell::open_placeholder(cx, &app, Some(id.clone()), "Ardia", None).unwrap();
        app.register_gpui_window(id.clone(), handle);
        super::backend::observe(&app, &id, handle, cx);
        handle
    });
    assert!(super::is_visible(&app, &id));
    cx.simulate_window_resize(handle, gpui::size(gpui::px(910.), gpui::px(641.)));
    let frame = super::geometry(&app, &id).unwrap().frame;
    assert_eq!((frame.width, frame.height), (910., 641.));
    cx.simulate_window_visibility_change(handle, gpui::WindowVisibility::Hidden);
    assert!(!super::is_visible(&app, &id));
    cx.simulate_window_visibility_change(handle, gpui::WindowVisibility::Visible);
    assert!(super::is_visible(&app, &id));
    app.unregister_gpui_bridge(&id);
    assert!(super::geometry(&app, &id).is_none());
}
