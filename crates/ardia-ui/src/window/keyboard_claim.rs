use std::sync::Arc;

use gpui::{App, Entity, FocusHandle, Window};

use crate::host::UiHost;
use crate::primitives::text_input::{TextInput, focus_input};

pub(crate) fn focus_field(
    field: &Entity<TextInput>,
    host: &Arc<dyn UiHost>,
    window: &mut Window,
    cx: &mut App,
) {
    host.take_keyboard_from_page(window.window_handle());
    focus_input(field, window, cx);
}

#[derive(Default)]
pub(crate) struct KeyboardClaim {
    control: Option<FocusHandle>,
}

impl KeyboardClaim {
    pub(crate) fn follow(
        &mut self,
        root: &FocusHandle,
        host: &Arc<dyn UiHost>,
        window: &Window,
        cx: &App,
    ) {
        if !host.page_views_never_attach() {
            return;
        }
        let control = window.focused(cx).filter(|focused| focused != root);
        if self.control == control {
            return;
        }
        self.control.clone_from(&control);
        let Some(control) = control else {
            return;
        };
        let host = Arc::clone(host);
        let handle = window.window_handle();
        window
            .spawn(cx, async move |cx| {
                let still_focused = cx
                    .update(|window, _| control.is_focused(window))
                    .unwrap_or(false);
                if still_focused {
                    host.take_keyboard_from_page(handle);
                }
            })
            .detach();
    }
}
