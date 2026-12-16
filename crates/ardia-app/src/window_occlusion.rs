use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ardia_state::WindowId;

use crate::coordinator::AppCoordinator;

pub const SETTLE: Duration = Duration::from_millis(1500);

static FOCUSES: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyWindow {
    pub page_occluded: bool,
    pub shown_on_screen: bool,
}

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
                    me.count_focused_window_occlusion(key_window());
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
thread_local! {
    static KEY_WINDOW: std::cell::Cell<Option<KeyWindow>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn key_window() -> Option<KeyWindow> {
    KEY_WINDOW.with(std::cell::Cell::get)
}

#[cfg(all(not(test), target_os = "macos"))]
fn key_window() -> Option<KeyWindow> {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    use objc2_foundation::MainThreadMarker;

    const OCCLUSION_VISIBLE: usize = 1 << 1;
    MainThreadMarker::new()?;
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        if app.is_null() {
            return None;
        }
        let key: *mut AnyObject = msg_send![app, keyWindow];
        if key.is_null() {
            return None;
        }
        let visible: Bool = msg_send![key, isVisible];
        if !visible.as_bool() {
            return None;
        }
        let tracked: Bool = msg_send![key, respondsToSelector: objc2::sel!(isOccluded)];
        let page_occluded = tracked.as_bool() && {
            let occluded: Bool = msg_send![key, isOccluded];
            occluded.as_bool()
        };
        let state: usize = msg_send![key, occlusionState];
        Some(KeyWindow {
            page_occluded,
            shown_on_screen: state & OCCLUSION_VISIBLE != 0,
        })
    }
}

#[cfg(all(not(test), not(target_os = "macos")))]
fn key_window() -> Option<KeyWindow> {
    None
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ardia_engine::{BrowserEngine, MockBrowserEngine};

    use ardia_state::ids::IdGen;

    use super::*;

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
        KEY_WINDOW.with(|key| {
            key.set(Some(KeyWindow {
                page_occluded: true,
                shown_on_screen: true,
            }))
        });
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
        KEY_WINDOW.with(|key| key.set(None));
    }

    #[test]
    fn a_page_occluded_while_its_window_is_hidden_is_only_a_check() {
        let _started = crate::telemetry::test_client::start(true);
        let app = app();
        let window = app.focused_window().expect("a window");
        KEY_WINDOW.with(|key| {
            key.set(Some(KeyWindow {
                page_occluded: true,
                shown_on_screen: false,
            }))
        });
        app.follow_platform_focus(Some(&window));
        let counts = settle_and_take(&app);
        assert_eq!(field(&counts, "focused_window_checks"), 1, "{counts:?}");
        assert_eq!(field(&counts, "focused_window_pages_occluded"), 0);
        KEY_WINDOW.with(|key| key.set(None));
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
        KEY_WINDOW.with(|key| {
            key.set(Some(KeyWindow {
                page_occluded: false,
                shown_on_screen: true,
            }))
        });
        app.follow_platform_focus(Some(&first));
        app.follow_platform_focus(Some(&second));
        let counts = settle_and_take(&app);
        assert_eq!(field(&counts, "focused_window_checks"), 1, "{counts:?}");
        assert_eq!(field(&counts, "focused_window_pages_occluded"), 0);
        KEY_WINDOW.with(|key| key.set(None));
    }
}
