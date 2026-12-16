use std::collections::HashSet;

use ardia_state::actions::Action;
use ardia_state::model::{TabPin, TileFolder};
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, TabId, WindowId};
use serde_json::{Value, json};

use super::kit::{
    NORMAL, act, bad, didnt, expect, no_window, now, refused, tab_of, window_or_focused,
};
use super::schema;
use super::table::{SocketMethod, method};
use crate::control_methods::eligible_kind;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

const MAX_NAME: usize = 200;

fn folder_of_tab(t: &Tab) -> Option<&TileFolder> {
    match &t.pin {
        Some(TabPin::Tile { folder }) => folder.as_ref(),
        _ => None,
    }
}

fn members(s: &BrowserState, window: &WindowId, folder: &str) -> Vec<TabId> {
    let Some(w) = s.window(window.as_str()) else {
        return Vec::new();
    };
    w.tab_ids
        .iter()
        .filter(|id| {
            s.tab(id.as_str()).is_some_and(|t| {
                t.profile_id == w.profile_id && folder_of_tab(t).is_some_and(|f| f.id == folder)
            })
        })
        .cloned()
        .collect()
}

fn folder_row(s: &BrowserState, window: &WindowId, folder: &str) -> Value {
    let tabs = members(s, window, folder);
    let found = tabs
        .first()
        .and_then(|t| s.tab(t.as_str()))
        .and_then(|t| folder_of_tab(t).cloned());
    let name = found.as_ref().map(|f| f.name.clone()).unwrap_or_default();
    let label = found
        .as_ref()
        .map(|f| f.name.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Folder".to_owned());
    json!({
        "id": folder,
        "window": window,
        "profile": s.window(window.as_str()).map(|w| w.profile_id.clone()),
        "name": name,
        "label": label,
        "tabs": tabs,
    })
}

fn folders(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let w = window_or_focused(&s, p.get("window"), NORMAL)?;
    let mut seen = Vec::new();
    for id in &w.tab_ids {
        if let Some(f) = s
            .tab(id.as_str())
            .filter(|t| t.profile_id == w.profile_id)
            .and_then(|t| folder_of_tab(t))
            && !seen.contains(&f.id)
        {
            seen.push(f.id.clone());
        }
    }
    Ok(Value::Array(
        seen.iter().map(|f| folder_row(&s, &w.id, f)).collect(),
    ))
}

fn located(
    c: &AppCoordinator,
    p: &Value,
    near: Option<&WindowId>,
) -> Result<(WindowId, String), ControlError> {
    let s = now(c);
    let folder = p
        .get("folder")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let windows: Vec<WindowId> = match p.get("window") {
        Some(w) => vec![window_or_focused(&s, Some(w), NORMAL)?.id.clone()],
        None => {
            let mut seen = HashSet::new();
            near.into_iter()
                .chain(s.focus_order.iter())
                .chain(s.window_order.iter())
                .filter(|&w| seen.insert(w.clone()))
                .filter(|w| eligible_kind(&s, w.as_str()) == Some("normal"))
                .cloned()
                .collect()
        }
    };
    let found = windows
        .into_iter()
        .find(|w| !members(&s, w, &folder).is_empty());
    match found {
        Some(w) => Ok((w, folder)),
        None => {
            let within = p
                .get("window")
                .map(|w| format!(" in window {}", super::kit::shown(Some(w))))
                .unwrap_or_default();
            Err(no_window(format!(
                "There's no tile folder {folder}{within}."
            )))
        }
    }
}

fn name_of(p: &Value) -> Result<String, ControlError> {
    let name = p
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if p.get("name").is_some() && name.encode_utf16().count() > MAX_NAME {
        return Err(bad(format!("name is at most {MAX_NAME} characters.")));
    }
    Ok(name)
}

fn tab_list(p: &Value) -> Vec<Value> {
    p.get("tabs")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn same_space(s: &BrowserState, given: &[Value]) -> Result<Vec<TabId>, ControlError> {
    let mut seen = HashSet::new();
    let mut tabs = Vec::new();
    for id in given {
        let t = tab_of(s, Some(id))?;
        if seen.insert(t.id.clone()) {
            tabs.push(t);
        }
    }
    let Some(first) = tabs.first() else {
        return Err(bad("tabs needs at least 1 item."));
    };
    if eligible_kind(s, first.window_id.as_str()) != Some("normal") {
        return Err(bad(
            "Tile folders are in a main window's sidebar, not in Little Ardia.",
        ));
    }
    if tabs
        .iter()
        .any(|t| t.window_id != first.window_id || t.profile_id != first.profile_id)
    {
        return Err(bad("Every tab must be in the same window and profile."));
    }
    if s.window(first.window_id.as_str())
        .is_some_and(|w| w.profile_id != first.profile_id)
    {
        return Err(bad(
            "Those tabs belong to a profile the window isn't showing.",
        ));
    }
    Ok(tabs.iter().map(|t| t.id.clone()).collect())
}

fn into_folder_checks(c: &AppCoordinator, tabs: &[TabId]) -> Result<(), ControlError> {
    let s = now(c);
    if let Some(paired) = tabs.iter().find(|t| s.split_of(t.as_str()).is_some()) {
        return Err(bad(format!(
            "Tab {paired} is in a split, whose panes pin together as rows, so it can't go into a tile folder."
        )));
    }
    if let Some(folders) = crate::sync_engine::ui_bridge::shared_folders(c) {
        let hit = tabs.iter().find_map(|t| {
            ardia_state::groups::innermost_group_of(&s.groups, t.as_str())
                .and_then(|g| ardia_state::groups::root(&s.groups, g.as_str()))
                .filter(|root| crate::shared_folders::shared_group_of(&s, &folders, root).is_some())
        });
        if let Some(root) = hit {
            return Err(refused(format!(
                "Group {root} is a shared folder; {}.",
                crate::control_apply::SHARED_GROUPS_SIDEBAR_ONLY
            )));
        }
    }
    Ok(())
}

fn create_folder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let tabs = same_space(&s, &tab_list(p))?;
    into_folder_checks(c, &tabs)?;
    let name = name_of(p)?;
    let window = s.tab(tabs[0].as_str()).map(|t| t.window_id.clone());
    let anchor = tabs
        .iter()
        .find(|t| {
            s.tab(t.as_str())
                .and_then(|t| t.pin.as_ref())
                .is_some_and(TabPin::is_tile)
        })
        .unwrap_or(&tabs[0])
        .clone();
    act(
        c,
        Action::PinTabs {
            tabs: tabs.clone(),
            pin: Some(TabPin::TILE),
        },
    )?;
    act(
        c,
        Action::AddToTileFolder {
            tabs: tabs.iter().filter(|t| **t != anchor).cloned().collect(),
            onto: anchor.clone(),
            before: None,
        },
    )?;
    let after = now(c);
    let folder = after
        .tab(anchor.as_str())
        .and_then(|t| folder_of_tab(t))
        .map(|f| f.id.clone());
    let (Some(folder), Some(window)) = (folder, window) else {
        return Err(didnt("the folder wasn't made."));
    };
    if !name.is_empty() {
        act(
            c,
            Action::RenameTileFolder {
                window: window.clone(),
                folder: folder.clone(),
                name,
            },
        )?;
    }
    expect(
        !members(&now(c), &window, &folder).is_empty(),
        "the folder wasn't made.",
    )?;
    Ok(folder_row(&now(c), &window, &folder))
}

fn rename_folder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let (window, folder) = located(c, p, None)?;
    let name = name_of(p)?;
    act(
        c,
        Action::RenameTileFolder {
            window: window.clone(),
            folder: folder.clone(),
            name,
        },
    )?;
    Ok(folder_row(&now(c), &window, &folder))
}

fn remove_folder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let (window, folder) = located(c, p, None)?;
    let tabs = members(&now(c), &window, &folder);
    act(c, Action::LeaveTileFolder { tabs: tabs.clone() })?;
    expect(
        members(&now(c), &window, &folder).is_empty(),
        "the folder is still there.",
    )?;
    Ok(json!({ "ok": true, "tabs": tabs }))
}

fn add_to_folder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let given = tab_list(p);
    let near = tab_of(&s, given.first())?.window_id.clone();
    let (window, folder) = located(c, p, Some(&near))?;
    let s = now(c);
    let Some(onto) = members(&s, &window, &folder).first().cloned() else {
        return Err(didnt("the folder is gone."));
    };
    let mut listed = vec![json!(onto)];
    listed.extend(given);
    let moving: Vec<TabId> = same_space(&s, &listed)?
        .into_iter()
        .filter(|t| *t != onto)
        .collect();
    if moving
        .iter()
        .any(|t| s.tab(t.as_str()).is_some_and(|t| t.window_id != window))
    {
        return Err(bad("Those tabs aren't in the folder's window."));
    }
    into_folder_checks(c, &moving)?;
    act(
        c,
        Action::AddToTileFolder {
            tabs: moving.clone(),
            onto,
            before: None,
        },
    )?;
    let after = now(c);
    expect(
        moving.iter().all(|t| {
            after
                .tab(t.as_str())
                .and_then(|t| folder_of_tab(t))
                .is_some_and(|f| f.id == folder)
        }),
        "not every tab went into the folder.",
    )?;
    Ok(folder_row(&after, &window, &folder))
}

fn remove_from_folder(c: &AppCoordinator, _: u64, p: &Value) -> Result<Value, ControlError> {
    let s = now(c);
    let mut tabs = Vec::new();
    for id in tab_list(p) {
        let t = tab_of(&s, Some(&id))?;
        if !tabs.contains(&t.id) {
            tabs.push(t.id.clone());
        }
    }
    let outside: Vec<&str> = tabs
        .iter()
        .filter(|t| s.tab(t.as_str()).and_then(|t| folder_of_tab(t)).is_none())
        .map(|t| t.as_str())
        .collect();
    if !outside.is_empty() {
        let verb = if outside.len() == 1 {
            "isn't"
        } else {
            "aren't"
        };
        return Err(bad(format!(
            "{} {verb} in a tile folder.",
            outside.join(", ")
        )));
    }
    for tab in &tabs {
        if now(c)
            .tab(tab.as_str())
            .and_then(|t| folder_of_tab(t))
            .is_some()
        {
            act(
                c,
                Action::LeaveTileFolder {
                    tabs: vec![tab.clone()],
                },
            )?;
        }
    }
    let after = now(c);
    expect(
        tabs.iter().all(|t| {
            after
                .tab(t.as_str())
                .and_then(|t| folder_of_tab(t))
                .is_none()
        }),
        "a tab is still in its folder.",
    )?;
    Ok(json!({ "ok": true }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "pins.folders", false, Now(folders), "[{id, window, profile, name, label, tabs}]",
        "The tile folders among a window's Top Apps, with their tabs",
        schema::obj(
            json!({ "window": schema::id("A window id from windows; the focused one when left out") }),
            &[],
        )
    },
    method! {
        "pins.createFolder", true, Now(create_folder), "{id, window, profile, name, label, tabs}",
        "Make a tile folder of tabs in one window, pinning them as tiles",
        schema::obj(json!({
            "tabs": schema::ids("Tab ids from one window", 100),
            "name": schema::text("The folder's name; none when left out")
        }), &["tabs"])
    },
    method! {
        "pins.renameFolder", true, Now(rename_folder), "{id, window, profile, name, label, tabs}",
        "Rename a tile folder",
        schema::obj(json!({
            "folder": schema::id("A tile folder id from pins.folders"),
            "window": schema::text("The window the folder is in; any window when left out"),
            "name": schema::text("The new name; empty for none")
        }), &["folder", "name"])
    },
    method! {
        "pins.removeFolder", true, Now(remove_folder), "{ok, tabs}",
        "Remove a tile folder; its tabs stay pinned as tiles",
        schema::obj(json!({
            "folder": schema::id("A tile folder id from pins.folders"),
            "window": schema::text("The window the folder is in; any window when left out")
        }), &["folder"])
    },
    method! {
        "pins.addToFolder", true, Now(add_to_folder), "{id, window, profile, name, label, tabs}",
        "Put tabs from the folder's window into a tile folder, pinning them",
        schema::obj(json!({
            "folder": schema::id("A tile folder id from pins.folders"),
            "window": schema::text("The window the folder is in; any window when left out"),
            "tabs": schema::ids("Tab ids", 100)
        }), &["folder", "tabs"])
    },
    method! {
        "pins.removeFromFolder", true, Now(remove_from_folder), "{ok}",
        "Take tabs out of their tile folder; they stay pinned as tiles",
        schema::obj(
            json!({ "tabs": schema::ids("Tab ids in a tile folder", 100) }),
            &["tabs"],
        )
    },
];
