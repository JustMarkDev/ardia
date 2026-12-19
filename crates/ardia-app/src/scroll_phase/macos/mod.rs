use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::OnceLock;

use block2::RcBlock;
use objc2::rc::{Retained, Weak as ObjcWeak};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send, sel};
use objc2_app_kit::{NSEvent, NSEventType, NSView};
use objc2_core_foundation::CGPoint;
use objc2_foundation::{NSPoint, NSRect, NSString};

use crate::page_swipe::phase_of;
use crate::scroll_phase::{
    ActiveScroll, PhaseAction, ScrollEventKind, ScrollPhaseGuard, classify_phases,
};

mod events;

use events::{build_cancel_scroll_cgevent, build_teardown_scroll_cgevent};

struct TrackedView {
    id: ActiveScroll,
    view: ObjcWeak<AnyObject>,
    location: Cell<NSPoint>,
}

#[derive(Default)]
struct State {
    guard: ScrollPhaseGuard,
    active: Option<Rc<TrackedView>>,
    latched: Option<Rc<TrackedView>>,
    cooldown: Option<Rc<TrackedView>>,
    monitor: Option<Retained<AnyObject>>,
    sending_cancel: Cell<bool>,
}

impl State {
    fn sync_slots(&mut self, candidates: &[&Option<Rc<TrackedView>>], now: f64) {
        self.active = self
            .guard
            .active()
            .and_then(|id| find_tracked(id, candidates));
        self.latched = self
            .guard
            .latched()
            .and_then(|id| find_tracked(id, candidates));
        self.cooldown = self
            .guard
            .cooldown_target(now)
            .and_then(|id| find_tracked(id, candidates));
    }
}

fn find_tracked(
    id: ActiveScroll,
    candidates: &[&Option<Rc<TrackedView>>],
) -> Option<Rc<TrackedView>> {
    candidates
        .iter()
        .filter_map(|slot| slot.as_ref())
        .find(|tracked| tracked.id == id)
        .cloned()
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

struct CancelDepthGuard;

impl Drop for CancelDepthGuard {
    fn drop(&mut self) {
        STATE.with(|state| {
            state.borrow().sending_cancel.set(false);
        });
    }
}

fn now_secs() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time);
    }
    time.tv_sec as f64 + time.tv_nsec as f64 / 1e9
}

fn primary_screen_height() -> Option<f64> {
    unsafe {
        let screens: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), screens];
        let first: Option<Retained<AnyObject>> = msg_send![&*screens?, firstObject];
        let frame: NSRect = msg_send![&*first?, frame];
        Some(frame.size.height)
    }
}

fn is_main_thread() -> bool {
    unsafe { msg_send![class!(NSThread), isMainThread] }
}

fn window_event_geometry(
    window: &AnyObject,
    location_in_window: NSPoint,
) -> (isize, NSPoint, CGPoint, Option<f64>) {
    let window_number: isize = unsafe { msg_send![window, windowNumber] };
    let screen_point: NSPoint =
        unsafe { msg_send![window, convertPointToScreen: location_in_window] };
    let frame: NSRect = unsafe { msg_send![window, frame] };
    let window_top_left = CGPoint::new(
        location_in_window.x,
        (frame.size.height - location_in_window.y).max(0.0),
    );
    (
        window_number,
        screen_point,
        window_top_left,
        primary_screen_height(),
    )
}

fn deliver_cancel(tracked: Rc<TrackedView>, counts_on_success: &[&'static str]) -> bool {
    if !is_main_thread() {
        return false;
    }
    let Some(view) = tracked.view.load() else {
        return false;
    };
    let window: Option<Retained<AnyObject>> = unsafe { msg_send![&*view, window] };
    let Some(window) = window else {
        ardia_telemetry::counts::count("scroll_phase_cancel_failures");
        return false;
    };
    let short_circuit = sel!(shortCircuitScrollWheelEvent:);
    let responds: Bool = unsafe { msg_send![&*view, respondsToSelector: short_circuit] };
    let (window_number, screen_point, window_top_left, screen_height) =
        window_event_geometry(&window, tracked.location.get());
    crate::platform::scroll_phase_cancel::dispatch_cancel_events(
        responds.as_bool(),
        || build_cancel_scroll_cgevent(window_number, screen_point, window_top_left, screen_height),
        || {
            build_teardown_scroll_cgevent(
                window_number,
                screen_point,
                window_top_left,
                screen_height,
            )
        },
        |cancel_event, teardown_event| {
            let already_sending = STATE.with(|state| state.borrow().sending_cancel.replace(true));
            if already_sending {
                return false;
            }
            let _depth = CancelDepthGuard;
            unsafe {
                let _: () = msg_send![&*view, scrollWheel: &**cancel_event];
                if let Some(teardown_event) = teardown_event {
                    let _: () = msg_send![&*view, shortCircuitScrollWheelEvent: &**teardown_event];
                }
            }
            true
        },
        counts_on_success,
    )
}

fn chromium_page_view_under(
    event: &NSEvent,
) -> Option<(Retained<AnyObject>, Retained<AnyObject>, NSPoint)> {
    let window: Option<Retained<AnyObject>> = unsafe { msg_send![event, window] };
    let window = window?;
    let location = event.locationInWindow();
    unsafe {
        let content: Option<Retained<AnyObject>> = msg_send![&*window, contentView];
        let content = content?;
        let frame: Option<Retained<AnyObject>> = msg_send![&*content, superview];
        let local: NSPoint = match frame {
            Some(frame) => {
                let nothing: *const AnyObject = ptr::null();
                msg_send![&*frame, convertPoint: location, fromView: nothing]
            }
            None => location,
        };
        let mut view: Option<Retained<AnyObject>> = msg_send![&*content, hitTest: local];
        while let Some(current) = view {
            let class = (*current).class().name().to_string_lossy();
            if class.contains("RenderWidgetHostView") {
                return Some((current, window, location));
            }
            let responds: Bool = msg_send![&*current, respondsToSelector: sel!(superview)];
            if !responds.as_bool() {
                return None;
            }
            view = msg_send![&*current, superview];
        }
        None
    }
}

fn handle_event(event: &NSEvent) {
    let sending = STATE.with(|state| state.borrow().sending_cancel.get());
    if sending {
        return;
    }
    let kind = event.r#type();
    let is_mouse_down = matches!(
        kind,
        NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown
    );
    if !is_mouse_down && kind != NSEventType::ScrollWheel {
        return;
    }
    let now = now_secs();
    let event_window: Option<Retained<AnyObject>> = unsafe { msg_send![event, window] };
    let event_window_id = event_window
        .as_deref()
        .map(|window| std::ptr::from_ref(window) as usize as u64);
    if is_mouse_down {
        let pending = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let prev_active = state.active.take();
            let prev_latched = state.latched.take();
            let prev_cooldown = state.cooldown.take();
            let action = state.guard.on_mouse_down(event_window_id, now);
            let candidates = [&prev_active, &prev_cooldown, &prev_latched];
            state.sync_slots(&candidates, now);
            match action {
                PhaseAction::CancelBeforeForward(id) => find_tracked(id, &candidates),
                PhaseAction::Pass => None,
            }
        });
        if let Some(tracked) = pending {
            deliver_cancel(tracked, &[]);
        }
        return;
    }
    let scroll_kind = classify_phases(phase_of(event.phase().0), phase_of(event.momentumPhase().0));
    let needs_lookup = STATE.with(|state| {
        state
            .borrow()
            .guard
            .needs_target_lookup(scroll_kind, event_window_id)
    });
    let found = if needs_lookup {
        chromium_page_view_under(event)
    } else {
        None
    };
    let event_location = event.locationInWindow();
    let found_tracked = found.map(|(view, window, location)| {
        let id = ActiveScroll {
            view: std::ptr::from_ref(&*view) as usize as u64,
            window: std::ptr::from_ref(&*window) as usize as u64,
        };
        Rc::new(TrackedView {
            id,
            view: ObjcWeak::new(&*view),
            location: Cell::new(location),
        })
    });
    let pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let target = found_tracked.as_ref().map(|tracked| tracked.id);
        let prev_active = state.active.take();
        let prev_latched = state.latched.take();
        let prev_cooldown = state.cooldown.take();
        let retouch = matches!(
            scroll_kind,
            ScrollEventKind::MayBegin | ScrollEventKind::Began
        ) && state.guard.active().is_none()
            && state.guard.cooldown_target(now).is_some();
        let action = state
            .guard
            .on_scroll(scroll_kind, target, event_window_id, now);
        let cancel_candidates = [&prev_active, &prev_cooldown, &prev_latched];
        let slot_candidates = [&found_tracked, &prev_active, &prev_latched, &prev_cooldown];
        state.sync_slots(&slot_candidates, now);
        if let Some(active) = &state.active
            && event_window_id == Some(active.id.window)
        {
            active.location.set(event_location);
        }
        match action {
            PhaseAction::CancelBeforeForward(expected) => {
                find_tracked(expected, &cancel_candidates).map(|tracked| (tracked, retouch))
            }
            PhaseAction::Pass => None,
        }
    });
    if let Some((tracked, retouch)) = pending {
        let counts: &[&'static str] = if retouch {
            &["scroll_phase_retouch_cancellations"]
        } else {
            &[]
        };
        deliver_cancel(tracked, counts);
    }
}

fn cancel_active() {
    let sending = STATE.with(|state| state.borrow().sending_cancel.get());
    if sending {
        return;
    }
    let now = now_secs();
    let pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let prev_active = state.active.take();
        let prev_latched = state.latched.take();
        let prev_cooldown = state.cooldown.take();
        let action = state.guard.on_cancel_active(now);
        let candidates = [&prev_active, &prev_cooldown, &prev_latched];
        state.sync_slots(&candidates, now);
        match action {
            PhaseAction::CancelBeforeForward(id) => find_tracked(id, &candidates),
            PhaseAction::Pass => None,
        }
    });
    if let Some(tracked) = pending {
        deliver_cancel(tracked, &[]);
    }
}

fn cancel_window_id(window_id: u64, keep_latch: bool) {
    let sending = STATE.with(|state| state.borrow().sending_cancel.get());
    if sending {
        return;
    }
    let now = now_secs();
    let pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let prev_active = state.active.take();
        let prev_latched = state.latched.take();
        let prev_cooldown = state.cooldown.take();
        let action = state.guard.on_cancel_window(window_id, keep_latch, now);
        let candidates = [&prev_active, &prev_cooldown, &prev_latched];
        state.sync_slots(&candidates, now);
        match action {
            PhaseAction::CancelBeforeForward(id) => find_tracked(id, &candidates),
            PhaseAction::Pass => None,
        }
    });
    if let Some(tracked) = pending {
        deliver_cancel(tracked, &[]);
    }
}

pub fn cancel_for_window(window: &AnyObject) {
    cancel_window_id(std::ptr::from_ref(window) as usize as u64, false);
}

pub fn cancel_for_event_window(event: &NSEvent) {
    let window: Option<Retained<AnyObject>> = unsafe { msg_send![event, window] };
    if let Some(window) = window {
        cancel_window_id(std::ptr::from_ref(&*window) as usize as u64, true);
    }
}

fn cancel_for_ancestor_view_object(ancestor_obj: *const AnyObject) {
    let sending = STATE.with(|state| state.borrow().sending_cancel.get());
    if sending {
        return;
    }
    let snapshots = STATE.with(|state| {
        let state = state.borrow();
        [
            state.active.clone(),
            state.cooldown.clone(),
            state.latched.clone(),
        ]
    });
    if snapshots.iter().all(Option::is_none) {
        return;
    }
    let mut matched_views = [None; 3];
    let mut matched_count = 0;
    for tracked in snapshots.iter().flatten() {
        if matched_views[..matched_count].contains(&Some(tracked.id.view)) {
            continue;
        }
        let Some(view) = tracked.view.load() else {
            continue;
        };
        let inside: Bool = unsafe { msg_send![&*view, isDescendantOf: ancestor_obj] };
        if inside.as_bool() {
            matched_views[matched_count] = Some(tracked.id.view);
            matched_count += 1;
        }
    }
    if matched_count == 0 {
        return;
    }
    let now = now_secs();
    let pending = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let prev_active = state.active.take();
        let prev_latched = state.latched.take();
        let prev_cooldown = state.cooldown.take();
        let candidates = [&prev_active, &prev_cooldown, &prev_latched];
        let mut to_cancel = None;
        for view_id in matched_views[..matched_count].iter().flatten() {
            if let PhaseAction::CancelBeforeForward(id) = state.guard.on_cancel_view(*view_id, now)
            {
                to_cancel = find_tracked(id, &candidates);
            }
        }
        state.sync_slots(&candidates, now);
        to_cancel
    });
    if let Some(tracked) = pending {
        deliver_cancel(tracked, &[]);
    }
}

fn cancel_for_ancestor_view(ancestor: &NSView) {
    if !is_main_thread() {
        return;
    }
    cancel_for_ancestor_view_object(std::ptr::from_ref(ancestor).cast());
}

pub(crate) unsafe fn cancel_for_ancestor_view_ptr(ancestor: *const c_void) {
    if ancestor.is_null() || !is_main_thread() {
        return;
    }
    let ancestor_obj = ancestor.cast::<AnyObject>();
    let is_view: Bool = unsafe { msg_send![ancestor_obj, isKindOfClass: class!(NSView)] };
    if !is_view.as_bool() {
        return;
    }
    cancel_for_ancestor_view_object(ancestor_obj);
}

fn on_native_view_hiding(view: &NSView) {
    cancel_for_ancestor_view(view);
}

fn observe_notification(name: &str, block: RcBlock<dyn Fn(*mut AnyObject)>) {
    let center: *mut AnyObject = unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
    observe_notification_in(center, name, block);
}

fn observe_workspace_notification(name: &str, block: RcBlock<dyn Fn(*mut AnyObject)>) {
    let center: *mut AnyObject = unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        msg_send![workspace, notificationCenter]
    };
    observe_notification_in(center, name, block);
}

fn observe_notification_in(
    center: *mut AnyObject,
    name: &str,
    block: RcBlock<dyn Fn(*mut AnyObject)>,
) {
    if center.is_null() {
        return;
    }
    unsafe {
        let queue: *mut AnyObject = msg_send![class!(NSOperationQueue), mainQueue];
        let name = NSString::from_str(name);
        let nothing: *mut AnyObject = ptr::null_mut();
        let _: *mut AnyObject = msg_send![
            center,
            addObserverForName: &*name,
            object: nothing,
            queue: queue,
            usingBlock: &*block
        ];
    }
}

pub fn install() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    if INSTALLED.set(()).is_err() {
        return;
    }
    gpui_macos::observe_native_view_hiding(Some(on_native_view_hiding));

    let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        handle_event(unsafe { event.as_ref() });
        event.as_ptr()
    });
    let mask: u64 = (1 << NSEventType::ScrollWheel.0)
        | (1 << NSEventType::LeftMouseDown.0)
        | (1 << NSEventType::RightMouseDown.0)
        | (1 << NSEventType::OtherMouseDown.0);
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    };
    STATE.with(|state| {
        state.borrow_mut().monitor = monitor;
    });

    for name in [
        "NSApplicationDidResignActiveNotification",
        "NSApplicationDidHideNotification",
    ] {
        observe_notification(name, RcBlock::new(|_note: *mut AnyObject| cancel_active()));
    }
    observe_workspace_notification(
        "NSWorkspaceWillSleepNotification",
        RcBlock::new(|_note: *mut AnyObject| cancel_active()),
    );
    for name in [
        "NSWindowDidResignKeyNotification",
        "NSWindowWillCloseNotification",
        "NSWindowDidMiniaturizeNotification",
    ] {
        observe_notification(
            name,
            RcBlock::new(|note: *mut AnyObject| {
                if note.is_null() {
                    return;
                }
                let window: *mut AnyObject = unsafe { msg_send![note, object] };
                if !window.is_null() {
                    cancel_window_id(window as usize as u64, false);
                }
            }),
        );
    }
}
