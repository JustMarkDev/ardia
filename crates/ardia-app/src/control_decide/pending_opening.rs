use std::sync::Weak;

use ardia_state::TabId;
use ardia_state::actions::Action;

use super::{Opening, typed_opening_waits};
use crate::coordinator::AppCoordinator;
use crate::new_tab_pages::PendingHomeOrigin;

pub(super) struct PendingOpening {
    app: Weak<AppCoordinator>,
    origin: PendingHomeOrigin,
}

impl Drop for PendingOpening {
    fn drop(&mut self) {
        if let Some(app) = self.app.upgrade() {
            app.bridge.lock().pending_openings.remove(&self.origin.tab);
        }
    }
}

impl PendingOpening {
    pub(super) fn start(app: &AppCoordinator, tab: &TabId) -> Option<Self> {
        let state = app.store().snapshot();
        let listed = state.tab(tab.as_str())?;
        let mut bridge = app.bridge.lock();
        bridge.pending_openings.insert(tab.clone(), None);
        Some(Self {
            app: app.weak(),
            origin: PendingHomeOrigin::capture(&state, listed),
        })
    }

    pub(super) fn resolve(
        self,
        app: &AppCoordinator,
        verdict: Option<Opening>,
        url: String,
        new_window: bool,
    ) {
        let state = app.store().snapshot();
        let Some(tab) = state.tab(self.origin.tab.as_str()) else {
            return;
        };
        if !self.origin.still_blank(tab)
            || !ardia_state::tabs::is_blank_address(&tab.url)
            || tab.live.can_go_back
            || tab.live.can_go_forward
            || tab.live.new_tab_home.is_some()
            || typed_opening_waits(&tab.id)
        {
            return;
        }
        let mut bridge = app.bridge.lock();
        let same_owner = self.origin.same_origin(&state);
        let eligible = self.origin.can_hold_home_marker(&state);
        let Some(home) = bridge.pending_openings.get_mut(&tab.id).map(Option::take) else {
            return;
        };
        if (home.is_some() || new_window) && matches!(verdict, Some(Opening::Cancel)) {
            bridge.runtime_mut(&tab.id).consumed_auto_home = true;
        }
        drop(bridge);
        drop(self);
        let target = match verdict {
            Some(Opening::Cancel) => {
                if !new_window && same_owner {
                    let _ = app.dispatch_action(Action::CloseTabs {
                        tabs: vec![tab.id.clone()],
                        last_closes_window: false,
                    });
                }
                return;
            }
            Some(Opening::Url(target)) => target,
            None => url,
        };
        app.finish_new_tab_opening(tab.id.clone(), target, home.as_ref().filter(|_| eligible));
    }
}
