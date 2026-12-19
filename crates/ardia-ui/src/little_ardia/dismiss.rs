use ardia_state::Topics;
use gpui::{Context, Window};

use super::LittleArdiaWindowView;
use crate::keybindings::Dismiss;

impl LittleArdiaWindowView {
    pub(super) fn close_menus_left_open(&mut self, cx: &mut Context<Self>) {
        if self.removed {
            return;
        }
        let history = self.history_menu.close_history();
        let menu = self.menu.take().is_some();
        if !history && !menu {
            return;
        }
        ardia_telemetry::counts::count("popover_closes_on_deactivate");
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub(super) fn on_dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.history_menu.close_history() {
            cx.notify();
        } else if self.panel.is_open() {
            self.dismiss_open_panel(window, cx);
        } else if self.menu.take().is_some() || self.close_extension_popup() {
            cx.notify();
        } else if self
            .state
            .active_tab(self.window_id.as_str())
            .is_some_and(|tab| tab.live.find.open)
        {
            self.find(crate::msg::FindMsg::Close, window, cx);
        } else if self.prompts_drawn {
            log::debug!("Escape keeps Little Ardia open while a page prompt waits for an answer");
        } else if self.state.fullscreen_tab(self.window_id.as_str()).is_none()
            && !window.is_fullscreen()
            && !self
                .state
                .window(self.window_id.as_str())
                .is_some_and(|browser| browser.is_full_screen())
        {
            let blank = self.is_blank();
            ardia_telemetry::counts::count(if blank {
                "little_ardia_escape_closes_blank"
            } else if self.natives.holds_focus(window, cx) {
                "little_ardia_escape_closes"
            } else {
                "little_ardia_escape_closes_unfocused"
            });
            self.host.request_window_close(self.window_id.clone());
            self.sync(Topics::ALL, window, cx);
        }
    }
}
