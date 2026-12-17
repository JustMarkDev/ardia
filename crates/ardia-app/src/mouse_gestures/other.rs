use serde_json::Value;

use super::{Tracker, tracker};

pub(super) fn install() {}

pub fn shut_down() {
    tracker(Tracker::clear);
}

pub fn cancel() {
    tracker(Tracker::cancel);
}

pub fn driving<R>(run: impl FnOnce() -> R) -> R {
    run()
}

pub(super) fn trail_report() -> Value {
    Value::Null
}
