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
pub(super) fn native_key_characters(keystroke: &gpui::Keystroke) -> Option<(String, String)> {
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
