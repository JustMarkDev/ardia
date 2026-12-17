use std::time::Duration;

use serde_json::{Value, json};

use super::kit::{bad, failed, refused};
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::dev_hot_tokens;
use crate::ipc::ControlError;

const ANSWERS_WITHIN: Duration = Duration::from_secs(5);

pub const METHODS: &[SocketMethod] = &[
    method! {
        "dev.tokens.set", true, Later(set) wait Some(ANSWERS_WITHIN), "{ applied, generation, apply_ms }",
        "Overrides design tokens (spacing, glass, motion, layout metrics, colour roles) in the running app and redraws every window at once, keeping tabs and state (only in a debug build that starts with ARDIA_HOT_RELOAD=1). tokens is a partial patch: a token name or group of names to a number, null to clear one, colors, dark or light to colour roles, and reset true to clear the rest first",
        set_params()
    },
    method! {
        "dev.tokens.reset", true, Later(reset) wait Some(ANSWERS_WITHIN), "{ generation }",
        "Clears every design token override and redraws every window (only in a debug build that starts with ARDIA_HOT_RELOAD=1)",
        empty_params()
    },
    method! {
        "dev.tokens.get", false, Later(get) wait Some(ANSWERS_WITHIN), "{ tokens }",
        "The design token overrides in effect, by name (only in a debug build that starts with ARDIA_HOT_RELOAD=1)",
        empty_params()
    },
];

fn set_params() -> Value {
    json!({ "type": "object", "properties": {
        "tokens": { "type": "object" }
    }, "required": ["tokens"], "additionalProperties": false })
}

fn empty_params() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

pub fn refusal() -> Option<ControlError> {
    (!dev_hot_tokens::enabled()).then(|| refused(dev_hot_tokens::REFUSED))
}

fn on_app(
    done: Done,
    job: impl FnOnce(&mut gpui::App) -> Result<Value, ControlError> + Send + 'static,
) {
    if let Some(problem) = refusal() {
        return done(Err(problem));
    }
    let answer = std::sync::Arc::new(parking_lot::Mutex::new(Some(done)));
    let answered = answer.clone();
    let sent = dev_hot_tokens::on_app(move |cx| {
        if let Some(done) = answered.lock().take() {
            done(job(cx));
        }
    });
    if let Err(problem) = sent
        && let Some(done) = answer.lock().take()
    {
        done(Err(failed(problem)));
    }
}

fn set(_: &AppCoordinator, _: u64, params: Value, done: Done) {
    let tokens = params.get("tokens").cloned().unwrap_or_else(|| json!({}));
    on_app(done, move |cx| {
        dev_hot_tokens::set_now(cx, &tokens).map_err(bad)
    });
}

fn reset(_: &AppCoordinator, _: u64, _: Value, done: Done) {
    on_app(done, |cx| Ok(dev_hot_tokens::reset_now(cx)));
}

fn get(_: &AppCoordinator, _: u64, _: Value, done: Done) {
    on_app(done, |_| {
        Ok(json!({ "tokens": dev_hot_tokens::snapshot() }))
    });
}
