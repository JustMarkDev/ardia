use std::ffi::{CStr, c_char, c_void};
use std::sync::{Mutex, OnceLock, Weak};

use ardia_state::TabId;
use dispatch2::{DispatchQoS, DispatchQueue, DispatchRetained, GlobalQueueIdentifier};

use crate::coordinator::AppCoordinator;
use crate::platform::scroll_zoom_device_kinds::{DeviceKinds, answer, trackpad_without_waiting};
use crate::scroll_zoom::{Phase, Scroll, ScrollDevice, arm, coordinator, scrolled, wheel_delta};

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

pub(crate) fn tab_under_event(event: &objc2_app_kit::NSEvent) -> Option<TabId> {
    let (window, point) = event_window_and_point(event)?;
    tab_in_window(&window, point)
}

fn tab_under_mouse() -> Option<TabId> {
    use objc2::{class, msg_send};
    use objc2_foundation::NSPoint;

    let screen: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    let (window, at) = window_and_point_at_screen(screen)?;
    tab_in_window(&window, at)
}

pub(crate) fn page_tab_under(event: &objc2_app_kit::NSEvent) -> Option<TabId> {
    hits_page(event).then(|| tab_under_event(event)).flatten()
}

fn hits_page(event: &objc2_app_kit::NSEvent) -> bool {
    page_view_under(event).is_some()
}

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

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IORegistryEntryIDMatching(entry_id: u64) -> *mut c_void;
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(main_port: u32, matching: *mut c_void) -> u32;
    fn IOServiceGetMatchingServices(main_port: u32, matching: *mut c_void, found: *mut u32) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IORegistryEntryGetRegistryEntryID(entry: u32, entry_id: *mut u64) -> i32;
    fn IOObjectGetClass(object: u32, class_name: *mut c_char) -> i32;
    fn IORegistryEntryGetParentEntry(entry: u32, plane: *const c_char, parent: *mut u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
}

fn known_kinds() -> &'static Mutex<DeviceKinds> {
    static KINDS: OnceLock<Mutex<DeviceKinds>> = OnceLock::new();
    KINDS.get_or_init(Mutex::default)
}

fn registry_queue() -> &'static DispatchQueue {
    static QUEUE: OnceLock<DispatchRetained<DispatchQueue>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let utility = DispatchQueue::global_queue(GlobalQueueIdentifier::QualityOfService(
            DispatchQoS::Utility,
        ));
        DispatchQueue::new_with_target("ardia.scroll-zoom.hid-devices", None, Some(&utility))
    })
}

fn trackpad_above(mut entry: u32) -> bool {
    let mut trackpad = false;
    let mut depth = 0;
    while entry != 0 && depth < 4 {
        let mut name = [0 as c_char; 128];
        if unsafe { IOObjectGetClass(entry, name.as_mut_ptr()) } == 0 {
            let class = unsafe { CStr::from_ptr(name.as_ptr()) }.to_string_lossy();
            if class.contains("Trackpad") {
                trackpad = true;
            }
            if trackpad || class.contains("EventDriver") {
                break;
            }
        }
        let mut parent = 0u32;
        if unsafe { IORegistryEntryGetParentEntry(entry, c"IOService".as_ptr(), &mut parent) } != 0
        {
            parent = 0;
        }
        unsafe { IOObjectRelease(entry) };
        entry = parent;
        depth += 1;
    }
    if entry != 0 {
        unsafe { IOObjectRelease(entry) };
    }
    trackpad
}

fn sender_walks_to_trackpad(sender: u64) -> bool {
    let matching = unsafe { IORegistryEntryIDMatching(sender) };
    if matching.is_null() {
        return false;
    }
    trackpad_above(unsafe { IOServiceGetMatchingService(0, matching) })
}

fn hid_event_service_kinds() -> Vec<(u64, bool)> {
    let mut kinds = Vec::new();
    let matching = unsafe { IOServiceMatching(c"IOHIDEventService".as_ptr()) };
    if matching.is_null() {
        return kinds;
    }
    let mut services = 0u32;
    if unsafe { IOServiceGetMatchingServices(0, matching, &mut services) } != 0 {
        return kinds;
    }
    let mut entry = unsafe { IOIteratorNext(services) };
    while entry != 0 {
        let mut sender = 0u64;
        let named = unsafe { IORegistryEntryGetRegistryEntryID(entry, &mut sender) } == 0;
        let trackpad = trackpad_above(entry);
        if named && sender != 0 {
            kinds.push((sender, trackpad));
        }
        entry = unsafe { IOIteratorNext(services) };
    }
    unsafe { IOObjectRelease(services) };
    kinds
}

fn warm_device_kinds() {
    registry_queue().exec_async(|| {
        for (sender, trackpad) in hid_event_service_kinds() {
            answer(known_kinds(), sender, trackpad);
        }
    });
}

fn from_trackpad(event: &objc2_app_kit::NSEvent) -> bool {
    type CopyHidFn = unsafe extern "C" fn(*const c_void) -> *const c_void;
    type SenderIdFn = unsafe extern "C" fn(*const c_void) -> u64;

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
    trackpad_without_waiting(known_kinds(), sender, || {
        registry_queue().exec_async(move || {
            answer(known_kinds(), sender, sender_walks_to_trackpad(sender));
        });
    })
}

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
    warm_device_kinds();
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
                let precise = shown.hasPreciseScrollingDeltas();
                let delta = wheel_delta(precise, shown.scrollingDeltaY());
                let pointer = if command && hits_page(shown) {
                    tab_under_event(shown)
                } else {
                    None
                };
                let scroll = Scroll {
                    command,
                    device: if trackpad {
                        ScrollDevice::Trackpad
                    } else if precise {
                        ScrollDevice::Precise
                    } else {
                        ScrollDevice::Notched
                    },
                    phase,
                    momentum,
                    at: std::time::Duration::try_from_secs_f64(shown.timestamp())
                        .unwrap_or_default(),
                };
                if scrolled(scroll, delta, pointer) {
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

#[cfg(test)]
mod tests {
    use super::{from_trackpad, hid_event_service_kinds, sender_walks_to_trackpad};

    #[test]
    fn every_warmed_hid_service_classifies_the_same_as_a_walk_from_its_sender_id() {
        for (sender, trackpad) in hid_event_service_kinds() {
            assert_eq!(sender_walks_to_trackpad(sender), trackpad, "{sender:#x}");
        }
    }

    #[test]
    fn a_native_scroll_event_without_a_device_can_be_classified() {
        use objc2_app_kit::NSEvent;
        use objc2_core_graphics::{CGEvent, CGScrollEventUnit};

        let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 2, 0, 30, 0)
            .expect("scroll event");
        let event = NSEvent::eventWithCGEvent(&event).expect("AppKit scroll event");
        assert!(!from_trackpad(&event));
    }
}
