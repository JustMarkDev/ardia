use std::sync::Arc;

use ardia_engine::{EngineTabId, MockBrowserEngine, Rect};
use ardia_platform::popup::{Dismissal, PageAirspace, PopupState, PressClaims};
use ardia_platform::{HostCapabilities, OsKind};
use ardia_state::windows::{Popover, WindowKind};
use ardia_state::{Action, TabId, WindowId};
use ardia_ui::UiHost;
use ardia_ui::native_popover::PopoverEvent;

use super::fake::FakePopupHostBridge;
use super::{NativePopupHostBridge, install_test_bridge};
use crate::control_scope::ControlScope;
use crate::coordinator::{AppCoordinator, CoordinatorConfig, ShellEffect};
use crate::host_window::fake::DesktopProfile;

fn app() -> (Arc<AppCoordinator>, WindowId) {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("popup-host"),
    ));
    let window = store
        .dispatch(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let app = AppCoordinator::new(
        store,
        Arc::new(MockBrowserEngine::started()),
        CoordinatorConfig {
            scratch: true,
            ..Default::default()
        },
    );
    (app, window)
}

fn contract(host: &dyn super::PopupHostBridge, os: OsKind) {
    assert_eq!(host.os(), os);
    assert_eq!(
        host.native_menus(),
        HostCapabilities::for_os(os).native_popup_menus()
    );
    assert_eq!(host.airspace().needs_holes(), !os.is_mac());
    assert_eq!(
        host.airspace() == PageAirspace::ShapedWithPressHook,
        os.is_windows()
    );
    let mut state = PopupState {
        command_bar: true,
        extension: true,
        popover: true,
        overlay: Some(3),
    };
    assert_eq!(host.escape(state), Dismissal::CommandBar);
    state.command_bar = false;
    assert_eq!(host.escape(state), Dismissal::Extension);
    state.extension = false;
    assert_eq!(host.escape(state), Dismissal::Popover);
    state.popover = false;
    assert_eq!(host.escape(state), Dismissal::Overlay(3));
    state.overlay = None;
    assert_eq!(host.escape(state), Dismissal::Pass);
}

#[test]
fn native_host_matches_the_current_desktop() {
    let expected = match std::env::consts::OS {
        "macos" => OsKind::Mac,
        "windows" => OsKind::Windows,
        _ => OsKind::Linux,
    };
    contract(&NativePopupHostBridge, expected);
    assert_eq!(
        super::native_popovers(false),
        crate::native_popover::available()
    );
    assert!(!super::native_popovers(true));
}

#[test]
fn all_profiles_share_popup_precedence_and_airspace() {
    for profile in DesktopProfile::ALL {
        contract(&FakePopupHostBridge::new(profile), profile.os());
    }
    assert!(super::plain_escape(true, false, || false));
    assert!(!super::plain_escape(false, false, || false));
    assert!(!super::plain_escape(true, true, || false));
    assert!(!super::plain_escape(true, false, || true));
}

#[test]
fn menus_track_each_root_and_popovers_fall_back_without_a_native_presenter() {
    for profile in DesktopProfile::ALL {
        let _scope = ControlScope::isolated();
        let fake = Arc::new(FakePopupHostBridge::new(profile));
        let _guard = install_test_bridge(fake.clone());
        let (app, _) = app();
        super::install(&app);
        crate::menu_tracking::note_begin(1);
        crate::menu_tracking::note_begin(1);
        assert!(!crate::menu_tracking::note_end(2));
        assert!(!crate::menu_tracking::note_end(1));
        assert!(app.native_menu_open());
        assert!(crate::menu_tracking::note_end(1));
        assert!(!app.native_menu_open());
        assert_eq!(app.native_menus(), profile.os().is_mac());
        assert_eq!(app.native_popovers(), profile.os().is_mac());
        assert_eq!(app.prepare_native_popovers(), profile.os().is_mac());
        assert!(!super::native_popovers(true));
        if let Some(mut events) = app.show_popover("first".into()) {
            assert!(profile.os().is_mac());
            let (answer, mut reply) = futures::channel::oneshot::channel();
            super::popup_menu(
                &[ardia_ui::NativeMenuItem::new("pick", "Pick", "star")],
                None,
                Box::new(move |picked| answer.send(picked).unwrap()),
            );
            assert_eq!(reply.try_recv().unwrap().flatten().as_deref(), Some("pick"));
            app.update_popover("second".into());
            assert_eq!(fake.popover.lock().as_ref().unwrap().0, "second");
            app.close_popover();
            assert_eq!(events.try_recv(), Ok(PopoverEvent::Closed));
            assert!(events.try_recv().is_err());
        } else {
            assert!(!profile.os().is_mac());
            assert!(app.show_menu(Vec::new()).is_none());
        }
    }
}

#[test]
fn stale_escapes_leave_replacement_popovers_and_extension_tabs_open() {
    let _scope = ControlScope::isolated();
    let (app, window) = app();
    let set = |popover| {
        app.store()
            .dispatch(Action::SetPopover {
                window: window.clone(),
                popover: Some(popover),
            })
            .unwrap()
    };
    let shown = || {
        app.store()
            .snapshot()
            .window(window.as_str())
            .unwrap()
            .chrome
            .popover
            .clone()
    };
    set(Popover::Downloads);
    assert!(app.handle_unclaimed_escape_in_window(window.clone()));
    app.store()
        .dispatch(Action::SetPopover {
            window: window.clone(),
            popover: None,
        })
        .unwrap();
    set(Popover::Downloads);
    app.pump();
    assert_eq!(shown(), Some(Popover::Downloads));
    assert!(app.handle_unclaimed_escape_in_window(window.clone()));
    set(Popover::Extensions);
    app.pump();
    assert_eq!(shown(), Some(Popover::Extensions));
    assert!(app.handle_unclaimed_escape_in_window(window.clone()));
    app.pump();
    assert_eq!(shown(), None);
    let replace = |id| {
        let tab = EngineTabId::from_raw(id).unwrap();
        let mut bridge = app.bridge.lock();
        bridge.popups.insert(
            window.clone(),
            crate::extensions::PopupEntry {
                extension_id: "sample".into(),
                anchor: None,
                name: "Sample".into(),
                engine_tab: tab,
                opened_on: TabId::from("source"),
                size: (200.0, 300.0),
                content_scale: None,
                sized: true,
            },
        );
        bridge.mirror_escape_facts(&window);
        tab
    };
    replace(101);
    assert!(app.handle_unclaimed_escape_in_window(window.clone()));
    let replacement = replace(102);
    app.pump();
    assert_eq!(app.bridge.lock().popups[&window].engine_tab, replacement);
    assert!(app.handle_unclaimed_escape_in_window(window.clone()));
    app.pump();
    assert!(!app.bridge.lock().popups.contains_key(&window));
}

struct Overlay {
    focus: gpui::FocusHandle,
    dismissed: std::rc::Rc<std::cell::Cell<usize>>,
}

impl gpui::Render for Overlay {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::InteractiveElement;
        let dismissed = self.dismissed.clone();
        gpui::div().track_focus(&self.focus).on_action(
            move |_: &ardia_ui::keybindings::Dismiss, _, _| {
                dismissed.set(dismissed.get() + 1);
            },
        )
    }
}

#[gpui::test]
fn page_escape_only_dismisses_the_overlay_that_held_its_window(cx: &mut gpui::TestAppContext) {
    for profile in DesktopProfile::ALL {
        let _scope = ControlScope::isolated();
        let fake = Arc::new(FakePopupHostBridge::new(profile));
        let _guard = install_test_bridge(fake.clone());
        let (app, window) = app();
        let dismissed = std::rc::Rc::new(std::cell::Cell::new(0));
        let handle = cx.add_window(|window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Overlay {
                focus,
                dismissed: dismissed.clone(),
            }
        });
        cx.run_until_parked();
        app.register_gpui_window(window.clone(), handle.into());
        app.set_page_inert(window.clone(), true);
        app.hold_wanted_pages();
        let shaped = !profile.os().is_mac();
        assert_eq!(fake.held.lock().contains(&window), shaped);
        assert_eq!(
            app.handle_unclaimed_escape_in_window(window.clone()),
            shaped
        );
        let generation = app.bridge.lock().overlay_holds.current(&window);
        let effects = app.take_effects();
        assert_eq!(effects.iter().any(|effect| matches!(effect,
            ShellEffect::DismissOverlay {window: id, generation: held} if id == &window && Some(*held) == generation)), shaped);
        app.set_page_inert(window.clone(), false);
        assert!(fake.held.lock().is_empty());
        app.set_page_inert(window.clone(), true);
        if let Some(stale) = generation {
            let current = app.bridge.lock().overlay_holds.current(&window).unwrap();
            assert_ne!(current, stale);
            cx.update(|cx| super::dismiss_overlay(&app, &window, stale, cx));
            cx.run_until_parked();
            assert_eq!(dismissed.get(), 0);
            cx.update(|cx| {
                super::dismiss_overlay(&app, &window, current, cx);
                app.set_page_inert(window.clone(), false);
                app.set_page_inert(window.clone(), true);
            });
            cx.run_until_parked();
            assert_eq!(dismissed.get(), 0);
            let replacement = app.bridge.lock().overlay_holds.current(&window).unwrap();
            cx.update(|cx| super::dismiss_overlay(&app, &window, replacement, cx));
            cx.run_until_parked();
            assert_eq!(dismissed.get(), 1);
        }
        app.page_pressed_in(window.clone());
        app.unregister_gpui_window(window.clone());
        assert!(!app.take_page_press(&window));
        assert!(fake.held.lock().is_empty());
        assert_eq!(app.bridge.lock().overlay_holds.current(&window), None);
    }
}

#[test]
fn only_the_matching_release_is_swallowed_even_if_the_overlay_closed() {
    let mut claims = PressClaims::default();
    assert_eq!(claims.begin(1, Some((10, "a"))), Some(10));
    assert_eq!(claims.begin(2, Some((20, "b"))), Some(20));
    assert_eq!(claims.held(1, Some(10)), Some(10));
    assert_eq!(claims.end(1, Some(20)), None);
    assert_eq!(claims.end(1, Some(10)), None);
    assert_eq!(claims.end(2, Some(20)), Some(20));
    assert_eq!(claims.end(2, Some(20)), None);
    claims.begin(1, Some((10, "a")));
    claims.begin(1, None);
    assert!(claims.is_empty());
    claims.begin(1, Some((10, "a")));
    claims.begin(2, Some((10, "a")));
    assert!(claims.cancel(2));
    claims.forget(&"a");
    assert!(claims.is_empty());
}

#[test]
fn pointer_distance_uses_the_page_slot_and_device_scale() {
    let slot = Rect::new(240.0, 80.0, 600.0, 400.0);
    assert_eq!(super::slot_distance(slot, (250, 450), 1.5), Some(20.0));
    assert_eq!(super::slot_distance(slot, (239, 450), 1.5), None);
    assert_eq!(super::slot_distance(slot, (300, 481), 1.5), None);
}
