use ardia_state::actions::Action;
use ardia_state::{ProfileId, TabId};

use super::{Gated, Opening, OpeningAsk, is_gated_url, passing_gate};
use crate::coordinator::AppCoordinator;

impl AppCoordinator {
    pub(super) fn opens_home(&self, url: &str) -> bool {
        is_gated_url(url)
            && ardia_state::new_tab_home::home_url(&self.store().snapshot().settings).as_deref()
                == Some(url)
    }

    pub(super) fn gate_home_window(
        &self,
        profile: Option<ProfileId>,
        url: String,
        window: impl Fn(Option<String>) -> Action,
    ) -> Gated {
        let ask = OpeningAsk {
            url: url.clone(),
            via: "newTab",
            window: None,
            tab: None,
            profile,
        };
        let opened: std::rc::Rc<std::cell::RefCell<Option<TabId>>> = std::rc::Rc::default();
        let later_opened = opened.clone();
        let later_url = url.clone();
        let settled = self.decide_now_or_later(ask, move |me, verdict| {
            let Some(id) = later_opened.borrow_mut().take() else {
                return;
            };
            let untouched = me
                .store()
                .snapshot()
                .tab(id.as_str())
                .is_some_and(|t| ardia_state::tabs::is_blank_address(&t.url));
            let target = match verdict {
                Some(Opening::Cancel) => return,
                Some(Opening::Url(target)) => target,
                None => later_url,
            };
            if untouched {
                let _ = passing_gate(|| {
                    me.dispatch_action(Action::Navigate {
                        tab: id,
                        input: target,
                    })
                });
            }
        });
        match settled {
            Some(Some(Opening::Cancel)) => Gated::Proceed(window(None)),
            Some(Some(Opening::Url(target))) => Gated::Proceed(window(Some(target))),
            Some(None) => Gated::Proceed(window(Some(url))),
            None => match passing_gate(|| self.dispatch_action(window(None))) {
                Ok(outcome) => {
                    *opened.borrow_mut() = outcome.tab.clone();
                    Gated::Done(outcome)
                }
                Err(err) => Gated::Fail(err),
            },
        }
    }
}
