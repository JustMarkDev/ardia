use ardia_state::TabId;
use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    Window, point,
};

use super::{drawn_over, jumping, opening, push_above};

pub struct Revealing {
    key: (String, TabId),
    always: bool,
    child: AnyElement,
}

pub fn revealing(window: &str, tab: &TabId, child: AnyElement) -> Revealing {
    Revealing {
        key: (window.to_owned(), tab.clone()),
        always: false,
        child,
    }
}

pub fn emerging(window: &str, child: AnyElement) -> Revealing {
    Revealing {
        key: (window.to_owned(), TabId::from("~emerging")),
        always: true,
        child,
    }
}

pub const REVEAL_MASK_REACH: f32 = 10_000.0;

impl Element for Revealing {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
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
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.always && !jumping(&self.key) && !opening(&self.key) {
            self.child.paint(window, cx);
            return;
        }
        let reach = if self.always { drawn_over } else { push_above };
        paint_above_rows_sliding_under(&self.key.0, reach, bounds, &mut self.child, window, cx);
    }
}

fn paint_above_rows_sliding_under(
    list: &str,
    reach: fn(&str, f32, f32, f32) -> f32,
    bounds: Bounds<Pixels>,
    child: &mut AnyElement,
    window: &mut Window,
    cx: &mut App,
) {
    let push = reach(
        list,
        f32::from(bounds.left()),
        f32::from(bounds.right()),
        f32::from(bounds.bottom()),
    );
    if push >= 0.0 {
        child.paint(window, cx);
        return;
    }
    window.request_animation_frame();
    let shown = (f32::from(bounds.size.height) + push).max(0.0);
    let reach = Pixels::from(REVEAL_MASK_REACH);
    let mask = Bounds::new(
        point(bounds.origin.x - reach, bounds.origin.y - reach),
        gpui::size(bounds.size.width + reach * 2.0, Pixels::from(shown) + reach),
    );
    window.with_content_mask(Some(gpui::ContentMask { bounds: mask }), |window| {
        crate::window::parts::paint_under_moving_clip(|| child.paint(window, cx))
    });
}
