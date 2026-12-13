use serde_json::{Map, Value, json};

use super::source_maps::safe_whole;
use super::tab_engine::{MAX_COORDINATE, coord, flag, int, object, tab_param};
use crate::ipc::ControlError;

pub const MAX_ACT_BATCH_POINTS: usize = 256;
pub const MAX_ACT_BATCH_DELAY_MS: i64 = 1000;
pub const MAX_ACT_BATCH_TOTAL_DELAY_MS: i64 = 30_000;

pub const ACT_KEYS: &[&str] = &[
    "action",
    "ref",
    "x",
    "y",
    "points",
    "mode",
    "delayMs",
    "force",
    "button",
    "clickCount",
    "modifiers",
    "text",
    "clear",
    "submit",
    "key",
    "code",
    "url",
    "settle",
    "timeoutMs",
    "quietMs",
    "longRequestMs",
    "maxInflight",
    "idle",
    "frame",
    "observePage",
    "sinceGen",
    "maxRefs",
    "maxTextBytes",
    "maxDeltaBytes",
    "interactiveOnly",
    "wholePage",
    "occlusion",
    "consoleLimit",
    "networkLimit",
];

pub const ACT_WHOLE_KEYS: &[&str] = &[
    "clickCount",
    "modifiers",
    "delayMs",
    "timeoutMs",
    "quietMs",
    "longRequestMs",
    "maxInflight",
    "sinceGen",
    "maxRefs",
    "maxTextBytes",
    "maxDeltaBytes",
    "consoleLimit",
    "networkLimit",
];

fn bad(message: impl Into<String>) -> ControlError {
    ControlError::new("bad_request", message)
}

fn valid_act_coord(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_f64)
        .is_some_and(|v| v.is_finite() && v.abs() <= MAX_COORDINATE)
}

fn valid_act_batch_point(entry: &Value) -> bool {
    if let Some(pair) = entry.as_array() {
        return pair.len() == 2 && valid_act_coord(pair.first()) && valid_act_coord(pair.get(1));
    }
    if let Some(obj) = entry.as_object() {
        return obj.len() == 2 && valid_act_coord(obj.get("x")) && valid_act_coord(obj.get("y"));
    }
    false
}

pub fn checked_act_params(params: &Value) -> Result<(), ControlError> {
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let (has_ref, has_x, has_y) = (
        params.get("ref").is_some(),
        params.get("x").is_some(),
        params.get("y").is_some(),
    );
    if has_x != has_y || (has_ref && has_x) {
        return Err(bad("Give a ref, or a point as x and y, not both."));
    }
    match action {
        "click" if !has_ref && !has_x => Err(bad("click needs a ref or a point as x and y.")),
        "clickBatch" => {
            if has_ref || has_x || has_y {
                return Err(bad("clickBatch uses points, not ref or x/y."));
            }
            let Some(points) = params.get("points").and_then(Value::as_array) else {
                return Err(bad("clickBatch needs a non-empty points array."));
            };
            if points.is_empty() || points.len() > MAX_ACT_BATCH_POINTS {
                return Err(bad("points must have between 1 and 256 entries."));
            }
            if !points.iter().all(valid_act_batch_point) {
                return Err(bad(
                    "each point must be [x, y] or {x, y} with finite coordinates.",
                ));
            }
            let mode = match params.get("mode") {
                None => "click",
                Some(Value::String(m)) if m == "click" || m == "stroke" => m.as_str(),
                Some(_) => return Err(bad("mode must be click or stroke.")),
            };
            if mode == "stroke" && points.len() < 2 {
                return Err(bad("stroke mode needs at least 2 points."));
            }
            if params.get("button").is_some_and(|b| {
                !b.as_str()
                    .is_some_and(|s| s == "left" || s == "right" || s == "middle")
            }) {
                return Err(bad("button must be left, right or middle."));
            }
            if let Some(count) = params.get("clickCount") {
                let parsed = safe_whole(Some(count));
                if !parsed.is_some_and(|n| (1..=3).contains(&n)) {
                    return Err(bad("clickCount must be 1, 2 or 3."));
                }
                if mode == "stroke" && parsed != Some(1) {
                    return Err(bad("clickCount must be 1 in stroke mode."));
                }
            }
            if params
                .get("modifiers")
                .is_some_and(|m| !safe_whole(Some(m)).is_some_and(|n| (0..=15).contains(&n)))
            {
                return Err(bad("modifiers must be an integer between 0 and 15."));
            }
            let delay_ms = match params.get("delayMs") {
                None => 0,
                Some(d) => match safe_whole(Some(d)) {
                    Some(n) if (0..=MAX_ACT_BATCH_DELAY_MS).contains(&n) => n,
                    _ => return Err(bad("delayMs must be an integer between 0 and 1000.")),
                },
            };
            if delay_ms.saturating_mul(points.len().saturating_sub(1) as i64)
                > MAX_ACT_BATCH_TOTAL_DELAY_MS
            {
                return Err(bad("total batch delay must be at most 30000 ms."));
            }
            Ok(())
        }
        "type" if params.get("text").and_then(Value::as_str).is_none() => {
            Err(bad("type needs text."))
        }
        "press"
            if params
                .get("key")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty) =>
        {
            Err(bad("press needs key."))
        }
        "navigate"
            if params
                .get("url")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty) =>
        {
            Err(bad("navigate needs url."))
        }
        "click" | "type" | "press" | "navigate" => Ok(()),
        _ => Err(bad(
            "action must be click, clickBatch, type, press or navigate.",
        )),
    }
}

pub fn act_params() -> Value {
    let mut p = Map::new();
    p.insert("tab".into(), tab_param());
    p.insert(
        "action".into(),
        json!({ "type": "string", "enum": ["click", "clickBatch", "type", "press", "navigate"], "description": "Action to perform atomically before settling and observing" }),
    );
    p.insert(
        "ref".into(),
        json!({ "type": "string", "pattern": "^@?e[0-9]{1,9}$", "description": "A ref from tabs.snapshot (e12 or @e12)" }),
    );
    p.insert("x".into(), coord());
    p.insert("y".into(), coord());
    p.insert(
        "points".into(),
        json!({
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_ACT_BATCH_POINTS,
            "items": {
                "anyOf": [
                    {
                        "type": "array",
                        "minItems": 2,
                        "maxItems": 2,
                        "items": coord()
                    },
                    {
                        "type": "object",
                        "properties": { "x": coord(), "y": coord() },
                        "required": ["x", "y"],
                        "additionalProperties": false
                    }
                ]
            },
            "description": "List of 1 to 256 viewport points ([x, y] or {x, y}) for clickBatch"
        }),
    );
    p.insert(
        "mode".into(),
        json!({ "type": "string", "enum": ["click", "stroke"], "description": "click (default) clicks each point; stroke drags across points (needs >= 2 points) (clickBatch only)" }),
    );
    p.insert(
        "delayMs".into(),
        int(
            "Delay in ms between consecutive points for clickBatch (default 0)",
            0,
            MAX_ACT_BATCH_DELAY_MS,
        ),
    );
    p.insert(
        "force".into(),
        flag("Click even when something covers the element"),
    );
    p.insert(
        "button".into(),
        json!({ "type": "string", "enum": ["left", "right", "middle"], "description": "Which button for click or clickBatch (default left)" }),
    );
    p.insert(
        "clickCount".into(),
        int("1, 2 or 3 for click or clickBatch click mode", 1, 3),
    );
    p.insert(
        "modifiers".into(),
        int(
            "Alt 1, Ctrl 2, Meta/Command 4, Shift 8, added together",
            0,
            15,
        ),
    );
    p.insert(
        "text".into(),
        json!({ "type": "string", "description": "Text to insert for type (at most 4096 bytes)" }),
    );
    p.insert(
        "clear".into(),
        flag("Select all and clear before typing (type only)"),
    );
    p.insert(
        "submit".into(),
        flag("Press Enter after typing (type only)"),
    );
    p.insert(
        "key".into(),
        json!({ "type": "string", "description": "Key name or character for press (Enter, Tab, Escape, a...)" }),
    );
    p.insert(
        "code".into(),
        json!({ "type": "string", "description": "Optional DOM key code for press (Enter, KeyA...)" }),
    );
    p.insert(
        "url".into(),
        json!({ "type": "string", "description": "Destination URL for navigate" }),
    );
    p.insert(
        "settle".into(),
        flag("Wait for settle quiescence after the action (default true)"),
    );
    p.insert(
        "timeoutMs".into(),
        int("Settle timeout in ms (default 5000)", 100, 60000),
    );
    p.insert(
        "quietMs".into(),
        int("Network quiet window in ms (default 250)", 0, 5000),
    );
    p.insert(
        "longRequestMs".into(),
        int(
            "Requests longer than this don't hold settle (default 10000)",
            500,
            60000,
        ),
    );
    p.insert(
        "maxInflight".into(),
        int(
            "Requests that may still run during settle (default 0)",
            0,
            16,
        ),
    );
    p.insert(
        "idle".into(),
        flag("Wait for main-thread idle during settle (default true)"),
    );
    p.insert(
        "frame".into(),
        flag("Wait for next frame commit during settle (default true)"),
    );
    p.insert(
        "observePage".into(),
        flag("Compute pageDelta after settling (default true)"),
    );
    p.insert(
        "sinceGen".into(),
        int(
            "Baseline snapshotGen for pageDelta",
            0,
            9_007_199_254_740_991,
        ),
    );
    p.insert(
        "maxRefs".into(),
        int("Max refs to read for pageDelta (default 400)", 1, 2000),
    );
    p.insert(
        "maxTextBytes".into(),
        int("Max text bytes for pageDelta (default 65536)", 1024, 524288),
    );
    p.insert(
        "maxDeltaBytes".into(),
        int(
            "Max serialized pageDelta bytes (default 131072)",
            4096,
            262144,
        ),
    );
    p.insert(
        "interactiveOnly".into(),
        flag("Only diff interactive elements in pageDelta"),
    );
    p.insert(
        "wholePage".into(),
        flag("Diff whole page even when a modal dialog is open"),
    );
    p.insert(
        "occlusion".into(),
        flag("Run occlusion checks during pageDelta (default false)"),
    );
    p.insert(
        "consoleLimit".into(),
        int("Max consoleDelta entries to return (default 50)", 1, 200),
    );
    p.insert(
        "networkLimit".into(),
        int("Max networkDelta entries to return (default 50)", 1, 200),
    );
    object(p, &["tab", "action"])
}
