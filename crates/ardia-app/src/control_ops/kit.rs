use std::sync::Arc;
use std::time::Duration;

use ardia_state::BrowserState;
use ardia_state::WindowId;
use ardia_state::tabs::Tab;
use ardia_state::windows::BrowserWindow;
use ardia_ui::Confirmation;
use futures::future::{Either, select};
use serde_json::Value;

use super::targets::{Serving, timer};
use crate::control_methods::{eligible_kind, eligible_tab, last_focused_eligible};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const NORMAL: &[&str] = &["normal"];
pub const ANY_WINDOW: &[&str] = &["normal", "little"];

pub fn shown(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

pub fn now(c: &AppCoordinator) -> Arc<BrowserState> {
    c.store().snapshot()
}

pub fn tab_of(state: &BrowserState, id: Option<&Value>) -> Result<Arc<Tab>, ControlError> {
    id.and_then(Value::as_str)
        .filter(|id| eligible_tab(state, id))
        .and_then(|id| state.tab(id).cloned())
        .ok_or_else(|| {
            no_window(format!(
                "There's no tab {} the ardia command can use.",
                shown(id)
            ))
        })
}

pub fn window_of(
    state: &BrowserState,
    id: Option<&Value>,
    kinds: &[&str],
) -> Result<Arc<BrowserWindow>, ControlError> {
    id.and_then(Value::as_str)
        .filter(|id| eligible_kind(state, id).is_some_and(|k| kinds.contains(&k)))
        .and_then(|id| state.window(id).cloned())
        .ok_or_else(|| {
            no_window(format!(
                "There's no window {} the ardia command can use.",
                shown(id)
            ))
        })
}

pub fn window_or_focused(
    state: &BrowserState,
    id: Option<&Value>,
    kinds: &[&str],
) -> Result<Arc<BrowserWindow>, ControlError> {
    if let Some(id) = id.filter(|v| !v.is_null()) {
        return window_of(state, Some(id), kinds);
    }
    let usable = |w: &str| eligible_kind(state, w).is_some_and(|k| kinds.contains(&k));
    last_focused_eligible(state)
        .filter(|w| usable(w.as_str()))
        .or_else(|| {
            state
                .window_order
                .iter()
                .find(|w| usable(w.as_str()))
                .cloned()
        })
        .and_then(|w| state.window(w.as_str()).cloned())
        .ok_or_else(|| no_window("No window the ardia command can use is open."))
}

pub fn expect(ok: bool, message: impl AsRef<str>) -> Result<(), ControlError> {
    if ok { Ok(()) } else { Err(didnt(message)) }
}

pub fn didnt(message: impl AsRef<str>) -> ControlError {
    ControlError::new(
        "failed",
        format!("Ardia didn't do that: {}", message.as_ref()),
    )
}

pub fn bad(message: impl Into<String>) -> ControlError {
    ControlError::new("bad_request", message)
}

pub fn refused(message: impl Into<String>) -> ControlError {
    ControlError::new("refused", message)
}

pub fn unseen(outcome: impl std::fmt::Display) -> ControlError {
    refused(format!(
        "{outcome}: Ardia asks the user first, and nobody can see that question here (Ardia runs in the background, or the question couldn't be shown)."
    ))
}

pub fn no_window(message: impl Into<String>) -> ControlError {
    ControlError::new("no_window", message)
}

pub fn failed(message: impl Into<String>) -> ControlError {
    ControlError::new("failed", message)
}

pub fn profile_arg(
    state: &BrowserState,
    id: Option<&Value>,
) -> Result<ardia_state::ProfileId, ControlError> {
    let Some(id) = id.filter(|v| !v.is_null()) else {
        return Ok(ardia_state::ProfileId::new(
            state.settings.default_profile_id.as_str(),
        ));
    };
    id.as_str()
        .map(ardia_state::ProfileId::new)
        .filter(|p| state.profiles.contains_key(p) && !p.is_incognito())
        .ok_or_else(|| no_window(format!("There's no profile {}.", shown(Some(id)))))
}

pub const PAGE_BYTE_BUDGET: usize = 512 * 1024;

pub fn page(rows: Vec<Value>, params: &Value) -> Value {
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let total = rows.len();
    let shown = crate::control_ops::targets::within_budget(
        rows.into_iter().skip(offset).take(limit).collect(),
    );
    let next = offset + shown.len();
    serde_json::json!({
        "items": shown,
        "total": total,
        "nextOffset": if next < total { Value::from(next) } else { Value::Null },
    })
}

pub const STOPPED: &str =
    "Control was turned off before Ardia made the change, so nothing changed.";

pub struct EngineTarget {
    pub engine: Arc<dyn ardia_engine::BrowserEngine>,
    pub dir: String,
    pub profile: ardia_state::ProfileId,
}

pub fn engine_target(c: &AppCoordinator, params: &Value) -> Result<EngineTarget, ControlError> {
    let s = now(c);
    let profile = profile_arg(&s, params.get("profile"))?;
    let engine = c
        .engine()
        .ok_or_else(|| failed("The engine isn't running."))?;
    let dir = c.service_profile_dir(&profile).ok_or_else(|| {
        failed(format!(
            "Profile {profile} hasn't loaded yet; open a window in it first."
        ))
    })?;
    Ok(EngineTarget {
        engine,
        dir,
        profile,
    })
}

pub fn later(
    c: &AppCoordinator,
    done: super::table::Done,
    work: impl std::future::Future<Output = Result<Value, ControlError>> + 'static,
) {
    c.spawn(async move { done(work.await) });
}

pub fn act(c: &AppCoordinator, action: ardia_state::Action) -> Result<(), ControlError> {
    c.dispatch_action(action)
        .map(|_| ())
        .map_err(|e| didnt(e.to_string()))
}

pub fn engine_failed(error: impl std::fmt::Display) -> ControlError {
    failed(error.to_string())
}

const CALLER_POLL: Duration = Duration::from_millis(50);

fn still_asking(serving: &Serving) -> Result<Arc<AppCoordinator>, ControlError> {
    let _in_time = crate::request_ticket::admit_write()?;
    serving.still()
}

pub async fn ask_for_caller(
    serving: &Serving,
    window: &WindowId,
    question: Confirmation,
    unseen_outcome: String,
) -> Result<(Arc<AppCoordinator>, bool), ControlError> {
    let mut reply = still_asking(serving)?.ask_in_window_seen(window, question);
    let answer = loop {
        match select(&mut reply, timer(CALLER_POLL)).await {
            Either::Left((answer, _)) => break answer,
            Either::Right((Err(_), _)) => break (&mut reply).await,
            Either::Right((Ok(()), _)) => {
                still_asking(serving)?;
            }
        }
    };
    let coordinator = still_asking(serving)?;
    match answer.ok().flatten() {
        Some(yes) => Ok((coordinator, yes)),
        None => Err(unseen(unseen_outcome)),
    }
}

macro_rules! or_done {
    ($result:expr, $done:ident) => {
        match $result {
            Ok(value) => value,
            Err(error) => return $done(Err(error)),
        }
    };
}

pub(crate) use or_done;
