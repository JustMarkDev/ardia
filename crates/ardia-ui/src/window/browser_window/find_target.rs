use std::sync::Arc;

use ardia_state::TabId;
use ardia_state::tabs::Tab;
use gpui::Context;

use super::BrowserWindowView;
use crate::content::toolbar::is_new_tab_page;

impl BrowserWindowView {
    fn shown_peek_tab(&self) -> Option<Arc<Tab>> {
        self.state
            .shown_peek(self.window_id.as_str())
            .and_then(|peek| self.state.tab(peek.tab_id.as_str()).cloned())
    }

    pub(crate) fn find_target(&self) -> Option<Arc<Tab>> {
        self.shown_peek_tab()
            .or_else(|| self.focused_viewport_tab())
            .or_else(|| self.active_tab())
    }

    pub(super) fn find_panes(&self) -> Vec<Arc<Tab>> {
        let mut panes = self.visible_tabs();
        if let Some(viewport) = self.focused_viewport_tab()
            && !panes.iter().any(|tab| tab.id == viewport.id)
        {
            panes.push(viewport);
        }
        panes
            .into_iter()
            .filter(|tab| {
                (tab.live.find.open || self.find_memory.leaving(&tab.id))
                    && !tab.url.is_empty()
                    && !is_new_tab_page(Some(tab))
            })
            .collect()
    }

    pub(super) fn sync_find(&mut self, cx: &mut Context<Self>) {
        let shown: Vec<TabId> = self
            .find_panes()
            .into_iter()
            .chain(self.shown_peek_tab().filter(|tab| tab.live.find.open))
            .map(|tab| tab.id.clone())
            .collect();
        let live = self
            .find_target()
            .map(|tab| tab.id.clone())
            .filter(|tab| shown.contains(tab));
        let text = self.replace_input.read(cx).text().to_owned();
        if let Some(next) = self.find_memory.sync(&self.state, &text, live, &shown) {
            self.replace_input
                .update(cx, |input, cx| input.set_text(next, false, cx));
        }
        let Some(active) = self.find_target() else {
            return;
        };
        if !active.live.find.open || self.find_tab.as_ref() == Some(&active.id) {
            return;
        }
        self.find_tab = Some(active.id.clone());
        let query = active.live.find.query.clone();
        self.find_input
            .update(cx, |input, cx| input.set_text(query, true, cx));
    }
}
