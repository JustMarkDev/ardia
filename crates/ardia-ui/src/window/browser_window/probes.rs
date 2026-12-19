use super::BrowserWindowView;

impl BrowserWindowView {
    pub(super) fn count_root_render(&mut self) {
        self.root_renders += 1;
    }

    pub(crate) fn root_renders(&self) -> u64 {
        self.root_renders
    }

    pub(crate) fn pane_ids(&self) -> [gpui::EntityId; 3] {
        [
            self.sidebar_pane.id(),
            self.card_pane.id(),
            self.strip_pane.id(),
        ]
    }

    pub(crate) fn pane_render_counts(&self, cx: &gpui::App) -> [(u64, u64); 3] {
        [
            self.sidebar_pane.render_counts(cx),
            self.card_pane.render_counts(cx),
            self.strip_pane.render_counts(cx),
        ]
    }
}
