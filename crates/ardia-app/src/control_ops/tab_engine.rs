use std::time::Duration;

use crate::control_ops::interceptors::with_tab;
use ardia_state::TabId;
use serde_json::{Map, Value, json};

use super::redact::{redact_text, redact_url};
use super::source_maps::safe_whole;
pub use super::tab_engine_act::checked_act_params;
use super::tab_engine_act::{ACT_KEYS, ACT_WHOLE_KEYS, act_params};
use super::table::{Done, Run, SocketMethod};
use super::targets::{Serving, tab_of};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const DEFAULT_DIAGNOSTICS_LIMIT: u64 = 200;
pub const MAX_DIAGNOSTICS_LIMIT: u64 = 500;
const MISSING: &str = "This Ardia's engine can't do that yet; update Ardia.";
const NOT_PAINTED: &str =
    "The tab's page didn't draw a frame within 1 s, so it can't take input yet; try again.";
pub const INPUT_ACTIONS: [&str; 8] = [
    "click", "dblclick", "move", "down", "up", "wheel", "key", "text",
];
const INPUT_BUTTONS: [&str; 2] = ["left", "middle"];
const INPUT_MODIFIERS: [&str; 4] = ["shift", "control", "alt", "meta"];
pub(super) const MAX_COORDINATE: f64 = 100_000.0;
const MAX_WHEEL_DELTA: f64 = 10_000.0;
const MAX_TEXT_LENGTH: usize = 4096;
const MAX_KEY_LENGTH: usize = 32;

pub const PLUGIN_LOCAL_PAGE: &str =
    "Plugins can't read a tab showing a file on this computer or a privileged page.";
pub const PLUGIN_FILE_ISOLATION_UNCONFIRMED: &str =
    "This Ardia engine build can't enforce file-page isolation for plugin page reads.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageReader {
    Anyone,
    Plugin,
}

pub fn plugin_refuses_tab(state: &ardia_state::BrowserState, tab: &TabId) -> bool {
    state.tab(tab.as_str()).is_none_or(|tab| {
        crate::plugins::v3::env::shows_local_file(&tab.url)
            || crate::plugins::v3::host::browser::disallowed_url(&tab.url)
    })
}

pub struct EngineTab {
    pub tab: TabId,
    pub chrome_tab: i32,
    pub profile: String,
}

pub fn engine_tab(c: &AppCoordinator, tab: &TabId) -> Option<EngineTab> {
    let state = c.store().snapshot();
    let profile = state
        .tab(tab.as_str())
        .map(|t| state.engine_profile(&t.profile_id))
        .unwrap_or_default();
    let engine = c.engine()?;
    let live = c.engine_tab(tab)?;
    let info = engine.tab_info(live).ok()?;
    Some(EngineTab {
        tab: tab.clone(),
        chrome_tab: info.tab_id,
        profile,
    })
}

pub fn engine_failure(problem: impl std::fmt::Display) -> ControlError {
    ControlError::new("failed", problem.to_string())
}

fn no_page(tab: &TabId) -> ControlError {
    ControlError::new("failed", format!("Tab {tab} has no page open."))
}

fn defined(params: &Value, keys: &[&str], into: &mut Map<String, Value>) {
    for key in keys {
        if let Some(value) = params.get(*key) {
            into.insert((*key).to_owned(), value.clone());
        }
    }
}

pub fn call_engine(
    c: &AppCoordinator,
    name: &'static str,
    target: &EngineTab,
    args: Map<String, Value>,
    serving: Serving,
    shape: impl FnOnce(Value) -> Result<Value, ControlError> + 'static,
    done: Done,
) {
    let Some(engine) = c.engine() else {
        return done(Err(no_page(&target.tab)));
    };
    let mut args = args;
    args.insert("tab".into(), json!(target.chrome_tab));
    let reply = engine.call_service(name, &target.profile, &Value::Object(args).to_string());
    c.spawn(async move {
        let answer = reply.await;
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        done(answer.map_err(engine_failure).and_then(shape))
    });
}

fn shape_page_answer(
    tab: &TabId,
    reader: PageReader,
    mut answer: Value,
) -> Result<Value, ControlError> {
    if reader == PageReader::Plugin {
        let confirmed = answer
            .as_object_mut()
            .and_then(|fields| fields.remove("allowFilePages"))
            .and_then(|value| value.as_bool())
            == Some(false);
        if !confirmed {
            return Err(ControlError::new(
                "unsupported",
                PLUGIN_FILE_ISOLATION_UNCONFIRMED,
            ));
        }
    }
    Ok(with_tab(tab, answer))
}

fn target_tab(
    c: &AppCoordinator,
    params: &Value,
    method: &'static str,
    connection: u64,
) -> Result<(EngineTab, Serving), ControlError> {
    let state = c.store().snapshot();
    let tab = tab_of(&state, params.get("tab"))?;
    let target = engine_tab(c, &tab).ok_or_else(|| no_page(&tab))?;
    Ok((target, Serving::new(c, connection, method)))
}

struct Forward {
    method: &'static str,
    engine_call: &'static str,
    keys: &'static [&'static str],
}

fn forward(
    c: &AppCoordinator,
    connection: u64,
    params: Value,
    done: Done,
    method: &'static str,
    engine_call: &'static str,
    keys: &'static [&'static str],
) {
    forward_as(
        c,
        connection,
        params,
        done,
        Forward {
            method,
            engine_call,
            keys,
        },
        PageReader::Anyone,
    );
}

fn forward_with_transform(
    c: &AppCoordinator,
    connection: u64,
    params: Value,
    done: Done,
    route: Forward,
    reader: PageReader,
    transform: fn(Value) -> Value,
) {
    let Forward {
        method,
        engine_call,
        keys,
    } = route;
    let (target, serving) = match target_tab(c, &params, method, connection) {
        Ok(found) => found,
        Err(problem) => return done(Err(problem)),
    };
    let mut args = Map::new();
    if reader == PageReader::Plugin {
        if plugin_refuses_tab(&c.store().snapshot(), &target.tab) {
            return done(Err(ControlError::new("refused", PLUGIN_LOCAL_PAGE)));
        }
        args.insert("allowFilePages".into(), json!(false));
    }
    args.insert("owner".into(), json!(super::devtools::owner_of(connection)));
    defined(&params, keys, &mut args);
    let tab = target.tab.clone();
    call_engine(
        c,
        engine_call,
        &target,
        args,
        serving,
        move |answer| shape_page_answer(&tab, reader, answer).map(transform),
        done,
    );
}

fn forward_as(
    c: &AppCoordinator,
    connection: u64,
    params: Value,
    done: Done,
    route: Forward,
    reader: PageReader,
) {
    forward_with_transform(c, connection, params, done, route, reader, |v| v);
}

fn point_problem(params: &Value) -> Option<ControlError> {
    let has_ref = params.get("ref").is_some();
    let has_x = params.get("x").is_some();
    let has_y = params.get("y").is_some();
    let has_point = has_x || has_y;
    (has_ref == has_point || (has_point && !(has_x && has_y))).then(|| {
        ControlError::new(
            "bad_request",
            "Give a ref, or a point as x and y, not both.",
        )
    })
}

const SNAPSHOT: Forward = Forward {
    method: "tabs.snapshot",
    engine_call: "ac_cli_snapshot",
    keys: &[
        "maxRefs",
        "maxTextBytes",
        "interactiveOnly",
        "wholePage",
        "occlusion",
        "sinceGen",
        "maxDeltaBytes",
    ],
};

const PAGE_DELTA: Forward = Forward {
    method: "tabs.pageDelta",
    engine_call: "ac_cli_page_delta",
    keys: &[
        "sinceGen",
        "maxRefs",
        "maxTextBytes",
        "interactiveOnly",
        "wholePage",
        "occlusion",
        "maxDeltaBytes",
    ],
};

const NETWORK_DELTA: Forward = Forward {
    method: "tabs.networkDelta",
    engine_call: "ac_cli_network_delta",
    keys: &["after", "generation", "limit"],
};

const WAIT_SETTLED: Forward = Forward {
    method: "tabs.waitSettled",
    engine_call: "ac_cli_wait_settled",
    keys: &[
        "timeoutMs",
        "quietMs",
        "longRequestMs",
        "maxInflight",
        "idle",
        "frame",
    ],
};

const ACT: Forward = Forward {
    method: "tabs.act",
    engine_call: "ac_cli_act",
    keys: ACT_KEYS,
};

pub fn redact_network_delta(mut value: Value) -> Value {
    if let Some(entries) = value.get_mut("entries").and_then(Value::as_array_mut) {
        for entry in entries {
            if let Some(url) = entry.get("url").and_then(Value::as_str).map(str::to_owned) {
                entry["url"] = json!(redact_url(&url, false));
            }
        }
    }
    value
}

fn redact_console_delta(mut value: Value) -> Value {
    if let Some(entries) = value.get_mut("entries").and_then(Value::as_array_mut) {
        for entry in entries {
            if let Some(text) = entry.get("text").and_then(Value::as_str).map(str::to_owned) {
                entry["text"] = json!(redact_text(&text, false));
            }
            if let Some(source) = entry
                .get("source")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                entry["source"] = json!(redact_url(&source, false));
            }
        }
    }
    value
}

pub fn redact_act_reply(mut value: Value) -> Value {
    if let Some(console) = value.get_mut("consoleDelta").map(Value::take) {
        value["consoleDelta"] = redact_console_delta(console);
    }
    if let Some(network) = value.get_mut("networkDelta").map(Value::take) {
        value["networkDelta"] = redact_network_delta(network);
    }
    value
}

fn snapshot(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    forward_as(c, connection, params, done, SNAPSHOT, PageReader::Anyone);
}

fn page_delta(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let reader = if connection == 0 {
        PageReader::Plugin
    } else {
        PageReader::Anyone
    };
    forward_as(c, connection, params, done, PAGE_DELTA, reader);
}

fn network_delta(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let reader = if connection == 0 {
        PageReader::Plugin
    } else {
        PageReader::Anyone
    };
    forward_with_transform(
        c,
        connection,
        params,
        done,
        NETWORK_DELTA,
        reader,
        redact_network_delta,
    );
}

fn wait_settled(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    forward_as(
        c,
        connection,
        params,
        done,
        WAIT_SETTLED,
        PageReader::Anyone,
    );
}

pub fn plugin_reads_page(method: &str) -> bool {
    method == SNAPSHOT.method
        || method == PAGE_DELTA.method
        || method == NETWORK_DELTA.method
        || method == WAIT_SETTLED.method
        || method == ACT.method
}

pub fn read_page_for_plugin(c: &AppCoordinator, method: &str, params: Value, done: Done) {
    if method == ACT.method {
        return act_as(c, 0, params, done, PageReader::Plugin);
    }
    if method == NETWORK_DELTA.method {
        return forward_with_transform(
            c,
            0,
            params,
            done,
            NETWORK_DELTA,
            PageReader::Plugin,
            redact_network_delta,
        );
    }
    let route = if method == WAIT_SETTLED.method {
        WAIT_SETTLED
    } else if method == PAGE_DELTA.method {
        PAGE_DELTA
    } else {
        SNAPSHOT
    };
    forward_as(c, 0, params, done, route, PageReader::Plugin);
}

fn hit_test(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    if let Err(problem) = tab_of(&state, params.get("tab")) {
        return done(Err(problem));
    }
    if let Some(problem) = point_problem(&params) {
        return done(Err(problem));
    }
    forward(
        c,
        connection,
        params,
        done,
        "tabs.hitTest",
        "ac_cli_hit_test",
        &["ref", "x", "y"],
    );
}

fn agent_point(params: &Value) -> Option<(i32, i32)> {
    let x = params.get("x")?.as_f64()?;
    let y = params.get("y")?.as_f64()?;
    Some((x.round() as i32, y.round() as i32))
}

fn reply_point(answer: &Value) -> Option<(i32, i32)> {
    let pair = answer.get("point")?.as_array()?;
    if pair.len() != 2 {
        return None;
    }
    let x = pair[0].as_f64()?;
    let y = pair[1].as_f64()?;
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    Some((x.round() as i32, y.round() as i32))
}

fn click(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let state = c.store().snapshot();
    if let Err(problem) = tab_of(&state, params.get("tab")) {
        return done(Err(problem));
    }
    if let Some(problem) = point_problem(&params) {
        return done(Err(problem));
    }
    let (target, serving) = match target_tab(c, &params, "tabs.click", connection) {
        Ok(found) => found,
        Err(problem) => return done(Err(problem)),
    };
    let Some(engine) = c.engine() else {
        return done(Err(no_page(&target.tab)));
    };
    let mut args = Map::new();
    args.insert("owner".into(), json!(super::devtools::owner_of(connection)));
    defined(
        &params,
        &[
            "ref",
            "x",
            "y",
            "force",
            "button",
            "clickCount",
            "modifiers",
        ],
        &mut args,
    );
    args.insert("tab".into(), json!(target.chrome_tab));
    let fallback_point = agent_point(&params);
    let tab = target.tab.clone();
    let stamp = c.note_agent_input(connection, tab.clone());
    let reply = engine.call_service(
        "ac_cli_click",
        &target.profile,
        &Value::Object(args).to_string(),
    );
    let weak = c.weak();
    c.spawn(async move {
        let answer = reply.await;
        if let Err(problem) = serving.still() {
            if let Some(coordinator) = weak.upgrade() {
                coordinator.clear_agent_input(connection, &tab, stamp);
            }
            return done(Err(problem));
        }
        match answer {
            Ok(answer) => {
                if let Some(coordinator) = weak.upgrade() {
                    if answer.get("clicked") == Some(&Value::Bool(true)) {
                        let point = reply_point(&answer).or(fallback_point);
                        coordinator.land_agent_input(connection, tab.clone(), stamp, point);
                    } else {
                        coordinator.clear_agent_input(connection, &tab, stamp);
                    }
                }
                done(Ok(with_tab(&tab, answer)))
            }
            Err(problem) => {
                if let Some(coordinator) = weak.upgrade() {
                    coordinator.clear_agent_input(connection, &tab, stamp);
                }
                done(Err(engine_failure(problem)))
            }
        }
    });
}

fn screenshot(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let mut params = params;
    if params.get("clip").is_some() && params.get("ref").is_some() {
        return done(Err(ControlError::new(
            "bad_request",
            "Give clip or ref, not both.",
        )));
    }
    if let Some(clip) = params.get("clip").cloned() {
        params["clip"] = json!({
            "x": clip["x"], "y": clip["y"], "width": clip["width"], "height": clip["height"],
        });
    }
    if let Some(edge) = safe_whole(params.get("maxEdge")) {
        params["maxEdge"] = json!(edge);
    }
    forward(
        c,
        connection,
        params,
        done,
        "tabs.screenshot",
        "ac_cli_screenshot",
        &[
            "format",
            "quality",
            "clip",
            "ref",
            "scale",
            "maxEdge",
            "freshFrame",
            "marks",
            "ifHashMatches",
        ],
    );
}

fn act_as(c: &AppCoordinator, connection: u64, mut params: Value, done: Done, reader: PageReader) {
    let state = c.store().snapshot();
    if let Err(problem) = tab_of(&state, params.get("tab")) {
        return done(Err(problem));
    }
    if let Err(problem) = checked_act_params(&params) {
        return done(Err(problem));
    }
    if reader == PageReader::Plugin
        && params.get("action").and_then(Value::as_str) == Some("navigate")
        && params
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|u| u.to_ascii_lowercase().starts_with("file://"))
    {
        return done(Err(ControlError::new("refused", PLUGIN_LOCAL_PAGE)));
    }
    for key in ACT_WHOLE_KEYS {
        if let Some(n) = safe_whole(params.get(key)) {
            params[key] = json!(n);
        }
    }
    forward_with_transform(c, connection, params, done, ACT, reader, redact_act_reply);
}

fn act(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let reader = if connection == 0 {
        PageReader::Plugin
    } else {
        PageReader::Anyone
    };
    act_as(c, connection, params, done, reader);
}

fn refusal_code(code: &str) -> &'static str {
    match code {
        "private" | "not_inspectable" | "privileged" => "refused",
        "out_of_bounds" | "bad_key" | "bad_request" => "bad_request",
        _ => "failed",
    }
}

fn is_refusal(reply: &Value) -> bool {
    reply.get("ok") == Some(&Value::Bool(false))
}

fn refused(reply: &Value) -> ControlError {
    let code = reply
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let reason = reply
        .get("reason")
        .and_then(Value::as_str)
        .map(|r| r.chars().take(200).collect::<String>())
        .unwrap_or_else(|| "Ardia couldn't do that.".to_owned());
    ControlError::new(refusal_code(code), reason)
}

fn finite(value: Option<&Value>, fallback: f64) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .unwrap_or(fallback)
}

fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn utf16_take(text: &str, units: usize) -> String {
    let mut taken = 0;
    let mut out = String::new();
    for ch in text.chars() {
        taken += ch.len_utf16();
        if taken > units {
            break;
        }
        out.push(ch);
    }
    out
}

pub fn console_kind(level: &str, message: &str) -> &'static str {
    if level != "error" {
        "console"
    } else if message.starts_with("Uncaught (in promise)") {
        "rejection"
    } else if message.starts_with("Uncaught ") {
        "exception"
    } else {
        "console"
    }
}

fn console_row(entry: &Value) -> Value {
    let message = entry
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let level = entry
        .get("level")
        .and_then(Value::as_str)
        .filter(|l| ["debug", "info", "warning", "error"].contains(l))
        .unwrap_or("info");
    let clipped = entry.get("clipped") == Some(&Value::Bool(true));
    let mut row = json!({
        "seq": number(finite(entry.get("seq"), 0.0)),
        "time": number(finite(entry.get("time"), 0.0)),
        "level": level,
        "kind": console_kind(level, message),
        "message": redact_text(message, clipped),
        "source": redact_url(entry.get("source").and_then(Value::as_str).unwrap_or_default(), false),
        "line": number(finite(entry.get("line"), 0.0)),
        "frame": if entry.get("frame").and_then(Value::as_str) == Some("sub") { "sub" } else { "main" },
    });
    if entry.get("clipped").is_some_and(truthy) {
        row["clipped"] = json!(true);
    }
    row
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn network_row(entry: &Value) -> Value {
    let mut row = json!({
        "seq": number(finite(entry.get("seq"), 0.0)),
        "time": number(finite(entry.get("time"), 0.0)),
        "method": entry.get("method").and_then(Value::as_str).map_or("GET".to_owned(), |m| utf16_take(m, 16)),
        "url": redact_url(entry.get("url").and_then(Value::as_str).unwrap_or_default(), false),
        "status": number(finite(entry.get("status"), 0.0)),
        "type": entry.get("type").and_then(Value::as_str).map_or("other".to_owned(), |t| utf16_take(t, 32)),
        "frame": if entry.get("frame").and_then(Value::as_str) == Some("sub") { "sub" } else { "main" },
    });
    if let Some(ms) = entry
        .get("durationMs")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
    {
        row["durationMs"] = number(ms);
    }
    if let Some(error) = entry.get("error").and_then(Value::as_str) {
        row["error"] = json!(utf16_take(error, 64));
    }
    row["failed"] = json!(entry.get("failed").is_some_and(truthy));
    if entry.get("cached").is_some_and(truthy) {
        row["cached"] = json!(true);
    }
    row
}

fn is_problem(row: &Value) -> bool {
    match row.get("level").and_then(Value::as_str) {
        Some(level) => level == "warning" || level == "error",
        None => row.get("failed") == Some(&Value::Bool(true)),
    }
}

fn seq_of(row: &Value) -> f64 {
    row.get("seq").and_then(Value::as_f64).unwrap_or(0.0)
}

fn entries(read: &Value, key: &str) -> Vec<Value> {
    read.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub fn dropped_since(read: &Value, since: f64, until: f64) -> f64 {
    let next = finite(read.get("nextSeq"), 1.0);
    let from = since.max(finite(read.get("clearedBefore"), 1.0)).max(1.0);
    let end = until.min(next);
    let in_range = |e: &Value| {
        let seq = finite(e.get("seq"), 0.0);
        seq >= from && seq < end
    };
    let kept = entries(read, "console")
        .iter()
        .filter(|e| in_range(e))
        .count()
        + entries(read, "network")
            .iter()
            .filter(|e| in_range(e))
            .count();
    (end - from - kept as f64).max(0.0)
}

pub fn shape_diagnostics(
    read: &Value,
    since: f64,
    kind: &str,
    only_errors: bool,
    limit: u64,
) -> Value {
    let since = since.floor().max(0.0);
    let mut rows: Vec<Value> = Vec::new();
    if kind != "network" {
        rows.extend(
            entries(read, "console")
                .iter()
                .filter(|e| finite(e.get("seq"), 0.0) >= since)
                .map(console_row),
        );
    }
    if kind != "console" {
        rows.extend(
            entries(read, "network")
                .iter()
                .filter(|e| finite(e.get("seq"), 0.0) >= since)
                .map(network_row),
        );
    }
    rows.retain(|row| !only_errors || is_problem(row));
    rows.sort_by(|a, b| seq_of(a).total_cmp(&seq_of(b)));
    let limit = limit.clamp(1, MAX_DIAGNOSTICS_LIMIT) as usize;
    let mut shown: Vec<Value> = rows.iter().take(limit).cloned().collect();
    shown = super::targets::within_budget(shown);
    let more = shown.len() < rows.len();
    let next = if more && !shown.is_empty() {
        seq_of(shown.last().unwrap_or(&Value::Null)) + 1.0
    } else if more {
        since
    } else {
        since.max(finite(read.get("nextSeq"), 1.0))
    };
    let capacity = read.get("capacity");
    json!({
        "nextSeq": number(next),
        "console": shown.iter().filter(|r| r.get("level").is_some()).cloned().collect::<Vec<_>>(),
        "network": shown.iter().filter(|r| r.get("level").is_none()).cloned().collect::<Vec<_>>(),
        "dropped": number(dropped_since(read, since, next)),
        "more": more,
        "capacity": {
            "console": number(finite(capacity.and_then(|c| c.get("console")), 0.0)),
            "network": number(finite(capacity.and_then(|c| c.get("network")), 0.0)),
        },
    })
}

fn count(consent: &Option<ardia_telemetry::consent::Consent>, field: &'static str) {
    ardia_telemetry::counts::add_for(consent.as_ref(), field, 1);
}

fn diagnostics(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let consent = ardia_telemetry::counts::consent_in_scope();
    let (target, serving) = match target_tab(c, &params, "tabs.diagnostics", connection) {
        Ok(found) => found,
        Err(problem) => return done(Err(problem)),
    };
    let Some(engine) = c.engine() else {
        count(&consent, "cli_tab_tools_engine_missing");
        return done(Err(ControlError::new("failed", MISSING)));
    };
    let since = params.get("since").and_then(Value::as_f64).unwrap_or(0.0);
    let kind = params
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("all")
        .to_owned();
    let only_errors = params.get("onlyErrors") == Some(&Value::Bool(true));
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_DIAGNOSTICS_LIMIT);
    let clear = params.get("clear") == Some(&Value::Bool(true));
    let ask = |since: f64, clear_before: Option<f64>| {
        let mut args = json!({ "tab": target.chrome_tab, "since": number(since) });
        if let Some(before) = clear_before {
            args["clearBefore"] = number(before);
        }
        engine.call_service("ac_tab_diagnostics", &target.profile, &args.to_string())
    };
    let first = ask(since, None);
    let tab = target.tab.clone();
    let engine = engine.clone();
    let profile = target.profile.clone();
    let chrome_tab = target.chrome_tab;
    c.spawn(async move {
        let reply = first.await;
        if let Err(problem) = serving.still() {
            return done(Err(problem));
        }
        let read = match reply {
            Ok(read) if read.is_object() => read,
            Ok(_) => {
                count(&consent, "cli_tab_tools_engine_missing");
                return done(Err(ControlError::new("failed", MISSING)));
            }
            Err(problem) => {
                count(&consent, "cli_tab_tools_engine_missing");
                let text = problem.to_string();
                return done(Err(ControlError::new(
                    "failed",
                    if text.is_empty() { MISSING.to_owned() } else { text },
                )));
            }
        };
        if is_refusal(&read) {
            count(&consent, "cli_tab_diagnostics_refusals");
            return done(Err(refused(&read)));
        }
        let shaped = shape_diagnostics(&read, since, &kind, only_errors, limit);
        let next = shaped["nextSeq"].as_f64().unwrap_or(0.0);
        let mut cleared = None;
        if clear {
            cleared = Some(if next > since {
                let args = json!({ "tab": chrome_tab, "since": number(next), "clearBefore": number(next) });
                let after = engine
                    .call_service("ac_tab_diagnostics", &profile, &args.to_string())
                    .await;
                if let Err(problem) = serving.still() {
                    return done(Err(problem));
                }
                after.is_ok_and(|after| {
                    after.is_object()
                        && !is_refusal(&after)
                        && finite(after.get("clearedBefore"), 0.0) >= next
                })
            } else {
                true
            });
        }
        count(&consent, "cli_tab_diagnostics_reads");
        if shaped["dropped"].as_f64().unwrap_or(0.0) > 0.0 {
            count(&consent, "cli_tab_diagnostics_gaps");
        }
        let mut answer = with_tab(&tab, shaped);
        if let Some(cleared) = cleared {
            answer["cleared"] = json!(cleared);
        }
        done(Ok(answer))
    });
}

fn bad(message: impl Into<String>) -> ControlError {
    ControlError::new("bad_request", message)
}

fn coordinate(value: Option<&Value>, name: &str) -> Result<f64, ControlError> {
    let Some(v) = value.and_then(Value::as_f64).filter(|v| v.is_finite()) else {
        return Err(bad(format!("{name} must be a finite number.")));
    };
    if !(0.0..=MAX_COORDINATE).contains(&v) {
        return Err(bad(format!("{name} must be between 0 and 100000.")));
    }
    Ok(v)
}

fn delta(value: Option<&Value>, name: &str) -> Result<f64, ControlError> {
    let Some(value) = value else {
        return Ok(0.0);
    };
    let Some(v) = value.as_f64().filter(|v| v.is_finite()) else {
        return Err(bad(format!("{name} must be a finite number.")));
    };
    if v.abs() > MAX_WHEEL_DELTA {
        return Err(bad(format!("{name} must be within ±10000.")));
    }
    Ok(v)
}

fn modifiers_of(value: Option<&Value>) -> Result<Option<Vec<&'static str>>, ControlError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let Some(items) = value
        .as_array()
        .filter(|items| items.len() <= INPUT_MODIFIERS.len())
    else {
        return Err(bad("modifiers takes at most shift, control, alt and meta."));
    };
    let mut seen = Vec::new();
    for item in items {
        match item.as_str().filter(|m| INPUT_MODIFIERS.contains(m)) {
            Some(m) => seen.push(m.to_owned()),
            None => return Err(bad("modifiers takes only shift, control, alt and meta.")),
        }
    }
    Ok(Some(
        INPUT_MODIFIERS
            .iter()
            .copied()
            .filter(|m| seen.iter().any(|s| s == m))
            .collect(),
    ))
}

fn key_name_shape(key: &str) -> bool {
    let mut chars = key.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && key.len() >= 2
        && key.len() <= 32
        && chars.all(|c| c.is_ascii_alphanumeric())
}

pub fn is_key_name(key: &str) -> bool {
    if key.is_empty() || key.encode_utf16().count() > MAX_KEY_LENGTH {
        return false;
    }
    let mut points = key.chars();
    if let (Some(point), None) = (points.next(), points.next()) {
        let p = point as u32;
        return p >= 0x20
            && p != 0x7f
            && !(0x80..=0x9f).contains(&p)
            && p != 0x2028
            && p != 0x2029
            && p != 0xfeff;
    }
    key_name_shape(key)
}

pub fn checked_input(params: &Value) -> Result<Map<String, Value>, ControlError> {
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .filter(|a| INPUT_ACTIONS.contains(a))
        .ok_or_else(|| {
            bad(format!(
                "action must be one of: {}.",
                INPUT_ACTIONS.join(", ")
            ))
        })?;
    let takes: &[&str] = match action {
        "click" | "dblclick" => &["x", "y", "button", "modifiers"],
        "down" | "up" => &["x", "y", "button", "clickCount", "modifiers"],
        "move" => &["x", "y", "modifiers"],
        "wheel" => &["x", "y", "deltaX", "deltaY", "modifiers"],
        "key" => &["key", "code", "modifiers"],
        _ => &["text"],
    };
    let extra: Vec<&str> = params
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, _)| k.as_str())
        .filter(|k| *k != "tab" && *k != "action" && !takes.contains(k))
        .collect();
    if !extra.is_empty() {
        return Err(bad(format!(
            "{action} takes {}, not {}.",
            takes.join(", "),
            extra.join(", ")
        )));
    }
    let modifiers = modifiers_of(params.get("modifiers"))?;
    let mut out = Map::new();
    out.insert("action".into(), json!(action));
    let with_modifiers = |out: &mut Map<String, Value>| {
        if let Some(m) = modifiers.as_ref().filter(|m| !m.is_empty()) {
            out.insert("modifiers".into(), json!(m));
        }
    };
    let has = |m: &str| modifiers.as_ref().is_some_and(|list| list.contains(&m));
    if action == "text" {
        let text = params
            .get("text")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| bad("text needs at least one character."))?;
        if text.encode_utf16().count() > MAX_TEXT_LENGTH {
            return Err(bad("text takes at most 4096 characters."));
        }
        if text.contains('\0') {
            return Err(bad("text must be well-formed and hold no NUL."));
        }
        out.insert("text".into(), json!(text));
        return Ok(out);
    }
    if action == "key" {
        let key = params
            .get("key")
            .and_then(Value::as_str)
            .filter(|k| is_key_name(k));
        let Some(key) = key else {
            return Err(bad(
                "key must be one character or a key name such as Enter, Tab, Backspace or ArrowLeft.",
            ));
        };
        let code = params.get("code");
        if key == "ContextMenu"
            || code.and_then(Value::as_str) == Some("ContextMenu")
            || (key == "F10" && has("shift"))
        {
            return Err(bad(
                "The context menu key opens Ardia's own menu, so tabs.input doesn't send it.",
            ));
        }
        if let Some(code) = code {
            match code.as_str().filter(|c| key_name_shape(c)) {
                Some(code) => {
                    out.insert("key".into(), json!(key));
                    out.insert("code".into(), json!(code));
                }
                None => {
                    return Err(bad(
                        "code must be a key code such as KeyA, Digit1 or Enter.",
                    ));
                }
            }
        } else {
            out.insert("key".into(), json!(key));
        }
        with_modifiers(&mut out);
        return Ok(out);
    }
    let x = coordinate(params.get("x"), "x")?;
    let y = coordinate(params.get("y"), "y")?;
    out.insert("x".into(), number(x));
    out.insert("y".into(), number(y));
    if action == "wheel" {
        if has("control") || has("meta") {
            return Err(bad(
                "A wheel with control or meta zooms the page, so tabs.input doesn't send one.",
            ));
        }
        let dx = delta(params.get("deltaX"), "deltaX")?;
        let dy = delta(params.get("deltaY"), "deltaY")?;
        if dx == 0.0 && dy == 0.0 {
            return Err(bad("wheel needs a deltaX or deltaY."));
        }
        out.insert("deltaX".into(), number(dx));
        out.insert("deltaY".into(), number(dy));
        with_modifiers(&mut out);
        return Ok(out);
    }
    if action == "move" {
        with_modifiers(&mut out);
        return Ok(out);
    }
    if has("control") {
        return Err(bad(
            "A control-click opens Ardia's own menu, so tabs.input doesn't send one.",
        ));
    }
    match params.get("button") {
        Some(Value::String(b)) if b == "right" => {
            return Err(bad(
                "A right click opens Ardia's own menu, so tabs.input doesn't send one.",
            ));
        }
        Some(Value::String(b)) if INPUT_BUTTONS.contains(&b.as_str()) => {
            out.insert("button".into(), json!(b));
        }
        None => {}
        Some(_) => return Err(bad("button must be left or middle.")),
    }
    match params.get("clickCount") {
        None => {}
        Some(n) if n.as_u64().is_some_and(|n| (1..=3).contains(&n)) => {
            out.insert("clickCount".into(), n.clone());
        }
        Some(_) => return Err(bad("clickCount must be 1, 2 or 3.")),
    }
    with_modifiers(&mut out);
    Ok(out)
}

fn input_field(action: &str) -> &'static str {
    match action {
        "click" => "cli_tab_input_click",
        "dblclick" => "cli_tab_input_dblclick",
        "move" => "cli_tab_input_move",
        "down" => "cli_tab_input_down",
        "up" => "cli_tab_input_up",
        "wheel" => "cli_tab_input_wheel",
        "key" => "cli_tab_input_key",
        _ => "cli_tab_input_text",
    }
}

fn input(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let consent = ardia_telemetry::counts::consent_in_scope();
    let (target, serving) = match target_tab(c, &params, "tabs.input", connection) {
        Ok(found) => found,
        Err(problem) => return done(Err(problem)),
    };
    let checked = match checked_input(&params) {
        Ok(checked) => checked,
        Err(problem) => {
            count(&consent, "cli_tab_input_refusals");
            return done(Err(problem));
        }
    };
    let action = checked["action"].as_str().unwrap_or_default().to_owned();
    let Some(engine) = c.engine() else {
        count(&consent, "cli_tab_tools_engine_missing");
        return done(Err(ControlError::new("failed", MISSING)));
    };
    let point = agent_point(&Value::Object(checked.clone()));
    let stamp = c.note_agent_input(connection, target.tab.clone());
    let send = move |extra: Map<String, Value>| {
        let mut args = checked.clone();
        args.insert("tab".into(), json!(target.chrome_tab));
        args.extend(extra);
        engine.call_service(
            "ac_tab_input",
            &target.profile,
            &Value::Object(args).to_string(),
        )
    };
    let primed = send(Map::from_iter([("prime".to_owned(), json!(true))]));
    let tab = target.tab.clone();
    let weak = c.weak();
    c.spawn(async move {
        let clear = || {
            if let Some(coordinator) = weak.upgrade() {
                coordinator.clear_agent_input(connection, &tab, stamp);
            }
        };
        let missing = |problem: String, consent: &Option<ardia_telemetry::consent::Consent>| {
            count(consent, "cli_tab_tools_engine_missing");
            ControlError::new(
                "failed",
                if problem.is_empty() {
                    MISSING.to_owned()
                } else {
                    problem
                },
            )
        };
        let first = primed.await;
        if let Err(problem) = serving.still() {
            clear();
            return done(Err(problem));
        }
        let first = match first {
            Ok(reply) if reply.is_object() => reply,
            Ok(_) => {
                clear();
                return done(Err(missing(String::new(), &consent)));
            }
            Err(problem) => {
                clear();
                return done(Err(missing(problem.to_string(), &consent)));
            }
        };
        let reply = if !is_refusal(&first) && first.get("painted") == Some(&Value::Bool(true)) {
            let mut extra = Map::new();
            if let Some(token) = first.get("token") {
                extra.insert("token".into(), token.clone());
            }
            let second = send(extra).await;
            if let Err(problem) = serving.still() {
                clear();
                return done(Err(problem));
            }
            match second {
                Ok(reply) if reply.is_object() => reply,
                Ok(_) => {
                    clear();
                    return done(Err(missing(String::new(), &consent)));
                }
                Err(problem) => {
                    clear();
                    return done(Err(missing(problem.to_string(), &consent)));
                }
            }
        } else {
            first
        };
        if !is_refusal(&reply) && reply.get("painted").is_some() {
            clear();
            count(&consent, "cli_tab_input_refusals");
            return done(Err(ControlError::new("failed", NOT_PAINTED)));
        }
        if is_refusal(&reply) {
            clear();
            count(&consent, "cli_tab_input_refusals");
            return done(Err(refused(&reply)));
        }
        let acked = reply.get("acked") == Some(&Value::Bool(true));
        let sent = reply.get("sent") == Some(&Value::Bool(true));
        if let Some(coordinator) = weak.upgrade() {
            let drawn = point.filter(|_| acked || sent);
            coordinator.land_agent_input(connection, tab.clone(), stamp, drawn);
        }
        count(&consent, input_field(&action));
        if !(acked || sent) {
            count(&consent, "cli_tab_input_unacked");
        }
        let mut answer = json!({ "tab": tab.as_str(), "action": action, "acked": acked });
        if sent {
            answer["sent"] = json!(true);
        }
        answer["viewport"] = reply.get("viewport").cloned().unwrap_or(Value::Null);
        done(Ok(answer))
    });
}

pub(super) fn tab_param() -> Value {
    json!({ "type": "string", "description": "A tab id from windows or tabs.list" })
}

pub(super) fn int(description: &str, minimum: i64, maximum: i64) -> Value {
    json!({ "type": "integer", "description": description, "minimum": minimum, "maximum": maximum })
}

pub(super) fn flag(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

pub(super) fn coord() -> Value {
    json!({ "type": "number", "minimum": -100000, "maximum": 100000 })
}

fn target_props(props: &mut Map<String, Value>) {
    props.insert(
        "ref".into(),
        json!({ "type": "string", "pattern": "^e[0-9]{1,9}$", "description": "A ref from tabs.snapshot (e12)" }),
    );
    props.insert(
        "x".into(),
        json!({ "type": "number", "minimum": -100000, "maximum": 100000, "description": "A point in CSS pixels from the viewport's top left; give y too" }),
    );
    props.insert(
        "y".into(),
        json!({ "type": "number", "minimum": -100000, "maximum": 100000, "description": "The point's y in CSS pixels" }),
    );
}

pub(super) fn object(props: Map<String, Value>, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

fn snapshot_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "maxRefs".into(),
        int("List at most this many elements (default 400)", 1, 2000),
    );
    p.insert(
        "maxTextBytes".into(),
        int(
            "Stop once names and values take this many bytes (default 65536)",
            1024,
            524288,
        ),
    );
    p.insert(
        "interactiveOnly".into(),
        flag("List only elements you can act on"),
    );
    p.insert(
        "wholePage".into(),
        flag("List the whole page even when a modal dialog is open"),
    );
    p.insert(
        "occlusion".into(),
        flag("Hit-test elements in view to find covered ones (default true)"),
    );
    p.insert(
        "sinceGen".into(),
        int(
            "Return an incremental diff since this snapshotGen when available, falling back to a full snapshot when stale or oversized",
            0,
            9_007_199_254_740_991,
        ),
    );
    p.insert(
        "maxDeltaBytes".into(),
        int(
            "Fall back to a full snapshot if the incremental diff would exceed this many bytes (default 262144)",
            4096,
            262144,
        ),
    );
    object(p, &["tab"])
}

fn page_delta_params() -> Value {
    snapshot_params()
}

fn network_delta_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "after".into(),
        int(
            "The next of the previous reply; 0 or absent reads the whole ring",
            0,
            9_007_199_254_740_991,
        ),
    );
    p.insert(
        "generation".into(),
        int(
            "The generation of the previous reply",
            0,
            9_007_199_254_740_991,
        ),
    );
    p.insert("limit".into(), int("At most this many entries", 1, 200));
    object(p, &["tab"])
}

fn wait_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "timeoutMs".into(),
        int("Give up after this long (default 10000)", 100, 60000),
    );
    p.insert(
        "quietMs".into(),
        int(
            "How long the network must stay quiet (default 500)",
            0,
            5000,
        ),
    );
    p.insert(
        "longRequestMs".into(),
        int(
            "Requests running longer than this don't hold the wait (default 10000)",
            500,
            60000,
        ),
    );
    p.insert(
        "maxInflight".into(),
        int("Requests that may still run (default 0)", 0, 16),
    );
    p.insert(
        "idle".into(),
        flag("Wait for the main thread to be idle (default true)"),
    );
    p.insert(
        "frame".into(),
        flag("Wait for the next frame to commit (default true)"),
    );
    object(p, &["tab"])
}

fn hit_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    target_props(&mut p);
    object(p, &["tab"])
}

fn click_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    target_props(&mut p);
    p.insert(
        "force".into(),
        flag("Click even when something covers the element"),
    );
    p.insert(
        "button".into(),
        json!({ "type": "string", "enum": ["left", "right", "middle"], "description": "Which button (default left)" }),
    );
    p.insert(
        "clickCount".into(),
        int("1, 2 for a double click or 3", 1, 3),
    );
    p.insert(
        "modifiers".into(),
        int(
            "Alt 1, Ctrl 2, Meta/Command 4, Shift 8, added together",
            0,
            15,
        ),
    );
    object(p, &["tab"])
}

fn screenshot_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "format".into(),
        json!({ "type": "string", "enum": ["jpeg", "png", "webp"], "description": "Image format (default jpeg)" }),
    );
    p.insert(
        "quality".into(),
        int("JPEG or WebP quality (default 80)", 1, 100),
    );
    let mut clip = Map::new();
    clip.insert("x".into(), coord());
    clip.insert("y".into(), coord());
    clip.insert(
        "width".into(),
        json!({ "type": "number", "minimum": 1, "maximum": 100000 }),
    );
    clip.insert(
        "height".into(),
        json!({ "type": "number", "minimum": 1, "maximum": 100000 }),
    );
    p.insert("clip".into(), object(clip, &["x", "y", "width", "height"]));
    p.insert(
        "scale".into(),
        json!({ "type": "number", "minimum": 0.1, "maximum": 4, "description": "Scale the image (default 1, the screen's pixels)" }),
    );
    p.insert(
        "maxEdge".into(),
        int(
            "Shrink on the GPU so the longest edge is at most this many pixels (64 to 8192)",
            64,
            8192,
        ),
    );
    p.insert(
        "freshFrame".into(),
        json!({ "type": "boolean", "description": "Ask the page for a fresh compositor frame before copying a visible tab; false reuses the active surface only when a frame has already committed for the current frame tree (default true)" }),
    );
    p.insert(
        "ref".into(),
        json!({ "type": "string", "pattern": "^@?e[0-9]{1,9}$", "description": "Crop directly on the GPU to this ref's box from tabs.snapshot (mutually exclusive with clip)" }),
    );
    p.insert(
        "marks".into(),
        json!({ "type": "boolean", "description": "Draw numbered Set-of-Marks boxes onto the copied bitmap with Skia without touching the page DOM, and return their output-scaled boxes" }),
    );
    p.insert(
        "ifHashMatches".into(),
        json!({ "type": "string", "pattern": "^[0-9a-fA-F]{1,64}$", "description": "Skip encoding and return unchanged: true when the post-scale/post-overlay bitmapHash matches this hash" }),
    );
    object(p, &["tab"])
}

fn diagnostics_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "since".into(),
        int(
            "Only entries with seq at or after this: the previous reply's nextSeq (default 0, everything kept)",
            0,
            9_007_199_254_740_991,
        ),
    );
    p.insert(
        "kind".into(),
        json!({ "type": "string", "enum": ["all", "console", "network"], "description": "all (default), console or network" }),
    );
    p.insert(
        "onlyErrors".into(),
        flag("Only console warnings and errors and failed requests (a network error or a status of 400 or more)"),
    );
    p.insert(
        "limit".into(),
        int(
            "At most this many entries in all (default 200)",
            1,
            MAX_DIAGNOSTICS_LIMIT as i64,
        ),
    );
    p.insert(
        "clear".into(),
        flag("Forget what this read covered, up to its nextSeq; cleared says whether it took"),
    );
    object(p, &["tab"])
}

fn number_param(description: &str, minimum: f64, maximum: f64) -> Value {
    json!({ "type": "number", "minimum": super::trace::n(minimum), "maximum": super::trace::n(maximum), "description": description })
}

fn input_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "action".into(),
        json!({ "type": "string", "enum": INPUT_ACTIONS, "description": "click, dblclick, move, down, up, wheel, key or text" }),
    );
    p.insert(
        "x".into(),
        number_param(
            "CSS pixels from the viewport's left (pointer actions)",
            0.0,
            MAX_COORDINATE,
        ),
    );
    p.insert(
        "y".into(),
        number_param(
            "CSS pixels from the viewport's top (pointer actions)",
            0.0,
            MAX_COORDINATE,
        ),
    );
    p.insert(
        "button".into(),
        json!({ "type": "string", "enum": INPUT_BUTTONS, "description": "left (default) or middle; right clicks and control-clicks are refused, as they open Ardia's own menu" }),
    );
    p.insert(
        "clickCount".into(),
        int(
            "1, 2 or 3, for down and up only; click and dblclick set their own",
            1,
            3,
        ),
    );
    p.insert(
        "modifiers".into(),
        json!({ "type": "array", "items": { "type": "string", "enum": INPUT_MODIFIERS }, "maxItems": INPUT_MODIFIERS.len(), "description": "Keys held: shift, control, alt, meta" }),
    );
    p.insert(
        "deltaX".into(),
        number_param(
            "Wheel: CSS pixels to scroll right (negative scrolls left)",
            -MAX_WHEEL_DELTA,
            MAX_WHEEL_DELTA,
        ),
    );
    p.insert(
        "deltaY".into(),
        number_param(
            "Wheel: CSS pixels to scroll down (negative scrolls up)",
            -MAX_WHEEL_DELTA,
            MAX_WHEEL_DELTA,
        ),
    );
    p.insert(
        "key".into(),
        json!({ "type": "string", "description": "Key: a key value, at most 32 characters" }),
    );
    p.insert(
        "code".into(),
        json!({ "type": "string", "description": "Key: a key code such as KeyA" }),
    );
    p.insert(
        "text".into(),
        json!({ "type": "string", "description": "Text: at most 4096 UTF-16 code units" }),
    );
    object(p, &["tab", "action"])
}

const ENGINE_WAIT: Option<Duration> = Some(Duration::from_secs(70));

pub const METHODS: &[SocketMethod] = &[
    SocketMethod {
        name: "tabs.snapshot",
        mutates: false,
        description: "The tab's page as a compact list of elements read from Chromium's accessibility tree across every frame (cross-site iframes and closed shadow roots included), each with a ref, role, accessible name, box in CSS pixels from the viewport's top left and a fingerprint of its role and name. When a modal dialog is open, only the topmost one is listed (scope: modal) unless wholePage. Interactive elements in view are hit-tested: one covered by something else says occludedBy with the covering element's ref. Refs stay the same for the same element; one whose element was replaced is found again by role and name when it's used",
        params: snapshot_params,
        result: "{tab, generation, snapshotGen, frameId?, mainNavSeq, viewport, scope, modal?, focused?, refs?, added?, removed?, changed?, unchanged?, fullRequired?, truncated?, counts?, occlusion?}",
        run: Run::Later(snapshot),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.pageDelta",
        mutates: false,
        description: "Incremental accessibility-tree diff since an earlier snapshotGen on the exact same ref space, returning added, removed and changed elements or fullRequired: true when stale, navigated or oversized",
        params: page_delta_params,
        result: "{tab, snapshotGen, sinceGen?, frameId, mainNavSeq, generation, unchanged, fullRequired, reason?, url, title, modal?, focused?, scope, viewport, added, removed, changed}",
        run: Run::Later(page_delta),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.networkDelta",
        mutates: false,
        description: "Failed (net error or HTTP 4xx/5xx) and slow (>= 2000 ms) network loads recorded in the tab's built-in ring buffer since a watermark, with URLs stripped of userinfo, query and fragment",
        params: network_delta_params,
        result: "{tab, entries, generation, reset, next, last, dropped, withheld, failed, slow, more}",
        run: Run::Later(network_delta),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.act",
        mutates: true,
        description: "Atomically run one action (click, clickBatch, type, press or navigate), wait for settle quiescence and presentation, and return consoleDelta, networkDelta, jsDialog and pageDelta captured from before-action watermarks in one round trip",
        params: act_params,
        result: "{tab, ok, action, inputDelivered, presented, url, title, navigated, navigatedUrl, jsDialog, details?, settle?, consoleDelta, networkDelta, pageDelta}",
        run: Run::Later(act),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.waitSettled",
        mutates: false,
        description: "Wait until the tab's page has settled: no navigation in flight, the page done loading, no network request started since the wait began still running (requests longer than longRequestMs and event streams don't count) for quietMs, then the renderer's main thread idle and the next frame committed. Answers settled: false with waitingOn when timeoutMs passes; the wait ends early if the tab closes or this connection does",
        params: wait_params,
        result: "{tab, settled, waitedMs, timedOut?, waitingOn?, navigations, network, idle, frame, loops, quietAtMs?, idleMs, frameMs}",
        run: Run::Later(wait_settled),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.hitTest",
        mutates: false,
        description: "What a click at a ref's element, or at a point, would reach, across frames. When something else covers the element (a cookie banner, a dialog, an overlay), blocked is true and blocker names the covering layer with its box, and dismiss names the button inside it that most likely closes it (close, then reject, then accept), with up to 4 choices",
        params: hit_params,
        result: "{tab, point, verified, hit?, target?, rebound?, blocked, blocker?, dismiss?, choices?}",
        run: Run::Later(hit_test),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.click",
        mutates: true,
        description: "Click a ref's element, or a point, with trusted mouse input after the same hit test as tabs.hitTest: scrolls the element into view first, and when something covers it answers clicked: false with the blocker and the dismiss button instead of clicking it, unless force. It also refuses when the hit test can't confirm what the click reaches (reason: unverified) or when something moved over it after the pointer arrived (reason: moved)",
        params: click_params,
        result: "{tab, clicked, point, verified, hit?, target?, rebound?, blocked, blocker?, dismiss?, choices?}",
        run: Run::Later(click),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.screenshot",
        mutates: false,
        description: "A screenshot of the tab's page copied from its compositor surface, which works when the tab isn't on screen, its window is minimized or covered or on another Space, or the screen is locked. By default it asks the page for a fresh frame first; pass freshFrame false to reuse the active surface on a visible tab whose frame tree has already committed, and maxEdge to downscale on the GPU. JPEG (quality 80) unless format is png or webp",
        params: screenshot_params,
        result: "{tab, data?, format?, unchanged?, bitmapHash?, hash?, boxes?, width, height, hidden, freshFrame}",
        run: Run::Later(screenshot),
        wait: ENGINE_WAIT,
    },
    SocketMethod {
        name: "tabs.diagnostics",
        mutates: true,
        description: "A tab's console messages (every level, with uncaught exceptions and unhandled promise rejections marked by kind) and its network requests (method, address without its query, status, type, error and time taken), kept by the engine from the moment the tab was created, without DevTools attached. Entries share one sequence: pass the reply's nextSeq as since on the next call to get only what came after. dropped counts entries in that range the tab's fixed ring had already overwritten. Addresses lose their user name, password, query and fragment, and tokens, keys and passwords in messages read [redacted]. Private tabs keep none",
        params: diagnostics_params,
        result: "{tab, nextSeq, cleared?, console: [{seq, time, level, kind, message, source, line, frame, clipped?}], network: [{seq, time, method, url, status, type, frame, durationMs?, error?, failed, cached?}], dropped, more, capacity}",
        run: Run::Later(diagnostics),
        wait: None,
    },
    SocketMethod {
        name: "tabs.input",
        mutates: true,
        description: "Real input to a tab's page, as the renderer gets it from the mouse and keyboard, so the page sees event.isTrusted true. It works on a tab in the background or off-screen without showing it, focusing its window or taking focus from another app, and attaches no debugger. x and y are CSS pixels from the page viewport's top left and must fall inside it; key takes a key value (a character, Enter, Tab, Backspace, Escape, ArrowLeft…) and code a key code (KeyA, Digit1…); text is inserted where the page's caret is, as typing or pasting does. Keys never reach Ardia's own shortcuts. acked says the renderer answered the last event within 2 s; text, which has no event to answer, says sent instead",
        params: input_params,
        result: "{tab, action, acked, sent?, viewport: {width, height}}",
        run: Run::Later(input),
        wait: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn refusal(params: Value) -> String {
        checked_input(&params)
            .err()
            .map(|e| e.message)
            .unwrap_or_default()
    }

    #[test]
    fn input_is_checked_like_the_old_app() {
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "click", "x": 1, "y": 1, "button": "right" })),
            "A right click opens Ardia's own menu, so tabs.input doesn't send one."
        );
        assert_eq!(
            refusal(
                json!({ "tab": "t", "action": "click", "x": 1, "y": 1, "modifiers": ["control"] })
            ),
            "A control-click opens Ardia's own menu, so tabs.input doesn't send one."
        );
        assert_eq!(
            refusal(
                json!({ "tab": "t", "action": "wheel", "x": 1, "y": 1, "deltaY": 5, "modifiers": ["meta"] })
            ),
            "A wheel with control or meta zooms the page, so tabs.input doesn't send one."
        );
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "wheel", "x": 1, "y": 1 })),
            "wheel needs a deltaX or deltaY."
        );
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "key", "key": "ContextMenu" })),
            "The context menu key opens Ardia's own menu, so tabs.input doesn't send it."
        );
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "key", "key": "F10", "modifiers": ["shift"] })),
            "The context menu key opens Ardia's own menu, so tabs.input doesn't send it."
        );
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "key", "key": "enter" })),
            "key must be one character or a key name such as Enter, Tab, Backspace or ArrowLeft."
        );
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "text", "text": "a\u{0}" })),
            "text must be well-formed and hold no NUL."
        );
        assert_eq!(
            refusal(json!({ "tab": "t", "action": "move", "x": -1, "y": 1 })),
            "x must be between 0 and 100000."
        );
        let sent = checked_input(&json!({ "tab": "t", "action": "key", "key": "é", "code": "KeyE", "modifiers": ["meta", "shift", "meta"] })).unwrap();
        assert_eq!(
            Value::Object(sent),
            json!({ "action": "key", "key": "é", "code": "KeyE", "modifiers": ["shift", "meta"] })
        );
    }

    #[test]
    fn diagnostics_rows_are_redacted_sorted_and_paged() {
        let read = json!({
            "nextSeq": 10, "clearedBefore": 2, "capacity": { "console": 3, "network": 3 },
            "console": [{ "seq": 5, "level": "warning", "message": "token=abc" }, { "seq": 3, "level": "bogus", "message": "Uncaught (in promise) x" }],
            "network": [{ "seq": 4, "url": "https://h.test/a?b", "status": 503, "failed": 0 }]
        });
        let shaped = shape_diagnostics(&read, 0.0, "all", false, 2);
        assert_eq!(shaped["console"][0]["level"], "info");
        assert_eq!(shaped["console"][0]["kind"], "console");
        assert_eq!(shaped["network"][0]["url"], "https://h.test/a");
        assert_eq!(shaped["more"], true);
        assert_eq!(shaped["nextSeq"], 5);
        assert_eq!(shaped["dropped"], 1);
        let errors = shape_diagnostics(&read, 0.0, "all", true, 200);
        assert_eq!(errors["console"].as_array().unwrap().len(), 1);
        assert_eq!(errors["console"][0]["message"], "token=[redacted]");
        assert_eq!(errors["nextSeq"], 10);
    }

    #[test]
    fn plugin_page_reads_require_engine_file_isolation_confirmation() {
        let tab = TabId::new("t1");
        for unconfirmed in [
            json!({ "generation": 1, "refs": [] }),
            json!({ "generation": 1, "allowFilePages": true }),
            json!({ "generation": 1, "allowFilePages": "false" }),
        ] {
            let error = shape_page_answer(&tab, PageReader::Plugin, unconfirmed).unwrap_err();
            assert_eq!(error.code, "unsupported");
            assert_eq!(error.message, PLUGIN_FILE_ISOLATION_UNCONFIRMED);
        }
        let confirmed = shape_page_answer(
            &tab,
            PageReader::Plugin,
            json!({ "generation": 1, "allowFilePages": false }),
        )
        .unwrap();
        assert_eq!(confirmed, json!({ "tab": "t1", "generation": 1 }));
        let cli = shape_page_answer(&tab, PageReader::Anyone, json!({ "generation": 1 })).unwrap();
        assert_eq!(cli, json!({ "tab": "t1", "generation": 1 }));
    }

    #[test]
    fn act_params_check_basic_shape() {
        assert!(checked_act_params(&json!({ "action": "click", "ref": "@e1" })).is_ok());
        assert!(checked_act_params(&json!({ "action": "click", "x": 12, "y": 34 })).is_ok());
        assert!(
            checked_act_params(&json!({ "action": "type", "text": "hello", "ref": "e2" })).is_ok()
        );
        assert!(checked_act_params(&json!({ "action": "press", "key": "Enter" })).is_ok());
        assert!(
            checked_act_params(&json!({ "action": "navigate", "url": "https://example.com/" }))
                .is_ok()
        );
        assert!(
            checked_act_params(&json!({
                "action": "clickBatch",
                "points": [[10, 20], { "x": 30.5, "y": 40.5 }],
                "mode": "click",
                "clickCount": 2,
                "delayMs": 25
            }))
            .is_ok()
        );
        assert!(
            checked_act_params(&json!({
                "action": "clickBatch",
                "points": [[0, 0], [10, 10], [20, 20]],
                "mode": "stroke",
                "button": "left",
                "delayMs": 0
            }))
            .is_ok()
        );
        let too_many_points: Vec<Value> = (0..257).map(|i| json!([i, i])).collect();
        let over_delay_points: Vec<Value> = (0..32).map(|i| json!([i, i])).collect();
        for bad_req in [
            json!({ "action": "click" }),
            json!({ "action": "click", "ref": "e1", "x": 1, "y": 2 }),
            json!({ "action": "click", "x": 1 }),
            json!({ "action": "clickBatch" }),
            json!({ "action": "clickBatch", "points": [] }),
            json!({ "action": "clickBatch", "points": too_many_points }),
            json!({ "action": "clickBatch", "points": [[10]] }),
            json!({ "action": "clickBatch", "points": [{ "x": 10 }] }),
            json!({ "action": "clickBatch", "points": [{ "x": 10, "y": 20, "z": 30 }] }),
            json!({ "action": "clickBatch", "points": [[100_001, 10]] }),
            json!({ "action": "clickBatch", "points": [[10, 20]], "mode": "stroke" }),
            json!({ "action": "clickBatch", "points": [[10, 20], [30, 40]], "mode": "drag" }),
            json!({ "action": "clickBatch", "points": [[10, 20], [30, 40]], "mode": "stroke", "clickCount": 2 }),
            json!({ "action": "clickBatch", "points": [[10, 20]], "modifiers": 16 }),
            json!({ "action": "clickBatch", "points": [[10, 20]], "modifiers": -1 }),
            json!({ "action": "clickBatch", "points": [[10, 20]], "delayMs": 1001 }),
            json!({ "action": "clickBatch", "points": [[10, 20]], "delayMs": -1 }),
            json!({ "action": "clickBatch", "points": over_delay_points, "delayMs": 1000 }),
            json!({ "action": "clickBatch", "points": [[10, 20]], "ref": "e1" }),
            json!({ "action": "type" }),
            json!({ "action": "press", "key": "" }),
            json!({ "action": "navigate", "url": "" }),
            json!({ "action": "scroll" }),
        ] {
            assert_eq!(
                checked_act_params(&bad_req).unwrap_err().code,
                "bad_request"
            );
        }
    }

    #[test]
    fn plugin_reads_page_covers_new_track_b_methods_and_redacts_secrets() {
        assert!(plugin_reads_page("tabs.snapshot"));
        assert!(plugin_reads_page("tabs.pageDelta"));
        assert!(plugin_reads_page("tabs.networkDelta"));
        assert!(plugin_reads_page("tabs.waitSettled"));
        assert!(plugin_reads_page("tabs.act"));

        let redacted_net = redact_network_delta(json!({
            "entries": [{
                "seq": 1,
                "url": "https://user:pass@api.example/v1?token=secret#frag",
                "status": 500
            }]
        }));
        assert_eq!(redacted_net["entries"][0]["url"], "https://api.example/v1");

        let redacted_act = redact_act_reply(json!({
            "ok": true,
            "consoleDelta": {
                "entries": [{
                    "seq": 1,
                    "text": "Authorization: Bearer s3cr3t-token",
                    "source": "https://user:pw@app.example/main.js?key=abc"
                }]
            },
            "networkDelta": {
                "entries": [{
                    "seq": 2,
                    "url": "https://u:p@api.example/pay?secret=1"
                }]
            }
        }));
        assert_eq!(
            redacted_act["consoleDelta"]["entries"][0]["source"],
            "https://app.example/main.js"
        );
        assert!(
            !redacted_act["consoleDelta"]["entries"][0]["text"]
                .as_str()
                .unwrap()
                .contains("s3cr3t-token")
        );
        assert_eq!(
            redacted_act["networkDelta"]["entries"][0]["url"],
            "https://api.example/pay"
        );
    }
}
