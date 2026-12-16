use ardia_engine::AutofillPromptAction;
use ardia_state::{BrowserState, TabId};
use serde_json::{Value, json};

use super::kit::{failed, no_window, refused};
use super::table::{SocketMethod, method};
use super::targets::tab_of;
use crate::control_events::{clipped_row, clipped_username, password_prompt_id, username_list};
use crate::control_methods::eligible_tab;
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;
use crate::prompts::PromptEntry;

pub const PERMISSION_DECISIONS: [&str; 4] = ["allow", "allowOnce", "block", "dismiss"];
pub const PASSWORD_DECISIONS: [&str; 5] = ["save", "update", "never", "notNow", "dismiss"];
pub const AUTOFILL_DECISIONS: [&str; 3] = ["accept", "decline", "dismiss"];

const CLOSED: &str =
    "The prompt closed or changed before Ardia could answer it; list the prompts again.";

macro_rules! answered_by_the_person {
    () => {
        "Until then the person answers it by clicking the prompt on screen, or, on a Mac, asks an agent to click it with `ardia computer` (run `ardia computer setup` once first)."
    };
}

const PERMISSION_NEEDS_ENGINE: &str = concat!(
    "Answering a permission prompt waits for engine support: the engine doesn't report what an answer did (a resolve result and a one-time grant in ac_permissions.mm). permissions.prompts lists them. ",
    answered_by_the_person!()
);
const PASSWORD_NEEDS_ENGINE: &str = concat!(
    "Answering a password prompt waits for engine support: the engine names no offer and doesn't report whether an answer took (an offer id and a resolve result in ac_password_prompt.mm). passwords.prompts lists them. ",
    answered_by_the_person!()
);

struct Shown {
    tab: TabId,
    window: String,
    entries: Vec<PromptEntry>,
}

fn shown(c: &AppCoordinator, state: &BrowserState) -> Vec<Shown> {
    let mut tabs: Vec<(TabId, Vec<PromptEntry>)> = {
        let bridge = c.bridge.lock();
        bridge
            .prompts
            .tabs()
            .into_iter()
            .map(|tab| {
                let entries = bridge.prompts.entries(&tab).to_vec();
                (tab, entries)
            })
            .collect()
    };
    tabs.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    tabs.into_iter()
        .filter(|(tab, _)| eligible_tab(state, tab.as_str()))
        .filter_map(|(tab, entries)| {
            let window = state.tab(tab.as_str())?.window_id.to_string();
            Some(Shown {
                tab,
                window,
                entries,
            })
        })
        .collect()
}

fn permission_row(shown: &Shown) -> Option<Value> {
    let mut permissions = shown.entries.iter().filter_map(|entry| match entry {
        PromptEntry::Permission {
            request_id,
            origin,
            permissions,
            ..
        } => Some((request_id, origin, permissions)),
        _ => None,
    });
    let (id, origin, listed) = permissions.next()?;
    let queued = permissions.count();
    Some(clipped_row(json!({
        "id": id,
        "window": shown.window,
        "tab": shown.tab.as_str(),
        "origin": origin,
        "permissions": listed,
        "queued": queued,
    })))
}

fn password_row(shown: &Shown) -> Option<Value> {
    let prompt = shown.entries.iter().find_map(|entry| match entry {
        PromptEntry::Password { prompt, .. } if prompt.state != "saved" => Some(prompt),
        _ => None,
    })?;
    let id = password_prompt_id(&shown.tab);
    let (usernames, count) = username_list(id.as_deref().unwrap_or_default(), &prompt.usernames);
    Some(clipped_row(json!({
        "id": id,
        "tab": shown.tab.as_str(),
        "window": shown.window,
        "origin": prompt.origin,
        "state": prompt.state,
        "username": clipped_username(&prompt.username),
        "usernames": usernames,
        "usernameCount": count,
        "federation": prompt.federation.as_ref().filter(|f| !f.is_empty()),
    })))
}

fn autofill_description(kind: &str) -> &'static str {
    match kind {
        "updateAddress" => "Update a saved address",
        "saveCard" => "Save a card",
        _ => "Save a new address",
    }
}

pub fn autofill_summary(kind: &str, changes: &[Value]) -> Value {
    let mut fields: Vec<String> = Vec::new();
    if kind == "updateAddress" {
        for change in changes {
            if let Some(field) = change.get("field").and_then(Value::as_str)
                && !fields.iter().any(|f| f == field)
            {
                fields.push(field.to_owned());
            }
        }
    }
    let description = if fields.is_empty() {
        autofill_description(kind).to_owned()
    } else {
        format!(
            "{}: {} change",
            autofill_description(kind),
            fields.join(", ")
        )
    };
    json!({ "kind": kind, "fields": fields, "description": description })
}

fn autofill_row(shown: &Shown) -> Option<Value> {
    let prompt = shown.entries.iter().find_map(|entry| match entry {
        PromptEntry::Autofill { prompt, .. } if !prompt.closed => Some(prompt),
        _ => None,
    })?;
    let mut row = json!({
        "id": prompt.id,
        "tab": shown.tab.as_str(),
        "window": shown.window,
        "origin": prompt.extra.get("origin").cloned().unwrap_or(Value::Null),
    });
    if let (Some(fields), Value::Object(summary)) = (
        row.as_object_mut(),
        autofill_summary(&prompt.kind, &prompt.changes),
    ) {
        fields.extend(summary);
    }
    Some(clipped_row(row))
}

fn rows(c: &AppCoordinator, row: fn(&Shown) -> Option<Value>) -> Value {
    let state = c.store().snapshot();
    Value::Array(shown(c, &state).iter().filter_map(row).collect())
}

fn permission_prompts(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(rows(c, permission_row))
}

fn password_prompts(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(rows(c, password_row))
}

fn autofill_prompts(c: &AppCoordinator, _: u64, _: &Value) -> Result<Value, ControlError> {
    Ok(rows(c, autofill_row))
}

fn respond_permission(c: &AppCoordinator, _: u64, params: &Value) -> Result<Value, ControlError> {
    let id = params.get("id").and_then(Value::as_str).unwrap_or_default();
    let state = c.store().snapshot();
    let on_screen = shown(c, &state)
        .iter()
        .filter_map(permission_row)
        .any(|row| row["id"] == id);
    if !on_screen {
        return Err(no_window(format!(
            "There's no permission prompt {id} on screen; permissions.prompts lists them."
        )));
    }
    Err(refused(PERMISSION_NEEDS_ENGINE))
}

fn respond_password(c: &AppCoordinator, _: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let tab = tab_of(&state, params.get("tab"))?;
    let id = params.get("id").and_then(Value::as_str);
    let showing = {
        let bridge = c.bridge.lock();
        bridge.prompts.entries(&tab).iter().any(|entry| {
            matches!(entry, PromptEntry::Password { prompt, .. } if prompt.state != "saved")
        })
    };
    if !showing || password_prompt_id(&tab).as_deref() != id {
        return Err(no_window(CLOSED));
    }
    Err(refused(PASSWORD_NEEDS_ENGINE))
}

fn autofill_action(decision: &str) -> AutofillPromptAction {
    match decision {
        "accept" => AutofillPromptAction::Accept,
        "decline" => AutofillPromptAction::Decline,
        _ => AutofillPromptAction::Dismiss,
    }
}

fn respond_autofill(c: &AppCoordinator, _: u64, params: &Value) -> Result<Value, ControlError> {
    let state = c.store().snapshot();
    let tab = tab_of(&state, params.get("tab"))?;
    let id = params.get("id").and_then(Value::as_i64).unwrap_or(0);
    let decision = autofill_action(
        params
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("dismiss"),
    );
    let showing = {
        let bridge = c.bridge.lock();
        bridge.prompts.entries(&tab).iter().any(
            |entry| matches!(entry, PromptEntry::Autofill { prompt, .. } if prompt.id == id && !prompt.closed),
        )
    };
    if !showing {
        return Err(no_window(CLOSED));
    }
    if c.webkit_resolve_autofill(&tab, id, decision) {
        return Ok(json!({ "ok": true }));
    }
    let (Some(engine), Some(live)) = (c.engine(), c.engine_tab(&tab)) else {
        return Err(no_window("That tab's page isn't open."));
    };
    engine
        .resolve_autofill_prompt(live, id, decision)
        .map_err(|_| failed(CLOSED))?;
    if c.bridge.lock().prompts.clear_autofill(&tab, Some(id)) {
        c.publish_prompts(&tab);
    }
    Ok(json!({ "ok": true }))
}

fn empty() -> Value {
    json!({ "type": "object", "properties": {}, "required": [], "additionalProperties": false })
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "permissions.prompts", false, Now(permission_prompts), "[{id, window, tab, origin, permissions, queued}]",
        "Permission prompts on screen: one per tab, with how many more wait behind it",
        empty()
    },
    method! {
        "permissions.respond", true, Now(respond_permission), "{ok, id, decision}",
        concat!(
            "Refused for now: answering a permission prompt waits for engine support that reports what the answer did. permissions.prompts lists them. ",
            answered_by_the_person!()
        ),
        json!({ "type": "object", "properties": {
            "id": { "type": "string", "description": "A prompt id from permissions.prompts" },
            "decision": { "type": "string", "enum": PERMISSION_DECISIONS, "description": "The answer" }
        }, "required": ["id", "decision"], "additionalProperties": false })
    },
    method! {
        "passwords.prompts", false, Now(password_prompts), "[{id, tab, window, origin, state, username, usernames, usernameCount, federation}]",
        "Save and update password prompts on screen: the site and username, never the password. usernames lists at most 20 as {id, name}: id is a token for that prompt and username, name is cut to 256 characters; usernameCount says how many there are",
        empty()
    },
    method! {
        "passwords.respond", true, Now(respond_password), "{ok}",
        concat!(
            "Refused for now: answering a password prompt waits for engine support that names the offer and reports the result. passwords.prompts lists them. ",
            answered_by_the_person!()
        ),
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
            "id": { "type": "string", "description": "The prompt's id from passwords.prompts" },
            "decision": { "type": "string", "enum": PASSWORD_DECISIONS, "description": "save or never for a save prompt, update for an update prompt; notNow and dismiss for both" },
            "usernameId": { "type": "string", "description": "For an update prompt that offers several usernames, the id of the one to update, from usernames" }
        }, "required": ["tab", "id", "decision"], "additionalProperties": false })
    },
    method! {
        "autofill.prompts", false, Now(autofill_prompts), "[{id, tab, window, origin, kind, fields, description}]",
        "Save address, update address and save card prompts on screen: their kind and, for an update, which fields change; never the address, name or card",
        empty()
    },
    method! {
        "autofill.respond", true, Now(respond_autofill), "{ok}",
        "Answer a tab's save address or save card prompt with one of its buttons; refused when that tab now shows another prompt",
        json!({ "type": "object", "properties": {
            "tab": { "type": "string", "description": "A tab id from windows or tabs.list" },
            "id": { "type": "integer", "description": "The prompt's id from autofill.prompts", "minimum": 1 },
            "decision": { "type": "string", "enum": AUTOFILL_DECISIONS, "description": "accept, decline or dismiss" }
        }, "required": ["tab", "id", "decision"], "additionalProperties": false })
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn description_of(name: &str) -> &'static str {
        METHODS
            .iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("{name} is a method"))
            .description
    }

    #[test]
    fn a_refused_answer_says_the_person_clicks_it_and_how_an_agent_can() {
        for (what, text) in [
            ("permission refusal", PERMISSION_NEEDS_ENGINE),
            ("password refusal", PASSWORD_NEEDS_ENGINE),
            (
                "permissions.respond description",
                description_of("permissions.respond"),
            ),
            (
                "passwords.respond description",
                description_of("passwords.respond"),
            ),
        ] {
            assert!(
                text.contains("the person answers it"),
                "{what} names who answers: {text}"
            );
            assert!(
                text.contains("`ardia computer`") && text.contains("`ardia computer setup`"),
                "{what} points an agent to ardia computer and its setup: {text}"
            );
        }
    }

    #[test]
    fn autofill_rows_say_which_fields_change_and_never_the_values() {
        assert_eq!(
            autofill_summary(
                "updateAddress",
                &[
                    json!({"field": "city", "old": "A", "new": "B"}),
                    json!({"field": "zip"}),
                    json!({"field": "city"})
                ]
            ),
            json!({ "kind": "updateAddress", "fields": ["city", "zip"], "description": "Update a saved address: city, zip change" })
        );
        assert_eq!(
            autofill_summary("saveCard", &[json!({"field": "number"})]),
            json!({ "kind": "saveCard", "fields": [], "description": "Save a card" })
        );
        assert_eq!(
            autofill_summary("saveAddress", &[]),
            json!({ "kind": "saveAddress", "fields": [], "description": "Save a new address" })
        );
    }
}
