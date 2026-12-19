use gpui::{Context, Window};

use super::SettingsWindowView;
use crate::msg::Msg;

impl SettingsWindowView {
    pub(super) fn close_menus_left_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() || (self.menu.is_none() && !self.scale_menu) {
            return;
        }
        ardia_telemetry::counts::count("popover_closes_on_deactivate");
        self.handle(Msg::CloseOverlays, window, cx);
    }
}
