use std::sync::Weak;
use std::time::Duration;

use ardia_state::{BrowserState, ContainerId, ProfileId, TabId, WindowId};
use serde_json::Value;

use super::kit::{failed, no_window, refused};
use crate::control_methods::{eligible_kind, eligible_tab, last_focused_eligible};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const STOPPED: &str =
    "Control was turned off before Ardia made the change, so nothing changed.";

pub const NORMAL: &[&str] = &["normal"];
pub const LITTLE: &[&str] = &["little"];
pub const ANY_WINDOW: &[&str] = &["normal", "little"];

fn shown_id(id: Option<&Value>) -> String {
    match id {
        None => "undefined".into(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) => "null".into(),
        Some(other) => other.to_string(),
    }
}

pub fn tab_of(state: &BrowserState, id: Option<&Value>) -> Result<TabId, ControlError> {
    match id.and_then(Value::as_str) {
        Some(found) if eligible_tab(state, found) => Ok(TabId::new(found)),
        _ => Err(no_window(format!(
            "There's no tab {} the ardia command can use.",
            shown_id(id)
        ))),
    }
}

pub fn window_of(
    state: &BrowserState,
    id: Option<&Value>,
    kinds: &[&str],
) -> Result<WindowId, ControlError> {
    match id.and_then(Value::as_str) {
        Some(found) if eligible_kind(state, found).is_some_and(|kind| kinds.contains(&kind)) => {
            Ok(WindowId::new(found))
        }
        _ => Err(no_window(format!(
            "There's no window {} the ardia command can use.",
            shown_id(id)
        ))),
    }
}

pub fn window_or_focused(
    state: &BrowserState,
    id: Option<&Value>,
    kinds: &[&str],
) -> Result<WindowId, ControlError> {
    if id.is_some_and(|v| !v.is_null()) {
        return window_of(state, id, kinds);
    }
    let fits = |w: &WindowId| eligible_kind(state, w.as_str()).is_some_and(|k| kinds.contains(&k));
    if let Some(focused) = last_focused_eligible(state).filter(fits) {
        return Ok(focused);
    }
    state
        .window_order
        .iter()
        .find(|w| fits(w))
        .cloned()
        .ok_or_else(|| no_window("No window the ardia command can use is open."))
}

pub fn profile_arg(state: &BrowserState, id: Option<&Value>) -> Result<ProfileId, ControlError> {
    match id {
        None | Some(Value::Null) => Ok(ProfileId::new(&state.settings.default_profile_id)),
        Some(Value::String(found))
            if state.profile(found).is_some() && !ProfileId::new(found).is_incognito() =>
        {
            Ok(ProfileId::new(found))
        }
        Some(other) => Err(no_window(format!(
            "There's no profile {}.",
            shown_id(Some(other))
        ))),
    }
}

pub const CONTAINER_TEXT_LIMIT: usize = 200;

pub fn container_arg(
    state: &BrowserState,
    profile: &ProfileId,
    given: Option<&Value>,
) -> Result<Option<ContainerId>, ControlError> {
    let asked = match given {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(text)) => text.trim(),
        Some(other) => {
            return Err(ControlError::new(
                "bad_request",
                format!("container must be a container's id or name, not {other}."),
            ));
        }
    };
    if asked.is_empty() || asked.chars().count() > CONTAINER_TEXT_LIMIT {
        return Err(ControlError::new(
            "bad_request",
            format!(
                "container is a container's id or name, 1 to {CONTAINER_TEXT_LIMIT} characters."
            ),
        ));
    }
    let Some(owner) = state.profile(profile.as_str()) else {
        return Err(ControlError::new(
            "no_window",
            format!("There's no profile {profile}."),
        ));
    };
    if let Some(found) = owner.containers.iter().find(|c| c.id.as_str() == asked) {
        return Ok(Some(found.id.clone()));
    }
    let named: Vec<&ContainerId> = owner
        .containers
        .iter()
        .filter(|c| c.name.trim().to_lowercase() == asked.to_lowercase())
        .map(|c| &c.id)
        .collect();
    match named[..] {
        [one] => Ok(Some(one.clone())),
        [] => Err(ControlError::new(
            "no_window",
            format!(
                "Profile {profile} has no container {asked}; profiles.containers lists its containers."
            ),
        )),
        _ => Err(ControlError::new(
            "bad_request",
            format!(
                "More than one container in profile {profile} is named {asked}; name it by its id (profiles.containers)."
            ),
        )),
    }
}

pub fn expect(ok: bool, message: &str) -> Result<(), ControlError> {
    if ok {
        Ok(())
    } else {
        Err(failed(format!("Ardia didn't do that: {message}")))
    }
}

pub fn openable(value: Option<&Value>) -> Result<Option<String>, ControlError> {
    let Some(text) = value.and_then(Value::as_str) else {
        return Ok(None);
    };
    match super::openable_url(text) {
        Ok(url) if url.is_empty() => Ok(None),
        Ok(url) => Ok(Some(url)),
        Err(problem) => Err(refused(problem)),
    }
}

#[derive(Clone)]
pub struct Serving {
    coordinator: Weak<AppCoordinator>,
    connection: u64,
    method: &'static str,
}

impl Serving {
    pub fn new(coordinator: &AppCoordinator, connection: u64, method: &'static str) -> Self {
        Self {
            coordinator: coordinator.weak(),
            connection,
            method,
        }
    }

    pub fn connection(&self) -> u64 {
        self.connection
    }

    pub fn coordinator(&self) -> Option<std::sync::Arc<AppCoordinator>> {
        self.coordinator.upgrade()
    }

    pub fn serving(&self) -> bool {
        self.coordinator
            .upgrade()
            .is_some_and(|c| c.control_admits(self.connection, self.method).is_ok())
    }

    pub fn still(&self) -> Result<std::sync::Arc<AppCoordinator>, ControlError> {
        match self.coordinator.upgrade() {
            Some(c) if c.control_admits(self.connection, self.method).is_ok() => Ok(c),
            _ => Err(failed(STOPPED)),
        }
    }
}

pub fn timer(after: Duration) -> futures::channel::oneshot::Receiver<()> {
    crate::counted::sleep_under("control socket wait", after)
}

pub const PAGE_BYTE_BUDGET: usize = 512 * 1024;

pub fn within_budget(rows: Vec<Value>) -> Vec<Value> {
    let mut items = Vec::new();
    let mut bytes = 0;
    for row in rows {
        let fitted = crate::control_events::clipped_row(row);
        let size = fitted.to_string().len() + 1;
        if !items.is_empty() && bytes + size > PAGE_BYTE_BUDGET {
            break;
        }
        bytes += size;
        items.push(fitted);
    }
    items
}
