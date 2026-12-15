use super::CommandPanel;
use crate::primitives::list::wrapped_step;
use crate::window::browser_window::BrowserWindowView;

impl CommandPanel {
    pub(super) fn set_selection(&mut self, selected: Option<usize>) {
        self.selected = selected;
        if let Some(index) = selected {
            self.scroll.scroll_to_item(index);
        }
    }

    pub fn step(&mut self, delta: i32) {
        self.set_selection(wrapped_step(self.selected, self.result.items.len(), delta));
    }

    pub fn select(&mut self, index: usize, cx: &mut gpui::App) {
        if self.result.items.is_empty() {
            return;
        }
        self.set_selection(Some(index.min(self.result.items.len() - 1)));
        self.apply_field(cx);
    }
}

impl BrowserWindowView {
    pub(crate) fn refresh_command_media(&mut self, cx: &mut gpui::App) {
        let (state, window) = (&self.state, &self.window_id);
        if self.panel.open && crate::media::speed::note_command_media(state, window, &*self.host) {
            self.panel.actions.clear();
            if self.panel.queries_index() {
                let now = ardia_state::store::now_ms();
                self.panel.rebuild_for_remote(state, window, now, cx);
            }
        }
    }
}
