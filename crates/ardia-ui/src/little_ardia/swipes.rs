use std::sync::Arc;

use gpui::{Context, Window};

use super::{LittleArdiaWindowView, gestures};
use crate::sidebar::motion_clock;

impl LittleArdiaWindowView {
    pub(super) fn on_page_swipes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for swipe in self.host.take_page_swipes(&self.window_id) {
            let can_go_back = self
                .state
                .tab(swipe.tab.as_str())
                .is_some_and(|tab| tab.live.can_go_back);
            if matches!(
                swipe.phase,
                crate::window::swipe_overlay::SwipePhase::Began
                    | crate::window::swipe_overlay::SwipePhase::Swipe
            ) {
                self.swipe_closing =
                    gestures::swipe_closes(swipe.direction, can_go_back, window.is_fullscreen());
            }
            if self.swipe_closing {
                self.take_swipe(&swipe, can_go_back, window, cx);
            } else {
                self.history_swipe(&swipe, window, cx);
            }
        }
    }

    pub(super) fn abandon_history_swipe(&mut self, cx: &mut Context<Self>) -> bool {
        let abandoned =
            self.history_swipe
                .abandon(self.host.as_ref(), &self.window_id, motion_clock::now());
        self.swipe_closing = false;
        let interrupted = self.swipe.interrupt();
        if abandoned || interrupted {
            cx.notify();
        }
        abandoned || interrupted
    }

    pub(super) fn history_swipe(
        &mut self,
        swipe: &crate::window::swipe_overlay::PageSwipe,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let host = Arc::clone(&self.host);
        let items = crate::window::swipe_overlay::items_for(host.as_ref(), &swipe.tab);
        let height = self.history_swipe.pane_height();
        let out = self
            .history_swipe
            .on_swipe(swipe, height, items, motion_clock::now());
        let state = Arc::clone(&self.state);
        for msg in
            crate::window::swipe_overlay::effects_msgs(&state, host.as_ref(), &self.window_id, out)
        {
            self.handle(msg, window, cx);
        }
        cx.notify();
    }
}
