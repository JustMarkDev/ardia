use std::time::{Duration, Instant};

use gpui::{AnyElement, App, IntoElement, Styled, Window, div};

use super::Rect;
use crate::primitives::ambient;
use crate::scale::px;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Ring {
    radius: f32,
    color: gpui::Hsla,
    origin: Instant,
}

const RING_OUT: f32 = 3.0;
const RING_WIDTH: f32 = 1.5;
const PULSE_PERIOD: Duration = Duration::from_millis(1100);
const PULSE_LOOP: Duration = PULSE_PERIOD.saturating_mul(2);

fn ring_pulse(t: f32) -> f32 {
    let sine = |t: f32| -(std::f32::consts::PI * t).cos() / 2.0 + 0.5;
    let half = t * 2.0;
    if half < 1.0 {
        sine(half)
    } else {
        1.0 - sine(half - 1.0)
    }
}

pub fn pulse_ring(hole: Rect, radius: f32, color: gpui::Hsla, origin: Instant) -> impl IntoElement {
    let style = gpui::StyleRefinement::default()
        .absolute()
        .left(px(hole.x - RING_OUT))
        .top(px(hole.y - RING_OUT))
        .w(px(hole.w + RING_OUT * 2.0))
        .h(px(hole.h + RING_OUT * 2.0));
    let ring = Ring {
        radius: radius + RING_OUT,
        color,
        origin,
    };
    ambient::isolated("tour-ring", style, ring, draw_ring)
}

fn draw_ring(ring: &Ring, window: &mut Window, cx: &mut App) -> AnyElement {
    let elapsed = ambient::looping("tour-ring", Some(ring.origin), window, cx);
    let pulse = ring_pulse(ambient::phase(elapsed, PULSE_LOOP));
    div()
        .size_full()
        .rounded(px(ring.radius))
        .border(px(RING_WIDTH))
        .border_color(ring.color)
        .opacity(0.45 + 0.55 * pulse)
        .into_any_element()
}
