use super::{TexturePick, texture_menu_items, texture_name};
use crate::look::Palette;
use crate::primitives::controls::PopUp;
use crate::settings::fitted_menu::Popup;
use ardia_theme::ThemeTexture;
use gpui::{App, IntoElement, ParentElement, SharedString, Window, div, prelude::*};
use std::sync::Arc;

#[derive(IntoElement)]
pub(super) struct TexturePicker {
    pub(super) id: SharedString,
    pub(super) host: Arc<dyn crate::host::UiHost>,
    pub(super) texture: ThemeTexture,
    pub(super) pick: TexturePick,
    pub(super) p: Palette,
    pub(super) native: bool,
}

impl gpui::RenderOnce for TexturePicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let menu = window.use_keyed_state(self.id.clone(), cx, |_, _| Popup::default());
        let id = self.id.clone();
        div()
            .debug_selector(move || id.to_string())
            .child(menu.clone())
            .child(
                PopUp::new(self.id, texture_name(self.texture), &self.p)
                    .min_width(78.)
                    .native(self.native)
                    .on_popup(move |bounds, window, cx| {
                        let reply = Popup::show(
                            &menu,
                            self.host.as_ref(),
                            texture_menu_items(self.texture),
                            bounds,
                            self.p,
                            window,
                            cx,
                        );
                        let pick = self.pick.clone();
                        window
                            .spawn(cx, async move |cx| {
                                if let Ok(Some(id)) = reply.await
                                    && let Some(texture) = ThemeTexture::from_key(&id)
                                {
                                    let _ = cx.update(|window, cx| pick(texture, window, cx));
                                }
                            })
                            .detach();
                    }),
            )
    }
}
