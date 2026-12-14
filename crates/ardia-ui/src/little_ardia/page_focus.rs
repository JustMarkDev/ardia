use std::sync::Arc;

use gpui::{Context, Window};

use super::LittleArdiaWindowView;

impl LittleArdiaWindowView {
    pub(super) fn return_focus_to_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| !tab.url.is_empty());
        if shown && self.focus.is_focused(window) && !self.panel.is_open() {
            if self.menu_holds_keys() {
                self.page_focus_parked = true;
                return;
            }
            ardia_telemetry::counts::count("page_focus_returns_to_page");
            self.refocus_page(window, cx);
        }
    }

    fn menu_holds_keys(&self) -> bool {
        self.menu.is_some()
            || crate::window::hover_hold::native_menu_shown_in(self.gpui_window)
            || self.host.native_menu_open()
    }

    pub(super) fn shows_current_page(&self, tab: &ardia_state::TabId) -> bool {
        let page = self
            .host
            .tab_native_views(tab.clone())
            .and_then(|views| views.page_view);
        self.natives.shows_page(tab, page)
    }

    pub(super) fn refocus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self
            .state
            .active_tab(self.window_id.as_str())
            .filter(|t| !t.url.is_empty())
            .map(|t| t.id.clone());
        match tab {
            Some(tab) if self.shows_current_page(&tab) && self.natives.focus(&tab, window, cx) => {
                let host = Arc::clone(&self.host);
                let page_focus = self.natives.focus_handle(&tab, cx);
                window.on_next_frame(move |window, _| {
                    window.on_next_frame(move |window, _| {
                        if page_focus
                            .as_ref()
                            .is_some_and(|handle| handle.is_focused(window))
                        {
                            host.focus_page(tab);
                        }
                    });
                    window.refresh();
                });
                window.refresh();
            }
            _ => window.focus(&self.focus, cx),
        }
    }
}
