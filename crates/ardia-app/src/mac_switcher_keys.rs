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

pub(crate) fn mac_page_command(
    app: &crate::coordinator::AppCoordinator,
    state: &ardia_state::BrowserState,
    window: &ardia_state::WindowId,
    event: &ardia_engine::KeyEvent,
    devtools_focused: impl FnOnce() -> bool,
) -> Option<&'static str> {
    use ardia_state::ctrl_tab_keys::{SWITCHER_BACKWARD, SWITCHER_FORWARD};
    use ardia_state::shortcuts::{Key, Platform};
    use ardia_ui::keybindings::{COPY_URL_COMMAND, is_devtools_picker};

    let pressed = mac_key_event_shortcut(event)?;
    if !(pressed.modifiers.control
        || pressed.modifiers.option
        || pressed.modifiers.command
        || matches!(pressed.key, Key::Function(_)))
    {
        return None;
    }
    #[cfg(target_os = "macos")]
    let map = state.shortcut_map_on(Platform::Mac, &crate::global_hotkey::live_shift_layer());
    #[cfg(not(target_os = "macos"))]
    let map = state.shortcut_map(Platform::Mac);
    match map.command_for(&pressed)? {
        COPY_URL_COMMAND if is_devtools_picker(&map, &pressed) && devtools_focused() => None,
        COPY_URL_COMMAND => Some(COPY_URL_COMMAND),
        SWITCHER_FORWARD => Some(SWITCHER_FORWARD),
        SWITCHER_BACKWARD => Some(SWITCHER_BACKWARD),
        "returnToPinnedUrl" => {
            let tab = state.shown_page(window.as_str())?;
            if !ardia_state::actions::left_home(tab) {
                return None;
            }
            app.bridge
                .try_lock()?
                .runtime(&tab.id)
                .engine
                .focused_link_frame
                .as_ref()?;
            (ardia_ui::UiHost::page_editing_text(app, &tab.id) != Some(true))
                .then_some("returnToPinnedUrl")
        }
        _ => None,
    }
}
