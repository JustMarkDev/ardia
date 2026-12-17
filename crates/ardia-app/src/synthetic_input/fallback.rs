use serde_json::Value;

use super::{NativeScroll, Step};

pub(super) const SUPPORTS_CURSOR_UPDATE: bool = false;

pub(super) fn add_status(_status: &mut Value) {}

pub fn deliver_through_appkit(_window_number: isize, _step: &Step) -> bool {
    false
}

pub fn post_native_scrolls(_window_number: isize, _scrolls: &[NativeScroll]) -> usize {
    0
}
