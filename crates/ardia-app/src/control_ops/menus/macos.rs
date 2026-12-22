use std::collections::HashSet;

use ardia_engine::macos::menu::{MenuEntry, MenuItem, MenuRole};
use ardia_state::{BrowserState, EntryId};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::menu_bridge::native;

pub const PROBE: &str = "\u{1F}probe";
const JOIN: char = '\u{1F}';

enum Node {
    Separator,
    Row(Value),
    Menu {
        title: String,
        children: Vec<Node>,
        growing: bool,
    },
    Dynamic(String),
}

fn probe() -> MenuEntry {
    MenuEntry {
        id: PROBE.to_owned(),
        title: PROBE.to_owned(),
        current: false,
    }
}

pub fn menu_bar_rows(
    state: &BrowserState,
    recently_closed: &[(EntryId, String)],
    tile_pin: bool,
    routes_undo: bool,
) -> Vec<Value> {
    let shown = native::menu_bar(&native::menu_context(state, recently_closed));
    let mut context = native::menu_context(state, recently_closed);
    let mut live: HashSet<String> = HashSet::from([PROBE.to_owned()]);
    live.extend(context.profiles.iter().map(|entry| entry.id.clone()));
    context
        .profiles
        .push(ardia_engine::macos::menu::ProfileEntry {
            id: PROBE.to_owned(),
            title: PROBE.to_owned(),
            current: false,
            swatch: 0,
        });
    for list in [
        &mut context.windows,
        &mut context.recently_closed,
        &mut context.extensions,
    ] {
        live.extend(list.iter().map(|entry| entry.id.clone()));
        list.push(probe());
    }
    let mut bar = native::menu_bar(&context);
    native::add_tile_pin_item(&mut bar, tile_pin);
    if routes_undo {
        native::route_undo(&mut bar);
    }
    let menus: Vec<Node> = bar
        .menus
        .iter()
        .filter_map(|menu| {
            let twin = shown.menus.iter().find(|m| m.title == menu.title)?;
            (!twin.hidden).then(|| submenu(&menu.title, menu.role, &menu.items, &twin.items, &live))
        })
        .collect();
    render(&menus, &[], &[])
}

fn submenu(
    title: &str,
    role: Option<MenuRole>,
    items: &[MenuItem],
    shown: &[MenuItem],
    live: &HashSet<String>,
) -> Node {
    if role == Some(MenuRole::Services) {
        return Node::Dynamic(title.to_owned());
    }
    let (children, had_dynamic) = classify(items, shown, live);
    let has_static = children.iter().any(|node| !matches!(node, Node::Separator));
    match (had_dynamic, has_static) {
        (true, false) => Node::Dynamic(title.to_owned()),
        (growing, _) => Node::Menu {
            title: title.to_owned(),
            children: trimmed(children),
            growing,
        },
    }
}

fn classify(items: &[MenuItem], shown: &[MenuItem], live: &HashSet<String>) -> (Vec<Node>, bool) {
    let listed: HashSet<&str> = items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Command(command) if command.arg.as_deref() == Some(PROBE) => {
                Some(command.command.as_str())
            }
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    let mut had_dynamic = false;
    for item in items {
        match item {
            MenuItem::Separator => out.push(Node::Separator),
            MenuItem::Command(command) if command.hidden => {}
            MenuItem::Command(command)
                if listed.contains(command.command.as_str())
                    && command.arg.as_ref().is_some_and(|arg| live.contains(arg)) =>
            {
                had_dynamic = true;
            }
            MenuItem::Command(command) if command.command == "noop" => {
                out.push(Node::Row(
                    json!({ "title": command.title, "identity": "none" }),
                ));
            }
            MenuItem::Command(command) => {
                let mut row = json!({
                    "title": command.title,
                    "identity": match &command.arg {
                        Some(arg) => format!("cmd:{}:{arg}", command.command),
                        None => format!("cmd:{}", command.command),
                    },
                    "command": command.command,
                });
                if let Some(arg) = &command.arg {
                    row["arg"] = json!(arg);
                }
                if let Some(shortcut) = &command.shortcut {
                    row["key"] = json!(shortcut.key);
                }
                out.push(Node::Row(row));
            }
            MenuItem::Standard(standard) if standard.hidden => {}
            MenuItem::Standard(standard) => {
                let mut row = json!({
                    "title": standard.title,
                    "identity": format!("sel:{}", standard.action),
                    "action": standard.action,
                });
                if let Some(shortcut) = &standard.shortcut {
                    row["key"] = json!(shortcut.key);
                }
                out.push(Node::Row(row));
            }
            MenuItem::Submenu(menu) => {
                let twin = shown.iter().find_map(|item| match item {
                    MenuItem::Submenu(twin) if twin.title == menu.title => Some(twin),
                    _ => None,
                });
                if let Some(twin) = twin.filter(|twin| !twin.hidden) {
                    out.push(submenu(
                        &menu.title,
                        menu.role,
                        &menu.items,
                        &twin.items,
                        live,
                    ));
                }
            }
        }
    }
    (out, had_dynamic)
}

fn trimmed(nodes: Vec<Node>) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let separator = matches!(node, Node::Separator);
        if separator && matches!(out.last(), None | Some(Node::Separator)) {
            continue;
        }
        out.push(node);
    }
    while matches!(out.last(), Some(Node::Separator)) {
        out.pop();
    }
    out
}

fn joined(titles: &[String]) -> String {
    titles.join(&JOIN.to_string())
}

fn render(nodes: &[Node], path: &[usize], titles: &[String]) -> Vec<Value> {
    let mut out = Vec::with_capacity(nodes.len());
    for (index, node) in nodes.iter().enumerate() {
        let mut here = path.to_vec();
        here.push(index);
        match node {
            Node::Separator => out.push(json!({
                "path": here,
                "title": "",
                "separator": true,
                "ref": format!(
                    "separator@{}",
                    here.iter().map(usize::to_string).collect::<Vec<_>>().join(".")
                ),
            })),
            Node::Row(row) => {
                let mut row = row.clone();
                let title = row["title"].as_str().unwrap_or_default().to_owned();
                let mut named = titles.to_vec();
                named.push(title);
                let identity = row
                    .as_object_mut()
                    .and_then(|fields| fields.remove("identity"))
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                row["ref"] = json!(format!("{identity}@{}", joined(&named)));
                row["path"] = json!(here);
                row["separator"] = json!(false);
                out.push(row);
            }
            Node::Dynamic(title) => {
                let mut named = titles.to_vec();
                named.push(title.clone());
                out.push(json!({
                    "path": here,
                    "title": title,
                    "separator": false,
                    "dynamic": true,
                    "ref": format!("dynamic@menu@{}", joined(&named)),
                }));
            }
            Node::Menu {
                title,
                children,
                growing,
            } => {
                let mut named = titles.to_vec();
                named.push(title.clone());
                let mut submenu = render(children, &here, &named);
                if *growing {
                    let mut end = here.clone();
                    end.push(children.len());
                    submenu.push(json!({
                        "path": end,
                        "title": title,
                        "separator": false,
                        "dynamic": true,
                        "ref": format!("dynamic@list@{title}"),
                    }));
                }
                out.push(json!({
                    "path": here,
                    "title": title,
                    "separator": false,
                    "ref": format!("menu@{}", joined(&named)),
                    "submenu": submenu,
                }));
            }
        }
    }
    out
}

pub(crate) fn menu_catalog(app: &AppCoordinator) -> Result<Vec<Value>, ControlError> {
    let state = app.shown_state();
    let tile_pin = app.command_enabled("togglePin", Some("tile"));
    Ok(menu_bar_rows(
        &state,
        &app.recently_closed(),
        tile_pin,
        state.settings.undo_reopens_closed_tab,
    ))
}

#[cfg(test)]
mod tests;
