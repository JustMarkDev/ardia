use std::time::Duration;

use gpui::{Div, Hsla, IntoElement, ParentElement, Styled, div, prelude::*};

use crate::look::{Palette, system_increase_contrast};
use crate::primitives::tokens::{Curve, THICK_HAIRLINE, concentric, space, spacing};
use crate::scale::px;

pub const REVEAL_SELECTOR: &str = "reveal-highlight";
pub const REVEAL_IN_MS: f32 = 100.0;
pub const REVEAL_HOLD_MS: f32 = 900.0;
pub const REVEAL_OUT_MS: f32 = 400.0;
pub const REVEAL_MS: u64 = (REVEAL_IN_MS + REVEAL_HOLD_MS + REVEAL_OUT_MS) as u64;

pub fn reveal_outset() -> f32 {
    spacing(space::M)
}

pub fn reveal_inset() -> f32 {
    spacing(space::XS)
}

pub fn reveal_glow(elapsed: Duration) -> f32 {
    let elapsed_ms = elapsed.as_secs_f32() * 1000.0;
    if elapsed_ms < REVEAL_IN_MS {
        Curve::Enter.ease(elapsed_ms / REVEAL_IN_MS)
    } else if elapsed_ms < REVEAL_IN_MS + REVEAL_HOLD_MS {
        1.0
    } else {
        1.0 - Curve::Move.ease((elapsed_ms - REVEAL_IN_MS - REVEAL_HOLD_MS) / REVEAL_OUT_MS)
    }
}

pub fn reveal_relit_at(now: std::time::Instant) -> std::time::Instant {
    now.checked_sub(Duration::from_millis(REVEAL_IN_MS as u64))
        .unwrap_or(now)
}

pub fn reveal_wash(p: &Palette) -> Hsla {
    p.form_accent.opacity(if p.dark { 0.22 } else { 0.16 })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RevealFit {
    Around { corner: f32 },
    Within { corner: f32 },
}

impl RevealFit {
    pub fn offset(self) -> f32 {
        match self {
            RevealFit::Around { .. } => -reveal_outset(),
            RevealFit::Within { .. } => reveal_inset(),
        }
    }

    pub fn corner(self) -> f32 {
        match self {
            RevealFit::Around { corner } => corner.max(0.0) + reveal_outset(),
            RevealFit::Within { corner } => concentric(corner, reveal_inset()),
        }
    }
}

pub fn reveal_layer(fit: RevealFit, glow: f32, p: &Palette) -> Option<Div> {
    (glow > 0.0).then(|| {
        let offset = px(fit.offset());
        div()
            .debug_selector(|| REVEAL_SELECTOR.into())
            .absolute()
            .top(offset)
            .left(offset)
            .right(offset)
            .bottom(offset)
            .rounded(px(fit.corner()))
            .bg(reveal_wash(p).opacity(glow))
            .when(system_increase_contrast(), |this| {
                this.border(px(THICK_HAIRLINE))
                    .border_color(p.form_accent.opacity(glow))
            })
    })
}

pub fn reveal_highlight(content: impl IntoElement, fit: RevealFit, glow: f32, p: &Palette) -> Div {
    div()
        .relative()
        .children(reveal_layer(fit, glow, p))
        .child(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitives::tokens::radius;

    #[test]
    fn the_glow_rises_holds_and_fades_out_within_the_reveal() {
        let at = |ms: u64| reveal_glow(Duration::from_millis(ms));
        assert_eq!(at(0), 0.0);
        assert!(at(50) > 0.8);
        assert_eq!(at(500), 1.0);
        assert!((at(1_200) - 0.5).abs() < 1e-4);
        assert_eq!(at(1_400), 0.0);
        assert_eq!(at(5_000), 0.0);
        assert_eq!(REVEAL_MS, 1_400);
    }

    #[test]
    fn a_relit_reveal_starts_at_full_glow() {
        let now = std::time::Instant::now() + Duration::from_secs(1);
        assert_eq!(reveal_glow(now - reveal_relit_at(now)), 1.0);
    }

    #[test]
    fn around_outsets_concentrically_and_within_insets_concentrically() {
        let around = RevealFit::Around {
            corner: radius::card(),
        };
        assert_eq!(around.offset(), -reveal_outset());
        assert_eq!(concentric(around.corner(), reveal_outset()), radius::card());
        let within = RevealFit::Within {
            corner: radius::card(),
        };
        assert_eq!(within.offset(), reveal_inset());
        assert_eq!(within.corner(), concentric(radius::card(), reveal_inset()));
    }
}
