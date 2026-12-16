use std::sync::{Arc, Weak};

#[cfg(any(test, target_os = "macos"))]
use ardia_ui::host_data::HostTopics;

use crate::control_scope::PerScope;
use crate::coordinator::AppCoordinator;

#[derive(Default)]
struct TrackingState {
    open_roots: Vec<usize>,
    coordinators: Vec<Weak<AppCoordinator>>,
}

static TRACKING: PerScope<TrackingState> = PerScope::new();

pub fn install(coordinator: &Arc<AppCoordinator>) {
    let weak = Arc::downgrade(coordinator);
    TRACKING.with(|state| {
        state.coordinators.retain(|entry| entry.strong_count() > 0);
        if !state
            .coordinators
            .iter()
            .any(|entry| Weak::ptr_eq(entry, &weak))
        {
            state.coordinators.push(weak);
        }
    });
    observe();
}

pub fn is_tracking() -> bool {
    TRACKING.with(|state| !state.open_roots.is_empty())
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn note_begin(root: usize) {
    TRACKING.with(|state| state.open_roots.push(root));
}

#[cfg(any(test, target_os = "macos"))]
pub(crate) fn note_end(root: usize) -> bool {
    let (ended, coordinators) = TRACKING.with(|state| {
        let Some(matched) = state.open_roots.iter().rposition(|open| *open == root) else {
            return (false, Vec::new());
        };
        state.open_roots.remove(matched);
        let ended = state.open_roots.is_empty();
        let coordinators = if ended {
            state.coordinators.retain(|entry| entry.strong_count() > 0);
            state
                .coordinators
                .iter()
                .filter_map(Weak::upgrade)
                .collect()
        } else {
            Vec::new()
        };
        (ended, coordinators)
    });
    if ended {
        for coordinator in coordinators {
            coordinator.signal.emit(HostTopics::MENU_CLOSED);
            coordinator.wake();
        }
    }
    ended
}

#[cfg(target_os = "macos")]
pub fn switcher_keys_held(binding: ardia_state::shortcuts::Modifiers) -> bool {
    use objc2_app_kit::{NSEvent, NSEventModifierFlags};
    let flags = NSEvent::modifierFlags_class();
    ardia_ui::sidebar::tab_switcher::keys_held(
        binding,
        flags.contains(NSEventModifierFlags::Control),
        flags.contains(NSEventModifierFlags::Command),
        flags.contains(NSEventModifierFlags::Option),
    )
}

#[cfg(not(target_os = "macos"))]
pub fn switcher_keys_held(_binding: ardia_state::shortcuts::Modifiers) -> bool {
    true
}

#[cfg(target_os = "macos")]
fn observe() {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        for (notification, began) in [
            ("NSMenuDidBeginTrackingNotification", true),
            ("NSMenuDidEndTrackingNotification", false),
        ] {
            let block = RcBlock::new(move |notification: NonNull<AnyObject>| {
                let root: *const AnyObject = msg_send![notification.as_ref(), object];
                if began {
                    note_begin(root as usize);
                } else {
                    note_end(root as usize);
                }
            });
            crate::note_center::observe_forever(
                crate::note_center::Center::App,
                notification,
                crate::note_center::Queue::Posting,
                &block,
            );
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn observe() {}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ardia_engine::{BrowserEngine, MockBrowserEngine};
    use ardia_ui::host_data::HostTopics;

    use super::*;
    use crate::control_scope::ControlScope;

    fn test_coordinator() -> Arc<AppCoordinator> {
        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("menu-tracking-test"),
        ));
        let engine: Arc<dyn BrowserEngine> = Arc::new(MockBrowserEngine::started());
        AppCoordinator::new(store, engine, crate::CoordinatorConfig::default())
    }

    #[test]
    fn menu_tracking_pairs_each_end_with_its_own_root() {
        let _scope = ControlScope::isolated();
        let coordinator = test_coordinator();
        let (wakes, closed, _subscription) = observe_closes(&coordinator);
        install(&coordinator);
        install(&coordinator);
        let bar = 0x1000;
        let popup = 0x2000;
        let stranger = 0x3000;

        assert!(!is_tracking());
        assert!(
            !note_end(bar),
            "an unmatched end must not report a menu close"
        );
        assert!(!is_tracking());

        note_begin(bar);
        assert!(is_tracking());
        assert!(
            !note_end(stranger),
            "an end from a menu that never began must not release the open menu"
        );
        assert!(is_tracking());

        note_begin(popup);
        assert!(
            !note_end(popup),
            "closing an inner root must keep tracking active"
        );
        assert!(is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 0);
        assert_eq!(wakes.load(Ordering::Acquire), 0);

        assert!(
            note_end(bar),
            "closing the last open root must finish tracking"
        );
        assert!(!is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 1);
        assert_eq!(wakes.load(Ordering::Acquire), 1);

        assert!(
            !note_end(bar),
            "a repeated end must not report a second close"
        );
        assert_eq!(closed.load(Ordering::Acquire), 1);
        assert_eq!(wakes.load(Ordering::Acquire), 1);

        note_begin(bar);
        assert!(is_tracking(), "stray ends must not swallow the next begin");
        assert!(note_end(bar));
        assert!(!is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 2);
        assert_eq!(wakes.load(Ordering::Acquire), 2);

        note_begin(bar);
        note_begin(popup);
        assert!(
            !note_end(bar),
            "closing the first root while a later root is open must keep tracking"
        );
        assert!(is_tracking());
        assert!(
            !note_end(bar),
            "a second end for an already closed root must not release a different root"
        );
        assert!(is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 2);
        assert_eq!(wakes.load(Ordering::Acquire), 2);
        assert!(
            note_end(popup),
            "the last open root's end must finish tracking"
        );
        assert!(!is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 3);
        assert_eq!(wakes.load(Ordering::Acquire), 3);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn notification_center_begin_and_end_drive_tracking_synchronously() {
        use objc2::rc::Retained;
        use objc2::runtime::{AnyObject, NSObject};
        use objc2::{class, msg_send};
        use objc2_foundation::NSString;

        let _scope = ControlScope::isolated();
        let coordinator = test_coordinator();
        let (wakes, closed, _subscription) = observe_closes(&coordinator);
        install(&coordinator);

        let bar = NSObject::new();
        let popup = NSObject::new();
        let stranger = NSObject::new();
        let post = |name: &str, sender: &NSObject| unsafe {
            let center: Retained<AnyObject> =
                msg_send![class!(NSNotificationCenter), defaultCenter];
            let name = NSString::from_str(name);
            let _: () = msg_send![&*center, postNotificationName: &*name, object: sender];
        };

        assert!(!is_tracking());
        post("NSMenuDidEndTrackingNotification", &bar);
        assert!(!is_tracking());

        post("NSMenuDidBeginTrackingNotification", &bar);
        assert!(is_tracking());
        post("NSMenuDidEndTrackingNotification", &stranger);
        assert!(is_tracking());
        post("NSMenuDidBeginTrackingNotification", &popup);
        post("NSMenuDidEndTrackingNotification", &popup);
        assert!(is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 0);
        assert_eq!(wakes.load(Ordering::Acquire), 0);

        post("NSMenuDidEndTrackingNotification", &bar);
        assert!(!is_tracking());
        assert_eq!(closed.load(Ordering::Acquire), 1);
        assert_eq!(wakes.load(Ordering::Acquire), 1);
    }

    fn observe_closes(
        coordinator: &Arc<AppCoordinator>,
    ) -> (
        Arc<AtomicUsize>,
        Arc<AtomicUsize>,
        ardia_ui::host_data::HostSubscription,
    ) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicUsize::new(0));
        {
            let wakes = Arc::clone(&wakes);
            coordinator.set_waker(move || {
                wakes.fetch_add(1, Ordering::AcqRel);
            });
        }
        wakes.store(0, Ordering::Release);
        let subscription = {
            let closed = Arc::clone(&closed);
            coordinator
                .signal
                .subscribe(HostTopics::MENU_CLOSED, move |_| {
                    closed.fetch_add(1, Ordering::AcqRel);
                })
        };
        (wakes, closed, subscription)
    }
}
