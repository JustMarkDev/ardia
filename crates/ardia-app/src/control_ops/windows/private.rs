use std::collections::HashMap;

use ardia_state::actions::Action;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, WindowId};
use serde_json::{Value, json};

use super::super::table::Done;
use super::super::targets::{Serving, expect, openable, profile_arg};
use super::{apply_layout, failed, watch_close};
use crate::control_scope::PerScope;
use crate::coordinator::{AppCoordinator, LeaveState};
use crate::ipc::ControlError;

static PRIVATE_OWNERS: PerScope<HashMap<String, u64>> = PerScope::new();

const PRIVATE_WINDOWS_OFF: &str = "Programs can't open private windows. Turn on Let it open private windows in Settings › Plugins › Command Line (or Let programs open private windows in Settings › Advanced).";
const PRIVATE_OPENED: &str = "cli_private_windows_opened";

pub(super) fn create(
    c: &AppCoordinator,
    connection: u64,
    params: &Value,
) -> Result<Value, ControlError> {
    if params.get("container").is_some_and(|v| !v.is_null()) {
        return Err(ControlError::new(
            "bad_request",
            "A private window has no containers; leave container out.",
        ));
    }
    let state = c.store().snapshot();
    if !state.settings.cli_private_windows {
        return Err(ControlError::new("refused", PRIVATE_WINDOWS_OFF));
    }
    if connection == 0 {
        return Err(ControlError::new(
            "refused",
            "A private window belongs to the connection that opens it, and this call has none.",
        ));
    }
    let profile = profile_arg(&state, params.get("profile"))?;
    let url = openable(params.get("url"))?;
    let outcome = c
        .dispatch_action(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: Some(profile.clone()),
            url,
            frame: None,
        })
        .map_err(failed)?;
    let after = c.store().snapshot();
    let id = outcome.window.filter(|id| {
        after
            .window(id.as_str())
            .is_some_and(|w| w.kind == WindowKind::Incognito)
    });
    expect(id.is_some(), "the private window didn't open.")?;
    let id = id.unwrap_or_else(|| WindowId::new(""));
    PRIVATE_OWNERS.with(|owners| owners.insert(id.to_string(), connection));
    ardia_telemetry::counts::count(PRIVATE_OPENED);
    apply_layout(c, &id, params)?;
    Ok(private_row(&c.store().snapshot(), id.as_str(), &profile))
}

fn private_row(state: &BrowserState, id: &str, profile: &ardia_state::ProfileId) -> Value {
    json!({
        "id": id,
        "kind": "private",
        "private": true,
        "profile": profile.as_str(),
        "tabs": state.window(id).map_or(0, |w| w.tab_ids.len()),
    })
}

fn owned_private(
    state: &BrowserState,
    connection: u64,
    window: Option<&Value>,
) -> Option<WindowId> {
    let asked = window.and_then(Value::as_str)?;
    let owned = connection != 0
        && PRIVATE_OWNERS.with(|owners| owners.get(asked) == Some(&connection))
        && state
            .window(asked)
            .is_some_and(|w| w.kind == WindowKind::Incognito);
    owned.then(|| WindowId::new(asked))
}

fn private_windows_of(connection: u64) -> Vec<WindowId> {
    PRIVATE_OWNERS.with(|owners| {
        let mine: Vec<String> = owners
            .iter()
            .filter(|(_, owner)| **owner == connection)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &mine {
            owners.remove(id);
        }
        mine.into_iter().map(WindowId::new).collect()
    })
}

fn leave_without_asking(c: &AppCoordinator, window: &WindowId) -> Vec<ardia_state::TabId> {
    let tabs = c
        .store()
        .snapshot()
        .window(window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default();
    let mut guard = c.bridge.lock();
    let bridge = &mut *guard;
    bridge.leave_states.extend(
        tabs.iter()
            .filter_map(|tab| bridge.tabs.by_left(tab).copied())
            .map(|page| (page, LeaveState::Confirmed)),
    );
    drop(guard);
    tabs
}

pub fn close_private_windows_of(c: &AppCoordinator, connection: u64) {
    for window in private_windows_of(connection) {
        let open = c
            .store()
            .snapshot()
            .window(window.as_str())
            .is_some_and(|w| w.kind == WindowKind::Incognito);
        if !open {
            continue;
        }
        let tabs = leave_without_asking(c, &window);
        let _ = crate::close_warnings::without_warnings(|| {
            c.dispatch_action(Action::CloseTabs {
                tabs,
                last_closes_window: true,
            })
        });
        if c.store().snapshot().window(window.as_str()).is_some() {
            let _ = crate::close_warnings::without_warnings(|| {
                c.dispatch_action(Action::CloseWindow { window })
            });
        }
    }
}

pub(super) fn close_owned(
    c: &AppCoordinator,
    connection: u64,
    params: &Value,
    done: Done,
) -> Option<Done> {
    let state = c.store().snapshot();
    let Some(window) = owned_private(&state, connection, params.get("window")) else {
        return Some(done);
    };
    let _ = crate::close_warnings::without_warnings(|| {
        c.dispatch_action(Action::CloseWindow {
            window: window.clone(),
        })
    });
    let serving = Serving::new(c, connection, "windows.close");
    let id = window.to_string();
    let forget_once_closed: Done = Box::new(move |answer| {
        if answer.is_ok() {
            PRIVATE_OWNERS.with(|owners| owners.remove(&id));
        }
        done(answer)
    });
    watch_close(c, window, serving, forget_once_closed);
    None
}
