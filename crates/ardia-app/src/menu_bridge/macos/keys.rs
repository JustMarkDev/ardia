use ardia_engine::Modifiers;
use ardia_engine::macos::menu::{MenuBar, Shortcut};
use ardia_state::shortcuts::{self, ShiftLayer, ShortcutMap};
use std::collections::HashSet;

fn appkit_shortcut(shortcut: &shortcuts::Shortcut) -> Shortcut {
    let mods = shortcut.modifiers;
    let modifiers = [
        (mods.control, Modifiers::CONTROL),
        (mods.option, Modifiers::OPTION),
        (mods.shift, Modifiers::SHIFT),
        (mods.command, Modifiers::COMMAND),
        (mods.function, Modifiers::FUNCTION),
    ]
    .into_iter()
    .filter_map(|(on, flag)| on.then_some(flag))
    .fold(Modifiers::NONE, Modifiers::union);
    Shortcut::new(&shortcut.key.appkit(), modifiers)
}

pub fn apply_shortcuts(bar: &mut MenuBar, map: &ShortcutMap) {
    apply_shortcuts_on(bar, map, &ShiftLayer::us(), false);
}

fn apply_resolved_shortcuts(bar: &mut MenuBar, map: &ShortcutMap, windowless: bool) {
    use ardia_engine::macos::menu::MenuItem;

    fn walk(
        items: &mut Vec<MenuItem>,
        map: &ShortcutMap,
        seen: &mut HashSet<String>,
        listed: &mut HashSet<String>,
        windowless: bool,
    ) {
        let mut aliases = Vec::new();
        for item in items.iter_mut() {
            let (id, primary) = match item {
                MenuItem::Command(command) => {
                    let id = match (command.command.as_str(), command.arg.as_deref()) {
                        ("quit", None) => "std:quit:".to_owned(),
                        ("closeWindow", None) => "std:closeWindow:".to_owned(),
                        (command, Some(arg)) => format!("{command}:{arg}"),
                        (command, None) => command.to_owned(),
                    };
                    (id, &mut command.shortcut)
                }
                MenuItem::Standard(standard) => (
                    standard_shortcut_id(&standard.action),
                    &mut standard.shortcut,
                ),
                MenuItem::Submenu(menu) => {
                    walk(&mut menu.items, map, seen, listed, windowless);
                    continue;
                }
                MenuItem::Separator => continue,
            };
            let Some(keys) = map.bindings_for(&id) else {
                continue;
            };
            listed.insert(id.clone());
            let aliases_needed = keys.len() > 1 && seen.insert(id.clone());
            let mut menu_keys = keys.iter().filter(|key| {
                windowless || !crate::mac_switcher_keys::option_character_command(&id, key)
            });
            *primary = menu_keys.next().map(appkit_shortcut);
            if aliases_needed {
                aliases.extend(menu_keys.map(|key| {
                    let mut alias = item.clone();
                    match &mut alias {
                        MenuItem::Command(command) => {
                            command.shortcut = Some(appkit_shortcut(key));
                            command.hidden = true;
                            command.alternate = false;
                        }
                        MenuItem::Standard(standard) => {
                            standard.shortcut = Some(appkit_shortcut(key));
                            standard.hidden = true;
                            standard.alternate = false;
                        }
                        _ => unreachable!(),
                    }
                    alias
                }));
            }
        }
        items.extend(aliases);
    }

    let mut seen = HashSet::new();
    let mut listed = HashSet::new();
    for menu in &mut bar.menus {
        walk(&mut menu.items, map, &mut seen, &mut listed, windowless);
    }
    let mut taken: Vec<Shortcut> = bar
        .commands()
        .into_iter()
        .filter_map(|item| item.shortcut.clone())
        .chain(
            standard_items(bar)
                .into_iter()
                .filter_map(|item| item.shortcut.clone()),
        )
        .collect();
    let mut unlisted = Vec::new();
    let ids: Vec<&str> = map.ids().filter(|id| !listed.contains(*id)).collect();
    for id in ids.into_iter().rev() {
        use ardia_state::commands::Command;
        let Some((command, arg)) = Command::parse_id(id) else {
            continue;
        };
        if command.id().starts_with("std:") || (command == Command::TabSwitcher && arg.is_none()) {
            continue;
        }
        for key in map.bindings(id) {
            if !windowless && crate::mac_switcher_keys::option_character_command(id, key) {
                continue;
            }
            let shortcut = appkit_shortcut(key);
            if taken.contains(&shortcut) {
                continue;
            }
            taken.push(shortcut.clone());
            unlisted.push(MenuItem::Command(ardia_engine::macos::menu::CommandItem {
                title: command.title(arg).to_owned(),
                command: command.id().to_owned(),
                arg: arg.map(str::to_owned),
                shortcut: Some(shortcut),
                hidden: true,
                alternate: false,
                enabled: true,
                checked: false,
                swatch: None,
            }));
        }
    }
    if let Some(menu) = bar.menus.first_mut() {
        menu.items.extend(unlisted);
    }
}

pub fn apply_shortcuts_on(
    bar: &mut MenuBar,
    map: &ShortcutMap,
    layer: &ShiftLayer,
    windowless: bool,
) {
    apply_resolved_shortcuts(bar, map, windowless);
    add_shift_aliases(bar, layer);
}

fn single_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let c = chars.next()?;
    chars.next().is_none().then_some(c)
}

pub fn pressed_with_shift(layer: &ShiftLayer, shortcut: &Shortcut) -> Option<Shortcut> {
    let modifiers = Modifiers(shortcut.modifiers);
    let key = single_char(&shortcut.key)?;
    match layer.base_of(key) {
        Some(base) => Some(Shortcut::new(
            &base.to_string(),
            modifiers | Modifiers::SHIFT,
        )),
        None => modifiers
            .contains(Modifiers::SHIFT)
            .then(|| shortcut.clone()),
    }
}

pub fn shift_alias(layer: &ShiftLayer, shortcut: &Shortcut) -> Option<Shortcut> {
    let modifiers = Modifiers(shortcut.modifiers);
    let key = single_char(&shortcut.key)?;
    let typed = if layer.base_of(key).is_some() {
        key
    } else if modifiers.contains(Modifiers::SHIFT) {
        layer.typed_with_shift(key)?
    } else {
        return None;
    };
    let alias = Shortcut::new(&typed.to_string(), modifiers | Modifiers::SHIFT);
    (alias != *shortcut).then_some(alias)
}

fn add_shift_aliases(bar: &mut MenuBar, layer: &ShiftLayer) {
    use ardia_engine::macos::menu::MenuItem;

    fn owner(item: &MenuItem) -> Option<(String, Option<&Shortcut>)> {
        match item {
            MenuItem::Command(command) => Some((
                match &command.arg {
                    Some(arg) => format!("{}:{arg}", command.command),
                    None => command.command.clone(),
                },
                command.shortcut.as_ref(),
            )),
            MenuItem::Standard(standard) => Some((
                format!("std:{}", standard.action),
                standard.shortcut.as_ref(),
            )),
            MenuItem::Submenu(_) | MenuItem::Separator => None,
        }
    }

    fn held(items: &[MenuItem], layer: &ShiftLayer, out: &mut Vec<(Shortcut, String)>) {
        for item in items {
            if let MenuItem::Submenu(menu) = item {
                held(&menu.items, layer, out);
                continue;
            }
            let Some((id, Some(shortcut))) = owner(item) else {
                continue;
            };
            if Modifiers(shortcut.modifiers).contains(Modifiers::SHIFT)
                && let Some(press) = pressed_with_shift(layer, shortcut)
            {
                out.push((press, id));
            }
        }
    }

    fn walk(
        items: &mut Vec<MenuItem>,
        layer: &ShiftLayer,
        shortcuts: &mut Vec<Shortcut>,
        presses: &mut Vec<(Shortcut, String)>,
    ) {
        let mut aliases = Vec::new();
        for item in items.iter_mut() {
            if let MenuItem::Submenu(menu) = item {
                walk(&mut menu.items, layer, shortcuts, presses);
                continue;
            }
            let Some((id, Some(shortcut))) = owner(item) else {
                continue;
            };
            let Some(alias) = shift_alias(layer, shortcut) else {
                continue;
            };
            let Some(press) = pressed_with_shift(layer, &alias) else {
                continue;
            };
            let held_elsewhere = presses
                .iter()
                .any(|(known, holder)| *known == press && *holder != id);
            if held_elsewhere || shortcuts.contains(&alias) {
                continue;
            }
            shortcuts.push(alias.clone());
            presses.push((press, id));
            let mut copy = item.clone();
            match &mut copy {
                MenuItem::Command(command) => {
                    command.shortcut = Some(alias);
                    command.hidden = true;
                    command.alternate = false;
                }
                MenuItem::Standard(standard) => {
                    standard.shortcut = Some(alias);
                    standard.hidden = true;
                    standard.alternate = false;
                }
                MenuItem::Submenu(_) | MenuItem::Separator => continue,
            }
            aliases.push(copy);
        }
        items.extend(aliases);
    }

    let mut shortcuts: Vec<Shortcut> = bar
        .commands()
        .into_iter()
        .filter_map(|item| item.shortcut.clone())
        .chain(
            standard_items(bar)
                .into_iter()
                .filter_map(|item| item.shortcut.clone()),
        )
        .collect();
    let mut presses = Vec::new();
    for menu in &bar.menus {
        held(&menu.items, layer, &mut presses);
    }
    for menu in &mut bar.menus {
        walk(&mut menu.items, layer, &mut shortcuts, &mut presses);
    }
}

pub fn keystroke(shortcut: &Shortcut) -> Option<String> {
    let key = match shortcut.key.as_str() {
        "\u{F700}" => "up".to_owned(),
        "\u{F701}" => "down".to_owned(),
        "\u{F702}" => "left".to_owned(),
        "\u{F703}" => "right".to_owned(),
        "\u{F72C}" => "pageup".to_owned(),
        "\u{F72D}" => "pagedown".to_owned(),
        "\u{8}" | "\u{7F}" => "backspace".to_owned(),
        "\u{D}" => "enter".to_owned(),
        "\u{9}" => "tab".to_owned(),
        "\u{1B}" => "escape".to_owned(),
        " " => "space".to_owned(),
        text => {
            let code = text.chars().next()? as u32;
            if (0xF704..=0xF726).contains(&code) {
                format!("f{}", code - 0xF704 + 1)
            } else if text.chars().count() == 1 && !text.chars().any(char::is_control) {
                text.to_lowercase()
            } else {
                return None;
            }
        }
    };
    let modifiers = Modifiers(shortcut.modifiers);
    let mut out = String::new();
    for (flag, name) in [
        (Modifiers::CONTROL, "ctrl-"),
        (Modifiers::OPTION, "alt-"),
        (Modifiers::SHIFT, "shift-"),
        (Modifiers::COMMAND, "cmd-"),
        (Modifiers::FUNCTION, "fn-"),
    ] {
        if modifiers.contains(flag) {
            out.push_str(name);
        }
    }
    out.push_str(&key);
    Some(out)
}

fn standard_shortcut_id(action: &str) -> String {
    match action {
        "arrangeInFront:" => "std:arrangeWindowsInFront:".to_owned(),
        other => format!("std:{other}"),
    }
}

pub fn standard_command(action: &str) -> Option<String> {
    use ardia_ui::window::command_home::{CommandHome, home};
    let id = standard_shortcut_id(action);
    let command = ardia_state::commands::Command::from_key(&id)?;
    (home(command) != CommandHome::Platform).then_some(id)
}

pub fn standard_items(bar: &MenuBar) -> Vec<&ardia_engine::macos::menu::StandardItem> {
    use ardia_engine::macos::menu::MenuItem;
    fn walk<'a>(items: &'a [MenuItem], out: &mut Vec<&'a ardia_engine::macos::menu::StandardItem>) {
        for item in items {
            match item {
                MenuItem::Standard(standard) => out.push(standard),
                MenuItem::Submenu(menu) => walk(&menu.items, out),
                MenuItem::Command(_) | MenuItem::Separator => {}
            }
        }
    }
    let mut out = Vec::new();
    for menu in &bar.menus {
        walk(&menu.items, &mut out);
    }
    out
}

pub fn commands_with_keys(bar: &MenuBar) -> Vec<(String, Option<String>, String)> {
    let commands = bar
        .commands()
        .into_iter()
        .filter(|item| item.enabled && item.command != "noop")
        .filter_map(|item| {
            let shortcut = item.shortcut.as_ref()?;
            Some((item.command.clone(), item.arg.clone(), keystroke(shortcut)?))
        });
    let standards = standard_items(bar).into_iter().filter_map(|item| {
        let command = standard_command(&item.action)?;
        Some((command, None, keystroke(item.shortcut.as_ref()?)?))
    });
    commands.chain(standards).collect()
}
