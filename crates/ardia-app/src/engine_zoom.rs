use ardia_engine::EngineTabId;
use ardia_state::Action;

use crate::coordinator::AppCoordinator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ZoomReport {
    Event,
    Resync,
}

impl AppCoordinator {
    pub(crate) fn note_engine_zoom(
        &self,
        engine_tab: EngineTabId,
        engine_zoom: f64,
        report: ZoomReport,
    ) {
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let tab_zoom = self
            .store
            .snapshot()
            .tab(tab.as_str())
            .map(|listed| listed.zoom);
        let adopted = {
            let mut bridge = self.bridge.lock();
            let applied = &mut bridge.runtime_mut(&tab).applied_mut().zoom;
            match report {
                ZoomReport::Event => ardia_state::zoom::reported(applied, tab_zoom, engine_zoom),
                ZoomReport::Resync => ardia_state::zoom::resynced(applied, tab_zoom, engine_zoom),
            }
        };
        if let Some(zoom) = adopted {
            self.dispatch_quietly(Action::SetZoom { tab, zoom });
        }
    }
}
