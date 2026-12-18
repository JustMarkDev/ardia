use ardia_state::WindowId;
use gpui::{AnyWindowHandle, App};

use crate::coordinator::{AppCoordinator, Presentation};

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "stub.rs")]
mod platform;

use platform::{flush_ca_transaction, order_window_inactive};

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

#[cfg(test)]
mod tests {
    use super::*;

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

        let store = Arc::new(crate::test_fixtures::fresh_store(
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
