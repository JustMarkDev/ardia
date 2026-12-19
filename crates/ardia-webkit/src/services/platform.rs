use ardia_state::TabId;
use serde_json::Value;

pub fn is_main_frame(_: &TabId, key: &str) -> bool {
    key.is_empty()
}

pub fn forget_frames(_: &TabId) {}

pub fn run(_: &TabId, _: Option<&str>, _: &str, done: Option<Box<dyn FnOnce(Option<Value>)>>) {
    if let Some(done) = done {
        done(None);
    }
}

pub fn page_url(_: &TabId) -> Option<String> {
    None
}

pub fn page_loading(_: &TabId) -> bool {
    false
}
