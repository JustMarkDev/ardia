use std::time::Duration;

use serde_json::{Value, json};

use super::table::{Done, Run, SocketMethod};
use super::targets::tab_of;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const METHODS: &[SocketMethod] = &[SocketMethod {
    name: "test.pageWindowDrag",
    mutates: false,
    description: "Whether a press at a point of a tab's page would hand off to the window drag from the top of the page, as the page's renderer decides it: the same page check and Blink listener check the real press runs, without the window, band or layout checks (only with ARDIA_TEST_INPUT=1, macOS). x and y are fractions of the page's width and height",
    params,
    result: "{ tab, eligible }",
    run: Run::Later(probe),
    wait: Some(Duration::from_secs(10)),
}];

fn params() -> Value {
    json!({ "type": "object", "properties": {
        "tab": { "type": "string" },
        "x": { "type": "number", "minimum": 0, "maximum": 1 },
        "y": { "type": "number", "minimum": 0, "maximum": 1 }
    }, "required": ["tab", "x", "y"], "additionalProperties": false })
}

fn probe(c: &AppCoordinator, _connection: u64, params: Value, done: Done) {
    if !crate::synthetic_input::enabled() {
        return done(Err(ControlError::new(
            "refused",
            "test.pageWindowDrag is only available when Ardia starts with ARDIA_TEST_INPUT=1",
        )));
    }
    let Some(press) = crate::page_window_drag::press_now() else {
        return done(Err(ControlError::new(
            "refused",
            "The window drag from the top of a page is macOS only.",
        )));
    };
    let state = c.store().snapshot();
    let tab = match tab_of(&state, params.get("tab")) {
        Ok(tab) => tab,
        Err(problem) => return done(Err(problem)),
    };
    let (Some(engine), Some(engine_tab)) = (c.engine(), c.engine_tab(&tab)) else {
        return done(Err(ControlError::new(
            "failed",
            format!("Tab {tab} has no page open."),
        )));
    };
    let x = params["x"].as_f64().unwrap_or_default();
    let y = params["y"].as_f64().unwrap_or_default();
    let code =
        crate::page_window_drag::hit_test_code(x, y, state.settings.drag_window_from_any_site);
    c.spawn(async move {
        let answer = engine.page_window_drag_hit(engine_tab, press, &code).await;
        done(match answer {
            Ok(eligible) => Ok(json!({ "tab": tab.as_str(), "eligible": eligible })),
            Err(problem) => Err(ControlError::new("failed", problem.to_string())),
        });
    });
}
