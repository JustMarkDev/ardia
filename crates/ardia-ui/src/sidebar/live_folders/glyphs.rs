use std::time::Duration;

use gpui::{Animation, AnimationExt, AnyElement, Hsla, IntoElement, ParentElement, Styled, div};

use super::rows::{Completion, PrBadge};
use super::{LiveColors, SPINNER_PERIOD_MS};
use crate::icon_picker::symbols::SymbolWeight;
use crate::primitives::icons::{Icon, symbol_icon};
use crate::scale::px;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub symbol: &'static str,
    pub fallback: Icon,
}

pub const fn sf(symbol: &'static str, fallback: Icon) -> Glyph {
    Glyph { symbol, fallback }
}

pub fn completion_glyph(state: Completion, colors: &LiveColors) -> (Glyph, Hsla) {
    match state {
        Completion::Merged => (
            sf("checkmark.circle.fill", Icon::CheckCircleFill),
            colors.merged,
        ),
        Completion::Reviewed => (
            sf("checkmark.circle.fill", Icon::CheckCircleFill),
            colors.success,
        ),
        Completion::Closed => (sf("xmark.circle.fill", Icon::XMark), colors.draft),
    }
}

pub fn badge_look(badge: PrBadge, colors: &LiveColors) -> (Option<Glyph>, Hsla) {
    match badge {
        PrBadge::Conflict => (
            Some(sf("exclamationmark.triangle.fill", Icon::WarningFill)),
            colors.conflict,
        ),
        PrBadge::Failing => (Some(sf("xmark.circle.fill", Icon::XMark)), colors.failure),
        PrBadge::ChangesRequested => (
            Some(sf("arrow.uturn.backward.circle.fill", Icon::Undo)),
            colors.failure,
        ),
        PrBadge::Pending => (None, colors.pending),
        PrBadge::Approved => (
            Some(sf("checkmark.circle.fill", Icon::CheckCircleFill)),
            colors.success,
        ),
        PrBadge::Passed => (Some(sf("checkmark", Icon::Check)), colors.success),
    }
}

pub fn glyph(g: Glyph, side: f32, box_side: f32, color: Hsla, weight: SymbolWeight) -> AnyElement {
    div()
        .flex_none()
        .size(px(box_side))
        .flex()
        .items_center()
        .justify_center()
        .child(symbol_icon(g.symbol, g.fallback, side, color).weight(weight))
        .into_any_element()
}

pub const REFRESH_ARROW_RING_OFFSET: (f32, f32) = (-0.25, 1.3);
pub const SPINNER_BOX: f32 = 14.0;
pub const SPINNER_GLYPH: f32 = 10.0;

pub fn refresh_spinner(g: Glyph, weight: SymbolWeight, color: Hsla) -> AnyElement {
    div()
        .flex_none()
        .size(px(SPINNER_BOX))
        .flex()
        .items_center()
        .justify_center()
        .child(
            symbol_icon(g.symbol, g.fallback, SPINNER_GLYPH, color)
                .weight(weight)
                .spinning(Duration::from_millis(SPINNER_PERIOD_MS)),
        )
        .into_any_element()
}

pub fn refresh_arrow_spinner(color: Hsla) -> AnyElement {
    let (dx, dy) = REFRESH_ARROW_RING_OFFSET;
    div()
        .flex_none()
        .size(px(SPINNER_BOX))
        .relative()
        .left(px(dx))
        .top(px(dy))
        .child(
            div()
                .absolute()
                .left(px(-dx))
                .top(px(-dy))
                .size(px(SPINNER_BOX))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    symbol_icon("arrow.clockwise", Icon::Reload, SPINNER_GLYPH, color)
                        .weight(SymbolWeight::Semibold),
                ),
        )
        .with_animation(
            "live-refresh-spin",
            Animation::new(Duration::from_millis(SPINNER_PERIOD_MS)).repeat(),
            |this, t| this.rotate(gpui::radians(t * std::f32::consts::TAU)),
        )
        .into_any_element()
}
