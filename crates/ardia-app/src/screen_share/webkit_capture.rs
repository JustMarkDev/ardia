use crate::coordinator::AppCoordinator;
use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;

impl AppCoordinator {
    pub(crate) fn webkit_capture_dropped(&self, tab: &TabId, request_ids: Vec<String>) {
        {
            let mut bridge = self.bridge.lock();
            if bridge.share.requests.get(tab).is_some_and(|r| r.webkit) {
                bridge.share.requests.remove(tab);
                let idle = bridge.share.clear_previews_if_idle();
                drop(bridge);
                if idle {
                    crate::screen_capture::clear_thumbs();
                }
                self.signal.emit(HostTopics::PAGE);
            }
        }
        let mut changed = false;
        for id in request_ids {
            changed |= self.bridge.lock().prompts.settle_request(&id).is_some();
        }
        if changed {
            self.publish_prompts(tab);
        }
    }
}
