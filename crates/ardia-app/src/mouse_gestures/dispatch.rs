#![cfg(any(test, target_os = "macos"))]

use ardia_state::Action;

use super::{GestureAction, Route, Site, little_target, route};
use crate::coordinator::{AppCoordinator, ShellEffect};

impl AppCoordinator {
    pub(crate) fn run_mouse_gesture(&self, site: &Site, action: GestureAction) -> bool {
        let state = self.store().snapshot();
        let route = route(&state, &site.window, &site.tab, action.command);
        match route {
            Route::Drop => return false,
            Route::Little => {
                let (window, tab) = little_target(site, action.command);
                if let Err(problem) = self.run_command_at(action.command, None, Some(window), tab) {
                    log::debug!("a mouse gesture's {} didn't run: {problem}", action.command);
                    return false;
                }
            }
            Route::Regular { activate, targeted } => {
                if activate
                    && let Err(problem) = self.dispatch_action(Action::ActivateTab {
                        tab: site.tab.clone(),
                    })
                {
                    log::debug!("a mouse gesture couldn't select its pane: {problem}");
                }
                if action.command != "newTab" {
                    if let Err(problem) = self.run_command_at(
                        action.command,
                        None,
                        Some(site.window.clone()),
                        targeted.then(|| site.tab.clone()),
                    ) {
                        log::debug!("a mouse gesture's {} didn't run: {problem}", action.command);
                        return false;
                    }
                } else {
                    self.effect(ShellEffect::RunCommand {
                        window: site.window.clone(),
                        window_number: None,
                        command: action.command.to_owned(),
                        mouse_flags: None,
                    });
                }
            }
        }
        ardia_telemetry::counts::count(action.field);
        true
    }
}
