use super::TabControl;
use crate::look::Look;
use crate::primitives::glass::GlassState;
use crate::primitives::glass_states::{GLASS_CONTROL_GROUP, grouped_tile_glass};
use crate::scale::px;
use ardia_theme::layout::sidebar;
use gpui::{AnyElement, Hsla, Styled, div, prelude::*};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitSeat {
    pub first: bool,
    pub last: bool,
    pub open: bool,
}

fn seat_rounded<E: Styled>(element: E, seat: Option<SplitSeat>, radius: f32) -> E {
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileInk {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub stroke: Option<Hsla>,
}

fn tile_ink_fill(
    tile: gpui::Stateful<gpui::Div>,
    ink: TileInk,
    lit: bool,
    hoverable: bool,
) -> gpui::Stateful<gpui::Div> {
    tile.bg(if lit { ink.hover } else { ink.rest })
        .when_some(ink.stroke, |this, stroke| {
            this.border(px(sidebar::PINNED_RESTING_HAIRLINE))
                .border_color(stroke)
        })
        .map(|this| TabControl::press_wash(this, ink.pressed))
        .when(hoverable, |this| TabControl::hover_wash(this, ink.hover))
}

fn tile_frame(
    id: gpui::ElementId,
    width: f32,
    seat: Option<SplitSeat>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(sidebar::pinned_tile_height()))
        .map(|this| seat_rounded(this, seat, ardia_theme::tokens::radius::pinned()))
        .continuous_corners()
}

pub(crate) enum PinnedLayers {
    Rest,
    Selection(Vec<AnyElement>),
    Transition { base: f32, layer: AnyElement },
}

pub(crate) struct PinnedApp {
    pub seat: Option<SplitSeat>,
    pub active: bool,
    pub selected: bool,
    pub bare: bool,
    pub hover: Option<bool>,
    pub layers: PinnedLayers,
}

pub(crate) struct PinnedTile<'a> {
    pub look: &'a Look,
    pub ink: TileInk,
    pub quiet: bool,
    pub live: Hsla,
    pub drag_border: Hsla,
    pub outline: bool,
    pub glass_group: u64,
}

impl PinnedApp {
    fn glass_state(&self, enabled: bool, outline: bool) -> Option<GlassState> {
        if !enabled || self.seat.is_some() || (self.bare && !self.active && !self.selected) {
            return None;
        }
        Some(if self.active && !outline {
            GlassState::Active
        } else if self.hover == Some(true) || self.selected {
            GlassState::Lit
        } else {
            GlassState::Rest
        })
    }
}

impl PinnedTile<'_> {
    pub(crate) fn app(
        self,
        id: gpui::ElementId,
        width: f32,
        state: PinnedApp,
    ) -> gpui::Stateful<gpui::Div> {
        let look = self.look;
        let p = &look.p;
        let quiet = self.quiet;
        let (base, transitioning) = match &state.layers {
            PinnedLayers::Transition { base, .. } => (*base, true),
            _ => (1., false),
        };
        let (active, selected, bare) = (state.active, state.selected, state.bare);
        let settled = matches!(state.layers, PinnedLayers::Selection(_));
        let seat = state.seat;
        let joined = seat.is_some();
        let frame_lit = seat.is_some_and(|seat| seat.open);
        let tile_lit = state.hover.unwrap_or_default();
        let radius = ardia_theme::tokens::radius::pinned();
        let glass = look.glass;
        let ink = self.ink;
        let (hover, pressed) = (ink.hover, ink.pressed);
        let rest = if joined {
            None
        } else if quiet && active && !transitioning {
            Some(self.live)
        } else if !quiet && (glass || bare || settled) {
            None
        } else {
            Some(ink.rest.opacity(base))
        };
        let material = state.glass_state(glass && !quiet, self.outline);
        tile_frame(id, width, seat)
            .flex()
            .items_center()
            .justify_center()
            .when_some(material, |this, glass_state| {
                this.group(GLASS_CONTROL_GROUP).child(grouped_tile_glass(
                    look,
                    ardia_theme::tokens::radius::pinned(),
                    glass_state,
                    self.glass_group,
                ))
            })
            .when_some(
                if material.is_none() && !settled && !frame_lit && !selected && tile_lit {
                    Some(hover.opacity(base))
                } else {
                    rest
                },
                |this, fill| {
                    if glass && !quiet {
                        this.child(
                            seat_rounded(div().absolute().inset_0(), seat, radius)
                                .continuous_corners()
                                .bg(fill),
                        )
                    } else {
                        this.bg(fill)
                    }
                },
            )
            .when(
                !glass && !quiet && !joined && !settled && !selected && !bare,
                |this| {
                    this.border(px(sidebar::PINNED_RESTING_HAIRLINE))
                        .border_color(p.pinned_resting_stroke.opacity(base))
                },
            )
            .when(selected, |this| {
                this.bg(hover).border(px(1.)).border_color(self.drag_border)
            })
            .map(|tile| match state.layers {
                PinnedLayers::Rest => tile,
                PinnedLayers::Selection(layers) => tile.children(layers),
                PinnedLayers::Transition { layer, .. } => tile.child(layer),
            })
            .when(
                material.is_none() && (selected || (!settled && !frame_lit)),
                |this| TabControl::press_wash(this, pressed),
            )
            .when(
                material.is_none() && state.hover.is_none() && !settled && !frame_lit && !selected,
                |this| TabControl::hover_wash(this, hover),
            )
    }

    pub(crate) fn folder(
        self,
        id: gpui::ElementId,
        width: f32,
        open: bool,
        hovered: Option<bool>,
    ) -> gpui::Stateful<gpui::Div> {
        let look = self.look;
        let glass = look.glass && !self.quiet;
        let ink = self.ink;
        let lit = open || hovered == Some(true);
        tile_frame(id, width, None)
            .when(glass, |this| {
                this.group(GLASS_CONTROL_GROUP).child(grouped_tile_glass(
                    look,
                    ardia_theme::tokens::radius::pinned(),
                    if lit {
                        GlassState::Lit
                    } else {
                        GlassState::Rest
                    },
                    self.glass_group,
                ))
            })
            .when(!glass, |this| {
                tile_ink_fill(this, ink, lit, hovered.is_none() && !open)
            })
            .when(open, |this| {
                this.border(px(1.)).border_color(self.drag_border)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_glass_respects_outline_bare_and_split_states() {
        let mut app = PinnedApp {
            seat: None,
            active: false,
            selected: false,
            bare: true,
            hover: Some(true),
            layers: PinnedLayers::Rest,
        };
        assert_eq!(app.glass_state(true, false), None);
        app.selected = true;
        assert_eq!(app.glass_state(true, false), Some(GlassState::Lit));
        app.selected = false;
        app.active = true;
        assert_eq!(app.glass_state(true, false), Some(GlassState::Active));
        assert_eq!(app.glass_state(true, true), Some(GlassState::Lit));
        app.hover = None;
        assert_eq!(app.glass_state(true, true), Some(GlassState::Rest));
        assert_eq!(app.glass_state(false, false), None);
        app.seat = Some(SplitSeat {
            first: true,
            last: false,
            open: true,
        });
        assert_eq!(app.glass_state(true, false), None);
    }
}
