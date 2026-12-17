use gpui::{
    AnyElement, App, Bounds, Element, FadeEdge, FadeMask, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window, point, size,
};

use crate::scale::px;

pub const EDGE_FADE_WIDTH: f32 = 88.0;
pub const EDGE_FADE_FLOOR: f32 = 0.25;
pub const EDGE_FADE_LEAD_FLOOR: f32 = 0.0;
pub const EDGE_FADE_ONSET: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeFadeLook {
    pub width: f32,
    pub floor: f32,
    pub lead_floor: f32,
    pub onset: f32,
}

impl Default for EdgeFadeLook {
    fn default() -> Self {
        EdgeFadeLook {
            width: EDGE_FADE_WIDTH,
            floor: EDGE_FADE_FLOOR,
            lead_floor: EDGE_FADE_LEAD_FLOOR,
            onset: EDGE_FADE_ONSET,
        }
    }
}

impl EdgeFadeLook {
    pub fn edge_alpha(&self, edge: FadeEdge, strength: f32) -> f32 {
        let floor = match edge {
            FadeEdge::Leading | FadeEdge::Top => self.lead_floor,
            FadeEdge::Trailing | FadeEdge::Bottom => self.floor,
        };
        1.0 - (1.0 - floor) * strength.clamp(0.0, 1.0)
    }

    pub fn mask(&self, bounds: Bounds<Pixels>, edge: FadeEdge, strength: f32) -> Option<FadeMask> {
        let extent = f32::from(match edge {
            FadeEdge::Leading | FadeEdge::Trailing => bounds.size.width,
            FadeEdge::Top | FadeEdge::Bottom => bounds.size.height,
        });
        ramp_mask(
            bounds,
            edge,
            self.width.min(extent / 2.0),
            self.edge_alpha(edge, strength),
        )
    }
}

pub fn ramp_mask(
    bounds: Bounds<Pixels>,
    edge: FadeEdge,
    ramp: f32,
    edge_alpha: f32,
) -> Option<FadeMask> {
    let extent = f32::from(match edge {
        FadeEdge::Leading | FadeEdge::Trailing => bounds.size.width,
        FadeEdge::Top | FadeEdge::Bottom => bounds.size.height,
    });
    if edge_alpha >= 1.0 || extent <= 0.0 || ramp <= 0.0 {
        return None;
    }
    let edge_alpha = edge_alpha.max(0.0);
    let length = ramp / (1.0 - edge_alpha);
    let beyond = px(edge_alpha * length);
    let (origin, grown) = match edge {
        FadeEdge::Leading => (
            point(bounds.origin.x - beyond, bounds.origin.y),
            size(bounds.size.width + beyond, bounds.size.height),
        ),
        FadeEdge::Trailing => (
            bounds.origin,
            size(bounds.size.width + beyond, bounds.size.height),
        ),
        FadeEdge::Top => (
            point(bounds.origin.x, bounds.origin.y - beyond),
            size(bounds.size.width, bounds.size.height + beyond),
        ),
        FadeEdge::Bottom => (
            bounds.origin,
            size(bounds.size.width, bounds.size.height + beyond),
        ),
    };
    Some(FadeMask {
        bounds: Bounds::new(origin, grown),
        edge,
        length: px(length),
    })
}

pub struct ScrollEdges {
    child: AnyElement,
    scroll: gpui::ScrollHandle,
    top: Pixels,
    bottom: Pixels,
    canvas: gpui::Hsla,
    high_contrast: bool,
}

pub fn scroll_edges(
    child: impl IntoElement,
    scroll: &gpui::ScrollHandle,
    top: Pixels,
    bottom: Pixels,
    canvas: gpui::Hsla,
    high_contrast: bool,
) -> ScrollEdges {
    ScrollEdges {
        child: child.into_any_element(),
        scroll: scroll.clone(),
        top,
        bottom,
        canvas,
        high_contrast,
    }
}

pub const SCRIM_STRENGTH: f32 = 0.94;
pub const SCRIM_HOLD: f32 = 0.7;

pub fn scrim_alpha_at(fraction: f32, high_contrast: bool) -> f32 {
    let strength = if high_contrast { 1. } else { SCRIM_STRENGTH };
    let fade = ((fraction - SCRIM_HOLD) / (1. - SCRIM_HOLD)).clamp(0., 1.);
    strength * (1. - fade)
}

fn edge_depths(offset: Pixels, max: Pixels, top: Pixels, bottom: Pixels) -> (Pixels, Pixels) {
    let scrolled = (-offset).clamp(Pixels::ZERO, max.max(Pixels::ZERO));
    (
        scrolled.min(top),
        (max - scrolled).max(Pixels::ZERO).min(bottom),
    )
}

impl Element for ScrollEdges {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let (top, bottom) = edge_depths(
            self.scroll.offset().y,
            self.scroll.max_offset().y,
            self.top,
            self.bottom,
        );
        let radius = if self.high_contrast {
            Pixels::ZERO
        } else {
            px(super::tokens::space::XS)
        };
        window.with_scroll_blur(bounds, top, bottom, radius, |window| {
            self.child.paint(window, cx)
        });
        for (origin, depth, angle) in [
            (bounds.top(), top, 180.),
            (bounds.bottom() - bottom, bottom, 0.),
        ] {
            if depth <= Pixels::ZERO {
                continue;
            }
            let area = Bounds::new(point(bounds.left(), origin), size(bounds.size.width, depth));
            let color = self.canvas;
            let fill = gpui::linear_gradient(
                angle,
                gpui::linear_color_stop(
                    color.opacity(scrim_alpha_at(0., self.high_contrast)),
                    if angle == 180. { SCRIM_HOLD } else { 0. },
                ),
                gpui::linear_color_stop(color.opacity(0.), 1.),
            );
            window.paint_quad(gpui::fill(area, fill));
        }
    }
}

pub struct EdgeFade {
    child: AnyElement,
    look: EdgeFadeLook,
    vertical: bool,
    start: f32,
    end: f32,
    clipped_lead: f32,
}

pub fn edge_fade(child: impl IntoElement, start: f32, end: f32, clipped_lead: f32) -> EdgeFade {
    EdgeFade {
        child: child.into_any_element(),
        look: EdgeFadeLook::default(),
        vertical: false,
        start,
        end,
        clipped_lead: clipped_lead.max(0.0),
    }
}

impl EdgeFade {
    pub fn look(mut self, look: EdgeFadeLook) -> Self {
        self.look = look;
        self
    }

    pub fn vertical(mut self) -> Self {
        self.vertical = true;
        self
    }

    fn shown(&self, bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let hidden = px(self.clipped_lead);
        if self.vertical {
            Bounds::new(
                point(bounds.origin.x, bounds.origin.y + hidden),
                size(
                    bounds.size.width,
                    (bounds.size.height - hidden).max(Pixels::ZERO),
                ),
            )
        } else {
            Bounds::new(
                point(bounds.origin.x + hidden, bounds.origin.y),
                size(
                    (bounds.size.width - hidden).max(Pixels::ZERO),
                    bounds.size.height,
                ),
            )
        }
    }

    fn edges(&self) -> (FadeEdge, FadeEdge) {
        if self.vertical {
            (FadeEdge::Top, FadeEdge::Bottom)
        } else {
            (FadeEdge::Leading, FadeEdge::Trailing)
        }
    }
}

impl Element for EdgeFade {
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
        let (lead, trail) = self.edges();
        let lead = self.look.mask(self.shown(bounds), lead, self.start);
        let trail = self.look.mask(bounds, trail, self.end);
        let child = &mut self.child;
        let mut paint_trail = |window: &mut Window, cx: &mut App| match trail {
            Some(mask) => window.with_fade_mask(mask, |window| child.paint(window, cx)),
            None => child.paint(window, cx),
        };
        match lead {
            Some(mask) => window.with_fade_mask(mask, |window| paint_trail(window, cx)),
            None => paint_trail(window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_edges_follow_the_current_viewport_in_both_directions() {
        let depths = |offset, max| edge_depths(px(offset), px(max), px(52.), px(40.));
        assert_eq!(depths(0., 0.), (px(0.), px(0.)));
        assert_eq!(depths(0., 250.), (px(0.), px(40.)));
        assert_eq!(depths(-100., 250.), (px(52.), px(40.)));
        assert_eq!(depths(-230., 250.), (px(52.), px(20.)));
        assert_eq!(depths(-250., 250.), (px(52.), px(0.)));
        assert_eq!(depths(-300., 0.), (px(0.), px(0.)));
    }

    fn ramp_alpha(mask: &FadeMask, x: f32) -> f32 {
        let end = f32::from(match mask.edge {
            FadeEdge::Trailing => mask.bounds.right(),
            _ => mask.bounds.left(),
        });
        let remaining = match mask.edge {
            FadeEdge::Trailing => end - x,
            _ => x - end,
        };
        (remaining / f32::from(mask.length)).clamp(0.0, 1.0)
    }

    fn strip() -> Bounds<Pixels> {
        Bounds::new(point(px(10.), px(0.)), size(px(400.), px(30.)))
    }

    #[test]
    fn full_strength_edges_sink_to_the_floor_and_reach_full_ink_after_the_fade_width() {
        let look = EdgeFadeLook::default();
        let trail = look.mask(strip(), FadeEdge::Trailing, 1.0).unwrap();
        assert!((ramp_alpha(&trail, 410.0) - EDGE_FADE_FLOOR).abs() < 1e-4);
        assert!((ramp_alpha(&trail, 410.0 - EDGE_FADE_WIDTH) - 1.0).abs() < 1e-4);
        let mid = ramp_alpha(&trail, 410.0 - EDGE_FADE_WIDTH / 2.0);
        assert!((mid - (1.0 + EDGE_FADE_FLOOR) / 2.0).abs() < 1e-4);
        let lead = look.mask(strip(), FadeEdge::Leading, 0.5).unwrap();
        assert!((ramp_alpha(&lead, 10.0) - look.edge_alpha(FadeEdge::Leading, 0.5)).abs() < 1e-4);
        assert!((ramp_alpha(&lead, 98.0) - 1.0).abs() < 1e-4);
    }

    #[test]
    fn quiet_edges_and_narrow_views_follow_the_gradient_stops() {
        let look = EdgeFadeLook::default();
        assert!(look.mask(strip(), FadeEdge::Leading, 0.0).is_none());
        let narrow = Bounds::new(point(px(0.), px(0.)), size(px(100.), px(30.)));
        let trail = look.mask(narrow, FadeEdge::Trailing, 1.0).unwrap();
        assert!((ramp_alpha(&trail, 50.0) - 1.0).abs() < 1e-4);
        assert!((ramp_alpha(&trail, 100.0) - EDGE_FADE_FLOOR).abs() < 1e-4);
    }
}
