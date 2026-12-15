use gpui::{
    AnyElement, App, Context, FontWeight, IntoElement, MouseButton, ParentElement, Styled, Window,
    div, prelude::*,
};

use super::SettingsWindowView;
use crate::primitives::a11y::Accessible;
use crate::primitives::controls::field_box;
use crate::primitives::glass::{GlassState, control_glass};
use crate::primitives::icons::{Icon, icon};
use crate::primitives::text_input;
use crate::primitives::tokens::type_size;
use crate::scale::px;
use crate::window::caption_buttons::{WindowFrame, captions, platform};

const SEARCH_HEIGHT: f32 = 28.0;
const SEARCH_IN_TOOLBAR_ROW: f32 = (super::TITLEBAR - SEARCH_HEIGHT) / 2.0;

pub(super) fn nav_top(window: &Window) -> f32 {
    let platform = platform();
    let in_toolbar_row = platform != ardia_state::shortcuts::Platform::Mac
        && captions(
            platform,
            window.is_maximized(),
            WindowFrame::of(window, window.is_fullscreen()),
        )
        .is_empty();
    if in_toolbar_row {
        SEARCH_IN_TOOLBAR_ROW
    } else {
        super::TITLEBAR
    }
}

impl SettingsWindowView {
    fn can_focus_search_with_slash(&self, window: &Window, cx: &App) -> bool {
        self.recording.is_none()
            && !self.key_searching
            && self.menu.is_none()
            && !self.scale_menu
            && self.clean_up_sheet.is_none()
            && !self.site_sheet.is_open()
            && self.rename_sheet.is_none()
            && self.container_sheet.is_none()
            && !self.automations.has_sheet()
            && !self.sub.sheet_open()
            && self.sync.sheet.is_none()
            && !self.people.read(cx).is_open()
            && (self.focus.is_focused(window)
                || !window
                    .context_stack()
                    .iter()
                    .any(|context| context.contains(text_input::CONTEXT)))
    }

    pub(super) fn focus_search_on_slash(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key_char.as_deref() == Some("/")
            && !event.prefer_character_input
            && !event.keystroke.modifiers.modified()
            && self.can_focus_search_with_slash(window, cx)
        {
            cx.stop_propagation();
            text_input::focus_input(&self.search, window, cx);
            ardia_telemetry::counts::count("settings_search_slash_focuses");
        }
    }

    pub(super) fn search_field(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let p = self.look.p;
        let hint =
            (self.query.is_empty() && self.can_focus_search_with_slash(window, cx)).then(|| {
                let radius = 4.;
                div()
                    .id("settings-search-hint")
                    .a11y_button("Focus Settings search")
                    .debug_selector(|| "settings-search-hint".into())
                    .relative()
                    .flex_none()
                    .size(px(16.))
                    .mr(px(-2.))
                    .when_else(
                        p.glass,
                        |hint| {
                            hint.child(
                                control_glass(&self.look, radius, GlassState::Rest).inset(px(1.)),
                            )
                        },
                        |hint| {
                            let fill = p.text.opacity(if p.dark { 0.09 } else { 0.057 });
                            hint.rounded(px(radius)).bg(fill)
                        },
                    )
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_size::caption()))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.text.opacity(if p.dark { 0.68 } else { 0.49 }))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|view, _, window, cx| {
                            window.prevent_default();
                            text_input::focus_input(&view.search, window, cx);
                        }),
                    )
                    .child("/")
            });
        field_box(&p)
            .h(px(SEARCH_HEIGHT))
            .id("settings-search")
            .occlude()
            .debug_selector(|| "settings-search".into())
            .gap(px(6.))
            .child(icon(Icon::Search, 11., p.text_tertiary))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .children(hint)
            .into_any_element()
    }
}
