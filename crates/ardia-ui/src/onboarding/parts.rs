use ardia_theme::RgbaColor;
use ardia_theme::tokens::{concentric, radius, space};
use gpui::{
    AnyElement, App, ClickEvent, FontWeight, Hsla, IntoElement, ParentElement, SharedString,
    Styled, Window, div, prelude::*,
};

use crate::look::Look;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::theme_bridge::hsla;
use crate::primitives::{controls::shadow, hover_fill::pressed_scale};
use crate::scale::px;

pub const COLUMN: f32 = 432.0;
pub const COLUMN_PAD: f32 = 32.0;
pub const TITLE_BAR: f32 = 46.0;
pub const PREVIEW_BELOW: f32 = 880.0;
pub const SECTION_GAP: f32 = 64.0;
pub const PEEK_OPACITY: f32 = 0.28;
pub const PANE_MARGIN: f32 = 16.0;
pub const PANE_PAD: f32 = 40.0;
pub const MOCK_ASPECT: f32 = 1.42;
pub const MOCK_MAX_WIDTH: f32 = 760.0;
pub const BAR_HEIGHT: f32 = 84.0;
pub const BUTTON_HEIGHT: f32 = 36.0;
const BUTTON_RADIUS: f32 = BUTTON_HEIGHT / 2.;
pub const PANEL_BORDER: f32 = 1.;
pub const CONTENT_WIDTH: f32 = 368.0;
pub const TILE_WIDTH: f32 = (CONTENT_WIDTH - space::M * 3.0) / 4.0;
pub const DISABLED_OPACITY: f32 = 0.4;
pub const SECTION_SCROLL_MS: f32 = 600.0;

#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub dark: bool,
    pub title: Hsla,
    pub subtitle: Hsla,
    pub row: Hsla,
    pub row_border: Hsla,
    pub row_subtitle: Hsla,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_text: Hsla,
    pub button: Hsla,
    pub button_hover: Hsla,
    pub button_text: Hsla,
    pub outlined_hover: Hsla,
    pub no_thanks_border: Hsla,
    pub no_thanks_text: Hsla,
    pub icon_container: Hsla,
    pub tile: Hsla,
    pub tile_lit: Hsla,
    pub tile_border: Hsla,
    pub tile_border_selected: Hsla,
    pub progress_track: Hsla,
    pub separator: Hsla,
    pub ring_fill: Hsla,
    pub ring_border: Hsla,
    pub ring_on: Hsla,
    pub stage: Hsla,
    pub card: Hsla,
    pub tile_shadow: Hsla,
    pub selected_shadow: Hsla,
    pub pane_shadow: Hsla,
    pub steps: Hsla,
    pub flow_glyph: Hsla,
    pub glass: bool,
    pub glass_rest: Hsla,
    pub glass_active: Hsla,
}

fn w(alpha: f32) -> Hsla {
    hsla(RgbaColor::white(alpha))
}

fn b(alpha: f32) -> Hsla {
    hsla(RgbaColor::black(alpha))
}

impl Ink {
    pub fn of(look: &Look) -> Ink {
        let roles = &look.theme.roles;
        let dark = look.dark;
        let common = |ink: Ink| Ink {
            primary_text: hsla(roles.on_primary),
            separator: hsla(roles.divider),
            ring_fill: hsla(roles.ring_radio_fill),
            ring_border: hsla(roles.ring_radio_border),
            ring_on: hsla(roles.ring_radio_on),
            stage: hsla(roles.card),
            glass: look.glass,
            glass_rest: hsla(crate::primitives::glass::control_glass_tint(
                &look.theme,
                crate::primitives::glass::GlassState::Rest,
                crate::primitives::glass::GlassLook::of_look(look).tint,
            )),
            glass_active: hsla(crate::primitives::glass::control_glass_tint(
                &look.theme,
                crate::primitives::glass::GlassState::Active,
                crate::primitives::glass::GlassLook::of_look(look).tint,
            )),
            ..ink
        };
        if dark {
            common(Ink {
                dark,
                title: w(1.0),
                subtitle: w(0.6),
                row: w(0.08),
                row_border: w(0.16),
                row_subtitle: w(0.6),
                primary: w(0.85),
                primary_hover: w(0.9),
                primary_text: b(1.0),
                button: w(0.08),
                button_hover: w(0.1),
                button_text: w(1.0),
                outlined_hover: w(0.03),
                no_thanks_border: w(0.2),
                no_thanks_text: w(0.5),
                icon_container: w(0.15),
                tile: w(0.06),
                tile_lit: w(0.1),
                tile_border: w(0.07),
                tile_border_selected: w(0.34),
                progress_track: w(0.12),
                separator: w(0.1),
                ring_fill: w(0.1),
                ring_border: w(0.25),
                ring_on: w(1.0),
                stage: hsla(RgbaColor::hex(0x161616)),
                card: hsla(RgbaColor::hex(0x161616)),
                tile_shadow: b(0.3),
                selected_shadow: b(0.4),
                pane_shadow: b(0.35),
                steps: w(0.3),
                flow_glyph: w(0.75),
                glass: false,
                glass_rest: w(0.0),
                glass_active: w(0.0),
            })
        } else {
            common(Ink {
                dark,
                title: b(1.0),
                subtitle: b(0.53),
                row: b(0.015),
                row_border: b(0.08),
                row_subtitle: b(0.6),
                primary: b(0.85),
                primary_hover: b(0.9),
                primary_text: w(1.0),
                button: b(0.08),
                button_hover: b(0.1),
                button_text: b(1.0),
                outlined_hover: b(0.03),
                no_thanks_border: b(0.1),
                no_thanks_text: b(0.5),
                icon_container: b(0.03),
                tile: w(0.9),
                tile_lit: b(0.035),
                tile_border: b(0.06),
                tile_border_selected: b(0.3),
                progress_track: b(0.08),
                separator: b(0.1),
                ring_fill: b(0.05),
                ring_border: b(0.25),
                ring_on: b(1.0),
                stage: w(1.0),
                card: w(1.0),
                tile_shadow: b(0.06),
                selected_shadow: b(0.1),
                pane_shadow: b(0.08),
                steps: b(0.3),
                flow_glyph: b(0.6),
                glass: false,
                glass_rest: w(0.0),
                glass_active: w(0.0),
            })
        }
    }
}

pub type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub const STEP_TITLE_TRACKING: f32 = -0.4;

pub fn step_title(title: &str, ink: &Ink) -> AnyElement {
    crate::primitives::tracked_text::tracked_text(
        crate::settings::rows::shown_keys(title),
        26.,
        32.,
        STEP_TITLE_TRACKING,
    )
    .weight(FontWeight::LIGHT)
    .color(ink.title)
    .into_any_element()
}

pub fn tag(title: impl Into<SharedString>, ink: &Ink) -> AnyElement {
    div()
        .flex()
        .child(
            div()
                .h(px(20.))
                .px(px(space::M))
                .rounded(px(10.))
                .bg(ink.button)
                .flex()
                .items_center()
                .text_size(px(crate::primitives::tokens::type_size::caption()))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink.title)
                .child(title.into()),
        )
        .into_any_element()
}

pub fn section_label(title: impl Into<SharedString>, ink: &Ink) -> AnyElement {
    div()
        .h(px(18.))
        .flex()
        .items_center()
        .text_size(px(crate::primitives::tokens::type_size::small()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink.subtitle)
        .child(title.into())
        .into_any_element()
}

pub fn card_symbol(name: &str, ink: &Ink) -> crate::primitives::icons::IconElement {
    crate::primitives::icons::symbol_icon(name.to_owned(), Icon::Puzzle, 13., ink.title)
}

pub const PRESS_SCALE: f32 = 0.98;
pub const CIRCLE_PRESS_SCALE: f32 = 0.96;

fn button(face: gpui::Div, id: SharedString, title: SharedString) -> gpui::Stateful<gpui::Div> {
    let selector = id.to_string();
    face.id(id)
        .a11y_button(title)
        .debug_selector(move || selector)
}

fn button_face() -> gpui::Div {
    div()
        .h(px(BUTTON_HEIGHT))
        .rounded(px(BUTTON_RADIUS))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(crate::primitives::tokens::type_size::body()))
}

pub fn circle_button(
    id: impl Into<SharedString>,
    title: &'static str,
    ink: &Ink,
    on_click: Option<Click>,
) -> gpui::Stateful<gpui::Div> {
    let ink = *ink;
    button(button_face(), id.into(), title.into())
        .aria_disabled(on_click.is_none())
        .flex_none()
        .w(px(BUTTON_HEIGHT))
        .when(ink.glass, |this| this.child(button_glass()))
        .when(!ink.glass, |this| {
            this.border(px(1.)).border_color(ink.no_thanks_border)
        })
        .map(|this| match on_click {
            Some(click) => this
                .cursor_pointer()
                .hover(move |s| s.bg(ink.outlined_hover))
                .active(|s| pressed_scale(s, CIRCLE_PRESS_SCALE))
                .on_click(click),
            None => this.opacity(DISABLED_OPACITY),
        })
}

pub fn primary_button(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    arrow: bool,
    disabled: bool,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    let ink = *ink;
    let title = title.into();
    button(button_face(), id.into(), title.clone())
        .aria_disabled(disabled)
        .px(px(space::XXL))
        .gap(px(space::S))
        .bg(ink.primary)
        .when(disabled, |this| this.opacity(DISABLED_OPACITY))
        .when(!disabled, |this| {
            this.cursor_pointer()
                .hover(move |s| s.bg(ink.primary_hover))
                .active(|s| pressed_scale(s, PRESS_SCALE))
                .on_click(on_click)
        })
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink.primary_text)
        .child(title)
        .when(arrow, |this| {
            this.child(icon(Icon::ArrowRight, 11., ink.primary_text))
        })
        .into_any_element()
}

pub fn secondary_button(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    filled: bool,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    let title = title.into();
    let hover = if filled && !ink.glass {
        ink.button_hover
    } else {
        ink.outlined_hover
    };
    button(
        secondary_button_face(title.clone(), filled, ink),
        id.into(),
        title,
    )
    .cursor_pointer()
    .hover(move |s| s.bg(hover))
    .active(|s| pressed_scale(s, PRESS_SCALE))
    .on_click(on_click)
    .into_any_element()
}

pub(super) fn secondary_button_face(title: SharedString, filled: bool, ink: &Ink) -> gpui::Div {
    button_face()
        .px(px(space::XL))
        .when(ink.glass, |this| this.child(button_glass()))
        .when(filled && !ink.glass, |this| this.bg(ink.button))
        .when(!filled && !ink.glass, |this| {
            this.border(px(1.)).border_color(ink.no_thanks_border)
        })
        .font_weight(FontWeight::MEDIUM)
        .text_color(if filled {
            ink.button_text
        } else {
            ink.no_thanks_text
        })
        .child(title)
}

pub fn back_button(id: impl Into<SharedString>, ink: &Ink, on_click: Option<Click>) -> AnyElement {
    circle_button(id, "Back", ink, on_click)
        .child(icon(Icon::ChevronLeft, 12., ink.no_thanks_text))
        .into_any_element()
}

pub fn radio_ring(on: bool, ink: &Ink) -> AnyElement {
    div()
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .bg(ink.ring_fill)
        .border(px(if on { 5. } else { 1.5 }))
        .border_color(if on { ink.ring_on } else { ink.ring_border })
        .into_any_element()
}

pub fn check_ring(on: bool, small: bool, ink: &Ink) -> AnyElement {
    let (side, glyph) = if small { (14., 8.) } else { (18., 10.) };
    div()
        .flex_none()
        .size(px(side))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .when(on, |this| {
            this.bg(ink.ring_on)
                .child(icon(Icon::Check, glyph, ink.primary_text))
        })
        .when(!on, |this| {
            this.bg(ink.ring_fill)
                .border(px(1.5))
                .border_color(ink.ring_border)
        })
        .into_any_element()
}

fn card_shadows(selected: bool, ink: &Ink) -> Vec<gpui::BoxShadow> {
    if selected {
        vec![shadow(ink.selected_shadow, 5., 14.)]
    } else {
        vec![shadow(ink.tile_shadow, 3., 10.)]
    }
}

pub fn panel(ink: &Ink) -> gpui::Div {
    div()
        .rounded(px(radius::panel()))
        .border(px(PANEL_BORDER))
        .border_color(ink.tile_border)
}

fn panel_overlay() -> gpui::Div {
    div()
        .absolute()
        .top(px(-PANEL_BORDER))
        .left(px(-PANEL_BORDER))
        .right(px(-PANEL_BORDER))
        .bottom(px(-PANEL_BORDER))
        .rounded(px(radius::panel()))
}

pub fn icon_box(side: f32, ink: &Ink) -> gpui::Div {
    div()
        .flex_none()
        .size(px(side))
        .rounded(px(radius::tile()))
        .bg(ink.icon_container)
        .flex()
        .items_center()
        .justify_center()
}

pub fn option_panel(ink: &Ink) -> gpui::Div {
    panel(ink)
        .min_h(px(46.))
        .py(px(space::M))
        .px(px(space::L))
        .flex()
        .gap(px(space::L))
}

pub fn option_radio(
    id: impl Into<SharedString>,
    title: &str,
    selected: bool,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    let ink = *ink;
    let id: SharedString = id.into();
    let selector = id.to_string();
    let face = selector.clone();
    let card = option_panel(&ink)
        .id(id)
        .a11y(Role::RadioButton, title.to_owned())
        .a11y_toggled(selected)
        .debug_selector(move || face)
        .items_center()
        .cursor_pointer()
        .on_click(on_click);
    let card = card_face(
        card,
        SharedString::from(format!("{selector}-face")),
        CardState::choice(selected),
        &ink,
    );
    card.child(radio_ring(selected, &ink))
        .child(option_title(title, &ink))
        .into_any_element()
}

fn option_title(title: &str, ink: &Ink) -> gpui::Div {
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(crate::primitives::tokens::type_size::body()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(ink.title)
        .child(crate::settings::rows::shown_keys(title))
}

pub fn option_check(
    id: impl Into<SharedString>,
    glyph: Option<crate::primitives::icons::IconElement>,
    title: &str,
    selected: bool,
    disabled: bool,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    let ink = *ink;
    let id: SharedString = id.into();
    let selector = id.to_string();
    let face = selector.clone();
    let card = option_panel(&ink)
        .id(id)
        .a11y(
            Role::CheckBox,
            crate::settings::rows::shown_keys(title).to_string(),
        )
        .a11y_toggled(selected)
        .aria_disabled(disabled)
        .debug_selector(move || face)
        .items_center();
    card_face(
        card,
        SharedString::from(format!("{selector}-face")),
        if disabled {
            CardState::Disabled
        } else {
            CardState::choice(selected)
        },
        &ink,
    )
    .when(disabled, |this| this.opacity(DISABLED_OPACITY))
    .when(!disabled, |this| this.cursor_pointer().on_click(on_click))
    .when_some(glyph, |this, glyph| {
        this.child(icon_box(28., &ink).child(glyph))
    })
    .child(option_title(title, &ink))
    .child(check_ring(selected, false, &ink))
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileRing {
    pub ring: Option<(Hsla, f32)>,
    pub inner: Option<(Hsla, f32)>,
    pub fill: Hsla,
}

#[allow(clippy::too_many_arguments)]
pub fn select_tile(
    id: impl Into<SharedString>,
    title: &str,
    width: f32,
    height: f32,
    selected: bool,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    ringed_tile(
        id, title, width, height, selected, None, content, ink, on_click,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn check_tile(
    id: impl Into<SharedString>,
    title: &str,
    width: f32,
    height: f32,
    selected: bool,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    role_tile(
        Role::CheckBox,
        id,
        title,
        width,
        height,
        selected,
        None,
        content,
        ink,
        on_click,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn ringed_tile(
    id: impl Into<SharedString>,
    title: &str,
    width: f32,
    height: f32,
    selected: bool,
    ring: Option<TileRing>,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    role_tile(
        Role::RadioButton,
        id,
        title,
        width,
        height,
        selected,
        ring,
        content,
        ink,
        on_click,
    )
}

#[allow(clippy::too_many_arguments)]
fn role_tile(
    role: Role,
    id: impl Into<SharedString>,
    title: &str,
    width: f32,
    height: f32,
    selected: bool,
    ring: Option<TileRing>,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    let ring = ring.filter(|_| selected);
    let ink = *ink;
    let id: SharedString = id.into();
    let selector = id.to_string();
    let face = selector.clone();
    let tile = panel(&ink)
        .id(id)
        .a11y(role, title.to_owned())
        .a11y_toggled(selected)
        .debug_selector(move || face)
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(space::S))
        .border_color(if ring.is_some() {
            gpui::transparent_black()
        } else if selected {
            ink.tile_border_selected
        } else {
            ink.tile_border
        })
        .cursor_pointer()
        .on_click(on_click);
    let tile = card_face(
        tile,
        SharedString::from(format!("{selector}-face")),
        CardState::choice(selected),
        &ink,
    )
    .when_some(ring.filter(|_| !ink.glass), |this, r| this.bg(r.fill));
    tile.when_some(ring.and_then(|r| r.ring), |this, (color, width)| {
        this.child(panel_overlay().border(px(width)).border_color(color))
    })
    .when_some(ring.and_then(|r| r.inner), |this, (color, width)| {
        this.child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(concentric(radius::panel(), PANEL_BORDER)))
                .border(px(width))
                .border_color(color),
        )
    })
    .child(content)
    .child(
        div()
            .max_w(px(width - space::XS * 2.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(crate::primitives::tokens::type_size::caption()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if selected { ink.title } else { ink.subtitle })
            .child(SharedString::from(title.to_owned())),
    )
    .when(selected, |this| {
        this.child(
            div()
                .absolute()
                .top(px(5.))
                .right(px(5.))
                .child(check_ring(true, true, &ink)),
        )
    })
    .into_any_element()
}

#[derive(Clone, Copy)]
pub enum SegmentSize {
    Regular,
    Compact,
}

impl SegmentSize {
    fn geometry(self) -> (f32, f32) {
        match self {
            Self::Regular => (radius::panel(), space::XS),
            Self::Compact => (radius::tile(), space::XXS),
        }
    }

    pub fn track(self, ink: &Ink) -> gpui::Div {
        let (outer, inset) = self.geometry();
        panel(ink)
            .rounded(px(outer))
            .bg(ink.title.opacity(0.05))
            .p(px(inset - PANEL_BORDER))
    }

    pub fn indicator(self, ink: &Ink, selected: bool) -> gpui::Div {
        let (outer, inset) = self.geometry();
        div()
            .rounded(px(concentric(outer, inset)))
            .border(px(PANEL_BORDER))
            .border_color(gpui::transparent_black())
            .when(selected, |el| {
                el.bg(if ink.dark {
                    ink.icon_container
                } else {
                    ink.card
                })
                .border_color(ink.tile_border)
                .shadow(vec![shadow(ink.tile_shadow, 1., 4.)])
            })
    }
}

pub struct Segment {
    pub title: String,
    pub selected: bool,
    pub on_click: Click,
    pub image: Option<std::sync::Arc<gpui::Image>>,
}

pub fn option_row(id: &str, title: &str, mut segments: Vec<Segment>, ink: &Ink) -> AnyElement {
    for segment in &mut segments {
        segment.title = crate::settings::rows::shown_keys(&segment.title).into();
    }
    let ink = *ink;
    let card = id.to_owned();
    let heading = format!("{id}:title");
    let stacked = segments.iter().any(|segment| segment.image.is_some());
    option_panel(&ink)
        .debug_selector(move || card)
        .map(|this| {
            if stacked {
                this.flex_col().items_start().gap(px(space::S))
            } else {
                this.flex_row().items_center().gap(px(space::ML))
            }
        })
        .bg(ink.tile)
        .shadow(card_shadows(false, &ink))
        .child(
            div()
                .debug_selector(move || heading)
                .when(!stacked, |this| this.flex_1().min_w_0())
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ink.title)
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            SegmentSize::Compact
                .track(&ink)
                .flex()
                .flex_row()
                .when(stacked, |this| this.flex_wrap().max_w_full())
                .gap(px(space::XXS))
                .id(SharedString::from(format!("{id}:choices")))
                .a11y(Role::RadioGroup, title.to_owned())
                .children(segments.into_iter().enumerate().map(|(index, segment)| {
                    let selected = segment.selected;
                    let name = format!("{id}:{index}");
                    let selector = name.clone();
                    let image = segment.image.clone();
                    SegmentSize::Compact
                        .indicator(&ink, selected)
                        .id(SharedString::from(name))
                        .a11y(Role::RadioButton, segment.title.clone())
                        .a11y_toggled(selected)
                        .debug_selector(move || selector)
                        .h(px(if image.is_some() { 30. } else { 22. }))
                        .min_w(px(if image.is_some() { 30. } else { 34. }))
                        .px(px(if image.is_some() {
                            space::XXS
                        } else {
                            space::M
                        }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(!selected, |this| {
                            this.hover(move |s| s.bg(ink.outlined_hover))
                        })
                        .on_click(segment.on_click)
                        .text_size(px(crate::primitives::tokens::type_size::caption()))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if selected { ink.title } else { ink.subtitle })
                        .map(|this| match image {
                            Some(image) => this.child(gpui::img(image).size(px(26.))),
                            None => this.child(SharedString::from(segment.title)),
                        })
                })),
        )
        .into_any_element()
}

pub fn round_badge(ink: &Ink) -> gpui::Div {
    panel(ink)
        .rounded_full()
        .bg(ink.card.blend(ink.tile))
        .shadow(card_shadows(false, ink))
}

fn button_glass() -> AnyElement {
    crate::primitives::glass::regular_glass_fill(BUTTON_RADIUS, None)
}

fn card_glass(tint: Hsla) -> AnyElement {
    let radius = concentric(radius::panel(), PANEL_BORDER);
    div()
        .absolute()
        .inset_0()
        .rounded(px(radius))
        .child(crate::primitives::glass::clear_glass_plate(
            None,
            radius,
            crate::primitives::glass::CONTROL_GLASS_STRENGTH,
            gpui::Rgba::from(tint),
        ))
        .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
pub enum CardState {
    Rest,
    Selected,
    Disabled,
    Editor,
}

impl CardState {
    fn choice(selected: bool) -> Self {
        if selected { Self::Selected } else { Self::Rest }
    }
}

pub fn card_face(
    el: gpui::Stateful<gpui::Div>,
    group: SharedString,
    state: CardState,
    ink: &Ink,
) -> gpui::Stateful<gpui::Div> {
    let ink = *ink;
    let lit = state == CardState::Selected;
    let raised = lit || state == CardState::Editor;
    let interactive = matches!(state, CardState::Rest | CardState::Selected);
    if ink.glass {
        let overlay = panel_overlay()
            .when(lit, |this| this.bg(ink.outlined_hover))
            .when(interactive, |el| {
                el.group_hover(group.clone(), move |s| s.bg(ink.outlined_hover))
            });
        el.relative()
            .group(group)
            .child(card_glass(if raised {
                ink.glass_active
            } else {
                ink.glass_rest
            }))
            .child(overlay)
    } else {
        el.bg(if lit { ink.tile_lit } else { ink.tile })
            .shadow(card_shadows(raised, &ink))
            .when(interactive, |el| el.hover(move |s| s.bg(ink.tile_lit)))
    }
}
