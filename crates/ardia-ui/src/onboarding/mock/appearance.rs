use super::*;
use crate::primitives::glass::{
    CONTROL_GLASS_STRENGTH, GlassState, control_glass_tint_of, surface_glass,
};

pub(super) fn glass_tint(settings: &Settings) -> Option<f32> {
    crate::look::glass_shown(settings, crate::look::liquid_glass_available()).then_some(
        if settings.glass_tint_with_theme {
            settings.glass_tint_amount as f32
        } else {
            0.0
        },
    )
}

impl Kit<'_> {
    pub(super) fn surface(self, radius: f32) -> Div {
        let t = &self.look.t;
        let radius = radius * self.g.s;
        if let Some(amount) = self.glass_tint {
            let fill = control_glass_tint_of(t.pinned_resting, t.accent, GlassState::Rest, amount);
            surface_glass(
                fill.with_alpha(fill.a * CONTROL_GLASS_STRENGTH),
                self.look.dark,
                radius,
            )
            .debug_selector(|| "onboarding-preview-glass".into())
        } else {
            fill()
                .debug_selector(|| "onboarding-preview-classic".into())
                .rounded(px(radius))
                .bg(c(t.pinned_resting))
                .border(px(0.5))
                .border_color(c(t.pinned_resting_stroke))
        }
    }
}

pub(super) fn address_frame(card: Rect, v: &Values, scale: f32) -> Rect {
    let border = FRAME_BORDER / scale;
    let crumb = CRUMB_X + (TOP_CRUMB_X - CRUMB_X) * v.lay;
    let slide = |from: f32, to: f32| from + (to - from) * v.addr;
    Rect::new(
        slide(card.x + border + crumb - FIELD_CRUMB.x, FIELD.x),
        slide(card.y + border + NAV_CENTER - NAV_RADIUS, FIELD.y),
        slide(320.0, FIELD.w),
        slide(NAV_RADIUS * 2.0, FIELD.h),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_controls_have_even_clearance_in_both_layouts() {
        for width in [420., 760.] {
            let g = Geo::of(width, width / 1.42);
            for top in [false, true] {
                let card = rest_card(g, top, CARD_INSET);
                let v = Values {
                    lay: if top { 1. } else { 0. },
                    addr: 0.,
                    site: 0.,
                };
                let field = address_frame(card, &v, g.s);
                let border = FRAME_BORDER / g.s;
                let last = TOOLBAR_ICONS[if top { 2 } else { 3 }];
                let gap = field.x - (card.x + border + last + NAV_RADIUS);
                assert!((gap - NAV_GAP).abs() < 0.01);
                assert!((field.y + field.h / 2. - card.y - border - NAV_CENTER).abs() < 0.01);
                assert!(field.y + field.h < card.y + TOOLBAR_H);
                assert!(field.x + field.w < card.x + card.w);
            }
        }
    }
}
