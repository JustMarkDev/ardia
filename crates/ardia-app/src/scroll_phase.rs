use gpui::ScrollPhase;

pub const POST_END_COOLDOWN_SECS: f64 = 0.2;
pub const MOMENTUM_COOLDOWN_SECS: f64 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollEventKind {
    MayBegin,
    Began,
    Changed,
    Stationary,
    Ended,
    Cancelled,
    Momentum { ended: bool },
    Discrete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveScroll {
    pub view: u64,
    pub window: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CooldownScroll {
    target: ActiveScroll,
    until: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseAction {
    Pass,
    CancelBeforeForward(ActiveScroll),
}

pub fn classify_phases(phase: ScrollPhase, momentum: ScrollPhase) -> ScrollEventKind {
    match phase {
        ScrollPhase::MayBegin => ScrollEventKind::MayBegin,
        ScrollPhase::Began => ScrollEventKind::Began,
        ScrollPhase::Changed => ScrollEventKind::Changed,
        ScrollPhase::Stationary => ScrollEventKind::Stationary,
        ScrollPhase::Ended => ScrollEventKind::Ended,
        ScrollPhase::Cancelled => ScrollEventKind::Cancelled,
        ScrollPhase::None => match momentum {
            ScrollPhase::None => ScrollEventKind::Discrete,
            ScrollPhase::Ended | ScrollPhase::Cancelled => {
                ScrollEventKind::Momentum { ended: true }
            }
            ScrollPhase::MayBegin
            | ScrollPhase::Began
            | ScrollPhase::Changed
            | ScrollPhase::Stationary => ScrollEventKind::Momentum { ended: false },
        },
    }
}

fn matches_window(window: u64, event_window: Option<u64>) -> bool {
    event_window == Some(window)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollPhaseGuard {
    active: Option<ActiveScroll>,
    latched: Option<ActiveScroll>,
    cooldown: Option<CooldownScroll>,
}

impl ScrollPhaseGuard {
    pub fn active(&self) -> Option<ActiveScroll> {
        self.active
    }

    pub fn latched(&self) -> Option<ActiveScroll> {
        self.latched
    }

    pub fn cooldown_target(&self, now: f64) -> Option<ActiveScroll> {
        self.cooldown
            .filter(|cd| now <= cd.until)
            .map(|cd| cd.target)
    }

    fn prune_cooldown(&mut self, now: f64) {
        if self.cooldown.is_some_and(|cd| now > cd.until) {
            self.cooldown = None;
        }
    }

    pub fn needs_target_lookup(&self, kind: ScrollEventKind, event_window: Option<u64>) -> bool {
        match kind {
            ScrollEventKind::Began => true,
            ScrollEventKind::Changed | ScrollEventKind::Stationary => {
                self.active.is_none()
                    && !self
                        .latched
                        .is_some_and(|latched| matches_window(latched.window, event_window))
            }
            ScrollEventKind::MayBegin
            | ScrollEventKind::Ended
            | ScrollEventKind::Cancelled
            | ScrollEventKind::Momentum { .. }
            | ScrollEventKind::Discrete => false,
        }
    }

    pub fn on_scroll(
        &mut self,
        kind: ScrollEventKind,
        target: Option<ActiveScroll>,
        event_window: Option<u64>,
        now: f64,
    ) -> PhaseAction {
        self.prune_cooldown(now);
        match kind {
            ScrollEventKind::MayBegin => {
                if let Some(previous) = self.active.take() {
                    self.latched = None;
                    self.cooldown = None;
                    return PhaseAction::CancelBeforeForward(previous);
                }
                if let Some(cd) = self.cooldown.take() {
                    return PhaseAction::CancelBeforeForward(cd.target);
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Began => {
                let previous_active = self.active.take();
                let previous_cooldown = self.cooldown.take();
                self.active = target;
                self.latched = target;
                if let Some(previous) = previous_active {
                    return PhaseAction::CancelBeforeForward(previous);
                }
                if let Some(cd) = previous_cooldown {
                    return PhaseAction::CancelBeforeForward(cd.target);
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Changed | ScrollEventKind::Stationary => {
                if self.active.is_none() {
                    if let Some(latched) = self
                        .latched
                        .filter(|latched| matches_window(latched.window, event_window))
                    {
                        self.active = Some(latched);
                        self.cooldown = None;
                    } else if let Some(target) = target {
                        let previous_cooldown = self.cooldown.take();
                        self.active = Some(target);
                        self.latched = Some(target);
                        if let Some(cd) = previous_cooldown
                            && target != cd.target
                        {
                            return PhaseAction::CancelBeforeForward(cd.target);
                        }
                    }
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Ended => {
                if self
                    .active
                    .is_some_and(|active| matches_window(active.window, event_window))
                    && let Some(ended) = self.active.take()
                {
                    self.cooldown = Some(CooldownScroll {
                        target: ended,
                        until: now + POST_END_COOLDOWN_SECS,
                    });
                }
                if self
                    .latched
                    .is_some_and(|latched| matches_window(latched.window, event_window))
                {
                    self.latched = None;
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Cancelled => {
                if self
                    .active
                    .is_some_and(|active| matches_window(active.window, event_window))
                {
                    self.active = None;
                }
                if self
                    .latched
                    .is_some_and(|latched| matches_window(latched.window, event_window))
                {
                    self.latched = None;
                }
                if self
                    .cooldown
                    .is_some_and(|cd| matches_window(cd.target.window, event_window))
                {
                    self.cooldown = None;
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Momentum { ended } => {
                if self
                    .active
                    .is_some_and(|active| matches_window(active.window, event_window))
                {
                    if self
                        .latched
                        .is_some_and(|latched| matches_window(latched.window, event_window))
                    {
                        self.latched = None;
                    }
                    self.cooldown = None;
                    if let Some(previous) = self.active.take() {
                        return PhaseAction::CancelBeforeForward(previous);
                    }
                }
                if ended {
                    if self
                        .cooldown
                        .is_some_and(|cd| matches_window(cd.target.window, event_window))
                    {
                        self.cooldown = None;
                    }
                } else if let Some(cd) = &mut self.cooldown
                    && matches_window(cd.target.window, event_window)
                {
                    cd.until = now + MOMENTUM_COOLDOWN_SECS;
                }
                PhaseAction::Pass
            }
            ScrollEventKind::Discrete => {
                let pending = self
                    .active
                    .take()
                    .or_else(|| self.cooldown.take().map(|cd| cd.target));
                match pending {
                    Some(previous) => PhaseAction::CancelBeforeForward(previous),
                    None => PhaseAction::Pass,
                }
            }
        }
    }

    pub fn on_mouse_down(&mut self, event_window: Option<u64>, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        if self
            .latched
            .is_some_and(|latched| event_window.is_some_and(|win| win != latched.window))
        {
            self.latched = None;
        }
        let pending = self
            .active
            .take()
            .or_else(|| self.cooldown.take().map(|cd| cd.target));
        match pending {
            Some(previous) => PhaseAction::CancelBeforeForward(previous),
            None => PhaseAction::Pass,
        }
    }

    pub fn on_cancel_window(&mut self, window: u64, keep_latch: bool, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        if !keep_latch && self.latched.is_some_and(|latched| latched.window == window) {
            self.latched = None;
        }
        if self.active.is_some_and(|active| active.window == window)
            && let Some(previous) = self.active.take()
        {
            if self.cooldown.is_some_and(|cd| cd.target.window == window) {
                self.cooldown = None;
            }
            return PhaseAction::CancelBeforeForward(previous);
        }
        if self.cooldown.is_some_and(|cd| cd.target.window == window)
            && let Some(cd) = self.cooldown.take()
        {
            return PhaseAction::CancelBeforeForward(cd.target);
        }
        PhaseAction::Pass
    }

    pub fn on_window_inactive(&mut self, window: u64, now: f64) -> PhaseAction {
        self.on_cancel_window(window, false, now)
    }

    pub fn on_cancel_view(&mut self, view: u64, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        if self.latched.is_some_and(|latched| latched.view == view) {
            self.latched = None;
        }
        if self.active.is_some_and(|active| active.view == view)
            && let Some(previous) = self.active.take()
        {
            if self.cooldown.is_some_and(|cd| cd.target.view == view) {
                self.cooldown = None;
            }
            return PhaseAction::CancelBeforeForward(previous);
        }
        if self.cooldown.is_some_and(|cd| cd.target.view == view)
            && let Some(cd) = self.cooldown.take()
        {
            return PhaseAction::CancelBeforeForward(cd.target);
        }
        PhaseAction::Pass
    }

    pub fn on_cancel_active(&mut self, now: f64) -> PhaseAction {
        self.prune_cooldown(now);
        self.latched = None;
        let pending = self
            .active
            .take()
            .or_else(|| self.cooldown.take().map(|cd| cd.target));
        match pending {
            Some(previous) => PhaseAction::CancelBeforeForward(previous),
            None => PhaseAction::Pass,
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn dispatch_cancel_events<E>(
    responds_to_short_circuit: bool,
    build_cancel: impl FnOnce() -> Option<E>,
    build_teardown: impl FnOnce() -> Option<E>,
    send: impl FnOnce(&E, Option<&E>) -> bool,
    counts_on_success: &[&'static str],
) -> bool {
    let Some(cancel_event) = build_cancel() else {
        ardia_telemetry::counts::count("scroll_phase_cancel_failures");
        return false;
    };
    let teardown_event = if responds_to_short_circuit {
        let Some(event) = build_teardown() else {
            ardia_telemetry::counts::count("scroll_phase_cancel_failures");
            return false;
        };
        Some(event)
    } else {
        None
    };
    if !send(&cancel_event, teardown_event.as_ref()) {
        return false;
    }
    ardia_telemetry::counts::count("scroll_phase_cancellations");
    for name in counts_on_success {
        ardia_telemetry::counts::count(name);
    }
    true
}

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr::{self, NonNull};
    use std::rc::Rc;
    use std::sync::OnceLock;

    use block2::RcBlock;
    use objc2::rc::{Retained, Weak as ObjcWeak};
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, sel};
    use objc2_app_kit::{NSEvent, NSEventPhase, NSEventType, NSView};
    use objc2_core_foundation::CGPoint;
    use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
    use objc2_foundation::{NSPoint, NSRect, NSString};

    use super::{ActiveScroll, PhaseAction, ScrollEventKind, ScrollPhaseGuard, classify_phases};
    use crate::page_swipe::phase_of;

    const CG_SCROLL_PHASE_CANCELLED: i64 = 8;
    const CG_MOMENTUM_PHASE_NONE: i64 = 0;
    const CG_MOMENTUM_PHASE_BEGAN: i64 = 1;
    const CG_EVENT_WINDOW_NUMBER_FIELD: u32 = 51;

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

    fn set_window_location(event: &CGEvent, location: CGPoint) {
        type SetWindowLocationFn = unsafe extern "C" fn(*const c_void, CGPoint);
        static SYMBOL: OnceLock<Option<SetWindowLocationFn>> = OnceLock::new();
        let func = *SYMBOL.get_or_init(|| unsafe {
            let ptr = libc::dlsym(libc::RTLD_DEFAULT, c"CGEventSetWindowLocation".as_ptr());
            if ptr.is_null() {
                None
            } else {
                Some(std::mem::transmute::<*mut c_void, SetWindowLocationFn>(ptr))
            }
        });
        if let Some(func) = func {
            unsafe {
                func(std::ptr::from_ref(event).cast(), location);
            }
        }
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

    fn build_scroll_cgevent(
        window_number: isize,
        screen_point: NSPoint,
        window_top_left: CGPoint,
        primary_screen_height: Option<f64>,
        momentum_phase: i64,
    ) -> Option<Retained<NSEvent>> {
        let cg = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, 0, 0, 0)?;
        let flipped_y = primary_screen_height
            .map(|height| height - screen_point.y)
            .unwrap_or(screen_point.y);
        CGEvent::set_location(Some(&cg), CGPoint::new(screen_point.x, flipped_y));
        CGEvent::set_integer_value_field(Some(&cg), CGEventField::ScrollWheelEventIsContinuous, 1);
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField::ScrollWheelEventScrollPhase,
            CG_SCROLL_PHASE_CANCELLED,
        );
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField::ScrollWheelEventMomentumPhase,
            momentum_phase,
        );
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField::ScrollWheelEventPointDeltaAxis1,
            0,
        );
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField::ScrollWheelEventPointDeltaAxis2,
            0,
        );
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField(CG_EVENT_WINDOW_NUMBER_FIELD),
            window_number as i64,
        );
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField::MouseEventWindowUnderMousePointer,
            window_number as i64,
        );
        CGEvent::set_integer_value_field(
            Some(&cg),
            CGEventField::MouseEventWindowUnderMousePointerThatCanHandleThisEvent,
            window_number as i64,
        );
        set_window_location(&cg, window_top_left);
        NSEvent::eventWithCGEvent(&cg)
    }

    pub(super) fn build_cancel_scroll_cgevent(
        window_number: isize,
        screen_point: NSPoint,
        window_top_left: CGPoint,
        primary_screen_height: Option<f64>,
    ) -> Option<Retained<NSEvent>> {
        let event = build_scroll_cgevent(
            window_number,
            screen_point,
            window_top_left,
            primary_screen_height,
            CG_MOMENTUM_PHASE_NONE,
        )?;
        if event.phase() != NSEventPhase::Cancelled
            || event.momentumPhase() != NSEventPhase::empty()
        {
            return None;
        }
        Some(event)
    }

    pub(super) fn build_teardown_scroll_cgevent(
        window_number: isize,
        screen_point: NSPoint,
        window_top_left: CGPoint,
        primary_screen_height: Option<f64>,
    ) -> Option<Retained<NSEvent>> {
        let event = build_scroll_cgevent(
            window_number,
            screen_point,
            window_top_left,
            primary_screen_height,
            CG_MOMENTUM_PHASE_BEGAN,
        )?;
        if event.phase() != NSEventPhase::Cancelled || event.momentumPhase() != NSEventPhase::Began
        {
            return None;
        }
        Some(event)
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
        super::dispatch_cancel_events(
            responds.as_bool(),
            || {
                build_cancel_scroll_cgevent(
                    window_number,
                    screen_point,
                    window_top_left,
                    screen_height,
                )
            },
            || {
                build_teardown_scroll_cgevent(
                    window_number,
                    screen_point,
                    window_top_left,
                    screen_height,
                )
            },
            |cancel_event, teardown_event| {
                let already_sending =
                    STATE.with(|state| state.borrow().sending_cancel.replace(true));
                if already_sending {
                    return false;
                }
                let _depth = CancelDepthGuard;
                unsafe {
                    let _: () = msg_send![&*view, scrollWheel: &**cancel_event];
                    if let Some(teardown_event) = teardown_event {
                        let _: () =
                            msg_send![&*view, shortCircuitScrollWheelEvent: &**teardown_event];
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
        let scroll_kind =
            classify_phases(phase_of(event.phase().0), phase_of(event.momentumPhase().0));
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

    pub(super) fn cancel_active() {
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

    pub(super) fn cancel_for_window(window: &AnyObject) {
        cancel_window_id(std::ptr::from_ref(window) as usize as u64, false);
    }

    pub(super) fn cancel_for_event_window(event: &NSEvent) {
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
                if let PhaseAction::CancelBeforeForward(id) =
                    state.guard.on_cancel_view(*view_id, now)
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

    pub(super) fn cancel_for_ancestor_view(ancestor: &NSView) {
        if !is_main_thread() {
            return;
        }
        cancel_for_ancestor_view_object(std::ptr::from_ref(ancestor).cast());
    }

    pub(super) unsafe fn cancel_for_ancestor_view_ptr(ancestor: *const c_void) {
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
        let center: *mut AnyObject =
            unsafe { msg_send![class!(NSNotificationCenter), defaultCenter] };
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

    pub(super) fn install() {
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
}

pub fn install() {
    #[cfg(target_os = "macos")]
    mac::install();
}

#[cfg(target_os = "macos")]
pub fn cancel_for_window(window: &objc2::runtime::AnyObject) {
    mac::cancel_for_window(window);
}

#[cfg(target_os = "macos")]
pub fn cancel_for_event_window(event: &objc2_app_kit::NSEvent) {
    mac::cancel_for_event_window(event);
}

#[cfg(target_os = "macos")]
pub(crate) unsafe fn cancel_for_ancestor_view_ptr(ancestor: *const std::ffi::c_void) {
    unsafe { mac::cancel_for_ancestor_view_ptr(ancestor) };
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_A: ActiveScroll = ActiveScroll {
        view: 0x1000,
        window: 0xA,
    };
    const PAGE_A_SPLIT: ActiveScroll = ActiveScroll {
        view: 0x1500,
        window: 0xA,
    };
    const PAGE_B: ActiveScroll = ActiveScroll {
        view: 0x2000,
        window: 0xB,
    };

    #[test]
    fn normal_trackpad_gesture_passes_without_synthetic_cancel() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.0),
            PhaseAction::Pass
        );
        assert!(guard.needs_target_lookup(ScrollEventKind::Began, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.01,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert!(!guard.needs_target_lookup(ScrollEventKind::Changed, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Changed, None, Some(PAGE_A.window), 1.02),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.cooldown_target(1.10), Some(PAGE_A));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.08,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: true },
                None,
                Some(PAGE_A.window),
                1.20,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.cooldown_target(1.20), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.25),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_within_post_ended_cooldown_cancels_first() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                10.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 10.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 10.08),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.cooldown_target(10.08), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 10.10),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_after_post_ended_cooldown_expiry_passes() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                10.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 10.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Discrete,
                None,
                Some(PAGE_A.window),
                10.05 + POST_END_COOLDOWN_SECS + 0.05,
            ),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_during_momentum_cancels_original_view() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.20,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.30),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
    }

    #[test]
    fn touch_within_post_ended_cooldown_ends_the_earlier_gesture_on_the_same_view_first() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.08),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.cooldown_target(1.08), None);
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.09,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
    }

    #[test]
    fn began_without_may_begin_within_cooldown_ends_the_earlier_gesture_on_the_same_view_first() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05);
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.07,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(guard.cooldown_target(1.07), None);
    }

    #[test]
    fn touch_during_momentum_ends_the_coasting_gesture_first() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05);
        guard.on_scroll(
            ScrollEventKind::Momentum { ended: false },
            None,
            Some(PAGE_A.window),
            1.06,
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.6),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
    }

    #[test]
    fn touch_after_post_ended_cooldown_expiry_passes() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05);
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::MayBegin,
                None,
                Some(PAGE_A.window),
                1.05 + POST_END_COOLDOWN_SECS + 0.01,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.05 + POST_END_COOLDOWN_SECS + 0.02,
            ),
            PhaseAction::Pass
        );
    }

    #[test]
    fn discrete_wheel_during_active_trackpad_scroll_cancels_first() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Changed, None, Some(PAGE_A.window), 1.01),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.04),
            PhaseAction::Pass
        );
    }

    #[test]
    fn split_pane_rearm_stays_latched_to_original_view_without_hit_testing() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), Some(PAGE_A));
        assert!(!guard.needs_target_lookup(ScrollEventKind::Changed, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Changed,
                Some(PAGE_A_SPLIT),
                Some(PAGE_A.window),
                1.03,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.04),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(guard.latched(), None);
    }

    #[test]
    fn late_ended_or_cancelled_from_other_window_does_not_clear_active_window() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.02,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Cancelled, None, Some(PAGE_A.window), 1.04),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.05,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_B.window), 1.06),
            PhaseAction::CancelBeforeForward(PAGE_B)
        );
    }

    #[test]
    fn replacement_began_or_may_begin_cancels_unended_trackpad_scroll() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.02,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_B.window), 1.03),
            PhaseAction::CancelBeforeForward(PAGE_B)
        );
        assert_eq!(guard.active(), None);
    }

    #[test]
    fn orphaned_momentum_cancels_unended_trackpad_scroll() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.02,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
    }

    #[test]
    fn view_and_window_scoped_cancels_do_not_disturb_other_windows() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(guard.on_cancel_view(PAGE_B.view, 1.01), PhaseAction::Pass);
        assert_eq!(
            guard.on_window_inactive(PAGE_B.window, 1.01),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_cancel_view(PAGE_A.view, 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), None);

        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                2.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 2.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_cancel_view(PAGE_A.view, 2.08),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.cooldown_target(2.08), None);
    }

    #[test]
    fn mouse_down_and_window_deactivation_cancel_active_trackpad_scroll() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_mouse_down(Some(PAGE_A.window), 1.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);

        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                2.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_window_inactive(PAGE_B.window, 2.01),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_window_inactive(PAGE_A.window, 2.02),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
    }

    #[test]
    fn chrome_scroll_does_not_arm_page_cancel() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Began, None, Some(PAGE_A.window), 1.0),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.02),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_mouse_down(Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.on_cancel_active(1.04), PhaseAction::Pass);
    }

    #[test]
    fn phase_classification_distinguishes_discrete_momentum_and_trackpad() {
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::None),
            ScrollEventKind::Discrete
        );
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::Changed),
            ScrollEventKind::Momentum { ended: false }
        );
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::Ended),
            ScrollEventKind::Momentum { ended: true }
        );
        assert_eq!(
            classify_phases(ScrollPhase::None, ScrollPhase::Cancelled),
            ScrollEventKind::Momentum { ended: true }
        );
        assert_eq!(
            classify_phases(ScrollPhase::Began, ScrollPhase::None),
            ScrollEventKind::Began
        );
        assert_eq!(
            classify_phases(ScrollPhase::Ended, ScrollPhase::None),
            ScrollEventKind::Ended
        );
        assert_eq!(
            classify_phases(ScrollPhase::Cancelled, ScrollPhase::None),
            ScrollEventKind::Cancelled
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cancel_event_has_continuous_cancelled_phase_and_zero_deltas() {
        use objc2_app_kit::{NSEventPhase, NSEventType};
        use objc2_core_foundation::CGPoint;
        use objc2_foundation::NSPoint;

        let event = mac::build_cancel_scroll_cgevent(
            42,
            NSPoint::new(300.0, 400.0),
            CGPoint::new(120.0, 240.0),
            Some(900.0),
        )
        .expect("cancel scroll NSEvent");
        assert_eq!(event.r#type(), NSEventType::ScrollWheel);
        assert_eq!(event.phase(), NSEventPhase::Cancelled);
        assert_eq!(event.momentumPhase(), NSEventPhase::empty());
        assert!(event.hasPreciseScrollingDeltas());
        assert_eq!(event.scrollingDeltaX(), 0.0);
        assert_eq!(event.scrollingDeltaY(), 0.0);
        assert_eq!(event.windowNumber(), 42);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn teardown_event_carries_cancelled_phase_and_momentum_began() {
        use objc2_app_kit::{NSEventPhase, NSEventType};
        use objc2_core_foundation::CGPoint;
        use objc2_foundation::NSPoint;

        let event = mac::build_teardown_scroll_cgevent(
            42,
            NSPoint::new(300.0, 400.0),
            CGPoint::new(120.0, 240.0),
            Some(900.0),
        )
        .expect("teardown scroll NSEvent");
        assert_eq!(event.r#type(), NSEventType::ScrollWheel);
        assert_eq!(event.phase(), NSEventPhase::Cancelled);
        assert_eq!(event.momentumPhase(), NSEventPhase::Began);
        assert!(event.hasPreciseScrollingDeltas());
        assert_eq!(event.scrollingDeltaX(), 0.0);
        assert_eq!(event.scrollingDeltaY(), 0.0);
        assert_eq!(event.windowNumber(), 42);
    }

    #[test]
    fn windowless_terminal_or_momentum_event_does_not_clear_active_window() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Cancelled, None, None, 1.02),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, None, 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Momentum { ended: true }, None, None, 1.04,),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_B.window), 1.05),
            PhaseAction::CancelBeforeForward(PAGE_B)
        );
    }

    #[test]
    fn momentum_update_gap_beyond_post_end_window_retains_cancel_target() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.10,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Momentum { ended: false },
                None,
                Some(PAGE_A.window),
                1.35,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Discrete, None, Some(PAGE_A.window), 1.36),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
    }

    #[test]
    fn changed_on_different_window_cancels_live_cooldown() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.0,
            ),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.05),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Changed,
                Some(PAGE_B),
                Some(PAGE_B.window),
                1.08,
            ),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), Some(PAGE_B));
        assert_eq!(guard.cooldown_target(1.08), None);
    }

    #[test]
    fn failed_teardown_build_aborts_dispatch_and_counts_failure() {
        use serde_json::Value;

        let _started = crate::telemetry::test_client::start_isolated(true);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());

        let mut sent = Vec::new();
        let dispatched = dispatch_cancel_events(
            true,
            || Some("cancel"),
            || None,
            |cancel, teardown| {
                sent.push((*cancel, teardown.copied()));
                true
            },
            &[],
        );
        assert!(!dispatched);
        assert!(sent.is_empty());

        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_cancel_failures")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("scroll_phase_cancellations")
                .and_then(Value::as_u64),
            None,
            "{counts:?}"
        );

        let dispatched_both = dispatch_cancel_events(
            true,
            || Some("cancel"),
            || Some("teardown"),
            |cancel, teardown| {
                sent.push((*cancel, teardown.copied()));
                true
            },
            &[],
        );
        assert!(dispatched_both);
        assert_eq!(sent, vec![("cancel", Some("teardown"))]);

        let mut teardown_built = false;
        let dispatched_scroll_only = dispatch_cancel_events(
            false,
            || Some("cancel"),
            || {
                teardown_built = true;
                Some("teardown")
            },
            |cancel, teardown| {
                sent.push((*cancel, teardown.copied()));
                true
            },
            &[],
        );
        assert!(dispatched_scroll_only);
        assert!(!teardown_built);
        assert_eq!(sent, vec![("cancel", Some("teardown")), ("cancel", None)]);

        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_cancellations")
                .and_then(Value::as_u64),
            Some(2),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("scroll_phase_cancel_failures")
                .and_then(Value::as_u64),
            None,
            "{counts:?}"
        );
    }

    #[test]
    fn counts_named_for_a_cancel_are_taken_only_when_it_is_sent() {
        use serde_json::Value;

        let _started = crate::telemetry::test_client::start_isolated(true);
        let _ = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        let retouch = &["scroll_phase_retouch_cancellations"];

        assert!(!dispatch_cancel_events(
            true,
            || None::<&str>,
            || Some("teardown"),
            |_, _| true,
            retouch,
        ));
        assert!(!dispatch_cancel_events(
            true,
            || Some("cancel"),
            || None,
            |_, _| true,
            retouch,
        ));
        assert!(!dispatch_cancel_events(
            true,
            || Some("cancel"),
            || Some("teardown"),
            |_, _| false,
            retouch,
        ));
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_retouch_cancellations")
                .and_then(Value::as_u64),
            None,
            "{counts:?}"
        );

        assert!(dispatch_cancel_events(
            true,
            || Some("cancel"),
            || Some("teardown"),
            |_, _| true,
            retouch,
        ));
        let counts = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
        assert_eq!(
            counts
                .get("scroll_phase_retouch_cancellations")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
        assert_eq!(
            counts
                .get("scroll_phase_cancellations")
                .and_then(Value::as_u64),
            Some(1),
            "{counts:?}"
        );
    }

    #[test]
    fn resting_touch_without_motion_leaves_no_gesture_behind() {
        let mut guard = ScrollPhaseGuard::default();
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.0),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Cancelled, None, Some(PAGE_A.window), 1.2),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), None);
        assert_eq!(guard.cooldown_target(1.2), None);
        assert_eq!(
            guard.on_scroll(ScrollEventKind::MayBegin, None, Some(PAGE_A.window), 1.25),
            PhaseAction::Pass
        );
        assert_eq!(
            guard.on_scroll(
                ScrollEventKind::Began,
                Some(PAGE_A),
                Some(PAGE_A.window),
                1.26,
            ),
            PhaseAction::Pass
        );
    }

    #[test]
    fn stationary_after_a_latch_keeping_cancel_rearms_the_same_view_without_hit_testing() {
        let mut guard = ScrollPhaseGuard::default();
        guard.on_scroll(
            ScrollEventKind::Began,
            Some(PAGE_A),
            Some(PAGE_A.window),
            1.0,
        );
        assert_eq!(
            guard.on_cancel_window(PAGE_A.window, true, 1.01),
            PhaseAction::CancelBeforeForward(PAGE_A)
        );
        assert_eq!(guard.active(), None);
        assert_eq!(guard.latched(), Some(PAGE_A));
        assert!(!guard.needs_target_lookup(ScrollEventKind::Stationary, Some(PAGE_A.window)));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Stationary, None, Some(PAGE_A.window), 1.02),
            PhaseAction::Pass
        );
        assert_eq!(guard.active(), Some(PAGE_A));
        assert_eq!(
            guard.on_scroll(ScrollEventKind::Ended, None, Some(PAGE_A.window), 1.03),
            PhaseAction::Pass
        );
        assert_eq!(guard.cooldown_target(1.03), Some(PAGE_A));
    }
}
