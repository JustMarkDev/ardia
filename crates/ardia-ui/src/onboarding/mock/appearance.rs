use super::*;
use crate::primitives::glass::{GlassState, control_glass_of, control_glass_tint_of};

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
        self.paint_surface(fill(), radius)
    }

    pub(super) fn paint_surface(self, el: Div, radius: f32) -> Div {
        let t = &self.look.t;
        let el = el.rounded(px(radius * self.g.s));
        if let Some(amount) = self.glass_tint {
            let tint =
                control_glass_tint_of(t.pinned_resting, self.look.hue, GlassState::Rest, amount);
            el.child(control_glass_of(
                tint,
                self.look.dark,
                radius * self.g.s,
                None,
            ))
            .debug_selector(|| "onboarding-preview-glass".into())
        } else {
            el.debug_selector(|| "onboarding-preview-classic".into())
                .bg(c(t.pinned_resting))
                .border(px(0.5))
                .border_color(c(t.pinned_resting_stroke))
        }
    }
}

pub(super) fn sidebar_rows_offset(addr: f32) -> f32 {
    let toolbar_top = ardia_theme::layout::sidebar::first_row_top(false, LIGHTS_STRIP);
    toolbar_top + (ROW_TOP_WITH_FIELD - toolbar_top) * addr - ROW_TOP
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
    fn toolbar_sidebar_rows_match_the_preview_lights() {
        assert_eq!(ROW_TOP + sidebar_rows_offset(0.0), 44.75);
        assert_eq!(ROW_TOP + sidebar_rows_offset(1.0), ROW_TOP_WITH_FIELD);
    }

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
