use crate::scale::px;
use ardia_theme::layout::{panel, toolbar};
use gpui::{
    App, ClickEvent, ElementId, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Window, div, prelude::*,
};
use std::sync::Arc;

use crate::look::Palette;
use crate::primitives::a11y::{Accessible, Role};
use crate::primitives::icons::{Icon, icon};

use super::*;
use crate::primitives::tokens::{concentric, line_height, radius, space, spacing};

pub(super) fn choice_inset() -> f32 {
    spacing(space::XS)
}

type MiddleDown = Box<dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut App)>;

enum MenuIcon {
    Element(gpui::AnyElement),
    Glyph(Icon),
    Image(Arc<gpui::Image>),
}

#[derive(IntoElement)]
pub struct MenuRow {
    id: ElementId,
    glyph: Option<MenuIcon>,
    tooltip: Option<SharedString>,
    middle_down: Option<MiddleDown>,

    trailing_icon: Option<Icon>,
    swatch: Option<Hsla>,
    icon_column: bool,
    check_column: bool,
    title: SharedString,
    trailing: Option<SharedString>,
    destructive: bool,
    checked: bool,
    choice: Option<bool>,
    disabled: bool,
    selected: bool,
    detail: Option<SharedString>,
    p: Palette,
    on_click: Option<ClickHandler>,
    glass_fill: Option<gpui::Div>,
}

pub const MENU_ROW_DISABLED_OPACITY: f32 = 0.45;
pub const MENU_ROW_TEXT_PAD: f32 = ardia_theme::tokens::space::S;
pub fn menu_row_detail_size() -> f32 {
    crate::primitives::tokens::type_size::caption()
}

pub const MENU_ROW_SWATCH: f32 = 8.;
pub const MENU_ROW_CHECK_GAP: f32 = ardia_theme::tokens::space::XS;

pub fn menu_row_reserves_icon_slot(
    icon_column: bool,
    has_glyph: bool,
    checked: bool,
    has_swatch: bool,
) -> bool {
    icon_column || has_glyph || checked || has_swatch
}

impl MenuRow {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, p: &Palette) -> Self {
        Self::raw(id, crate::i18n::shared(title.into()), p)
    }

    pub fn raw(id: impl Into<ElementId>, title: impl Into<SharedString>, p: &Palette) -> Self {
        MenuRow {
            id: id.into(),
            glyph: None,
            tooltip: None,
            middle_down: None,
            trailing_icon: None,
            swatch: None,
            icon_column: false,
            check_column: false,
            title: title.into(),
            trailing: None,
            destructive: false,
            checked: false,
            choice: None,
            disabled: false,
            selected: false,
            detail: None,
            p: *p,
            on_click: None,
            glass_fill: None,
        }
    }

    pub fn icon_element(mut self, element: impl IntoElement) -> Self {
        self.glyph = Some(MenuIcon::Element(element.into_any_element()));
        self
    }

    pub fn tooltip(mut self, text: Option<SharedString>) -> Self {
        self.tooltip = text;
        self
    }

    pub fn on_middle_down(
        mut self,
        handler: impl Fn(&gpui::MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.middle_down = Some(Box::new(handler));
        self
    }

    pub fn glass_fill(mut self, glass: gpui::Div) -> Self {
        self.glass_fill = Some(glass);
        self
    }

    pub fn icon(mut self, glyph: Icon) -> Self {
        self.glyph = Some(MenuIcon::Glyph(glyph));
        self
    }

    pub fn image(mut self, image: Arc<gpui::Image>) -> Self {
        self.glyph = Some(MenuIcon::Image(image));
        self
    }

    pub fn trailing_icon(mut self, glyph: Option<Icon>) -> Self {
        self.trailing_icon = glyph;
        self
    }

    pub fn swatch(mut self, swatch: Option<Hsla>) -> Self {
        self.swatch = swatch;
        self
    }

    pub fn icon_column(mut self, icon_column: bool) -> Self {
        self.icon_column = icon_column;
        self
    }

    pub fn check_column(mut self, check_column: bool) -> Self {
        self.check_column = check_column;
        self
    }

    pub fn trailing(mut self, text: impl Into<SharedString>) -> Self {
        self.trailing = Some(text.into());
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(super) fn choice(mut self, checked: bool) -> Self {
        self.choice = Some(checked);
        self.check_column(true).checked(checked)
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for MenuRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.p;
        let pressable = !self.disabled && self.on_click.is_some();
        let focus = keyboard_focus(&self.id, pressable, window, cx);
        let focused = pressable && focus.is_focused(window);
        let compact = self.choice.is_some();
        let highlighted = compact && (self.selected || focused);
        let ink = if highlighted {
            p.on_accent
        } else if self.destructive {
            p.destructive
        } else {
            p.text
        };
        let selector = SharedString::from(self.id.to_string());
        let title_selector = selector.clone();
        let swatch_selector = selector.clone();
        let check_selector = selector.clone();
        let image_selector = selector.clone();
        let has_glyph = self.glyph.is_some();
        let check_in_slot = self.checked && !self.check_column;
        let slot = menu_row_reserves_icon_slot(
            self.icon_column,
            has_glyph,
            check_in_slot,
            self.swatch.is_some(),
        );
        let swatch = self.swatch.filter(|_| !has_glyph && !check_in_slot);
        let title = self.title.clone();
        let inset = if compact {
            choice_inset()
        } else {
            panel::ROW_INSET
        };
        div().px(px(inset)).child(
            keyboard_only(div().id(self.id), &focus)
                .debug_selector(move || selector.to_string())
                .a11y_raw(Role::MenuItem, title)
                .when_some(self.choice, |row, checked| row.aria_selected(checked))
                .aria_disabled(self.disabled)
                .min_h(px(panel::ROW_HEIGHT))
                .when(self.disabled, |this| {
                    this.opacity(MENU_ROW_DISABLED_OPACITY)
                })
                .when(self.selected, |this| this.bg(p.row_selected))
                .when(focused, |this| this.bg(p.menu_hover))
                .px(px(panel::ROW_PADDING))
                .rounded(px(panel::row_radius()))
                .flex()
                .items_center()
                .gap(px(panel::ICON_GAP))
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .text_color(ink)
                .when(compact, |this| {
                    this.min_h(px(line_height::body() + spacing(space::M)))
                        .line_height(px(line_height::body()))
                        .px(px(spacing(space::S)))
                        .gap(px(spacing(space::S)))
                        .rounded(px(concentric(radius::card(), inset)))
                        .when(highlighted, |this| this.bg(p.form_accent))
                        .cursor_pointer()
                })
                .when(!compact && !self.disabled, |this| match self.glass_fill {
                    Some(glass) => this
                        .relative()
                        .group(crate::primitives::glass_states::GLASS_CONTROL_GROUP)
                        .child(glass)
                        .cursor_pointer(),
                    None => this
                        .hover(move |style| style.bg(p.menu_hover))
                        .active(move |style| style.bg(p.popover_row_pressed))
                        .cursor_pointer(),
                })
                .when_some(self.tooltip, |row, text| {
                    row.tooltip(super::tooltip(text, &p))
                })
                .when_some(
                    self.middle_down.filter(|_| !self.disabled),
                    |row, handler| row.on_mouse_down(gpui::MouseButton::Middle, handler),
                )
                .when_some(self.on_click.filter(|_| !self.disabled), |this, handler| {
                    this.on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
                })
                .when(self.check_column || slot, |this| {
                    this.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(MENU_ROW_CHECK_GAP))
                            .when(self.check_column, |this| {
                                this.child(
                                    div()
                                        .w(px(panel::ICON_SIZE))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(self.checked, |this| {
                                            this.child(
                                                div()
                                                    .debug_selector(move || {
                                                        format!("{check_selector}:check")
                                                    })
                                                    .child(icon(
                                                        Icon::Check,
                                                        panel::ICON_SIZE,
                                                        if compact { ink } else { p.text },
                                                    )),
                                            )
                                        }),
                                )
                            })
                            .when(slot, |this| {
                                this.child(
                                    div()
                                        .w(px(panel::ICON_SLOT))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when_some(self.glyph, |this, glyph| match glyph {
                                            MenuIcon::Element(element) => this.child(element),
                                            MenuIcon::Glyph(glyph) => this.child(icon(
                                                glyph,
                                                panel::ICON_SIZE,
                                                if self.destructive {
                                                    p.destructive
                                                } else {
                                                    p.icon
                                                },
                                            )),
                                            MenuIcon::Image(image) => this.child(
                                                gpui::img(image)
                                                    .debug_selector(move || {
                                                        format!("{image_selector}:image")
                                                    })
                                                    .size(px(toolbar::EXTENSION_ICON))
                                                    .object_fit(gpui::ObjectFit::Contain),
                                            ),
                                        })
                                        .when(check_in_slot && !has_glyph, |this| {
                                            this.child(icon(Icon::Check, panel::ICON_SIZE, p.text))
                                        })
                                        .when_some(swatch, |this, swatch| {
                                            this.child(
                                                div()
                                                    .debug_selector(move || {
                                                        format!("{swatch_selector}:swatch")
                                                    })
                                                    .size(px(MENU_ROW_SWATCH))
                                                    .rounded_full()
                                                    .bg(swatch)
                                                    .border(px(0.5))
                                                    .border_color(p.chip_border),
                                            )
                                        }),
                                )
                            }),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(if compact {
                            spacing(space::XXS)
                        } else {
                            MENU_ROW_TEXT_PAD
                        }))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .debug_selector(move || format!("{title_selector}:title"))
                                .truncate()
                                .child(self.title),
                        )
                        .when_some(self.detail, |this, detail| {
                            this.child(
                                div()
                                    .text_size(px(menu_row_detail_size()))
                                    .text_color(if highlighted { ink } else { p.text_secondary })
                                    .line_clamp(2)
                                    .child(detail),
                            )
                        }),
                )
                .when(check_in_slot && has_glyph, |this| {
                    this.child(icon(Icon::Check, panel::ICON_SIZE, p.text))
                })
                .when_some(self.trailing_icon, |this, glyph| {
                    this.child(icon(glyph, panel::ICON_SIZE, p.icon))
                })
                .when_some(self.trailing, |this, text| {
                    this.child(
                        div()
                            .flex_none()
                            .text_size(px(crate::primitives::tokens::type_size::small()))
                            .text_color(p.text_tertiary)
                            .child(text),
                    )
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_start_at_the_row_padding_only_in_a_menu_with_no_icon_column() {
        assert!(!menu_row_reserves_icon_slot(false, false, false, false));
        assert!(menu_row_reserves_icon_slot(true, false, false, false));
        assert!(menu_row_reserves_icon_slot(false, true, false, false));
        assert!(menu_row_reserves_icon_slot(false, false, true, false));
        assert!(menu_row_reserves_icon_slot(false, false, false, true));
        assert_eq!(MENU_ROW_DISABLED_OPACITY, 0.45);
    }
}
