use ardia_state::actions::Action;
use ardia_state::{ProfileId, WindowId};

use super::pending_opening::PendingOpening;
use super::{Gated, Opening, OpeningAsk, is_gated_url, passing_gate};
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(super) fn opens_home(&self, url: &str) -> bool {
        is_gated_url(url)
            && ardia_state::new_tab_home::home_url(&self.store().snapshot().settings).as_deref()
                == Some(url)
    }

    pub(super) fn gate_new_page(
        &self,
        url: String,
        window: Option<WindowId>,
        profile: Option<ProfileId>,
        open: impl FnOnce(Option<String>) -> Action,
    ) -> Gated {
        let new_window = window.is_none();
        let ask = OpeningAsk {
            url: url.clone(),
            via: "newTab",
            window,
            tab: None,
            profile,
        };
        let pending: std::rc::Rc<std::cell::Cell<Option<PendingOpening>>> = Default::default();
        let later = pending.clone();
        let original = url.clone();
        let settled = self.decide_now_or_later(ask, move |app, verdict| {
            if let Some(opened) = later.take() {
                opened.resolve(app, verdict, original, new_window);
            }
        });
        let cancelled = match settled {
            Some(Some(Opening::Cancel)) if new_window => true,
            Some(Some(Opening::Cancel)) => return Gated::Done(Box::default()),
            Some(Some(Opening::Url(target))) => {
                return Gated::Proceed(Box::new(open(Some(target))));
            }
            Some(None) => return Gated::Proceed(Box::new(open(Some(url)))),
            None => false,
        };
        let outcome = match passing_gate(|| self.dispatch_action(open(None))) {
            Ok(outcome) => outcome,
            Err(err) => return Gated::Fail(err),
        };
        if let Some(tab) = &outcome.tab {
            if cancelled {
                self.bridge.lock().runtime_mut(tab).consumed_auto_home = true;
            } else {
                pending.set(PendingOpening::start(self, tab));
            }
        }
        Gated::Done(Box::new(outcome))
    }
}
