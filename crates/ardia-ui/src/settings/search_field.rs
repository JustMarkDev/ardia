use gpui::{AnyElement, App, Context, IntoElement, ParentElement, Styled, Window, prelude::*};

use super::SettingsWindowView;

use crate::primitives::controls::{KeyCap, field_metrics, search_field_box};
use crate::primitives::text_input;

use crate::window::caption_buttons::{WindowFrame, captions, platform};

const SEARCH_IN_TOOLBAR_ROW: f32 = (super::TITLEBAR - field_metrics::TEXT_HEIGHT) / 2.0;

pub(super) fn nav_top(window: &Window) -> f32 {
    let platform = platform();
    if platform == ardia_state::shortcuts::Platform::Windows {
        return super::toolbar_top_pad()
            + (crate::window::caption_buttons::WINDOWS_BUTTON_HEIGHT - field_metrics::TEXT_HEIGHT)
                / 2.0
            + 0.5;
    }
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
                crate::primitives::controls::PushButton::press_target(
                    "settings-search-hint",
                    "Focus Settings search",
                    cx.listener(|view, _, window, cx| {
                        window.prevent_default();
                        text_input::focus_input(&view.search, window, cx);
                    }),
                )
                .debug_selector(|| "settings-search-hint".into())
                .flex_none()
                .cursor_text()
                .child(KeyCap::hint("/", &p))
            });
        search_field_box(&self.search, &p)
            .id("settings-search")
            .when(self.look.glass, |field| {
                crate::primitives::glass::glass_surface_on(
                    field
                        .bg(gpui::transparent_black())
                        .border_color(gpui::transparent_black()),
                    crate::primitives::glass::GlassRole::Command,
                    p.glass_panel_tint,
                )
            })
            .occlude()
            .debug_selector(|| "settings-search".into())
            .children(hint)
            .into_any_element()
    }
}
