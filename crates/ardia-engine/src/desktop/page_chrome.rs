use super::{DesktopState, DesktopTab};
use crate::events::EngineEvent;
use crate::types::EngineTabId;

impl DesktopState {
    pub(super) fn note_dev_tools(&mut self, tab: EngineTabId, open: bool) {
        if let Some(entry) = self.tabs.get_mut(&tab) {
            entry.info.has_dev_tools = open;
        }
    }
}

impl DesktopTab {
    pub(super) fn favicon_changed(&mut self, tab: EngineTabId, url: String) -> EngineEvent {
        let url = Some(url).filter(|url| !url.is_empty());
        self.info.favicon_url = url.clone();
        EngineEvent::FaviconChanged { tab, url }
    }
}
