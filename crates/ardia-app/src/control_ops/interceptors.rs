use ardia_state::TabId;
use serde_json::{Map, Value, json};

use super::kit::{bad, failed, or_done};
use super::tab_engine::{call_engine, engine_tab};
use super::table::{Done, SocketMethod, method};
use super::targets::{Serving, tab_of};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

pub const NON_SENSITIVE_PERMISSIONS: &[&str] = &["sensors", "keyboardLock"];

const MAX_PATH_BYTES: usize = 4096;
const MAX_FILES: usize = 32;

pub fn is_safe_interceptor_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return Err("path must be a non-empty absolute path".into());
    }
    if path.bytes().any(|b| b == 0 || b == b'\r' || b == b'\n') {
        return Err("path contains control characters".into());
    }
    let bytes = path.as_bytes();
    let posix_abs = bytes.first() == Some(&b'/');
    let win_abs = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if !posix_abs && !win_abs {
        return Err("path must be absolute".into());
    }
    if path.split(['/', '\\']).any(|seg| seg == "..") {
        return Err("path must not contain parent traversal (..)".into());
    }
    Ok(())
}

pub fn validate_interceptor_args(params: &Value) -> Result<Map<String, Value>, ControlError> {
    let mut out = Map::new();
    if let Some(dialogs) = params.get("dialogs") {
        if let Some(timeout) = dialogs.get("timeoutMs").and_then(Value::as_i64)
            && !(100..=120_000).contains(&timeout)
        {
            return Err(bad(
                "tabs.setInterceptors: dialogs.timeoutMs must be 100 to 120000",
            ));
        }
        out.insert("dialogs".into(), dialogs.clone());
    }
    if let Some(chooser) = params.get("fileChooser") {
        if let Some(files) = chooser.get("files").and_then(Value::as_array) {
            if files.len() > MAX_FILES {
                return Err(bad("tabs.setInterceptors: too many fileChooser.files"));
            }
            for entry in files {
                let Some(path) = entry.as_str() else {
                    return Err(bad(
                        "tabs.setInterceptors: fileChooser.files entries must be strings",
                    ));
                };
                if let Err(problem) = is_safe_interceptor_path(path) {
                    return Err(bad(format!("tabs.setInterceptors: {problem}")));
                }
            }
        }
        out.insert("fileChooser".into(), chooser.clone());
    }
    if let Some(downloads) = params.get("downloads") {
        if let Some(dir) = downloads.get("directory").and_then(Value::as_str)
            && let Err(problem) = is_safe_interceptor_path(dir)
        {
            return Err(bad(format!("tabs.setInterceptors: {problem}")));
        }
        out.insert("downloads".into(), downloads.clone());
    }
    if let Some(permissions) = params.get("permissions") {
        if let Some(allow) = permissions.get("allow").and_then(Value::as_array) {
            for entry in allow {
                let valid = entry
                    .as_str()
                    .is_some_and(|kind| NON_SENSITIVE_PERMISSIONS.contains(&kind));
                if !valid {
                    return Err(bad(
                        "tabs.setInterceptors: permissions.allow only accepts non-sensitive permission kinds",
                    ));
                }
            }
        }
        out.insert("permissions".into(), permissions.clone());
    }
    Ok(out)
}

pub(crate) fn with_tab(tab: &TabId, answer: Value) -> Value {
    let mut out = Map::new();
    out.insert("tab".into(), json!(tab.as_str()));
    if let Value::Object(fields) = answer {
        out.extend(fields);
    }
    Value::Object(out)
}

fn target_tab(
    c: &AppCoordinator,
    connection: u64,
    params: &Value,
    method: &'static str,
) -> Result<(super::tab_engine::EngineTab, Serving), ControlError> {
    let state = c.store().snapshot();
    let tab = tab_of(&state, params.get("tab"))?;
    let Some(target) = engine_tab(c, &tab) else {
        return Err(failed(format!("Tab {tab} has no page open.")));
    };
    Ok((target, Serving::new(c, connection, method)))
}

fn set_interceptors(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let args = or_done!(validate_interceptor_args(&params), done);
    let (target, serving) = or_done!(
        target_tab(c, connection, &params, "tabs.setInterceptors"),
        done
    );
    let tab = target.tab.clone();
    call_engine(
        c,
        "ac_cli_set_interceptors",
        &target,
        args,
        serving,
        move |answer| Ok(with_tab(&tab, answer)),
        done,
    );
}

fn get_interceptors(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let (target, serving) = or_done!(
        target_tab(c, connection, &params, "tabs.getInterceptors"),
        done
    );
    let tab = target.tab.clone();
    call_engine(
        c,
        "ac_cli_get_interceptors",
        &target,
        Map::new(),
        serving,
        move |answer| Ok(with_tab(&tab, answer)),
        done,
    );
}

fn answer_dialog(c: &AppCoordinator, connection: u64, params: Value, done: Done) {
    let (target, serving) = or_done!(
        target_tab(c, connection, &params, "tabs.answerDialog"),
        done
    );
    let mut args = Map::new();
    for key in ["id", "accept", "promptText"] {
        if let Some(value) = params.get(key) {
            args.insert(key.into(), value.clone());
        }
    }
    let tab = target.tab.clone();
    call_engine(
        c,
        "ac_cli_answer_dialog",
        &target,
        args,
        serving,
        move |answer| Ok(with_tab(&tab, answer)),
        done,
    );
}

fn set_interceptors_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["tab"],
        "properties": {
            "tab": { "type": "string", "minLength": 1 },
            "dialogs": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "mode": { "type": "string", "enum": ["off", "auto", "queue"] },
                    "accept": { "type": "boolean" },
                    "promptText": { "type": "string", "maxLength": 4096 },
                    "timeoutMs": { "type": "integer", "minimum": 100, "maximum": 120000 }
                }
            },
            "fileChooser": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "mode": { "type": "string", "enum": ["off", "cancel", "files"] },
                    "once": { "type": "boolean" },
                    "files": {
                        "type": "array",
                        "maxItems": MAX_FILES,
                        "items": { "type": "string", "minLength": 1, "maxLength": MAX_PATH_BYTES }
                    }
                }
            },
            "downloads": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "mode": { "type": "string", "enum": ["off", "record", "redirect", "cancel"] },
                    "directory": { "type": "string", "minLength": 1, "maxLength": MAX_PATH_BYTES }
                }
            },
            "permissions": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "mode": { "type": "string", "enum": ["off", "deny", "allowlist"] },
                    "allow": {
                        "type": "array",
                        "items": { "type": "string", "enum": NON_SENSITIVE_PERMISSIONS }
                    }
                }
            }
        }
    })
}

fn get_interceptors_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["tab"],
        "properties": {
            "tab": { "type": "string", "minLength": 1 }
        }
    })
}

fn answer_dialog_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["tab", "id", "accept"],
        "properties": {
            "tab": { "type": "string", "minLength": 1 },
            "id": { "type": "integer", "minimum": 1 },
            "accept": { "type": "boolean" },
            "promptText": { "type": "string", "maxLength": 4096 }
        }
    })
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "tabs.setInterceptors", true, Later(set_interceptors), "Current interceptor policy and captured dialog/download state for the tab.",
        "Configure deterministic JS dialog, file chooser, download, and permission interceptors for an eligible tab.",
        set_interceptors_schema()
    },
    method! {
        "tabs.getInterceptors", false, Later(get_interceptors), "Current interceptor policy and captured dialog/download state for the tab.",
        "Read the active interceptor policy and captured dialogs and downloads for an eligible tab.",
        get_interceptors_schema()
    },
    method! {
        "tabs.answerDialog", true, Later(answer_dialog), "Updated interceptor state for the tab.",
        "Answer a queued JavaScript dialog on an eligible tab.",
        answer_dialog_schema()
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interceptor_paths_reject_relative_traversal_and_controls() {
        assert!(is_safe_interceptor_path("/tmp/example.txt").is_ok());
        assert!(is_safe_interceptor_path("C:\\temp\\example.txt").is_ok());
        assert!(is_safe_interceptor_path("relative/path.txt").is_err());
        assert!(is_safe_interceptor_path("/tmp/../etc/passwd").is_err());
        assert!(is_safe_interceptor_path("/tmp/bad\nfile").is_err());
        assert!(is_safe_interceptor_path("").is_err());
    }

    #[test]
    fn interceptor_validation_rejects_sensitive_permissions() {
        for forbidden in [
            "camera",
            "clipboard",
            "midi",
            "storageAccess",
            "notifications",
            "multipleDownloads",
            "idleDetection",
            "windowManagement",
            "diskQuota",
            "pointerLock",
        ] {
            let bad = json!({
                "tab": "t1",
                "permissions": { "mode": "allowlist", "allow": [forbidden] }
            });
            assert!(
                validate_interceptor_args(&bad).is_err(),
                "{forbidden} must be refused"
            );
        }

        let good = json!({
            "tab": "t1",
            "permissions": { "mode": "allowlist", "allow": ["sensors", "keyboardLock"] },
            "dialogs": { "mode": "queue", "timeoutMs": 5000 },
            "fileChooser": { "mode": "files", "files": ["/tmp/a.txt"], "once": true },
            "downloads": { "mode": "redirect", "directory": "/tmp/agent-dl" }
        });
        assert!(validate_interceptor_args(&good).is_ok());
    }

    #[test]
    fn interceptor_methods_are_registered_and_schema_checked() {
        let set = super::super::table::find("tabs.setInterceptors").unwrap();
        assert!(set.checked(&json!({ "tab": "t1" })).is_ok());
        assert!(
            set.checked(&json!({
                "tab": "t1",
                "permissions": { "mode": "allowlist", "allow": ["camera"] }
            }))
            .is_err()
        );
        let get = super::super::table::find("tabs.getInterceptors").unwrap();
        assert!(get.checked(&json!({ "tab": "t1" })).is_ok());
        let ans = super::super::table::find("tabs.answerDialog").unwrap();
        assert!(
            ans.checked(&json!({ "tab": "t1", "id": 1, "accept": true, "promptText": "ok" }))
                .is_ok()
        );
        assert!(
            ans.checked(&json!({ "tab": "t1", "id": 0, "accept": true }))
                .is_err()
        );
    }
}
