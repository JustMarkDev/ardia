use gpui::Keystroke;

pub(crate) fn ime_sees_key_first(keystroke: &Keystroke) -> bool {
    !keystroke.modifiers.alt
}

#[cfg(test)]
mod tests {
    use super::ime_sees_key_first;
    use gpui::{Keystroke, Modifiers};

    fn key(modifiers: Modifiers, key: &str, key_char: &str) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.into(),
            key_char: Some(key_char.into()),
            shift_consumed: false,
        }
    }

    #[test]
    fn option_shortcuts_skip_the_ime() {
        assert!(ime_sees_key_first(&key(Modifiers::none(), "a", "a")));
        assert!(ime_sees_key_first(&key(Modifiers::shift(), "a", "A")));
        assert!(!ime_sees_key_first(&key(Modifiers::alt(), "g", "\u{a9}")));
        let shift_option = Modifiers {
            shift: true,
            alt: true,
            ..Modifiers::none()
        };
        assert!(!ime_sees_key_first(&key(shift_option, "o", "\u{d8}")));
    }
}
