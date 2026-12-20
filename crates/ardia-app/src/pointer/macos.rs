use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};

use crate::pointer::{PointerButton, PointerKey, PointerKeys, PointerPhase};

pub fn keys_of(flags: NSEventModifierFlags) -> PointerKeys {
    PointerKeys::of(|key| {
        flags.contains(match key {
            PointerKey::Shift => NSEventModifierFlags::Shift,
            PointerKey::Alt => NSEventModifierFlags::Option,
            PointerKey::Platform => NSEventModifierFlags::Command,
            PointerKey::Control => NSEventModifierFlags::Control,
        })
    })
}

pub fn phase_of(kind: NSEventType) -> Option<PointerPhase> {
    match kind {
        NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown => {
            Some(PointerPhase::Down)
        }
        NSEventType::LeftMouseDragged
        | NSEventType::RightMouseDragged
        | NSEventType::OtherMouseDragged => Some(PointerPhase::Drag),
        NSEventType::LeftMouseUp | NSEventType::RightMouseUp | NSEventType::OtherMouseUp => {
            Some(PointerPhase::Up)
        }
        _ => None,
    }
}

pub fn button_of(event: &NSEvent) -> Option<PointerButton> {
    PointerButton::from_number(event.buttonNumber() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appkit_modifier_bits_are_the_shortcut_tables_bits() {
        for (flag, key) in [
            (NSEventModifierFlags::Shift, PointerKey::Shift),
            (NSEventModifierFlags::Option, PointerKey::Alt),
            (NSEventModifierFlags::Command, PointerKey::Platform),
            (NSEventModifierFlags::Control, PointerKey::Control),
        ] {
            let keys = PointerKeys::NONE.with(key, true);
            assert_eq!(keys_of(flag), keys);
            assert_eq!(keys.shortcut_flags(), flag.0 as u64);
        }
        assert_eq!(
            keys_of(NSEventModifierFlags::CapsLock | NSEventModifierFlags::Function),
            PointerKeys::NONE
        );
    }

    #[test]
    fn appkit_mouse_event_types_map_to_one_phase_each() {
        assert_eq!(
            phase_of(NSEventType::OtherMouseDown),
            Some(PointerPhase::Down)
        );
        assert_eq!(
            phase_of(NSEventType::OtherMouseDragged),
            Some(PointerPhase::Drag)
        );
        assert_eq!(phase_of(NSEventType::OtherMouseUp), Some(PointerPhase::Up));
        assert_eq!(phase_of(NSEventType::LeftMouseUp), Some(PointerPhase::Up));
        assert_eq!(phase_of(NSEventType::KeyDown), None);
    }
}
