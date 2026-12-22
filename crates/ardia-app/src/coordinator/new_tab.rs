use ardia_state::WindowId;
use ardia_state::actions::Action;

use super::{AppCoordinator, action_name};

pub(super) fn dispatch_from_ui(app: &AppCoordinator, action: Action) {
    app.note_find_closed(&action);
    app.show_held_windows_clicked_into(&action);
    dispatch(app, action);
}

pub(super) fn dispatch(app: &AppCoordinator, action: Action) {
    if let Action::ActivateTab { tab } = &action {
        crate::launch_journey::note_switch_asked(&app.store.snapshot(), tab);
    }
    let asked_at = ardia_telemetry::ids::now_ms();
    let blank_tab = matches!(&action, Action::NewTab { tab, .. } if tab.url.is_none());
    let name = action_name(&action);
    match app.dispatch_action(action) {
        Ok(outcome) if blank_tab => {
            if let Some(tab) = outcome.tab {
                ardia_telemetry::journeys::begin_new_tab(
                    tab.as_str(),
                    asked_at,
                    ardia_telemetry::ids::now_ms(),
                );
            }
        }
        Ok(_) => {}
        Err(problem) => log::debug!("{name} changed nothing: {problem}"),
    }
}

pub(super) fn dispatch_new_tab(
    app: &AppCoordinator,
    window: WindowId,
    tab: ardia_state::NewTab,
) -> Option<ardia_ui::host::DispatchedNewTab> {
    let asked_at = ardia_telemetry::ids::now_ms();
    let blank_tab = tab.url.is_none();
    match app.dispatch_action(Action::NewTab { window, tab }) {
        Ok(outcome) => {
            if blank_tab && let Some(tab) = &outcome.tab {
                ardia_telemetry::journeys::begin_new_tab(
                    tab.as_str(),
                    asked_at,
                    ardia_telemetry::ids::now_ms(),
                );
            }
            outcome.tab.map(|tab| {
                let pending = app
                    .bridge
                    .lock()
                    .pending_new_tab_openings
                    .remove(&tab)
                    .and_then(|flag| flag.upgrade());
                ardia_ui::host::DispatchedNewTab::new(tab, pending)
            })
        }
        Err(problem) => {
            log::debug!("NewTab changed nothing: {problem}");
            None
        }
    }
}
