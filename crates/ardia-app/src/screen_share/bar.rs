use ardia_ui::host::ScreenShareCommand;

use super::*;

impl AppCoordinator {
    pub(crate) fn run_screen_share_command(&self, command: ScreenShareCommand) {
        match command {
            ScreenShareCommand::AnswerRequest {
                tab,
                request,
                source,
                audio,
            } => self.answer_display_request(&tab, Some(&request), source, audio),
            ScreenShareCommand::ShareTabWith {
                tab,
                request,
                shared,
                audio,
            } => self.share_tab_with(&tab, Some(&request), &shared, audio),
            ScreenShareCommand::RequestRecording => {
                crate::screen_capture::request_screen_recording();
            }
            ScreenShareCommand::StopSharing { capturer, share } => {
                self.stop_sharing(&capturer, &share)
            }
            ScreenShareCommand::ShareInstead {
                capturer,
                share,
                tab,
            } => self.share_instead(&capturer, &share, &tab),
            ScreenShareCommand::DismissBar {
                capturer,
                share,
                tab,
            } => self.dismiss_share_bar(&capturer, &share, &tab),
        }
    }

    pub(crate) fn share_tab_with(
        &self,
        tab: &TabId,
        shown: Option<&str>,
        shared: &TabId,
        audio: bool,
    ) {
        let Some((origin, webkit)) = self
            .bridge
            .lock()
            .share
            .requests
            .get(tab)
            .filter(|held| shown.is_none_or(|id| held.view.id == id))
            .map(|p| (p.view.origin.clone(), p.webkit))
        else {
            return;
        };
        if webkit {
            ardia_telemetry::counts::count("webkit_tab_shares_refused");
            self.answer_display_request(tab, shown, None, false);
            return;
        }
        let source = self
            .engine_tab(shared)
            .and_then(|engine_tab| self.engine()?.tab_info(engine_tab).ok())
            .and_then(|info| info.media_capture_source_id);
        let share = source.is_some().then(|| TabShare {
            id: 0,
            switchable: true,
            captured: shared.clone(),
            origin,
            dismissed: HashSet::new(),
        });
        self.answer_request(tab, shown, source, audio, share);
    }

    pub(super) fn note_grant(
        &self,
        tab: &TabId,
        popup: Option<EngineTabId>,
        share: Option<TabShare>,
    ) {
        let mut bridge = self.bridge.lock();
        let state = &mut bridge.share;
        match share {
            Some(mut share) => {
                state.next_share_id += 1;
                share.id = state.next_share_id;
                let live = match popup {
                    Some(popup) => state.popup_shares.entry(popup).or_default(),
                    None => state.shares.entry(tab.clone()).or_default(),
                };
                live.retain(|held| held.captured != share.captured);
                live.push(share);
            }
            None => match popup {
                Some(popup) if !state.popup_capturing.contains(&popup) => {
                    state.popup_shares.remove(&popup);
                }
                None if !state.capturing.contains(tab) => {
                    state.shares.remove(tab);
                }
                _ => {}
            },
        }
        drop(bridge);
        self.publish_tab_uses();
    }

    pub(super) fn capture_changed(&self, tab: &TabId, screen: bool) {
        let ended = {
            let mut bridge = self.bridge.lock();
            let share = &mut bridge.share;
            let ended = if screen {
                share.capturing.insert(tab.clone());
                None
            } else {
                share
                    .capturing
                    .remove(tab)
                    .then(|| share.shares.get(tab).map(|held| ids_of(held)))
                    .flatten()
            };
            self.note_capture_activity(&bridge, screen);
            ended
        };
        if let Some(ids) = ended {
            let tab = tab.clone();
            self.share_after(SHARE_END_GRACE, move |me| me.end_idle_share(&tab, &ids));
        }
        self.publish_tab_uses();
        self.signal.emit(HostTopics::PAGE);
    }

    pub(super) fn end_idle_share(&self, tab: &TabId, ended: &[u64]) {
        let gone = {
            let mut bridge = self.bridge.lock();
            let share = &mut bridge.share;
            !share.capturing.contains(tab)
                && share
                    .shares
                    .get_mut(tab)
                    .is_some_and(|live| drop_ended(live, ended))
        };
        if gone {
            self.signal.emit(HostTopics::PAGE);
        }
    }

    pub(super) fn share_after(
        &self,
        delay: std::time::Duration,
        job: impl FnOnce(&AppCoordinator) + Send + 'static,
    ) {
        self.later_under("ardia-share-timer", crate::counted::token(), delay, job);
    }

    pub(crate) fn share_bar_for(&self, tab: &TabId) -> Option<(TabId, TabShare)> {
        self.share_bar_owner(tab)
            .map(|(capturer, _, share)| (capturer, share))
    }

    pub(super) fn share_bar_owner(&self, tab: &TabId) -> Option<(TabId, SharingPage, TabShare)> {
        let state = self.store.snapshot();
        let viewed = state.tab(tab.as_str())?;
        let shareable = viewed.url.starts_with("http:")
            || viewed.url.starts_with("https:")
            || viewed.url.starts_with("file:");
        if !shareable {
            return None;
        }
        let same_profile = |capturer: &TabId| {
            state.tab(capturer.as_str()).is_some_and(|owner| {
                state.engine_profile(&owner.profile_id) == state.engine_profile(&viewed.profile_id)
            })
        };
        let (own, popups) = {
            let bridge = self.bridge.lock();
            let share = &bridge.share;
            let own = share
                .shares
                .iter()
                .filter(|(capturer, _)| share.capturing.contains(*capturer))
                .flat_map(|(capturer, live)| live.iter().map(move |held| (capturer, held, live)))
                .filter(|(capturer, held, _)| {
                    !held.dismissed.contains(tab) && same_profile(capturer)
                })
                .map(|(capturer, held, live)| {
                    (
                        capturer.clone(),
                        SharingPage::Listed,
                        switchable(held, live),
                    )
                })
                .collect::<Vec<_>>();
            let popups: Vec<(EngineTabId, TabShare)> = share
                .popup_shares
                .iter()
                .filter(|(popup, _)| share.popup_capturing.contains(*popup))
                .flat_map(|(popup, live)| live.iter().map(move |held| (*popup, held, live)))
                .filter(|(_, held, _)| !held.dismissed.contains(tab))
                .map(|(popup, held, live)| (popup, switchable(held, live)))
                .collect();
            (own, popups)
        };
        let mut shown: Vec<(TabId, SharingPage, TabShare)> = own;
        shown.extend(popups.into_iter().filter_map(|(popup, held)| {
            self.popup_target(popup)
                .filter(|capturer| same_profile(capturer))
                .map(|capturer| (capturer, SharingPage::Popup(popup), held))
        }));
        let viewing_it = shown.iter().position(|(_, _, held)| &held.captured == tab);
        match viewing_it {
            Some(at) => Some(shown.swap_remove(at)),
            None => shown.into_iter().next(),
        }
    }

    pub(super) fn sharing_page(&self, capturer: &TabId, shown: &TabShare) -> Option<SharingPage> {
        let same = |held: &TabShare| held.id == shown.id;
        let popups: Vec<EngineTabId> = {
            let bridge = self.bridge.lock();
            let share = &bridge.share;
            let own = share.capturing.contains(capturer)
                && share
                    .shares
                    .get(capturer)
                    .is_some_and(|live| live.iter().any(same));
            if own {
                return Some(SharingPage::Listed);
            }
            share
                .popup_shares
                .iter()
                .filter(|(popup, live)| {
                    share.popup_capturing.contains(*popup) && live.iter().any(same)
                })
                .map(|(popup, _)| *popup)
                .collect()
        };
        popups
            .into_iter()
            .find(|popup| self.popup_target(*popup).as_ref() == Some(capturer))
            .map(SharingPage::Popup)
    }

    pub(super) fn edit_share(
        &self,
        capturer: &TabId,
        page: SharingPage,
        id: u64,
        edit: impl FnOnce(&mut TabShare),
    ) {
        let mut bridge = self.bridge.lock();
        let live = match page {
            SharingPage::Listed => bridge.share.shares.get_mut(capturer),
            SharingPage::Popup(popup) => bridge.share.popup_shares.get_mut(&popup),
        };
        if let Some(share) = live.and_then(|live| live.iter_mut().find(|held| held.id == id)) {
            edit(share);
        }
    }

    pub(crate) fn stop_sharing(&self, capturer: &TabId, shown: &TabShare) {
        let page = match self.sharing_page(capturer, shown) {
            Some(SharingPage::Listed) => self.engine_tab(capturer),
            Some(SharingPage::Popup(popup)) => Some(popup),
            None => None,
        };
        if let (Some(page), Some(engine)) = (page, self.engine())
            && let Err(problem) = engine.tab_action(page, TabAction::StopCapture)
        {
            log::debug!("{capturer} didn't stop capturing: {problem}");
        }
    }

    pub(crate) fn share_instead(&self, capturer: &TabId, shown: &TabShare, tab: &TabId) {
        let Some(page) = self.sharing_page(capturer, shown) else {
            return;
        };
        if self.live_shares(capturer, page) > 1 {
            return;
        }
        let capturing = match page {
            SharingPage::Listed => self.engine_tab(capturer),
            SharingPage::Popup(popup) => Some(popup),
        };
        let (Some(target), Some(capturing), Some(engine)) =
            (self.engine_tab(tab), capturing, self.engine())
        else {
            return;
        };
        if engine.share_tab_instead(target, capturing).unwrap_or(false) {
            self.edit_share(capturer, page, shown.id, |share| {
                share.captured = tab.clone();
                share.dismissed.clear();
            });
            self.publish_tab_uses();
            self.signal.emit(HostTopics::PAGE);
        }
    }

    fn live_shares(&self, capturer: &TabId, page: SharingPage) -> usize {
        let bridge = self.bridge.lock();
        let live = match page {
            SharingPage::Listed => bridge.share.shares.get(capturer),
            SharingPage::Popup(popup) => bridge.share.popup_shares.get(&popup),
        };
        live.map_or(0, Vec::len)
    }

    pub(crate) fn dismiss_share_bar(&self, capturer: &TabId, shown: &TabShare, tab: &TabId) {
        let Some(page) = self.sharing_page(capturer, shown) else {
            return;
        };
        self.edit_share(capturer, page, shown.id, |share| {
            share.dismissed.insert(tab.clone());
        });
        self.signal.emit(HostTopics::PAGE);
    }

    pub(crate) fn capture_badge_for(
        &self,
        tab: &TabId,
    ) -> Option<ardia_ui::host_data::CaptureBadge> {
        if !self
            .capture_possible
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return None;
        }
        let (access, popups) = {
            let bridge = self.bridge.lock();
            if bridge.share.shared_tab(tab) {
                return Some(ardia_ui::host_data::CaptureBadge::Screen);
            }
            (
                bridge.runtime(tab).media_access.unwrap_or_default(),
                bridge.share.popup_capturing.clone(),
            )
        };
        let screen = access.screen
            || popups
                .into_iter()
                .any(|popup| self.popup_target(popup).as_ref() == Some(tab));
        ardia_ui::host_data::capture_badge(access.camera, access.microphone, screen)
    }

    #[cfg(test)]
    pub(super) fn shared_tab(&self, tab: &TabId) -> bool {
        self.bridge.lock().share.shared_tab(tab)
    }
}

impl ShareState {
    fn popup_opener(
        &self,
        popup: EngineTabId,
        listed: &impl Fn(EngineTabId) -> Option<TabId>,
    ) -> Option<TabId> {
        let mut page = popup;
        for _ in 0..MAX_POPUP_NESTING {
            page = self.popups.get(&page)?.opener?;
            if let Some(tab) = listed(page) {
                return Some(tab);
            }
        }
        None
    }

    pub(crate) fn sharing_tabs(
        &self,
        listed: impl Fn(EngineTabId) -> Option<TabId>,
    ) -> HashSet<TabId> {
        let captured = |live: &Vec<TabShare>| {
            live.iter()
                .map(|held| held.captured.clone())
                .collect::<Vec<_>>()
        };
        let mut sharing = self.capturing.clone();
        for capturer in &self.capturing {
            sharing.extend(self.shares.get(capturer).map(captured).unwrap_or_default());
        }
        for popup in &self.popup_capturing {
            sharing.extend(self.popup_opener(*popup, &listed));
            sharing.extend(
                self.popup_shares
                    .get(popup)
                    .map(captured)
                    .unwrap_or_default(),
            );
        }
        sharing
    }

    fn shared_tab(&self, tab: &TabId) -> bool {
        let share = self;
        let captures = |live: &Vec<TabShare>| live.iter().any(|held| &held.captured == tab);
        share
            .shares
            .iter()
            .any(|(capturer, live)| share.capturing.contains(capturer) && captures(live))
            || share
                .popup_shares
                .iter()
                .any(|(popup, live)| share.popup_capturing.contains(popup) && captures(live))
    }
}

fn switchable(held: &TabShare, live: &[TabShare]) -> TabShare {
    TabShare {
        switchable: live.len() == 1,
        ..held.clone()
    }
}
