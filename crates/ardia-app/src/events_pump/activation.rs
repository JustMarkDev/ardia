use ardia_engine::{EXTENSION_ACTIVATION, EngineTabId, EngineWindowId};
use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, WindowId};

use crate::coordinator::{AppCoordinator, LeaveState, ShellEffect};

impl AppCoordinator {
    pub(super) fn on_tab_activated(&self, engine_window: EngineWindowId, tab: EngineTabId) {
        let Some(window) = self.state_window(engine_window) else {
            return;
        };
        let now = self.clock_now();
        let state = self.store.snapshot();
        let chosen = self.state_tab(tab);
        let in_hidden_profile_strip = chosen.as_ref().is_some_and(|chosen| {
            state.window(window.as_str()).is_some_and(|w| {
                state.tab(chosen.as_str()).is_some_and(|t| {
                    crate::reconcile::canonical_profile_folder(&state, &t.profile_id)
                        != crate::reconcile::canonical_profile_folder(&state, &w.profile_id)
                })
            })
        });
        if in_hidden_profile_strip {
            let mut bridge = self.bridge.lock();
            let _ = bridge.strip_follow.take_inserted(tab, now);
            let _ = bridge.strip_follow.is_echo(&window, tab, now);
            return;
        }
        let (chosen, left_closed, trigger) = {
            let mut bridge = self.bridge.lock();
            let previous = bridge.engine_active.insert(window.clone(), tab);
            if previous != Some(tab) {
                self.require_reconcile();
            }
            let inserted = bridge.strip_follow.take_inserted(tab, now);
            if bridge.strip_follow.is_echo(&window, tab, now) || previous == Some(tab) {
                return;
            }
            let Some(previous) = previous else {
                return;
            };
            let left_closed = bridge.strip_follow.awaiting_echo(&window, now)
                || bridge.strip_follow.closing_shown(&window, now)
                || bridge.deferred_activate.contains_key(&window)
                || bridge.closing_tabs.contains(&previous)
                || bridge.tabs.by_right(&previous).is_none();
            let trigger = if inserted {
                crate::strip_follow::Trigger::Insert
            } else {
                crate::strip_follow::Trigger::Activate
            };
            (bridge.tabs.by_right(&tab).cloned(), left_closed, trigger)
        };
        let shown = state.active_tab(window.as_str()).map(|t| t.id.clone());
        let follows = chosen.as_ref().filter(|chosen| {
            !left_closed
                && shown.as_ref() != Some(*chosen)
                && state.window(window.as_str()).is_some_and(|w| {
                    state.tab(chosen.as_str()).is_some_and(|t| {
                        t.window_id == w.id && t.profile_id == w.profile_id && !t.live.peek
                    })
                })
        });
        let Some(chosen) = follows.cloned() else {
            if left_closed || chosen.is_none() {
                self.touch(window);
                self.mark_dirty();
            }
            return;
        };
        if let Some(from) = shown {
            let (judged, keep_click) = {
                let mut bridge = self.bridge.lock();
                let open = bridge.media.pip_kinds.contains_key(&chosen);
                let judged =
                    bridge
                        .strip_follow
                        .judge(&window, &from, &chosen, now, trigger, |_| open);
                let keep_click = !open
                    && bridge
                        .strip_follow
                        .undoes_click(&window, &from, &chosen, now);
                (judged, keep_click)
            };
            if let Some(bounce) = judged {
                bounce.count();
                let judged = bounce.judged;
                log::warn!(
                    "Chromium's tab strip selected {} right after a switch ({judged:?})",
                    if matches!(judged, crate::strip_follow::Judged::Elsewhere) {
                        "another tab"
                    } else {
                        "the tab the user had just left"
                    }
                );
            }
            if keep_click
                && !state
                    .split_of(from.as_str())
                    .is_some_and(|split| split.contains(chosen.as_str()))
            {
                self.touch(window);
                self.mark_dirty();
                return;
            }
        }
        self.dispatch_quietly(Action::ActivateTab { tab: chosen });
        self.mark_dirty();
    }

    pub(super) fn on_activation_requested(&self, engine_tab: EngineTabId, reason: &str) {
        if reason != EXTENSION_ACTIVATION {
            let mut bridge = self.bridge.lock();
            if bridge.leave_states.get(&engine_tab) == Some(&LeaveState::Asking) {
                bridge
                    .leave_states
                    .insert(engine_tab, LeaveState::Prompting);
            }
        }
        let Some(tab) = self.state_tab(engine_tab) else {
            return;
        };
        let window = self.window_of(&tab);
        let switches = window.as_ref().is_some_and(|window| {
            self.store.read(|state| {
                state
                    .active_tab(window.as_str())
                    .is_none_or(|active| active.id != tab)
            })
        });
        if reason == "page" && switches {
            ardia_telemetry::counts::count("engine_page_activations");
        }
        self.dispatch_quietly(Action::ActivateTab { tab });
        if reason == EXTENSION_ACTIVATION {
            ardia_telemetry::counts::count("extension_tab_activations");
        } else if let Some(window) = window {
            if !self.store.read(|state| focused_already(state, &window)) {
                self.dispatch_quietly(Action::FocusWindow {
                    window: window.clone(),
                });
            }
            self.effect(ShellEffect::FocusWindow { window });
        }
    }
}

fn focused_already(state: &BrowserState, window: &WindowId) -> bool {
    state.focus_order.first() == Some(window)
        && state.window(window.as_str()).is_some_and(|listed| {
            listed.kind != WindowKind::Main
                || listed.profile_id.is_incognito()
                || state.last_profile_id.as_ref() == Some(&listed.profile_id)
        })
}
