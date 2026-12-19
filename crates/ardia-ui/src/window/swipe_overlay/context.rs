use ardia_state::{BrowserState, TabId, WindowId};

use super::SwipeOverlay;

impl SwipeOverlay {
    pub fn input_stale(
        &self,
        before: &BrowserState,
        after: &BrowserState,
        window: &WindowId,
    ) -> bool {
        if self.engaged() {
            self.outlived_by(before, after, window)
        } else {
            swipe_context_changed(before, after, window, None)
        }
    }

    pub fn outlived_by(
        &self,
        before: &BrowserState,
        after: &BrowserState,
        window: &WindowId,
    ) -> bool {
        self.engaged()
            && swipe_context_changed(before, after, window, self.shown.as_ref().map(|s| &s.tab))
    }
}

pub fn swipe_context_changed(
    before: &BrowserState,
    after: &BrowserState,
    window: &WindowId,
    swiped: Option<&TabId>,
) -> bool {
    let swiped_gone = swiped.is_some_and(|tab| {
        after
            .tab(tab.as_str())
            .is_none_or(|tab| &tab.window_id != window)
    });
    let id = window.as_str();
    swiped_gone
        || before.active_tab(id).map(|tab| &tab.id) != after.active_tab(id).map(|tab| &tab.id)
        || before.window(id).map(|w| &w.profile_id) != after.window(id).map(|w| &w.profile_id)
}
