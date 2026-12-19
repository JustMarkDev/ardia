use super::Phase;

#[cfg(not(kani))]
pub fn gesture_phase(event: &gpui::ScrollEvent, tracking: impl FnOnce() -> bool) -> Option<Phase> {
    use gpui::{ScrollDelta, ScrollPhase, TouchPhase};
    match event.gesture_phase {
        ScrollPhase::MayBegin => Some(Phase::Prepare),
        ScrollPhase::Began => Some(Phase::Started),
        ScrollPhase::Changed | ScrollPhase::Stationary => Some(Phase::Moved),
        ScrollPhase::Ended => Some(Phase::Ended),
        ScrollPhase::Cancelled => Some(Phase::Cancelled),
        ScrollPhase::None => match (event.delta, event.touch_phase) {
            (ScrollDelta::Pixels(_), TouchPhase::Started) => Some(Phase::Started),
            (ScrollDelta::Pixels(_), TouchPhase::Ended) => Some(Phase::Ended),
            (ScrollDelta::Pixels(_), TouchPhase::Cancelled) => Some(Phase::Cancelled),
            (ScrollDelta::Pixels(_), TouchPhase::Moved) if tracking() => Some(Phase::Moved),
            _ => None,
        },
    }
}

pub fn stray_phase(gesture: gpui::ScrollPhase, touch: gpui::TouchPhase) -> Option<Phase> {
    match gesture {
        gpui::ScrollPhase::MayBegin | gpui::ScrollPhase::Began => Some(Phase::Cancelled),
        gpui::ScrollPhase::Changed | gpui::ScrollPhase::Stationary => Some(Phase::Moved),
        gpui::ScrollPhase::Ended => Some(Phase::Ended),
        gpui::ScrollPhase::Cancelled => Some(Phase::Cancelled),
        gpui::ScrollPhase::None => match touch {
            gpui::TouchPhase::Ended => Some(Phase::Ended),
            gpui::TouchPhase::Cancelled => Some(Phase::Cancelled),
            _ => None,
        },
    }
}
