use gpui::{Context, Subscription, Window};

use super::BrowserWindowView;

impl BrowserWindowView {
    pub(super) fn watch_hot_reload(window: &mut Window, cx: &mut Context<Self>) -> Subscription {
        cx.observe_global_in::<gpui::HotReloadGeneration>(window, Self::hot_reload)
    }

    fn hot_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        crate::look::clear_dev_caches();
        crate::scale::sync(&self.state, cx);
        self.look.forget();
        self.sidebar_state = None;
        self.sidebar_pane.invalidate(cx);
        self.strip_pane.invalidate(cx);
        self.card_pane.invalidate(cx);
        self.restyle(window, cx);
    }
}
