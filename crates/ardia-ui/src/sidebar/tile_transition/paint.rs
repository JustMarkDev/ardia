use std::sync::Arc;

use ardia_state::settings::SelectedTopApp;
use ardia_theme::IconTheme;
use ardia_theme::layout::sidebar;
use gpui::{
    AnyElement, Hsla, IntoElement, ParentElement, RenderImage, Rgba, Styled, canvas, div,
    prelude::*,
};

use crate::look::Look;
use crate::primitives::controls::level_shadow;
use crate::primitives::glass_glow::{GlowHue, HUE_OPACITY_DARK, HUE_OPACITY_LIGHT};
use crate::scale::px;
use crate::sidebar::pinned_grid::{TileLook, TileStyle, glow_hue, selected_face, sized_glass_hue};
use ardia_theme::tokens::shadow::TILE_GLOW;

const DRAIN_POOL_SHIFT: f32 = 0.65;
pub const FILL_BODY_SHIFT: f32 = 0.45;
const GLYPH_TURN: [f32; 2] = [0.35, 0.65];
const SETTLE_SPAN: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Settle {
    Flat,
    Glass(IconTheme),
    Backdrop,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileSwatch {
    pub look: TileLook,
    pub wash: Hsla,
    pub glow: Option<Hsla>,
    pub settle: Settle,
}

impl TileSwatch {
    pub fn flat(look: TileLook) -> Self {
        TileSwatch {
            look,
            wash: look.fill,
            glow: None,
            settle: Settle::Flat,
        }
    }

    pub(crate) fn of(theme: IconTheme, look: &Look, style: TileStyle) -> Self {
        if style.quiet {
            return Self::flat(TileLook {
                fill: style.tokens.quiet_tile_live,
                ring: None,
                inner: None,
                white_glyph: false,
            });
        }
        let face = selected_face(theme, look, style.mode);
        if look.glass {
            if style.mode == SelectedTopApp::Outline {
                return Self::flat(face);
            }
            let strength = if look.dark {
                HUE_OPACITY_DARK
            } else {
                HUE_OPACITY_LIGHT
            };
            let wash = match glow_hue(theme) {
                Some(GlowHue::Color(color)) => color.opacity(strength),
                _ => style.tokens.quiet_tile_live,
            };
            return TileSwatch {
                look: face,
                wash,
                glow: None,
                settle: Settle::Glass(theme),
            };
        }
        let backdrop =
            style.mode == SelectedTopApp::Ring && matches!(theme, IconTheme::Blur { .. });
        TileSwatch {
            look: face,
            wash: face.fill,
            glow: face.inner.map(|_| tile_glow(look.p.mark, look.dark)),
            settle: if backdrop {
                Settle::Backdrop
            } else {
                Settle::Flat
            },
        }
    }

    pub fn cleared(self) -> Self {
        let clear = |color: Hsla| color.alpha(0.0);
        TileSwatch {
            look: TileLook {
                fill: clear(self.look.fill),
                ring: self.look.ring.map(|(color, width)| (clear(color), width)),
                inner: self.look.inner.map(|(color, width)| (clear(color), width)),
                white_glyph: self.look.white_glyph,
            },
            wash: clear(self.wash),
            glow: self.glow.map(clear),
            settle: Settle::Flat,
        }
    }

    pub fn faded(self, amount: f32) -> Self {
        let fade = |color: Hsla| color.opacity(amount);
        TileSwatch {
            look: TileLook {
                fill: fade(self.look.fill),
                ring: self.look.ring.map(|(color, width)| (fade(color), width)),
                inner: self.look.inner.map(|(color, width)| (fade(color), width)),
                white_glyph: self.look.white_glyph,
            },
            wash: fade(self.wash),
            glow: self.glow.map(fade),
            settle: self.settle,
        }
    }
}

pub fn tile_glow(mark: Hsla, dark: bool) -> Hsla {
    mark.opacity(TILE_GLOW.opacity(dark))
}

fn backdrop_image(image: Arc<RenderImage>, radius: f32) -> AnyElement {
    gpui::img(image)
        .absolute()
        .inset_0()
        .size_full()
        .rounded(px(radius))
        .into_any_element()
}

pub fn settled(
    face: TileLook,
    mark: Hsla,
    dark: bool,
    backdrop: Option<Arc<RenderImage>>,
    hue: Option<AnyElement>,
    radius: f32,
) -> Vec<AnyElement> {
    let glow: Vec<_> = face
        .inner
        .map(|_| level_shadow(tile_glow(mark, dark), &TILE_GLOW))
        .into_iter()
        .collect();
    let surface = div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .continuous_corners()
        .shadow(glow)
        .map(|this| match backdrop {
            Some(image) => this.child(backdrop_image(image, radius)),
            None => this
                .bg(face.fill)
                .when_some(face.ring, |this, (color, width)| {
                    this.border(px(width)).border_color(color)
                }),
        })
        .when_some(face.inner, |this, (color, width)| {
            this.child(
                div()
                    .absolute()
                    .inset(px(0.5))
                    .rounded(px(ardia_theme::tokens::concentric(radius, 0.5)))
                    .continuous_corners()
                    .border(px(width))
                    .border_color(color),
            )
        });
    hue.into_iter()
        .chain(std::iter::once(surface.into_any_element()))
        .collect()
}

pub fn tile_layers(
    fx: &TileEffect,
    frame: Frame,
    dark: bool,
    backdrop: Option<Arc<RenderImage>>,
) -> AnyElement {
    let extra = match fx.settled().settle {
        Settle::Glass(theme) => Some(sized_glass_hue(
            theme,
            frame.width,
            frame.height,
            frame.radius,
            dark,
        )),
        Settle::Backdrop => backdrop.map(|image| backdrop_image(image, frame.radius)),
        Settle::Flat => None,
    };
    layers(fx, frame, extra)
}

pub fn sidebar_frame(width: f32) -> Frame {
    Frame {
        width,
        height: sidebar::pinned_tile_height(),
        radius: ardia_theme::tokens::radius::pinned(),
    }
}

pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let (a, b) = paired(a, b);
    let (ra, rb) = (Rgba::from(a), Rgba::from(b));
    let [r, g, blue] = ardia_theme::color::mix_oklab(
        [ra.r.into(), ra.g.into(), ra.b.into()],
        [rb.r.into(), rb.g.into(), rb.b.into()],
        f64::from(t),
    );
    Hsla::from(Rgba {
        r: r as f32,
        g: g as f32,
        b: blue as f32,
        a: ra.a + (rb.a - ra.a) * t,
    })
}

fn paired(a: Hsla, b: Hsla) -> (Hsla, Hsla) {
    const CLEAR: f32 = 1e-4;
    match (a.a <= CLEAR, b.a <= CLEAR) {
        (true, false) => (b.alpha(0.0), b),
        (false, true) => (a, a.alpha(0.0)),
        _ => (a, b),
    }
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Drain,
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileEffect {
    pub phase: Phase,
    pub u: [f32; 2],
    pub progress: f32,
    pub from: TileSwatch,
    pub to: TileSwatch,
    pub blend: Option<f32>,
}

impl TileEffect {
    pub fn directional(&self) -> bool {
        self.u[0] != 0.0 || self.u[1] != 0.0
    }

    pub fn settled(&self) -> TileSwatch {
        match self.phase {
            Phase::Drain => self.from,
            Phase::Fill => self.to,
        }
    }

    pub fn shift(&self) -> f32 {
        if let Some(blend) = self.blend {
            return blend.clamp(0.0, 1.0);
        }
        let p = self.progress.clamp(0.0, 1.0);
        match (self.directional(), self.phase) {
            (false, _) => p,
            (true, Phase::Drain) => DRAIN_POOL_SHIFT * p,
            (true, Phase::Fill) => FILL_BODY_SHIFT + (1.0 - FILL_BODY_SHIFT) * p,
        }
    }

    pub fn tinted(&self) -> TileSwatch {
        let settled = self.settled();
        let edge = |pick: fn(&TileLook) -> Option<(Hsla, f32)>| {
            self.edge(pick)
                .map(|(from, to, width)| (self.tint(from, to), width))
        };
        TileSwatch {
            look: TileLook {
                fill: self.tint(self.from.look.fill, self.to.look.fill),
                ring: edge(|look| look.ring),
                inner: edge(|look| look.inner),
                white_glyph: settled.look.white_glyph,
            },
            wash: self.tint(self.from.wash, self.to.wash),
            glow: settled.glow,
            settle: settled.settle,
        }
    }

    pub fn on_screen(&self) -> TileSwatch {
        if self.directional() {
            self.tinted().faded(self.presence())
        } else {
            self.tinted()
        }
    }

    pub fn presence(&self) -> f32 {
        match self.phase {
            Phase::Drain => 1.0 - self.progress,
            Phase::Fill => self.progress,
        }
    }

    pub fn white_mix(&self) -> f32 {
        if !self.settled().look.white_glyph {
            return 0.0;
        }
        smooth((self.presence() - GLYPH_TURN[0]) / (GLYPH_TURN[1] - GLYPH_TURN[0]))
    }

    pub fn settle_alpha(&self) -> f32 {
        smooth((self.presence() - (1.0 - SETTLE_SPAN)) / SETTLE_SPAN)
    }

    pub fn base_alpha(&self) -> f32 {
        1.0 - self.settle_alpha()
    }

    pub fn tint(&self, a: Hsla, b: Hsla) -> Hsla {
        mix(a, b, self.shift())
    }

    pub(super) fn edge(
        &self,
        pick: fn(&TileLook) -> Option<(Hsla, f32)>,
    ) -> Option<(Hsla, Hsla, f32)> {
        let (from, to) = (pick(&self.from.look), pick(&self.to.look));
        let width = pick(&self.settled().look)
            .or(from)
            .or(to)
            .map(|(_, width)| width)?;
        let color = |side: Option<(Hsla, f32)>| side.map_or(Hsla::transparent_black(), |(c, _)| c);
        Some((color(from), color(to), width))
    }
}

pub struct Frame {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

pub fn layers(fx: &TileEffect, frame: Frame, extra: Option<AnyElement>) -> AnyElement {
    let radius = frame.radius;
    let glass = matches!(fx.settled().settle, Settle::Glass(_));
    let fade = if glass { fx.base_alpha() } else { 1.0 };
    let glow = fx
        .settled()
        .glow
        .map(|color| vec![level_shadow(color.opacity(fx.presence()), &TILE_GLOW)]);
    let extra = extra.map(|extra| {
        div()
            .absolute()
            .inset_0()
            .opacity(fx.settle_alpha())
            .child(extra)
            .into_any_element()
    });
    let (under, over) = if glass { (extra, None) } else { (None, extra) };
    let effect = *fx;
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .continuous_corners()
        .children(under)
        .when_some(glow, |this, glow| {
            this.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius))
                    .continuous_corners()
                    .shadow(glow),
            )
        })
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    super::perimeter::paint(&effect, bounds, radius, fade, window)
                },
            )
            .absolute()
            .inset_0(),
        )
        .children(over)
        .into_any_element()
}

pub fn with_mark(glyph: AnyElement, mark: Option<AnyElement>, dim: Option<f32>) -> AnyElement {
    let Some(mark) = mark else {
        return glyph;
    };
    div()
        .relative()
        .child(glyph)
        .child(
            div()
                .absolute()
                .inset_0()
                .when_some(dim, |this, dim| this.opacity(dim))
                .child(mark),
        )
        .into_any_element()
}

pub fn blend_glyphs(white_mix: f32, glyph: impl Fn(bool, bool) -> AnyElement) -> AnyElement {
    if white_mix <= 0.0 || white_mix >= 1.0 {
        return glyph(white_mix >= 1.0, true);
    }
    div()
        .relative()
        .child(div().opacity(1.0 - white_mix).child(glyph(false, true)))
        .child(
            div()
                .absolute()
                .inset_0()
                .opacity(white_mix)
                .child(glyph(true, false)),
        )
        .into_any_element()
}
