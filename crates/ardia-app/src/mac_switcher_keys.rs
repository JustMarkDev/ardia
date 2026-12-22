pub fn window_cycle_claimed(
    map: &ardia_state::shortcuts::ShortcutMap,
    layout_key: Option<char>,
) -> (bool, bool) {
    use ardia_state::shortcuts::{Key, Modifiers, Shortcut};

    let cmd = Modifiers::COMMAND;
    let cmd_shift = Modifiers {
        command: true,
        shift: true,
        ..Modifiers::NONE
    };
    let claimed = |modifiers| {
        std::iter::once('`').chain(layout_key).any(|key| {
            map.command_for(&Shortcut::new(Key::Char(key), modifiers))
                .is_some()
        })
    };
    (claimed(cmd), claimed(cmd_shift))
}

pub(crate) fn mac_key_event_shortcut(
    event: &ardia_engine::KeyEvent,
) -> Option<ardia_state::shortcuts::Shortcut> {
    use ardia_engine::Modifiers;
    use ardia_state::shortcuts::{Key, Modifiers as ShortcutModifiers, Shortcut};

    let raw = event.modifiers.chord();
    let mut modifiers = ShortcutModifiers {
        control: raw.contains(Modifiers::CONTROL),
        option: raw.contains(Modifiers::OPTION),
        shift: raw.contains(Modifiers::SHIFT),
        command: raw.contains(Modifiers::COMMAND),
        function: raw.contains(Modifiers::FUNCTION),
    };
    let key = if event.characters_ignoring_modifiers == "\u{19}" {
        modifiers.shift = true;
        Key::Tab
    } else {
        Key::from_appkit(&event.characters_ignoring_modifiers)?
    };
    if matches!(
        key,
        Key::Up
            | Key::Down
            | Key::Left
            | Key::Right
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::ForwardDelete
            | Key::Function(_)
    ) {
        modifiers.function = false;
    }
    Some(Shortcut::new(key, modifiers))
}

pub(crate) fn option_character_command(
    command: &str,
    shortcut: &ardia_state::shortcuts::Shortcut,
) -> bool {
    use ardia_state::shortcuts::Key;
    let modifiers = shortcut.modifiers;
    modifiers.option
        && !modifiers.command
        && !modifiers.control
        && !modifiers.function
        && matches!(shortcut.key, Key::Char(_) | Key::Space)
        && !ardia_ui::keybindings::handled_by_platform(command)
}

pub(crate) fn mac_page_command(
    app: &crate::coordinator::AppCoordinator,
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
    event: &ardia_engine::KeyEvent,
    reach: ardia_ui::keybindings::PageKeyReach,
    devtools_focused: impl FnOnce() -> bool,
) -> Option<String> {
    use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
    use ardia_state::shortcuts::{Key, Platform};
    use ardia_ui::keybindings::{COPY_URL_COMMAND, PageKeyReach, is_devtools_picker};

    let pressed = mac_key_event_shortcut(event)?;
    if !(pressed.modifiers.control
        || pressed.modifiers.option
        || pressed.modifiers.command
        || matches!(pressed.key, Key::Function(_)))
    {
        return None;
    }
    let map = state.shortcut_map_on(Platform::Mac, &crate::global_hotkey::live_shift_layer());
    let command = map.command_for(&pressed)?;
    let option_character = option_character_command(command, &pressed);
    if reach == PageKeyReach::Unhandled && !option_character {
        return None;
    }
    if option_character || command == "returnToPinnedUrl" {
        let tab = state.shown_page(window.as_str())?;
        if command == "returnToPinnedUrl"
            && (!ardia_state::actions::left_home(tab)
                || (reach == PageKeyReach::Reserved
                    && !app.focused_link_frames.contains_key(&tab.id)))
        {
            return None;
        }
        if option_character && devtools_focused() {
            return None;
        }
        let editing = ardia_ui::UiHost::page_editing_text(app, &tab.id);
        return match editing {
            Some(true) => None,
            None if option_character && reach == PageKeyReach::Reserved => None,
            _ => Some(command.to_owned()),
        };
    }
    match command {
        COPY_URL_COMMAND if is_devtools_picker(&map, &pressed) && devtools_focused() => None,
        COPY_URL_COMMAND => Some(COPY_URL_COMMAND),
        SWITCHER_FORWARD => Some(SWITCHER_FORWARD),
        SWITCHER_BACKWARD => Some(SWITCHER_BACKWARD),
        _ => None,
    }
    .map(str::to_owned)
}
