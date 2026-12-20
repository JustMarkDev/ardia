use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::actions::{Action, NewTab, Outcome};
use ardia_state::{TabId, WindowId};

use super::{Gated, Opening, OpeningAsk, passing_gate};
use crate::coordinator::AppCoordinator;

struct PendingPinOpening(Arc<AtomicBool>);

impl Drop for PendingPinOpening {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn is_blank(url: &str) -> bool {
    url.is_empty() || url == "about:blank"
}

impl AppCoordinator {
    pub(super) fn gate_new_tab(&self, window: WindowId, tab: NewTab) -> Gated {
        let state = self.store().snapshot();
        let url = tab.url.clone().unwrap_or_default();
        let profile = tab
            .profile
            .clone()
            .or_else(|| state.window(window.as_str()).map(|w| w.profile_id.clone()));
        if tab.pin.is_none() {
            return self.gate_new_page(url, Some(window.clone()), profile, |url| Action::NewTab {
                window,
                tab: NewTab { url, ..tab },
            });
        }
        let original_profile = profile.clone();
        let ask = OpeningAsk {
            url: url.clone(),
            via: "newTab",
            window: Some(window.clone()),
            tab: None,
            profile,
        };
        let opened: Rc<RefCell<Option<TabId>>> = Rc::default();
        let later_opened = opened.clone();
        let original_pin = tab.pin.clone();
        let pending = Arc::new(AtomicBool::new(true));
        let pending_guard = PendingPinOpening(pending.clone());
        let settled = self.decide_now_or_later(ask, move |me, verdict| {
            let _pending = pending_guard;
            let Some(id) = later_opened.borrow_mut().take() else {
                return;
            };
            let state = me.store().snapshot();
            let target_id = if state.tab(id.as_str()).is_some() {
                id
            } else if let Some(copy) = state
                .tabs
                .values()
                .find(|t| {
                    t.pin_key() == id.as_str()
                        && t.pin.is_some()
                        && original_pin
                            .as_ref()
                            .is_none_or(|p| t.pin.as_ref() == Some(p))
                        && original_profile.as_ref().is_none_or(|p| t.profile_id == *p)
                })
                .or_else(|| {
                    state.tabs.values().find(|t| {
                        t.pin_key() == id.as_str()
                            && t.pin.is_some()
                            && original_pin
                                .as_ref()
                                .is_none_or(|p| t.pin.as_ref() == Some(p))
                    })
                })
            {
                copy.id.clone()
            } else {
                return;
            };
            let Some(current_pin) = state
                .tab(target_id.as_str())
                .filter(|t| {
                    is_blank(&t.url)
                        && t.pinned_url.as_deref().is_none_or(is_blank)
                        && (original_pin.is_none() || t.pin == original_pin)
                        && t.custom_title.is_none()
                        && t.custom_icon.is_none()
                        && t.tile_letters.is_none()
                        && (original_pin.is_none() || state.group_of(target_id.as_str()).is_none())
                        && state.split_of(target_id.as_str()).is_none()
                        && !super::typed_opening_waits(&target_id)
                })
                .map(|t| t.pin.clone())
            else {
                return;
            };
            let _ = passing_gate(|| match verdict {
                Some(Opening::Cancel) => {
                    if current_pin.is_some() {
                        let _ = me.dispatch_action(Action::SetPin {
                            tab: target_id.clone(),
                            pin: None,
                        });
                    }
                    me.dispatch_action(Action::CloseTabs {
                        tabs: vec![target_id],
                        last_closes_window: false,
                    })
                }
                Some(Opening::Url(target)) => {
                    navigate_deferred(me, target_id, target, current_pin.is_some())
                }
                None => navigate_deferred(me, target_id, url, current_pin.is_some()),
            });
        });
        match settled {
            Some(Some(Opening::Cancel)) => Gated::Done(Box::default()),
            Some(Some(Opening::Url(target))) => Gated::Proceed(Box::new(Action::NewTab {
                window,
                tab: NewTab {
                    url: Some(target),
                    ..tab
                },
            })),
            Some(None) => Gated::Proceed(Box::new(Action::NewTab { window, tab })),
            None => {
                let blank = Action::NewTab {
                    window,
                    tab: NewTab { url: None, ..tab },
                };
                match passing_gate(|| self.dispatch_action(blank)) {
                    Ok(outcome) => {
                        if let Some(id) = outcome.tab.clone() {
                            *opened.borrow_mut() = Some(id.clone());
                            let mut bridge = self.bridge.lock();
                            bridge
                                .pending_new_tab_openings
                                .retain(|_, flag| flag.strong_count() > 0);
                            bridge
                                .pending_new_tab_openings
                                .insert(id, Arc::downgrade(&pending));
                        }
                        Gated::Done(Box::new(outcome))
                    }
                    Err(err) => Gated::Fail(err),
                }
            }
        }
    }
}

fn navigate_deferred(
    me: &AppCoordinator,
    target_id: TabId,
    input: String,
    pinned: bool,
) -> Result<Outcome, ardia_state::actions::ActionError> {
    let res = me.dispatch_action(Action::Navigate {
        tab: target_id.clone(),
        input,
    });
    if res.is_ok()
        && pinned
        && let Some(resolved) = me
            .store()
            .snapshot()
            .tab(target_id.as_str())
            .filter(|t| t.pinned_url.as_deref().is_none_or(is_blank))
            .and_then(|t| t.live.navigation.clone())
            .filter(|u| !is_blank(u))
    {
        let _ = me.dispatch_action(Action::SetPinnedUrl {
            tab: target_id,
            url: Some(resolved),
        });
    }
    res
}
