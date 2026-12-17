use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ardia_state::WindowId;

use crate::coordinator::AppCoordinator;
pub use crate::host_window::KeyWindowOcclusion as KeyWindow;

pub const SETTLE: Duration = Duration::from_millis(1500);

static FOCUSES: AtomicU64 = AtomicU64::new(0);

impl AppCoordinator {
    pub(crate) fn check_occlusion_after_focus(&self, window: Option<&WindowId>) {
        if window.is_none() {
            return;
        }
        let focus = FOCUSES.fetch_add(1, Ordering::Relaxed) + 1;
        self.later_under(
            "ardia-occlusion-check",
            crate::counted::token(),
            SETTLE,
            move |me| {
                if FOCUSES.load(Ordering::Relaxed) == focus {
                    me.count_focused_window_occlusion(crate::host_window::key_window_occlusion());
                }
            },
        );
    }

    fn count_focused_window_occlusion(&self, key: Option<KeyWindow>) {
        let Some(key) = key else {
            return;
        };
        let focused = self.platform_focus_window();
        let state = self.store().snapshot();
        if !focused
            .and_then(|window| state.window(window.as_str()))
            .is_some_and(|window| window.kind.has_tabs())
        {
            return;
        }
        ardia_telemetry::counts::count("focused_window_checks");
        if key.page_occluded && key.shown_on_screen {
            ardia_telemetry::counts::count("focused_window_pages_occluded");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_state::ids::IdGen;

    use super::*;
    use crate::host_window::fake::{DesktopProfile, FakeHostWindowBridge};

    fn app() -> Arc<AppCoordinator> {
        let store = Arc::new(crate::test_fixtures::fresh_store(IdGen::with_launch(
            "occlusion",
        )));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
        app.start();
        app.pump();
        app
    }

    fn settle_and_take(app: &AppCoordinator) -> serde_json::Map<String, serde_json::Value> {
        std::thread::sleep(SETTLE + Duration::from_millis(300));
        app.pump();
        ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
    }

    fn field(counts: &serde_json::Map<String, serde_json::Value>, name: &str) -> u64 {
        counts
            .get(name)
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
    }

    #[test]
    fn a_focused_window_is_checked_once_it_settles_and_an_occluded_page_is_counted() {
        let _started = crate::telemetry::test_client::start(true);
        let app = app();
        let window = app.focused_window().expect("a window");
        let bridge = FakeHostWindowBridge::for_profile(DesktopProfile::MacOs);
        bridge.set_key_occlusion(Some(KeyWindow {
            page_occluded: true,
            shown_on_screen: true,
        }));
        let _bridge = crate::host_window::install_test_bridge(bridge);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        app.follow_platform_focus(Some(&window));
        app.pump();
        assert_eq!(
            field(
                &ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref()),
                "focused_window_checks"
            ),
            0,
            "nothing is checked before the focus settles"
        );
        let counts = settle_and_take(&app);
        assert_eq!(field(&counts, "focused_window_checks"), 1, "{counts:?}");
        assert_eq!(field(&counts, "focused_window_pages_occluded"), 1);
    }

    #[test]
    fn a_page_occluded_while_its_window_is_hidden_is_only_a_check() {
        let _started = crate::telemetry::test_client::start(true);
        let app = app();
        let window = app.focused_window().expect("a window");
        let bridge = FakeHostWindowBridge::for_profile(DesktopProfile::MacOs);
        bridge.set_key_occlusion(Some(KeyWindow {
            page_occluded: true,
            shown_on_screen: false,
        }));
        let _bridge = crate::host_window::install_test_bridge(bridge);
        app.follow_platform_focus(Some(&window));
        let counts = settle_and_take(&app);
        assert_eq!(field(&counts, "focused_window_checks"), 1, "{counts:?}");
        assert_eq!(field(&counts, "focused_window_pages_occluded"), 0);
    }

    #[test]
    fn focus_moving_again_before_it_settles_checks_only_the_last_window() {
        let _started = crate::telemetry::test_client::start(true);
        let app = app();
        let first = app.focused_window().expect("a window");
        let second = app
            .dispatch_action(ardia_state::Action::OpenWindow {
                kind: ardia_state::windows::WindowKind::Main,
                profile: None,
                url: None,
                frame: None,
            })
            .ok()
            .and_then(|outcome| outcome.window)
            .expect("a second window");
        app.pump();
        let bridge = FakeHostWindowBridge::for_profile(DesktopProfile::MacOs);
        bridge.set_key_occlusion(Some(KeyWindow {
            page_occluded: false,
            shown_on_screen: true,
        }));
        let _bridge = crate::host_window::install_test_bridge(bridge);
        app.follow_platform_focus(Some(&first));
        app.follow_platform_focus(Some(&second));
        let counts = settle_and_take(&app);
        assert_eq!(field(&counts, "focused_window_checks"), 1, "{counts:?}");
        assert_eq!(field(&counts, "focused_window_pages_occluded"), 0);
    }
}
