use ardia_engine::{CastDialog, CastSink, EngineEvent, EngineTabId, GlobalCommand, PromptKey};
use ardia_state::Action;
use ardia_state::TabId;
use ardia_state::windows::Popover;
use ardia_ui::host_data::{
    CastDevice, CastDeviceKind, CastDeviceState, CastPanel, HostTopics, cast_mode,
};

use crate::coordinator::AppCoordinator;

pub fn device_of(sink: &CastSink) -> CastDevice {
    CastDevice {
        id: sink.id.clone(),
        name: sink.name.clone(),
        status: sink.status.clone(),
        issue: sink.issue.clone(),
        state: CastDeviceState::parse(&sink.state),
        kind: CastDeviceKind::from_icon(sink.icon),
        modes: sink.modes,
        route_id: sink.route_id.clone(),
    }
}

pub fn panel_of(tab: &TabId, dialog: &CastDialog, screen: bool) -> CastPanel {
    CastPanel {
        tab: Some(tab.clone()),
        dialog_id: dialog.id,
        header: dialog.header.clone(),
        devices: dialog.sinks.iter().map(device_of).collect(),
        permission_rejected: dialog.permission_rejected,
        screen,
    }
}

impl AppCoordinator {
    fn open_cast_dialogs(&self) -> Vec<(Option<EngineTabId>, CastDialog)> {
        self.bridge
            .lock()
            .prompts
            .held()
            .filter_map(|event| match event {
                EngineEvent::CastDialog { tab, dialog } if dialog.open => {
                    Some((*tab, dialog.clone()))
                }
                _ => None,
            })
            .collect()
    }

    fn cast_dialog_for(&self, tab: &TabId) -> Option<CastDialog> {
        let state = self.store.snapshot();
        let window = state.window(state.tab(tab.as_str())?.window_id.as_str())?;
        let Some(Popover::Cast(owner, id)) = &window.chrome.popover else {
            return None;
        };
        if owner != tab {
            return None;
        }
        let engine_tab = self.engine_tab(tab)?;
        self.open_cast_dialogs()
            .into_iter()
            .find(|(owner, dialog)| *owner == Some(engine_tab) && dialog.id == *id)
            .map(|(_, dialog)| dialog)
    }

    pub(crate) fn cast_panel_for(&self, tab: &TabId) -> Option<CastPanel> {
        let dialog = self.cast_dialog_for(tab)?;
        let screen = self.bridge.lock().cast_screens.contains(&dialog.id);
        Some(panel_of(tab, &dialog, screen))
    }

    pub(crate) fn choose_cast_source(&self, tab: &TabId, screen: bool) {
        let Some(dialog) = self.cast_dialog_for(tab) else {
            return;
        };
        let open: Vec<i32> = self
            .open_cast_dialogs()
            .into_iter()
            .map(|(_, dialog)| dialog.id)
            .collect();
        let changed = {
            let mut bridge = self.bridge.lock();
            bridge.cast_screens.retain(|id| open.contains(id));
            if screen {
                bridge.cast_screens.insert(dialog.id)
            } else {
                bridge.cast_screens.remove(&dialog.id)
            }
        };
        if changed {
            self.signal.emit(HostTopics::CAST);
        }
    }

    pub(crate) fn cast_to(&self, tab: &TabId, device: &str) {
        let Some(dialog) = self.cast_dialog_for(tab) else {
            log::debug!("{tab} has no open Cast dialog");
            return;
        };
        let Some(sink) = dialog.sinks.iter().find(|sink| sink.id == device) else {
            log::debug!("{device} isn't in the Cast dialog anymore");
            return;
        };
        let screen = self.bridge.lock().cast_screens.contains(&dialog.id);
        let mode = match cast_mode::click(sink.modes, screen) {
            cast_mode::CastClick::Start(mode) => mode,
            cast_mode::CastClick::ShowScreenSource => {
                self.choose_cast_source(tab, true);
                return;
            }
            cast_mode::CastClick::Nothing => {
                log::debug!("{device} offers no way to cast");
                return;
            }
        };
        let Some(engine) = self.engine() else {
            return;
        };
        if let Err(problem) = engine.start_casting(dialog.id, &sink.id, mode) {
            log::warn!("casting to {device} didn't start: {problem}");
        }
    }

    pub(crate) fn stop_cast(&self, tab: &TabId, device: &str) {
        let Some(dialog) = self.cast_dialog_for(tab) else {
            return;
        };
        let Some(route) = dialog
            .sinks
            .iter()
            .find(|sink| sink.id == device)
            .map(|sink| sink.route_id.clone())
            .filter(|route| !route.is_empty())
        else {
            return;
        };
        let Some(engine) = self.engine() else {
            return;
        };
        if let Err(problem) = engine.stop_casting(dialog.id, &route) {
            log::warn!("casting to {device} didn't stop: {problem}");
        }
    }

    pub(crate) fn update_cast_dialog(
        &self,
        engine_tab: Option<EngineTabId>,
        dialog: &CastDialog,
        event: EngineEvent,
    ) {
        let tab = engine_tab.and_then(|id| self.state_tab(id));
        if dialog.open && tab.is_none() {
            return;
        }
        let key = PromptKey::CastDialog(dialog.id);
        let opened = {
            let mut bridge = self.bridge.lock();
            if dialog.open {
                let first_report = !bridge.prompts.holds(&key);
                bridge.prompts.hold(event);
                first_report
            } else {
                bridge.prompts.release(&key);
                false
            }
        };
        let Some(tab) = tab else {
            return;
        };
        let state = self.store.snapshot();
        let Some(window) = state
            .tab(tab.as_str())
            .and_then(|tab| state.window(tab.window_id.as_str()))
        else {
            return;
        };
        let current = window.chrome.popover.as_ref();
        if opened {
            if !state.tab_is_active_or_peek(window.id.as_str(), &tab) {
                self.close_cast_dialog(dialog.id);
                return;
            }
            self.dispatch_quietly(Action::SetPopover {
                window: window.id.clone(),
                popover: Some(Popover::Cast(tab, dialog.id)),
            });
        } else if !dialog.open
            && matches!(current, Some(Popover::Cast(_, shown)) if *shown == dialog.id)
        {
            self.dispatch_quietly(Action::SetPopover {
                window: window.id.clone(),
                popover: None,
            });
        }
    }

    pub(crate) fn close_cast_dialog(&self, id: i32) {
        let held = self.bridge.lock().prompts.holds(&PromptKey::CastDialog(id));
        if held
            && let Some(engine) = self.engine()
            && let Err(problem) = engine.global(GlobalCommand::CloseCastDialog { dialog_id: id })
        {
            log::debug!("the Cast dialog was already closed: {problem}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinks_become_devices() {
        let sink = CastSink {
            id: "tv".into(),
            name: "Den".into(),
            state: "connected".into(),
            icon: 6,
            modes: 2,
            route_id: "r1".into(),
            issue: "Busy".into(),
            ..CastSink::default()
        };
        let device = device_of(&sink);
        assert_eq!(device.name, "Den");
        assert!(device.casting());
        assert_eq!(device.kind, CastDeviceKind::Display);
        assert_eq!(device.detail(), "Busy");
    }
}
