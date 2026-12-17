use ardia_theme::tokens::SPECULAR;
pub(super) mod click;

use std::sync::Arc;

use ardia_state::model::TileFolder;
use ardia_state::{ProfileId, TabId};

use crate::primitives::a11y::Accessible;
use crate::scale::px;
use crate::sidebar::motion_clock;
use ardia_state::tabs::Tab;
use ardia_theme::layout::sidebar;
use ardia_theme::{
    DockFill, DockGlyph, DockRing, DockSelection, IconTheme, SelectionStyle, dock_selection,
};
use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, MouseButton, ParentElement, Styled, div, prelude::*,
};

use ardia_state::settings::{MinimalismPinnedIcons, SelectedTopApp};
use ardia_state::unread::tab_unread;

use crate::look::Look;
use crate::msg::{MenuTarget, Msg};
use crate::primitives::favicon::{Favicon, render_favicon};
use crate::primitives::glass::{GlassState, pinned_grid_glass_group};
use crate::primitives::glass_states::{GLASS_CONTROL_GROUP, grouped_tile_glass};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::unread::tile_unread;
use crate::sidebar::drag::{self, DragKind, DropContext, Ghost, GridPlace, GridTarget};
use crate::sidebar::drag_motion;
use crate::sidebar::folders::{self, TileCell};
use crate::sidebar::hover_card;
use crate::sidebar::pinned_split::{self, SplitSeat, seat_rounded};
use crate::sidebar::row_look;
use crate::sidebar::tab_row::{drag_payload, row_id, row_key};
use crate::sidebar::tile_transition::{self, Surface, cell_key};
use crate::window::chrome::{Chrome, TabDrag};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileLook {
    pub fill: Hsla,
    pub ring: Option<(Hsla, f32)>,
    pub inner: Option<(Hsla, f32)>,
    pub white_glyph: bool,
}

pub fn tile_look(selection: &DockSelection) -> TileLook {
    let fill = match selection.fill {
        DockFill::Solid(color) => hsla(color),
        DockFill::BlurredIcon { base, .. } => hsla(base),
    };
    let (ring, inner) = match selection.ring {
        DockRing::Solid { color, width } => (Some((hsla(color), width)), None),
        DockRing::SoftLight { color, width } => (
            Some((hsla(color).opacity(SOFT_LIGHT_RING_ALPHA), width)),
            None,
        ),
        DockRing::BlurredIcon { width, backing, .. } => {
            (Some((hsla(backing).opacity(0.75), width)), None)
        }
        DockRing::Rim { rim, outline } => (Some((hsla(rim), 0.5)), Some((hsla(outline), 0.5))),
    };
    TileLook {
        fill,
        ring,
        inner,
        white_glyph: selection.glyph == DockGlyph::WhiteTemplate,
    }
}

pub fn selected_tile_look(theme: IconTheme, look: &Look) -> TileLook {
    let style = if look.glass {
        SelectionStyle::Glass
    } else {
        SelectionStyle::Classic
    };
    let mut look = tile_look(&dock_selection(theme, &look.theme.roles, style));
    match theme {
        IconTheme::Blur { mean, .. } => {
            look.fill = look.fill.blend(hsla(mean).opacity(0.22));
            if let Some((_, width)) = look.ring {
                look.ring = Some((hsla(mean).opacity(0.9), width));
            }
        }
        IconTheme::Template { .. } | IconTheme::Default => {}
    }
    look
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileInk {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub stroke: Option<Hsla>,
}

pub fn tile_ink(c: &Chrome) -> TileInk {
    tile_ink_of(c.p, &row_look::tokens_of(c), row_look::quiet(c))
}

pub fn tile_ink_of(
    p: &crate::look::Palette,
    tokens: &row_look::SidebarTokens,
    quiet: bool,
) -> TileInk {
    if quiet {
        TileInk {
            rest: tokens.quiet_tile,
            hover: tokens.quiet_wash,
            pressed: tokens.quiet_pressed,
            stroke: None,
        }
    } else {
        TileInk {
            rest: p.pinned_resting,
            hover: p.tab_hover,
            pressed: p.tab_pressed,
            stroke: Some(p.pinned_resting_stroke),
        }
    }
}

pub fn tile_glass(c: &Chrome) -> bool {
    c.look.glass && !row_look::quiet(c)
}

pub(crate) fn icon_theme(c: &Chrome, tab: &Tab) -> IconTheme {
    c.host
        .icon_theme_for(tab.id.clone())
        .or(tab.live.icon_theme)
        .unwrap_or(IconTheme::Default)
}

pub const MIN_TILE: f32 = 50.0;
pub const BALANCED_MAX_COLUMNS: usize = 4;
pub const QUIET_LETTER_SCALE: f32 = 12.0 / 34.0;
pub const ASLEEP_LETTER: f32 = 0.45;

pub fn pin_grid(count: usize, inner_width: f32, balanced: bool) -> (usize, f32) {
    let gap = sidebar::PINNED_TILE_GAP;
    let fit = (((inner_width + gap) / (MIN_TILE + gap)).floor() as usize).max(1);
    let count = count.max(1);
    let columns = if balanced {
        let rows = count.div_ceil(BALANCED_MAX_COLUMNS.min(fit));
        count.div_ceil(rows)
    } else {
        count.min(fit)
    };
    let width = ((inner_width - gap * (columns as f32 - 1.0)) / columns as f32 * 2.0).floor() / 2.0;
    (columns, width.max(0.0))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceScale {
    pub interface: f32,
    pub backing: f32,
}

impl DeviceScale {
    pub fn of(c: &Chrome) -> Self {
        DeviceScale {
            interface: crate::scale::current(),
            backing: f32::from_bits(c.ui.scale_bits),
        }
    }

    pub fn bits(self) -> u64 {
        (u64::from(self.interface.to_bits()) << 32) | u64::from(self.backing.to_bits())
    }

    fn usable(self) -> bool {
        [self.interface, self.backing]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
    }

    pub fn drawn_pixels(self, points: f32) -> f32 {
        let pixels = points * self.interface * self.backing;
        (pixels.abs() - 0.5).ceil().copysign(pixels)
    }

    fn points_of(self, pixels: f32) -> f32 {
        pixels / self.backing / self.interface
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridFit {
    pub columns: usize,
    pub width: f32,
    pub gap: f32,
    pub height: f32,
}

impl GridFit {
    pub fn span(&self, count: usize) -> f32 {
        let rows = count.div_ceil(self.columns.max(1)) as f32;
        (rows * self.height + (rows - 1.0) * self.gap).max(0.0)
    }
}

pub fn fitted_grid(count: usize, inner_width: f32, balanced: bool, scale: DeviceScale) -> GridFit {
    let (columns, width) = pin_grid(count, inner_width, balanced);
    let gap = sidebar::PINNED_TILE_GAP;
    let height = sidebar::pinned_tile_height();
    if !scale.usable() {
        return GridFit {
            columns,
            width,
            gap,
            height,
        };
    }
    let gap_pixels = scale.drawn_pixels(gap);
    let room = scale.drawn_pixels(inner_width) - gap_pixels * (columns - 1) as f32;
    let fitting = (room / columns as f32).floor().max(0.0);
    GridFit {
        columns,
        width: scale.points_of(scale.drawn_pixels(width).min(fitting)),
        gap: scale.points_of(gap_pixels),
        height: scale.points_of(scale.drawn_pixels(height)),
    }
}

pub(crate) fn top_app_look(
    look: TileLook,
    setting: SelectedTopApp,
    p: &crate::look::Palette,
) -> TileLook {
    match setting {
        SelectedTopApp::Ring => look,
        SelectedTopApp::Fill => TileLook {
            ring: None,
            inner: None,
            ..look
        },
        SelectedTopApp::Outline => TileLook {
            fill: Hsla::transparent_black(),
            ring: Some((
                look.ring.map_or(p.pinned_selected_fill, |(color, _)| color),
                row_look::TILE_SELECTION_STROKE,
            )),
            inner: None,
            white_glyph: false,
        },
    }
}

pub const GLASS_RING: f32 = 2.0;
pub const SOFT_LIGHT_RING_ALPHA: f32 = 0.3;
pub const PEEK_MARK_ICON: f32 = 16.0;

pub fn glass_selection(look: TileLook) -> TileLook {
    TileLook {
        fill: Hsla::transparent_black(),
        ring: look
            .ring
            .map(|(color, width)| (color, width.min(GLASS_RING))),
        inner: None,
        white_glyph: false,
    }
}

pub fn glass_ring(look: TileLook, theme: IconTheme) -> TileLook {
    TileLook {
        ring: look.ring.map(|(color, _)| {
            (
                match theme {
                    IconTheme::Blur { .. } => color,
                    IconTheme::Template { .. } | IconTheme::Default => {
                        hsla(SPECULAR).opacity(SOFT_LIGHT_RING_ALPHA)
                    }
                },
                GLASS_RING,
            )
        }),
        ..look
    }
}

pub const GLOW_BIG_OUTSET: f32 = 0.75;

pub fn glow_hue(theme: IconTheme) -> Option<crate::primitives::glass_glow::GlowHue> {
    let mean = match theme {
        IconTheme::Blur { mean, .. } | IconTheme::Template { mean, .. } => mean,
        IconTheme::Default => return None,
    };
    crate::primitives::glass_glow::glow_color(hsla(mean))
        .map(crate::primitives::glass_glow::GlowHue::Color)
}

fn glass_hue(theme: IconTheme, width: f32, radius: f32, dark: bool) -> AnyElement {
    sized_glass_hue(theme, width, sidebar::pinned_tile_height(), radius, dark)
}

pub(crate) fn sized_glass_hue(
    theme: IconTheme,
    width: f32,
    height: f32,
    radius: f32,
    dark: bool,
) -> AnyElement {
    let big = gpui::Bounds::new(
        gpui::point(px(-width * GLOW_BIG_OUTSET), px(-height * GLOW_BIG_OUTSET)),
        gpui::size(
            px(width * (1.0 + 2.0 * GLOW_BIG_OUTSET)),
            px(height * (1.0 + 2.0 * GLOW_BIG_OUTSET)),
        ),
    );
    crate::primitives::glass_glow::glass_glow(radius, 0.0, dark, glow_hue(theme), big)
        .into_any_element()
}

fn status(
    c: &Chrome,
    tab: &Tab,
    capture: crate::sidebar::tab_badge_motion::CaptureFrame,
    under_folder_badge: bool,
) -> Option<AnyElement> {
    let badges_on = c.state.settings.show_top_app_badges;
    let (box_w, box_h) = row_look::TILE_STATUS_BOX;
    let corners = row_look::tile_status_corners(under_folder_badge);
    let mute = ardia_state::mute::mute_state(c.state, tab);
    let playing = tab.live.audible || mute.is_some();
    let pip_open = badges_on && c.host.media_pip_open(&tab.id);
    let pip_frame = crate::sidebar::tab_badge_motion::pip(c.window.id.as_str(), &tab.id, pip_open);
    let speaker_frame = if capture.visible() {
        crate::sidebar::tab_badge_motion::speaker_held(
            c.window.id.as_str(),
            &tab.id,
            mute.is_some(),
        )
    } else {
        crate::sidebar::tab_badge_motion::speaker(
            c.window.id.as_str(),
            &tab.id,
            playing,
            mute.is_some(),
        )
    };
    let active_unread = badges_on
        .then(|| tab_unread(&c.state.settings, tab))
        .flatten();
    let unread_frame =
        crate::sidebar::tab_badge_motion::unread(c.window.id.as_str(), &tab.id, active_unread);
    let speaker_shown = speaker_frame.visible();
    if !pip_frame.visible() && !speaker_shown && !unread_frame.visible() {
        return None;
    }
    Some(
        div()
            .absolute()
            .inset_0()
            .when(pip_frame.visible(), |this| {
                this.child(
                    row_look::at_tile_corner(div().absolute(), corners.pip)
                        .w(px(box_w))
                        .h(px(box_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(pip_frame.presence)
                        .scale(pip_frame.scale())
                        .child(icon(
                            Icon::PictureInPicture,
                            row_look::TILE_STATUS_PIP,
                            c.p.text_secondary,
                        )),
                )
            })
            .when(speaker_shown, |this| {
                let glyph = crate::sidebar::tab_row::animated_speaker_glyph(
                    speaker_frame,
                    row_look::TILE_STATUS_SPEAKER,
                    c.p.text_secondary,
                );
                let badge = if playing {
                    row_look::at_tile_corner(
                        crate::sidebar::tab_row::speaker_badge(
                            c,
                            tab,
                            crate::sidebar::tab_row::SpeakerBadge {
                                id: "tile-mute",
                                size: (box_w, box_h),
                                radius: row_look::TILE_STATUS_RADIUS,
                                backing: None,
                            },
                            glyph,
                        )
                        .absolute(),
                        corners.speaker,
                    )
                    .opacity(speaker_frame.presence)
                    .scale(speaker_frame.scale())
                    .into_any_element()
                } else {
                    row_look::at_tile_corner(div().absolute(), corners.speaker)
                        .w(px(box_w))
                        .h(px(box_h))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(speaker_frame.presence)
                        .scale(speaker_frame.scale())
                        .child(glyph)
                        .into_any_element()
                };
                this.child(badge)
            })
            .when_some(
                unread_frame
                    .visible()
                    .then_some(unread_frame.unread.as_ref())
                    .flatten(),
                |this, unread| {
                    this.child(
                        tile_unread(unread, c.p.dark)
                            .opacity(unread_frame.presence)
                            .scale(unread_frame.scale()),
                    )
                },
            )
            .when(
                pip_frame.moving || speaker_frame.moving || unread_frame.moving,
                |this| this.child(crate::sidebar::tab_row::frame_pump()),
            )
            .into_any_element(),
    )
}

pub(crate) fn letter_face(
    look: &Look,
    tokens: row_look::SidebarTokens,
    letters: String,
    width: f32,
    active: bool,
    asleep: bool,
) -> AnyElement {
    let size =
        ((width.min(sidebar::pinned_tile_height()) * QUIET_LETTER_SCALE) * 2.0).round() / 2.0;
    let alpha = if active {
        tokens.quiet_active_text
    } else {
        tokens.quiet_text
    };
    crate::sidebar::tile_letters::letters_face(letters)
        .when(asleep && !active, |d| d.opacity(ASLEEP_LETTER))
        .text_size(px(size))
        .font_weight(FontWeight::MEDIUM)
        .text_color(look.p.text_tab.alpha(alpha))
        .into_any_element()
}

pub(crate) struct TileGlyph<'a> {
    pub favicon: &'a Favicon,
    pub selection: Option<TileLook>,
    pub custom_icon: bool,
    pub dimmed: bool,
    pub tab: Option<TabId>,
}

pub(crate) fn tile_glyph(
    look: &Look,
    width: f32,
    glyph: TileGlyph,
    drawn: AnyElement,
    mark: Option<AnyElement>,
) -> AnyElement {
    let white_selection = glyph.selection.filter(|selection| selection.white_glyph);
    if let (Favicon::Letter(letter), Some(_)) = (glyph.favicon, white_selection) {
        let mut white = look.p;
        white.chip_fill = Hsla::transparent_black();
        white.favicon_tile = Hsla::transparent_black();
        white.text_secondary = hsla(SPECULAR);
        return crate::primitives::favicon::letter_tile(*letter, 16., &white);
    }
    let side = look.icon_points(16.);
    let tab = glyph.tab;
    let white = white_selection
        .filter(|_| !glyph.custom_icon)
        .and_then(|_| crate::primitives::favicon::white_glyph(glyph.favicon, side));
    let lift = row_look::favicon_lift(look, glyph.favicon);
    let chip = white
        .is_none()
        .then(|| row_look::favicon_chip(&lift, side))
        .flatten();
    div()
        .relative()
        .when(glyph.dimmed, |d| d.opacity(lift.faded_opacity))
        .child(
            div()
                .relative()
                .when_some(tab, |this, tab| {
                    this.debug_selector(move || format!("tile-icon:{}", tab.as_str()))
                })
                .ml(px(crate::primitives::pixel_snap::centred_nudge(
                    width,
                    side,
                    crate::primitives::cap_letter::RETINA_PIXELS_PER_POINT,
                )))
                .mt(px(crate::primitives::pixel_snap::centred_nudge(
                    sidebar::pinned_tile_height(),
                    side,
                    crate::primitives::cap_letter::RETINA_PIXELS_PER_POINT,
                )))
                .children(chip)
                .child(white.unwrap_or(drawn)),
        )
        .children(mark)
        .into_any_element()
}

#[derive(Clone, Copy)]
pub(crate) struct TileStyle {
    pub quiet: bool,
    pub tokens: row_look::SidebarTokens,
    pub mode: SelectedTopApp,
}

impl TileStyle {
    pub(crate) fn of(c: &Chrome) -> Self {
        Self {
            quiet: row_look::quiet(c),
            tokens: row_look::tokens_of(c),
            mode: c.state.settings.shown_selected_top_app(),
        }
    }

    pub(crate) fn ink(&self, p: &crate::look::Palette) -> TileInk {
        tile_ink_of(p, &self.tokens, self.quiet)
    }

    pub(crate) fn glass(&self, look: &Look) -> bool {
        look.glass && !self.quiet
    }
}

pub(crate) fn selected_face(theme: IconTheme, look: &Look, mode: SelectedTopApp) -> TileLook {
    let face = top_app_look(selected_tile_look(theme, look), mode, &look.p);
    if look.glass {
        glass_ring(glass_selection(face), theme)
    } else {
        face
    }
}

pub(crate) fn selected_backdrop(
    host: &dyn crate::host::UiHost,
    favicon: &crate::primitives::favicon::Favicon,
    selection: Option<TileLook>,
    theme: IconTheme,
    look: &Look,
    mode: SelectedTopApp,
    width: f32,
) -> Option<Arc<gpui::RenderImage>> {
    let selection = selection
        .filter(|_| mode == SelectedTopApp::Ring && matches!(theme, IconTheme::Blur { .. }))?;
    host.pinned_backdrop(
        favicon,
        crate::host::PinnedBackdrop {
            width,
            height: sidebar::pinned_tile_height(),
            radius: sidebar::PINNED_TILE_RADIUS,
            stroke: selection.ring.map_or(0.0, |(_, stroke)| stroke),
            dark: look.dark,
            glass: look.glass,
            scale: crate::primitives::cap_letter::RETINA_PIXELS_PER_POINT,
        },
    )
}

pub(crate) struct TileState {
    pub seat: Option<SplitSeat>,
    pub active: bool,
    pub selected: bool,
    pub bare: bool,
    pub hover: Option<bool>,
    pub selection: Option<TileLook>,
    pub theme: IconTheme,
    pub glass_group: u64,
    pub backdrop: Option<Arc<gpui::RenderImage>>,
    pub transition: Option<tile_transition::TileEffect>,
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
        .map(|this| seat_rounded(this, seat, sidebar::PINNED_TILE_RADIUS))
        .continuous_corners()
}

pub(crate) fn tile_face(
    id: gpui::ElementId,
    width: f32,
    look: &Look,
    style: TileStyle,
    state: TileState,
) -> gpui::Stateful<gpui::Div> {
    let p = &look.p;
    let (quiet, tokens) = (style.quiet, style.tokens);
    let fx = state.transition;
    let base = fx.map_or(1.0, |fx| fx.base_alpha());
    let (active, selected, bare) = (state.active, state.selected, state.bare);
    let selection = state.selection.filter(|_| fx.is_none());
    let seat = state.seat;
    let joined = seat.is_some();
    let frame_lit = seat.is_some_and(|seat| seat.open);
    let tile_lit = state.hover.unwrap_or_default();
    let radius = sidebar::PINNED_TILE_RADIUS;
    let glass = look.glass;
    let ink = style.ink(p);
    let (hover, pressed) = (ink.hover, ink.pressed);
    let rest = if joined {
        None
    } else if quiet && active && fx.is_none() {
        Some(tokens.quiet_tile_live)
    } else if !quiet && (glass || bare || selection.is_some()) {
        None
    } else {
        Some(ink.rest.opacity(base))
    };
    let material = glass && !quiet && !joined && (!bare || active || selected);
    tile_frame(id, width, seat)
        .flex()
        .items_center()
        .justify_center()
        .when(material, |this| {
            this.group(GLASS_CONTROL_GROUP).child(grouped_tile_glass(
                look,
                sidebar::PINNED_TILE_RADIUS,
                if active && style.mode != SelectedTopApp::Outline {
                    GlassState::Active
                } else if tile_lit || selected {
                    GlassState::Lit
                } else {
                    GlassState::Rest
                },
                state.glass_group,
            ))
        })
        .when_some(
            if !material && selection.is_none() && !frame_lit && !selected && tile_lit {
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
            !glass && !quiet && !joined && selection.is_none() && !selected && !bare,
            |this| {
                this.border(px(sidebar::PINNED_RESTING_HAIRLINE))
                    .border_color(p.pinned_resting_stroke.opacity(base))
            },
        )
        .when(selected, |this| {
            this.bg(hover)
                .border(px(1.))
                .border_color(tokens.drag_border)
        })
        .when_some(selection, |this, face| {
            let hued = glass && style.mode != SelectedTopApp::Outline;
            let hue = hued.then(|| glass_hue(state.theme, width, radius, p.dark));
            this.children(tile_transition::settled(
                face,
                &tokens,
                p.dark,
                state.backdrop.clone(),
                hue,
                radius,
            ))
        })
        .when_some(fx, |this, fx| {
            this.child(tile_transition::tile_layers(
                &fx,
                tile_transition::sidebar_frame(width),
                p.dark,
                state.backdrop.clone(),
            ))
        })
        .when(
            !material && selection.is_none() && !frame_lit && !selected,
            |this| this.active(move |style| style.bg(pressed)),
        )
        .when(!material && selected, |this| {
            this.active(move |style| style.bg(pressed))
        })
        .when(
            !material && state.hover.is_none() && selection.is_none() && !frame_lit && !selected,
            |this| this.hover(move |style| style.bg(hover)),
        )
}

#[allow(clippy::too_many_arguments)]
fn tile(
    c: &Chrome,
    glass_group: u64,
    tab: &Arc<Tab>,
    width: f32,
    drops: &DropContext,
    folder: Option<(&TileFolder, &folders::FolderMembers)>,
    folder_press: Option<folders::FolderPress>,
    seat: Option<SplitSeat>,
) -> AnyElement {
    let style = TileStyle::of(c);
    let tokens = style.tokens;
    let quiet = style.quiet;
    let active = c.is_active(&tab.id);
    let joined = seat.is_some();
    let frame_lit = seat.is_some_and(|seat| seat.open);
    let lit_face = active || frame_lit;
    let selected = pinned_split::draws_selected(c.is_selected(&tab.id), active, joined);
    let bare = row_look::closed_top_app(c.state, tab);
    let theme = icon_theme(c, tab);
    let selection = (active && !quiet && !joined).then(|| selected_face(theme, c.look, style.mode));
    let fx = tile_transition::tile_effect(c, tab, folder.map(|(folder, _)| folder));
    let favicon = c.tile_favicon(tab);
    if !active
        && !quiet
        && style.mode == SelectedTopApp::Ring
        && matches!(theme, IconTheme::Blur { .. })
    {
        c.host.warm_pinned_backdrop(&favicon, c.p.dark);
    }
    let backdrop = selected_backdrop(
        c.host.as_ref(),
        &favicon,
        selection.or(fx.map(|fx| fx.settled().look)),
        theme,
        c.look,
        style.mode,
        width,
    );
    let marks = row_look::row_marks(c.state, tab);
    let glyph = if quiet && c.state.settings.minimalism_pinned_icons != MinimalismPinnedIcons::Logos
    {
        letter_face(
            c.look,
            tokens,
            crate::sidebar::tile_letters::tile_letters_of(tab),
            width,
            lit_face,
            tab.page.is_asleep(),
        )
    } else {
        let side = c.look.icon_points(16.);
        let glyph = |white: bool, primary: bool| {
            tile_glyph(
                c.look,
                width,
                TileGlyph {
                    favicon: &favicon,
                    selection: if white {
                        fx.map(|fx| fx.settled().look)
                    } else {
                        selection.filter(|_| fx.is_none())
                    },
                    custom_icon: tab.custom_icon.is_some(),
                    dimmed: marks.icon_dimmed(),
                    tab: primary.then(|| tab.id.clone()),
                },
                render_favicon(&favicon, side, c.p),
                (primary && fx.is_none())
                    .then(|| row_look::engine_mark(c, tab, side))
                    .flatten(),
            )
        };
        match fx {
            Some(fx) => tile_transition::with_mark(
                tile_transition::blend_glyphs(fx.white_mix(), glyph),
                row_look::engine_mark(c, tab, side),
                marks
                    .icon_dimmed()
                    .then(|| row_look::favicon_lift(c.look, &favicon).faded_opacity),
            ),
            None => glyph(false, true),
        }
    };
    let tile_lit = row_look::is_hovered(c.window.id.as_str(), tab.id.as_str());
    let key = c.window.id.as_str().to_owned();
    let begin_drops = drops.clone();
    let id = tab.id.clone();
    let source = c.drag_source();
    let dragged = Arc::clone(tab);
    let folder_drag = folder.map(|(folder, members)| (folder.clone(), std::rc::Rc::clone(members)));
    let menu_emit = c.emit.clone();
    let menu_id = tab.id.clone();
    let menu_key = c.window.id.as_str().to_owned();
    let pick_emit = c.emit.clone();
    let pick_id = tab.id.clone();
    let pick_key = c.window.id.as_str().to_owned();
    let close_emit = c.emit.clone();
    let close_id = tab.id.clone();
    let drop_ctx = drops.clone();
    let double_click = click::refresh_shown(tab, active);
    let single_tile = folder_press.is_none();
    let defer_pick = (c.layout.peek.is_some()
        || crate::sidebar::tab_row::shows_another_split(c, &tab.id))
        && single_tile;
    let row = tile_face(
        row_id("tile", tab.id.as_str()),
        width,
        c.look,
        style,
        TileState {
            seat,
            active,
            selected,
            bare,
            hover: Some(tile_lit),
            selection,
            theme,
            glass_group,
            backdrop,
            transition: fx,
        },
    )
    .a11y_button(crate::sidebar::tab_row::shown_title(c, tab))
    .aria_selected(active)
    .debug_selector({
        let id = tab.id.clone();
        move || format!("tile:{}", id.as_str())
    })
    .when(drag::is_dragged(c, &tab.id), |this| this.invisible())
    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
        if let Some(press) = &folder_press {
            press(event, window, cx);
            return;
        }
        hover_card::dismiss(&pick_key, window, cx);
        if click::pop_out_press(event) {
            return;
        }
        let clicks = crate::click_chain::down(
            &crate::sidebar::tab_row::tab_press_target(&pick_id),
            event,
            window,
        );
        let deferred = defer_pick && crate::sidebar::tab_row::plain_press(event, clicks);
        crate::press_telemetry::note_press_started(
            pick_id.as_str(),
            !deferred && clicks < 2 && !event.modifiers.modified() && !active,
            window.is_window_active(),
        );
        if deferred {
            return;
        }
        if clicks == 2 {
            crate::press_telemetry::note_tile_double_click(match &double_click {
                Some(Msg::Store(_)) => crate::press_telemetry::TileDoubleClick::Return,
                Some(_) => crate::press_telemetry::TileDoubleClick::Reload,
                None => crate::press_telemetry::TileDoubleClick::Fresh,
            });
            if let Some(msg) = double_click.clone() {
                pick_emit.send(msg, window, cx);
            }
            return;
        }
        pick_emit.send(
            Msg::PickTab {
                tab: pick_id.clone(),
                toggle: event.modifiers.platform || event.modifiers.control,
                range: event.modifiers.shift,
            },
            window,
            cx,
        );
    })
    .when(single_tile, |tile| {
        tile.on_click(click::pop_out_on_click(c, tab))
    })
    .when(defer_pick, |tile| {
        tile.on_click(crate::sidebar::tab_row::pick_on_click(c, tab))
    })
    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
        cx.stop_propagation();
        hover_card::dismiss(&menu_key, window, cx);
        menu_emit.send(
            Msg::Menu(Some((MenuTarget::Tab(menu_id.clone()), event.position))),
            window,
            cx,
        );
    })
    .on_mouse_down(MouseButton::Middle, {
        let emit = close_emit.clone();
        let id = close_id.clone();
        move |_, window, cx| emit.send(Msg::MiddlePressTab(id.clone()), window, cx)
    })
    .on_mouse_up(MouseButton::Middle, {
        let emit = close_emit.clone();
        let id = close_id.clone();
        move |_, window, cx| {
            emit.send(
                Msg::MiddleReleaseTab {
                    tab: id.clone(),
                    direct_close: true,
                },
                window,
                cx,
            )
        }
    })
    .on_mouse_up_out(MouseButton::Middle, move |_, window, cx| {
        close_emit.send(Msg::MiddleCancelTab(close_id.clone()), window, cx)
    })
    .on_mouse_up(MouseButton::Left, |_, _, _| {
        crate::press_telemetry::note_press_released()
    })
    .on_mouse_down(MouseButton::Left, {
        let key = c.window.id.as_str().to_owned();
        move |event, _, _| drag::note_press(&key, event.position)
    })
    .on_drag(
        crate::sidebar::tab_row::drag_payload_with(
            c,
            tab,
            favicon,
            row_look::container_mark(c.state, tab),
        ),
        move |_, grab, window, cx| {
            let props = source.snapshot();
            let c = props.chrome().ink();
            let mut ghost = Ghost::new(
                &c,
                &dragged,
                DragKind::Tile,
                drag::row_ghost_width(&c),
                width,
            );
            let folder = folder_drag.as_ref().map(|(folder, members)| {
                (
                    &folder.id,
                    folders::folder_ghost(&c, &mut ghost, folder, members),
                )
            });
            drag::begin(&key, &id, DragKind::Tile, &begin_drops, grab, &ghost);
            if let Some((folder, members)) = folder {
                drag::begin_folder(&key, folder, members);
            }
            hover_card::dismiss(&key, window, cx);
            window.refresh();
            ghost.card = ghost.card.snapped(window);
            cx.new(|_| ghost.view())
        },
    )
    .on_drop(move |drag: &TabDrag, window, cx| drop_ctx.drop(drag, window, cx));
    let capture = crate::media::tab_badges::capture_frame(c, tab);
    hover_card::attach(row, c, tab)
        .when(
            crate::sidebar::tile_letters::open_tab(c.window.id.as_str()).as_ref() == Some(&tab.id),
            |this| {
                this.child(crate::sidebar::tile_letters::anchor_probe(
                    c.window.id.as_str(),
                    &tab.id,
                ))
            },
        )
        .child(crate::media::tab_badges::with_capture_frame(
            c,
            tab,
            c.look.icon_points(16.),
            div()
                .relative()
                .child(glyph)
                .children(crate::content::peek_overlay::peek_mark(
                    c,
                    &tab.id,
                    PEEK_MARK_ICON,
                ))
                .into_any_element(),
            capture,
        ))
        .children(crate::live::views::tile_badge(c, tab))
        .children(status(c, tab, capture, folder.is_some()))
        .when(c.host.agent_holds(&tab.id), |this| {
            this.child(crate::sidebar::tab_row::agent_mark(
                c,
                &tab.id,
                sidebar::PINNED_TILE_RADIUS,
            ))
        })
        .into_any_element()
}

fn retired_backdrop_sweep(c: &Chrome) -> impl IntoElement {
    let host = Arc::clone(c.host);
    gpui::canvas(
        move |_, window, _| {
            if !host.has_retired_backdrops() {
                return;
            }
            window.on_next_frame(move |window, cx| {
                let retired = host.take_retired_backdrops();
                if retired.is_empty() {
                    return;
                }
                for image in retired {
                    cx.drop_image(image, Some(window));
                }
                window.refresh();
                cx.refresh_windows();
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

fn grid_row(cells: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .gap(px(sidebar::PINNED_TILE_GAP))
        .children(cells)
        .into_any_element()
}

enum GridSlot<'a> {
    Cell(&'a TileCell),
    Gap,
}

fn slot_tab<'a>(slot: &GridSlot<'a>) -> Option<&'a Arc<Tab>> {
    match slot {
        GridSlot::Cell(cell) => match *cell {
            TileCell::Tab(tab) => Some(tab),
            TileCell::Folder { .. } => None,
        },
        GridSlot::Gap => None,
    }
}

fn joined_rows(
    c: &Chrome,
    glass_group: u64,
    slots: &[GridSlot],
    columns: usize,
    width: f32,
    gap: f32,
    mut element: impl FnMut(&GridSlot, Option<SplitSeat>) -> AnyElement,
) -> Vec<AnyElement> {
    let splits: Vec<Option<ardia_state::SplitId>> = slots
        .iter()
        .map(|slot| {
            slot_tab(slot).and_then(|tab| c.state.split_of(tab.id.as_str()).map(|s| s.id.clone()))
        })
        .collect();
    let columns = columns.max(1);
    let runs = pinned_split::split_runs(&splits, columns);
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut at = 0;
    while at < slots.len() {
        if at > 0 && at % columns == 0 {
            rows.push(grid_row(std::mem::take(&mut cells)));
        }
        let joined_run = runs
            .iter()
            .find(|run| run.start == at)
            .zip(splits[at].clone());
        let Some((run, split)) = joined_run else {
            cells.push(element(&slots[at], None));
            at += 1;
            continue;
        };
        let open = pinned_split::split_shown(c, &split);
        let members: Vec<Arc<Tab>> = slots[run.clone()]
            .iter()
            .filter_map(slot_tab)
            .cloned()
            .collect();
        let backed = pinned_split::card_backed(
            row_look::quiet(c),
            open,
            pinned_split::split_bare(c, &members),
        );
        let mut joined = Vec::new();
        for index in run.clone() {
            if index > run.start {
                joined.push(pinned_split::split_divider(c, gap, backed));
            }
            joined.push(element(
                &slots[index],
                Some(SplitSeat {
                    first: index == run.start,
                    last: index + 1 == run.end,
                    open,
                }),
            ));
        }
        cells.push(pinned_split::split_frame(
            c,
            glass_group,
            &split,
            &members,
            open,
            pinned_split::split_card_width(width, gap, run.len()),
            joined,
        ));
        at = run.end;
    }
    if !cells.is_empty() {
        rows.push(grid_row(cells));
    }
    rows
}

fn gap_tile(width: f32) -> AnyElement {
    div()
        .flex_none()
        .w(px(width))
        .h(px(sidebar::pinned_tile_height()))
        .into_any_element()
}

pub(crate) fn folder_face(
    id: gpui::ElementId,
    width: f32,
    look: &Look,
    style: TileStyle,
    glass_group: u64,
    open: bool,
    hovered: Option<bool>,
) -> gpui::Stateful<gpui::Div> {
    let tokens = style.tokens;
    let glass = style.glass(look);
    let ink = style.ink(&look.p);
    let (hover, pressed, rest) = (ink.hover, ink.pressed, ink.rest);
    let lit = open || hovered == Some(true);
    tile_frame(id, width, None)
        .when(glass, |this| {
            this.group(GLASS_CONTROL_GROUP).child(grouped_tile_glass(
                look,
                sidebar::PINNED_TILE_RADIUS,
                if lit {
                    GlassState::Lit
                } else {
                    GlassState::Rest
                },
                glass_group,
            ))
        })
        .when(!glass, |this| {
            this.bg(if lit { hover } else { rest })
                .when_some(ink.stroke, |this, stroke| {
                    this.border(px(sidebar::PINNED_RESTING_HAIRLINE))
                        .border_color(stroke)
                })
        })
        .when(open, |this| {
            this.border(px(1.)).border_color(tokens.drag_border)
        })
        .when(!glass, |this| this.active(move |style| style.bg(pressed)))
        .when(!glass && hovered.is_none() && !open, |this| {
            this.hover(move |style| style.bg(hover))
        })
}

fn folder_tile(
    c: &Chrome,
    glass_group: u64,
    folder: &TileFolder,
    members: &folders::FolderMembers,
    width: f32,
) -> AnyElement {
    let drag_source = members.first().map(|lead| {
        (
            drag_payload(c, lead),
            c.drag_source(),
            Arc::clone(lead),
            folder.clone(),
            std::rc::Rc::clone(members),
            DropContext::new(c),
        )
    });
    let key = c.window.id.as_str().to_owned();
    let open = folders::folder_open(&c.window.id, &folder.id);
    let hover_key = folders::folder_hover_key(&folder.id);
    let hovered = row_look::is_hovered(&key, &hover_key);
    let hover_redraw = crate::window::panes::redraw_part();
    let hover_window = key.clone();
    folder_face(
        row_id("folder-tile", &folder.id),
        width,
        c.look,
        TileStyle::of(c),
        glass_group,
        open,
        Some(hovered),
    )
    .a11y_button(folders::folder_label(folder))
    .aria_expanded(open)
    .debug_selector(|| "folder-tile".into())
    .on_hover(crate::sidebar::scroll_hold::held_hover(
        hover_window.clone(),
        format!("folder-tile:{hover_key}"),
        move |hovered, window, cx| {
            row_look::set_hovered(
                &hover_window,
                &hover_key,
                *hovered,
                hover_redraw,
                window,
                cx,
            )
        },
    ))
    .on_mouse_down(MouseButton::Left, folders::folder_press(c, folder))
    .on_mouse_down(MouseButton::Right, {
        let emit = c.emit.clone();
        let folder = folder.id.clone();
        move |event, window, cx| {
            cx.stop_propagation();
            emit.send(
                Msg::Menu(Some((
                    MenuTarget::TileFolderActions(folder.clone()),
                    event.position,
                ))),
                window,
                cx,
            );
        }
    })
    .when_some(
        drag_source,
        move |this, (payload, source, tab, folder, members, drops)| {
            let press_key = key.clone();
            let lead = payload.tab.clone();
            this.on_mouse_down(MouseButton::Left, move |event, _, _| {
                drag::note_press(&press_key, event.position)
            })
            .on_drag(payload, move |_, grab, window, cx| {
                let props = source.snapshot();
                let c = props.chrome().ink();
                let mut ghost =
                    Ghost::new(&c, &tab, DragKind::Tile, drag::row_ghost_width(&c), width);
                ghost.favicon = Favicon::Glyph(Icon::Folder);
                let members = folders::folder_ghost(&c, &mut ghost, &folder, &members);
                drag::begin(&key, &lead, DragKind::Tile, &drops, grab, &ghost);
                drag::begin_folder(&key, &folder.id, members);
                hover_card::dismiss(&key, window, cx);
                window.refresh();
                ghost.card = ghost.card.snapped(window);
                cx.new(|_| ghost.view())
            })
        },
    )
    .child(folders::folder_mosaic(c, members, width))
    .into_any_element()
}

fn cell_element(
    c: &Chrome,
    glass_group: u64,
    cell: &TileCell,
    width: f32,
    drops: &DropContext,
    seat: Option<SplitSeat>,
) -> AnyElement {
    match cell {
        TileCell::Tab(tab) => tile(c, glass_group, tab, width, drops, None, None, seat),
        TileCell::Folder { folder, members } => match folders::shown_folder_tab(c, members) {
            Some(tab) => div()
                .relative()
                .flex_none()
                .child(tile(
                    c,
                    glass_group,
                    &tab,
                    width,
                    drops,
                    Some((folder, members)),
                    Some(std::rc::Rc::new(folders::folder_press(c, folder))),
                    None,
                ))
                .child(folders::folder_badge(c.p.text_secondary))
                .into_any_element(),
            None => folder_tile(c, glass_group, folder, members, width),
        },
    }
}

pub const FOLDER_RING_OUTSET: f32 = 3.0;
pub const FOLDER_RING_WIDTH: f32 = 2.0;
pub const FOLDER_RING_FROM_SCALE: f32 = 0.92;

thread_local! {
    static RINGS: std::cell::RefCell<std::collections::HashMap<(String, TabId), drag_motion::Slide>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub fn folder_rings(
    window: &str,
    heads: &[TabId],
    target: Option<&TabId>,
    now: std::time::Instant,
) -> (Vec<(TabId, f32)>, bool) {
    RINGS.with(|cell| {
        let mut rings = cell.borrow_mut();
        if let Some(target) = target {
            rings
                .entry((window.to_owned(), target.clone()))
                .or_insert_with(|| drag_motion::Slide::resting(0.0, drag_motion::ROOM_OMEGA));
        }
        let mut shown = Vec::new();
        let mut moving = false;
        rings.retain(|(win, head), slide| {
            if win != window {
                return true;
            }
            let on = target == Some(head) && heads.contains(head);
            slide.aim(if on { 1.0 } else { 0.0 }, now);
            let value = slide.value(now);
            let still = slide.moving(now);
            moving |= still;
            if value > 0.0 || still {
                shown.push((head.clone(), value));
            }
            on || still || value > 0.0
        });
        (shown, moving)
    })
}

fn folder_drop_ring(c: &Chrome, head: &TabId, shown: f32) -> AnyElement {
    let tokens = row_look::tokens_of(c);
    div()
        .id(row_id("folder-drop-ring", head.as_str()))
        .debug_selector(|| "folder-drop-ring".into())
        .absolute()
        .left(px(-FOLDER_RING_OUTSET))
        .top(px(-FOLDER_RING_OUTSET))
        .right(px(-FOLDER_RING_OUTSET))
        .bottom(px(-FOLDER_RING_OUTSET))
        .rounded(px(sidebar::PINNED_TILE_RADIUS + FOLDER_RING_OUTSET))
        .continuous_corners()
        .border(px(FOLDER_RING_WIDTH))
        .border_color(tokens.drop_mark)
        .bg(tokens.folder_drop_fill)
        .opacity(shown)
        .scale(FOLDER_RING_FROM_SCALE + (1.0 - FOLDER_RING_FROM_SCALE) * shown)
        .into_any_element()
}

pub fn cell_head(cell: &TileCell) -> Option<&TabId> {
    match cell {
        TileCell::Tab(tab) => Some(&tab.id),
        TileCell::Folder { members, .. } => members.first().map(|t| &t.id),
    }
}

type FolderableKey = (usize, usize, String);

thread_local! {
    static FOLDERABLE: std::cell::RefCell<Option<(FolderableKey, std::rc::Rc<std::collections::HashSet<TabId>>)>> =
        const { std::cell::RefCell::new(None) };
}

fn folderable(c: &Chrome) -> std::rc::Rc<std::collections::HashSet<TabId>> {
    let key: FolderableKey = (
        Arc::as_ptr(&c.state.tabs) as usize,
        Arc::as_ptr(&c.state.windows) as usize,
        c.window.id.as_str().to_owned(),
    );
    if let Some(hit) = FOLDERABLE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|(cached, _)| *cached == key)
            .map(|(_, ids)| ids.clone())
    }) {
        return hit;
    }
    let ids: std::rc::Rc<std::collections::HashSet<TabId>> = std::rc::Rc::new(
        c.window
            .tab_ids
            .iter()
            .filter(|id| {
                c.state.tab(id.as_str()).is_some_and(|t| {
                    !matches!(
                        &t.pin,
                        Some(ardia_state::model::TabPin::Tile { folder: Some(_) })
                    )
                })
            })
            .cloned()
            .collect(),
    );
    FOLDERABLE.with(|cell| *cell.borrow_mut() = Some((key, ids.clone())));
    ids
}

pub fn pinned_grid(
    c: &Chrome,
    profile: &ProfileId,
    tiles: &[Arc<Tab>],
    inner_width: f32,
    place: GridPlace,
) -> AnyElement {
    let glass_group = pinned_grid_glass_group(profile.as_str());
    let balanced = c.state.settings.balanced_top_apps;
    let (tile, dragged_folder, aimed) = drag::with_drag(c.window.id.as_str(), |s| {
        let lifted = s.grip.lift.is_lifted();
        (
            (lifted && s.kind == DragKind::Tile).then(|| s.tab.clone()),
            s.subject
                .folder()
                .filter(|_| lifted)
                .map(|(id, _)| id.to_owned()),
            s.aim.spot.is_some() || s.aim.into.is_some(),
        )
    });
    let dragged_tile = tile.as_ref();
    let all = folders::tile_cells(tiles);
    let home = dragged_tile.and_then(|id| {
        all.iter()
            .position(|cell| matches!(cell, TileCell::Tab(tab) if &tab.id == id))
    });
    let home = home.or_else(|| {
        dragged_folder.as_ref().and_then(|id| {
            all.iter().position(
                |cell| matches!(cell, TileCell::Folder { folder, .. } if &folder.id == id),
            )
        })
    });
    let cells: Vec<&TileCell> = all
        .iter()
        .filter(|cell| !matches!(cell, TileCell::Tab(tab) if Some(&tab.id) == dragged_tile))
        .filter(|cell| {
            !matches!(cell, TileCell::Folder { folder, .. } if Some(&folder.id) == dragged_folder.as_ref())
        })
        .collect();
    let resting_gap = home
        .filter(|_| !aimed || !cells.is_empty())
        .map(|_| drag::resting_tile_gap(home, cells.len(), aimed));
    let gap_at = drag::tile_gap_index(c)
        .or(resting_gap)
        .map(|i| i.min(cells.len()));
    let total = cells.len() + usize::from(gap_at.is_some());
    let scale = DeviceScale::of(c);
    let fit = fitted_grid(total, inner_width, balanced, scale);
    let (columns, width, gap) = (fit.columns, fit.width, fit.gap);
    let drops = DropContext::new(c);
    let heads: Vec<(TabId, bool)> = cells
        .iter()
        .filter_map(|cell| {
            cell_head(cell).map(|head| (head.clone(), matches!(cell, TileCell::Folder { .. })))
        })
        .collect();
    let can_folder = folderable(c);
    let folder_target = drag::folder_target(c);
    let cell_heads: Vec<TabId> = cells
        .iter()
        .filter_map(|cell| cell_head(cell).cloned())
        .collect();
    let (rings, rings_moving) = folder_rings(
        c.window.id.as_str(),
        &cell_heads,
        folder_target.as_ref(),
        motion_clock::now(),
    );
    let target = GridTarget {
        window: c.window.id.as_str().to_owned(),
        emit: c.emit.clone(),
        sidebar: c.layout.shown_sidebar().map(|r| (r.x, r.w)),
        cells: cells.len(),
        home,
        inner: inner_width,
        balanced,
        scale,
        heads: std::rc::Rc::new(heads),
        folders: c.state.settings.top_app_folders,
        can_folder,
        current: drops.current,
        place,
    };
    let drop_ctx = drops.clone();
    if cells.is_empty() && gap_at.is_none() {
        return div()
            .id("pinned-grid")
            .w(px(inner_width))
            .on_drag_move::<TabDrag>(move |event, window, cx| target.moved(event, window, cx))
            .on_drop(move |drag: &TabDrag, window, cx| drop_ctx.drop(drag, window, cx))
            .on_drag_move::<gpui::ExternalItems>({
                let key = c.window.id.as_str().to_owned();
                move |event, window, _| {
                    if event.bounds.contains(&event.event.position) {
                        drag::external_left_rows(&key, window)
                    }
                }
            })
            .on_drop(drag::tile_link_drop(c))
            .child(drag::pin_slot_zone(c))
            .into_any_element();
    }
    let mut slots: Vec<GridSlot> = cells.iter().copied().map(GridSlot::Cell).collect();
    if let Some(at) = gap_at {
        slots.insert(at, GridSlot::Gap);
    }
    let window = c.window.id.as_str();
    let laid: Vec<Option<&TileCell>> = slots
        .iter()
        .map(|slot| match slot {
            GridSlot::Cell(cell) => Some(*cell),
            GridSlot::Gap => None,
        })
        .collect();
    let calm = drag::active(c) || drag_motion::busy(window);
    let transition_moving = tile_transition::grid_step(c, profile.as_str(), &laid, fit, !calm);
    let rows = joined_rows(c, glass_group, &slots, columns, width, gap, |slot, seat| {
        let GridSlot::Cell(cell) = slot else {
            return gap_tile(width);
        };
        let ring = cell_head(cell).and_then(|head| {
            rings
                .iter()
                .find(|(h, _)| h == head)
                .map(|(h, v)| (h.clone(), *v))
        });
        let seat_bits = seat.map_or(0u64, |s| {
            1 | (u64::from(s.first) << 1) | (u64::from(s.last) << 2) | (u64::from(s.open) << 3)
        });
        let tab_status = |tab: &Arc<Tab>| {
            let cap = match c.host.tab_capture(&tab.id) {
                None => 0u64,
                Some(crate::host_data::CaptureBadge::Recording) => 1,
                Some(crate::host_data::CaptureBadge::Screen) => 2,
            };
            let peek_ptr = crate::content::peek_overlay::peek_opened_from(c.state, &tab.id)
                .map_or(0u64, |peeked| peeked as *const Tab as usize as u64);
            cap | (u64::from(c.host.media_pip_open(&tab.id)) << 2)
                | (u64::from(
                    crate::sidebar::tile_letters::open_tab(window).as_ref() == Some(&tab.id),
                ) << 3)
                    ^ peek_ptr.rotate_left(17)
        };
        let (tabs_hash, tile_live) = match cell {
            TileCell::Tab(tab) => (
                crate::window::parts::tab_deps([tab]) ^ tab_status(tab).rotate_left(41),
                crate::sidebar::tab_row::list_in_motion(c)
                    || ring.is_some()
                    || crate::sidebar::tab_badge_motion::tab_in_motion(window, &tab.id),
            ),
            TileCell::Folder { folder, members } => {
                let open_bit = u64::from(folders::folder_open(&c.window.id, &folder.id));
                let status_bits = members.iter().enumerate().fold(0u64, |acc, (i, t)| {
                    acc ^ tab_status(t).rotate_left((i * 5) as u32)
                });
                (
                    crate::window::parts::tab_deps(members.iter())
                        ^ open_bit.rotate_left(41)
                        ^ status_bits.rotate_left(45),
                    crate::sidebar::tab_row::list_in_motion(c)
                        || ring.is_some()
                        || members.iter().any(|t| {
                            crate::sidebar::tab_badge_motion::tab_in_motion(window, &t.id)
                        }),
                )
            }
        };
        let swept =
            tile_transition::effect(window, Surface::Sidebar, profile.as_str(), &cell_key(cell));
        let swept = swept.is_some();
        let tile_live = tile_live || swept;
        let tile_deps = tabs_hash
            ^ u64::from(swept).rotate_left(53)
            ^ crate::window::active_switch::cell_bits(c, cell).rotate_left(59)
            ^ u64::from(width.to_bits()).rotate_left(7)
            ^ glass_group.rotate_left(13)
            ^ scale.bits().rotate_left(23)
            ^ seat_bits.rotate_left(31);
        let (cell_owned, drops_owned) = ((*cell).clone(), drops.clone());
        let tile_key = match cell {
            TileCell::Tab(t) => row_key("tile", t.id.as_str()),
            TileCell::Folder { folder, .. } => row_key("tile:folder", &folder.id),
        };
        let element = div()
            .flex_none()
            .w(px(width))
            .h(px(sidebar::pinned_tile_height()))
            .child(crate::window::parts::sidebar_part(
                c,
                tile_key,
                tile_deps,
                tile_live,
                move |c| cell_element(c, glass_group, &cell_owned, width, &drops_owned, seat),
            ))
            .into_any_element();
        match ring {
            Some((head, shown)) => div()
                .relative()
                .flex_none()
                .child(folder_drop_ring(c, &head, shown))
                .child(element)
                .into_any_element(),
            None => element,
        }
    });
    let resting = target.clone().aim_resting();
    div()
        .id("pinned-grid")
        .debug_selector(|| "pinned-grid".into())
        .relative()
        .flex()
        .flex_col()
        .gap(px(sidebar::PINNED_TILE_GAP))
        .w(px(inner_width))
        .on_drag_move::<TabDrag>(move |event, window, cx| target.moved(event, window, cx))
        .child(resting)
        .child(retired_backdrop_sweep(c))
        .on_drop(move |drag: &TabDrag, window, cx| drop_ctx.drop(drag, window, cx))
        .on_drag_move::<gpui::ExternalItems>({
            let key = c.window.id.as_str().to_owned();
            move |event, window, _| {
                if event.bounds.contains(&event.event.position) {
                    drag::external_left_rows(&key, window)
                }
            }
        })
        .on_drop(drag::tile_link_drop(c))
        .children(rows)
        .when(rings_moving || transition_moving, |this| {
            this.child(crate::sidebar::tab_row::frame_pump())
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_theme::{RgbaColor, tokens};

    fn palette(appearance: gpui::WindowAppearance) -> crate::look::Palette {
        let state = ardia_state::BrowserState::from_session(
            ardia_state::persistence::session::SessionData::fresh(
                ardia_state::persistence::session::LoadOptions::default(),
            ),
            0,
        );
        crate::look::Look::new(&state, "missing", appearance).p
    }

    #[test]
    fn tiles_and_hover_card_buttons_share_the_classic_fill_and_the_quiet_minimalism_fill() {
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = palette(appearance);
            let tokens = row_look::sidebar_tokens(p.dark, false);
            let classic = tile_ink_of(&p, &tokens, false);
            assert_eq!(
                classic,
                TileInk {
                    rest: p.pinned_resting,
                    hover: p.tab_hover,
                    pressed: p.tab_pressed,
                    stroke: Some(p.pinned_resting_stroke),
                }
            );
            let quiet = tile_ink_of(&p, &tokens, true);
            assert_eq!(
                quiet,
                TileInk {
                    rest: tokens.quiet_tile,
                    hover: tokens.quiet_wash,
                    pressed: tokens.quiet_pressed,
                    stroke: None,
                }
            );
        }
    }

    #[test]
    fn template_icons_fill_with_their_colour_and_get_a_white_glyph() {
        let selection = dock_selection(
            IconTheme::Template {
                mean: RgbaColor::hex(0x1DA1F2),
                spread: 0.0,
            },
            &tokens::DARK,
            SelectionStyle::Classic,
        );
        let look = tile_look(&selection);
        assert!(look.white_glyph);
        assert_eq!(look.fill, hsla(RgbaColor::hex(0x1DA1F2)));
        assert_eq!(look.ring.map(|(_, width)| width), Some(3.0));
    }

    #[test]
    fn a_folder_cell_drops_before_its_first_member() {
        use ardia_state::model::TabPin;
        use ardia_state::{ProfileId, WindowId};
        let folder = TileFolder {
            id: "f".into(),
            name: "Work".into(),
            renamed_at: None,
        };
        let make = |id: &str, folder: Option<TileFolder>| {
            let mut tab = Tab::new(
                TabId::new(id),
                WindowId::new("w"),
                ProfileId::default_profile(),
                "https://a.test/",
                0,
            );
            tab.pin = Some(TabPin::Tile { folder });
            Arc::new(tab)
        };
        let tiles = vec![
            make("a", None),
            make("b", Some(folder.clone())),
            make("c", Some(folder)),
            make("d", None),
        ];
        let heads: Vec<String> = folders::tile_cells(&tiles)
            .iter()
            .filter_map(cell_head)
            .map(|id| id.to_string())
            .collect();
        assert_eq!(heads, vec!["a", "b", "d"]);
    }

    #[test]
    fn the_folder_ring_springs_in_and_back_out() {
        let now = std::time::Instant::now();
        let head = TabId::new("ring-head");
        let heads = vec![head.clone()];
        let ms = |n: u64| now + std::time::Duration::from_millis(n);
        let (shown, moving) = folder_rings("ring-w", &heads, Some(&head), now);
        assert_eq!(shown, vec![(head.clone(), 0.0)]);
        assert!(moving);
        let (shown, moving) = folder_rings("ring-w", &heads, Some(&head), ms(16));
        assert!(moving && shown[0].1 > 0.0 && shown[0].1 < 1.0);
        let (shown, _) = folder_rings("ring-w", &heads, Some(&head), ms(300));
        assert!((shown[0].1 - 1.0).abs() < 1e-3);
        let (shown, moving) = folder_rings("ring-w", &heads, None, ms(316));
        assert!(moving && shown[0].1 > 0.0 && shown[0].1 <= 1.0);
        let (shown, moving) = folder_rings("ring-w", &heads, None, ms(330));
        assert!(moving && shown[0].1 < 1.0);
        let (shown, moving) = folder_rings("ring-w", &heads, None, ms(700));
        assert!(shown.is_empty() && !moving);
    }

    #[test]
    fn balanced_grids_spread_tiles_over_even_rows() {
        assert_eq!(pin_grid(5, 178., false).0, 3);
        assert_eq!(pin_grid(5, 400., false).0, 5);
        assert_eq!(pin_grid(5, 400., true).0, 3);
        assert_eq!(pin_grid(8, 400., true).0, 4);
        assert_eq!(pin_grid(3, 178., false).1, 55.0);
    }

    fn gpui_pixels(points: f32, scale: DeviceScale) -> f32 {
        let pixels = (points * scale.interface) * scale.backing;
        (pixels.abs() - 0.5).ceil().copysign(pixels)
    }

    #[test]
    fn a_grid_row_fits_its_width_once_every_length_is_rounded_to_device_pixels() {
        let mut overflows = Vec::new();
        for backing in [1.0_f32, 2.0, 3.0] {
            for percent in (80..=150).step_by(5) {
                let scale = DeviceScale {
                    interface: percent as f32 / 100.0,
                    backing,
                };
                for quarter in 400..=1600 {
                    let inner = quarter as f32 / 4.0;
                    for count in 1..=8 {
                        for balanced in [false, true] {
                            let (_, width) = pin_grid(count, inner, balanced);
                            let fit = fitted_grid(count, inner, balanced, scale);
                            let row = fit.columns as f32 * gpui_pixels(fit.width, scale)
                                + (fit.columns - 1) as f32
                                    * gpui_pixels(sidebar::PINNED_TILE_GAP, scale);
                            let shrunk = gpui_pixels(width, scale) - gpui_pixels(fit.width, scale);
                            if row > gpui_pixels(inner, scale) || shrunk > 2.0 {
                                overflows.push((backing, percent, inner, count, balanced));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            overflows.is_empty(),
            "{} grids overflow or shrink past two device pixels, first {:?}",
            overflows.len(),
            overflows.first()
        );
    }

    #[test]
    fn a_grid_follows_gpuis_interface_then_backing_rounding_on_a_3x_display() {
        let scale = DeviceScale {
            interface: 0.85,
            backing: 3.0,
        };
        let fit = fitted_grid(2, 150.0, false, scale);
        let row =
            2.0 * gpui_pixels(fit.width, scale) + gpui_pixels(sidebar::PINNED_TILE_GAP, scale);
        assert!(
            row <= gpui_pixels(150.0, scale),
            "{row} px in a {} px grid",
            gpui_pixels(150.0, scale)
        );
    }

    #[test]
    fn a_grid_at_100_percent_keeps_its_half_point_tiles() {
        let fit = fitted_grid(
            3,
            178.0,
            false,
            DeviceScale {
                interface: 1.0,
                backing: 2.0,
            },
        );
        assert_eq!((fit.columns, fit.width, fit.gap), (3, 55.0, 6.0));
        let unknown = fitted_grid(
            3,
            178.0,
            false,
            DeviceScale {
                interface: 1.0,
                backing: 0.0,
            },
        );
        assert_eq!((unknown.columns, unknown.width), (3, 55.0));
    }

    #[test]
    fn a_selected_glass_tile_draws_a_soft_light_two_point_ring() {
        let theme = IconTheme::Default;
        let look = glass_ring(
            glass_selection(tile_look(&dock_selection(
                theme,
                &tokens::DARK,
                SelectionStyle::Glass,
            ))),
            theme,
        );
        assert_eq!(
            look.ring,
            Some((Hsla::white().opacity(SOFT_LIGHT_RING_ALPHA), GLASS_RING))
        );
        assert!(look.inner.is_none());
        let blur = IconTheme::Blur {
            mean: RgbaColor::hex(0x3366CC),
            spread: 0.0,
        };
        let tinted = glass_ring(
            TileLook {
                fill: Hsla::transparent_black(),
                ring: Some((hsla(RgbaColor::hex(0x3366CC)), 3.0)),
                inner: None,
                white_glyph: false,
            },
            blur,
        );
        assert_eq!(
            tinted.ring,
            Some((hsla(RgbaColor::hex(0x3366CC)), GLASS_RING))
        );
    }

    #[test]
    fn dark_tinted_glass_tiles_never_draw_an_opaque_white_border() {
        let green = ardia_theme::Theme::preset(
            ardia_theme::profile_theme::ThemeFamily::Preset(
                ardia_theme::tokens::ProfileColor::Green,
            ),
            true,
        );
        let template = IconTheme::Template {
            mean: RgbaColor::hex(0x111111),
            spread: 0.0,
        };
        for theme in [IconTheme::Default, template] {
            let look = glass_ring(
                glass_selection(tile_look(&dock_selection(
                    theme,
                    &green.roles,
                    SelectionStyle::Glass,
                ))),
                theme,
            );
            let (color, width) = look.ring.expect("selected glass tile has a ring");
            assert_eq!(width, GLASS_RING);
            assert!(
                (color.a - SOFT_LIGHT_RING_ALPHA).abs() < 1e-4,
                "expected soft-light ring alpha {SOFT_LIGHT_RING_ALPHA}, got {}",
                color.a
            );
            assert!(color.a < 0.5, "glass tile ring must not be opaque white");
        }
    }

    #[test]
    fn the_default_selection_draws_a_rim() {
        let look = tile_look(&dock_selection(
            IconTheme::Default,
            &tokens::DARK,
            SelectionStyle::Classic,
        ));
        assert!(!look.white_glyph);
        assert!(look.inner.is_some());
        assert_eq!(look.fill, hsla(tokens::DARK.pinned_selected_fill));
    }
}
