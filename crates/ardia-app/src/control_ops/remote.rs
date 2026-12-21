use serde_json::{Value, json};

use super::kit::{bad, failed};
use super::table::{SocketMethod, method};
use crate::coordinator::AppCoordinator;
use crate::ipc::ControlError;

fn status(c: &AppCoordinator, _connection: u64, _params: &Value) -> Result<Value, ControlError> {
    crate::remote_control_host::ensure_loaded(c);
    Ok(crate::remote_control::status_json(c))
}

fn devices(c: &AppCoordinator, _connection: u64, _params: &Value) -> Result<Value, ControlError> {
    crate::remote_control_host::ensure_loaded(c);
    let listed: Vec<Value> = c
        .bridge
        .lock()
        .remote_control
        .devices()
        .into_iter()
        .map(|device| {
            json!({
                "clientId": device.client_id,
                "label": device.label,
                "pairedAt": device.paired_at,
            })
        })
        .collect();
    Ok(Value::Array(listed))
}

fn pair(c: &AppCoordinator, connection: u64, params: &Value) -> Result<Value, ControlError> {
    if crate::remote_control::is_remote_connection(connection) {
        return Err(ControlError::new(
            "refused",
            "remote pairing administration is local-only.",
        ));
    }
    let relay = params.get("relay").and_then(Value::as_str);
    let name = params.get("name").and_then(Value::as_str);
    let label = params.get("label").and_then(Value::as_str);
    crate::remote_control_host::pair_device(c, relay, name, label).map_err(failed)
}

fn revoke(c: &AppCoordinator, connection: u64, params: &Value) -> Result<Value, ControlError> {
    if crate::remote_control::is_remote_connection(connection) {
        return Err(ControlError::new(
            "refused",
            "remote pairing administration is local-only.",
        ));
    }
    crate::remote_control_host::ensure_loaded(c);
    let Some(client_id) = params
        .get("clientId")
        .and_then(Value::as_str)
        .filter(|id| crate::remote_control::valid_id(id))
    else {
        return Err(bad("remote.revoke needs a valid clientId."));
    };
    let (revoked, closed_sessions, runner) = {
        let mut bridge = c.bridge.lock();
        let book = &mut bridge.remote_control;
        let (revoked, closed) = book.revoke_device(client_id);
        (revoked, closed, book.host_runner_stop())
    };
    let weak = c.weak();
    let mut session_ids = Vec::with_capacity(closed_sessions.len());
    for (sid, conn) in &closed_sessions {
        session_ids.push(sid.clone());
        let owner = crate::control_ops::devtools::owner_of(*conn);
        crate::ipc::wire::connection_ended(*conn, &weak, owner);
    }
    if let Some(stop) = runner {
        stop.close_sessions(session_ids);
    }
    let persisted = crate::remote_control_host::persist_current(c);
    c.sync_remote_control_host();
    persisted.map_err(failed)?;
    Ok(json!({
        "clientId": client_id,
        "revoked": revoked,
        "closedSessions": closed_sessions.len(),
    }))
}

pub const METHODS: &[SocketMethod] = &[
    method! {
        "remote.status", false, Now(status),
        "{ enabled, programControl, hostId, activeSessions, pairedDevices }",
        "Report whether opt-in Remote Control is enabled and how many paired devices and sessions are active",
        json!({ "type": "object", "properties": {}, "additionalProperties": false })
    },
    method! {
        "remote.devices", false, Now(devices),
        "[{ clientId, label, pairedAt }]",
        "List paired remote clients authorized for this host without exposing secrets",
        json!({ "type": "object", "properties": {}, "additionalProperties": false })
    },
    method! {
        "remote.pair", true, Now(pair),
        "{ hostId, clientId, relay, pairingUri }",
        "Pair a new remote client for this host and return its one-time ardia-remote://v1 pairing URI",
        json!({ "type": "object", "properties": {
            "relay": { "type": "string" },
            "name": { "type": "string" },
            "label": { "type": "string" }
        }, "additionalProperties": false })
    },
    method! {
        "remote.revoke", true, Now(revoke),
        "{ clientId, revoked, closedSessions }",
        "Revoke a paired remote client and close all of its active sessions",
        json!({ "type": "object", "properties": {
            "clientId": { "type": "string" }
        }, "required": ["clientId"], "additionalProperties": false })
    },
];
