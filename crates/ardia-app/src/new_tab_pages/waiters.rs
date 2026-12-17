use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use ardia_state::actions::{Action, PageUpdate};
use ardia_state::new_tab_extensions::{ListWait, NewTabCandidate, NewTabChoice, new_tab_place};
use ardia_state::new_tab_home::NewTabHome;
use ardia_state::{ProfileId, TabId, WindowId};
use serde_json::Value;

use super::{
    LateHome, NewTabPages, PendingHomeOrigin, read_new_tab_candidates, shows_bare_new_tab,
};
use crate::control_decide::{Opening, OpeningAsk, passing_gate};
use crate::coordinator::{AppCoordinator, HomeOverNewTab};

impl NewTabPages {
    pub(crate) fn arm_auto_home_cancel(&mut self, tab: &TabId) -> Arc<AtomicBool> {
        let token = Arc::new(AtomicBool::new(false));
        if let Some(previous) = self
            .auto_home_cancels
            .insert(tab.clone(), Arc::clone(&token))
        {
            previous.store(true, Ordering::Release);
        }
        token
    }

    pub(crate) fn cancel_auto_home(&mut self, tab: &TabId) {
        if let Some(token) = self.auto_home_cancels.remove(tab) {
            token.store(true, Ordering::Release);
        }
    }

    pub(crate) fn clear_auto_home_cancel(&mut self, tab: &TabId, token: &Arc<AtomicBool>) {
        if self
            .auto_home_cancels
            .get(tab)
            .is_some_and(|current| Arc::ptr_eq(current, token))
        {
            self.auto_home_cancels.remove(tab);
        }
    }

    pub(crate) fn retain_auto_home_cancels(&mut self, open: &impl Fn(&TabId) -> bool) {
        self.auto_home_cancels.retain(|tab, token| {
            let keep = open(tab);
            if !keep {
                token.store(true, Ordering::Release);
            }
            keep
        });
    }
}

struct AutoHomeCancelGuard {
    app: Weak<AppCoordinator>,
    tab: TabId,
    cancelled: Arc<AtomicBool>,
}

impl AutoHomeCancelGuard {
    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

impl Drop for AutoHomeCancelGuard {
    fn drop(&mut self) {
        if let Some(app) = self.app.upgrade() {
            app.bridge
                .lock()
                .new_tab_pages
                .clear_auto_home_cancel(&self.tab, &self.cancelled);
        }
    }
}

impl AppCoordinator {
    pub(crate) fn settle_new_tab_page(&self, window: &WindowId, tab: &TabId) {
        let state = self.store().snapshot();
        let Some(listed) = state.tab(tab.as_str()) else {
            return;
        };
        if &listed.window_id != window {
            self.cancel_late_new_tab_page(tab);
            return;
        }
        let profile = &listed.profile_id;
        let place = new_tab_place(&state, Some(window.as_str()), Some(profile));
        let now = self.clock_now();
        let wait = {
            let mut bridge = self.bridge.lock();
            let late = LateHome {
                origin: PendingHomeOrigin::capture(&state, listed),
                consent: crate::counted::token(),
            };
            let pages = &mut bridge.new_tab_pages;
            pages.cancel_waiter(tab);
            pages.book.when_listed(place.as_ref(), late, now)
        };
        match wait {
            ListWait::Ready(late) => self.open_late_new_tab_page(late),
            ListWait::Refused(late) => self.clear_extension_wait(&late.origin.tab),
            ListWait::Waiting { evicted } => {
                if let Some(late) = evicted {
                    self.clear_extension_wait(&late.origin.tab);
                }
                self.arm_new_tab_wait_expiry();
                let _ = self.resolve_profile(profile);
                self.fetch_extensions(profile);
            }
        }
    }

    pub(crate) fn open_pending_new_tab_home(
        &self,
        tab: &TabId,
        engine_tab: ardia_engine::EngineTabId,
    ) {
        let should_open = {
            let mut bridge = self.bridge.lock();
            bridge.tabs.by_left(tab) == Some(&engine_tab)
                && bridge.tab_runtime.get_mut(tab).is_some_and(|runtime| {
                    std::mem::take(&mut runtime.engine.home.pending_auto_home)
                })
        };
        if should_open {
            self.open_new_tab_home_in(tab);
        }
    }

    pub(crate) fn open_new_tab_home_in(&self, tab: &TabId) {
        if let Some(runtime) = self.bridge.lock().tab_runtime.get_mut(tab) {
            runtime.engine.home.pending_auto_home = false;
        }
        let state = self.store().snapshot();
        let Some(listed) = state
            .tab(tab.as_str())
            .filter(|listed| shows_bare_new_tab(listed))
        else {
            return;
        };
        let window = listed.window_id.clone();
        let place = new_tab_place(&state, Some(window.as_str()), Some(&listed.profile_id));
        let choice = self.choose_new_tab_page(&state, place.as_ref());
        let Some(url) = choice.url.clone() else {
            if choice.waits {
                self.dispatch_quietly(Action::UpdatePage {
                    tab: tab.clone(),
                    update: PageUpdate {
                        new_tab_home: Some(Some(NewTabHome::WaitingForExtension)),
                        ..Default::default()
                    },
                });
                self.settle_new_tab_page(&window, tab);
            }
            return;
        };
        let (origin, cancel) = {
            let mut bridge = self.bridge.lock();
            bridge.runtime_mut(tab).consumed_auto_home = true;
            let cancel = bridge.new_tab_pages.arm_auto_home_cancel(tab);
            (PendingHomeOrigin::capture(&state, listed), cancel)
        };
        let cancel_guard = AutoHomeCancelGuard {
            app: self.weak(),
            tab: tab.clone(),
            cancelled: cancel,
        };
        let ask = OpeningAsk {
            url: url.clone(),
            via: "typed",
            window: Some(window),
            tab: Some(tab.clone()),
            profile: Some(listed.profile_id.clone()),
        };
        self.decide_opening_then(ask, move |app, verdict| {
            if cancel_guard.is_cancelled() {
                return;
            }
            drop(cancel_guard);
            let state = app.store().snapshot();
            if !origin.same_origin(&state) {
                return;
            }
            let target = match verdict {
                Some(Opening::Cancel) => {
                    app.cancel_late_new_tab_page(&origin.tab);
                    return;
                }
                Some(Opening::Url(target)) => target,
                None => url,
            };
            let mark = origin.can_hold_home_marker(&state);
            app.finish_new_tab_opening(origin.tab, target, mark.then_some(&choice));
        });
    }

    pub(crate) fn finish_new_tab_opening(
        &self,
        tab: TabId,
        input: String,
        choice: Option<&NewTabChoice>,
    ) {
        let state = self.store().snapshot();
        let choice = choice.filter(|choice| {
            let Some(listed) = state.tab(tab.as_str()) else {
                return false;
            };
            let place = new_tab_place(
                &state,
                Some(listed.window_id.as_str()),
                Some(&listed.profile_id),
            );
            self.bridge
                .lock()
                .new_tab_pages
                .book
                .choice(&state.settings, place.as_ref())
                == **choice
        });
        let over_new_tab = choice
            .is_some()
            .then(|| {
                let engine_tab = self.engine_tab(&tab)?;
                let info = self.engine()?.tab_info(engine_tab).ok()?;
                if info.can_go_back || info.can_go_forward {
                    return None;
                }
                if info.committed_document_count > 0
                    && crate::tab_offers::is_chromium_new_tab_page(&info.committed_url)
                {
                    Some((
                        engine_tab,
                        HomeOverNewTab::Committed(info.committed_document_count),
                    ))
                } else if info.committed_document_count == 0
                    && info.committed_url.is_empty()
                    && crate::tab_offers::is_chromium_new_tab_page(&info.url)
                {
                    Some((engine_tab, HomeOverNewTab::Pending))
                } else {
                    None
                }
            })
            .flatten();
        let opened = passing_gate(|| {
            self.dispatch_action(Action::Navigate {
                tab: tab.clone(),
                input,
            })
        });
        match opened {
            Ok(outcome) if outcome.tab.as_ref() == Some(&tab) => {
                if let Some(choice) = choice {
                    self.note_new_tab_page_opened_with(&tab, choice, over_new_tab);
                }
                return;
            }
            Ok(_) => {}
            Err(problem) => log::debug!("{tab} didn't open its New Tab page: {problem}"),
        }
        self.clear_extension_wait(&tab);
    }

    pub(crate) fn cancel_late_new_tab_page(&self, tab: &TabId) {
        {
            let mut bridge = self.bridge.lock();
            bridge.new_tab_pages.cancel_waiter(tab);
            bridge.new_tab_pages.cancel_auto_home(tab);
            if let Some(runtime) = bridge.tab_runtime.get_mut(tab) {
                runtime.engine.home.pending_auto_home = false;
            }
        }
        self.clear_extension_wait(tab);
    }

    pub(crate) fn clear_extension_wait(&self, tab: &TabId) {
        if self
            .store()
            .snapshot()
            .tab(tab.as_str())
            .is_some_and(|t| t.live.new_tab_home == Some(NewTabHome::WaitingForExtension))
        {
            self.clear_new_tab_home(tab);
        }
    }

    pub(crate) fn read_new_tab_list(
        &self,
        profile: &ProfileId,
        listed: Option<Value>,
        profile_dir: String,
        request: Arc<()>,
    ) {
        let expected_folder =
            crate::reconcile::canonical_profile_folder(&self.store().snapshot(), profile);
        let expected_gen = self.bridge.lock().profile_generation(profile);
        let me = self.weak();
        let profile = profile.clone();
        self.spawn(async move {
            let list = read_new_tab_candidates(listed, profile_dir).await;
            let Some(me) = me.upgrade() else {
                return;
            };
            let current_state = me.store().snapshot();
            if !current_state.profiles.contains_key(&profile)
                || crate::reconcile::canonical_profile_folder(&current_state, &profile)
                    != expected_folder
                || me.bridge.lock().profile_generation(&profile) != expected_gen
            {
                return;
            }
            me.new_tab_list_arrived(profile, list, &request);
        });
    }

    fn new_tab_list_arrived(
        &self,
        profile: ProfileId,
        list: Option<Vec<NewTabCandidate>>,
        request: &Arc<()>,
    ) {
        let now = self.clock_now();
        let (due, expired) = {
            let mut bridge = self.bridge.lock();
            if !bridge.finish_extension_load(&profile, request) {
                return;
            }
            match list {
                Some(list) => bridge.new_tab_pages.book.set_list(profile, list, now),
                None => (Vec::new(), bridge.new_tab_pages.book.drain_expired(now)),
            }
        };
        for late in expired {
            self.clear_extension_wait(&late.origin.tab);
        }
        for late in due {
            self.open_late_new_tab_page(late);
        }
        self.arm_new_tab_wait_expiry();
    }

    fn arm_new_tab_wait_expiry(&self) {
        let due = {
            let mut bridge = self.bridge.lock();
            let Some(deadline) = bridge.new_tab_pages.book.next_deadline() else {
                bridge.new_tab_pages.wait_expiry_due = None;
                return;
            };
            let due = deadline + std::time::Duration::from_nanos(1);
            if bridge
                .new_tab_pages
                .wait_expiry_due
                .is_some_and(|armed| armed <= due)
            {
                return;
            }
            bridge.new_tab_pages.wait_expiry_due = Some(due);
            due
        };
        let me = self.weak();
        let clock = self.clock();
        self.spawn(async move {
            let ok = clock.sleep_until("new-tab-list-wait", due).await.is_ok();
            let Some(me) = me.upgrade() else {
                return;
            };
            if me.is_shutting_down() {
                let mut bridge = me.bridge.lock();
                if bridge.new_tab_pages.wait_expiry_due == Some(due) {
                    bridge.new_tab_pages.wait_expiry_due = None;
                }
                return;
            }
            if !ok {
                let abandoned = {
                    let mut bridge = me.bridge.lock();
                    if bridge.new_tab_pages.wait_expiry_due != Some(due) {
                        return;
                    }
                    bridge.new_tab_pages.wait_expiry_due = None;
                    bridge.new_tab_pages.book.drain_waiters()
                };
                for late in abandoned {
                    me.clear_extension_wait(&late.origin.tab);
                }
                return;
            }
            me.expire_new_tab_waiters(due);
        });
    }

    pub(crate) fn resume_new_tab_wait_expiry(&self) {
        self.prune_expired_new_tab_waiters();
        self.arm_new_tab_wait_expiry();
    }

    pub(crate) fn prune_expired_new_tab_waiters(&self) {
        let now = self.clock_now();
        let expired = self.bridge.lock().new_tab_pages.book.drain_expired(now);
        for late in expired {
            self.clear_extension_wait(&late.origin.tab);
        }
    }

    fn expire_new_tab_waiters(&self, fired: std::time::Instant) {
        let now = self.clock_now();
        let expired = {
            let mut bridge = self.bridge.lock();
            if bridge.new_tab_pages.wait_expiry_due == Some(fired) {
                bridge.new_tab_pages.wait_expiry_due = None;
            }
            bridge.new_tab_pages.book.drain_expired(now)
        };
        for late in expired {
            self.clear_extension_wait(&late.origin.tab);
        }
        self.arm_new_tab_wait_expiry();
    }

    fn open_late_new_tab_page(&self, late: LateHome) {
        let origin = late.origin;
        let state = self.store().snapshot();
        if !origin.same_origin(&state)
            || crate::control_decide::typed_opening_waits(&origin.tab)
            || state
                .window(origin.window.as_str())
                .is_none_or(|w| w.chrome.command_bar.open)
        {
            self.clear_extension_wait(&origin.tab);
            return;
        }
        let place = new_tab_place(&state, Some(origin.window.as_str()), Some(&origin.profile));
        let choice = self
            .bridge
            .lock()
            .new_tab_pages
            .book
            .choice(&state.settings, place.as_ref());
        let Some(url) = choice
            .url
            .clone()
            .filter(|url| !crate::control_decide::is_gated_url(url))
        else {
            self.clear_extension_wait(&origin.tab);
            return;
        };
        if let Some(via) = choice.via {
            ardia_telemetry::counts::add_for(late.consent.as_ref(), via.count_field(), 1);
        }
        let mark = origin.can_hold_home_marker(&state);
        self.finish_new_tab_opening(origin.tab, url, mark.then_some(&choice));
    }
}
