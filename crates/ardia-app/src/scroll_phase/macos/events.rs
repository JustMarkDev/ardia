use std::ffi::c_void;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventPhase};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{CGEvent, CGEventField, CGScrollEventUnit};
use objc2_foundation::NSPoint;

const CG_SCROLL_PHASE_CANCELLED: i64 = 8;
const CG_MOMENTUM_PHASE_NONE: i64 = 0;
const CG_MOMENTUM_PHASE_BEGAN: i64 = 1;
const CG_EVENT_WINDOW_NUMBER_FIELD: u32 = 51;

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
    CGEvent::set_integer_value_field(Some(&cg), CGEventField::ScrollWheelEventPointDeltaAxis1, 0);
    CGEvent::set_integer_value_field(Some(&cg), CGEventField::ScrollWheelEventPointDeltaAxis2, 0);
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
    if event.phase() != NSEventPhase::Cancelled || event.momentumPhase() != NSEventPhase::empty() {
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
    if event.phase() != NSEventPhase::Cancelled || event.momentumPhase() != NSEventPhase::Began {
        return None;
    }
    Some(event)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_app_kit::NSEventType;

    #[test]
    fn cancel_event_has_continuous_cancelled_phase_and_zero_deltas() {
        let event = build_cancel_scroll_cgevent(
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

    #[test]
    fn teardown_event_carries_cancelled_phase_and_momentum_began() {
        let event = build_teardown_scroll_cgevent(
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
}
