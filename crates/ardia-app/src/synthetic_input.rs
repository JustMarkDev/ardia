use gpui::{
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, OperatingSystem, PlatformInput, ScrollDelta, ScrollEvent, TouchPhase, point, px,
};
#[cfg(target_os = "macos")]
use objc2_app_kit::NSEventType;
use serde_json::Value;

#[cfg(target_os = "macos")]
mod native_view;

pub const TEST_INPUT_ENV: &str = "ARDIA_TEST_INPUT";
pub const MAX_STEPS: usize = 256;

pub const SETTINGS_WINDOW: &str = "settings";
pub const ONBOARDING_WINDOW: &str = "onboarding";
pub const RECORDING_PILL_WINDOW: &str = "recording-pill";

pub fn enabled() -> bool {
    std::env::var(TEST_INPUT_ENV).is_ok_and(|value| value == "1")
}

pub fn add_status(status: &mut Value) {
    status["mouseGesture"] = crate::mouse_gestures::test_report();
    #[cfg(target_os = "macos")]
    {
        status["cursorUpdates"] = Value::from(native_view::completed());
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Move {
        x: f32,
        y: f32,
        pressed: Option<MouseButton>,
        modifiers: Modifiers,
    },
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
    pub phase: gpui::ScrollPhase,
    pub momentum: gpui::ScrollPhase,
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

fn scroll_phase(action: &Value, key: &str) -> Result<gpui::ScrollPhase, String> {
    Ok(match action.get(key).and_then(Value::as_str) {
        None | Some("none") => gpui::ScrollPhase::None,
        Some("may_begin" | "mayBegin") => gpui::ScrollPhase::MayBegin,
        Some("began") => gpui::ScrollPhase::Began,
        Some("changed") => gpui::ScrollPhase::Changed,
        Some("ended") => gpui::ScrollPhase::Ended,
        Some("cancelled") => gpui::ScrollPhase::Cancelled,
        Some(other) => return Err(format!("unknown scroll phase {other}")),
    })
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

fn number(action: &Value, key: &str) -> Result<f32, String> {
    action
        .get(key)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && value.abs() <= 100_000.0)
        .map(|value| value as f32)
        .ok_or_else(|| format!("{key} must be a finite number"))
}

fn optional_number(action: &Value, key: &str) -> Result<f32, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(0.0),
        Some(_) => number(action, key),
    }
}

fn button(action: &Value) -> Result<MouseButton, String> {
    match action
        .get("button")
        .and_then(Value::as_str)
        .unwrap_or("left")
    {
        "left" => Ok(MouseButton::Left),
        "right" => Ok(MouseButton::Right),
        "middle" => Ok(MouseButton::Middle),
        other => Err(format!("unknown button {other}")),
    }
}

fn clicks(action: &Value) -> Result<usize, String> {
    match action.get("clicks") {
        None | Some(Value::Null) => Ok(1),
        Some(value) => value
            .as_u64()
            .filter(|count| (1..=3).contains(count))
            .map(|count| count as usize)
            .ok_or_else(|| "clicks must be 1, 2 or 3".to_owned()),
    }
}

fn keystroke(text: &str) -> Result<Keystroke, String> {
    if text.is_empty() || text.len() > 64 {
        return Err("key must be 1-64 characters".to_owned());
    }
    Keystroke::parse_with_os(text, OperatingSystem::Mac).map_err(|problem| problem.to_string())
}

fn typed_keystroke(character: char) -> Keystroke {
    let key = match character {
        ' ' => "space".to_owned(),
        '\n' => "enter".to_owned(),
        '\t' => "tab".to_owned(),
        other => other.to_lowercase().to_string(),
    };
    Keystroke {
        modifiers: Modifiers {
            shift: character.is_uppercase(),
            ..Modifiers::default()
        },
        key,
        key_char: (!matches!(character, '\n' | '\t')).then(|| character.to_string()),
        shift_consumed: false,
    }
}

fn modifiers(action: &Value) -> Result<Modifiers, String> {
    match action.get("mods").and_then(Value::as_str) {
        None | Some("") => Ok(Modifiers::default()),
        Some(mods) => keystroke(&format!("{mods}-a")).map(|parsed| parsed.modifiers),
    }
}

fn parse_action(action: &Value, steps: &mut Vec<Step>) -> Result<(), String> {
    let kind = action
        .get("type")
        .and_then(Value::as_str)
        .ok_or("every action needs a type")?;
    let mods = modifiers(action)?;
    match kind {
        "drag" if action.get("native").and_then(Value::as_bool) == Some(true) => {
            steps.push(Step::NativeMouse(NativeMouse {
                x: number(action, "x")?,
                y: number(action, "y")?,
                button: button(action)?,
                clicks: 1,
                down: true,
                dragged: true,
                modifiers: mods,
            }))
        }
        "move" => steps.push(Step::Move {
            x: number(action, "x")?,
            y: number(action, "y")?,
            pressed: None,
            modifiers: mods,
        }),
        "drag" => steps.push(Step::Move {
            x: number(action, "x")?,
            y: number(action, "y")?,
            pressed: Some(button(action)?),
            modifiers: mods,
        }),
        "down" | "up" | "click" if action.get("native").and_then(Value::as_bool) == Some(true) => {
            let (x, y, button, clicks) = (
                number(action, "x")?,
                number(action, "y")?,
                button(action)?,
                clicks(action)?,
            );
            for count in 1..=clicks {
                if count < clicks && kind != "click" {
                    continue;
                }
                for down in [true, false] {
                    if (down && kind == "up") || (!down && kind == "down") {
                        continue;
                    }
                    steps.push(Step::NativeMouse(NativeMouse {
                        x,
                        y,
                        button,
                        clicks: count,
                        down,
                        dragged: false,
                        modifiers: mods,
                    }));
                }
            }
        }
        "down" | "up" | "click" => {
            let (x, y, button, clicks) = (
                number(action, "x")?,
                number(action, "y")?,
                button(action)?,
                clicks(action)?,
            );
            if kind == "click" {
                steps.push(Step::Move {
                    x,
                    y,
                    pressed: None,
                    modifiers: mods,
                });
            }
            let first = if kind == "click" { 1 } else { clicks };
            for count in first..=clicks {
                if kind != "up" {
                    steps.push(Step::Down {
                        x,
                        y,
                        button,
                        clicks: count,
                        modifiers: mods,
                    });
                }
                if kind != "down" {
                    steps.push(Step::Up {
                        x,
                        y,
                        button,
                        clicks: count,
                        modifiers: mods,
                    });
                }
            }
        }
        "scroll" if action.get("native").and_then(Value::as_bool) == Some(true) => {
            steps.push(Step::NativeScroll(NativeScroll {
                x: number(action, "x")?,
                y: number(action, "y")?,
                dx: optional_number(action, "dx")?,
                dy: optional_number(action, "dy")?,
                phase: scroll_phase(action, "phase")?,
                momentum: scroll_phase(action, "momentum")?,
            }))
        }
        "pinch" => steps.push(Step::Pinch {
            x: number(action, "x")?,
            y: number(action, "y")?,
            delta: optional_number(action, "delta")?.clamp(-1.0, 1.0),
            phase: match action.get("phase").and_then(Value::as_str) {
                Some("began") => TouchPhase::Started,
                None | Some("changed") => TouchPhase::Moved,
                Some("ended") => TouchPhase::Ended,
                Some("cancelled") => TouchPhase::Cancelled,
                Some(other) => return Err(format!("unknown pinch phase {other}")),
            },
        }),
        "scroll" => steps.push(Step::Scroll {
            x: number(action, "x")?,
            y: number(action, "y")?,
            dx: optional_number(action, "dx")?,
            dy: optional_number(action, "dy")?,
            modifiers: mods,
            phase: scroll_phase(action, "phase")?,
        }),
        "key" | "keydown" | "keyup"
            if action.get("native").and_then(Value::as_bool) == Some(true) =>
        {
            let text = action
                .get("key")
                .and_then(Value::as_str)
                .ok_or("key actions need a key")?;
            let parsed = keystroke(text)?;
            if native_key_code(&parsed.key).is_none() {
                return Err(format!("{text} has no native key code"));
            }
            if kind != "keyup" {
                steps.push(Step::NativeKey(NativeKey {
                    keystroke: parsed.clone(),
                    down: true,
                }));
            }
            if kind != "keydown" {
                steps.push(Step::NativeKey(NativeKey {
                    keystroke: parsed,
                    down: false,
                }));
            }
        }
        "insert_text" | "mark_text" => {
            let text = action
                .get("text")
                .and_then(Value::as_str)
                .ok_or("text input needs text")?;
            if text.chars().count() > MAX_STEPS {
                return Err(format!("at most {MAX_STEPS} characters of text input"));
            }
            let replacing = utf16_range(action, "replacing")?;
            steps.push(Step::NativeText(if kind == "insert_text" {
                NativeText::Insert {
                    text: text.to_owned(),
                    replacing,
                }
            } else {
                let length = text.encode_utf16().count();
                let selected = utf16_range(action, "selected")?.unwrap_or((length, 0));
                if !splits_no_character(text, selected) {
                    return Err(
                        "selected must lie inside the marked text on whole characters".to_owned(),
                    );
                }
                NativeText::Mark {
                    text: text.to_owned(),
                    selected,
                    replacing,
                }
            }));
        }
        "unmark_text" => steps.push(Step::NativeText(NativeText::Unmark)),
        "cursorUpdate" if cfg!(target_os = "macos") => steps.push(Step::CursorUpdate),
        "focus_view" => steps.push(Step::FocusGpuiView),
        "key" | "keydown" | "keyup" => {
            let text = action
                .get("key")
                .and_then(Value::as_str)
                .ok_or("key actions need a key")?;
            let parsed = keystroke(text)?;
            if kind != "keyup" {
                steps.push(Step::KeyDown(parsed.clone()));
            }
            if kind != "keydown" {
                steps.push(Step::KeyUp(parsed));
            }
        }
        "text" => {
            let text = action
                .get("text")
                .and_then(Value::as_str)
                .ok_or("text actions need text")?;
            if text.chars().count() > MAX_STEPS / 2 {
                return Err(format!(
                    "at most {} characters per text action",
                    MAX_STEPS / 2
                ));
            }
            for character in text.chars() {
                let typed = typed_keystroke(character);
                steps.push(Step::KeyDown(typed.clone()));
                steps.push(Step::KeyUp(typed));
            }
        }
        other => return Err(format!("unknown input type {other}")),
    }
    Ok(())
}

fn splits_no_character(text: &str, (location, length): (usize, usize)) -> bool {
    let Some(end) = location.checked_add(length) else {
        return false;
    };
    let mut boundaries = vec![0];
    let mut at = 0;
    for c in text.chars() {
        at += c.len_utf16();
        boundaries.push(at);
    }
    boundaries.contains(&location) && boundaries.contains(&end)
}

fn utf16_range(action: &Value, key: &str) -> Result<Option<(usize, usize)>, String> {
    match action.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(pair)) if pair.len() == 2 => {
            let part = |value: &Value| {
                value
                    .as_u64()
                    .filter(|n| *n <= 100_000)
                    .map(|n| n as usize)
                    .ok_or_else(|| format!("{key} must be [location, length]"))
            };
            Ok(Some((part(&pair[0])?, part(&pair[1])?)))
        }
        Some(_) => Err(format!("{key} must be [location, length]")),
    }
}

pub fn native_key_code(key: &str) -> Option<u16> {
    Some(match key {
        "a" => 0,
        "s" => 1,
        "d" => 2,
        "f" => 3,
        "h" => 4,
        "g" => 5,
        "z" => 6,
        "x" => 7,
        "c" => 8,
        "v" => 9,
        "b" => 11,
        "q" => 12,
        "w" => 13,
        "e" => 14,
        "r" => 15,
        "y" => 16,
        "t" => 17,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "=" => 24,
        "9" => 25,
        "7" => 26,
        "-" => 27,
        "8" => 28,
        "0" => 29,
        "]" => 30,
        "o" => 31,
        "u" => 32,
        "[" => 33,
        "i" => 34,
        "p" => 35,
        "enter" => 36,
        "l" => 37,
        "j" => 38,
        "'" => 39,
        "k" => 40,
        ";" => 41,
        "\\" => 42,
        "," => 43,
        "/" => 44,
        "n" => 45,
        "m" => 46,
        "." => 47,
        "tab" => 48,
        "space" => 49,
        "`" => 50,
        "backspace" => 51,
        "escape" => 53,
        "home" => 115,
        "pageup" => 116,
        "delete" => 117,
        "end" => 119,
        "pagedown" => 121,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        _ => return None,
    })
}

#[cfg(any(test, target_os = "macos"))]
fn native_key_characters(keystroke: &Keystroke) -> Option<(String, String)> {
    let m = keystroke.modifiers;
    let special = |code: u32| char::from_u32(code).map(String::from);
    let plain = match keystroke.key.as_str() {
        "backspace" => special(0x7f)?,
        "delete" => special(0xF728)?,
        "up" => special(0xF700)?,
        "down" => special(0xF701)?,
        "left" => special(0xF702)?,
        "right" => special(0xF703)?,
        "home" => special(0xF729)?,
        "end" => special(0xF72B)?,
        "pageup" => special(0xF72C)?,
        "pagedown" => special(0xF72D)?,
        "enter" => "\r".to_owned(),
        "tab" => "\t".to_owned(),
        "escape" => special(0x1b)?,
        "space" => " ".to_owned(),
        other if other.chars().count() == 1 => other.to_owned(),
        _ => return None,
    };
    let ignoring = if m.shift && plain.chars().all(|c| c.is_ascii_lowercase()) {
        plain.to_uppercase()
    } else {
        plain.clone()
    };
    let typed = match plain.chars().next() {
        Some(c) if m.control && c.is_ascii_alphabetic() && plain.len() == 1 => {
            special((c.to_ascii_lowercase() as u32) & 0x1f)?
        }
        _ if m.control && keystroke.key == "space" => special(0)?,
        _ => ignoring.clone(),
    };
    Some((typed, ignoring))
}

#[cfg(target_os = "macos")]
fn modifier_flags(modifiers: Modifiers) -> objc2_app_kit::NSEventModifierFlags {
    use objc2_app_kit::NSEventModifierFlags as Flags;
    let mut flags = Flags::empty();
    for (on, flag) in [
        (modifiers.shift, Flags::Shift),
        (modifiers.control, Flags::Control),
        (modifiers.alt, Flags::Option),
        (modifiers.platform, Flags::Command),
        (modifiers.function, Flags::Function),
    ] {
        if on {
            flags |= flag;
        }
    }
    flags
}

#[cfg(target_os = "macos")]
fn native_key_flags(keystroke: &Keystroke) -> objc2_app_kit::NSEventModifierFlags {
    use objc2_app_kit::NSEventModifierFlags as Flags;
    let mut flags = modifier_flags(keystroke.modifiers);
    if matches!(keystroke.key.as_str(), "up" | "down" | "left" | "right") {
        flags |= Flags::Function | Flags::NumericPad;
    } else if matches!(
        keystroke.key.as_str(),
        "delete" | "home" | "end" | "pageup" | "pagedown"
    ) {
        flags |= Flags::Function;
    }
    flags
}

pub fn parse(params: &Value) -> Result<Vec<Step>, String> {
    let actions: Vec<&Value> = match params.get("actions") {
        Some(Value::Array(actions)) => actions.iter().collect(),
        Some(_) => return Err("actions must be an array".to_owned()),
        None => vec![params],
    };
    let mut steps = Vec::new();
    for action in actions {
        parse_action(action, &mut steps)?;
        if steps.len() > MAX_STEPS {
            return Err(format!("at most {MAX_STEPS} input steps per request"));
        }
    }
    if steps.is_empty() {
        return Err("no input to send".to_owned());
    }
    Ok(steps)
}

#[cfg(target_os = "macos")]
mod event_place {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_core_foundation::CGPoint;
    use objc2_foundation::NSRect;
    use std::ffi::c_void;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSetLocation(event: *mut c_void, location: CGPoint);
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    }
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const std::ffi::c_char) -> *mut c_void;
    }
    const WINDOW_NUMBER: u32 = 51;

    #[derive(Clone, Copy, Debug)]
    pub struct EventPoints {
        pub in_window: CGPoint,
        screen_from_top: CGPoint,
        window_from_top: CGPoint,
    }

    pub fn points(window: &AnyObject, x: f32, y: f32) -> Option<EventPoints> {
        let content: *mut AnyObject = unsafe { msg_send![window, contentView] };
        if content.is_null() {
            return None;
        }
        let bounds: NSRect = unsafe { msg_send![content, bounds] };
        let in_content = CGPoint::new(f64::from(x), bounds.size.height - f64::from(y));
        let in_window: CGPoint = unsafe {
            msg_send![content, convertPoint: in_content, toView: std::ptr::null::<AnyObject>()]
        };
        let screen: CGPoint = unsafe { msg_send![window, convertPointToScreen: in_window] };
        let screens: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSScreen), screens] };
        let main_height = screens
            .and_then(|screens| {
                let first: Option<Retained<AnyObject>> =
                    unsafe { msg_send![&*screens, firstObject] };
                first
            })
            .map(|screen| {
                let frame: NSRect = unsafe { msg_send![&*screen, frame] };
                frame.size.height
            })
            .unwrap_or(0.0);
        let window_frame: NSRect = unsafe { msg_send![window, frame] };
        Some(EventPoints {
            in_window,
            screen_from_top: CGPoint::new(screen.x, main_height - screen.y),
            window_from_top: CGPoint::new(in_window.x, window_frame.size.height - in_window.y),
        })
    }

    pub fn place(event: *mut c_void, points: &EventPoints, window_number: isize) {
        const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
        let set_window_location =
            unsafe { dlsym(RTLD_DEFAULT, c"CGEventSetWindowLocation".as_ptr()) };
        unsafe {
            CGEventSetLocation(event, points.screen_from_top);
            CGEventSetIntegerValueField(event, WINDOW_NUMBER, window_number as i64);
            if !set_window_location.is_null() {
                let set_window_location = std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(*mut c_void, CGPoint),
                >(set_window_location);
                set_window_location(event, points.window_from_top);
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub fn post_native_scrolls(window_number: isize, scrolls: &[NativeScroll]) -> usize {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::c_void;

    #[repr(C)]
    struct CgEventRef([u8; 0]);

    unsafe impl objc2::encode::RefEncode for CgEventRef {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateScrollWheelEvent2(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
            wheel2: i32,
            wheel3: i32,
        ) -> *mut c_void;
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
        fn CGEventSetDoubleValueField(event: *mut c_void, field: u32, value: f64);
        fn CGEventSetTimestamp(event: *mut c_void, timestamp: u64);
    }
    unsafe extern "C" {
        fn clock_gettime_nsec_np(clock: u32) -> u64;
    }
    const CLOCK_UPTIME_RAW: u32 = 8;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }

    const PIXEL_UNITS: u32 = 0;
    const IS_CONTINUOUS: u32 = 88;
    const FIXED_DELTA_Y: u32 = 93;
    const FIXED_DELTA_X: u32 = 94;
    const SCROLL_PHASE: u32 = 99;
    const MOMENTUM_PHASE: u32 = 123;

    fn cg_phase(phase: gpui::ScrollPhase) -> i64 {
        match phase {
            gpui::ScrollPhase::Began => 1,
            gpui::ScrollPhase::Changed => 2,
            gpui::ScrollPhase::Ended => 4,
            gpui::ScrollPhase::Cancelled => 8,
            gpui::ScrollPhase::MayBegin => 128,
            _ => 0,
        }
    }

    fn cg_momentum(phase: gpui::ScrollPhase) -> i64 {
        match phase {
            gpui::ScrollPhase::Began => 1,
            gpui::ScrollPhase::Changed | gpui::ScrollPhase::Stationary => 2,
            gpui::ScrollPhase::Ended | gpui::ScrollPhase::Cancelled => 3,
            _ => 0,
        }
    }

    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let window: Option<Retained<AnyObject>> =
        unsafe { msg_send![app, windowWithWindowNumber: window_number] };
    let Some(window) = window else {
        return 0;
    };
    let mut posted = 0;
    for scroll in scrolls {
        let Some(points) = event_place::points(&window, scroll.x, scroll.y) else {
            continue;
        };
        let event = unsafe {
            CGEventCreateScrollWheelEvent2(
                std::ptr::null(),
                PIXEL_UNITS,
                2,
                scroll.dy.round() as i32,
                scroll.dx.round() as i32,
                0,
            )
        };
        if event.is_null() {
            continue;
        }
        unsafe {
            CGEventSetTimestamp(event, clock_gettime_nsec_np(CLOCK_UPTIME_RAW));
            CGEventSetIntegerValueField(event, IS_CONTINUOUS, 1);
            CGEventSetDoubleValueField(event, FIXED_DELTA_Y, f64::from(scroll.dy));
            CGEventSetDoubleValueField(event, FIXED_DELTA_X, f64::from(scroll.dx));
            CGEventSetIntegerValueField(event, SCROLL_PHASE, cg_phase(scroll.phase));
            CGEventSetIntegerValueField(event, MOMENTUM_PHASE, cg_momentum(scroll.momentum));
        }
        event_place::place(event, &points, window_number);
        let ns_event: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSEvent), eventWithCGEvent: event.cast::<CgEventRef>()] };
        unsafe { CFRelease(event) };
        if let Some(ns_event) = ns_event {
            let _: () = unsafe { msg_send![app, postEvent: &*ns_event, atStart: false] };
            posted += 1;
        }
    }
    posted
}

#[cfg(target_os = "macos")]
pub fn deliver_through_appkit(window_number: isize, step: &Step) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRange, NSString};

    let app: *mut AnyObject = unsafe { msg_send![class!(NSApplication), sharedApplication] };
    let window: Option<Retained<AnyObject>> =
        unsafe { msg_send![app, windowWithWindowNumber: window_number] };
    let Some(window) = window else {
        return false;
    };
    let range = |pair: Option<(usize, usize)>| match pair {
        Some((location, length)) => NSRange::new(location, length),
        None => NSRange::new(usize::MAX >> 1, 0),
    };
    match step {
        Step::NativeKey(NativeKey { keystroke, down }) => {
            let (Some(code), Some((typed, ignoring))) = (
                native_key_code(&keystroke.key),
                native_key_characters(keystroke),
            ) else {
                return false;
            };
            let flags = native_key_flags(keystroke);
            let typed = NSString::from_str(&typed);
            let ignoring = NSString::from_str(&ignoring);
            let timestamp: f64 = unsafe {
                let info: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
                msg_send![info, systemUptime]
            };
            let event: Option<Retained<AnyObject>> = unsafe {
                msg_send![
                    class!(NSEvent),
                    keyEventWithType: if *down { NSEventType::KeyDown } else { NSEventType::KeyUp },
                    location: NSPoint::new(0.0, 0.0),
                    modifierFlags: flags,
                    timestamp: timestamp,
                    windowNumber: window_number,
                    context: std::ptr::null::<AnyObject>(),
                    characters: &*typed,
                    charactersIgnoringModifiers: &*ignoring,
                    isARepeat: false,
                    keyCode: code
                ]
            };
            let Some(event) = event else {
                return false;
            };
            let m = keystroke.modifiers;
            if *down && (m.platform || m.control || m.alt) {
                let performed: Bool = unsafe { msg_send![&*window, performKeyEquivalent: &*event] };
                if performed.as_bool() {
                    return true;
                }
                let menu: *mut AnyObject = unsafe { msg_send![app, mainMenu] };
                if !menu.is_null() {
                    let performed: Bool = unsafe { msg_send![menu, performKeyEquivalent: &*event] };
                    if performed.as_bool() {
                        return true;
                    }
                }
            }
            let _: () = unsafe { msg_send![&*window, sendEvent: &*event] };
            true
        }
        Step::NativeText(text) => {
            let responder: *mut AnyObject = unsafe { msg_send![&*window, firstResponder] };
            if responder.is_null() {
                return false;
            }
            let selector = match text {
                NativeText::Insert { .. } => sel!(insertText:replacementRange:),
                NativeText::Mark { .. } => sel!(setMarkedText:selectedRange:replacementRange:),
                NativeText::Unmark => sel!(unmarkText),
            };
            let answers: Bool = unsafe { msg_send![responder, respondsToSelector: selector] };
            if !answers.as_bool() {
                return false;
            }
            match text {
                NativeText::Insert { text, replacing } => {
                    let text = NSString::from_str(text);
                    let _: () = unsafe {
                        msg_send![responder, insertText: &*text, replacementRange: range(*replacing)]
                    };
                }
                NativeText::Mark {
                    text,
                    selected,
                    replacing,
                } => {
                    let text = NSString::from_str(text);
                    let _: () = unsafe {
                        msg_send![
                            responder,
                            setMarkedText: &*text,
                            selectedRange: range(Some(*selected)),
                            replacementRange: range(*replacing)
                        ]
                    };
                }
                NativeText::Unmark => {
                    let _: () = unsafe { msg_send![responder, unmarkText] };
                }
            }
            true
        }
        Step::CursorUpdate => native_view::cursor_update(&window, window_number),
        Step::FocusGpuiView => native_view::focus_gpui(&window),
        Step::NativeMouse(mouse) => post_native_mouse(&window, window_number, mouse),
        _ => false,
    }
}

#[cfg(target_os = "macos")]
fn post_native_mouse(
    window: &objc2::runtime::AnyObject,
    window_number: isize,
    mouse: &NativeMouse,
) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_core_foundation::CGPoint;
    use std::ffi::c_void;

    #[repr(C)]
    struct CgEventRef([u8; 0]);

    unsafe impl objc2::encode::RefEncode for CgEventRef {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateMouseEvent(
            source: *const c_void,
            kind: u32,
            location: CGPoint,
            button: u32,
        ) -> *mut c_void;
        fn CGEventSetFlags(event: *mut c_void, flags: u64);
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }
    const CLICK_STATE: u32 = 1;
    const BUTTON_NUMBER: u32 = 3;

    let (kind, button) = match (mouse.button, mouse.down) {
        (MouseButton::Right, _) if mouse.dragged => (NSEventType::RightMouseDragged, 1),
        (MouseButton::Middle, _) if mouse.dragged => (NSEventType::OtherMouseDragged, 2),
        _ if mouse.dragged => (NSEventType::LeftMouseDragged, 0),
        (MouseButton::Right, true) => (NSEventType::RightMouseDown, 1),
        (MouseButton::Right, false) => (NSEventType::RightMouseUp, 1),
        (MouseButton::Middle, true) => (NSEventType::OtherMouseDown, 2),
        (MouseButton::Middle, false) => (NSEventType::OtherMouseUp, 2),
        (_, true) => (NSEventType::LeftMouseDown, 0),
        (_, false) => (NSEventType::LeftMouseUp, 0),
    };
    let Some(points) = event_place::points(window, mouse.x, mouse.y) else {
        return false;
    };
    let event = unsafe {
        CGEventCreateMouseEvent(
            std::ptr::null(),
            kind.0 as u32,
            CGPoint::new(0.0, 0.0),
            button,
        )
    };
    if event.is_null() {
        return false;
    }
    unsafe {
        CGEventSetFlags(event, modifier_flags(mouse.modifiers).bits() as u64);
        CGEventSetIntegerValueField(event, CLICK_STATE, mouse.clicks as i64);
        CGEventSetIntegerValueField(event, BUTTON_NUMBER, i64::from(button));
    }
    event_place::place(event, &points, window_number);
    let ns_event: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSEvent), eventWithCGEvent: event.cast::<CgEventRef>()] };
    unsafe { CFRelease(event) };
    let Some(ns_event) = ns_event else {
        return false;
    };
    let button_number: isize = unsafe { msg_send![&*ns_event, buttonNumber] };
    let landed: CGPoint = unsafe { msg_send![&*ns_event, locationInWindow] };
    let off = (landed.x - points.in_window.x)
        .abs()
        .max((landed.y - points.in_window.y).abs());
    if button_number != button as isize || off > 0.5 {
        log::warn!(
            "native click landed at {landed:?} for {:?} (button {button_number})",
            points.in_window
        );
        return false;
    }
    if mouse.button == MouseButton::Right {
        let app: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let Some(app) = app else {
            return false;
        };
        crate::mouse_gestures::driving(|| {
            let _: () = unsafe { msg_send![&*app, sendEvent: &*ns_event] };
        });
        return true;
    }
    let _: () = unsafe { msg_send![window, sendEvent: &*ns_event] };
    true
}

#[cfg(not(target_os = "macos"))]
pub fn deliver_through_appkit(_window_number: isize, _step: &Step) -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn post_native_scrolls(_window_number: isize, _scrolls: &[NativeScroll]) -> usize {
    0
}

#[cfg(test)]
mod tests {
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

    #[test]
    fn a_native_scroll_keeps_its_gesture_and_momentum_phases() {
        let steps = parse(&json!({ "actions": [
            { "type": "scroll", "native": true, "x": 3, "y": 4, "dx": 12, "phase": "began" },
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
                    native_key_flags(keystroke),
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
                native_key_flags(&left),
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
