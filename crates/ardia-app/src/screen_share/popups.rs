use super::*;

impl AppCoordinator {
    pub(crate) fn note_share_popup(
        &self,
        popup: EngineTabId,
        home: EngineWindowId,
        opener: Option<EngineTabId>,
    ) {
        let profile = self
            .engine()
            .and_then(|engine| engine.tab_info(popup).ok())
            .and_then(|info| info.profile);
        self.bridge.lock().share.popups.insert(
            popup,
            PopupOrigin {
                home,
                opener,
                profile,
            },
        );
    }

    pub(super) fn forget_share_popup(&self, popup: EngineTabId) {
        let idle = {
            let mut bridge = self.bridge.lock();
            let share = &mut bridge.share;
            if share.popups.remove(&popup).is_none() {
                return;
            }
            share.popup_shares.remove(&popup);
            let was_capturing = share.popup_capturing.remove(&popup);
            share.native_picks.remove(&popup);
            let before = share.requests.len();
            share.requests.retain(|_, held| held.popup != Some(popup));
            let idle = share.requests.len() != before && share.clear_previews_if_idle();
            if was_capturing {
                self.note_capture_activity(&bridge, false);
            }
            idle
        };
        if idle {
            crate::screen_capture::clear_thumbs();
        }
        self.publish_tab_uses();
        self.signal.emit(HostTopics::PAGE);
    }

    pub(crate) fn settle_popup_shares_of_closed_tabs(&self, state: &ardia_state::BrowserState) {
        self.refuse_requests(|shown, held| {
            held.popup.is_some() && !shown_in_its_window(state, shown)
        });
        self.stop_unshown_popup_captures();
    }

    pub(super) fn stop_unshown_popup_captures(&self) {
        let capturing = self.bridge.lock().share.popup_capturing.clone();
        let unshown: Vec<EngineTabId> = capturing
            .into_iter()
            .filter(|popup| self.popup_target(*popup).is_none())
            .collect();
        let Some(engine) = self.engine().filter(|_| !unshown.is_empty()) else {
            return;
        };
        for popup in unshown {
            if let Err(problem) = engine.tab_action(popup, TabAction::StopCapture) {
                log::debug!("{popup} didn't stop capturing: {problem}");
            }
        }
    }

    pub(super) fn take_requests(
        &self,
        owned: impl Fn(&TabId, &Pending) -> bool,
    ) -> Vec<(TabId, Pending)> {
        let mut taken = Vec::new();
        let idle = {
            let mut bridge = self.bridge.lock();
            bridge.share.requests.retain(|tab, held| {
                let keep = !owned(tab, held);
                if !keep {
                    taken.push((tab.clone(), held.clone()));
                }
                keep
            });
            !taken.is_empty() && bridge.share.clear_previews_if_idle()
        };
        if idle {
            crate::screen_capture::clear_thumbs();
        }
        taken
    }

    pub(super) fn refuse_requests(&self, owned: impl Fn(&TabId, &Pending) -> bool) {
        let refused = self.take_requests(owned);
        if refused.is_empty() {
            return;
        }
        for (tab, request) in &refused {
            self.answer_page(tab, request, None, false);
        }
        self.signal.emit(HostTopics::PAGE);
    }

    pub(super) fn popup_target(&self, popup: EngineTabId) -> Option<TabId> {
        let mut origin = self.bridge.lock().share.popups.get(&popup).copied()?;
        for _ in 0..MAX_POPUP_NESTING {
            let Some(opener) = origin.opener else {
                break;
            };
            if let Some(listed) = self.state_tab(opener) {
                let home = self
                    .window_of(&listed)
                    .and_then(|window| self.engine_window(&window));
                if home == Some(origin.home) && shown_in_its_window(&self.store.snapshot(), &listed)
                {
                    return Some(listed);
                }
                break;
            }
            match self.bridge.lock().share.popups.get(&opener).copied() {
                Some(outer) => origin = outer,
                None => break,
            }
        }
        let window = self.state_window(origin.home)?;
        let state = self.store.snapshot();
        let active = state.active_tab(window.as_str())?;
        let chromium = self.page_engine_of(&state, &active.id) == PageEngine::Chromium
            && shown_in_its_window(&state, &active.id);
        let same_profile = origin.profile.is_none_or(|profile| {
            self.bridge.lock().profiles.engine_of(&active.profile_id) == Some(profile)
        });
        (chromium && same_profile).then(|| active.id.clone())
    }

    pub(super) fn opened_a_share_popup(&self, tab: &TabId) -> bool {
        let Some(page) = self.engine_tab(tab) else {
            return false;
        };
        self.bridge
            .lock()
            .share
            .popups
            .values()
            .any(|origin| origin.opener == Some(page))
    }

    pub(super) fn popup_page_message(&self, popup: EngineTabId, message: &PageMessage) {
        match self.popup_target(popup) {
            Some(target) => self.share_page_message(&target, Some(popup), message),
            None if message.kind == "displayMedia" => {
                if let Some(page_id) = message.data().as_ref().and_then(display_id) {
                    self.answer_engine_page(popup, &message.frame_id, page_id, None, false);
                }
            }
            None => {}
        }
    }

    pub(super) fn cancel_popup_request_on_navigation(&self, popup: EngineTabId, url: &str) {
        self.refuse_requests(|_, held| {
            held.popup == Some(popup) && without_fragment(url) != without_fragment(&held.page_url)
        });
    }

    pub(super) fn bring_forward(&self, tab: &TabId) {
        self.dispatch_quietly(Action::ActivateTab { tab: tab.clone() });
        if let Some(window) = self.window_of(tab) {
            self.dispatch_quietly(Action::FocusWindow {
                window: window.clone(),
            });
            self.effect(ShellEffect::FocusWindow { window });
        }
    }

    pub(super) fn popup_capture_changed(&self, popup: EngineTabId, screen: bool) {
        let ended = {
            let mut bridge = self.bridge.lock();
            let share = &mut bridge.share;
            if !share.popups.contains_key(&popup) {
                return;
            }
            let ended = if screen {
                share.popup_capturing.insert(popup);
                None
            } else {
                share
                    .popup_capturing
                    .remove(&popup)
                    .then(|| share.popup_shares.get(&popup).map(|held| ids_of(held)))
                    .flatten()
            };
            self.note_capture_activity(&bridge, screen);
            ended
        };
        if screen {
            self.stop_unshown_popup_captures();
        }
        if let Some(ids) = ended {
            self.share_after(SHARE_END_GRACE, move |me| {
                me.end_idle_popup_share(popup, &ids)
            });
        }
        self.publish_tab_uses();
        self.signal.emit(HostTopics::PAGE);
    }

    pub(super) fn end_idle_popup_share(&self, popup: EngineTabId, ended: &[u64]) {
        let gone = {
            let mut bridge = self.bridge.lock();
            let share = &mut bridge.share;
            !share.popup_capturing.contains(&popup)
                && share
                    .popup_shares
                    .get_mut(&popup)
                    .is_some_and(|live| drop_ended(live, ended))
        };
        if gone {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(super) fn capturing_popups_shown_in(
        &self,
        host: &TabId,
        sharing_a_tab: bool,
    ) -> Vec<EngineTabId> {
        let capturing: Vec<EngineTabId> = {
            let bridge = self.bridge.lock();
            bridge
                .share
                .popup_capturing
                .iter()
                .filter(|popup| {
                    !sharing_a_tab
                        || bridge
                            .share
                            .popup_shares
                            .get(*popup)
                            .is_some_and(|live| !live.is_empty())
                })
                .copied()
                .collect()
        };
        capturing
            .into_iter()
            .filter(|popup| self.popup_target(*popup).as_ref() == Some(host))
            .collect()
    }

    pub(crate) fn shows_popup_screen_capture(&self, tab: &TabId) -> bool {
        !self.capturing_popups_shown_in(tab, false).is_empty()
    }
}
