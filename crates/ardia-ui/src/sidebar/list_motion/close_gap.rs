use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, InteractiveElement,
    IntoElement, LayoutId, Pixels, Styled, Window,
};

use super::{SLIDE_MS, slide_progress};
use crate::sidebar::motion_clock;

#[derive(Clone, Copy, Debug)]
struct CloseGap {
    from: f32,
    since: Instant,
}

crate::window::forget::window_state! {
    static CLOSE_GAPS: HashMap<String, CloseGap>;
}

pub(super) fn hold(window: &str, removed: f32) {
    if removed <= 0.5 {
        return;
    }
    let held = close_gap(window);
    CLOSE_GAPS.with(|gaps| {
        gaps.borrow_mut().insert(
            window.to_owned(),
            CloseGap {
                from: held + removed,
                since: motion_clock::now(),
            },
        )
    });
}

pub fn close_gap(window: &str) -> f32 {
    CLOSE_GAPS.with(|gaps| {
        let gaps = gaps.borrow();
        let Some(gap) = gaps.get(window) else {
            return 0.0;
        };
        let elapsed = motion_clock::since(gap.since);
        if elapsed >= Duration::from_millis(SLIDE_MS) {
            return 0.0;
        }
        gap.from * (1.0 - slide_progress(elapsed))
    })
}

pub struct ClosingGap {
    window: String,
    child: Option<AnyElement>,
    held: f32,
}

pub fn closing_gap(window: &str) -> ClosingGap {
    ClosingGap {
        window: window.to_owned(),
        child: None,
        held: 0.0,
    }
}

impl Element for ClosingGap {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.held = if cx.reduce_motion() {
            0.0
        } else {
            close_gap(&self.window)
        };
        let mut child = gpui::div()
            .debug_selector(|| "sidebar-close-gap".into())
            .flex_none()
            .h(Pixels::from(self.held))
            .into_any_element();
        let layout = child.request_layout(window, cx);
        self.child = Some(child);
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        if self.held > 0.0 {
            window.request_animation_frame();
        }
        if let Some(child) = self.child.as_mut() {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}
