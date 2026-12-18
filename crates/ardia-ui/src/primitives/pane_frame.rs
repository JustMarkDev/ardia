use crate::window::layout::{ChromeLayout, Rect};

#[derive(Clone, Copy)]
pub struct PaneFrame {
    pub viewport: [f32; 2],
    pub toolbar: f32,
    window_edge_radius: f32,
    pub framed: bool,
    radius: f32,
}

impl PaneFrame {
    pub fn new(layout: &ChromeLayout) -> Self {
        Self {
            viewport: [layout.width, layout.height],
            toolbar: layout.toolbar.max(0.0),
            window_edge_radius: layout.window_edge_radius,
            framed: layout.frame.inset > 0.0,
            radius: layout.frame.radius,
        }
    }

    pub fn corners(self, area: Rect, rect: Rect, outset: f32) -> gpui::Corners<f32> {
        pane_corners(
            Rect::new(area.x + rect.x, area.y + rect.y, rect.w, rect.h),
            self.viewport,
            self.window_edge_radius,
            self.framed,
            self.radius,
            outset,
        )
    }
}

pub fn pane_card_in_page(rect: Rect, toolbar: f32) -> Rect {
    if rect.y <= 0.5 {
        Rect::new(rect.x, -toolbar, rect.w, rect.bottom() + toolbar)
    } else {
        rect
    }
}

pub fn pane_corners(
    ring: Rect,
    window: [f32; 2],
    window_edge_radius: f32,
    framed: bool,
    radius: f32,
    outset: f32,
) -> gpui::Corners<f32> {
    if framed {
        let r = if radius > 0.0 { radius + outset } else { 0.0 };
        return gpui::Corners {
            top_left: r,
            top_right: r,
            bottom_left: r,
            bottom_right: r,
        };
    }
    let r = window_edge_radius.max(0.0);
    let touches = |a: f32, b: f32| (a - b).abs() < 0.5;
    let left = touches(ring.x, 0.0);
    let top = touches(ring.y, 0.0);
    let right = touches(ring.x + ring.w, window[0]);
    let bottom = touches(ring.y + ring.h, window[1]);
    let at = |a: bool, b: bool| if a && b { r } else { 0.0 };
    gpui::Corners {
        top_left: at(left, top),
        top_right: at(right, top),
        bottom_left: at(left, bottom),
        bottom_right: at(right, bottom),
    }
}
