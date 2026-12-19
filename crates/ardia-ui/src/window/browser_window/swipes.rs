use std::sync::Arc;

use gpui::{Context, Window};

use super::BrowserWindowView;

impl BrowserWindowView {
    pub(super) fn abandon_swipe(&mut self, cx: &mut Context<Self>) -> bool {
        let abandoned = self.swipe.abandon(
            self.host.as_ref(),
            &self.window_id,
            crate::sidebar::motion_clock::now(),
        );
        if abandoned {
            cx.notify();
        }
        abandoned
    }

    pub(super) fn page_swipes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = crate::sidebar::motion_clock::now();
        for swipe in self.host.take_page_swipes(&self.window_id) {
            let host = Arc::clone(&self.host);
            let items = crate::window::swipe_overlay::items_for(host.as_ref(), &swipe.tab);
            let out = self
                .swipe
                .on_swipe(&swipe, self.swipe.pane_height(), items, now);
            let state = Arc::clone(&self.state);
            let effects = crate::plugins::hooks::swipe(out, self.window_id.as_str(), cx);
            if effects.commit.is_some() {
                ardia_telemetry::counts::count("page_swipe_commits");
            }
            for msg in crate::window::swipe_overlay::effects_msgs(
                &state,
                host.as_ref(),
                &self.window_id,
                effects,
            ) {
                self.handle(msg, window, cx);
            }
        }
    }
}
