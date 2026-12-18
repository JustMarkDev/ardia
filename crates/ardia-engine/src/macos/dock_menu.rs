use std::ffi::c_char;

use super::menu::{CommandItem, Menu, MenuContext, MenuItem};
use super::{call_json, ensure_bridge_host, ffi};
use crate::error::{EngineError, EngineResult};

fn command(title: String, id: &str, arg: Option<&str>) -> MenuItem {
    MenuItem::Command(CommandItem {
        title,
        command: id.to_owned(),
        arg: arg.map(str::to_owned),
        shortcut: None,
        hidden: false,
        alternate: false,
        enabled: true,
        checked: false,
        swatch: None,
    })
}

fn submenu(title: &str, items: Vec<MenuItem>) -> MenuItem {
    MenuItem::Submenu(Menu {
        title: title.to_owned(),
        role: None,
        hidden: false,
        items,
    })
}

pub fn dock_menu(context: &MenuContext) -> Menu {
    let profiles = &context.profiles;
    let mut items = Vec::new();
    if profiles.len() == 2 {
        for p in profiles {
            let mut item = p.command("newWindow");
            item.title = format!("New {} Window", p.title);
            items.push(MenuItem::Command(item));
        }
    } else {
        items.push(command("New Window".into(), "newWindow", None));
    }
    if profiles.len() > 2 {
        items.push(submenu(
            "New Window in Profile",
            profiles
                .iter()
                .map(|p| MenuItem::Command(p.command("newWindow")))
                .collect(),
        ));
    }
    items.push(command(
        "New Incognito Window".into(),
        "newIncognitoWindow",
        None,
    ));
    items.push(command(
        "New Little Ardia Window".into(),
        "newLittleArdia",
        None,
    ));
    if profiles.len() > 1 {
        items.push(submenu(
            "New Little Ardia Window in Profile",
            profiles
                .iter()
                .map(|p| MenuItem::Command(p.command("newLittleArdia")))
                .collect(),
        ));
    }
    Menu {
        title: String::new(),
        role: None,
        hidden: false,
        items,
    }
}

pub fn install_dock_menu(menu: &Menu) -> EngineResult<()> {
    ensure_bridge_host()?;
    call_json(
        |json: *const c_char, _| unsafe { ffi::ardia_bridge_dock_menu_install(json) },
        menu,
        false,
        || EngineError::NotStarted,
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macos::menu::ProfileEntry;

    fn context(names: &[&str]) -> MenuContext {
        MenuContext {
            profiles: names
                .iter()
                .enumerate()
                .map(|(n, name)| ProfileEntry {
                    id: format!("p{n}"),
                    title: (*name).to_owned(),
                    current: n == 0,
                    swatch: 0x123456,
                })
                .collect(),
            ..MenuContext::default()
        }
    }

    fn lines(items: &[MenuItem], depth: usize, out: &mut Vec<String>) {
        for item in items {
            match item {
                MenuItem::Command(c) => {
                    if c.arg.is_some() {
                        assert_eq!(c.swatch, Some(0x123456));
                    }
                    out.push(format!(
                        "{}{} -> {}{}",
                        "  ".repeat(depth),
                        c.title,
                        c.command,
                        c.arg
                            .as_deref()
                            .map(|a| format!(":{a}"))
                            .unwrap_or_default()
                    ));
                }
                MenuItem::Submenu(m) => {
                    out.push(format!("{}{} ›", "  ".repeat(depth), m.title));
                    lines(&m.items, depth + 1, out);
                }
                _ => {}
            }
        }
    }

    fn shown(names: &[&str]) -> Vec<String> {
        let mut out = Vec::new();
        let menu = dock_menu(&context(names));
        lines(&menu.items, 0, &mut out);
        out
    }

    #[test]
    fn one_profile_gets_plain_new_windows() {
        assert_eq!(
            shown(&["Personal"]),
            vec![
                "New Window -> newWindow",
                "New Incognito Window -> newIncognitoWindow",
                "New Little Ardia Window -> newLittleArdia",
            ]
        );
    }

    #[test]
    fn two_profiles_each_get_a_new_window() {
        assert_eq!(
            shown(&["Personal", "Work"]),
            vec![
                "New Personal Window -> newWindow:p0",
                "New Work Window -> newWindow:p1",
                "New Incognito Window -> newIncognitoWindow",
                "New Little Ardia Window -> newLittleArdia",
                "New Little Ardia Window in Profile ›",
                "  Personal -> newLittleArdia:p0",
                "  Work -> newLittleArdia:p1",
            ]
        );
    }

    #[test]
    fn more_profiles_go_in_a_new_window_in_profile_submenu() {
        assert_eq!(
            shown(&["Personal", "Work", "School"]),
            vec![
                "New Window -> newWindow",
                "New Window in Profile ›",
                "  Personal -> newWindow:p0",
                "  Work -> newWindow:p1",
                "  School -> newWindow:p2",
                "New Incognito Window -> newIncognitoWindow",
                "New Little Ardia Window -> newLittleArdia",
                "New Little Ardia Window in Profile ›",
                "  Personal -> newLittleArdia:p0",
                "  Work -> newLittleArdia:p1",
                "  School -> newLittleArdia:p2",
            ]
        );
    }
}
