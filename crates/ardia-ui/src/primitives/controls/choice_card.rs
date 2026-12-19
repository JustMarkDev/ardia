use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::tokens::typography::TextRole;
use crate::primitives::tokens::{DISABLED_OPACITY, THICK_HAIRLINE, shadows};
use crate::scale::px;
use ardia_theme::tokens::{radius, space};
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, Hsla, Interactivity, IntoElement, ParentElement,
    RenderOnce, SharedString, Stateful, StyleRefinement, Styled, Window, div, prelude::*,
};

use super::flow_buttons::ChoiceMaterial;
use super::{PushButton, RadioInk, RadioLook, inked_radio, radio_ink};

pub const CHOICE_CARD_GAP: f32 = space::ML;
pub const CHOICE_CARD_MARK_GAP: f32 = space::M;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChoiceInk {
    pub rest: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub edge: Hsla,
    pub edge_selected: Hsla,
    pub title: Hsla,
    pub subtitle: Hsla,
    pub radio: RadioInk,
}

impl ChoiceInk {
    pub fn of(p: &Palette) -> Self {
        ChoiceInk {
            rest: PushButton::card_fill(false, p),
            hover: p.row_hover,
            selected: PushButton::card_fill(true, p),
            edge: p.group_stroke,
            edge_selected: p.form_accent,
            title: p.text,
            subtitle: p.text_secondary,
            radio: radio_ink(RadioLook::Form, p),
        }
    }

    pub const fn fill(&self, selected: bool) -> Hsla {
        if selected { self.selected } else { self.rest }
    }

    pub const fn edge(&self, selected: bool) -> Hsla {
        if selected {
            self.edge_selected
        } else {
            self.edge
        }
    }
}

#[derive(IntoElement)]
pub struct ChoiceCard {
    root: Stateful<Div>,
    title: SharedString,
    subtitle: Option<SharedString>,
    preview: Option<AnyElement>,
    radio: bool,
    selected: bool,
    ink: ChoiceInk,
}

impl super::Checkbox {
    pub fn round_mark(on: bool, small: bool, p: &Palette) -> Div {
        let (side, glyph) = if small {
            (super::CHECK_BOX, super::CHECK_GLYPH)
        } else {
            (18., 10.)
        };
        div()
            .flex_none()
            .size(px(side))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .when(on, |this| {
                this.bg(p.form_accent).child(super::mark(
                    super::Mark::Check,
                    glyph,
                    side,
                    p.on_accent,
                ))
            })
            .when(!on, |this| {
                this.bg(p.control)
                    .border(px(THICK_HAIRLINE))
                    .border_color(p.control_border)
            })
    }
}

impl ChoiceCard {
    pub(crate) fn large_shadows(raised: bool, dark: bool) -> Vec<gpui::BoxShadow> {
        use ardia_theme::tokens::onboarding;
        shadows(
            if raised {
                &onboarding::TILE_RAISED_SHADOW
            } else {
                &onboarding::TILE_SHADOW
            },
            dark,
        )
    }

    pub(crate) fn large_face(
        root: Stateful<Div>,
        material: &ChoiceMaterial,
        selected: bool,
        raised: bool,
    ) -> Stateful<Div> {
        if let Some(tints) = material.glass {
            return crate::primitives::glass::glass_surface_styled(
                root,
                gpui::GlassSurfaceStyle {
                    tint: Some(tints[usize::from(raised)]),
                    style: gpui::LiquidGlassStyle::Clear,
                },
            )
            .when(selected, |el| el.bg(material.ink.selected));
        }
        root.bg(material.ink.fill(selected))
            .shadow(Self::large_shadows(raised, material.dark))
    }

    pub(crate) fn large(
        root: Div,
        id: SharedString,
        role: Role,
        title: String,
        selected: bool,
        on_click: Option<super::flow_buttons::Click>,
        material: &ChoiceMaterial,
    ) -> Stateful<Div> {
        let ink = material.ink;
        let selector = id.to_string();
        let disabled = on_click.is_none();
        let root = root
            .id(id)
            .a11y(role, title)
            .a11y_toggled(selected)
            .aria_disabled(disabled)
            .debug_selector(move || selector)
            .rounded(px(radius::card()))
            .border_color(ink.edge(selected))
            .when(disabled, |this| this.opacity(DISABLED_OPACITY))
            .when_some(on_click, |this, action| {
                this.cursor_pointer().on_click(action)
            });
        Self::large_face(root, material, selected, selected).when(!disabled && !selected, |this| {
            this.hover(move |style| style.bg(ink.hover))
        })
    }

    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        selected: bool,
        p: &Palette,
    ) -> Self {
        let title = crate::i18n::shared(title.into());
        ChoiceCard {
            root: PushButton::choice(id, title.clone(), selected)
                .p(px(space::ML))
                .flex()
                .flex_col()
                .gap(px(CHOICE_CARD_GAP)),
            title,
            subtitle: None,
            preview: None,
            radio: true,
            selected,
            ink: ChoiceInk::of(p),
        }
    }

    pub fn ink(mut self, ink: ChoiceInk) -> Self {
        self.ink = ink;
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(crate::i18n::shared(subtitle.into()));
        self
    }

    pub fn preview(mut self, preview: impl IntoElement) -> Self {
        self.preview = Some(preview.into_any_element());
        self
    }

    pub fn plain(mut self) -> Self {
        self.radio = false;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.root = self.root.on_click(handler);
        self
    }

    pub fn fill(&self) -> Hsla {
        self.ink.fill(self.selected)
    }

    pub fn text_inks(&self) -> (Hsla, Hsla) {
        (self.ink.title, self.ink.subtitle)
    }

    fn inked_root(root: Stateful<Div>, selected: bool, ink: &ChoiceInk) -> Stateful<Div> {
        let hover = ink.hover;
        super::selection_frame(root, selected, radius::card(), ink.edge(selected))
            .bg(ink.fill(selected))
            .when(!selected, |this| this.hover(move |style| style.bg(hover)))
    }

    pub const fn title_role() -> TextRole {
        TextRole::SupportingEmphasis
    }

    pub const fn subtitle_role() -> TextRole {
        TextRole::Caption
    }
}

impl Styled for ChoiceCard {
    fn style(&mut self) -> &mut StyleRefinement {
        self.root.style()
    }
}

impl InteractiveElement for ChoiceCard {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.root.interactivity()
    }
}

impl StatefulInteractiveElement for ChoiceCard {}

impl RenderOnce for ChoiceCard {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (title_ink, subtitle_ink) = self.text_inks();
        let root = Self::inked_root(self.root, self.selected, &self.ink);
        let text = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                Self::title_role()
                    .apply(div())
                    .text_color(title_ink)
                    .child(self.title),
            )
            .when_some(self.subtitle, |this, subtitle| {
                this.child(
                    Self::subtitle_role()
                        .apply(div())
                        .text_color(subtitle_ink)
                        .child(subtitle),
                )
            });
        root.children(self.preview).child(
            div()
                .flex()
                .items_center()
                .gap(px(CHOICE_CARD_MARK_GAP))
                .when(self.radio, |row| {
                    row.child(inked_radio(self.selected, RadioLook::Form, self.ink.radio))
                })
                .child(text),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choice_cards_take_the_card_tile_face_and_text_roles() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = crate::look::Look::new(&state, "missing", appearance).p;
            let picked =
                ChoiceCard::new("layout", "Vertical tabs", true, &p).subtitle("Tabs on the side");
            assert_eq!(picked.fill(), PushButton::card_fill(true, &p));
            assert_eq!(picked.text_inks(), (p.text, p.text_secondary));
            let mut face = ChoiceCard::inked_root(picked.root, picked.selected, &picked.ink);
            let style = face.style();
            assert_eq!(style.padding.left, Some(px(space::ML).into()));
            assert_eq!(
                style.background,
                Some(PushButton::card_fill(true, &p).into())
            );
            assert_eq!(style.border_color, Some(p.form_accent));
            let resting = ChoiceCard::new("layout", "Horizontal tabs", false, &p).plain();
            assert!(!resting.radio);
            let mut face = ChoiceCard::inked_root(resting.root, resting.selected, &resting.ink);
            assert_eq!(face.style().border_color, Some(p.group_stroke));
            assert_eq!(face.style().border_widths, style.border_widths);
        }
        assert_eq!(ChoiceCard::title_role(), TextRole::SupportingEmphasis);
        assert_eq!(ChoiceCard::subtitle_role(), TextRole::Caption);
    }

    #[test]
    fn an_ink_palette_recolours_the_fill_edge_text_and_radio_mark() {
        let state = crate::mock::fresh_state();
        for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
            let p = crate::look::Look::new(&state, "missing", appearance).p;
            let stock = ChoiceInk::of(&p);
            assert_eq!(stock.radio, radio_ink(RadioLook::Form, &p));
            assert_eq!(stock.hover, p.row_hover);
            let ink = ChoiceInk {
                rest: p.card,
                hover: p.control_hover,
                selected: p.control,
                edge: p.divider,
                edge_selected: p.text,
                title: p.accent,
                subtitle: p.text_tertiary,
                radio: RadioInk {
                    fill: p.card,
                    border: p.divider,
                    on: p.text,
                    dot: p.card,
                },
            };
            let picked = ChoiceCard::new("onboarding", "Vertical tabs", true, &p).ink(ink);
            assert_eq!(picked.fill(), p.control);
            assert_eq!(picked.text_inks(), (p.accent, p.text_tertiary));
            let mut root = ChoiceCard::inked_root(picked.root, true, &ink);
            let style = root.style();
            assert_eq!(style.background, Some(p.control.into()));
            assert_eq!(style.border_color, Some(p.text));
            let resting = ChoiceCard::new("onboarding", "Horizontal tabs", false, &p).ink(ink);
            let mut root = ChoiceCard::inked_root(resting.root, false, &ink);
            let style = root.style();
            assert_eq!(style.background, Some(p.card.into()));
            assert_eq!(style.border_color, Some(p.divider));
        }
    }
}
