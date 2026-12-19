use super::CommandPanel;
use crate::primitives::list::wrapped_step;

impl CommandPanel {
    pub fn selected_index(&self) -> usize {
        self.selected
            .unwrap_or(0)
            .min(self.result.items.len().saturating_sub(1))
    }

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

pub(super) fn inserted_many(before: &str, after: &str) -> bool {
    after.chars().count() > before.chars().count() + 1
}
