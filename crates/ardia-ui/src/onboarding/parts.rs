use crate::primitives::tokens::typography::TextRole;
use ardia_theme::tokens::{SHADE, SPECULAR};
use ardia_theme::tokens::{ShadowLevel, concentric, radius, space};
use gpui::{
    AnyElement, FontWeight, Hsla, IntoElement, ParentElement, SharedString, Styled, div, prelude::*,
};

use crate::look::Look;
use crate::primitives::a11y::Role;
use crate::primitives::controls::flow_buttons::{ChoiceMaterial, Colors};
use crate::primitives::controls::{
    Badge, BadgeTone, Checkbox, ChoiceCard, RadioLook, level_shadow, radio,
};
use crate::primitives::icons::Icon;
use crate::primitives::theme_bridge::hsla;
use crate::primitives::tokens::shadow_color;
use crate::scale::px;

pub const COLUMN: f32 = 432.0;
pub const COLUMN_PAD: f32 = ardia_theme::tokens::space::HUGE;
pub const TITLE_BAR: f32 = 46.0;
pub const PREVIEW_BELOW: f32 = 880.0;
pub const SECTION_GAP: f32 = 64.0;
pub const PEEK_OPACITY: f32 = ardia_theme::tokens::opacity::TINT_HOVER;
pub const PANE_MARGIN: f32 = ardia_theme::tokens::space::XL;
pub const PANE_PAD: f32 = 40.0;
pub const MOCK_ASPECT: f32 = 1.42;
pub const MOCK_MAX_WIDTH: f32 = 760.0;
pub const BAR_HEIGHT: f32 = 84.0;
pub const PANEL_BORDER: f32 = 0.5;
pub const CONTENT_WIDTH: f32 = 368.0;
pub const TILE_GAP: f32 = space::M;
pub const TILE_COLUMNS: f32 = 4.0;
pub const TILE_WIDTH: f32 = (CONTENT_WIDTH - TILE_GAP * (TILE_COLUMNS - 1.0)) / TILE_COLUMNS;

pub const SECTION_SCROLL_SETTLE_MS: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub p: crate::look::Palette,
    choice: ChoiceMaterial,
    pub dark: bool,
    pub title: Hsla,
    pub subtitle: Hsla,
    pub row: Hsla,
    pub row_border: Hsla,
    pub row_subtitle: Hsla,
    pub actions: Colors,
    pub icon_container: Hsla,
    pub tile: Hsla,
    pub tile_border: Hsla,
    pub progress_track: Hsla,
    pub separator: Hsla,
    pub ring_on: Hsla,
    pub stage: Hsla,
    pub card: Hsla,
    pub steps: Hsla,
    pub flow_glyph: Hsla,
}

pub(super) fn highlight(alpha: f32) -> Hsla {
    hsla(SPECULAR.with_alpha(alpha))
}

pub(super) fn shade(alpha: f32) -> Hsla {
    hsla(SHADE.with_alpha(alpha))
}

impl Ink {
    pub fn of(look: &Look) -> Ink {
        let roles = &look.theme.roles;
        let dark = look.dark;
        let actions = Colors::over_backdrop(dark, look.glass);
        let p = actions.control_palette(&look.p);
        let choice = ChoiceMaterial::over_backdrop(look, &p);
        Ink {
            p,
            choice,
            dark,
            actions,
            title: p.text,
            subtitle: p.text_secondary,
            row: p.group_fill,
            row_border: p.group_stroke,
            row_subtitle: p.text_secondary,
            icon_container: look.p.control,
            tile: choice.ink.rest,
            tile_border: choice.ink.edge,
            progress_track: p.progress_track,
            separator: p.divider,
            ring_on: choice.ink.radio.on,
            stage: hsla(roles.card),
            card: if dark {
                hsla(ardia_theme::tokens::ONBOARDING_CARD_DARK)
            } else {
                highlight(1.)
            },
            steps: p.text_tertiary,
            flow_glyph: p.icon,
        }
    }
}

pub use crate::primitives::controls::flow_buttons::{BUTTON_HEIGHT, Click};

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
        .child(Badge::new(title, &ink.p).tone(BadgeTone::Custom {
            fill: ink.actions.button,
            ink: ink.title,
        }))
        .into_any_element()
}

pub fn section_label(title: impl Into<SharedString>, ink: &Ink) -> AnyElement {
    TextRole::SupportingEmphasis
        .apply(div())
        .h(px(18.))
        .flex()
        .items_center()
        .text_color(ink.subtitle)
        .child(title.into())
        .into_any_element()
}

pub fn card_symbol(name: &str, ink: &Ink) -> crate::primitives::icons::IconElement {
    crate::primitives::icons::symbol_icon(name.to_owned(), Icon::Puzzle, 13., ink.title)
}

pub fn radio_ring(on: bool, ink: &Ink) -> AnyElement {
    radio(on, RadioLook::Form, &ink.p).into_any_element()
}

pub fn check_ring(on: bool, small: bool, ink: &Ink) -> AnyElement {
    Checkbox::round_mark(on, small, &ink.p).into_any_element()
}

pub fn drawn_shadows(level: &ShadowLevel, dark: bool, scale: f32) -> Vec<gpui::BoxShadow> {
    vec![level_shadow(
        shadow_color(level, dark),
        &ShadowLevel {
            radius: level.radius * scale,
            offset: level.offset.map(|offset| offset * scale),
            ..*level
        },
    )]
}

pub fn panel(ink: &Ink) -> gpui::Div {
    div()
        .rounded(px(radius::card()))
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
        .rounded(px(radius::card()))
}

pub fn icon_box(side: f32, ink: &Ink) -> gpui::Div {
    div()
        .flex_none()
        .size(px(side))
        .rounded(px(radius::control()))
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
    let card = ChoiceCard::large(
        option_panel(&ink).items_center(),
        id.into(),
        Role::RadioButton,
        title.to_owned(),
        selected,
        Some(on_click),
        &ink.choice,
    );
    card.child(radio_ring(selected, &ink))
        .child(option_title(title, &ink))
        .into_any_element()
}

fn option_title(title: &str, ink: &Ink) -> gpui::Div {
    TextRole::BodyEmphasis
        .apply(div())
        .flex_1()
        .min_w_0()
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
    ChoiceCard::large(
        option_panel(&ink).items_center(),
        id.into(),
        Role::CheckBox,
        crate::settings::rows::shown_keys(title).to_string(),
        selected,
        (!disabled).then_some(on_click),
        &ink.choice,
    )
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

pub fn tile_grid() -> gpui::Div {
    div().flex().flex_row().flex_wrap().gap(px(TILE_GAP))
}

pub fn select_tile(
    id: impl Into<SharedString>,
    title: &str,
    height: f32,
    selected: bool,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> AnyElement {
    ringed_tile(id, title, height, selected, None, content, ink, on_click)
}

pub fn check_tile(
    id: impl Into<SharedString>,
    title: &str,
    height: f32,
    selected: bool,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> gpui::Stateful<gpui::Div> {
    role_tile(
        Role::CheckBox,
        id,
        title,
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
        height,
        selected,
        ring,
        content,
        ink,
        on_click,
    )
    .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn role_tile(
    role: Role,
    id: impl Into<SharedString>,
    title: &str,
    height: f32,
    selected: bool,
    ring: Option<TileRing>,
    content: AnyElement,
    ink: &Ink,
    on_click: Click,
) -> gpui::Stateful<gpui::Div> {
    let ring = ring.filter(|_| selected);
    let ink = *ink;
    let tile = ChoiceCard::large(
        panel(&ink),
        id.into(),
        role,
        title.to_owned(),
        selected,
        Some(on_click),
        &ink.choice,
    )
    .relative()
    .flex_none()
    .w(px(TILE_WIDTH))
    .h(px(height))
    .flex()
    .flex_col()
    .items_center()
    .justify_center()
    .gap(px(space::S))
    .when_some(ring, |this, r| {
        this.border_color(gpui::transparent_black())
            .when(ink.choice.glass.is_none(), |this| this.bg(r.fill))
    });
    tile.when_some(ring.and_then(|r| r.ring), |this, (color, width)| {
        this.child(panel_overlay().border(px(width)).border_color(color))
    })
    .when_some(ring.and_then(|r| r.inner), |this, (color, width)| {
        this.child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(concentric(radius::card(), PANEL_BORDER)))
                .border(px(width))
                .border_color(color),
        )
    })
    .child(content)
    .child(
        TextRole::CaptionEmphasis
            .apply(div())
            .max_w(px(TILE_WIDTH - space::XS * 2.))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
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
}

pub type Pick = std::rc::Rc<dyn Fn(&mut gpui::Window, &mut gpui::App)>;

pub struct Segment {
    pub title: String,
    pub selected: bool,
    pub on_click: Pick,
    pub image: Option<std::sync::Arc<gpui::Image>>,
}

pub fn option_row(
    id: &str,
    title: &str,
    segments: Vec<Segment>,
    ink: &Ink,
    p: &crate::look::Palette,
) -> AnyElement {
    use crate::primitives::controls::Segmented;
    let ink = *ink;
    let card = id.to_owned();
    let heading = format!("{id}:title");
    let stacked = segments.iter().any(|segment| segment.image.is_some());
    let selected = segments
        .iter()
        .position(|segment| segment.selected)
        .unwrap_or(0);
    let picks: Vec<Pick> = segments
        .iter()
        .map(|segment| segment.on_click.clone())
        .collect();
    let control = segments
        .into_iter()
        .fold(
            Segmented::new(SharedString::from(format!("{id}:choices")), selected, p)
                .selector(id.to_owned())
                .label(title.to_owned())
                .horizontal_keys()
                .wrap(stacked),
            |control, segment| match segment.image {
                Some(image) => control.image_option(segment.title, image),
                None => control.option(
                    crate::settings::rows::shown_keys(&segment.title).to_string(),
                    None,
                ),
            },
        )
        .on_select(move |index, window, cx| {
            if let Some(pick) = picks.get(index) {
                pick(window, cx);
            }
        });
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
        .shadow(ChoiceCard::large_shadows(false, ink.dark))
        .child(
            TextRole::BodyEmphasis
                .apply(div())
                .debug_selector(move || heading)
                .when(!stacked, |this| this.flex_1().min_w_0())
                .text_color(ink.title)
                .child(SharedString::from(title.to_owned())),
        )
        .child(control)
        .into_any_element()
}

pub fn round_badge(ink: &Ink) -> gpui::Div {
    panel(ink)
        .rounded_full()
        .bg(ink.card.blend(ink.tile))
        .shadow(ChoiceCard::large_shadows(false, ink.dark))
}

pub fn editor_face(el: gpui::Stateful<gpui::Div>, ink: &Ink) -> gpui::Stateful<gpui::Div> {
    ChoiceCard::large_face(el, &ink.choice, false, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backdrop_choices_and_sliders_use_the_neutral_ring_in_both_appearances() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let mut look = Look::new(&state, "missing", appearance);
            let neutral = look.p.ring_radio_on;
            assert_ne!(neutral, look.p.form_accent);
            for glass in [false, true] {
                look.glass = glass;
                for contrast in [false, true] {
                    look.high_contrast = contrast;
                    let ink = Ink::of(&look);
                    assert_eq!(ink.p.form_accent, neutral);
                    assert_eq!(ink.p.on_accent, ink.actions.primary_text);
                    assert_eq!(ink.choice.ink.radio.on, neutral);
                    assert_eq!(ink.choice.ink.radio.dot, ink.actions.primary_text);
                    let edge = if contrast {
                        neutral
                    } else {
                        neutral.opacity(ardia_theme::tokens::opacity::TINT_HOVER)
                    };
                    assert_eq!(ink.choice.ink.edge_selected, edge);
                    assert_eq!(
                        ink.choice.ink.selected,
                        crate::primitives::controls::PushButton::card_fill(true, &ink.p)
                    );
                }
            }
        }
    }
}
