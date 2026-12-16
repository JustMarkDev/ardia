use super::{IconButton, ValueHandler};
use crate::look::Palette;
use crate::primitives::icons::Icon;
use crate::scale::px;
use ardia_theme::tokens::{icon_button, space};
use gpui::{App, IntoElement, RenderOnce, Window, div, prelude::*};

#[derive(IntoElement)]
pub(crate) struct NavigationCapsule {
    pub id: &'static str,
    pub p: Palette,
    pub labels: [&'static str; 2],
    pub enabled: [bool; 2],
    pub on_navigate: ValueHandler<usize>,
}

impl RenderOnce for NavigationCapsule {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let size = icon_button::TOOLBAR;
        let height = size.box_size + 2. * space::XS;
        #[cfg(target_os = "macos")]
        if self.p.glass {
            use gpui_macos::{GlassButton, GlassControls};
            let controls = GlassControls {
                id: self.id,
                dark: self.p.dark,
                width: px(2. * height),
                height: px(height),
                buttons: [
                    GlassButton {
                        symbol: "chevron.left",
                        label: crate::i18n::t(self.labels[0]),
                    },
                    GlassButton {
                        symbol: "chevron.right",
                        label: crate::i18n::t(self.labels[1]),
                    },
                ],
            };
            if let Some(view) =
                controls.element(&self.enabled, self.on_navigate.clone(), _window, _cx)
            {
                return view.into_any_element();
            }
        }
        let button = |index: usize, glyph, selector| {
            let navigate = self.on_navigate.clone();
            div()
                .size(px(height))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    IconButton::new((self.id, index), glyph, &self.p)
                        .selector(selector)
                        .size(size)
                        .capsule()
                        .disabled(!self.enabled[index])
                        .tooltip(self.labels[index], &self.p)
                        .on_click(move |_, window, cx| navigate(index, window, cx)),
                )
        };
        div()
            .flex_none()
            .flex()
            .rounded_full()
            .bg(self.p.prompt_fill)
            .child(button(0, Icon::ChevronLeft, "settings-back"))
            .child(button(1, Icon::ChevronRight, "settings-forward"))
            .into_any_element()
    }
}
