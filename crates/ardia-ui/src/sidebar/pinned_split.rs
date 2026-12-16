use std::ops::Range;
use std::sync::Arc;

use ardia_state::SplitId;
use ardia_state::settings::SelectedTopApp;
use ardia_state::tabs::Tab;
use ardia_theme::IconTheme;
use ardia_theme::layout::sidebar;
use gpui::{AnyElement, IntoElement, ParentElement, SharedString, Styled, div, prelude::*};

use crate::primitives::controls::shadow;
use crate::primitives::glass::GlassState;
use crate::primitives::glass_states::GLASS_CONTROL_GROUP;
use crate::scale::px;
use crate::sidebar::pinned_grid::{
    glass_ring, glass_selection, selected_tile_look, sized_glass_hue, top_app_look,
};
use crate::sidebar::row_look;
use crate::window::chrome::Chrome;

pub const SPLIT_DIVIDER_WIDTH: f32 = 1.0;
pub const SPLIT_DIVIDER_SHARE: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitSeat {
    pub first: bool,
    pub last: bool,
    pub open: bool,
}

pub fn seat_rounded<E: Styled>(element: E, seat: Option<SplitSeat>, radius: f32) -> E {
    match seat {
        None => element.rounded(px(radius)),
        Some(seat) => {
            let left = if seat.first { radius } else { 0.0 };
            let right = if seat.last { radius } else { 0.0 };
            element
                .rounded_tl(px(left))
                .rounded_bl(px(left))
                .rounded_tr(px(right))
                .rounded_br(px(right))
        }
    }
}

pub fn split_runs<T: PartialEq>(splits: &[Option<T>], columns: usize) -> Vec<Range<usize>> {
    let columns = columns.max(1);
    let mut runs = Vec::new();
    let mut start = 0;
    while start < splits.len() {
        let mut end = start + 1;
        if let Some(split) = &splits[start] {
            while end < splits.len() && end % columns != 0 && splits[end].as_ref() == Some(split) {
                end += 1;
            }
        }
        if end - start > 1 {
            runs.push(start..end);
        }
        start = end;
    }
    runs
}

pub fn draws_selected(in_selection: bool, active: bool, joined: bool) -> bool {
    in_selection && (joined || !active)
}

pub fn card_backed(quiet: bool, open: bool, bare: bool) -> bool {
    quiet || open || !bare
}

pub fn split_bare(c: &Chrome, members: &[Arc<Tab>]) -> bool {
    members
        .iter()
        .all(|tab| row_look::closed_top_app(c.state, tab))
}

pub fn split_card_width(width: f32, gap: f32, span: usize) -> f32 {
    let span = span.max(1) as f32;
    width * span + gap * (span - 1.0)
}

pub fn split_shown(c: &Chrome, split: &SplitId) -> bool {
    c.active.is_some_and(|active| {
        c.state
            .split_of(active.id.as_str())
            .is_some_and(|shown| &shown.id == split)
    })
}

pub fn split_divider(c: &Chrome, gap: f32, backed: bool) -> AnyElement {
    let height = sidebar::pinned_tile_height();
    div()
        .debug_selector(|| "tile-split-divider".into())
        .flex_none()
        .w(px(gap))
        .h(px(height))
        .flex()
        .items_center()
        .justify_center()
        .when(backed, |this| {
            this.child(
                div()
                    .debug_selector(|| "tile-split-divider-line".into())
                    .w(px(SPLIT_DIVIDER_WIDTH))
                    .h(px((height * SPLIT_DIVIDER_SHARE).round()))
                    .rounded_full()
                    .bg(c.p.divider),
            )
        })
        .into_any_element()
}

pub fn split_frame(
    c: &Chrome,
    glass_group: u64,
    split: &SplitId,
    members: &[Arc<Tab>],
    open: bool,
    width: f32,
    cells: Vec<AnyElement>,
) -> AnyElement {
    let p = *c.p;
    let tokens = row_look::tokens_of(c);
    let quiet = row_look::quiet(c);
    let glass = c.look.glass && !quiet;
    let radius = sidebar::PINNED_TILE_RADIUS;
    let height = sidebar::pinned_tile_height();
    let setting = c.state.settings.shown_selected_top_app();
    let bare = split_bare(c, members);
    let backed = card_backed(quiet, open, bare);
    let theme = IconTheme::Default;
    let selection = (open && !quiet).then(|| {
        let look = top_app_look(selected_tile_look(theme, c.look), setting, c.p);
        if glass {
            glass_ring(glass_selection(look), theme)
        } else {
            look
        }
    });
    let rest = if quiet {
        Some(if open {
            tokens.quiet_tile_live
        } else {
            tokens.quiet_tile
        })
    } else if glass || bare || selection.is_some() {
        None
    } else {
        Some(p.pinned_resting)
    };
    let backing = || {
        div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .continuous_corners()
    };
    let selector = format!("tile-split:{}", split.as_str());
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .relative()
        .flex_none()
        .flex()
        .w(px(width))
        .h(px(height))
        .when(glass && backed, |this| {
            this.group(GLASS_CONTROL_GROUP).child(
                crate::primitives::glass_states::grouped_tile_glass(
                    c.look,
                    radius,
                    if open && setting != SelectedTopApp::Outline {
                        GlassState::Active
                    } else {
                        GlassState::Rest
                    },
                    glass_group,
                ),
            )
        })
        .when_some(rest, |this, fill| {
            this.child(backing().bg(fill).when(!quiet, |this| {
                this.border(px(sidebar::PINNED_RESTING_HAIRLINE))
                    .border_color(p.pinned_resting_stroke)
            }))
        })
        .when_some(selection, |this, look| {
            let glow = if look.inner.is_some() {
                vec![shadow(
                    tokens.tile_glow.opacity(if p.dark { 0.15 } else { 0.12 }),
                    0.5,
                    3.,
                )]
            } else {
                Vec::new()
            };
            this.when(glass && setting != SelectedTopApp::Outline, |this| {
                this.child(sized_glass_hue(theme, width, height, radius, p.dark))
            })
            .child(
                backing()
                    .debug_selector(|| "tile-split-lit".into())
                    .shadow(glow)
                    .bg(look.fill)
                    .when_some(look.ring, |this, (color, width)| {
                        this.border(px(width)).border_color(color)
                    })
                    .when_some(look.inner, |this, (color, width)| {
                        this.child(
                            div()
                                .absolute()
                                .inset(px(0.5))
                                .rounded(px(radius - 0.5))
                                .continuous_corners()
                                .border(px(width))
                                .border_color(color),
                        )
                    }),
            )
        })
        .children(cells)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::pinned_grid::{DeviceScale, fitted_grid};

    #[test]
    fn a_multiselected_split_keeps_its_selection_marks_as_pane_focus_moves() {
        let marks = |active: usize| {
            (0..2)
                .map(|pane| draws_selected(true, pane == active, true))
                .collect::<Vec<_>>()
        };
        assert_eq!(marks(0), marks(1));
        assert_eq!(marks(0), vec![true, true]);
        assert!(!draws_selected(true, true, false));
        assert!(draws_selected(true, false, false));
        assert!(!draws_selected(false, false, true));
    }

    #[test]
    fn a_card_with_every_pane_closed_and_no_closed_tiles_has_no_backing() {
        assert!(!card_backed(false, false, true));
        assert!(card_backed(false, true, true));
        assert!(card_backed(false, false, false));
        assert!(card_backed(true, false, true));
    }

    #[test]
    fn a_three_pane_card_spans_its_drawn_tiles_and_gaps_at_a_fractional_scale() {
        let scale = DeviceScale {
            interface: 1.05,
            backing: 2.0,
        };
        let fit = fitted_grid(3, 240.0, false, scale);
        let drawn = 3.0 * scale.drawn_pixels(fit.width)
            + 2.0 * scale.drawn_pixels(sidebar::PINNED_TILE_GAP);
        assert_eq!(
            scale.drawn_pixels(split_card_width(fit.width, fit.gap, 3)),
            drawn
        );
        assert_ne!(
            scale.drawn_pixels(split_card_width(fit.width, sidebar::PINNED_TILE_GAP, 3)),
            drawn,
            "rounding the unsnapped gaps together comes up a pixel short"
        );
    }

    #[test]
    fn a_split_card_matches_its_drawn_tiles_at_every_scale() {
        for interface in [0.8, 0.9, 1.0, 1.05, 1.1, 1.15, 1.25] {
            for backing in [1.0, 2.0] {
                let scale = DeviceScale { interface, backing };
                for inner in (160..=360).step_by(7) {
                    let fit = fitted_grid(3, inner as f32, false, scale);
                    for span in 2..=fit.columns {
                        let drawn = span as f32 * scale.drawn_pixels(fit.width)
                            + (span - 1) as f32 * scale.drawn_pixels(sidebar::PINNED_TILE_GAP);
                        assert_eq!(
                            scale.drawn_pixels(split_card_width(fit.width, fit.gap, span)),
                            drawn,
                            "{interface}x{backing} at {inner}pt spanning {span}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn neighbours_in_one_split_and_one_row_join() {
        let a = Some("a");
        assert_eq!(split_runs(&[None, a, a], 3), vec![1..3]);
        assert_eq!(split_runs(&[a, a, a], 4), vec![0..3]);
    }

    #[test]
    fn a_split_broken_by_a_row_or_another_tile_stays_apart() {
        let a = Some("a");
        let b = Some("b");
        assert!(split_runs(&[None, a, a], 2).is_empty());
        assert!(split_runs(&[a, None, a], 3).is_empty());
        assert!(split_runs(&[a, b], 2).is_empty());
        assert_eq!(split_runs(&[a, a, b, b], 2), vec![0..2, 2..4]);
        assert!(split_runs::<&str>(&[None, None], 2).is_empty());
    }
}
