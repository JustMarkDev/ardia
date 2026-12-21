use ardia_ui::window::swipe_overlay::{DetentWeight, SwipeHaptic};
use ardia_ui::window::swipe_tracker::ScrollInput;
use gpui::ScrollPhase;

use crate::page_swipe::{on_discrete_swipe, on_scroll_event};

#[path = "actuator.rs"]
mod actuator;

pub fn detent(fallback: SwipeHaptic, weight: DetentWeight) {
    if !actuator::click(weight) {
        haptic(fallback);
    }
}

pub fn haptic(pattern: SwipeHaptic) {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};
    const GENERIC: isize = 0;
    const ALIGNMENT: isize = 1;
    const LEVEL_CHANGE: isize = 2;
    const DEFAULT_TIME: usize = 0;
    const NOW: usize = 1;
    let (kind, time) = match pattern {
        SwipeHaptic::LevelChange => (LEVEL_CHANGE, DEFAULT_TIME),
        SwipeHaptic::Alignment => (ALIGNMENT, NOW),
        SwipeHaptic::Generic => (GENERIC, NOW),
    };
    let Some(class) = AnyClass::get(c"NSHapticFeedbackManager") else {
        return;
    };
    let performer: *mut AnyObject = unsafe { msg_send![class, defaultPerformer] };
    if performer.is_null() {
        return;
    }
    let _: () =
        unsafe { msg_send![performer, performFeedbackPattern: kind, performanceTime: time] };
}

pub(crate) fn system_swipe_enabled() -> bool {
    use objc2::{class, msg_send};
    unsafe { msg_send![class!(NSEvent), isSwipeTrackingFromScrollEventsEnabled] }
}

pub fn phase_of(raw: usize) -> ScrollPhase {
    const BEGAN: usize = 1;
    const STATIONARY: usize = 2;
    const CHANGED: usize = 4;
    const ENDED: usize = 8;
    const CANCELLED: usize = 16;
    const MAY_BEGIN: usize = 32;
    if raw & MAY_BEGIN != 0 {
        ScrollPhase::MayBegin
    } else if raw & BEGAN != 0 {
        ScrollPhase::Began
    } else if raw & ENDED != 0 {
        ScrollPhase::Ended
    } else if raw & CANCELLED != 0 {
        ScrollPhase::Cancelled
    } else if raw & CHANGED != 0 {
        ScrollPhase::Changed
    } else if raw & STATIONARY != 0 {
        ScrollPhase::Stationary
    } else {
        ScrollPhase::None
    }
}

pub(crate) fn install_monitor() {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_app_kit::{NSEvent, NSEventType};
    use objc2_foundation::NSPoint;

    fn hit_chain(window: &AnyObject, location: NSPoint) -> Vec<u64> {
        let content: *mut AnyObject = unsafe { msg_send![window, contentView] };
        if content.is_null() {
            return Vec::new();
        }
        let frame: *mut AnyObject = unsafe { msg_send![content, superview] };
        let root = if frame.is_null() { content } else { frame };
        let mut view: *mut AnyObject = unsafe { msg_send![root, hitTest: location] };
        let mut chain = Vec::new();
        while !view.is_null() && chain.len() < 64 {
            chain.push(view as usize as u64);
            view = unsafe { msg_send![view, superview] };
        }
        chain
    }

    let handler = RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
        let shown = unsafe { event.as_ref() };
        let kind = shown.r#type();
        if kind != NSEventType::ScrollWheel && kind != NSEventType::Swipe {
            return event.as_ptr();
        }
        let window: Option<Retained<AnyObject>> = unsafe { msg_send![shown, window] };
        let Some(window) = window else {
            return event.as_ptr();
        };
        let location = shown.locationInWindow();
        let swallow = if kind == NSEventType::Swipe {
            let dx = shown.deltaX() as f32;
            on_discrete_swipe(&hit_chain(&window, location), dx)
        } else {
            let phase = phase_of(shown.phase().0);
            let input = ScrollInput {
                phase,
                momentum: phase_of(shown.momentumPhase().0),
                dx: shown.scrollingDeltaX() as f32,
                dy: shown.scrollingDeltaY() as f32,
                precise: shown.hasPreciseScrollingDeltas(),
                time: shown.timestamp(),
            };
            let chain = if phase == ScrollPhase::Began {
                hit_chain(&window, location)
            } else {
                Vec::new()
            };
            on_scroll_event(&chain, input)
        };
        if swallow {
            std::ptr::null_mut()
        } else {
            event.as_ptr()
        }
    });
    let mask: u64 = (1 << NSEventType::ScrollWheel.0) | (1 << NSEventType::Swipe.0);
    let monitor: Option<Retained<AnyObject>> = unsafe {
        msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
    };
    std::mem::forget(monitor);
    std::mem::forget(handler);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_phase_bits_map_to_scroll_phases() {
        assert_eq!(phase_of(0), ScrollPhase::None);
        assert_eq!(phase_of(1), ScrollPhase::Began);
        assert_eq!(phase_of(4), ScrollPhase::Changed);
        assert_eq!(phase_of(8), ScrollPhase::Ended);
        assert_eq!(phase_of(16), ScrollPhase::Cancelled);
        assert_eq!(phase_of(32), ScrollPhase::MayBegin);
        assert_eq!(phase_of(2), ScrollPhase::Stationary);
    }
}
