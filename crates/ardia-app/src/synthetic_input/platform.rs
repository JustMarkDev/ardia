use serde_json::Value;

use crate::synthetic_input::{NativeScroll, Step};

pub(crate) const SUPPORTS_CURSOR_UPDATE: bool = false;

pub(crate) fn needs_mixed_scroll_sequence(_steps: &[Step]) -> bool {
    false
}

pub(crate) fn add_status(_status: &mut Value) {}

pub fn deliver_through_appkit(_window_number: isize, _step: &Step) -> bool {
    false
}

pub fn post_native_scrolls(_window_number: isize, _scrolls: &[NativeScroll]) -> usize {
    0
}

#[cfg(test)]
mod tests {
    use crate::synthetic_input::{needs_appkit_sequence, parse};
    use serde_json::json;

    #[test]
    fn mixed_scrolls_stay_on_the_platform_input_path() {
        let steps = parse(&json!({ "actions": [
            { "type": "scroll", "native": true, "x": 3, "y": 4, "dy": -20 },
            { "type": "click", "x": 3, "y": 4 }
        ]}))
        .unwrap();
        assert!(!needs_appkit_sequence(&steps));
        assert!(needs_appkit_sequence(
            &crate::synthetic_input::tests::native_key_batch()
        ));
    }
}
