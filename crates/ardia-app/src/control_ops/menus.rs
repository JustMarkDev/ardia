use serde_json::{Value, json};

use super::kit::{no_window, refused};
use super::schema::{empty, id, obj, text};
use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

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

    #[cfg(target_os = "macos")]
    pub fn menu_catalog(&self) -> Result<Vec<Value>, ControlError> {
        let state = self.store().snapshot();
        let tile_pin = self.command_enabled("togglePin", Some("tile"));
        Ok(catalog::rows(
            &state,
            &self.recently_closed(),
            tile_pin,
            state.settings.undo_reopens_closed_tab,
        ))
    }

    #[cfg(not(target_os = "macos"))]
    pub fn menu_catalog(&self) -> Result<Vec<Value>, ControlError> {
        Err(refused(
            "This Ardia has no menu bar the ardia command can read.",
        ))
    }
}

#[cfg(target_os = "macos")]
pub mod catalog {
    use std::collections::HashSet;

    use ardia_engine::macos::menu::{MenuEntry, MenuItem, MenuRole};
    use ardia_state::{BrowserState, EntryId};
    use serde_json::{Value, json};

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

    pub fn rows(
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
                (!twin.hidden)
                    .then(|| submenu(&menu.title, menu.role, &menu.items, &twin.items, &live))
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

    fn classify(
        items: &[MenuItem],
        shown: &[MenuItem],
        live: &HashSet<String>,
    ) -> (Vec<Node>, bool) {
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
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::sync::Arc;

    use ardia_state::commands::Command;
    use serde_json::{Value, json};

    use super::find_row;
    use crate::control_ops::table;
    use crate::coordinator::AppCoordinator;
    use crate::ipc::ControlError;

    const SEP: char = '\u{1F}';

    fn app(background: bool) -> Arc<AppCoordinator> {
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            ardia_state::BrowserState::from_session(
                ardia_state::persistence::session::SessionData::fresh(Default::default()),
                1_795_000_000_000,
            ),
            ardia_state::ids::IdGen::with_launch("socket-menus"),
        ));
        let engine: Arc<dyn ardia_engine::BrowserEngine> =
            Arc::new(ardia_engine::MockBrowserEngine::started());
        let app = AppCoordinator::new(
            store,
            engine,
            crate::CoordinatorConfig {
                background,
                scratch: true,
                ..crate::CoordinatorConfig::default()
            },
        );
        app.start();
        app.pump();
        let window = app.focused_window().expect("a window");
        app.dispatch_action(ardia_state::Action::NewTab {
            window,
            tab: ardia_state::NewTab {
                url: Some("https://menus.example/".into()),
                ..ardia_state::NewTab::default()
            },
        })
        .expect("a page");
        app.pump();
        app
    }

    fn call(app: &AppCoordinator, name: &str, params: Value) -> Result<Value, ControlError> {
        let method = table::find(name).expect("a table method");
        table::answer_now(app, 0, method, &params)
    }

    fn reference(parts: &[&str], identity: &str) -> String {
        format!("{identity}@{}", parts.join(&SEP.to_string()))
    }

    fn bar(app: &AppCoordinator) -> Vec<Value> {
        call(app, "menus.bar", json!({}))
            .expect("the bar")
            .as_array()
            .cloned()
            .expect("rows")
    }

    fn every_row(rows: &[Value], out: &mut Vec<Value>) {
        for row in rows {
            out.push(row.clone());
            if let Some(below) = row.get("submenu").and_then(Value::as_array) {
                every_row(below, out);
            }
        }
    }

    #[test]
    fn the_bar_lists_commands_actions_and_one_row_for_each_built_menu() {
        let app = app(false);
        let rows = bar(&app);
        let new_tab =
            find_row(&rows, &reference(&["File", "New Tab"], "cmd:newTab")).expect("New Tab");
        assert_eq!(new_tab["path"], json!([1, 0]));
        assert_eq!(new_tab["command"], "newTab");
        assert_eq!(new_tab["key"], "t");
        let copy = find_row(&rows, &reference(&["Edit", "Copy"], "sel:copy:")).expect("Copy");
        assert_eq!(copy["action"], "copy:");
        let profiles = find_row(
            &rows,
            &reference(&["Tabs", "Move to Profile"], "dynamic@menu"),
        )
        .expect("Move to Profile is one dynamic row");
        assert_eq!(profiles["dynamic"], true);
        assert!(profiles.get("submenu").is_none());
        let windows = find_row(&rows, &reference(&["Tabs", "Move to Window"], "menu"))
            .expect("Move to Window keeps its static item");
        let listed = windows["submenu"].as_array().expect("its items");
        assert_eq!(
            listed.first().and_then(|r| r["ref"].as_str()),
            Some(
                reference(
                    &["Tabs", "Move to Window", "New Window"],
                    "cmd:moveTabToWindow:new"
                )
                .as_str()
            )
        );
        assert_eq!(
            listed.last().map(|r| &r["ref"]),
            Some(&json!("dynamic@list@Move to Window"))
        );
        assert!(find_row(&rows, "dynamic@list@History").is_some());
        assert!(find_row(&rows, &reference(&["Ardia", "Services"], "dynamic@menu")).is_some());
        let shown = Value::Array(rows.clone()).to_string();
        assert!(!shown.contains("probe"), "the probe entries never show");
        let mut all = Vec::new();
        every_row(&rows, &mut all);
        for row in &all {
            let Some(command) = row.get("command").and_then(Value::as_str) else {
                continue;
            };
            let id = match row.get("arg").and_then(Value::as_str) {
                Some(arg) => format!("{command}:{arg}"),
                None => command.to_owned(),
            };
            assert!(
                Command::parse_id(&id).is_some()
                    || ardia_ui::window::command_home::APP_MENU_COMMANDS.contains(&command),
                "{id} has no handler"
            );
        }
    }

    #[test]
    fn run_bar_runs_a_command_row_through_run_and_refuses_the_rest() {
        let app = app(false);
        let rows = bar(&app);
        let window = app.focused_window().expect("a window");
        let tabs = |app: &AppCoordinator| {
            app.store()
                .snapshot()
                .view_tabs(window.as_str(), None)
                .len()
        };
        let before = tabs(&app);
        let new_tab = reference(&["File", "New Tab"], "cmd:newTab");
        let ran = call(
            &app,
            "menus.runBar",
            json!({ "path": [1, 0], "ref": new_tab }),
        )
        .expect("ran");
        assert_eq!(
            ran,
            json!({ "ok": true, "title": "New Tab", "command": "newTab" })
        );
        app.pump();
        assert!(tabs(&app) > before, "run opened a tab");
        let code = |params: Value| {
            call(&app, "menus.runBar", params)
                .map(|_| "ok")
                .unwrap_or_else(|e| e.code)
        };
        assert_eq!(
            code(json!({ "path": [1, 1], "ref": new_tab })),
            "no_window",
            "path and ref must agree"
        );
        assert_eq!(code(json!({ "path": [1, 0], "ref": "x" })), "no_window");
        assert_eq!(
            code(json!({ "path": [1], "ref": reference(&["File"], "menu") })),
            "no_window"
        );
        let dynamic = find_row(
            &rows,
            &reference(&["Tabs", "Move to Profile"], "dynamic@menu"),
        )
        .expect("row");
        let refused = call(
            &app,
            "menus.runBar",
            json!({ "path": dynamic["path"], "ref": dynamic["ref"] }),
        )
        .expect_err("dynamic rows don't run");
        assert_eq!(refused.code, "refused");
        assert!(refused.message.contains("built from open windows"));
        let quit = find_row(&rows, &reference(&["Ardia", "Quit Ardia"], "cmd:quit")).expect("Quit");
        assert_eq!(
            code(json!({ "path": quit["path"], "ref": quit["ref"] })),
            "refused"
        );
        let copy = find_row(&rows, &reference(&["Edit", "Copy"], "sel:copy:")).expect("Copy");
        let refused = call(
            &app,
            "menus.runBar",
            json!({ "path": copy["path"], "ref": copy["ref"] }),
        )
        .expect_err("Copy acts only through the responder chain");
        assert!(refused.message.contains("responder chain"));
        assert_eq!(code(json!({ "path": [], "ref": new_tab })), "bad_request");
    }

    #[test]
    fn zoom_minimize_all_and_arrange_in_front_run_from_the_bar() {
        let app = app(false);
        let rows = bar(&app);
        let window = app.focused_window().expect("a window");
        app.take_effects();
        let item = |title: &str, action: &str| {
            find_row(
                &rows,
                &reference(&["Window", title], &format!("sel:{action}")),
            )
            .cloned()
            .unwrap_or_else(|| panic!("{title} is in the Window menu"))
        };
        let zoom = item("Zoom", "performZoom:");
        let ran = call(
            &app,
            "menus.runBar",
            json!({ "path": zoom["path"], "ref": zoom["ref"], "window": window.as_str() }),
        )
        .expect("Zoom runs");
        assert_eq!(
            ran,
            json!({ "ok": true, "title": "Zoom", "action": "performZoom:" })
        );
        let asked = app
            .store()
            .snapshot()
            .window(window.as_str())
            .and_then(|w| w.chrome.popover.clone());
        assert_eq!(
            asked,
            Some(ardia_state::windows::Popover::Custom(
                "command:std:performZoom:".into()
            )),
            "Zoom goes to the window, the same path as its menu item"
        );
        for (title, action, effect) in [
            (
                "Minimize All",
                "miniaturizeAll:",
                crate::coordinator::ShellEffect::MinimizeAll,
            ),
            (
                "Arrange in Front",
                "arrangeInFront:",
                crate::coordinator::ShellEffect::ArrangeInFront,
            ),
        ] {
            let row = item(title, action);
            let ran = call(
                &app,
                "menus.runBar",
                json!({ "path": row["path"], "ref": row["ref"] }),
            )
            .unwrap_or_else(|e| panic!("{title}: {}", e.message));
            assert_eq!(ran["title"], title);
            assert!(
                app.take_effects().contains(&effect),
                "{title} reaches the shell"
            );
        }
    }

    #[test]
    fn a_background_ardia_runs_no_menu_bar_item() {
        let app = app(true);
        let rows = bar(&app);
        let new_tab = reference(&["File", "New Tab"], "cmd:newTab");
        let refused = call(
            &app,
            "menus.runBar",
            json!({ "path": [1, 0], "ref": new_tab }),
        )
        .expect_err("refused");
        assert_eq!(refused.code, "refused");
        let minimize = find_row(
            &rows,
            &reference(&["Window", "Minimize"], "sel:performMiniaturize:"),
        )
        .expect("Minimize");
        let refused = call(
            &app,
            "menus.runBar",
            json!({ "path": minimize["path"], "ref": minimize["ref"] }),
        )
        .expect_err("refused");
        assert_eq!(refused.message, super::NATIVE_ITEMS_NEED_VISIBLE);
    }

    #[test]
    fn a_private_window_keeps_the_menu_bar_from_the_socket() {
        let app = app(false);
        app.dispatch_action(ardia_state::Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("a private window");
        app.pump();
        for name in ["menus.bar", "menus.runBar"] {
            let params = if name == "menus.bar" {
                json!({})
            } else {
                json!({ "path": [1, 0], "ref": "x" })
            };
            let refused = call(&app, name, params).expect_err("refused");
            assert_eq!(refused.message, super::PRIVATE_WINDOW_OPEN, "{name}");
        }
    }

    #[test]
    fn page_menus_are_unknown_and_choose_stays_out_of_the_catalog() {
        let app = app(false);
        assert_eq!(
            call(&app, "menus.open", json!({})).expect("listed"),
            json!([])
        );
        assert_eq!(
            call(&app, "menus.dismiss", json!({ "menu": "m1" }))
                .unwrap_err()
                .code,
            "no_window"
        );
        assert_eq!(
            call(&app, "menus.choose", json!({ "menu": "m1", "path": [0] }))
                .unwrap_err()
                .code,
            "no_window"
        );
        assert_eq!(
            call(&app, "menus.choose", json!({ "menu": "m1", "path": [] }))
                .unwrap_err()
                .code,
            "bad_request"
        );
        let names: Vec<String> = crate::control_protocol::catalog()
            .as_array()
            .expect("a catalog")
            .iter()
            .filter_map(|m| m["name"].as_str().map(str::to_owned))
            .collect();
        for name in ["menus.open", "menus.dismiss", "menus.bar", "menus.runBar"] {
            assert!(names.iter().any(|n| n == name), "{name} is listed");
        }
        assert!(!names.iter().any(|n| n == "menus.choose"));
        assert!(crate::control_protocol::is_method("menus.choose"));
    }
}
