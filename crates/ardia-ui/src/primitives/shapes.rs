use ardia_theme::tokens::radius;
use gpui::{
    AnyElement, App, Div, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Window, div, prelude::*, relative,
};

use crate::look::Palette;
use crate::primitives::icons::{Icon, icon};
use crate::scale::px;

pub const THICK_DIVIDER: f32 = crate::primitives::tokens::THICK_HAIRLINE;

#[derive(IntoElement)]
pub struct Divider {
    vertical: bool,
    length: Option<f32>,
    inset: f32,
    color: Hsla,
    thick: bool,
}

impl Divider {
    pub fn horizontal(p: &Palette) -> Self {
        Divider {
            vertical: false,
            length: None,
            inset: 0.0,
            color: p.divider,
            thick: false,
        }
    }

    pub fn vertical(p: &Palette) -> Self {
        Divider {
            vertical: true,
            ..Divider::horizontal(p)
        }
    }

    pub fn resize_handle(id: impl Into<gpui::ElementId>, p: &Palette) -> gpui::Stateful<Div> {
        let line = p.divider;
        div().id(id).hover(move |style| style.bg(line))
    }

    pub fn length(mut self, length: f32) -> Self {
        self.length = Some(length);
        self
    }

    pub fn inset(mut self, inset: f32) -> Self {
        self.inset = inset;
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    pub fn thick(mut self) -> Self {
        self.thick = true;
        self
    }

    pub fn thickness(&self) -> f32 {
        if self.thick {
            THICK_DIVIDER
        } else {
            crate::primitives::tokens::border::DIVIDER
        }
    }
}

impl RenderOnce for Divider {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let thickness = px(self.thickness());
        let line = div().flex_none().bg(self.color);
        if self.vertical {
            line.w(thickness)
                .my(px(self.inset))
                .map(|line| match self.length {
                    Some(length) => line.h(px(length)),
                    None => line.self_stretch(),
                })
        } else {
            line.h(thickness)
                .mx(px(self.inset))
                .when_some(self.length, |line, length| line.w(px(length)))
        }
    }
}

pub fn dot(size: f32, color: Hsla) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(ardia_theme::tokens::capsule(size)))
        .bg(color)
        .flex()
        .items_center()
        .justify_center()
}

pub const PROGRESS_TRACK_HEIGHT: f32 = 3.0;

#[derive(IntoElement)]
pub struct ProgressTrack {
    value: f32,
    height: f32,
    color: Hsla,
    track: Hsla,
    fill_selector: Option<SharedString>,
}

pub fn progress_fraction(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

impl ProgressTrack {
    pub(crate) fn new(value: f32, track: Hsla, color: Hsla) -> Self {
        Self {
            value,
            height: PROGRESS_TRACK_HEIGHT,
            track,
            color,
            fill_selector: None,
        }
    }

    pub fn fill_selector(mut self, name: impl Into<SharedString>) -> Self {
        self.fill_selector = Some(name.into());
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }
}

impl RenderOnce for ProgressTrack {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let ends = px(ardia_theme::tokens::capsule(self.height));
        div()
            .relative()
            .w_full()
            .h(px(self.height))
            .rounded(ends)
            .overflow_hidden()
            .bg(self.track)
            .child(
                div()
                    .when_some(self.fill_selector, |fill, name| {
                        fill.debug_selector(move || name.to_string())
                    })
                    .h(px(self.height))
                    .w(relative(progress_fraction(self.value)))
                    .rounded(ends)
                    .bg(self.color),
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconTileSize {
    M,
    L,
}

impl IconTileSize {
    pub const fn metrics(self) -> (f32, f32) {
        match self {
            IconTileSize::M => (28.0, 13.0),
            IconTileSize::L => (36.0, 18.0),
        }
    }
}

#[derive(IntoElement)]
pub struct IconTile {
    symbol: Option<Icon>,
    size: IconTileSize,
    fill: Hsla,
    glyph: Hsla,
    content: Option<AnyElement>,
    round: bool,
}

impl IconTile {
    pub fn new(symbol: Icon, p: &Palette) -> Self {
        IconTile {
            symbol: Some(symbol),
            size: IconTileSize::M,
            fill: p.prompt_fill,
            glyph: p.icon,
            content: None,
            round: false,
        }
    }

    pub fn holding(content: impl IntoElement, p: &Palette) -> Self {
        IconTile {
            symbol: None,
            content: Some(content.into_any_element()),
            ..IconTile::new(Icon::Doc, p)
        }
    }

    pub fn size(mut self, size: IconTileSize) -> Self {
        self.size = size;
        self
    }

    pub fn fill(mut self, fill: Hsla) -> Self {
        self.fill = fill;
        self
    }

    pub fn glyph(mut self, glyph: Hsla) -> Self {
        self.glyph = glyph;
        self
    }

    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }
}

impl RenderOnce for IconTile {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (side, glyph) = self.size.metrics();
        div()
            .flex_none()
            .size(px(side))
            .rounded(px(if self.round {
                radius::capsule(side)
            } else {
                radius::control()
            }))
            .bg(self.fill)
            .flex()
            .items_center()
            .justify_center()
            .map(|tile| match self.symbol {
                Some(symbol) => tile.child(icon(symbol, glyph, self.glyph)),
                None => tile.children(self.content),
            })
    }
}

pub mod avatar {
    pub const SIDE: f32 = 20.0;
    pub const LETTER_SCALE: f32 = 0.42;
    pub const STACK_RING: f32 = 1.5;
}

#[derive(IntoElement)]
pub struct Avatar {
    letters: SharedString,
    side: f32,
    fill: Hsla,
    ink: Hsla,
    ring: Option<(f32, Hsla)>,
    image: Option<SharedString>,
}

impl Avatar {
    pub fn new(letters: impl Into<SharedString>, p: &Palette) -> Self {
        Avatar {
            letters: letters.into(),
            side: avatar::SIDE,
            fill: p.favicon_tile,
            ink: p.text,
            ring: None,
            image: None,
        }
    }

    pub fn side(mut self, side: f32) -> Self {
        self.side = side;
        self
    }

    pub fn fill(mut self, fill: Hsla) -> Self {
        self.fill = fill;
        self
    }

    pub fn ink(mut self, ink: Hsla) -> Self {
        self.ink = ink;
        self
    }

    pub fn ring(mut self, width: f32, color: Hsla) -> Self {
        self.ring = Some((width, color));
        self
    }

    pub fn image(mut self, uri: impl Into<SharedString>) -> Self {
        self.image = Some(uri.into());
        self
    }

    pub fn letter_size(&self) -> f32 {
        self.side * avatar::LETTER_SCALE
    }

    pub fn colors(&self) -> (Hsla, Hsla) {
        (self.fill, self.ink)
    }

    pub fn ring_spec(&self) -> Option<(f32, Hsla)> {
        self.ring
    }
}

impl RenderOnce for Avatar {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let side = self.side;
        let letter = self.letter_size();
        div()
            .flex_none()
            .relative()
            .size(px(side))
            .rounded(px(radius::capsule(side)))
            .overflow_hidden()
            .bg(self.fill)
            .when_some(self.ring, |disc, (width, color)| {
                disc.border(px(width)).border_color(color)
            })
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(letter))
                    .line_height(px(side))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(self.ink)
                    .whitespace_nowrap()
                    .child(self.letters),
            )
            .when_some(self.image, |disc, uri| {
                disc.child(
                    div().absolute().inset_0().child(
                        gpui::img(uri)
                            .size(px(side))
                            .object_fit(gpui::ObjectFit::Cover),
                    ),
                )
            })
    }
}

pub const HOVER_SLOT_WIDTH: f32 = ardia_theme::tokens::icon_button::S.box_size;

#[derive(IntoElement)]
pub struct HoverSlot {
    hovered: bool,
    hover: Option<AnyElement>,
    rest: Option<AnyElement>,
    width: f32,
    align_start: bool,
}

impl HoverSlot {
    pub fn new(hovered: bool) -> Self {
        HoverSlot {
            hovered,
            hover: None,
            rest: None,
            width: HOVER_SLOT_WIDTH,
            align_start: false,
        }
    }

    pub fn hover(mut self, hover: impl IntoElement) -> Self {
        self.hover = Some(hover.into_any_element());
        self
    }

    pub fn rest(mut self, rest: impl IntoElement) -> Self {
        self.rest = Some(rest.into_any_element());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn align_start(mut self) -> Self {
        self.align_start = true;
        self
    }
}

impl RenderOnce for HoverSlot {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let showing = self.hovered && self.hover.is_some();
        let width = self.width;
        let align_start = self.align_start;
        let layer = move |child: Div| {
            let child = child
                .col_start(1)
                .row_start(1)
                .h_full()
                .flex()
                .flex_row()
                .items_center();
            if align_start {
                child.justify_start()
            } else {
                child.justify_end()
            }
        };
        let rest = self.rest.map(|rest| {
            layer(div())
                .when(showing, |this| this.opacity(0.0).invisible())
                .child(rest)
        });
        let hover = self.hover.map(|hover| {
            layer(div())
                .when(!showing, |this| this.opacity(0.0).invisible())
                .child(hover)
        });
        div()
            .flex_none()
            .self_stretch()
            .grid()
            .grid_cols_max_content(1)
            .min_w(px(width))
            .map(|this| {
                if align_start {
                    this.justify_start()
                } else {
                    this.justify_end()
                }
            })
            .children(rest)
            .when(showing, |this| this.children(hover))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_draw_a_letter_disc_from_the_palette() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = crate::look::Look::new(&state, "missing", appearance).p;
            let stock = Avatar::new("OD", &p);
            assert_eq!(stock.colors(), (p.favicon_tile, p.text));
            assert_eq!(stock.side, avatar::SIDE);
            assert!((stock.letter_size() - 8.4).abs() < 1e-5);
            assert_eq!(stock.ring_spec(), None);
            let tinted = Avatar::new("W", &p)
                .side(32.0)
                .fill(p.accent)
                .ink(p.on_accent)
                .ring(avatar::STACK_RING, p.popover_fill)
                .image("https://example.com/a.png");
            assert_eq!(tinted.colors(), (p.accent, p.on_accent));
            assert!((tinted.letter_size() - 13.44).abs() < 1e-4);
            assert_eq!(tinted.ring_spec(), Some((1.5, p.popover_fill)));
            assert!(tinted.image.is_some());
        }
    }
}
