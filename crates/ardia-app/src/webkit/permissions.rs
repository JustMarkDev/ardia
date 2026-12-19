use crate::coordinator::AppCoordinator;
use ardia_engine::PermissionResult;
use ardia_state::TabId;
pub use ardia_webkit::permissions::*;

impl AppCoordinator {
    pub(crate) fn webkit_capture_answers_loaded(&self, id: u64) {
        let Some((tab, request)) = capture_request(id) else {
            return;
        };
        if self.bridge.lock().prompts.permission(&tab, &request) {
            self.publish_prompts(&tab);
        }
    }

    pub(crate) fn webkit_resolve_capture_permission(
        &self,
        request_id: &str,
        result: PermissionResult,
        remember: bool,
    ) -> bool {
        if !request_id.starts_with(REQUEST_PREFIX) {
            return false;
        }
        let allowed = result == PermissionResult::Accept;
        if let Some((profile, origin, kinds)) = resolve(request_id, allowed)
            && remember
            && result != PermissionResult::Dismiss
        {
            for kind in kinds {
                self.set_webkit_answer(&profile, &origin, &kind, Some(allowed));
            }
        }
        true
    }

    pub(crate) fn stop_blocked_webkit_capture(&self, tab: &TabId, kind: &str) {
        if kind != "camera" && kind != "microphone" {
            return;
        }
        let Some((profile, origin)) = self.webkit_page_profile(tab) else {
            return;
        };
        for live in blocked_captures(&profile, &origin, kind) {
            super::page::stop_capture(&live, kind);
            ardia_telemetry::counts::count("webkit_captures_stopped_on_block");
        }
    }
}
