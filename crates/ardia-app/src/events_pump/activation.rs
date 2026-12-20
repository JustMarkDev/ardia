use ardia_engine::{EXTENSION_ACTIVATION, EngineTabId};
use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, WindowId};

use crate::coordinator::{AppCoordinator, LeaveState, ShellEffect};

impl AppCoordinator {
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
