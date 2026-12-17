use super::{MockBrowserEngine, origin_of, title_for};
use crate::error::EngineResult;
use crate::events::EngineEvent;
use crate::types::{EngineTabId, NavigationEntry};

impl MockBrowserEngine {
    pub fn set_pending_page(&self, tab: EngineTabId, url: &str, loading: bool) -> EngineResult<()> {
        let mut state = self.state.lock();
        let entry = state.tab(tab)?;
        entry.history.clear();
        entry.index = 0;
        entry.info.url = url.to_owned();
        entry.info.loading = loading;
        entry.info.committed_url.clear();
        entry.info.committed_document_count = 0;
        Ok(())
    }

    pub fn push_same_document(&self, tab: EngineTabId, url: &str) -> EngineResult<()> {
        let (can_go_back, can_go_forward) = {
            let mut state = self.state.lock();
            let entry = state.tab(tab)?;
            let keep = if entry.history.is_empty() {
                0
            } else {
                entry.index + 1
            };
            entry.history.truncate(keep);
            for item in &mut entry.history {
                item.current = false;
            }
            entry.history.push(NavigationEntry {
                url: url.to_owned(),
                title: title_for(url),
                committed: true,
                current: true,
            });
            entry.index = entry.history.len() - 1;
            entry.info.url = url.to_owned();
            entry.info.committed_url = url.to_owned();
            let origin = origin_of(url);
            entry.info.committed_origin = origin.clone();
            entry.info.document_origin = origin;
            entry.info.can_go_back = entry.index > 0;
            entry.info.can_go_forward = entry.index + 1 < entry.history.len();
            (entry.info.can_go_back, entry.info.can_go_forward)
        };
        self.bus.publish(EngineEvent::UrlChanged {
            tab,
            url: url.to_owned(),
        });
        self.bus.publish(EngineEvent::NavigationStateChanged {
            tab,
            can_go_back,
            can_go_forward,
        });
        Ok(())
    }
}
