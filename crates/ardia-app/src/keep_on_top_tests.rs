use std::sync::Arc;
use std::time::{Duration, Instant};

use ardia_engine::{MockBrowserEngine, NewBrowserKind};
use ardia_state::shortcuts::Platform;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, WindowId};
use ardia_ui::host::UtilityWindowKind;
use ardia_ui::{OpenWindowTarget, UiHost};
use gpui::{AnyWindowHandle, TestAppContext};

use crate::AppCoordinator;

struct Desk {
    app: Arc<AppCoordinator>,
    engine: Arc<MockBrowserEngine>,
    little: WindowId,
    handle: AnyWindowHandle,
}

fn settle(app: &AppCoordinator, cx: &mut TestAppContext) {
    for _ in 0..3 {
        app.pump();
        cx.run_until_parked();
    }
}

fn open_little(
    app: &Arc<AppCoordinator>,
    window: &WindowId,
    cx: &mut TestAppContext,
) -> AnyWindowHandle {
    let host: Arc<dyn UiHost> = app.clone();
    let handle = cx
        .update(|cx| {
            ardia_ui::open_little_ardia_window(
                host,
                OpenWindowTarget {
                    window_id: window.clone(),
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("Little Ardia opens");
    cx.update(|cx| {
        crate::window_roles::mark_browser_window(handle, window, WindowKind::LittleArdia, cx)
    });
    settle(app, cx);
    handle
}

fn kept_on_top(handle: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
    cx.update(|cx| {
        handle
            .update(cx, |_, window, _| window.is_kept_on_top())
            .expect("the window is open")
    })
}

fn toggle(desk: &Desk, cx: &mut TestAppContext) -> Option<bool> {
    let flipped = cx.update(|cx| {
        desk.handle
            .update(cx, |_, window, _| {
                crate::window_roles::toggle_keep_on_top(window)
            })
            .expect("the window is open")
    });
    if let Some(on) = flipped {
        ardia_ui::sidebar::strip_drag::note_window_floating(&desk.little, on);
    }
    cx.update(|cx| crate::window_roles::restack_utilities(&desk.app, cx));
    flipped
}

impl Desk {
    fn open(cx: &mut TestAppContext) -> Desk {
        cx.update(ardia_ui::bind_global_keybindings);
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("keep-on-top"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn ardia_engine::BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store,
            shared,
            crate::CoordinatorConfig {
                background: true,
                scratch: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        app.start();
        app.pump();
        let little = app
            .dispatch_action(Action::OpenWindow {
                kind: WindowKind::LittleArdia,
                profile: None,
                url: Some("https://login.example/".into()),
                frame: None,
            })
            .expect("a Little Ardia window")
            .window
            .expect("its id");
        let handle = open_little(&app, &little, cx);
        Desk {
            app,
            engine,
            little,
            handle,
        }
    }

    fn open_settings(&self, cx: &mut TestAppContext) -> AnyWindowHandle {
        let host: Arc<dyn UiHost> = self.app.clone();
        let handle = cx
            .update(|cx| ardia_ui::open_settings_window(host, cx))
            .expect("Settings opens");
        cx.update(|cx| {
            handle
                .update(cx, |_, window, _| {
                    crate::window_roles::float_utility(window, UtilityWindowKind::Settings)
                })
                .expect("Settings is open");
            crate::window_roles::restack_utilities(&self.app, cx);
        });
        handle
    }

    fn engine_popup(&self, cx: &mut TestAppContext) -> WindowId {
        let before: Vec<WindowId> = self
            .app
            .store()
            .snapshot()
            .window_order
            .iter()
            .cloned()
            .collect();
        self.engine
            .simulate_new_browser(None, NewBrowserKind::Popup)
            .expect("the extension's popup window");
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            settle(&self.app, cx);
            let state = self.app.store().snapshot();
            if let Some(opened) = state.window_order.iter().find(|w| !before.contains(w)) {
                return opened.clone();
            }
            assert!(
                Instant::now() < deadline,
                "the popup window never reached the store"
            );
        }
    }
}

#[gpui::test]
fn little_ardia_opens_kept_on_top_and_keep_window_on_top_lets_other_windows_overlap_it(
    cx: &mut TestAppContext,
) {
    let desk = Desk::open(cx);
    assert!(
        kept_on_top(desk.handle, cx),
        "Little Ardia opens above the app in front, as it does on the Mac"
    );
    assert!(ardia_ui::sidebar::strip_drag::window_floating(&desk.little));
    assert_eq!(toggle(&desk, cx), Some(false));
    assert!(
        !kept_on_top(desk.handle, cx),
        "turning Keep Window on Top off makes Little Ardia a regular window"
    );
    assert_eq!(toggle(&desk, cx), Some(true));
    assert!(kept_on_top(desk.handle, cx));
}

#[gpui::test]
fn settings_rises_with_a_kept_on_top_little_ardia_and_settles_back_once_it_is_released(
    cx: &mut TestAppContext,
) {
    let desk = Desk::open(cx);
    let settings = desk.open_settings(cx);
    assert!(
        kept_on_top(settings, cx),
        "Settings opened while Little Ardia is kept on top must not open behind it"
    );
    assert_eq!(toggle(&desk, cx), Some(false));
    assert!(
        !kept_on_top(settings, cx),
        "Settings settles back to a regular window with Little Ardia"
    );
    assert_eq!(toggle(&desk, cx), Some(true));
    assert!(kept_on_top(settings, cx));
    cx.update(|cx| {
        settings
            .update(cx, |_, window, _| window.remove_window())
            .expect("Settings is open");
    });
}

#[gpui::test]
fn an_extension_popup_from_little_ardia_opens_as_its_dialog_in_front_of_it(
    cx: &mut TestAppContext,
) {
    let desk = Desk::open(cx);
    assert!(
        !desk.app.opens_as_child_popup(&desk.little),
        "a Little Ardia the person opened is a regular window of its own"
    );
    let popup = desk.engine_popup(cx);
    let state = desk.app.store().snapshot();
    assert_eq!(
        state.window(popup.as_str()).map(|w| w.kind),
        Some(WindowKind::LittleArdia)
    );
    assert!(
        desk.app.opens_as_child_popup(&popup),
        "a window an extension opens, like a password manager's unlock dialog, is a child popup"
    );
    assert_eq!(
        ardia_ui::window::little_ardia_kind_on(
            Platform::Linux,
            false,
            desk.app.opens_as_child_popup(&popup)
        ),
        gpui::WindowKind::Floating,
        "on X11 the popup is a transient dialog of the focused Little Ardia, so the window manager stacks it in front"
    );
    assert_eq!(
        ardia_ui::window::little_ardia_kind_on(
            Platform::Linux,
            false,
            desk.app.opens_as_child_popup(&desk.little)
        ),
        gpui::WindowKind::Normal,
        "Little Ardia itself is a regular X11 window that Keep Window on Top pins"
    );
    let popup_handle = open_little(&desk.app, &popup, cx);
    assert!(
        kept_on_top(popup_handle, cx),
        "the popup joins Little Ardia's kept-on-top layer instead of opening under it"
    );
}
