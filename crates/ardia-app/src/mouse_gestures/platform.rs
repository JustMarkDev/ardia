use serde_json::Value;

use crate::mouse_gestures::{Tracker, tracker};

pub(crate) fn install() {}

pub fn shut_down() {
    tracker(Tracker::clear);
}

pub fn cancel() {
    tracker(Tracker::cancel);
}

pub fn driving<R>(run: impl FnOnce() -> R) -> R {
    run()
}

pub(crate) fn trail_report() -> Value {
    Value::Null
}
