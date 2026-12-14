use ardia_state::commands::Command;
use ardia_state::shortcuts::Platform;
use gpui::SharedString;

pub(crate) fn profile_shortcut_rows(
    state: &ardia_state::BrowserState,
) -> Vec<(SharedString, SharedString)> {
    state
        .profile_order
        .iter()
        .filter_map(|profile| {
            let name = &state.profiles.get(profile)?.name;
            Some((
                SharedString::from(format!("{}:{profile}", Command::SwitchProfile.id())),
                SharedString::from(name.clone()),
            ))
        })
        .collect()
}

pub(crate) fn conflict_names(conflicts: &[(SharedString, SharedString)]) -> String {
    conflicts
        .iter()
        .map(|(id, title)| shortcut_title(id, title).to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn shortcut_title(id: &str, title: &SharedString) -> SharedString {
    if menu_path_id(id) == id {
        crate::i18n::shared(title.clone())
    } else {
        title.clone()
    }
}

pub(crate) fn shown_submenu(submenu: &str) -> String {
    submenu
        .split(" \u{203a} ")
        .map(crate::i18n::tr)
        .collect::<Vec<_>>()
        .join(" \u{203a} ")
}

pub(crate) const PROFILE_ROW_KEYWORDS: &str = "switch to profile";

pub(crate) fn fallback_path(id: &str) -> Vec<String> {
    if menu_path_id(id) == id {
        Vec::new()
    } else {
        vec!["Profiles".to_owned()]
    }
}

pub(crate) fn menu_path_id(id: &str) -> &str {
    match id.split_once(':') {
        Some((base, _)) if base == Command::SwitchProfile.id() => Command::NextProfile.id(),
        _ => id,
    }
}

pub const MOUSE_BUTTONS: [(&str, &str); 3] = [
    ("mouse:middle", "Middle Click"),
    ("mouse:4", "Mouse Button 4"),
    ("mouse:5", "Mouse Button 5"),
];

pub fn mouse_title(stored: &[String], platform: Platform) -> Option<String> {
    let button = stored.first()?;
    let &(_, title) = MOUSE_BUTTONS.iter().find(|(key, _)| key == button)?;
    let title = crate::i18n::t(title);
    let mut mods = ardia_state::shortcuts::Modifiers::NONE;
    for name in &stored[1..] {
        match name.as_str() {
            "command" => mods.command = true,
            "option" => mods.option = true,
            "shift" => mods.shift = true,
            "control" => mods.control = true,
            _ => {}
        }
    }
    let text = ardia_state::shortcuts::Shortcut::new(ardia_state::shortcuts::Key::Char('x'), mods)
        .format(platform);
    let modifiers = text.trim_end_matches(['x', 'X']);
    Some(if modifiers.is_empty() {
        title.to_owned()
    } else if modifiers.ends_with('+') {
        format!("{modifiers}{title}")
    } else {
        format!("{modifiers} {title}")
    })
}
