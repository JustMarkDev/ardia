pub(crate) fn native_key_characters(keystroke: &gpui::Keystroke) -> Option<(String, String)> {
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
