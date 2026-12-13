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

enum MenuIcon {
    Glyph(Icon),
    Image(Arc<gpui::Image>),
}

#[derive(IntoElement)]
pub struct MenuRow {
    id: ElementId,
    glyph: Option<MenuIcon>,
    trailing_icon: Option<Icon>,
    swatch: Option<Hsla>,
    icon_column: bool,
    check_column: bool,
    title: SharedString,
    trailing: Option<SharedString>,
    destructive: bool,
    checked: bool,
    disabled: bool,
    selected: bool,
    detail: Option<SharedString>,
    p: Palette,
    on_click: Option<ClickHandler>,
    glass_fill: Option<gpui::Div>,
}

pub const MENU_ROW_DISABLED_OPACITY: f32 = 0.45;
pub const MENU_ROW_TEXT_PAD: f32 = 6.;
pub fn menu_row_detail_size() -> f32 {
    crate::primitives::tokens::type_size::caption()
}

pub const MENU_ROW_SWATCH: f32 = 8.;
pub const MENU_ROW_CHECK_GAP: f32 = 4.;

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
            trailing_icon: None,
            swatch: None,
            icon_column: false,
            check_column: false,
            title: title.into(),
            trailing: None,
            destructive: false,
            checked: false,
            disabled: false,
            selected: false,
            detail: None,
            p: *p,
            on_click: None,
            glass_fill: None,
        }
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
        let ink = if self.destructive {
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
        div().px(px(panel::ROW_INSET)).child(
            keyboard_only(div().id(self.id), &focus)
                .debug_selector(move || selector.to_string())
                .a11y_raw(Role::MenuItem, title)
                .aria_disabled(self.disabled)
                .min_h(px(panel::ROW_HEIGHT))
                .when(self.disabled, |this| {
                    this.opacity(MENU_ROW_DISABLED_OPACITY)
                })
                .when(self.selected, |this| this.bg(p.row_selected))
                .when(focused, |this| this.bg(p.menu_hover))
                .px(px(panel::ROW_PADDING))
                .rounded(px(panel::ROW_RADIUS))
                .flex()
                .items_center()
                .gap(px(panel::ICON_GAP))
                .text_size(px(crate::primitives::tokens::type_size::body()))
                .text_color(ink)
                .when(!self.disabled, |this| match self.glass_fill {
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
                                                        p.text,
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
                        .py(px(MENU_ROW_TEXT_PAD))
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
                                    .text_color(p.text_secondary)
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
