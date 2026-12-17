use std::collections::BTreeMap;

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::Millis;
use crate::scope::{FileMeta, LogFile, Op, ScopeState};

type Fields = Map<String, Value>;

const REST_KEYS: &[&str] = &[
    "unapplied",
    "vv",
    "extra",
    "files",
    "damaged",
    "pendingSince",
    "seq",
    "outbox",
    "skippedOversized",
    "journal",
    "recoveryInspected",
    "seen",
    "joined",
    "awaitRemote",
    "awaitSince",
    "rebase",
    "rebaseId",
    "applyAs",
    "snapshotAt",
    "pending",
    "applying",
    "applyingIds",
    "applyingTrimmed",
];

fn shadows_rest(other: &Fields) -> bool {
    other.keys().any(|key| REST_KEYS.contains(&key.as_str()))
}

pub(crate) fn same_rest(a: &ScopeState, b: &ScopeState) -> bool {
    if a.applying.is_none()
        && b.applying.is_none()
        && !shadows_rest(&a.other)
        && !shadows_rest(&b.other)
    {
        return a.unapplied == b.unapplied
            && a.vv == b.vv
            && a.extra == b.extra
            && a.files == b.files
            && a.damaged == b.damaged
            && a.pending_since == b.pending_since
            && a.seq == b.seq
            && a.outbox == b.outbox
            && a.skipped_oversized == b.skipped_oversized
            && a.journal == b.journal
            && a.recovery_inspected == b.recovery_inspected
            && a.seen == b.seen
            && a.joined == b.joined
            && a.await_remote == b.await_remote
            && a.await_since == b.await_since
            && a.rebase == b.rebase
            && a.rebase_id == b.rebase_id
            && a.apply_as == b.apply_as
            && a.snapshot_at == b.snapshot_at
            && a.pending == b.pending
            && a.other == b.other;
    }
    rest_value(a) == rest_value(b)
}

pub(crate) fn rest_value(state: &ScopeState) -> Value {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ScopeRest<'a> {
        unapplied: &'a Vec<String>,
        vv: &'a BTreeMap<String, u64>,
        extra: &'a BTreeMap<String, Vec<u64>>,
        files: &'a IndexMap<String, FileMeta>,
        damaged: &'a IndexMap<String, Millis>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pending_since: &'a Option<IndexMap<String, Millis>>,
        seq: u64,
        outbox: &'a Vec<Op>,
        #[serde(skip_serializing_if = "IndexMap::is_empty")]
        skipped_oversized: &'a IndexMap<String, String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        journal: &'a Option<Vec<LogFile>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recovery_inspected: &'a Option<Vec<String>>,
        seen: &'a BTreeMap<String, Millis>,
        joined: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        await_remote: &'a Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        await_since: &'a Option<Millis>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rebase: &'a Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rebase_id: &'a Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        apply_as: &'a Option<IndexMap<String, String>>,
        snapshot_at: Millis,
        pending: u64,
        #[serde(flatten)]
        other: &'a Fields,
    }
    let rest = ScopeRest {
        unapplied: &state.unapplied,
        vv: &state.vv,
        extra: &state.extra,
        files: &state.files,
        damaged: &state.damaged,
        pending_since: &state.pending_since,
        seq: state.seq,
        outbox: &state.outbox,
        skipped_oversized: &state.skipped_oversized,
        journal: &state.journal,
        recovery_inspected: &state.recovery_inspected,
        seen: &state.seen,
        joined: state.joined,
        await_remote: &state.await_remote,
        await_since: &state.await_since,
        rebase: &state.rebase,
        rebase_id: &state.rebase_id,
        apply_as: &state.apply_as,
        snapshot_at: state.snapshot_at,
        pending: state.pending,
        other: &state.other,
    };
    let mut value = serde_json::to_value(&rest).unwrap_or(Value::Null);
    if let Value::Object(map) = &mut value {
        crate::apply_batches::rest_with_applying(state, map);
    }
    value
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{rest_value, same_rest, shadows_rest};
    use crate::scope::ScopeState;

    #[test]
    fn direct_comparison_handles_scope_gen_metadata_and_shadowed_fields() {
        let mut a = ScopeState::default();
        let mut b = ScopeState::default();
        a.other.insert("scopeGen".into(), json!("g1"));
        b.other.insert("scopeGen".into(), json!("g1"));
        assert!(!shadows_rest(&a.other));
        assert!(same_rest(&a, &b));
        assert_eq!(same_rest(&a, &b), rest_value(&a) == rest_value(&b));

        b.other.insert("scopeGen".into(), json!("g2"));
        assert!(!same_rest(&a, &b));
        assert_eq!(same_rest(&a, &b), rest_value(&a) == rest_value(&b));

        let mut shadowed = ScopeState::default();
        shadowed.other.insert("seq".into(), json!(0));
        assert!(shadows_rest(&shadowed.other));
        assert_eq!(
            same_rest(&shadowed, &ScopeState::default()),
            rest_value(&shadowed) == rest_value(&ScopeState::default())
        );
    }
}
