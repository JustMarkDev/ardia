use super::MockBrowserEngine;
use crate::error::EngineResult;
use crate::events::EngineEvent;
use crate::types::{EngineProfileId, EngineTabId, EngineWindowId, TabOffer};

impl MockBrowserEngine {
    pub fn set_presents_extension_windows(&self, presents: bool) {
        self.presents_extension_windows
            .store(presents, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn offer_tab(&self, offer: TabOffer, profile: EngineProfileId) {
        self.state
            .lock()
            .offers
            .insert(offer.id.clone(), (offer.clone(), profile));
        self.bus.publish(EngineEvent::TabOffered { offer });
    }

    pub fn simulate_extension_tab(
        &self,
        window: EngineWindowId,
        profile: EngineProfileId,
        url: &str,
    ) -> EngineResult<EngineTabId> {
        let mut events = Vec::new();
        let tab = {
            let mut state = self.state.lock();
            state.window(window)?;
            state.add_tab(window, url, profile, false, &mut events)
        };
        self.publish_all(events);
        Ok(tab)
    }
}
