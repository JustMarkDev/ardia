use gpui::{Context, Window};

use super::BrowserWindowView;

impl BrowserWindowView {
    pub(crate) fn take_keyboard_for_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::sidebar::tab_switcher::hold_keys_in(
            window.window_handle().window_id(),
            self.window_id.as_str(),
        );
        let viewless_page_had_keys =
            self.host.page_views_never_attach() && self.focus.is_focused(window);
        if !self.switcher_took_page_focus
            && (self.natives.holds_focus(window, cx)
                || viewless_page_had_keys
                || (self.page_focus.is_some() && self.focus.is_focused(window)))
        {
            self.switcher_took_page_focus = true;
            window.focus(&self.focus, cx);
        }
    }

    pub(super) fn give_focus_back_after_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::sidebar::tab_switcher::is_open(self.window_id.as_str()) {
            self.switcher_took_page_focus = true;
            return;
        }
        if self.focus.is_focused(window) {
            self.refocus_page(window, cx);
        }
    }
}
