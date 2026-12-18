use serde_json::{Value, json};

use super::kit::{no_window, refused};
use super::schema::{empty, id, obj, text};
use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

#[cfg_attr(target_os = "macos", path = "menus/macos.rs")]
pub mod catalog;

pub const NO_SUCH_MENU: &str = "There's no open menu with that id; menus.open lists them.";
pub const PRIVATE_WINDOW_OPEN: &str =
    "A private window is open, so the ardia command doesn't use the menu bar until it closes.";
pub const NATIVE_ITEMS_NEED_VISIBLE: &str = "A background Ardia runs no native menu item (Minimize, Zoom and the like), and run refuses every command there, so menus.runBar runs nothing in it.";
pub const DYNAMIC_ROW_REFUSED: &str = "That row stands for a menu built from open windows, profiles, pages or history, which the ardia command doesn't read or run.";
pub const NO_SUCH_ITEM: &str =
    "There's no menu bar item with that path and ref; menus.bar lists them.";
pub const UNLISTED: &[&str] = &["menus.choose"];

pub const WINDOW_ACTIONS: &[(&str, &str)] = &[
    ("performMiniaturize:", "std:performMiniaturize:"),
    ("toggleFullScreen:", "std:toggleFullScreen:"),
    ("performZoom:", "std:performZoom:"),
    ("miniaturizeAll:", "std:miniaturizeAll:"),
    ("arrangeInFront:", "std:arrangeWindowsInFront:"),
    ("arrangeWindowsInFront:", "std:arrangeWindowsInFront:"),
    ("toggleKeepOnTop", "toggleKeepOnTop"),
];

pub const CHOSEN_ACTIONS: &[&str] = &[
    "undo:",
    "redo:",
    "cut:",
    "copy:",
    "paste:",
    "pasteAndMatchStyle:",
    "pasteAsPlainText:",
    "delete:",
    "selectAll:",
    "performMiniaturize:",
    "performZoom:",
    "toggleFullScreen:",
    "miniaturizeAll:",
    "arrangeWindowsInFront:",
    "arrangeInFront:",
    "toggleKeepOnTop",
    "toggleContinuousSpellChecking:",
    "toggleGrammarChecking:",
    "toggleAutomaticSpellingCorrection:",
    "toggleSmartInsertDelete:",
    "toggleAutomaticQuoteSubstitution:",
    "toggleAutomaticDashSubstitution:",
    "toggleAutomaticLinkDetection:",
    "toggleAutomaticDataDetection:",
    "toggleAutomaticTextReplacement:",
    "uppercaseWord:",
    "lowercaseWord:",
    "capitalizeWord:",
    "startSpeaking:",
    "stopSpeaking:",
];

fn path_schema() -> Value {
    json!({ "type": "array", "items": { "type": "integer", "minimum": 0 }, "minItems": 1, "maxItems": 8, "description": "The item's path, as menus.bar gives it" })
}

fn ref_schema() -> Value {
    text("The item's ref, as menus.bar gives it: its command or action and its static titles")
}

fn menu_schema() -> Value {
    id("A menu id from menus.open")
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "menus.open", false, Now(open), "[{id, kind, window, tab, items}]",
        "Page context menus captured in a hidden Ardia, each with the tab and window it came from and its items' enabled and checked state. No other menu is listed: one on screen (a page's, a <select> popup's, Ardia's own, WebKit's) has no proven source",
        empty()
    },
    method! {
        "menus.choose", true, Now(unknown_menu), "{ok, menu, kind, title}",
        "Hidden from methods. Refused for a captured page menu until the engine runs its items; any other id is unknown",
        obj(
            json!({ "menu": menu_schema(), "path": path_schema(), "ref": ref_schema() }),
            &["menu", "path"],
        )
    },
    method! {
        "menus.dismiss", true, Now(unknown_menu), "{ok}",
        "Drop a captured page menu from the list; any other id is unknown",
        obj(json!({ "menu": menu_schema() }), &["menu"])
    },
    method! {
        "menus.bar", false, Now(bar), "[{path, ref, title, separator, key?, command?, arg?, action?, dynamic?, submenu?}]",
        "A static catalog of the menu bar, built from its definition: every menu and item with its path, ref, title, shortcut, and its command when run takes it, or its action. Menus built from open windows, profiles, pages or history are one dynamic row each. Refused while any private window is open",
        empty()
    },
    method! {
        "menus.runBar", true, Now(run_bar), "{ok, title, command? | action?}",
        "Run a menu bar item from menus.bar: an Ardia command goes through run and its policy (refused when it needs the person, such as Open File or Print); a window item (Minimize, Zoom, Enter Full Screen, Minimize All, Arrange in Front) goes to the named key window or the app, with no menu validation. In a background Ardia it runs nothing: run refuses every command there, and native items need a visible Ardia. Also refused while any private window is open, for dynamic rows, and for Quit, Hide, Close Window, updates and items that only act through the responder chain",
        obj(
            json!({
                "path": path_schema(),
                "ref": ref_schema(),
                "window": text("The window to run it in; the last focused one when left out. Window items act only when it is the key window and the item can be sent to that window itself")
            }),
            &["path", "ref"],
        )
    },
];

fn refuse_private(app: &AppCoordinator) -> Result<(), ControlError> {
    let state = app.store().snapshot();
    let private = state.windows.values().any(|w| {
        w.kind == ardia_state::windows::WindowKind::Incognito || w.profile_id.is_incognito()
    });
    if private {
        return Err(refused(PRIVATE_WINDOW_OPEN));
    }
    Ok(())
}

fn open(_: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(json!([]))
}

fn unknown_menu(_: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Err(no_window(NO_SUCH_MENU))
}

fn bar(app: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    refuse_private(app)?;
    Ok(Value::Array(app.menu_catalog()?))
}

pub fn find_row<'a>(rows: &'a [Value], reference: &str) -> Option<&'a Value> {
    for row in rows {
        if row.get("ref").and_then(Value::as_str) == Some(reference) {
            return Some(row);
        }
        if let Some(found) = row
            .get("submenu")
            .and_then(Value::as_array)
            .and_then(|below| find_row(below, reference))
        {
            return Some(found);
        }
    }
    None
}

fn run_bar(app: &AppCoordinator, connection: u64, params: &Value) -> Result<Value, ControlError> {
    refuse_private(app)?;
    let reference = params
        .get("ref")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let rows = app.menu_catalog()?;
    let row = find_row(&rows, reference)
        .filter(|row| row.get("path") == params.get("path"))
        .ok_or_else(|| no_window(NO_SUCH_ITEM))?;
    let title = row
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if row.get("dynamic").and_then(Value::as_bool) == Some(true) {
        return Err(refused(DYNAMIC_ROW_REFUSED));
    }
    if row.get("separator").and_then(Value::as_bool) == Some(true) || row.get("submenu").is_some() {
        let named = if title.is_empty() { "That row" } else { &title };
        return Err(no_window(format!("{named} isn't an item that runs.")));
    }
    let window = params.get("window").and_then(Value::as_str);
    if let Some(command) = row.get("command").and_then(Value::as_str) {
        if command == "toggleKeepOnTop" {
            return app.run_window_item(&title, command, window);
        }
        if ardia_ui::window::command_home::APP_MENU_COMMANDS.contains(&command) {
            return Err(refused(not_chosen(&title)));
        }
        let mut run = json!({ "command": command });
        if let Some(arg) = row.get("arg") {
            run["arg"] = arg.clone();
        }
        if let Some(window) = window {
            run["window"] = json!(window);
        }
        app.control_run(connection, &run)?;
        return Ok(json!({ "ok": true, "title": title, "command": command }));
    }
    let Some(action) = row.get("action").and_then(Value::as_str) else {
        return Err(no_window(format!("{title} isn't an item that runs.")));
    };
    app.run_window_item(&title, action, window)
}

fn not_chosen(title: &str) -> String {
    format!(
        "{title} isn't an editing or window item the ardia command may choose (quitting, hiding, closing windows and updates have their own paths or stay with you)."
    )
}

impl AppCoordinator {
    fn run_window_item(
        &self,
        title: &str,
        action: &str,
        window: Option<&str>,
    ) -> Result<Value, ControlError> {
        if self.config().background {
            return Err(refused(NATIVE_ITEMS_NEED_VISIBLE));
        }
        let state = self.store().snapshot();
        if let Some(named) = window
            && crate::control_methods::eligible_kind(&state, named).is_none()
        {
            return Err(refused("That window isn't one the ardia command may use."));
        }
        let target = window
            .map(ardia_state::WindowId::new)
            .or_else(|| crate::control_methods::last_focused_eligible(&state))
            .ok_or_else(|| no_window("No window the ardia command may use is focused."))?;
        if !CHOSEN_ACTIONS.contains(&action) {
            return Err(refused(not_chosen(title)));
        }
        if crate::menu_bridge::focused_window(&state).as_ref() != Some(&target) {
            return Err(refused(format!(
                "{title} acts on the key window, and that isn't the window the ardia command named."
            )));
        }
        let Some((_, command)) = WINDOW_ACTIONS.iter().find(|(known, _)| *known == action) else {
            return Err(refused(format!(
                "{title} can't be sent to the named window itself, only along the responder chain, so the ardia command doesn't choose it."
            )));
        };
        let in_window = ardia_ui::window::command_home::home_of(command)
            == Some(ardia_ui::window::command_home::CommandHome::Window);
        let ran = if *command == "toggleKeepOnTop" {
            self.toggle_keep_on_top(Some(target))
        } else if in_window {
            self.for_ui(Some(target), command, None)
        } else {
            self.run_command_at(command, None, Some(target), None)
        };
        ran.map_err(refused)?;
        Ok(json!({ "ok": true, "title": title, "action": action }))
    }

    pub fn menu_catalog(&self) -> Result<Vec<Value>, ControlError> {
        catalog::menu_catalog(self)
    }
}
