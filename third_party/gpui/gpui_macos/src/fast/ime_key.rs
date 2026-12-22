use gpui::Keystroke;

pub(crate) fn printable(keystroke: &Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    !modifiers.control
        && !modifiers.function
        && !modifiers.platform
        && keystroke
            .key_char
            .as_ref()
            .is_some_and(|text| text.chars().all(|c| !c.is_control()))
}

pub(crate) fn ime_sees_key_first(
    keystroke: &Keystroke,
    composing: bool,
    focused_editor: impl FnOnce() -> bool,
    interrupt: impl FnOnce(),
    prefers_ime: impl FnOnce() -> bool,
) -> bool {
    if keystroke.modifiers.alt {
        if !composing && !focused_editor() {
            return false;
        }
        interrupt();
    }
    composing || prefers_ime()
}

#[cfg(test)]
mod tests {
    use super::{ime_sees_key_first, printable};
    use gpui::{Keystroke, Modifiers};

    fn key(modifiers: Modifiers, key: &str, key_char: &str) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.into(),
            key_char: Some(key_char.into()),
            shift_consumed: false,
        }
    }

    fn offered(key: &Keystroke, focused: bool) -> bool {
        ime_sees_key_first(key, false, || focused, || {}, || true)
    }

    #[test]
    fn option_input_interrupts_a_pending_chord_before_checking_ime_preference() {
        let stroke = key(Modifiers::alt(), "l", "@");
        for (focused, composing, expected) in [
            (false, false, false),
            (true, false, true),
            (false, true, true),
        ] {
            let pending = std::cell::Cell::new(true);
            let routed = ime_sees_key_first(
                &stroke,
                composing,
                || focused,
                || pending.set(false),
                || !pending.get(),
            );
            assert_eq!(routed, expected);
            assert_eq!(pending.get(), !expected);
        }
    }

    #[test]
    fn option_shortcuts_skip_the_ime_outside_editors() {
        assert!(offered(&key(Modifiers::none(), "a", "a"), false));
        assert!(offered(&key(Modifiers::shift(), "a", "A"), false));
        assert!(!offered(&key(Modifiers::alt(), "g", "©"), false));
        assert!(!offered(
            &key(Modifiers::shift() | Modifiers::alt(), "o", "Ø"),
            false
        ));
    }

    #[test]
    fn a_focused_editor_gets_option_characters_and_dead_keys_first() {
        let alt = Modifiers::alt();
        for (base, text) in [("l", "@"), ("e", "€"), ("n", "")] {
            let stroke = key(alt, base, text);
            assert!(printable(&stroke));
            assert!(offered(&stroke, true));
        }
        let shifted = key(alt | Modifiers::shift(), "o", "Ø");
        assert!(printable(&shifted));
        assert!(offered(&shifted, true));
        for other in [
            Modifiers::command(),
            Modifiers::control(),
            Modifiers::function(),
        ] {
            assert!(!printable(&key(alt | other, "l", "@")));
        }
        assert!(!printable(&key(alt, "tab", "\t")));
        let mut delete = key(alt, "backspace", "");
        delete.key_char = None;
        assert!(!printable(&delete));
    }
}
