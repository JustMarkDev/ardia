use std::collections::HashSet;
use std::sync::Arc;

use ardia_engine::{BrowserEngine, EngineTabId};
use ardia_state::TabId;
use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;

use super::{AppCoordinator, LeaveState, action_name};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClosingPages {
    pub removed: Vec<TabId>,
    pub unloaded: Vec<TabId>,
}

impl ClosingPages {
    pub fn all(&self) -> Vec<TabId> {
        self.removed.iter().chain(&self.unloaded).cloned().collect()
    }
}

pub(super) fn same_tabs(left: &[TabId], right: &[TabId]) -> bool {
    let left: HashSet<&TabId> = left.iter().collect();
    let right: HashSet<&TabId> = right.iter().collect();
    left == right
}

impl AppCoordinator {
    pub(crate) fn pages_closed_by(&self, action: &Action) -> ClosingPages {
        if let Action::ShareProfileData { profile, with } = action {
            let state = self.store.snapshot();
            if state.profiles.contains_key(profile)
                && state.profiles.contains_key(with)
                && crate::reconcile::canonical_profile_folder(&state, profile)
                    != crate::reconcile::canonical_profile_folder(&state, with)
            {
                let mut unloaded: Vec<TabId> = state
                    .tabs
                    .values()
                    .filter(|tab| {
                        &tab.profile_id == profile
                            || (tab.profile_id.is_incognito()
                                && &tab.profile_id.incognito_original() == profile)
                    })
                    .map(|tab| tab.id.clone())
                    .collect();
                unloaded.sort();
                return ClosingPages {
                    unloaded,
                    ..ClosingPages::default()
                };
            }
            return ClosingPages::default();
        }
        let reloaded_elsewhere: Option<Vec<TabId>> = match action {
            Action::MoveTabToContainer { tab, container } => Some(self.store.read(|s| {
                let Some(moving) = s.tab(tab.as_str()) else {
                    return Vec::new();
                };
                s.tabs
                    .values()
                    .filter(|listed| {
                        listed.profile_id == moving.profile_id
                            && listed.pin_key() == moving.pin_key()
                            && listed.container_id != *container
                    })
                    .map(|listed| listed.id.clone())
                    .collect()
            })),
            Action::DeleteContainer { profile, container } => Some(self.store.read(|s| {
                s.tabs
                    .values()
                    .filter(|listed| {
                        listed.profile_id == *profile
                            && listed.container_id.as_ref() == Some(container)
                    })
                    .map(|listed| listed.id.clone())
                    .collect()
            })),
            _ => None,
        };
        if let Some(mut unloaded) = reloaded_elsewhere {
            unloaded.sort();
            return ClosingPages {
                unloaded,
                ..ClosingPages::default()
            };
        }
        let closes = match action {
            Action::CloseTabs { .. }
            | Action::UnloadTopApp { .. }
            | Action::CloseSyncedTabs { .. }
            | Action::CloseTabsClosedElsewhere { .. }
            | Action::ClearUnpinned { .. }
            | Action::CloseDuplicateTabs { .. }
            | Action::CloseGroup { .. }
            | Action::DeleteGroup { .. } => true,
            Action::SwitchProfile { window, .. } => self.store.read(|s| {
                s.window(window.as_str())
                    .is_some_and(|w| w.kind == WindowKind::LittleArdia)
            }),
            _ => false,
        };
        if !closes {
            return ClosingPages::default();
        }
        let state = self.store.snapshot();
        let Ok((next, _)) = state.reduce(
            action.clone(),
            ardia_state::store::now_ms(),
            self.store.ids(),
        ) else {
            return ClosingPages::default();
        };
        let mut pages = ClosingPages::default();
        for (id, before) in state.tabs.iter() {
            match next.tabs.get(id) {
                None => pages.removed.push(id.clone()),
                Some(after) if !before.is_unloaded() && after.is_unloaded() => {
                    pages.unloaded.push(id.clone())
                }
                Some(_) => {}
            }
        }
        pages.removed.sort();
        pages.unloaded.sort();
        pages
    }

    pub(super) fn ask_before_closing(&self, action: &Action, closing: &ClosingPages) -> bool {
        let all = closing.all();
        if all.is_empty() {
            return false;
        }
        let Some(engine) = self.engine().filter(|engine| engine.is_started()) else {
            return false;
        };
        let live: Vec<(TabId, EngineTabId)> = {
            let bridge = self.bridge.lock();
            all.iter()
                .filter_map(|tab| {
                    bridge
                        .tabs
                        .by_left(tab)
                        .map(|engine_tab| (tab.clone(), *engine_tab))
                })
                .filter(|(_, engine_tab)| {
                    bridge.leave_states.get(engine_tab) != Some(&LeaveState::Confirmed)
                })
                .collect()
        };
        let (prompting, still_asking) = {
            let bridge = self.bridge.lock();
            let state_of = |engine_tab: &EngineTabId| bridge.leave_states.get(engine_tab).copied();
            (
                live.iter()
                    .find(|(_, engine_tab)| state_of(engine_tab) == Some(LeaveState::Prompting))
                    .map(|(tab, _)| tab.clone()),
                live.iter().any(|(_, engine_tab)| {
                    matches!(
                        state_of(engine_tab),
                        Some(LeaveState::Asking | LeaveState::Prompting)
                    )
                }),
            )
        };
        if let Some(tab) = prompting {
            log::info!("{tab} is still asking before it closes, so it comes forward");
            self.dispatch_quietly(Action::ActivateTab { tab });
            self.mark_dirty();
        }
        if still_asking {
            return true;
        }
        let asking: Vec<(TabId, EngineTabId)> = live
            .into_iter()
            .filter(|(_, engine_tab)| {
                engine
                    .tab_info(*engine_tab)
                    .is_ok_and(|info| info.asks_before_leaving)
            })
            .collect();
        if asking.is_empty() {
            return false;
        }
        let fronts = match action {
            Action::SwitchProfile { window, .. } => self.store.read(|s| {
                s.active_tab(window.as_str())
                    .map(|shown| vec![shown.id.clone()])
                    .unwrap_or_default()
            }),
            _ => self.front_tabs(&all),
        };
        {
            let mut bridge = self.bridge.lock();
            bridge.leave_states.extend(
                asking
                    .iter()
                    .map(|(_, engine_tab)| (*engine_tab, LeaveState::Asking)),
            );
            for tab in &all {
                bridge.runtime_mut(tab).closing = true;
            }
        }
        let me = self.weak();
        let action = action.clone();
        let consent = ardia_telemetry::counts::consent_in_scope();
        let all_or_nothing = matches!(
            action,
            Action::SwitchProfile { .. } | Action::ShareProfileData { .. }
        );
        let asked_tabs: HashSet<TabId> = asking.iter().map(|(tab, _)| tab.clone()).collect();
        self.spawn(ardia_telemetry::counts::counting_in(consent, async move {
            let mut staying = Vec::new();
            let mut leaving = Vec::new();
            let mut asking = asking.into_iter();
            while let Some((tab, engine_tab)) = asking.next() {
                if me.upgrade().is_none() {
                    return;
                }
                log::info!("{tab} asks before it closes");
                let reply = engine.ask_before_leaving(engine_tab);
                let answer = reply.await;
                log::info!("{tab} answered {answer:?}");
                let leave = answer.unwrap_or(true);
                let Some(coordinator) = me.upgrade() else {
                    return;
                };
                {
                    let mut bridge = coordinator.bridge.lock();
                    if leave {
                        bridge
                            .leave_states
                            .insert(engine_tab, LeaveState::Confirmed);
                    } else {
                        bridge.leave_states.remove(&engine_tab);
                        if let Some(runtime) = bridge.tab_runtime.get_mut(&tab) {
                            runtime.closing = false;
                        }
                    }
                }
                if leave {
                    leaving.push((tab.clone(), engine_tab));
                    if !all_or_nothing {
                        coordinator.retire_left(&mut leaving, &engine);
                        if !asking.as_slice().is_empty() {
                            coordinator.restore_after_retiring(&tab, &fronts);
                        }
                    }
                } else {
                    staying.push(tab);
                    if all_or_nothing {
                        break;
                    }
                }
            }
            let Some(coordinator) = me.upgrade() else {
                return;
            };
            if all_or_nothing {
                coordinator.restore_fronts(&fronts, &asked_tabs);
            }
            let goes_ahead = staying.is_empty()
                && (!all_or_nothing || coordinator.still_closes_the_same_pages(&action, &all));
            if goes_ahead {
                coordinator.retire_left(&mut leaving, &engine);
            } else {
                let mut bridge = coordinator.bridge.lock();
                for (_, engine_tab) in asking.chain(leaving.drain(..)) {
                    bridge.leave_states.remove(&engine_tab);
                }
            }
            coordinator.finish_closing(action, all, &staying, fronts, &asked_tabs);
        }));
        true
    }

    fn restore_fronts(&self, fronts: &[TabId], asked: &HashSet<TabId>) {
        let state = self.store.snapshot();
        for front in fronts {
            let Some(listed) = state.tab(front.as_str()) else {
                continue;
            };
            let pulled_by_prompt = state
                .active_tab(listed.window_id.as_str())
                .is_some_and(|shown| asked.contains(&shown.id));
            if pulled_by_prompt {
                self.dispatch_quietly(Action::ActivateTab { tab: front.clone() });
            }
        }
    }

    fn restore_after_retiring(&self, retired: &TabId, fronts: &[TabId]) {
        let state = self.store.snapshot();
        let Some(listed) = state.tab(retired.as_str()) else {
            return;
        };
        if state
            .active_tab(listed.window_id.as_str())
            .is_none_or(|shown| shown.id != *retired)
        {
            return;
        }
        let window_id = listed.window_id.as_str();
        let gone = {
            let mut gone: HashSet<_> = self
                .bridge
                .lock()
                .tab_runtime
                .iter()
                .filter(|(_, runtime)| runtime.closing)
                .map(|(tab, _)| tab.clone())
                .collect();
            gone.insert(retired.clone());
            gone
        };
        let replacement = fronts
            .iter()
            .find(|front| {
                !gone.contains(*front)
                    && state
                        .tab(front.as_str())
                        .is_some_and(|tab| tab.window_id.as_str() == window_id && !tab.live.peek)
            })
            .cloned()
            .or_else(|| {
                state.close_successor(&listed.window_id, &listed.profile_id, retired, &gone)
            });
        if let Some(tab) = replacement {
            self.dispatch_quietly(Action::ActivateTab { tab });
            self.mark_dirty();
            if self.is_started() {
                self.reconcile();
            }
        }
    }

    fn still_closes_the_same_pages(&self, action: &Action, asked_about: &[TabId]) -> bool {
        let state = self.store.snapshot();
        let still_listed: Vec<TabId> = asked_about
            .iter()
            .filter(|tab| state.tab(tab.as_str()).is_some())
            .cloned()
            .collect();
        same_tabs(&self.pages_closed_by(action).all(), &still_listed)
    }

    fn retire_left(&self, left: &mut Vec<(TabId, EngineTabId)>, engine: &Arc<dyn BrowserEngine>) {
        for (tab, engine_tab) in left.drain(..) {
            self.retire_engine_tab(&tab, engine_tab, engine);
        }
        self.mark_dirty();
    }

    fn front_tabs(&self, closing: &[TabId]) -> Vec<TabId> {
        let state = self.store.snapshot();
        let mut fronts: Vec<TabId> = Vec::new();
        for tab in closing {
            let front = state
                .tab(tab.as_str())
                .and_then(|listed| state.active_tab(listed.window_id.as_str()))
                .map(|front| front.id.clone());
            if let Some(front) = front
                && !closing.contains(&front)
                && !fronts.contains(&front)
            {
                fronts.push(front);
            }
        }
        fronts
    }

    pub(super) fn finish_closing(
        &self,
        action: Action,
        all: Vec<TabId>,
        staying: &[TabId],
        fronts: Vec<TabId>,
        asked: &HashSet<TabId>,
    ) {
        let state = self.store.snapshot();
        let expected: Vec<TabId> = all
            .iter()
            .filter(|tab| !staying.contains(tab) && state.tab(tab.as_str()).is_some())
            .cloned()
            .collect();
        if !expected.is_empty() {
            if staying.is_empty() {
                self.restore_fronts(&fronts, asked);
            }
            let last_closes_window = matches!(
                action,
                Action::CloseTabs {
                    last_closes_window: true,
                    ..
                }
            );
            let action = self.closing_after_asking(action, &expected, staying, last_closes_window);
            if let Some(action) = action {
                let name = action_name(&action);
                if let Err(problem) =
                    crate::close_warnings::without_warnings(|| self.dispatch_action(action))
                {
                    log::debug!("{name} changed nothing after asking: {problem}");
                }
            }
        }
        {
            let mut bridge = self.bridge.lock();
            for tab in &all {
                if let Some(runtime) = bridge.tab_runtime.get_mut(tab) {
                    runtime.closing = false;
                }
            }
        }
        self.mark_dirty();
    }

    pub(super) fn closing_after_asking(
        &self,
        action: Action,
        expected: &[TabId],
        staying: &[TabId],
        last_closes_window: bool,
    ) -> Option<Action> {
        let keeps_stayers = |candidate: &Action| -> bool {
            self.pages_closed_by(candidate)
                .all()
                .iter()
                .all(|tab| !staying.contains(tab))
        };
        let matches_expected =
            |candidate: &Action| same_tabs(&self.pages_closed_by(candidate).all(), expected);
        if matches!(
            action,
            Action::SwitchProfile { .. }
                | Action::ShareProfileData { .. }
                | Action::MoveTabToContainer { .. }
                | Action::DeleteContainer { .. }
        ) {
            return (staying.is_empty() && matches_expected(&action)).then_some(action);
        }
        let replay = match &action {
            Action::CloseGroup { group } if !staying.is_empty() => {
                self.dispatch_quietly(Action::RemoveFromGroups {
                    tabs: staying.to_vec(),
                });
                Some(Action::CloseGroup {
                    group: group.clone(),
                })
            }
            _ if staying.is_empty() => Some(action),
            _ => None,
        };
        if let Some(replay) =
            replay.filter(|candidate| matches_expected(candidate) && keeps_stayers(candidate))
        {
            return Some(replay);
        }
        let close = |tabs: Vec<TabId>| Action::CloseTabs {
            tabs,
            last_closes_window,
        };
        let everything = close(expected.to_vec());
        if keeps_stayers(&everything) {
            return Some(everything);
        }
        let safe: Vec<TabId> = expected
            .iter()
            .filter(|tab| keeps_stayers(&close(vec![(*tab).clone()])))
            .cloned()
            .collect();
        let safe = close(safe);
        if keeps_stayers(&safe) {
            return Some(safe);
        }
        log::info!(
            "closing the rest would take a page that stayed with it, so nothing more closes"
        );
        None
    }

    pub(super) fn prune_reloads(&self) {
        if !self.bridge.lock().may_have_reloads {
            return;
        }
        let state = self.store.snapshot();
        let mut bridge = self.bridge.lock();
        let mut pending = false;
        for (tab, runtime) in &mut bridge.tab_runtime {
            if runtime.reload_on_bind.is_some() {
                if state.tab(tab.as_str()).is_some_and(|listed| {
                    !listed.page.is_asleep()
                        && !matches!(
                            listed.page.kind,
                            ardia_state::model::PageKind::Frozen { .. }
                        )
                }) {
                    pending = true;
                } else {
                    runtime.reload_on_bind = None;
                }
            }
        }
        bridge.may_have_reloads = pending;
    }

    pub(super) fn retire_unloaded(&self, tabs: &[TabId]) {
        if tabs.is_empty() {
            return;
        }
        let engine = self.engine();
        let state = self.store.snapshot();
        for tab in tabs
            .iter()
            .filter(|tab| state.tab(tab.as_str()).is_some_and(|t| t.is_unloaded()))
        {
            if let Some(runtime) = self.bridge.lock().tab_runtime.get_mut(tab) {
                runtime.engine.pending_restore = None;
                runtime.reload_on_bind = None;
            }
            let chromium = engine.as_ref().zip(self.engine_tab(tab));
            let webkit = self.is_webkit_page(tab);
            if let Some((engine, engine_tab)) = chromium {
                self.retire_engine_tab(tab, engine_tab, engine);
            }
            if webkit {
                self.close_webkit_page(tab);
            }
            if chromium.is_none() && !webkit {
                self.clear_page_media(tab);
            }
        }
    }
}
