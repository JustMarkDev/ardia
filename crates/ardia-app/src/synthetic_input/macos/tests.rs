use objc2_app_kit::NSEventModifierFlags as Flags;
use serde_json::json;

use super::native_key_flags;
use crate::synthetic_input::{Step, needs_appkit_sequence, parse, parser::keystroke};

#[test]
fn cursor_updates_go_through_appkit() {
    let steps = parse(&json!({ "type": "cursorUpdate" })).unwrap();
    assert_eq!(steps, [Step::CursorUpdate]);
    assert!(steps[0].goes_through_appkit_text_input());
}

#[test]
fn native_scrolls_only_queue_when_no_other_input_needs_to_follow_them() {
    let steps = parse(&json!({ "actions": [
        { "type": "scroll", "native": true, "x": 3, "y": 4, "dy": -20 },
        { "type": "click", "x": 3, "y": 4 },
        { "type": "scroll", "native": true, "x": 3, "y": 4, "dy": 20 }
    ]}))
    .unwrap();
    assert!(needs_appkit_sequence(&steps));
    assert!(needs_appkit_sequence(&steps[..4]));
    assert!(needs_appkit_sequence(&steps[1..]));
    assert!(!needs_appkit_sequence(&steps[1..4]));
    assert!(!needs_appkit_sequence(&[
        steps[0].clone(),
        steps[4].clone()
    ]));
}

#[test]
fn native_keys_carry_appkit_modifier_flags() {
    let steps = crate::synthetic_input::tests::native_key_batch();
    let Step::NativeKey(key) = &steps[0] else {
        panic!("expected a native key");
    };
    assert_eq!(native_key_flags(&key.keystroke), Flags::Option);
    let left = keystroke("ctrl-shift-left").unwrap();
    assert_eq!(
        native_key_flags(&left),
        Flags::Shift | Flags::Control | Flags::NumericPad | Flags::Function
    );
}
