use crate::coordinator::AppCoordinator;
use crate::screen_share::Pending;
use ardia_state::TabId;
use ardia_ui::host_data::HostTopics;
use ardia_ui::media::share::DisplayRequest;

impl AppCoordinator {
    pub(crate) fn webkit_display_request(&self, tab: &TabId, origin: String, frame_origin: String) {
        let request = Pending {
            view: DisplayRequest {
                id: uuid::Uuid::new_v4().to_string(),
                origin,
                frame_origin,
                audio: None,
                controller: false,
            },
            frame: String::new(),
            page_id: 0,
            page_url: String::new(),
            webkit: true,
            popup: None,
        };
        let stale = self
            .bridge
            .lock()
            .share
            .requests
            .insert(tab.clone(), request);
        if let Some(stale) = stale {
            self.answer_page(tab, &stale, None, false);
        }
        self.signal.emit(HostTopics::PAGE);
    }
}
