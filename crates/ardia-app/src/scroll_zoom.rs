use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use ardia_state::TabId;
use ardia_telemetry::consent::Consent;
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;

pub const ZOOM_STEP_DELTA: f64 = 30.0;
pub const CREDIT_LIFETIME: Duration = Duration::from_millis(500);
pub const CREDIT_LIMIT: usize = 64;
pub const ARM_SETTLE: Duration = Duration::from_millis(80);
pub const REARM_AFTER: Duration = Duration::from_secs(1);

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(on: bool) -> bool {
    ENABLED.swap(on, Ordering::Relaxed) != on
}

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[derive(Debug)]
struct Credit {
    at: Instant,
    delta: f64,
    tab: TabId,
    consent: Option<Consent>,
}

#[derive(Debug, Default)]
pub struct WheelZoom {
    accumulated: f64,
    gesture_trackpad: bool,
    credits: Vec<Credit>,
    last_replies: HashMap<TabId, Instant>,
    armed: Vec<Armed>,
}

#[derive(Debug)]
struct Armed {
    tab: TabId,
    since: Instant,
    pushed: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Unarmed,
    Settling,
    Page { rearm: bool },
}

#[derive(Debug, PartialEq)]
pub struct Redeemed {
    pub delta: f64,
    pub wheels: usize,
    pub consent: Option<Consent>,
}

pub fn wheel_delta(precise: bool, scrolling_delta_y: f64) -> f64 {
    if precise {
        scrolling_delta_y
    } else {
        f64::from(direction_of(scrolling_delta_y)) * ZOOM_STEP_DELTA
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    None,
    Began,
    Other,
}

impl WheelZoom {
    pub fn zooms(&mut self, command: bool, trackpad: bool, phase: Phase, momentum: bool) -> bool {
        match phase {
            Phase::Began => self.gesture_trackpad = trackpad,
            Phase::None if !momentum => self.gesture_trackpad = false,
            _ => self.gesture_trackpad = self.gesture_trackpad || trackpad,
        }
        command && !self.gesture_trackpad
    }

    pub fn steps(&mut self, delta: f64, began: bool) -> i32 {
        if began {
            self.accumulated = 0.0;
        }
        if direction_of(delta) != 0 && direction_of(delta) != direction_of(self.accumulated) {
            self.accumulated = 0.0;
        }
        self.accumulated += delta;
        let direction = direction_of(self.accumulated);
        let steps = (self.accumulated.abs() / ZOOM_STEP_DELTA).floor();
        self.accumulated -= f64::from(direction) * steps * ZOOM_STEP_DELTA;
        direction * steps as i32
    }

    pub fn route(&self, tab: &TabId, now: Instant) -> Route {
        let Some(armed) = self.armed.iter().find(|armed| &armed.tab == tab) else {
            return Route::Unarmed;
        };
        if now.saturating_duration_since(armed.since) < ARM_SETTLE {
            return Route::Settling;
        }
        Route::Page {
            rearm: now.saturating_duration_since(armed.pushed) > REARM_AFTER,
        }
    }

    pub fn armed_now(&mut self, tab: TabId, now: Instant) {
        self.armed.retain(|armed| armed.tab != tab);
        self.armed.push(Armed {
            tab,
            since: now,
            pushed: now,
        });
    }

    pub fn rearmed(&mut self, tab: &TabId, now: Instant) {
        if let Some(armed) = self.armed.iter_mut().find(|armed| &armed.tab == tab) {
            armed.pushed = now;
        }
    }

    pub fn disarm_all(&mut self) -> Vec<TabId> {
        std::mem::take(&mut self.armed)
            .into_iter()
            .map(|armed| armed.tab)
            .collect()
    }

    fn drop_stale(&mut self, now: Instant) {
        self.credits
            .retain(|credit| now.saturating_duration_since(credit.at) <= CREDIT_LIFETIME);
    }

    pub fn offer(&mut self, tab: TabId, delta: f64, now: Instant, consent: Option<Consent>) {
        self.drop_stale(now);
        if self
            .credits
            .iter()
            .filter(|credit| credit.tab == tab)
            .count()
            >= CREDIT_LIMIT
            && let Some(oldest) = self.credits.iter().position(|credit| credit.tab == tab)
        {
            self.credits.remove(oldest);
        }
        self.credits.push(Credit {
            at: now,
            delta,
            tab,
            consent,
        });
    }

    pub fn redeem(&mut self, tab: &TabId, now: Instant) -> Option<Redeemed> {
        self.drop_stale(now);
        let previous_reply = self.last_replies.insert(tab.clone(), now);
        let mut redeemed: Option<Redeemed> = None;
        while let Some(at) = self.credits.iter().position(|credit| &credit.tab == tab) {
            let merged_before_previous_reply =
                previous_reply.is_some_and(|previous| self.credits[at].at <= previous);
            if redeemed.is_some() && !merged_before_previous_reply {
                break;
            }
            let credit = self.credits.remove(at);
            match redeemed.as_mut() {
                Some(sum) => {
                    sum.delta += credit.delta;
                    sum.wheels += 1;
                }
                None => {
                    redeemed = Some(Redeemed {
                        delta: credit.delta,
                        wheels: 1,
                        consent: credit.consent,
                    })
                }
            }
        }
        redeemed
    }
}

fn direction_of(value: f64) -> i32 {
    if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else {
        0
    }
}

pub fn runs_page_script(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("https:") || lower.starts_with("http:") || lower.starts_with("file:")
}

fn wheel() -> &'static Mutex<WheelZoom> {
    static WHEEL: OnceLock<Mutex<WheelZoom>> = OnceLock::new();
    WHEEL.get_or_init(|| Mutex::new(WheelZoom::default()))
}

fn coordinator() -> &'static OnceLock<Weak<AppCoordinator>> {
    static COORDINATOR: OnceLock<Weak<AppCoordinator>> = OnceLock::new();
    &COORDINATOR
}

fn pointer_target(me: &AppCoordinator, pointer: Option<&TabId>) -> Option<(TabId, String)> {
    let state = me.store().snapshot();
    let tab = state.tab(pointer?.as_str())?;
    Some((tab.id.clone(), tab.url.clone()))
}

pub fn steps_that_change_zoom(current: f64, steps: i32) -> u64 {
    let mut level = current;
    let mut changed = 0;
    for _ in 0..steps.unsigned_abs() {
        let next = crate::webkit::next_zoom(level, steps.signum());
        if (next - level).abs() > 1e-6 {
            changed += 1;
        }
        level = next;
    }
    changed
}

fn push_arm(me: &AppCoordinator, tab: &TabId) -> bool {
    let Some(engine) = me.engine() else {
        return false;
    };
    me.engine_tab(tab).is_some_and(|engine_tab| {
        engine
            .call_page(
                engine_tab,
                "commandWheel",
                &json!({"armed": true}).to_string(),
            )
            .is_ok()
    })
}

const USER_ZOOMS_KEPT: usize = 32;

fn user_zooms() -> &'static Mutex<Vec<TabId>> {
    static USER_ZOOMS: OnceLock<Mutex<Vec<TabId>>> = OnceLock::new();
    USER_ZOOMS.get_or_init(|| Mutex::new(Vec::new()))
}

fn note_user_zoom(queue: &mut Vec<TabId>, tab: TabId) {
    queue.retain(|queued| queued != &tab);
    queue.push(tab);
    if queue.len() > USER_ZOOMS_KEPT {
        queue.remove(0);
    }
}

fn take_user_zooms_from(
    queue: &mut Vec<TabId>,
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Vec<TabId> {
    let (taken, kept): (Vec<TabId>, Vec<TabId>) =
        std::mem::take(queue).into_iter().partition(|tab| {
            state
                .tab(tab.as_str())
                .is_some_and(|t| &t.window_id == window)
        });
    *queue = kept
        .into_iter()
        .filter(|tab| state.tab(tab.as_str()).is_some())
        .collect();
    taken
}

pub fn take_user_zooms(
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
) -> Vec<TabId> {
    let Ok(mut queue) = user_zooms().lock() else {
        return Vec::new();
    };
    take_user_zooms_from(&mut queue, state, window)
}

fn zoom(me: &AppCoordinator, tab: TabId, steps: i32, merged: bool, consent: Option<&Consent>) {
    if steps == 0 {
        return;
    }
    log::debug!("command-scroll zooms {tab} {steps:+}");
    let current = me
        .store()
        .snapshot()
        .tab(tab.as_str())
        .map(|t| t.zoom)
        .unwrap_or(1.0);
    let changed = steps_that_change_zoom(current, steps);
    ardia_telemetry::counts::add_for(consent, "command_scroll_zoom_steps", changed);
    if merged {
        ardia_telemetry::counts::add_for(consent, "command_scroll_zoom_merged_steps", changed);
    }
    for _ in 0..steps.unsigned_abs() {
        ardia_ui::UiHost::send(
            me,
            ardia_ui::HostCommand::ZoomStep(tab.clone(), steps.signum()),
        );
    }
    if changed > 0 {
        ardia_telemetry::counts::add_for(consent, "command_scroll_zoom_bubble_asks", 1);
        if let Ok(mut queue) = user_zooms().lock() {
            note_user_zoom(&mut queue, tab);
        }
        me.signal.emit(ardia_ui::host_data::HostTopics::PAGE);
    }
}

fn disarm_tabs(me: &AppCoordinator, wheel: &mut WheelZoom) {
    let Some(engine) = me.engine() else {
        let _ = wheel.disarm_all();
        return;
    };
    for tab in wheel.disarm_all() {
        if let Some(engine_tab) = me.engine_tab(&tab) {
            let _ = engine.call_page(
                engine_tab,
                "commandWheel",
                &json!({"armed": false}).to_string(),
            );
        }
    }
}

pub fn arm(command_held: bool, pointer: Option<TabId>) {
    let Some(me) = coordinator().get().and_then(Weak::upgrade) else {
        return;
    };
    let Ok(mut wheel) = wheel().lock() else {
        return;
    };
    if !command_held || !enabled() {
        disarm_tabs(&me, &mut wheel);
        return;
    }
    let Some((tab, url)) = pointer_target(&me, pointer.as_ref()) else {
        return;
    };
    if !runs_page_script(&url) || wheel.route(&tab, Instant::now()) != Route::Unarmed {
        return;
    }
    if push_arm(&me, &tab) {
        wheel.armed_now(tab, Instant::now());
    }
}

pub fn scrolled(
    command: bool,
    trackpad: bool,
    phase: Phase,
    momentum: bool,
    delta: f64,
    pointer: Option<TabId>,
) -> bool {
    let Some(me) = coordinator().get().and_then(Weak::upgrade) else {
        return false;
    };
    let Ok(mut wheel) = wheel().lock() else {
        return false;
    };
    scrolled_on(
        &me, &mut wheel, command, trackpad, phase, momentum, delta, pointer,
    )
}

#[allow(clippy::too_many_arguments)]
fn scrolled_on(
    me: &AppCoordinator,
    wheel: &mut WheelZoom,
    command: bool,
    trackpad: bool,
    phase: Phase,
    momentum: bool,
    delta: f64,
    pointer: Option<TabId>,
) -> bool {
    if !wheel.zooms(command, trackpad, phase, momentum) {
        disarm_tabs(me, wheel);
        return false;
    }
    if !enabled() || delta == 0.0 {
        return false;
    }
    let Some((tab, url)) = pointer_target(me, pointer.as_ref()) else {
        return false;
    };
    let consent = ardia_telemetry::counts::consent_in_scope();
    let now = Instant::now();
    if runs_page_script(&url) {
        match wheel.route(&tab, now) {
            Route::Page { rearm } => {
                if rearm && push_arm(me, &tab) {
                    wheel.rearmed(&tab, now);
                }
                wheel.offer(tab, delta, now, consent);
                return false;
            }
            Route::Settling => {}
            Route::Unarmed => {
                if push_arm(me, &tab) {
                    wheel.armed_now(tab.clone(), now);
                }
            }
        }
    }
    let steps = wheel.steps(delta, phase == Phase::Began);
    zoom(me, tab, steps, false, consent.as_ref());
    true
}

impl AppCoordinator {
    pub(crate) fn command_wheel_from_page(&self, tab: TabId, data: &Value) {
        if !data
            .get("dy")
            .and_then(Value::as_f64)
            .is_some_and(f64::is_finite)
        {
            return;
        }
        let handled = data.get("handled").and_then(Value::as_bool).unwrap_or(true);
        let Ok(mut wheel) = wheel().lock() else {
            return;
        };
        let Some(redeemed) = wheel.redeem(&tab, Instant::now()) else {
            return;
        };
        if handled {
            return;
        }
        let steps = wheel.steps(redeemed.delta, false);
        drop(wheel);
        zoom(
            self,
            tab,
            steps,
            redeemed.wheels > 1,
            redeemed.consent.as_ref(),
        );
    }

    pub(crate) fn apply_command_scroll_zoom(&self, on: bool) {
        if set_enabled(on) {
            log::info!("command-scroll zoom is {}", if on { "on" } else { "off" });
            if !on {
                arm(false, None);
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn tab_in_window(
    window: &objc2::runtime::AnyObject,
    at: objc2_foundation::NSPoint,
) -> Option<TabId> {
    let me = coordinator().get().and_then(Weak::upgrade)?;
    let handle = window as *const objc2::runtime::AnyObject as *mut std::ffi::c_void;
    unsafe { ardia_engine::macos::tab_at(handle, at.x, at.y) }
        .and_then(|engine_tab| me.state_tab(engine_tab))
        .or_else(|| crate::webkit::page::page_under_press(Some(window), at))
}

#[cfg(target_os = "macos")]
fn window_and_point_at_screen(
    screen: objc2_foundation::NSPoint,
) -> Option<(
    objc2::rc::Retained<objc2::runtime::AnyObject>,
    objc2_foundation::NSPoint,
)> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSPoint;

    unsafe {
        let number: isize = msg_send![
            class!(NSWindow),
            windowNumberAtPoint: screen,
            belowWindowWithWindowNumber: 0isize
        ];
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSApplication), sharedApplication];
        let window: Option<Retained<AnyObject>> = msg_send![&*app?, windowWithWindowNumber: number];
        let window = window?;
        let at: NSPoint = msg_send![&*window, convertPointFromScreen: screen];
        Some((window, at))
    }
}

#[cfg(target_os = "macos")]
fn event_window_and_point(
    event: &objc2_app_kit::NSEvent,
) -> Option<(
    objc2::rc::Retained<objc2::runtime::AnyObject>,
    objc2_foundation::NSPoint,
)> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSPoint;

    unsafe {
        let point: NSPoint = msg_send![event, locationInWindow];
        let window: Option<Retained<AnyObject>> = msg_send![event, window];
        match window {
            Some(window) => Some((window, point)),
            None => window_and_point_at_screen(point),
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn tab_under_event(event: &objc2_app_kit::NSEvent) -> Option<TabId> {
    let (window, point) = event_window_and_point(event)?;
    tab_in_window(&window, point)
}

#[cfg(target_os = "macos")]
fn tab_under_mouse() -> Option<TabId> {
    use objc2::{class, msg_send};
    use objc2_foundation::NSPoint;

    let screen: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    let (window, at) = window_and_point_at_screen(screen)?;
    tab_in_window(&window, at)
}

#[cfg(target_os = "macos")]
pub(crate) fn page_tab_under(event: &objc2_app_kit::NSEvent) -> Option<TabId> {
    hits_page(event).then(|| tab_under_event(event)).flatten()
}

#[cfg(target_os = "macos")]
fn hits_page(event: &objc2_app_kit::NSEvent) -> bool {
    page_view_under(event).is_some()
}

#[cfg(target_os = "macos")]
pub(crate) fn page_view_under(
    event: &objc2_app_kit::NSEvent,
) -> Option<objc2::rc::Retained<objc2::runtime::AnyObject>> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{msg_send, sel};
    use objc2_foundation::NSPoint;

    let (window, point) = event_window_and_point(event)?;
    unsafe {
        let content: Option<Retained<AnyObject>> = msg_send![&*window, contentView];
        let content = content?;
        let frame: Option<Retained<AnyObject>> = msg_send![&*content, superview];
        let local: NSPoint = match frame {
            Some(frame) => {
                let nothing: *const AnyObject = std::ptr::null();
                msg_send![&*frame, convertPoint: point, fromView: nothing]
            }
            None => point,
        };
        let mut view: Option<Retained<AnyObject>> = msg_send![&*content, hitTest: local];
        while let Some(current) = view {
            let class = (*current).class().name().to_string_lossy();
            if class.contains("RenderWidgetHostView") || class.contains("WKWebView") {
                return Some(current);
            }
            let responds: objc2::runtime::Bool =
                msg_send![&*current, respondsToSelector: sel!(superview)];
            if !responds.as_bool() {
                return None;
            }
            view = msg_send![&*current, superview];
        }
        None
    }
}

#[cfg(target_os = "macos")]
fn from_trackpad(event: &objc2_app_kit::NSEvent) -> bool {
    use std::ffi::{CStr, c_char, c_void};

    type CopyHidFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
    type SenderIdFn = unsafe extern "C" fn(*const c_void) -> u64;

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IORegistryEntryIDMatching(entry_id: u64) -> *mut c_void;
        fn IOServiceGetMatchingService(main_port: u32, matching: *mut c_void) -> u32;
        fn IOObjectGetClass(object: u32, class_name: *mut c_char) -> i32;
        fn IORegistryEntryGetParentEntry(entry: u32, plane: *const c_char, parent: *mut u32)
        -> i32;
        fn IOObjectRelease(object: u32) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    static TRACKPADS: OnceLock<Mutex<HashMap<u64, bool>>> = OnceLock::new();
    static SYMBOLS: OnceLock<Option<(CopyHidFn, SenderIdFn)>> = OnceLock::new();

    let Some(&(copy_hid, sender_of)) = SYMBOLS
        .get_or_init(|| unsafe {
            let copy = libc::dlsym(libc::RTLD_DEFAULT, c"CGEventCopyIOHIDEvent".as_ptr());
            let sender = libc::dlsym(libc::RTLD_DEFAULT, c"IOHIDEventGetSenderID".as_ptr());
            if copy.is_null() || sender.is_null() {
                return None;
            }
            Some((
                std::mem::transmute::<*mut c_void, CopyHidFn>(copy),
                std::mem::transmute::<*mut c_void, SenderIdFn>(sender),
            ))
        })
        .as_ref()
    else {
        return false;
    };

    let Some(cg) = event.CGEvent() else {
        return false;
    };
    let sender = unsafe {
        let hid = copy_hid(std::ptr::from_ref(&*cg).cast());
        if hid.is_null() {
            return false;
        }
        let id = sender_of(hid);
        CFRelease(hid);
        id
    };
    if sender == 0 {
        return false;
    }
    let cache = TRACKPADS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(known) = cache.lock()
        && let Some(&cached) = known.get(&sender)
    {
        return cached;
    }
    let mut trackpad = false;
    unsafe {
        let matching = IORegistryEntryIDMatching(sender);
        let mut entry = if matching.is_null() {
            0
        } else {
            IOServiceGetMatchingService(0, matching)
        };
        let mut depth = 0;
        while entry != 0 && depth < 4 {
            let mut name = [0 as c_char; 128];
            if IOObjectGetClass(entry, name.as_mut_ptr()) == 0 {
                let class = CStr::from_ptr(name.as_ptr()).to_string_lossy();
                if class.contains("Trackpad") {
                    trackpad = true;
                }
                if trackpad || class.contains("EventDriver") {
                    break;
                }
            }
            let mut parent = 0u32;
            if IORegistryEntryGetParentEntry(entry, c"IOService".as_ptr(), &mut parent) != 0 {
                parent = 0;
            }
            IOObjectRelease(entry);
            entry = parent;
            depth += 1;
        }
        if entry != 0 {
            IOObjectRelease(entry);
        }
    }
    if let Ok(mut known) = cache.lock() {
        known.insert(sender, trackpad);
    }
    trackpad
}

#[cfg(target_os = "macos")]
pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventPhase, NSEventType};
    use std::cell::Cell;

    if coordinator().set(coordinator_ref).is_err() {
        return;
    }
    let touch_state: std::rc::Rc<(Cell<usize>, Cell<f64>)> =
        std::rc::Rc::new((Cell::new(0), Cell::new(0.0)));
    let handler = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let shown = unsafe { event.as_ref() };
        match shown.r#type() {
            NSEventType::Gesture => {
                unsafe {
                    let touches: Option<Retained<AnyObject>> = msg_send![
                        shown,
                        touchesMatchingPhase: 7usize,
                        inView: std::ptr::null::<AnyObject>()
                    ];
                    let count: usize = match touches {
                        Some(set) => msg_send![&*set, count],
                        None => 0,
                    };
                    touch_state.0.set(count);
                    touch_state.1.set(shown.timestamp());
                }
                event.as_ptr()
            }
            NSEventType::FlagsChanged => {
                let command = shown
                    .modifierFlags()
                    .contains(NSEventModifierFlags::Command);
                arm(command, command.then(tab_under_mouse).flatten());
                event.as_ptr()
            }
            NSEventType::ScrollWheel => {
                let command = shown
                    .modifierFlags()
                    .contains(NSEventModifierFlags::Command);
                let raw_phase = shown.phase();
                let momentum = shown.momentumPhase() != NSEventPhase::empty();
                let phase = if raw_phase.intersects(NSEventPhase::Began | NSEventPhase::MayBegin) {
                    Phase::Began
                } else if raw_phase == NSEventPhase::empty() {
                    Phase::None
                } else {
                    Phase::Other
                };
                let fingers = phase == Phase::Began
                    && touch_state.0.get() >= 2
                    && shown.timestamp() - touch_state.1.get() < 0.5;
                let trackpad =
                    raw_phase != NSEventPhase::empty() && (fingers || from_trackpad(shown));
                let delta = wheel_delta(shown.hasPreciseScrollingDeltas(), shown.scrollingDeltaY());
                let pointer = if command && hits_page(shown) {
                    tab_under_event(shown)
                } else {
                    None
                };
                if scrolled(command, trackpad, phase, momentum, delta, pointer) {
                    crate::scroll_phase::cancel_for_event_window(shown);
                    std::ptr::null_mut()
                } else {
                    event.as_ptr()
                }
            }
            _ => event.as_ptr(),
        }
    });
    let mask: u64 = (1 << NSEventType::ScrollWheel.0)
        | (1 << NSEventType::FlagsChanged.0)
        | (1 << NSEventType::Gesture.0);
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    };
    std::mem::forget(monitor);
    std::mem::forget(handler);
}

#[cfg(not(target_os = "macos"))]
pub fn install(coordinator_ref: Weak<AppCoordinator>) {
    let _ = coordinator().set(coordinator_ref);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_native_scroll_event_without_a_device_can_be_classified() {
        use objc2_app_kit::NSEvent;
        use objc2_core_graphics::{CGEvent, CGScrollEventUnit};

        let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, 0, 30, 0)
            .expect("scroll event");
        let event = NSEvent::eventWithCGEvent(&event).expect("AppKit scroll event");
        assert!(!from_trackpad(&event));
    }

    #[test]
    fn a_mouse_wheel_with_command_zooms_but_a_trackpad_gesture_never_does() {
        let mut wheel = WheelZoom::default();
        assert!(wheel.zooms(true, false, Phase::None, false));
        assert!(!wheel.zooms(false, false, Phase::None, false));
        assert!(!wheel.zooms(true, true, Phase::Began, false));
        assert!(!wheel.zooms(true, false, Phase::Other, false));
        assert!(!wheel.zooms(true, false, Phase::None, true));
        assert!(wheel.zooms(true, false, Phase::None, false));
    }

    fn ms(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    fn reply_steps(wheel: &mut WheelZoom, tab: &TabId, at: Instant, handled: bool) -> (i32, usize) {
        let Some(redeemed) = wheel.redeem(tab, at) else {
            return (0, 0);
        };
        if handled {
            return (0, redeemed.wheels);
        }
        (wheel.steps(redeemed.delta, false), redeemed.wheels)
    }

    #[test]
    fn slow_notched_wheel_clicks_under_one_line_zoom_one_step_each() {
        let mut wheel = WheelZoom::default();
        for _ in 0..3 {
            assert_eq!(wheel.steps(wheel_delta(false, 0.1), false), 1);
        }
        for _ in 0..2 {
            assert_eq!(wheel.steps(wheel_delta(false, -0.3), false), -1);
        }
    }

    #[test]
    fn precise_scrolls_still_add_up_their_points_and_a_turn_starts_over() {
        let mut wheel = WheelZoom::default();
        assert_eq!(wheel.steps(12.0, false), 0);
        assert_eq!(wheel.steps(12.0, false), 0);
        assert_eq!(wheel.steps(12.0, false), 1);
        assert_eq!(wheel.steps(-20.0, false), 0);
        assert_eq!(wheel.steps(-20.0, false), -1);
        assert_eq!(wheel.steps(25.0, true), 0);
        assert_eq!(wheel.steps(95.0, false), 4);
    }

    #[test]
    fn a_quick_burst_merged_by_the_page_zooms_one_step_per_click() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for i in 0..5 {
            wheel.offer(tab.clone(), wheel_delta(false, 1.0), ms(base, i), None);
        }
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 10), false), (1, 1));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 40), false), (4, 4));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 60), false), (0, 0));
    }

    #[test]
    fn a_merged_burst_zooms_by_the_signed_sum_of_its_clicks() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for (i, dy) in [1.0, 1.0, -1.0, 1.0].into_iter().enumerate() {
            wheel.offer(
                tab.clone(),
                wheel_delta(false, dy),
                ms(base, i as u64),
                None,
            );
        }
        let first = reply_steps(&mut wheel, &tab, ms(base, 10), false).0;
        let rest = reply_steps(&mut wheel, &tab, ms(base, 40), false).0;
        assert_eq!(first + rest, 2);
    }

    #[test]
    fn a_page_that_cancels_only_its_first_wheel_keeps_that_click_and_the_rest_zoom() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for i in 0..5 {
            wheel.offer(tab.clone(), 30.0, ms(base, i), None);
        }
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 10), true), (0, 1));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 40), false), (4, 4));
    }

    #[test]
    fn a_page_that_cancels_every_wheel_after_the_first_zooms_only_for_the_first() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        for i in 0..5 {
            wheel.offer(tab.clone(), 30.0, ms(base, i), None);
        }
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 10), false), (1, 1));
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 40), true), (0, 4));
    }

    #[test]
    fn a_reply_spends_only_its_own_tabs_credits_and_stale_ones_are_dropped() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let other = TabId::from("t-2");
        let base = Instant::now();
        wheel.offer(other.clone(), 30.0, base, None);
        wheel.offer(tab.clone(), -30.0, ms(base, 1), None);
        assert_eq!(reply_steps(&mut wheel, &tab, ms(base, 5), false), (-1, 1));
        assert_eq!(
            reply_steps(&mut wheel, &other, ms(base, 600), false),
            (0, 0)
        );
    }

    #[test]
    fn a_reply_carries_the_consent_its_first_click_was_offered_under() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        let then = Consent::from_epoch("scroll-zoom-offer");
        wheel.offer(tab.clone(), 30.0, base, then.clone());
        let redeemed = wheel.redeem(&tab, ms(base, 5)).expect("credit");
        assert!(then.is_some());
        assert_eq!(redeemed.consent, then);
    }

    #[test]
    fn only_steps_that_move_the_zoom_are_counted() {
        assert_eq!(steps_that_change_zoom(1.0, 3), 3);
        assert_eq!(steps_that_change_zoom(4.0, 3), 1);
        assert_eq!(steps_that_change_zoom(0.25, -2), 0);
        assert_eq!(steps_that_change_zoom(1.0, 0), 0);
    }

    #[test]
    fn a_wheel_before_the_page_can_listen_zooms_here_and_never_reaches_the_page() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        assert_eq!(wheel.route(&tab, base), Route::Unarmed);
        wheel.armed_now(tab.clone(), base);
        assert_eq!(wheel.route(&tab, base), Route::Settling);
        assert_eq!(wheel.route(&tab, ms(base, 20)), Route::Settling);
        assert_eq!(
            wheel.route(&tab, base + ARM_SETTLE),
            Route::Page { rearm: false }
        );
        assert_eq!(
            wheel.route(&TabId::from("t-2"), base + ARM_SETTLE),
            Route::Unarmed
        );
    }

    #[test]
    fn a_hold_re_arms_the_page_a_second_after_the_last_push_without_settling_again() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        wheel.armed_now(tab.clone(), base);
        let later = base + REARM_AFTER + Duration::from_millis(1);
        assert_eq!(wheel.route(&tab, later), Route::Page { rearm: true });
        wheel.rearmed(&tab, later);
        assert_eq!(wheel.route(&tab, later), Route::Page { rearm: false });
        wheel.disarm_all();
        assert_eq!(wheel.route(&tab, later), Route::Unarmed);
    }

    #[test]
    fn a_notch_with_command_down_and_every_notch_after_it_zoom_one_step_each() {
        let mut wheel = WheelZoom::default();
        let tab = TabId::from("t-1");
        let base = Instant::now();
        wheel.armed_now(tab.clone(), base);
        let mut steps = 0;
        for at in [0, 8, 16, 24] {
            assert_eq!(wheel.route(&tab, ms(base, at)), Route::Settling);
            steps += wheel.steps(wheel_delta(false, 1.0), false);
        }
        for at in [120, 140] {
            assert_eq!(
                wheel.route(&tab, ms(base, at)),
                Route::Page { rearm: false }
            );
            wheel.offer(tab.clone(), wheel_delta(false, 1.0), ms(base, at), None);
        }
        steps += reply_steps(&mut wheel, &tab, ms(base, 150), false).0;
        steps += reply_steps(&mut wheel, &tab, ms(base, 170), false).0;
        assert_eq!(steps, 6);
    }

    #[test]
    fn a_command_wheel_over_the_inactive_split_pane_zooms_that_pane() {
        use ardia_engine::mock::MockCall;
        use ardia_engine::{BrowserEngine, MockBrowserEngine, TabCommand};
        use ardia_state::actions::{Action, NewTab};
        use ardia_state::model::Orientation;
        use std::sync::Arc;

        let store = Arc::new(crate::test_fixtures::fresh_store(
            ardia_state::ids::IdGen::with_launch("wheel"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        let shared: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(store, shared, crate::CoordinatorConfig::default());
        app.set_waker(|| {});
        app.start();
        let pump = || {
            for _ in 0..12 {
                app.poll_parked();
                if app.pump().rounds == 0 && app.poll_parked() == 0 {
                    break;
                }
            }
        };
        pump();
        let window = app.store().snapshot().window_order[0].clone();
        let open = |url: &str| {
            let tab = app
                .dispatch_action(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(url.into()),
                        ..NewTab::default()
                    },
                })
                .unwrap()
                .tab
                .unwrap();
            pump();
            tab
        };
        let left = open("https://left.example/");
        let right = open("https://right.example/");
        app.dispatch_action(Action::SplitTabs {
            tabs: vec![left.clone(), right.clone()],
            orientation: Orientation::Horizontal,
        })
        .unwrap();
        app.dispatch_action(Action::ActivateTab { tab: left.clone() })
            .unwrap();
        pump();
        let state = app.store().snapshot();
        assert_eq!(
            state.active_tab(window.as_str()).map(|t| t.id.clone()),
            Some(left.clone())
        );
        assert!(state.split_of(left.as_str()).is_some());
        let (left_engine, right_engine) = (
            app.engine_tab(&left).expect("left is live"),
            app.engine_tab(&right).expect("right is live"),
        );
        engine.take_calls();
        let mut wheel = WheelZoom::default();
        let zoomed = scrolled_on(
            &app,
            &mut wheel,
            true,
            false,
            Phase::None,
            false,
            wheel_delta(false, 1.0),
            Some(right.clone()),
        );
        assert!(zoomed, "the wheel over a page zooms");
        let zoom_steps: Vec<_> = engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MockCall::Tab(tab, TabCommand::ZoomStep { direction }) => Some((tab, direction)),
                _ => None,
            })
            .collect();
        assert_eq!(zoom_steps.len(), 1, "{zoom_steps:?}");
        assert_eq!(
            zoom_steps[0].0, right_engine,
            "the pane under the pointer zooms"
        );
        assert_ne!(zoom_steps[0].0, left_engine);
        assert!(
            take_user_zooms(&app.store().snapshot(), &window).contains(&right),
            "the zoom asks the window for its bubble"
        );
        assert!(
            !scrolled_on(
                &app,
                &mut WheelZoom::default(),
                true,
                false,
                Phase::None,
                false,
                wheel_delta(false, 0.0),
                Some(right.clone()),
            ),
            "zero vertical delta never zooms or swallows horizontal scroll"
        );
        let mut armed_wheel = WheelZoom::default();
        armed_wheel.armed_now(right.clone(), Instant::now());
        engine.take_calls();
        assert!(
            !scrolled_on(
                &app,
                &mut armed_wheel,
                true,
                true,
                Phase::Began,
                false,
                wheel_delta(true, 40.0),
                Some(right.clone()),
            ),
            "trackpad gesture with command held does not zoom"
        );
        assert_eq!(
            armed_wheel.route(&right, Instant::now()),
            Route::Unarmed,
            "a non-zooming scroll disarms previously armed tabs"
        );
        let mut phased_mouse = WheelZoom::default();
        assert!(
            phased_mouse.zooms(true, false, Phase::Began, false),
            "a phased non-trackpad mouse zooms on gesture begin"
        );
        assert!(
            phased_mouse.zooms(true, false, Phase::Other, false),
            "a phased non-trackpad mouse zooms during changed events"
        );
        assert!(
            phased_mouse.zooms(true, false, Phase::None, true),
            "a phased non-trackpad mouse zooms during momentum"
        );
        assert!(
            !scrolled_on(
                &app,
                &mut WheelZoom::default(),
                true,
                false,
                Phase::None,
                false,
                wheel_delta(false, 1.0),
                None,
            ),
            "with no page under the pointer the wheel scrolls"
        );
    }

    #[test]
    fn user_zooms_stay_bounded_and_go_to_their_own_window() {
        let mut queue = Vec::new();
        for n in 0..(USER_ZOOMS_KEPT + 8) {
            note_user_zoom(&mut queue, TabId::from(format!("t{n}")));
        }
        note_user_zoom(&mut queue, TabId::from("t9".to_owned()));
        assert_eq!(queue.len(), USER_ZOOMS_KEPT);
        assert_eq!(queue.last(), Some(&TabId::from("t9".to_owned())));
        assert_eq!(
            take_user_zooms_from(
                &mut queue,
                &ardia_state::BrowserState::default(),
                &ardia_state::WindowId::from("w".to_owned())
            ),
            Vec::<TabId>::new()
        );
        assert!(queue.is_empty(), "zooms of closed tabs are dropped");
    }

    #[test]
    fn only_web_and_file_pages_run_the_page_script() {
        assert!(runs_page_script("https://a.example"));
        assert!(runs_page_script("file:///tmp/x.html"));
        assert!(!runs_page_script("ardia://settings"));
        assert!(!runs_page_script(""));
    }
}
