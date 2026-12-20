mod trail;

pub(crate) use trail::trail_report;
use trail::{close_trail, draw};

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::sync::Weak;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_app_kit::{NSEvent, NSEventType};
use objc2_foundation::NSPoint;

use crate::coordinator::AppCoordinator;
use crate::mouse_gestures::{
    Kind, Point, Release, Site, Tracker, Verdict, coordinator, enabled, tracker,
};

const RIGHT_BUTTON: usize = 1 << 1;

thread_local! {
    static PRESS: RefCell<Option<Retained<NSEvent>>> = const { RefCell::new(None) };
    static PAGE: RefCell<Option<objc2::rc::Weak<AnyObject>>> = const { RefCell::new(None) };
    static WINDOW: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static CLOSING: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    static DRIVING: Cell<bool> = const { Cell::new(false) };
    static GESTURE: Cell<u64> = const { Cell::new(0) };
}

pub fn driving<R>(run: impl FnOnce() -> R) -> R {
    let before = DRIVING.replace(true);
    let out = run();
    DRIVING.set(before);
    out
}

fn me() -> Option<std::sync::Arc<AppCoordinator>> {
    coordinator().get().and_then(Weak::upgrade)
}

pub fn install() {
    let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        if passes(event) {
            event.as_ptr()
        } else {
            std::ptr::null_mut()
        }
    });
    let mask: u64 = (1 << NSEventType::RightMouseDown.0)
        | (1 << NSEventType::RightMouseDragged.0)
        | (1 << NSEventType::RightMouseUp.0);
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    };
    std::mem::forget(monitor);
    std::mem::forget(handler);
    observe_resign_active();
}

fn notification_center() -> Option<Retained<AnyObject>> {
    unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] }
}

fn observe(name: &str, object: Option<&AnyObject>, then: fn()) -> Option<Retained<AnyObject>> {
    let center = notification_center()?;
    let block = RcBlock::new(move |_: NonNull<AnyObject>| then());
    crate::note_center::observe_on(
        &center,
        name,
        object,
        crate::note_center::Queue::Main,
        &block,
    )
}

fn observe_resign_active() {
    std::mem::forget(observe(
        "NSApplicationDidResignActiveNotification",
        None,
        crate::pointer::focus_lost,
    ));
}

fn stop_observing_close() {
    let Some(token) = CLOSING.take() else {
        return;
    };
    if let Some(center) = notification_center() {
        let _: () = unsafe { msg_send![&*center, removeObserver: &*token] };
    }
}

fn passes(event: NonNull<NSEvent>) -> bool {
    let shown = unsafe { event.as_ref() };
    let kind = match shown.r#type() {
        NSEventType::RightMouseDown => Kind::Down,
        NSEventType::RightMouseDragged => Kind::Dragged,
        NSEventType::RightMouseUp => Kind::Up,
        _ => return true,
    };
    let untouched = tracker(|tracker| {
        tracker.lets_through(kind, shown.timestamp())
            || (kind == Kind::Down && !enabled() && !tracker.is_tracking())
    });
    if untouched {
        return true;
    }
    let Some(me) = me() else {
        return true;
    };
    if kind == Kind::Down && me.is_shutting_down() && !tracker(|t| t.is_tracking()) {
        return true;
    }
    match kind {
        Kind::Down => began(&me, event),
        Kind::Dragged => moved(shown),
        Kind::Up => ended(&me, shown),
    }
}

fn point(at: NSPoint) -> Point {
    Point::new(at.x, at.y)
}

fn event_window(event: &NSEvent) -> Option<Retained<AnyObject>> {
    unsafe { msg_send![event, window] }
}

fn screen_point(event: &NSEvent) -> Point {
    let at = event.locationInWindow();
    match event_window(event) {
        Some(window) => point(unsafe { msg_send![&*window, convertPointToScreen: at] }),
        None => point(at),
    }
}

fn hit_view(window: &AnyObject, at: NSPoint) -> *mut AnyObject {
    unsafe {
        let content: *mut AnyObject = msg_send![window, contentView];
        if content.is_null() {
            return std::ptr::null_mut();
        }
        let frame: *mut AnyObject = msg_send![content, superview];
        let root = if frame.is_null() { content } else { frame };
        msg_send![root, hitTest: at]
    }
}

fn within(hit: *mut AnyObject, view: usize) -> bool {
    if hit.is_null() || view == 0 {
        return false;
    }
    if hit as usize == view {
        return true;
    }
    let inside: Bool = unsafe { msg_send![hit, isDescendantOf: view as *mut AnyObject] };
    inside.as_bool()
}

fn site_at(me: &AppCoordinator, window: &AnyObject, at: NSPoint) -> Option<Site> {
    let window_id = me.window_of_native(window as *const AnyObject as usize)?;
    let hit = hit_view(window, at);
    let handle = window as *const AnyObject as *mut std::ffi::c_void;
    let tab = unsafe { ardia_engine::macos::tab_at(handle, at.x, at.y) }
        .and_then(|engine_tab| me.state_tab(engine_tab))
        .or_else(|| crate::webkit::page::page_under_press(Some(window), at))?;
    let views = me.tab_views(&tab)?;
    let page = views.page_view?.as_ptr() as usize;
    if !within(hit, page) {
        return None;
    }
    if views
        .devtools_view
        .is_some_and(|devtools| within(hit, devtools.as_ptr() as usize))
    {
        return None;
    }
    let state = me.store().snapshot();
    crate::mouse_gestures::admits(&state, &window_id, &tab).then_some(Site {
        window: window_id,
        tab,
        page,
    })
}

fn began(me: &AppCoordinator, event: NonNull<NSEvent>) -> bool {
    finish();
    let shown = unsafe { event.as_ref() };
    let window = event_window(shown);
    let at = shown.locationInWindow();
    let clean = crate::mouse_gestures::modifiers_allow(shown.modifierFlags().0 as u64);
    let site = window
        .as_deref()
        .filter(|_| clean && enabled())
        .and_then(|window| site_at(me, window, at));
    let screen = screen_point(shown);
    let driving = DRIVING.get();
    let verdict = tracker(|t| t.press(shown.timestamp(), site, point(at), screen, driving));
    if verdict == Verdict::Pass {
        return true;
    }
    PRESS.set(unsafe { Retained::retain(event.as_ptr()) });
    let page = tracker(|t| t.site().map(|site| site.page));
    PAGE.set(page.map(|page| {
        let page = unsafe { &*(page as *const AnyObject) };
        objc2::rc::Weak::new(page)
    }));
    CLOSING.set(
        window
            .as_deref()
            .and_then(|w| observe("NSWindowWillCloseNotification", Some(w), cancel_on_main)),
    );
    WINDOW.set(window);
    let serial = GESTURE.get().wrapping_add(1);
    GESTURE.set(serial);
    if !DRIVING.get() {
        watch_release(serial);
    }
    false
}

fn moved(event: &NSEvent) -> bool {
    if !enabled() {
        cancel_on_main();
    }
    let screen = screen_point(event);
    let verdict = tracker(|t| t.drag(screen));
    match verdict {
        Verdict::Pass => true,
        Verdict::Swallow => false,
        Verdict::Draw { points, title } => {
            draw(&points, title);
            false
        }
    }
}

fn page_alive(site: &Site) -> bool {
    PAGE.with_borrow(|page| {
        page.as_ref()
            .and_then(objc2::rc::Weak::load)
            .is_some_and(|alive| Retained::as_ptr(&alive) as usize == site.page)
    })
}

fn still_there(me: &AppCoordinator, window: Option<&AnyObject>, site: &Site, at: Point) -> bool {
    let Some(window) = window else {
        return false;
    };
    let visible: Bool = unsafe { msg_send![window, isVisible] };
    visible.as_bool()
        && page_alive(site)
        && site_at(me, window, NSPoint::new(at.x, at.y)).as_ref() == Some(site)
}

fn ended(me: &AppCoordinator, event: &NSEvent) -> bool {
    let window = WINDOW.take();
    let press = PRESS.take();
    let screen = screen_point(event);
    let serial = GESTURE.get();
    let pressed = tracker(|t| t.pressed());
    let there = pressed
        .as_ref()
        .is_some_and(|(site, at)| still_there(me, window.as_deref(), site, *at));
    if GESTURE.get() != serial {
        return false;
    }
    let live = enabled() && !me.is_shutting_down();
    let release = tracker(|t| t.release(event.timestamp(), screen, live, |_, _| there));
    finish();
    match release {
        Release::Pass => true,
        Release::Cancelled | Release::PageGone | Release::Unrecognized => false,
        Release::Replay => {
            replay(press.as_deref(), event);
            false
        }
        Release::Run { site, action } => {
            let ran = me.run_mouse_gesture(&site, action);
            tracker(|t| t.ran(action, ran));
            false
        }
    }
}

fn replay(press: Option<&NSEvent>, release: &NSEvent) {
    let Some(press) = press else {
        return;
    };
    let app: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let Some(app) = app else {
        return;
    };
    unsafe {
        let _: () = msg_send![&*app, postEvent: release, atStart: Bool::YES];
        let _: () = msg_send![&*app, postEvent: press, atStart: Bool::YES];
    }
}

pub fn cancel() {
    if objc2::MainThreadMarker::new().is_some() {
        cancel_on_main();
    } else {
        tracker(Tracker::cancel);
    }
}

pub fn shut_down() {
    if objc2::MainThreadMarker::new().is_some() {
        shut_down_on_main();
    } else {
        tracker(Tracker::clear);
        crate::counted::main_queue::later_under(
            crate::counted::token(),
            Duration::ZERO,
            shut_down_on_main,
        );
    }
}

fn cancel_on_main() {
    if tracker(Tracker::cancel) {
        close_trail();
    }
}

fn shut_down_on_main() {
    tracker(Tracker::clear);
    GESTURE.set(GESTURE.get().wrapping_add(1));
    finish();
}

fn finish() {
    WINDOW.set(None);
    PRESS.set(None);
    PAGE.set(None);
    stop_observing_close();
    close_trail();
}

fn uptime() -> f64 {
    let info: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSProcessInfo), processInfo] };
    info.map_or(0.0, |info| unsafe { msg_send![&*info, systemUptime] })
}

fn right_button_down() -> bool {
    let pressed: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    pressed & RIGHT_BUTTON != 0
}

fn watch_release(serial: u64) {
    let delay = Duration::from_secs_f64(crate::mouse_gestures::RELEASE_WATCH_SECONDS);
    crate::counted::main_queue::later_on_main(crate::counted::token(), delay, move || {
        if GESTURE.get() != serial {
            return;
        }
        let now = uptime();
        let held = right_button_down();
        let (abandoned, tracking) = tracker(|tracker| {
            let abandoned = tracker.watch(now, held);
            (abandoned, tracker.is_tracking())
        });
        if abandoned || !tracking {
            finish();
        } else {
            watch_release(serial);
        }
    });
}
