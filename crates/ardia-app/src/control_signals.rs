use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use serde_json::json;

use crate::control_scope::{ControlScope, PerScope};
use crate::coordinator::AppCoordinator;

const UNKNOWN: u8 = 0;
const ACTIVE: u8 = 1;
const INACTIVE: u8 = 2;

static APP_ACTIVE: AtomicU8 = AtomicU8::new(UNKNOWN);
static ASLEEP: AtomicBool = AtomicBool::new(false);
static WAKE_HOOKS: PerScope<Vec<Weak<AppCoordinator>>> = PerScope::new();

impl AppCoordinator {
    pub fn on_system_wake(self: &Arc<Self>) {
        if self.is_shutting_down() {
            return;
        }
        if let Some(clean_up) = self.auto_clean_up.get() {
            clean_up.on_system_wake();
        }
        crate::gpu_access::on_system_wake(self);
        let _ = self.ensure_control_socket();
        let scope = self.control_socket_scope();
        self.post(move |coordinator| {
            scope.run(|| {
                coordinator.reconcile_control_status();
                coordinator.wake_user_scripts();
            });
        });
    }
}

pub fn register_wake(coordinator: &Arc<AppCoordinator>) {
    WAKE_HOOKS.with(|hooks| {
        hooks.retain(|weak| weak.strong_count() > 0);
        let target = Arc::downgrade(coordinator);
        if !hooks.iter().any(|existing| existing.ptr_eq(&target)) {
            hooks.push(target);
        }
    });
    start();
}

fn live_in(hooks: &mut Vec<Weak<AppCoordinator>>) -> Vec<Arc<AppCoordinator>> {
    let mut live = Vec::new();
    hooks.retain(|weak| match weak.upgrade() {
        Some(coordinator) => {
            live.push(coordinator);
            true
        }
        None => false,
    });
    live
}

pub fn notify_wake_in_scope() {
    let coordinators = WAKE_HOOKS.with(live_in);
    for coordinator in coordinators {
        coordinator.on_system_wake();
    }
}

fn live_in_every_scope() -> Vec<(ControlScope, Vec<Arc<AppCoordinator>>)> {
    WAKE_HOOKS.each_scoped(|scope, hooks| (scope, live_in(hooks)))
}

pub fn notify_wake_in_every_scope() {
    for (scope, group) in live_in_every_scope() {
        scope.run(|| {
            for coordinator in &group {
                coordinator.on_system_wake();
            }
        });
    }
}

fn check_health_in_every_scope() {
    for (scope, group) in live_in_every_scope() {
        scope.run(|| {
            for coordinator in &group {
                coordinator.check_control_socket_health();
            }
        });
    }
}

pub fn note_app_active(active: bool) {
    let next = if active { ACTIVE } else { INACTIVE };
    let before = APP_ACTIVE.swap(next, Ordering::AcqRel);
    if active {
        check_health_in_every_scope();
    }
    if before == UNKNOWN || before == next {
        return;
    }
    let name = if active {
        "app.activated"
    } else {
        "app.deactivated"
    };
    crate::control_events::emit_in_every_scope(name, json!({}));
}

pub fn note_sleep(asleep: bool) {
    let changed = ASLEEP.swap(asleep, Ordering::AcqRel) != asleep;
    if !asleep {
        notify_wake_in_every_scope();
    }
    if !changed {
        return;
    }
    let name = if asleep {
        "system.sleep"
    } else {
        "system.wake"
    };
    crate::control_events::emit_in_every_scope(name, json!({}));
}

#[derive(Default)]
struct IdleWatch {
    idle: BTreeMap<i64, bool>,
    running: bool,
    generation: u64,
}

static IDLE: Mutex<Option<IdleWatch>> = Mutex::new(None);
static IDLE_CHANGED: Condvar = Condvar::new();

fn with_idle<R>(run: impl FnOnce(&mut IdleWatch) -> R) -> R {
    let mut guard = IDLE.lock();
    run(guard.get_or_insert_with(IdleWatch::default))
}

pub fn idle_now(threshold: i64) -> bool {
    with_idle(|watch| watch.idle.get(&threshold).copied().unwrap_or(false))
}

pub fn changes(idle_seconds: f64, known: &mut BTreeMap<i64, bool>) -> Vec<(i64, bool)> {
    let mut out = Vec::new();
    for (threshold, was) in known.iter_mut() {
        let now = idle_seconds >= *threshold as f64;
        if now != *was {
            *was = now;
            out.push((*threshold, now));
        }
    }
    out
}

pub fn next_check(idle_seconds: f64, known: &BTreeMap<i64, bool>) -> Duration {
    let mut delay = known
        .iter()
        .filter(|(_, idle)| !**idle)
        .map(|(t, _)| *t as f64 - idle_seconds)
        .fold(f64::INFINITY, f64::min);
    if known.values().any(|idle| *idle)
        && let Some(smallest) = known.keys().next()
    {
        delay = delay.min((*smallest as f64 / 4.0).clamp(0.5, 2.0));
    }
    Duration::from_secs_f64(delay.clamp(0.25, 60.0))
}

pub fn watch_user_idle(thresholds: BTreeSet<i64>) {
    let start = with_idle(|watch| {
        watch
            .idle
            .retain(|threshold, _| thresholds.contains(threshold));
        for threshold in &thresholds {
            watch.idle.entry(*threshold).or_insert(false);
        }
        watch.generation += 1;
        IDLE_CHANGED.notify_all();
        if watch.idle.is_empty() || watch.running {
            return false;
        }
        watch.running = true;
        true
    });
    if !start {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("ardia-control-user-idle".into())
        .spawn(|| {
            loop {
                let idle_seconds = platform::seconds_since_input();
                let (fired, wait) = {
                    let mut guard = IDLE.lock();
                    let watch = guard.get_or_insert_with(IdleWatch::default);
                    if watch.idle.is_empty() {
                        watch.running = false;
                        return;
                    }
                    let fired = changes(idle_seconds, &mut watch.idle);
                    (fired, next_check(idle_seconds, &watch.idle))
                };
                for (threshold, idle) in fired {
                    let name = if idle { "user.idle" } else { "user.active" };
                    crate::control_events::emit_in_every_scope(name, json!({ "idle": threshold }));
                }
                let mut guard = IDLE.lock();
                let generation = guard.as_ref().map_or(0, |w| w.generation);
                let _ = IDLE_CHANGED.wait_while_for(
                    &mut guard,
                    |w| w.as_ref().map_or(0, |w| w.generation) == generation,
                    wait,
                );
            }
        });
    if spawned.is_err() {
        with_idle(|watch| watch.running = false);
    }
}

pub fn start() {
    platform::observe();
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ptr::NonNull;
    use std::sync::Once;

    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(source: i32, event_type: u32) -> f64;
    }

    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT: u32 = u32::MAX;

    pub fn seconds_since_input() -> f64 {
        let seconds =
            unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
        if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        }
    }

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSApp: *mut AnyObject;
    }

    fn app_active() -> bool {
        let app = unsafe { NSApp };
        if app.is_null() {
            return false;
        }
        let active: Bool = unsafe { msg_send![app, isActive] };
        active.as_bool()
    }

    fn add_observer(center: &AnyObject, name: &str, run: impl Fn() + 'static) {
        let block = RcBlock::new(move |_: NonNull<AnyObject>| run());
        std::mem::forget(crate::note_center::observe_on(
            center,
            name,
            None,
            crate::note_center::Queue::Main,
            &block,
        ));
    }

    pub fn observe() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            super::note_app_active(app_active());
            let center: Option<Retained<AnyObject>> =
                msg_send![class!(NSNotificationCenter), defaultCenter];
            if let Some(center) = center {
                add_observer(&center, "NSApplicationDidBecomeActiveNotification", || {
                    super::note_app_active(true)
                });
                add_observer(&center, "NSApplicationDidResignActiveNotification", || {
                    super::note_app_active(false)
                });
            }
            let workspace: Option<Retained<AnyObject>> =
                msg_send![class!(NSWorkspace), sharedWorkspace];
            let Some(workspace) = workspace else {
                return;
            };
            let center: Option<Retained<AnyObject>> = msg_send![&*workspace, notificationCenter];
            if let Some(center) = center {
                add_observer(&center, "NSWorkspaceWillSleepNotification", || {
                    super::note_sleep(true)
                });
                add_observer(&center, "NSWorkspaceDidWakeNotification", || {
                    super::note_sleep(false)
                });
            }
        });
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn seconds_since_input() -> f64 {
        0.0
    }

    pub fn observe() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_thresholds_flip_once_each_way() {
        let mut known = BTreeMap::from([(60, false), (300, false)]);
        assert!(changes(10.0, &mut known).is_empty());
        assert_eq!(changes(61.0, &mut known), vec![(60, true)]);
        assert!(changes(62.0, &mut known).is_empty());
        assert_eq!(changes(301.0, &mut known), vec![(300, true)]);
        assert_eq!(changes(0.5, &mut known), vec![(60, false), (300, false)]);
    }

    #[test]
    fn idle_checks_wake_before_the_next_threshold_and_poll_while_idle() {
        let known = BTreeMap::from([(60, false)]);
        assert_eq!(next_check(50.0, &known), Duration::from_secs(10));
        assert_eq!(next_check(0.0, &known), Duration::from_secs(60));
        let idle = BTreeMap::from([(60, true)]);
        assert_eq!(next_check(100.0, &idle), Duration::from_secs(2));
        let past = BTreeMap::from([(60, false)]);
        assert_eq!(next_check(70.0, &past), Duration::from_millis(250));
    }
}
