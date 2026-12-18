use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, point, px,
};
use serde_json::Value;

mod key_codes;
mod parser;
#[cfg(target_os = "macos")]
#[path = "synthetic_input/macos/mod.rs"]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "synthetic_input/fallback.rs"]
mod platform;

pub use parser::parse;
pub use platform::{deliver_through_appkit, post_native_scrolls};

pub const TEST_INPUT_ENV: &str = "ARDIA_TEST_INPUT";
pub const MAX_STEPS: usize = 256;

pub const IMPORT_WINDOW: &str = "import";
pub const SETTINGS_WINDOW: &str = "settings";
pub const ONBOARDING_WINDOW: &str = "onboarding";
pub const RECORDING_PILL_WINDOW: &str = "recording-pill";

pub fn enabled() -> bool {
    std::env::var(TEST_INPUT_ENV).is_ok_and(|value| value == "1")
}

pub fn add_status(status: &mut Value) {
    status["mouseGesture"] = crate::mouse_gestures::test_report();
    platform::add_status(status);
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Move {
        x: f32,
        y: f32,
        pressed: Option<MouseButton>,
        modifiers: Modifiers,
    },
    Leave(f32, f32, Modifiers),
    Down {
        x: f32,
        y: f32,
        button: MouseButton,
        clicks: usize,
        modifiers: Modifiers,
    },
    Up {
        x: f32,
        y: f32,
        button: MouseButton,
        clicks: usize,
        modifiers: Modifiers,
    },
    Scroll {
        x: f32,
        y: f32,
        dx: f32,
        dy: f32,
        modifiers: Modifiers,
        phase: gpui::ScrollPhase,
    },
    NativeScroll(NativeScroll),
    Pinch {
        x: f32,
        y: f32,
        delta: f32,
        phase: TouchPhase,
    },
    KeyDown(Keystroke),
    KeyUp(Keystroke),
    NativeKey(NativeKey),
    NativeText(NativeText),
    NativeMouse(NativeMouse),
    CursorUpdate,
    FocusGpuiView,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeMouse {
    pub x: f32,
    pub y: f32,
    pub button: MouseButton,
    pub clicks: usize,
    pub down: bool,
    pub dragged: bool,
    pub modifiers: Modifiers,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NativeKey {
    pub keystroke: Keystroke,
    pub down: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum NativeText {
    Insert {
        text: String,
        replacing: Option<(usize, usize)>,
    },
    Mark {
        text: String,
        selected: (usize, usize),
        replacing: Option<(usize, usize)>,
    },
    Unmark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeScroll {
    pub x: f32,
    pub y: f32,
    pub dx: f32,
    pub dy: f32,
    pub modifiers: Modifiers,
    pub phase: gpui::ScrollPhase,
    pub momentum: gpui::ScrollPhase,
}

pub(crate) fn needs_appkit_sequence(steps: &[Step]) -> bool {
    steps.iter().any(Step::goes_through_appkit_text_input)
        || (cfg!(target_os = "macos")
            && steps.iter().any(|s| s.native().is_some())
            && steps.iter().any(|s| s.native().is_none()))
}

impl Step {
    pub fn native(&self) -> Option<NativeScroll> {
        match self {
            Step::NativeScroll(scroll) => Some(*scroll),
            _ => None,
        }
    }

    pub fn goes_through_appkit_text_input(&self) -> bool {
        matches!(
            self,
            Step::NativeKey(_)
                | Step::NativeText(_)
                | Step::NativeMouse(_)
                | Step::CursorUpdate
                | Step::FocusGpuiView
        )
    }
}

impl Step {
    pub fn into_platform_input(self) -> PlatformInput {
        match self {
            Step::Move {
                x,
                y,
                pressed,
                modifiers,
            } => PlatformInput::MouseMove(MouseMoveEvent {
                position: point(px(x), px(y)),
                pressed_button: pressed,
                modifiers,
            }),
            Step::Leave(x, y, modifiers) => PlatformInput::MouseExited(gpui::MouseExitEvent {
                position: point(px(x), px(y)),
                pressed_button: None,
                modifiers,
            }),
            Step::Down {
                x,
                y,
                button,
                clicks,
                modifiers,
            } => PlatformInput::MouseDown(MouseDownEvent {
                button,
                position: point(px(x), px(y)),
                modifiers,
                click_count: clicks,
                first_mouse: false,
            }),
            Step::Up {
                x,
                y,
                button,
                clicks,
                modifiers,
            } => PlatformInput::MouseUp(MouseUpEvent {
                button,
                position: point(px(x), px(y)),
                modifiers,
                click_count: clicks,
            }),
            Step::Scroll {
                x,
                y,
                dx,
                dy,
                modifiers,
                phase,
            } => PlatformInput::Scroll(ScrollEvent {
                position: point(px(x), px(y)),
                delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                modifiers,
                touch_phase: match phase {
                    gpui::ScrollPhase::Began | gpui::ScrollPhase::MayBegin => TouchPhase::Started,
                    gpui::ScrollPhase::Ended | gpui::ScrollPhase::Cancelled => TouchPhase::Ended,
                    _ => TouchPhase::Moved,
                },
                gesture_phase: phase,
                ..ScrollEvent::default()
            }),
            Step::NativeScroll(scroll) => PlatformInput::Scroll(ScrollEvent {
                position: point(px(scroll.x), px(scroll.y)),
                delta: ScrollDelta::Pixels(point(px(scroll.dx), px(scroll.dy))),
                modifiers: scroll.modifiers,
                gesture_phase: scroll.phase,
                momentum_phase: scroll.momentum,
                ..ScrollEvent::default()
            }),
            Step::Pinch { x, y, delta, phase } => PlatformInput::Pinch(gpui::PinchEvent {
                position: point(px(x), px(y)),
                delta,
                phase,
                ..gpui::PinchEvent::default()
            }),
            Step::KeyDown(keystroke) => PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }),
            Step::KeyUp(keystroke) => PlatformInput::KeyUp(KeyUpEvent { keystroke }),
            Step::NativeKey(NativeKey { keystroke, down }) => {
                if down {
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke,
                        is_held: false,
                        prefer_character_input: false,
                    })
                } else {
                    PlatformInput::KeyUp(KeyUpEvent { keystroke })
                }
            }
            Step::NativeText(_)
            | Step::NativeMouse(_)
            | Step::CursorUpdate
            | Step::FocusGpuiView => PlatformInput::ModifiersChanged(Default::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::key_codes::{native_key_characters, native_key_code};
    use super::parser::keystroke;
    use super::*;
    use serde_json::json;

    #[cfg(target_os = "macos")]
    #[test]
    fn cursor_updates_go_through_appkit() {
        let steps = parse(&json!({ "type": "cursorUpdate" })).unwrap();
        assert_eq!(steps, [Step::CursorUpdate]);
        assert!(steps[0].goes_through_appkit_text_input());
    }

    #[test]
    fn a_click_moves_then_presses_and_releases() {
        let steps = parse(&json!({ "type": "click", "x": 10, "y": 20, "mods": "cmd" })).unwrap();
        assert_eq!(steps.len(), 3);
        assert!(matches!(
            steps[0],
            Step::Move {
                x: 10.0,
                y: 20.0,
                pressed: None,
                ..
            }
        ));
        match &steps[1] {
            Step::Down {
                button, modifiers, ..
            } => {
                assert_eq!(*button, MouseButton::Left);
                assert!(modifiers.platform);
            }
            other => panic!("expected a press, got {other:?}"),
        }
        assert!(matches!(steps[2], Step::Up { clicks: 1, .. }));
    }

    #[test]
    fn a_double_click_presses_twice_counting_up_like_a_person() {
        let steps = parse(&json!({ "type": "click", "x": 10, "y": 20, "clicks": 2 })).unwrap();
        let counts: Vec<(bool, usize)> = steps
            .iter()
            .filter_map(|step| match step {
                Step::Down { clicks, .. } => Some((true, *clicks)),
                Step::Up { clicks, .. } => Some((false, *clicks)),
                _ => None,
            })
            .collect();
        assert_eq!(counts, [(true, 1), (false, 1), (true, 2), (false, 2)]);
        let pressed = parse(&json!({ "type": "down", "x": 10, "y": 20, "clicks": 2 })).unwrap();
        assert!(matches!(pressed[..], [Step::Down { clicks: 2, .. }]));
    }

    #[cfg(target_os = "macos")]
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
    fn a_native_scroll_keeps_its_gesture_and_momentum_phases() {
        let steps = parse(&json!({ "actions": [
            { "type": "scroll", "native": true, "x": 3, "y": 4, "dx": 12, "phase": "began", "mods": "cmd" },
            { "type": "scroll", "native": true, "x": 3, "y": 4, "dx": 5, "momentum": "changed" },
            { "type": "scroll", "x": 3, "y": 4, "dx": 5, "phase": "mayBegin" }
        ]}))
        .unwrap();
        assert_eq!(
            steps[0].native(),
            Some(NativeScroll {
                x: 3.0,
                y: 4.0,
                dx: 12.0,
                dy: 0.0,
                modifiers: Modifiers::command(),
                phase: gpui::ScrollPhase::Began,
                momentum: gpui::ScrollPhase::None,
            })
        );
        assert_eq!(
            steps[1].native().map(|s| s.momentum),
            Some(gpui::ScrollPhase::Changed)
        );
        assert!(steps[2].native().is_none());
        assert!(parse(&json!({ "type": "scroll", "x": 1, "y": 1, "phase": "sideways" })).is_err());
    }

    #[test]
    fn a_batch_keeps_its_order_and_keys_press_and_release() {
        let steps = parse(&json!({ "actions": [
            { "type": "move", "x": 1, "y": 2 },
            { "type": "key", "key": "escape" },
            { "type": "scroll", "x": 3, "y": 4, "dy": -40 }
        ]}))
        .unwrap();
        assert_eq!(steps.len(), 4);
        assert!(matches!(steps[1], Step::KeyDown(_)));
        assert!(matches!(steps[2], Step::KeyUp(_)));
        assert!(matches!(
            steps[3],
            Step::Scroll {
                dy: -40.0,
                dx: 0.0,
                ..
            }
        ));
    }

    #[test]
    fn typing_text_presses_each_character_with_its_text() {
        let steps = parse(&json!({ "type": "text", "text": "Hi there" })).unwrap();
        assert_eq!(steps.len(), 16);
        match &steps[0] {
            Step::KeyDown(keystroke) => {
                assert_eq!(keystroke.key, "h");
                assert_eq!(keystroke.key_char.as_deref(), Some("H"));
                assert!(keystroke.modifiers.shift);
            }
            other => panic!("expected a key press, got {other:?}"),
        }
        match &steps[4] {
            Step::KeyDown(keystroke) => {
                assert_eq!(keystroke.key, "space");
                assert_eq!(keystroke.key_char.as_deref(), Some(" "));
            }
            other => panic!("expected a key press, got {other:?}"),
        }
        let long: String = "a".repeat(200);
        assert!(parse(&json!({ "type": "text", "text": long })).is_err());
    }

    #[test]
    fn native_keys_carry_appkit_key_codes_and_characters() {
        let steps = parse(&json!({ "actions": [
            { "type": "key", "key": "alt-backspace", "native": true },
            { "type": "insert_text", "text": "\u{65E5}", "replacing": [0, 1] },
            { "type": "mark_text", "text": "\u{306B}" },
            { "type": "unmark_text" },
            { "type": "click", "x": 4, "y": 5, "clicks": 2, "native": true },
            { "type": "focus_view" }
        ]}))
        .unwrap();
        assert_eq!(steps.len(), 10);
        assert!(steps.iter().all(Step::goes_through_appkit_text_input));
        match &steps[0] {
            Step::NativeKey(NativeKey { keystroke, down }) => {
                assert!(*down && keystroke.modifiers.alt);
                assert_eq!(native_key_code(&keystroke.key), Some(51));
                let (typed, ignoring) = native_key_characters(keystroke).unwrap();
                assert_eq!((typed.as_str(), ignoring.as_str()), ("\u{7f}", "\u{7f}"));
                #[cfg(target_os = "macos")]
                assert_eq!(
                    platform::native_key_flags(keystroke),
                    objc2_app_kit::NSEventModifierFlags::Option
                );
            }
            other => panic!("expected a native key, got {other:?}"),
        }
        assert!(matches!(
            &steps[1],
            Step::NativeKey(NativeKey { down: false, .. })
        ));
        assert_eq!(
            steps[2],
            Step::NativeText(NativeText::Insert {
                text: "\u{65E5}".to_owned(),
                replacing: Some((0, 1)),
            })
        );
        assert_eq!(
            steps[3],
            Step::NativeText(NativeText::Mark {
                text: "\u{306B}".to_owned(),
                selected: (1, 0),
                replacing: None,
            })
        );
        let clicks: Vec<(usize, bool)> = steps[5..9]
            .iter()
            .map(|step| match step {
                Step::NativeMouse(mouse) => (mouse.clicks, mouse.down),
                other => panic!("expected a native click, got {other:?}"),
            })
            .collect();
        assert_eq!(clicks, [(1, true), (1, false), (2, true), (2, false)]);
        #[cfg(target_os = "macos")]
        {
            use objc2_app_kit::NSEventModifierFlags as Flags;
            let left = keystroke("ctrl-shift-left").unwrap();
            assert_eq!(
                platform::native_key_flags(&left),
                Flags::Shift | Flags::Control | Flags::NumericPad | Flags::Function
            );
        }
        let ctrl_a = keystroke("ctrl-a").unwrap();
        assert_eq!(native_key_characters(&ctrl_a).unwrap().0, "\u{1}");
        assert!(parse(&json!({ "type": "key", "key": "f13", "native": true })).is_err());
        assert!(parse(&json!({ "type": "mark_text", "text": "x", "selected": [1] })).is_err());
        assert!(parse(&json!({ "type": "mark_text", "text": "ab", "selected": [1, 2] })).is_err());
        assert!(
            parse(&json!({ "type": "mark_text", "text": "\u{1F600}", "selected": [1, 0] }))
                .is_err()
        );
        assert!(
            parse(&json!({ "type": "mark_text", "text": "\u{1F600}", "selected": [2, 0] })).is_ok()
        );
        let shifted = parse(&json!({
            "type": "click", "x": 1, "y": 2, "button": "middle", "mods": "shift", "native": true
        }))
        .unwrap();
        match &shifted[0] {
            Step::NativeMouse(mouse) => {
                assert_eq!(mouse.button, MouseButton::Middle);
                assert!(mouse.modifiers.shift);
            }
            other => panic!("expected a native click, got {other:?}"),
        }
    }

    #[test]
    fn a_native_right_press_drag_and_release_stay_appkit_events_in_order() {
        let steps = parse(&json!({ "actions": [
            { "type": "down", "x": 10, "y": 20, "button": "right", "native": true },
            { "type": "drag", "x": 40, "y": 20, "button": "right", "native": true },
            { "type": "up", "x": 40, "y": 20, "button": "right", "native": true },
            { "type": "drag", "x": 1, "y": 2 },
        ] }))
        .unwrap();
        let native: Vec<(f32, bool, bool)> = steps[..3]
            .iter()
            .map(|step| match step {
                Step::NativeMouse(mouse) => {
                    assert_eq!(mouse.button, MouseButton::Right);
                    (mouse.x, mouse.down, mouse.dragged)
                }
                other => panic!("expected a native mouse event, got {other:?}"),
            })
            .collect();
        assert_eq!(
            native,
            [
                (10.0, true, false),
                (40.0, true, true),
                (40.0, false, false)
            ]
        );
        assert!(steps[..3].iter().all(Step::goes_through_appkit_text_input));
        assert!(matches!(
            steps[3],
            Step::Move {
                pressed: Some(MouseButton::Left),
                ..
            }
        ));
        assert!(parse(&json!({ "type": "drag", "x": "1", "y": 2, "native": true })).is_err());
    }

    #[test]
    fn a_leave_reaches_the_window_as_a_mouse_exit_where_it_says() {
        let steps = parse(&json!({ "type": "leave", "x": -6, "y": 300 })).unwrap();
        assert_eq!(steps, vec![Step::Leave(-6.0, 300.0, Modifiers::none())]);
        let PlatformInput::MouseExited(exit) = steps[0].clone().into_platform_input() else {
            panic!("a leave is a mouse exit");
        };
        assert_eq!(exit.position, point(px(-6.0), px(300.0)));
        assert!(parse(&json!({ "type": "leave", "x": "far", "y": 1 })).is_err());
    }

    #[test]
    fn hostile_input_is_refused() {
        assert!(parse(&json!({ "type": "click", "x": "1", "y": 2 })).is_err());
        let pinch = parse(&json!({ "actions": [
            { "type": "pinch", "x": 5, "y": 6, "phase": "began" },
            { "type": "pinch", "x": 5, "y": 6, "delta": -0.1 },
            { "type": "pinch", "x": 5, "y": 6, "delta": 9, "phase": "ended" },
        ] }))
        .unwrap();
        assert_eq!(
            pinch,
            vec![
                Step::Pinch {
                    x: 5.0,
                    y: 6.0,
                    delta: 0.0,
                    phase: TouchPhase::Started
                },
                Step::Pinch {
                    x: 5.0,
                    y: 6.0,
                    delta: -0.1,
                    phase: TouchPhase::Moved
                },
                Step::Pinch {
                    x: 5.0,
                    y: 6.0,
                    delta: 1.0,
                    phase: TouchPhase::Ended
                },
            ]
        );
        assert!(parse(&json!({ "type": "pinch", "x": 1, "y": 1, "phase": "twist" })).is_err());
        assert!(parse(&json!({ "type": "click", "x": 1e12, "y": 2 })).is_err());
        assert!(parse(&json!({ "type": "click", "x": 1, "y": 2, "clicks": 9 })).is_err());
        assert!(parse(&json!({ "type": "teleport" })).is_err());
        assert!(parse(&json!({ "type": "key", "key": "" })).is_err());
        assert!(parse(&json!({ "actions": "nope" })).is_err());
        let flood: Vec<Value> = (0..200)
            .map(|_| json!({ "type": "click", "x": 1, "y": 1 }))
            .collect();
        assert!(parse(&json!({ "actions": flood })).is_err());
    }
}
