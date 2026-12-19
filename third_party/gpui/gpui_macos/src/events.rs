use gpui::{
    Capslock, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MousePressureEvent, MouseUpEvent,
    NavigationDirection, PinchEvent, PlatformInput, PressureStage, ScrollDelta, ScrollEvent,
    ScrollPhase, ScrollSource, TouchPhase, point, px,
};

use crate::{
    LMGetKbdType, NSStringExt, TISCopyCurrentKeyboardLayoutInputSource, TISGetInputSourceProperty,
    UCKeyTranslate, convert_mouse_position, kTISPropertyUnicodeKeyLayoutData,
};
use core_foundation::data::{CFDataGetBytePtr, CFDataRef};
use core_graphics::event::CGKeyCode;
use objc2::{msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{
    NSDeleteFunctionKey, NSDownArrowFunctionKey, NSEndFunctionKey, NSEvent, NSEventModifierFlags,
    NSEventPhase, NSEventType, NSF1FunctionKey, NSF2FunctionKey, NSF3FunctionKey, NSF4FunctionKey,
    NSF5FunctionKey, NSF6FunctionKey, NSF7FunctionKey, NSF8FunctionKey, NSF9FunctionKey,
    NSF10FunctionKey, NSF11FunctionKey, NSF12FunctionKey, NSF13FunctionKey, NSF14FunctionKey,
    NSF15FunctionKey, NSF16FunctionKey, NSF17FunctionKey, NSF18FunctionKey, NSF19FunctionKey,
    NSF20FunctionKey, NSF21FunctionKey, NSF22FunctionKey, NSF23FunctionKey, NSF24FunctionKey,
    NSF25FunctionKey, NSF26FunctionKey, NSF27FunctionKey, NSF28FunctionKey, NSF29FunctionKey,
    NSF30FunctionKey, NSF31FunctionKey, NSF32FunctionKey, NSF33FunctionKey, NSF34FunctionKey,
    NSF35FunctionKey, NSHelpFunctionKey, NSHomeFunctionKey, NSLeftArrowFunctionKey,
    NSModeSwitchFunctionKey, NSPageDownFunctionKey, NSPageUpFunctionKey, NSRightArrowFunctionKey,
    NSUpArrowFunctionKey,
};
use objc2_foundation::NSRect;
use std::{cell::RefCell, ffi::c_void, time::Duration};

pub(crate) const ESCAPE_KEY: u16 = 0x1b;

const BACKSPACE_KEY: u32 = 0x7f;
const SPACE_KEY: u32 = b' ' as u32;
const ENTER_KEY: u32 = 0x0d;
const NUMPAD_ENTER_KEY: u32 = 0x03;
const TAB_KEY: u32 = 0x09;
const SHIFT_TAB_KEY: u32 = 0x19;

// Menu key equivalents use different character values than the ones NSEvent
// reports for the same physical keys.
//
// See https://developer.apple.com/documentation/appkit/nsmenuitem/keyequivalent#Discussion
const BACKSPACE_KEY_EQUIVALENT: u32 = 0x08;
const DELETE_KEY_EQUIVALENT: u32 = 0x7f;

pub(crate) fn key_to_menu_equivalent(key: &str) -> &str {
    macro_rules! equivalent {
        ($code:expr) => {{
            const ENCODED: ([u8; 4], usize) = {
                let mut bytes = [0; 4];
                let len = char::from_u32($code).unwrap().encode_utf8(&mut bytes).len();
                (bytes, len)
            };
            std::str::from_utf8(&ENCODED.0[..ENCODED.1]).unwrap()
        }};
    }
    match key {
        "space" => equivalent!(SPACE_KEY),
        "backspace" => equivalent!(BACKSPACE_KEY_EQUIVALENT),
        "escape" => equivalent!(ESCAPE_KEY as u32),
        "up" => equivalent!(NSUpArrowFunctionKey),
        "down" => equivalent!(NSDownArrowFunctionKey),
        "left" => equivalent!(NSLeftArrowFunctionKey),
        "right" => equivalent!(NSRightArrowFunctionKey),
        "pageup" => equivalent!(NSPageUpFunctionKey),
        "pagedown" => equivalent!(NSPageDownFunctionKey),
        "home" => equivalent!(NSHomeFunctionKey),
        "end" => equivalent!(NSEndFunctionKey),
        "delete" => equivalent!(DELETE_KEY_EQUIVALENT),
        "insert" => equivalent!(NSHelpFunctionKey),
        "f1" => equivalent!(NSF1FunctionKey),
        "f2" => equivalent!(NSF2FunctionKey),
        "f3" => equivalent!(NSF3FunctionKey),
        "f4" => equivalent!(NSF4FunctionKey),
        "f5" => equivalent!(NSF5FunctionKey),
        "f6" => equivalent!(NSF6FunctionKey),
        "f7" => equivalent!(NSF7FunctionKey),
        "f8" => equivalent!(NSF8FunctionKey),
        "f9" => equivalent!(NSF9FunctionKey),
        "f10" => equivalent!(NSF10FunctionKey),
        "f11" => equivalent!(NSF11FunctionKey),
        "f12" => equivalent!(NSF12FunctionKey),
        "f13" => equivalent!(NSF13FunctionKey),
        "f14" => equivalent!(NSF14FunctionKey),
        "f15" => equivalent!(NSF15FunctionKey),
        "f16" => equivalent!(NSF16FunctionKey),
        "f17" => equivalent!(NSF17FunctionKey),
        "f18" => equivalent!(NSF18FunctionKey),
        "f19" => equivalent!(NSF19FunctionKey),
        "f20" => equivalent!(NSF20FunctionKey),
        "f21" => equivalent!(NSF21FunctionKey),
        "f22" => equivalent!(NSF22FunctionKey),
        "f23" => equivalent!(NSF23FunctionKey),
        "f24" => equivalent!(NSF24FunctionKey),
        "f25" => equivalent!(NSF25FunctionKey),
        "f26" => equivalent!(NSF26FunctionKey),
        "f27" => equivalent!(NSF27FunctionKey),
        "f28" => equivalent!(NSF28FunctionKey),
        "f29" => equivalent!(NSF29FunctionKey),
        "f30" => equivalent!(NSF30FunctionKey),
        "f31" => equivalent!(NSF31FunctionKey),
        "f32" => equivalent!(NSF32FunctionKey),
        "f33" => equivalent!(NSF33FunctionKey),
        "f34" => equivalent!(NSF34FunctionKey),
        "f35" => equivalent!(NSF35FunctionKey),
        _ => key,
    }
}

fn read_modifiers(native_event: &NSEvent) -> Modifiers {
    modifiers_from_flags(native_event.modifierFlags())
}

fn modifiers_from_flags(modifiers: NSEventModifierFlags) -> Modifiers {
    let control = modifiers.contains(NSEventModifierFlags::Control);
    let alt = modifiers.contains(NSEventModifierFlags::Option);
    let shift = modifiers.contains(NSEventModifierFlags::Shift);
    let command = modifiers.contains(NSEventModifierFlags::Command);
    let function = modifiers.contains(NSEventModifierFlags::Function);

    Modifiers {
        control,
        alt,
        shift,
        platform: command,
        function,
    }
}

fn touch_phase(phase: NSEventPhase) -> TouchPhase {
    match phase {
        NSEventPhase::MayBegin | NSEventPhase::Began => TouchPhase::Started,
        NSEventPhase::Ended => TouchPhase::Ended,
        NSEventPhase::Cancelled => TouchPhase::Cancelled,
        _ => TouchPhase::Moved,
    }
}

fn scroll_phase(phase: NSEventPhase) -> ScrollPhase {
    if phase.contains(NSEventPhase::Cancelled) {
        ScrollPhase::Cancelled
    } else if phase.contains(NSEventPhase::Ended) {
        ScrollPhase::Ended
    } else if phase.contains(NSEventPhase::Began) {
        ScrollPhase::Began
    } else if phase.contains(NSEventPhase::Changed) {
        ScrollPhase::Changed
    } else if phase.contains(NSEventPhase::Stationary) {
        ScrollPhase::Stationary
    } else if phase.contains(NSEventPhase::MayBegin) {
        ScrollPhase::MayBegin
    } else {
        ScrollPhase::None
    }
}

fn timestamp_from_secs(seconds: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(seconds).ok()
}

pub(crate) unsafe fn platform_input_from_native(
    native_event: *mut AnyObject,
    view_frame: Option<NSRect>,
) -> Option<PlatformInput> {
    let native_event_ref = unsafe { native_event.cast::<NSEvent>().as_ref() }?;
    let event_type = native_event_ref.r#type();
    unsafe { platform_input_with_gesture_phase(native_event, event_type, view_frame) }
        .map(|(input, _)| input)
}

pub(crate) unsafe fn platform_input_with_gesture_phase(
    native_event: *mut AnyObject,
    event_type: NSEventType,
    view_frame: Option<NSRect>,
) -> Option<(PlatformInput, Option<crate::GesturePhase>)> {
    unsafe {
        let native_event = native_event.cast::<NSEvent>().as_ref()?;

        match event_type.0 {
            0 | 21 | 32 | 33 | 35 | 36 | 37 => {
                return None;
            }
            _ => {}
        }

        match event_type {
            NSEventType::FlagsChanged => {
                let flags = native_event.modifierFlags();
                Some((
                    PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                        modifiers: modifiers_from_flags(flags),
                        capslock: Capslock {
                            on: flags.contains(NSEventModifierFlags::CapsLock),
                        },
                    }),
                    None,
                ))
            }
            NSEventType::KeyDown => Some((
                PlatformInput::KeyDown(KeyDownEvent {
                    keystroke: parse_keystroke(native_event),
                    is_held: native_event.isARepeat(),
                    prefer_character_input: false,
                }),
                None,
            )),
            NSEventType::KeyUp => Some((
                PlatformInput::KeyUp(KeyUpEvent {
                    keystroke: parse_keystroke(native_event),
                }),
                None,
            )),
            NSEventType::LeftMouseDown
            | NSEventType::RightMouseDown
            | NSEventType::OtherMouseDown => {
                let button = match native_event.buttonNumber() {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Navigate(NavigationDirection::Back),
                    4 => MouseButton::Navigate(NavigationDirection::Forward),
                    _ => return None,
                };
                view_frame.map(|view_frame| {
                    (
                        PlatformInput::MouseDown(MouseDownEvent {
                            button,
                            position: convert_mouse_position(
                                native_event.locationInWindow(),
                                view_frame,
                            ),
                            modifiers: read_modifiers(native_event),
                            click_count: native_event.clickCount() as usize,
                            first_mouse: false,
                        }),
                        None,
                    )
                })
            }
            NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp => {
                let button = match native_event.buttonNumber() {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Navigate(NavigationDirection::Back),
                    4 => MouseButton::Navigate(NavigationDirection::Forward),
                    _ => return None,
                };

                view_frame.map(|view_frame| {
                    (
                        PlatformInput::MouseUp(MouseUpEvent {
                            button,
                            position: convert_mouse_position(
                                native_event.locationInWindow(),
                                view_frame,
                            ),
                            modifiers: read_modifiers(native_event),
                            click_count: native_event.clickCount() as usize,
                        }),
                        None,
                    )
                })
            }
            NSEventType::Pressure => {
                let stage = native_event.stage();
                let pressure = native_event.pressure();

                view_frame.map(|view_frame| {
                    (
                        PlatformInput::MousePressure(MousePressureEvent {
                            stage: match stage {
                                1 => PressureStage::Normal,
                                2 => PressureStage::Force,
                                _ => PressureStage::Zero,
                            },
                            pressure,
                            modifiers: read_modifiers(native_event),
                            position: convert_mouse_position(
                                native_event.locationInWindow(),
                                view_frame,
                            ),
                        }),
                        None,
                    )
                })
            }
            NSEventType::Swipe => {
                let navigation_direction = match native_event.phase() {
                    NSEventPhase::Ended => match native_event.deltaX() {
                        x if x > 0.0 => Some(NavigationDirection::Back),
                        x if x < 0.0 => Some(NavigationDirection::Forward),
                        _ => return None,
                    },
                    _ => return None,
                };

                match navigation_direction {
                    Some(direction) => view_frame.map(|view_frame| {
                        (
                            PlatformInput::MouseDown(MouseDownEvent {
                                button: MouseButton::Navigate(direction),
                                position: convert_mouse_position(
                                    native_event.locationInWindow(),
                                    view_frame,
                                ),
                                modifiers: read_modifiers(native_event),
                                click_count: 1,
                                first_mouse: false,
                            }),
                            None,
                        )
                    }),
                    _ => None,
                }
            }
            NSEventType::Magnify => view_frame.map(|view_frame| {
                let native_phase = native_event.phase();
                let phase = touch_phase(native_phase);

                let magnification = native_event.magnification() as f32;

                (
                    PlatformInput::Pinch(PinchEvent {
                        position: convert_mouse_position(
                            native_event.locationInWindow(),
                            view_frame,
                        ),
                        delta: magnification,
                        modifiers: read_modifiers(native_event),
                        phase,
                        timestamp: timestamp_from_secs(native_event.timestamp()),
                    }),
                    Some(crate::GesturePhase::from_bits(native_phase.0 as u64, 0)),
                )
            }),
            NSEventType::ScrollWheel => view_frame.map(|view_frame| {
                let native_phase = native_event.phase();
                let native_momentum = native_event.momentumPhase();
                let phase = touch_phase(native_phase);

                let raw_data = point(
                    native_event.scrollingDeltaX() as f32,
                    native_event.scrollingDeltaY() as f32,
                );

                let delta = if native_event.hasPreciseScrollingDeltas() {
                    ScrollDelta::Pixels(raw_data.map(px))
                } else {
                    ScrollDelta::Lines(raw_data)
                };

                (
                    PlatformInput::Scroll(ScrollEvent {
                        position: convert_mouse_position(
                            native_event.locationInWindow(),
                            view_frame,
                        ),
                        delta,
                        touch_phase: phase,
                        modifiers: read_modifiers(native_event),
                        source: ScrollSource::Pointer,
                        gesture_phase: scroll_phase(native_phase),
                        momentum_phase: scroll_phase(native_momentum),
                        direction_inverted_from_device: native_event
                            .isDirectionInvertedFromDevice(),
                        timestamp: timestamp_from_secs(native_event.timestamp()),
                    }),
                    Some(crate::GesturePhase::from_bits(
                        native_phase.0 as u64,
                        native_momentum.0 as u64,
                    )),
                )
            }),
            NSEventType::LeftMouseDragged
            | NSEventType::RightMouseDragged
            | NSEventType::OtherMouseDragged => {
                let pressed_button = match native_event.buttonNumber() {
                    0 => MouseButton::Left,
                    1 => MouseButton::Right,
                    2 => MouseButton::Middle,
                    3 => MouseButton::Navigate(NavigationDirection::Back),
                    4 => MouseButton::Navigate(NavigationDirection::Forward),
                    _ => return None,
                };

                view_frame.map(|view_frame| {
                    (
                        PlatformInput::MouseMove(MouseMoveEvent {
                            pressed_button: Some(pressed_button),
                            position: convert_mouse_position(
                                native_event.locationInWindow(),
                                view_frame,
                            ),
                            modifiers: read_modifiers(native_event),
                        }),
                        None,
                    )
                })
            }
            NSEventType::MouseMoved => view_frame.map(|view_frame| {
                (
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: convert_mouse_position(
                            native_event.locationInWindow(),
                            view_frame,
                        ),
                        pressed_button: None,
                        modifiers: read_modifiers(native_event),
                    }),
                    None,
                )
            }),
            NSEventType::MouseExited => view_frame.map(|view_frame| {
                (
                    PlatformInput::MouseExited(MouseExitEvent {
                        position: convert_mouse_position(
                            native_event.locationInWindow(),
                            view_frame,
                        ),

                        pressed_button: None,
                        modifiers: read_modifiers(native_event),
                    }),
                    None,
                )
            }),
            _ => None,
        }
    }
}

fn parse_keystroke(native_event: &NSEvent) -> Keystroke {
    let first_char = unsafe {
        let characters: *mut AnyObject = msg_send![native_event, charactersIgnoringModifiers];
        characters.to_str().chars().next().map(u32::from)
    };
    let mut key_char = None;
    let modifiers = native_event.modifierFlags();

    let control = modifiers.contains(NSEventModifierFlags::Control);
    let alt = modifiers.contains(NSEventModifierFlags::Option);
    let physical_shift = modifiers.contains(NSEventModifierFlags::Shift);
    let mut shift = physical_shift;
    let command = modifiers.contains(NSEventModifierFlags::Command);
    let function = modifiers.contains(NSEventModifierFlags::Function)
        && first_char
            .is_none_or(|ch| !(NSUpArrowFunctionKey..=NSModeSwitchFunctionKey).contains(&ch));

    #[allow(non_upper_case_globals)]
    let key = match first_char {
        Some(SPACE_KEY) => {
            key_char = Some(" ".to_string());
            "space".to_string()
        }
        Some(TAB_KEY) => {
            key_char = Some("\t".to_string());
            "tab".to_string()
        }
        Some(ENTER_KEY) | Some(NUMPAD_ENTER_KEY) => {
            key_char = Some("\n".to_string());
            "enter".to_string()
        }
        Some(BACKSPACE_KEY) => "backspace".to_string(),
        Some(key) if key == u32::from(ESCAPE_KEY) => "escape".to_string(),
        Some(SHIFT_TAB_KEY) => "tab".to_string(),
        Some(NSUpArrowFunctionKey) => "up".to_string(),
        Some(NSDownArrowFunctionKey) => "down".to_string(),
        Some(NSLeftArrowFunctionKey) => "left".to_string(),
        Some(NSRightArrowFunctionKey) => "right".to_string(),
        Some(NSPageUpFunctionKey) => "pageup".to_string(),
        Some(NSPageDownFunctionKey) => "pagedown".to_string(),
        Some(NSHomeFunctionKey) => "home".to_string(),
        Some(NSEndFunctionKey) => "end".to_string(),
        Some(NSDeleteFunctionKey) => "delete".to_string(),
        // Observed Insert==NSHelpFunctionKey not NSInsertFunctionKey.
        Some(NSHelpFunctionKey) => "insert".to_string(),
        Some(NSF1FunctionKey) => "f1".to_string(),
        Some(NSF2FunctionKey) => "f2".to_string(),
        Some(NSF3FunctionKey) => "f3".to_string(),
        Some(NSF4FunctionKey) => "f4".to_string(),
        Some(NSF5FunctionKey) => "f5".to_string(),
        Some(NSF6FunctionKey) => "f6".to_string(),
        Some(NSF7FunctionKey) => "f7".to_string(),
        Some(NSF8FunctionKey) => "f8".to_string(),
        Some(NSF9FunctionKey) => "f9".to_string(),
        Some(NSF10FunctionKey) => "f10".to_string(),
        Some(NSF11FunctionKey) => "f11".to_string(),
        Some(NSF12FunctionKey) => "f12".to_string(),
        Some(NSF13FunctionKey) => "f13".to_string(),
        Some(NSF14FunctionKey) => "f14".to_string(),
        Some(NSF15FunctionKey) => "f15".to_string(),
        Some(NSF16FunctionKey) => "f16".to_string(),
        Some(NSF17FunctionKey) => "f17".to_string(),
        Some(NSF18FunctionKey) => "f18".to_string(),
        Some(NSF19FunctionKey) => "f19".to_string(),
        Some(NSF20FunctionKey) => "f20".to_string(),
        Some(NSF21FunctionKey) => "f21".to_string(),
        Some(NSF22FunctionKey) => "f22".to_string(),
        Some(NSF23FunctionKey) => "f23".to_string(),
        Some(NSF24FunctionKey) => "f24".to_string(),
        Some(NSF25FunctionKey) => "f25".to_string(),
        Some(NSF26FunctionKey) => "f26".to_string(),
        Some(NSF27FunctionKey) => "f27".to_string(),
        Some(NSF28FunctionKey) => "f28".to_string(),
        Some(NSF29FunctionKey) => "f29".to_string(),
        Some(NSF30FunctionKey) => "f30".to_string(),
        Some(NSF31FunctionKey) => "f31".to_string(),
        Some(NSF32FunctionKey) => "f32".to_string(),
        Some(NSF33FunctionKey) => "f33".to_string(),
        Some(NSF34FunctionKey) => "f34".to_string(),
        Some(NSF35FunctionKey) => "f35".to_string(),
        _ => {
            let code = native_event.keyCode();
            KeyboardLayout::with_current(|layout| {
                let translate = |key, mods| {
                    layout
                        .as_ref()
                        .map_or_else(String::new, |layout| layout.translate(key, mods))
                };
                let command_layout = command
                    || layout
                        .as_ref()
                        .is_some_and(|layout| layout.non_ascii_with_ascii_cmd);
                let base = translate(code, if command_layout { CMD_MOD } else { NO_MOD });
                let consume_shift = shift && !base.bytes().all(|c| c.is_ascii_lowercase());
                let key = if consume_shift {
                    shift = false;
                    if command_layout {
                        let both = translate(code, CMD_MOD | SHIFT_MOD);
                        if both != base {
                            both
                        } else if base.bytes().any(|c| c.is_ascii_lowercase()) {
                            base.to_ascii_uppercase()
                        } else {
                            translate(code, SHIFT_MOD)
                        }
                    } else {
                        translate(code, SHIFT_MOD)
                    }
                } else {
                    base
                };

                if !control && !command && !function {
                    key_char = Some(if !alt && !command_layout && !shift {
                        key.clone()
                    } else {
                        let mods = if physical_shift { SHIFT_MOD } else { NO_MOD };
                        translate(code, if alt { mods | OPTION_MOD } else { mods })
                    });
                }
                key
            })
        }
    };

    Keystroke {
        modifiers: Modifiers {
            control,
            alt,
            shift,
            platform: command,
            function,
        },
        key,
        key_char,
        shift_consumed: physical_shift && !shift,
    }
}

const NO_MOD: u32 = 0;
const CMD_MOD: u32 = 1;
const SHIFT_MOD: u32 = 2;
const OPTION_MOD: u32 = 8;

struct KeyboardLayout {
    _source: Retained<AnyObject>,
    data: *const c_void,
    keyboard_type: u32,
    non_ascii_with_ascii_cmd: bool,
}

thread_local! {
    static CACHED_KEYBOARD_LAYOUT: RefCell<Option<Option<KeyboardLayout>>> =
        const { RefCell::new(None) };
}

pub(crate) fn invalidate_keyboard_layout_cache() {
    CACHED_KEYBOARD_LAYOUT.with(|cache| {
        *cache.borrow_mut() = None;
    });
}

impl KeyboardLayout {
    fn with_current<R>(f: impl FnOnce(&Option<Self>) -> R) -> R {
        CACHED_KEYBOARD_LAYOUT.with(|cache| {
            let mut slot = cache.borrow_mut();
            let layout = slot.get_or_insert_with(Self::load_current);
            f(layout)
        })
    }

    fn load_current() -> Option<Self> {
        unsafe {
            let source = Retained::from_raw(TISCopyCurrentKeyboardLayoutInputSource())?;
            let data = TISGetInputSourceProperty(
                Retained::as_ptr(&source).cast_mut(),
                kTISPropertyUnicodeKeyLayoutData as *const c_void,
            ) as CFDataRef;
            if data.is_null() {
                return None;
            }
            let mut layout = Self {
                _source: source,
                data: CFDataGetBytePtr(data).cast(),
                keyboard_type: LMGetKbdType() as u32,
                non_ascii_with_ascii_cmd: false,
            };
            layout.non_ascii_with_ascii_cmd =
                !layout.translates_to_ascii(0, NO_MOD) && layout.translates_to_ascii(0, CMD_MOD);
            Some(layout)
        }
    }

    fn translate_utf16(&self, code: CGKeyCode, modifiers: u32, buffer: &mut [u16; 4]) -> usize {
        const CG_SPACE_KEY: u16 = 49;
        const KEY_ACTION_DOWN: u16 = 0;
        const TRANSLATE_FLAGS: u32 = 0;

        let mut dead_key_state = 0;
        let mut buffer_size: usize = 0;

        unsafe {
            UCKeyTranslate(
                self.data,
                code,
                KEY_ACTION_DOWN,
                modifiers,
                self.keyboard_type,
                TRANSLATE_FLAGS,
                &mut dead_key_state,
                buffer.len(),
                &mut buffer_size as *mut usize,
                buffer.as_mut_ptr(),
            );
            if dead_key_state != 0 {
                UCKeyTranslate(
                    self.data,
                    CG_SPACE_KEY,
                    KEY_ACTION_DOWN,
                    modifiers,
                    self.keyboard_type,
                    TRANSLATE_FLAGS,
                    &mut dead_key_state,
                    buffer.len(),
                    &mut buffer_size as *mut usize,
                    buffer.as_mut_ptr(),
                );
            }
        }
        buffer_size
    }

    fn translates_to_ascii(&self, code: CGKeyCode, modifiers: u32) -> bool {
        let mut buffer = [0u16; 4];
        let len = self.translate_utf16(code, modifiers, &mut buffer);
        buffer[..len].iter().all(|&unit| unit < 0x80)
    }

    fn translate(&self, code: CGKeyCode, modifiers: u32) -> String {
        let mut buffer = [0u16; 4];
        let len = self.translate_utf16(code, modifiers, &mut buffer);
        String::from_utf16(&buffer[..len]).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::{class, rc::autoreleasepool};
    use objc2_foundation::{NSPoint, NSSize};

    #[test]
    fn menu_keys_borrow_named_codes_and_dynamic_text() {
        for (key, code) in [
            ("space", SPACE_KEY),
            ("delete", DELETE_KEY_EQUIVALENT),
            ("backspace", BACKSPACE_KEY_EQUIVALENT),
            ("up", NSUpArrowFunctionKey),
            ("f1", NSF1FunctionKey),
            ("f35", NSF35FunctionKey),
        ] {
            assert_eq!(
                key_to_menu_equivalent(key).chars().collect::<Vec<_>>(),
                [char::from_u32(code).unwrap()]
            );
        }
        let text = String::from("ö");
        assert_eq!(key_to_menu_equivalent(&text).as_ptr(), text.as_ptr());
    }

    const SCROLL_EVENT_UNIT_PIXEL: u32 = 0;

    #[repr(C)]
    struct CGEvent {
        _private: [u8; 0],
    }

    unsafe impl objc2::encode::RefEncode for CGEvent {
        const ENCODING_REF: objc2::encode::Encoding =
            objc2::encode::Encoding::Pointer(&objc2::encode::Encoding::Struct("__CGEvent", &[]));
    }
    const SCROLL_WHEEL_EVENT_SCROLL_PHASE: u32 = 99;
    const SCROLL_WHEEL_EVENT_MOMENTUM_PHASE: u32 = 123;
    const SCROLL_WHEEL_EVENT_DIRECTION_INVERTED: u32 = 137;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateScrollWheelEvent2(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
            wheel2: i32,
            wheel3: i32,
        ) -> *mut CGEvent;
        fn CGEventSetIntegerValueField(event: *mut CGEvent, field: u32, value: i64);
        fn CGEventCreate(source: *const c_void) -> *mut CGEvent;
        fn CGEventSetType(event: *mut CGEvent, event_type: u32);
        fn CGEventSetTimestamp(event: *mut CGEvent, timestamp: u64);
        fn CFRelease(object: *const c_void);
    }

    const MAGNIFY_EVENT_TYPE: u32 = 30;

    unsafe fn native_input(event: *mut CGEvent, timestamp: u64) -> (f64, Option<PlatformInput>) {
        unsafe {
            CGEventSetTimestamp(event, timestamp);
            let native: *mut AnyObject = msg_send![class!(NSEvent), eventWithCGEvent: event];
            CFRelease(event.cast());
            assert!(!native.is_null());
            let native_timestamp: f64 = msg_send![native, timestamp];
            let view_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
            (
                native_timestamp,
                platform_input_from_native(native, Some(view_frame)),
            )
        }
    }

    fn assert_matches_native(timestamp: Option<Duration>, native_timestamp: f64) {
        let timestamp = timestamp.expect("event has a timestamp");
        assert!(native_timestamp > 0.);
        assert!(
            (timestamp.as_secs_f64() - native_timestamp).abs() < 1e-6,
            "{timestamp:?} != {native_timestamp}"
        );
    }

    #[test]
    fn scroll_carries_the_native_timestamp() {
        let read = |timestamp| {
            autoreleasepool(|_| unsafe {
                let event = CGEventCreateScrollWheelEvent2(
                    std::ptr::null(),
                    SCROLL_EVENT_UNIT_PIXEL,
                    1,
                    -3,
                    0,
                    0,
                );
                assert!(!event.is_null());
                match native_input(event, timestamp) {
                    (native, Some(PlatformInput::Scroll(event))) => (event.timestamp, native),
                    (_, other) => panic!("expected a scroll, got {other:?}"),
                }
            })
        };
        let (first, first_native) = read(7_000_000_000);
        let (second, second_native) = read(7_008_333_333);
        assert_matches_native(first, first_native);
        assert_matches_native(second, second_native);
        assert!(second > first);
        let interval = second.unwrap() - first.unwrap();
        assert!(interval.abs_diff(Duration::from_nanos(8_333_333)) < Duration::from_micros(1));
    }

    #[test]
    fn magnify_carries_the_native_timestamp() {
        let read = |timestamp| {
            autoreleasepool(|_| unsafe {
                let event = CGEventCreate(std::ptr::null());
                assert!(!event.is_null());
                CGEventSetType(event, MAGNIFY_EVENT_TYPE);
                match native_input(event, timestamp) {
                    (native, Some(PlatformInput::Pinch(event))) => (event.timestamp, native),
                    (_, other) => panic!("expected a pinch, got {other:?}"),
                }
            })
        };
        let (first, first_native) = read(9_000_000_000);
        let (second, second_native) = read(9_016_000_000);
        assert_matches_native(first, first_native);
        assert_matches_native(second, second_native);
        assert!(second > first);
    }

    const GESTURE_EVENT_TYPE: u32 = 29;
    const GESTURE_SUBTYPE_FIELD: u32 = 110;
    const GESTURE_MAGNIFY_SUBTYPE: i64 = 8;
    const GESTURE_PHASE_FIELD: u32 = 132;

    fn pinch_phase(phase: i64) -> TouchPhase {
        autoreleasepool(|_| unsafe {
            let event = CGEventCreate(std::ptr::null());
            assert!(!event.is_null());
            CGEventSetType(event, GESTURE_EVENT_TYPE);
            CGEventSetIntegerValueField(event, GESTURE_SUBTYPE_FIELD, GESTURE_MAGNIFY_SUBTYPE);
            CGEventSetIntegerValueField(event, GESTURE_PHASE_FIELD, phase);
            match native_input(event, 1_000_000_000) {
                (_, Some(PlatformInput::Pinch(event))) => event.phase,
                (_, other) => panic!("expected a pinch, got {other:?}"),
            }
        })
    }

    #[test]
    fn a_cancelled_pinch_reads_as_cancelled() {
        assert_eq!(
            [1, 2, 8].map(pinch_phase),
            [
                TouchPhase::Started,
                TouchPhase::Moved,
                TouchPhase::Cancelled
            ]
        );
        assert_eq!(pinch_phase(4), TouchPhase::Ended);
    }

    #[test]
    fn invalid_native_timestamps_become_none() {
        assert_eq!(timestamp_from_secs(-1.), None);
        assert_eq!(timestamp_from_secs(f64::NAN), None);
        assert_eq!(timestamp_from_secs(f64::INFINITY), None);
        assert_eq!(timestamp_from_secs(1.5), Some(Duration::from_millis(1500)));
    }

    fn scroll(scroll_phase: i64, momentum_phase: i64, inverted: bool) -> ScrollEvent {
        autoreleasepool(|_| unsafe {
            let event = CGEventCreateScrollWheelEvent2(
                std::ptr::null(),
                SCROLL_EVENT_UNIT_PIXEL,
                2,
                -3,
                4,
                0,
            );
            assert!(!event.is_null());
            CGEventSetIntegerValueField(event, SCROLL_WHEEL_EVENT_SCROLL_PHASE, scroll_phase);
            CGEventSetIntegerValueField(event, SCROLL_WHEEL_EVENT_MOMENTUM_PHASE, momentum_phase);
            CGEventSetIntegerValueField(
                event,
                SCROLL_WHEEL_EVENT_DIRECTION_INVERTED,
                inverted as i64,
            );
            let native: *mut AnyObject = msg_send![class!(NSEvent), eventWithCGEvent: event];
            CFRelease(event.cast());
            let view_frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(800., 600.));
            match platform_input_from_native(native, Some(view_frame)) {
                Some(PlatformInput::Scroll(event)) => event,
                other => panic!("expected a scroll, got {other:?}"),
            }
        })
    }

    #[test]
    fn maps_gesture_and_momentum_phases() {
        let event = scroll(1, 0, false);
        assert_eq!(event.gesture_phase, ScrollPhase::Began);
        assert_eq!(event.momentum_phase, ScrollPhase::None);
        assert_eq!(event.touch_phase, TouchPhase::Started);
        assert!(!event.direction_inverted_from_device);

        assert_eq!(scroll(128, 0, false).gesture_phase, ScrollPhase::MayBegin);
        assert_eq!(scroll(2, 0, false).gesture_phase, ScrollPhase::Changed);
        assert_eq!(scroll(4, 0, false).gesture_phase, ScrollPhase::Ended);
        assert_eq!(scroll(8, 0, false).gesture_phase, ScrollPhase::Cancelled);
        assert_eq!(scroll(4, 0, false).touch_phase, TouchPhase::Ended);
        assert_eq!(scroll(8, 0, false).touch_phase, TouchPhase::Cancelled);
        assert_eq!(scroll(2, 0, false).touch_phase, TouchPhase::Moved);

        for (momentum, expected) in [
            (1, ScrollPhase::Began),
            (2, ScrollPhase::Changed),
            (3, ScrollPhase::Ended),
        ] {
            let event = scroll(0, momentum, false);
            assert_eq!(event.gesture_phase, ScrollPhase::None);
            assert_eq!(event.momentum_phase, expected);
        }
    }

    #[test]
    fn maps_direction_inversion() {
        let event = scroll(2, 0, true);
        assert!(event.direction_inverted_from_device);
        assert!(matches!(event.delta, ScrollDelta::Pixels(_)));
    }

    #[test]
    fn phase_flags_map_to_one_phase() {
        assert_eq!(scroll_phase(NSEventPhase::empty()), ScrollPhase::None);
        assert_eq!(
            scroll_phase(NSEventPhase::Stationary),
            ScrollPhase::Stationary
        );
        assert_eq!(
            scroll_phase(NSEventPhase::Began | NSEventPhase::Changed),
            ScrollPhase::Began
        );
    }
}
