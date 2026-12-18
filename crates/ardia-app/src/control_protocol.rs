use serde_json::{Map, Value, json};

use crate::ipc::ControlError;

pub const SOCKET_NAME: &str = "ArdiaControl.sock";
pub const PROTOCOL: u64 = 4;
pub const MIN_CLIENT_PROTOCOL: u64 = 4;
pub const MAX_ID_BYTES: usize = 256;
pub const CONTROL_OFF: &str = "Control is off.";
pub const OPEN_QUEUED: &str = "open_queued";
pub const OPEN_URLS: &str = "open_urls";
pub const OPEN_WINDOW: &str = "open_window";
pub const QUITTING: &str = "Ardia is quitting.";
pub const NO_ANSWER_IN_TIME: &str = "Ardia didn't answer in time; the request may still run.";

#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub id: Value,
    pub method: String,
    pub params: Value,
    pub activation: ardia_engine::LinkActivation,
}

fn usable_id(id: &Value) -> bool {
    match id {
        Value::String(text) => text.len() <= MAX_ID_BYTES,
        Value::Number(number) => {
            number
                .as_i64()
                .is_some_and(|n| n.unsigned_abs() < (1 << 53))
                || number.as_u64().is_some_and(|n| n < (1 << 53))
        }
        _ => false,
    }
}

fn whole_numbers(value: &mut Value) -> bool {
    match value {
        Value::Number(number) if number.is_f64() => match number.as_f64() {
            Some(f) if f.fract() == 0.0 && f.abs() < (1u64 << 53) as f64 => {
                *value = Value::from(f as i64);
                true
            }
            _ => false,
        },
        Value::Array(items) => items
            .iter_mut()
            .fold(false, |changed, item| whole_numbers(item) | changed),
        Value::Object(fields) => fields
            .values_mut()
            .fold(false, |changed, item| whole_numbers(item) | changed),
        _ => false,
    }
}

pub fn parse_request(line: &[u8]) -> Result<Request, (Value, ControlError)> {
    let bad = |id, message: &str| (id, ControlError::new("bad_request", message));
    let Ok(doc) = serde_json::from_slice::<Value>(line) else {
        return Err(bad(Value::Null, "The line isn't JSON."));
    };
    let Value::Object(mut doc) = doc else {
        return Err(bad(Value::Null, "A request is a JSON object."));
    };
    let id = doc.get("id").cloned().unwrap_or(Value::Null);
    if !usable_id(&id) {
        return Err((
            Value::Null,
            ControlError::new(
                "bad_request",
                format!(
                    "A request needs an id: a safe integer, or a well-formed string of at most {MAX_ID_BYTES} UTF-8 bytes."
                ),
            ),
        ));
    }
    let Some(method) = doc.get("method").and_then(Value::as_str).map(str::to_owned) else {
        return Err(bad(id, "A request needs a method."));
    };
    let params = match doc.remove("params") {
        None => Value::Object(Map::new()),
        Some(mut params @ Value::Object(_)) => {
            if whole_numbers(&mut params) {
                ardia_telemetry::counts::count("cli_whole_decimals");
            }
            params
        }
        Some(_) => {
            return Err(bad(id, "params must be an object."));
        }
    };
    let activation = if matches!(method.as_str(), "open_url" | OPEN_URLS) {
        ardia_engine::LinkActivation::from_wire(doc.get("activationToken"), doc.get("focus"))
    } else {
        Default::default()
    };
    Ok(Request {
        id,
        method,
        params,
        activation,
    })
}

pub fn hello(version: &str) -> Value {
    json!({
        "app": "Ardia",
        "version": version,
        "protocol": PROTOCOL,
        "minClientProtocol": MIN_CLIENT_PROTOCOL,
    })
}

pub fn client_protocol_problem(params: &Value, version: &str) -> Option<ControlError> {
    let asked = match params.get("protocol") {
        None | Some(Value::Null) => return None,
        Some(asked) => asked.as_u64().filter(|n| *n >= 1 && *n < (1 << 53)),
    };
    let Some(asked) = asked else {
        return Some(ControlError::new(
            "bad_request",
            "protocol must be a whole number.",
        ));
    };
    (asked < MIN_CLIENT_PROTOCOL).then(|| {
        ControlError::new(
            "unsupported_protocol",
            format!(
                "This ardia command speaks control protocol {asked}, and Ardia {version} needs {MIN_CLIENT_PROTOCOL} or later: update the command (Settings › Plugins, or its install.sh)."
            ),
        )
    })
}

pub fn unknown_method(method: &str) -> ControlError {
    ControlError::new("unknown_method", format!("There's no method {method}."))
}

pub struct MethodSpec {
    pub name: &'static str,
    pub area: &'static str,
    pub mutates: bool,
    pub description: &'static str,
    pub params: fn() -> Value,
    pub result: &'static str,
}

fn none() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn tab_only() -> Value {
    json!({ "type": "object", "properties": { "tab": { "type": "string" } }, "required": ["tab"], "additionalProperties": false })
}

pub const CATALOG: &[MethodSpec] = &[
    MethodSpec {
        name: "hello",
        area: "control",
        mutates: false,
        description: "Say which control protocol the client speaks and who it is; answers Ardia's version and protocol.",
        params: || {
            json!({ "type": "object", "properties": {
                "protocol": { "type": "integer", "minimum": 1 },
                "caller": { "type": "object", "properties": { "name": { "type": "string" }, "app": { "type": "string" } } }
            }, "additionalProperties": false })
        },
        result: "{ app, version, protocol, minClientProtocol }",
    },
    MethodSpec {
        name: "caller",
        area: "control",
        mutates: false,
        description: "Show this connection's caller in the control pill.",
        params: none,
        result: "{ ok }",
    },
    MethodSpec {
        name: "methods",
        area: "control",
        mutates: false,
        description: "Every method this Ardia answers, with its params and result.",
        params: none,
        result: "[{ name, area, mutates, description, params, result }]",
    },
    MethodSpec {
        name: "run",
        area: "commands",
        mutates: true,
        description: "Run a menu command by id, as the menu does, in a window or on a tab the ardia command may use.",
        params: || {
            json!({ "type": "object", "properties": {
                "command": { "type": "string" }, "arg": { "type": "string" },
                "window": { "type": "string" }, "tab": { "type": "string" }
            }, "required": ["command"], "additionalProperties": false })
        },
        result: "{ ok }",
    },
    MethodSpec {
        name: "commands",
        area: "commands",
        mutates: false,
        description: "The menu commands run takes.",
        params: none,
        result: "[{ id, title, scope, variants }]",
    },
    MethodSpec {
        name: "workspace",
        area: "workspace",
        mutates: false,
        description: "The sidebar tree of a window or profile: pinned, groups and tabs.",
        params: || {
            json!({ "type": "object", "properties": {
                "window": { "type": ["string", "null"] }, "profile": { "type": ["string", "null"] }, "usage": { "type": "boolean" }
            }, "additionalProperties": false })
        },
        result: "{ profiles, windows: [{ id, kind, focused, profile, profileName, activeTab, spaces: [{ profile, profileName, shown, activeTab, topApps, pinned, tabs }] }] }",
    },
    MethodSpec {
        name: "apply",
        area: "apply",
        mutates: true,
        description: "A batch of ops on tabs, groups and pins: open, tab.*, group.*.",
        params: || json!({ "type": "object", "properties": { "ops": { "type": "array" } }, "required": ["ops"], "additionalProperties": false }),
        result: "{ ok, applied, results, error?, tabs, groups, windows }",
    },
    MethodSpec {
        name: "subscribe",
        area: "subscribe",
        mutates: true,
        description: "Receive events on this connection; replaces this connection's earlier subscription.",
        params: || {
            json!({ "type": "object", "properties": {
                "events": { "type": "array", "items": { "type": "string" } },
                "fullUrls": { "type": "boolean" },
                "idle": { "type": "object", "properties": { "tab": { "type": "array", "items": { "type": "integer" } }, "user": { "type": "array", "items": { "type": "integer" } } }, "additionalProperties": false },
                "hooks": { "type": ["array", "null"] }
            }, "required": ["events"], "additionalProperties": false })
        },
        result: "{ ok, served, revisions? }",
    },
    MethodSpec {
        name: "answer",
        area: "control",
        mutates: true,
        description: "Answer a decide hook; Ardia acts on the answer.",
        params: || {
            json!({ "type": "object", "properties": {
                "decide": { "type": "string" },
                "answer": {}
            }, "required": ["decide"], "additionalProperties": false })
        },
        result: "{ ok }",
    },
    MethodSpec {
        name: "tabs.list",
        area: "tabs",
        mutates: false,
        description: "Every tab the command may use, with its pin, group, split, page state and times.",
        params: || json!({ "type": "object", "properties": { "window": { "type": "string" }, "profile": { "type": "string" } }, "additionalProperties": false }),
        result: "[tab]",
    },
    MethodSpec {
        name: "tabs.hold",
        area: "tabs",
        mutates: false,
        description: "Keep tabs an ardia command session is using loaded: Ardia's own tab budget doesn't put them to sleep for the next seconds (default 120, at most 300), or until this connection closes with untilDisconnect.",
        params: || {
            json!({ "type": "object", "properties": {
                "session": { "type": "string", "pattern": "^[A-Za-z0-9._-]{1,64}$" },
                "tabs": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 32 },
                "seconds": { "type": "integer", "minimum": 1, "maximum": 300 },
                "untilDisconnect": { "type": "boolean" },
                "live": { "type": "boolean" }
            }, "required": ["session", "tabs"], "additionalProperties": false })
        },
        result: "{ held, gone, seconds, untilDisconnect?, live?, engineKeeps? }",
    },
    MethodSpec {
        name: "tabs.consoleDelta",
        area: "tabs",
        mutates: false,
        description: "Console warnings and errors and uncaught page exceptions a tab logged since a watermark.",
        params: || {
            json!({ "type": "object", "properties": {
                "tab": { "type": "string" }, "after": { "type": "integer", "minimum": 0 },
                "generation": { "type": "integer", "minimum": 0 }, "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
            }, "required": ["tab"], "additionalProperties": false })
        },
        result: "{ entries, generation, reset, next, last, dropped, withheld, errors, more }",
    },
    MethodSpec {
        name: "tabs.release",
        area: "tabs",
        mutates: false,
        description: "Let the tabs a session held with tabs.hold sleep again.",
        params: || json!({ "type": "object", "properties": { "session": { "type": "string", "pattern": "^[A-Za-z0-9._-]{1,64}$" } }, "required": ["session"], "additionalProperties": false }),
        result: "{ released }",
    },
    MethodSpec {
        name: "tabs.get",
        area: "tabs",
        mutates: false,
        description: "One tab.",
        params: tab_only,
        result: "tab",
    },
    MethodSpec {
        name: "tabs.navigate",
        area: "tabs",
        mutates: true,
        description: "Load a URL in a tab, as typing it in the address bar does.",
        params: || json!({ "type": "object", "properties": { "tab": { "type": "string" }, "url": { "type": "string" } }, "required": ["tab", "url"], "additionalProperties": false }),
        result: "tab",
    },
    MethodSpec {
        name: "tabs.reload",
        area: "tabs",
        mutates: true,
        description: "Reload a tab's page.",
        params: || json!({ "type": "object", "properties": { "tab": { "type": "string" }, "bypassCache": { "type": "boolean" } }, "required": ["tab"], "additionalProperties": false }),
        result: "{ ok }",
    },
    MethodSpec {
        name: "tabs.back",
        area: "tabs",
        mutates: true,
        description: "Go back in a tab's history.",
        params: tab_only,
        result: "{ ok }",
    },
    MethodSpec {
        name: "tabs.forward",
        area: "tabs",
        mutates: true,
        description: "Go forward in a tab's history.",
        params: tab_only,
        result: "{ ok }",
    },
    MethodSpec {
        name: "tabs.duplicate",
        area: "tabs",
        mutates: true,
        description: "Duplicate a tab beside it.",
        params: tab_only,
        result: "tab",
    },
    MethodSpec {
        name: "tabs.setPinnedUrl",
        area: "tabs",
        mutates: true,
        description: "Make a pinned tab's home its current page, or the URL given.",
        params: || json!({ "type": "object", "properties": { "tab": { "type": "string" }, "url": { "type": "string" } }, "required": ["tab"], "additionalProperties": false }),
        result: "tab",
    },
    MethodSpec {
        name: "tabs.returnToPinnedUrl",
        area: "tabs",
        mutates: true,
        description: "Take a pinned tab back to its home.",
        params: tab_only,
        result: "tab",
    },
    MethodSpec {
        name: "closed.list",
        area: "closed",
        mutates: false,
        description: "Recently closed tabs, windows and groups of a window's profile, newest first, as its History menu lists them.",
        params: || json!({ "type": "object", "properties": { "window": { "type": "string" } }, "additionalProperties": false }),
        result: "[{ id, kind, closedAt, … }]",
    },
    MethodSpec {
        name: "closed.clear",
        area: "closed",
        mutates: true,
        description: "Forget what closed.list lists for the same window.",
        params: || json!({ "type": "object", "properties": { "window": { "type": "string" } }, "additionalProperties": false }),
        result: "{ cleared }",
    },
    MethodSpec {
        name: "windows",
        area: "windows",
        mutates: false,
        description: "Every window the ardia command may use, with its tabs.",
        params: none,
        result: "[{ id, kind, focused, profile, profileName, tabs: [{ id, url, title, profile, active, pinned, group }] }]",
    },
    MethodSpec {
        name: "closed.restore",
        area: "tabs",
        mutates: true,
        description: "Reopen a closed tab, window or group.",
        params: || {
            json!({ "type": "object", "properties": {
                "id": { "type": "string" }, "window": { "type": "string" }
            }, "required": ["id"], "additionalProperties": false })
        },
        result: "{ tabs }",
    },
    MethodSpec {
        name: "control.devtoolsEndpoint",
        area: "control",
        mutates: false,
        description: "The engine's DevTools token connection for ardia browse: its loopback port, its token and the generation they belong to.",
        params: none,
        result: "{ port, token, generation }",
    },
    MethodSpec {
        name: "status",
        area: "app",
        mutates: false,
        description: "The app's version, engine and window and tab counts, and with ARDIA_TEST_INPUT=1 the state of the last mouse gesture.",
        params: none,
        result: "{ version, engine, started, shuttingDown, windows, tabs, liveTabs, profiles, focusedWindow, activeTab, mouseGesture? }",
    },
    MethodSpec {
        name: "open_url",
        area: "tabs",
        mutates: true,
        description: "Open a link as if another app had opened it.",
        params: || json!({ "type": "object", "properties": { "url": { "type": "string" } }, "required": ["url"], "additionalProperties": false }),
        result: "{ opened }",
    },
    MethodSpec {
        name: OPEN_URLS,
        area: "tabs",
        mutates: true,
        description: "Open up to 64 links from one launch as if another app had opened them together, keeping their order.",
        params: || json!({ "type": "object", "properties": { "urls": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 64 } }, "required": ["urls"], "additionalProperties": false }),
        result: "{ opened }",
    },
    MethodSpec {
        name: OPEN_WINDOW,
        area: "windows",
        mutates: true,
        description: "Open a new window for a launch, private when asked, with up to 64 links or search text in its tabs.",
        params: crate::launch_open::window_params_schema,
        result: "Without more, { opened, links }. Instance handoffs with more, including more: false, return { accepted, continuation? }.",
    },
    MethodSpec {
        name: OPEN_QUEUED,
        area: "tabs",
        mutates: true,
        description: "Open the links another launch left in the launch queue, its own record first.",
        params: || json!({ "type": "object", "properties": { "record": { "type": "string" } }, "additionalProperties": false }),
        result: "{ opened }",
    },
    MethodSpec {
        name: "new_tab",
        area: "tabs",
        mutates: true,
        description: "Open a new tab in a window.",
        params: || {
            json!({ "type": "object", "properties": {
                "window": { "type": "string" }, "url": { "type": "string" }, "background": { "type": "boolean" }
            }, "additionalProperties": false })
        },
        result: "{ tab, window }",
    },
    MethodSpec {
        name: "list_tabs",
        area: "tabs",
        mutates: false,
        description: "Every tab in the regular windows.",
        params: none,
        result: "[{ id, window, profile, url, title, active, pinned, split, loading, canGoBack, live }]",
    },
    MethodSpec {
        name: "navigate",
        area: "tabs",
        mutates: true,
        description: "Load a URL in a tab; it takes the URLs tabs.navigate takes.",
        params: || {
            json!({ "type": "object", "properties": {
                "tab": { "type": "string" }, "url": { "type": "string" }
            }, "required": ["tab", "url"], "additionalProperties": false })
        },
        result: "{ tab }",
    },
    MethodSpec {
        name: "activate_tab",
        area: "tabs",
        mutates: true,
        description: "Switch to a tab.",
        params: tab_only,
        result: "{ tab }",
    },
    MethodSpec {
        name: "close_tab",
        area: "tabs",
        mutates: true,
        description: "Close a tab.",
        params: tab_only,
        result: "{ closed } or { tab, closed: false, asking: true }",
    },
    MethodSpec {
        name: "eval_command",
        area: "commands",
        mutates: true,
        description: "Run a menu command by id and say whether the app or the UI ran it.",
        params: || {
            json!({ "type": "object", "properties": {
                "command": { "type": "string" }, "arg": { "type": "string" }
            }, "required": ["command"], "additionalProperties": false })
        },
        result: "{ ran, by }",
    },
    MethodSpec {
        name: "input",
        area: "test",
        mutates: true,
        description: "Send synthetic mouse and key input to a window (only with ARDIA_TEST_INPUT=1).",
        params: || json!({ "type": "object" }),
        result: "{ queued, window }",
    },
    MethodSpec {
        name: "profile",
        area: "app",
        mutates: false,
        description: "Read the built-in profiler: span, frame and main-thread timings with p50/p90/p99, scroll, momentum and pinch input-to-display latency, recent hangs with what was running, and the slowest actions.",
        params: none,
        result: "{ enabled, mode, spans: { <name>: { count, mean_ms, p50_ms, p90_ms, p99_ms, max_ms, total_ms } }, frames: { main|settings|onboarding|little: { frames, late, dropped, layout, prepaint, paint, draw, handoff, frame, input_to_frame } }, input_latency: { main|settings|onboarding|little: { scroll|momentum|magnify: { count, mean_ms, p50_ms, p90_ms, p99_ms, max_ms, total_ms, late, under_17ms, 17_33ms, 33_50ms, 50_100ms, over_100ms } } }, main_thread, hangs, actions, trace, memory_bytes }",
    },
    MethodSpec {
        name: "quit",
        area: "app",
        mutates: true,
        description: "Quit Ardia.",
        params: none,
        result: "{ quitting }",
    },
];

fn spec_row(spec: &MethodSpec) -> Value {
    json!({ "name": spec.name, "area": spec.area, "mutates": spec.mutates, "description": spec.description, "params": (spec.params)(), "result": spec.result })
}

pub fn catalog() -> Value {
    static CACHED: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
        Value::Array(
            CATALOG
                .iter()
                .map(spec_row)
                .chain(crate::control_ops::table::listed().map(|m| m.catalog_row()))
                .collect(),
        )
    });
    CACHED.clone()
}

pub fn is_method(name: &str) -> bool {
    CATALOG.iter().any(|spec| spec.name == name) || crate::control_ops::table::find(name).is_some()
}

pub const LINE_BYTE_LIMIT: usize = 1024 * 1024;
const FAILURE_MESSAGE_CHARS: usize = 1024;
const TOO_BIG: &str = "The reply would be over 1 MiB, the most a line can carry; ask for less (a smaller limit, a later offset, a folder, a window or a lower depth).";
const WROTE: &str = "The change was made; the full result was over 1 MiB, so read it back with the matching read method.";
const WROTE_PART: &str = "Part of the change was made (applied says how much, error what stopped it); the full result was over 1 MiB, so read it back with the matching read method.";

pub fn mutates(method: &str) -> bool {
    CATALOG
        .iter()
        .any(|spec| spec.name == method && spec.mutates)
        || crate::control_ops::table::find(method).is_some_and(|m| m.mutates)
}

fn fits_on_line(line: &str) -> bool {
    line.len() < LINE_BYTE_LIMIT
}

fn chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn summary(value: &Value) -> Map<String, Value> {
    let mut kept = Map::new();
    if let Some(fields) = value.as_object() {
        for (key, field) in fields {
            match field {
                Value::Array(list) => {
                    kept.insert(key.clone(), json!({ "count": list.len() }));
                }
                Value::String(text) => {
                    kept.insert(key.clone(), Value::String(chars(text, 256)));
                }
                Value::Number(_) | Value::Bool(_) | Value::Null => {
                    kept.insert(key.clone(), field.clone());
                }
                Value::Object(_) => {}
            }
        }
    }
    kept
}

fn failure_of(result: &Map<String, Value>, counted: bool) -> Option<Map<String, Value>> {
    let error = result.get("error")?.as_object()?;
    let mut kept = summary(&Value::Object(error.clone()));
    let message = error.get("message").map_or_else(String::new, |m| match m {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    });
    kept.insert(
        "message".into(),
        Value::String(chars(&message, FAILURE_MESSAGE_CHARS)),
    );
    kept.remove("changed");
    if let Some(changed) = error.get("changed").filter(|c| c.is_object()) {
        let changed = if counted {
            Value::Object(summary(changed))
        } else {
            changed.clone()
        };
        kept.insert("changed".into(), changed);
    }
    Some(kept)
}

fn compact_write(id: &Value, result: &Value) -> String {
    let empty = Map::new();
    let fields = result.as_object().unwrap_or(&empty);
    let ok = fields.get("ok") != Some(&Value::Bool(false));
    let hint = if ok { WROTE } else { WROTE_PART };
    for counted in [false, true] {
        let mut receipt = summary(result);
        receipt.insert("ok".into(), Value::Bool(ok));
        receipt.insert("oversized".into(), Value::Bool(true));
        if let Some(failure) = failure_of(fields, counted) {
            receipt.insert("error".into(), Value::Object(failure));
        }
        receipt.insert("hint".into(), Value::String(hint.into()));
        let line = json!({ "id": id, "result": receipt }).to_string();
        if fits_on_line(&line) {
            return line;
        }
    }
    let mut receipt = Map::new();
    receipt.insert("ok".into(), Value::Bool(ok));
    receipt.insert("oversized".into(), Value::Bool(true));
    if let Some(applied) = fields.get("applied").filter(|a| a.is_number()) {
        receipt.insert("applied".into(), applied.clone());
    }
    if let Some(failure) = failure_of(fields, true) {
        let message = failure
            .get("message")
            .and_then(Value::as_str)
            .map(|m| chars(m, 256))
            .unwrap_or_default();
        receipt.insert(
            "error".into(),
            json!({
                "index": failure.get("index").cloned().unwrap_or(Value::Null),
                "code": failure.get("code").cloned().unwrap_or(Value::Null),
                "message": message,
            }),
        );
    }
    receipt.insert("hint".into(), Value::String(hint.into()));
    json!({ "id": id, "result": receipt }).to_string()
}

pub fn fitted_reply(reply: &Value, mutating: bool) -> String {
    let line = reply.to_string();
    if fits_on_line(&line) {
        return line;
    }
    ardia_telemetry::counts::count("cli_socket_lines_shrunk");
    let id = reply.get("id").cloned().unwrap_or(Value::Null);
    let id = if id.to_string().len() > MAX_ID_BYTES * 6 + 2 {
        Value::Null
    } else {
        id
    };
    if let Some(error) = reply.get("error") {
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .map_or("failed", |code| code);
        let message = error.get("message").map_or_else(String::new, |m| match m {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        });
        return json!({ "id": id, "error": { "code": chars(code, 64), "message": chars(&message, 4096) } })
            .to_string();
    }
    let result = reply.get("result").cloned().unwrap_or(Value::Null);
    if mutating {
        return compact_write(&id, &result);
    }
    json!({ "id": id, "error": { "code": "failed", "message": TOO_BIG } }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_over_a_mebibyte_are_fitted_and_writes_keep_a_compact_receipt() {
        let huge = "x".repeat(LINE_BYTE_LIMIT + 10);
        let read = fitted_reply(&json!({ "id": 3, "result": { "rows": [huge] } }), false);
        assert!(read.len() < LINE_BYTE_LIMIT);
        let read: Value = serde_json::from_str(&read).expect("json");
        assert_eq!(read["id"], 3);
        assert_eq!(read["error"]["code"], "failed");
        assert!(mutates("apply"));
        assert!(!mutates("windows"));
        let wrote = fitted_reply(
            &json!({ "id": "w", "result": { "ok": false, "applied": 2, "results": [huge], "error": { "index": 2, "code": "refused", "message": huge, "changed": { "tabs": [1, 2] } } } }),
            true,
        );
        assert!(wrote.len() < LINE_BYTE_LIMIT);
        let wrote: Value = serde_json::from_str(&wrote).expect("json");
        assert_eq!(wrote["result"]["ok"], false);
        assert_eq!(wrote["result"]["oversized"], true);
        assert_eq!(wrote["result"]["applied"], 2);
        assert_eq!(wrote["result"]["results"], json!({ "count": 1 }));
        assert_eq!(wrote["result"]["error"]["code"], "refused");
        assert_eq!(
            wrote["result"]["error"]["message"]
                .as_str()
                .map(|m| m.chars().count()),
            Some(FAILURE_MESSAGE_CHARS)
        );
        let failed = fitted_reply(
            &json!({ "id": 1, "error": { "code": "failed", "message": huge } }),
            true,
        );
        assert!(failed.len() < 8192);
        let small = json!({ "id": 1, "result": { "ok": true } });
        assert_eq!(fitted_reply(&small, true), small.to_string());
    }

    fn refused(line: &str) -> (Value, ControlError) {
        parse_request(line.as_bytes()).expect_err("refused")
    }

    #[test]
    fn requests_are_checked_like_the_old_socket() {
        assert_eq!(refused("{nope").1.message, "The line isn't JSON.");
        assert_eq!(refused("[1]").1.message, "A request is a JSON object.");
        let (id, error) = refused(r#"{"method":"status"}"#);
        assert_eq!(id, Value::Null);
        assert_eq!(error.code, "bad_request");
        assert!(error.message.starts_with("A request needs an id"));
        assert_eq!(refused(r#"{"id":1.5,"method":"status"}"#).0, Value::Null);
        assert_eq!(
            refused(r#"{"id":9007199254740992,"method":"status"}"#).0,
            Value::Null
        );
        let long = "x".repeat(MAX_ID_BYTES + 1);
        assert_eq!(
            refused(&json!({"id": long, "method": "status"}).to_string()).0,
            Value::Null
        );
        let (id, error) = refused(r#"{"id":"a","params":{}}"#);
        assert_eq!(id, json!("a"));
        assert_eq!(error.message, "A request needs a method.");
        assert_eq!(
            refused(r#"{"id":2,"method":"status","params":[1]}"#)
                .1
                .message,
            "params must be an object."
        );
        let ok = parse_request(br#"{"id":9007199254740991,"method":"status"}"#).expect("ok");
        assert_eq!(ok.params, json!({}));
        let whole = parse_request(
            br#"{"id":3,"method":"devtools.send","params":{"session":3.0,"at":[20.0,-0.0,1.5],"far":1e300,"top":9007199254740991.0,"under":0.9999999999999999}}"#,
        )
        .expect("ok");
        assert_eq!(whole.params["session"].as_i64(), Some(3));
        assert_eq!(whole.params["at"], json!([20, 0, 1.5]));
        assert_eq!(whole.params["far"], json!(1e300));
        assert_eq!(whole.params["top"].as_i64(), Some(9_007_199_254_740_991));
        assert_eq!(whole.params["under"], json!(0.9999999999999999));
    }

    #[test]
    fn hello_speaks_protocol_4() {
        assert_eq!(
            hello("1.0"),
            json!({"app": "Ardia", "version": "1.0", "protocol": 4, "minClientProtocol": 4})
        );
        assert!(client_protocol_problem(&json!({}), "1.0").is_none());
        assert!(client_protocol_problem(&json!({"protocol": 4}), "1.0").is_none());
        assert!(client_protocol_problem(&json!({"protocol": 9}), "1.0").is_none());
        let old = client_protocol_problem(&json!({"protocol": 3}), "1.0").expect("too old");
        assert_eq!(old.code, "unsupported_protocol");
        assert_eq!(
            old.message,
            "This ardia command speaks control protocol 3, and Ardia 1.0 needs 4 or later: update the command (Settings › Plugins, or its install.sh)."
        );
        assert_eq!(
            client_protocol_problem(&json!({"protocol": "4"}), "1.0")
                .expect("bad")
                .code,
            "bad_request"
        );
        assert_eq!(
            unknown_method("teleport").message,
            "There's no method teleport."
        );
    }

    #[test]
    fn launch_handoff_catalog_distinguishes_handoff_from_legacy_windows() {
        let listed = catalog();
        let method = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == OPEN_WINDOW)
            .unwrap();
        let forms = &method["params"]["oneOf"];
        assert_eq!(forms[0]["additionalProperties"], false);
        assert!(forms[0]["properties"].get("more").is_none());
        assert_eq!(forms[1]["required"], json!(["private", "more"]));
        assert_eq!(forms[1]["then"]["required"], json!(["urls"]));
        assert_eq!(forms[1]["then"]["properties"]["urls"]["minItems"], 1);
        assert!(method["result"].as_str().unwrap().contains("more: false"));
    }

    #[test]
    fn the_catalog_lists_every_method_with_a_schema() {
        let listed = catalog();
        let names: Vec<&str> = listed
            .as_array()
            .expect("list")
            .iter()
            .filter_map(|m| m["name"].as_str())
            .collect();
        for name in [
            "hello",
            "caller",
            "methods",
            "run",
            "status",
            "input",
            "open_url",
            "open_urls",
            "open_window",
            "profile",
        ] {
            assert!(names.contains(&name), "{name} is listed");
        }
        assert!(
            listed
                .as_array()
                .expect("list")
                .iter()
                .all(|m| m["params"]["type"] == "object" && m["mutates"].is_boolean())
        );
    }
}
