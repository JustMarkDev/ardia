use ardia_state::WindowId;
use gpui::{AnyWindowHandle, App};

use crate::coordinator::{AppCoordinator, Presentation};

impl AppCoordinator {
    pub(crate) fn window_presentation(&self, window: &WindowId) -> Presentation {
        let focused = self.store().snapshot().focus_order.first() == Some(window);
        if focused && !self.config().background {
            Presentation::Activate
        } else {
            Presentation::ShowInactive
        }
    }

    pub(crate) fn show_window_inactive(&self, window: &WindowId) {
        if let (Some(engine_window), Some(engine)) = (self.engine_window(window), self.engine()) {
            match engine.show_inactive(engine_window) {
                Ok(()) => flush_ca_transaction(),
                Err(problem) => log::warn!("{window} didn't come on screen: {problem}"),
            }
        }
    }
}

pub(crate) fn present_browser(
    coordinator: &AppCoordinator,
    window: &WindowId,
    handle: AnyWindowHandle,
    presented_browser: bool,
    opening: Option<&crate::little_handoff::Opening>,
    cx: &mut App,
) {
    present_browser_with(
        coordinator,
        window,
        handle,
        presented_browser,
        opening,
        |native_window| {
            crate::window_frames::utility_native(native_window).is_some_and(order_window_inactive)
        },
        cx,
    );
}

fn present_browser_with(
    coordinator: &AppCoordinator,
    window: &WindowId,
    handle: AnyWindowHandle,
    presented_browser: bool,
    opening: Option<&crate::little_handoff::Opening>,
    order_inactive: impl FnOnce(&mut gpui::Window) -> bool,
    cx: &mut App,
) {
    if coordinator.window_presentation(window) == Presentation::ShowInactive {
        let ordered = presented_browser
            && handle
                .update(cx, |_, native_window, _| order_inactive(native_window))
                .unwrap_or(false);
        if !ordered {
            coordinator.show_window_inactive(window);
        }
        return;
    }
    let _ = handle.update(cx, |_, window, _| window.activate_window());
    if presented_browser {
        flush_ca_transaction();
    }
    if let Some(opening) = opening.filter(|o| o.from_link || o.summoned) {
        crate::link_activation::little_opened(coordinator, window, opening.summoned);
    }
}

#[cfg(target_os = "macos")]
fn order_window_inactive(native: ardia_engine::NativeWindowHandle) -> bool {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    let window = native.0.cast::<AnyObject>();
    if window.is_null() {
        return false;
    }
    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let key: *mut AnyObject = if app.is_null() {
        std::ptr::null_mut()
    } else {
        unsafe { msg_send![app, keyWindow] }
    };
    let ordered = order_window_inactive_with(window, key);
    if ordered {
        flush_ca_transaction();
    }
    ordered
}

#[cfg(target_os = "macos")]
fn order_window_inactive_with(
    window: *mut objc2::runtime::AnyObject,
    key: *mut objc2::runtime::AnyObject,
) -> bool {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    if window.is_null() {
        return false;
    }
    unsafe {
        let visible: bool = msg_send![window, isVisible];
        if visible {
            return true;
        }
        if !key.is_null() && key != window {
            let key_number: isize = msg_send![key, windowNumber];
            if key_number > 0 {
                let _: () = msg_send![window, orderWindow: -1isize, relativeTo: key_number];
                return true;
            }
        }
        let _: () = msg_send![window, orderFront: std::ptr::null_mut::<AnyObject>()];
    }
    true
}

#[cfg(not(target_os = "macos"))]
fn order_window_inactive(_native: ardia_engine::NativeWindowHandle) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn flush_ca_transaction() {
    use objc2::{class, msg_send};
    unsafe {
        let _: () = msg_send![class!(CATransaction), flush];
    }
}

#[cfg(not(target_os = "macos"))]
fn flush_ca_transaction() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn order_window_inactive_orders_front_or_below_key_without_reordering_visible() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{AnyThread, DefinedClass, define_class, msg_send};
        use std::cell::Cell;

        struct Calls {
            visible: Cell<bool>,
            number: isize,
            order_front: Cell<u32>,
            order_below: Cell<Option<(isize, isize)>>,
        }

        define_class!(
            #[unsafe(super(NSObject))]
            #[ivars = Calls]
            struct WindowProbe;

            impl WindowProbe {
                #[unsafe(method(isVisible))]
                fn is_visible(&self) -> bool {
                    self.ivars().visible.get()
                }

                #[unsafe(method(windowNumber))]
                fn window_number(&self) -> isize {
                    self.ivars().number
                }

                #[unsafe(method(orderFront:))]
                fn order_front(&self, _sender: *const AnyObject) {
                    self.ivars()
                        .order_front
                        .set(self.ivars().order_front.get() + 1);
                    self.ivars().visible.set(true);
                }

                #[unsafe(method(orderWindow:relativeTo:))]
                fn order_window(&self, mode: isize, relative_to: isize) {
                    self.ivars().order_below.set(Some((mode, relative_to)));
                    self.ivars().visible.set(true);
                }
            }
        );

        let make = |visible: bool, number: isize| -> Retained<WindowProbe> {
            let alloc = WindowProbe::alloc().set_ivars(Calls {
                visible: Cell::new(visible),
                number,
                order_front: Cell::new(0),
                order_below: Cell::new(None),
            });
            unsafe { msg_send![super(alloc), init] }
        };

        assert!(!order_window_inactive_with(
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ));

        let no_key = make(false, 10);
        assert!(order_window_inactive_with(
            Retained::as_ptr(&no_key).cast_mut().cast(),
            std::ptr::null_mut(),
        ));
        assert_eq!(no_key.ivars().order_front.get(), 1);
        assert_eq!(no_key.ivars().order_below.get(), None);

        assert!(order_window_inactive_with(
            Retained::as_ptr(&no_key).cast_mut().cast(),
            std::ptr::null_mut(),
        ));
        assert_eq!(no_key.ivars().order_front.get(), 1);

        let behind = make(false, 11);
        let key = make(true, 42);
        assert!(order_window_inactive_with(
            Retained::as_ptr(&behind).cast_mut().cast(),
            Retained::as_ptr(&key).cast_mut().cast(),
        ));
        assert_eq!(behind.ivars().order_front.get(), 0);
        assert_eq!(behind.ivars().order_below.get(), Some((-1, 42)));
    }

    #[gpui::test]
    fn subsequent_inactive_windows_order_natively_while_launch_window_uses_engine(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};

        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, MockBrowserEngine, WindowCommand};

        struct Blank;
        impl gpui::Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
            }
        }

        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(
                    ardia_state::persistence::session::LoadOptions::default(),
                ),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("w9301-present"),
        ));
        let mock = Arc::new(MockBrowserEngine::started());
        let engine: Arc<dyn BrowserEngine> = mock.clone();
        let config = crate::CoordinatorConfig {
            background: true,
            ..crate::CoordinatorConfig::default()
        };
        let app = crate::AppCoordinator::new(store, engine, config);
        app.start();
        app.dispatch_action(ardia_state::actions::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("opened");
        app.pump();
        let windows = app.store().snapshot().window_order.clone();
        assert_eq!(windows.len(), 2);
        let first = &windows[0];
        let second = &windows[1];
        let engine_first = app.engine_window(first).expect("first engine window");
        let engine_second = app.engine_window(second).expect("second engine window");

        let handle_first: AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let handle_second: AnyWindowHandle = cx.add_window(|_, _| Blank).into();
        let native_orders = Arc::new(AtomicU32::new(0));
        mock.take_calls();

        cx.update(|cx| {
            let calls = Arc::clone(&native_orders);
            present_browser_with(
                &app,
                first,
                handle_first,
                false,
                None,
                move |_| {
                    calls.fetch_add(1, Ordering::AcqRel);
                    true
                },
                cx,
            );
        });
        assert_eq!(native_orders.load(Ordering::Acquire), 0);
        assert_eq!(
            mock.take_calls(),
            vec![MockCall::Window(engine_first, WindowCommand::ShowInactive)]
        );

        cx.update(|cx| {
            let calls = Arc::clone(&native_orders);
            present_browser_with(
                &app,
                second,
                handle_second,
                true,
                None,
                move |_| {
                    calls.fetch_add(1, Ordering::AcqRel);
                    true
                },
                cx,
            );
        });
        assert_eq!(native_orders.load(Ordering::Acquire), 1);
        assert!(mock.take_calls().is_empty());

        cx.update(|cx| {
            present_browser_with(&app, second, handle_second, true, None, |_| false, cx);
        });
        assert_eq!(
            mock.take_calls(),
            vec![MockCall::Window(engine_second, WindowCommand::ShowInactive)]
        );
    }
}
