use std::sync::Arc;

use ardia_state::commands::Command;
use serde_json::{Value, json};

use crate::control_ops::menus::{NATIVE_ITEMS_NEED_VISIBLE, PRIVATE_WINDOW_OPEN, find_row};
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
    let new_tab = find_row(&rows, &reference(&["File", "New Tab"], "cmd:newTab")).expect("New Tab");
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
    assert_eq!(refused.message, NATIVE_ITEMS_NEED_VISIBLE);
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
        assert_eq!(refused.message, PRIVATE_WINDOW_OPEN, "{name}");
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
