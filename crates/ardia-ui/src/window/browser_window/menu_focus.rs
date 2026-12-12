use ardia_state::windows::CommandBarPlacementState;
use gpui::{App, Context, FocusHandle, Window};

use super::BrowserWindowView;
use crate::popovers::context_menu;

impl BrowserWindowView {
    pub(super) fn take_menu_focus_target(&self, window: &Window, cx: &App) -> Option<FocusHandle> {
        let (menu, back) = context_menu::take_focus_back(self.gpui_window)?;
        context_menu::gives_focus_back(&menu, window.focused(cx).as_ref(), window)
            .then(|| back.unwrap_or_else(|| self.focus.clone()))
    }

    pub(super) fn restore_menu_focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(target) = self.take_menu_focus_target(window, cx) {
            window.focus(&target, cx);
        }
    }

    pub(super) fn focus_pane_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if context_menu::take_focus_back(self.gpui_window).is_some() {
            self.refocus_page(window, cx);
        }
    }

    pub(super) fn edit_pane_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        context_menu::forget_focus_back(self.gpui_window);
        let placement = CommandBarPlacementState::Centred;
        self.open_panel_placed(false, None, Some(placement), window, cx);
    }
}
