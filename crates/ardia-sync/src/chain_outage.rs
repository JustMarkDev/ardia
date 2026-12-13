use ardia_state::sync::SyncDoc;
use ardia_state::sync_engine::scope::{ScopeState, TransportError};
use ardia_telemetry::Consent;
use serde_json::Value;

use super::vault::{ChainStatus, Vault};
use super::{CHAIN_OUTAGE, RESEED_CYCLE_OWED, RESEED_SCOPES};

pub(super) enum FolderLoss {
    Back,
    Gone(ChainStatus),
}

pub(super) fn folder_loss_after(
    vault: &Vault,
    problem: &TransportError,
    first_look: bool,
) -> Option<FolderLoss> {
    if !matches!(problem, TransportError::ChainMissing) {
        return None;
    }
    Some(match vault.status() {
        ChainStatus::Ok if first_look => FolderLoss::Back,
        ChainStatus::Ok => FolderLoss::Gone(ChainStatus::Missing),
        gone => FolderLoss::Gone(gone),
    })
}

fn outage_consent(outage: &Value) -> Option<Consent> {
    outage
        .get("seen")
        .and_then(Value::as_str)
        .and_then(Consent::from_epoch)
}

pub fn note_chain_missing(
    doc: &mut SyncDoc,
    folder: &str,
    consent: Option<&Consent>,
    verdict: bool,
) {
    let mut outage = doc
        .extra
        .get(CHAIN_OUTAGE)
        .filter(|outage| outage.get("folder").and_then(Value::as_str) == Some(folder))
        .cloned()
        .unwrap_or_else(|| {
            serde_json::json!({
                "folder": folder,
                "seen": consent.map(|c| c.epoch().to_owned()),
                "counted": false,
            })
        });
    let seen = outage_consent(&outage);
    let counted = outage.get("counted").and_then(Value::as_bool) == Some(true);
    if verdict && !counted && ardia_telemetry::still_valid(seen.as_ref()) {
        outage["counted"] = Value::Bool(true);
        ardia_telemetry::counts::add_for(seen.as_ref(), "sync_chain_missing_cycles", 1);
    }
    doc.extra.insert(CHAIN_OUTAGE.into(), outage);
}

pub fn note_chain_healthy(doc: &mut SyncDoc, folder: &str) {
    let Some(outage) = doc.extra.shift_remove(CHAIN_OUTAGE) else {
        return;
    };
    let seen = outage_consent(&outage);
    if outage.get("folder").and_then(Value::as_str) == Some(folder)
        && outage.get("counted").and_then(Value::as_bool) == Some(true)
        && ardia_telemetry::still_valid(seen.as_ref())
    {
        ardia_telemetry::counts::add_for(seen.as_ref(), "sync_chain_returns", 1);
    }
}

pub fn reseed_scopes(doc: &SyncDoc) -> Vec<String> {
    doc.extra
        .get(RESEED_SCOPES)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn reseeding(doc: &SyncDoc) -> bool {
    !reseed_scopes(doc).is_empty()
        || doc.extra.get(RESEED_CYCLE_OWED).and_then(Value::as_bool) == Some(true)
}

pub fn has_scope_data(state: &ScopeState) -> bool {
    !state.records.is_empty()
        || !state.outbox.is_empty()
        || state.journal.as_ref().is_some_and(|j| !j.is_empty())
        || !state.vv.is_empty()
}
