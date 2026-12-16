use std::collections::BTreeMap;

use ardia_state::sync_engine::scope::{
    Listing, ScopeOptions, ScopeState, SnapshotFile, SyncRecord, Transport, TransportError,
    ingest_snapshot, mark_applied, pull, snapshot_payload,
};
use ardia_state::sync_engine::{Clock, IndexMap, IndexSet, format_hlc};
use serde_json::{Value, json};

const NOW: i64 = 1_790_000_010_000;

fn fixed_now() -> i64 {
    NOW
}

struct Listed(Vec<(String, String)>);

impl Transport for Listed {
    fn write(&self, _scope: &str, _payload: &str) -> Result<String, TransportError> {
        Ok("unused".to_owned())
    }

    fn read(&self, _scope: &str, _known: &[String]) -> Result<Listing, TransportError> {
        Ok(Listing {
            files: self.0.clone(),
            pending: Vec::new(),
            damaged: Vec::new(),
            present: self.0.iter().map(|(id, _)| id.clone()).collect(),
        })
    }

    fn remove(&self, _scope: &str, _ids: &[String]) -> Result<(), TransportError> {
        Ok(())
    }
}

fn record(h: String, v: Value, device: &str, seq: u64) -> SyncRecord {
    SyncRecord {
        h,
        v,
        o: (device.to_owned(), seq),
    }
}

fn holding_an_older_concurrent_write() -> ScopeState {
    let mut state = ScopeState::default();
    state.put_record(
        "kv:k",
        record(format_hlc(NOW - 5_000, 0, "C"), json!("vc"), "C", 1),
    );
    mark_applied(&mut state, "C", 1);
    state
}

fn snapshot(
    device: &str,
    at: i64,
    vv: &[(&str, u64)],
    records: &[(&str, SyncRecord)],
) -> SnapshotFile {
    SnapshotFile {
        v: 1,
        kind: "snapshot".to_owned(),
        device: device.to_owned(),
        at,
        vv: vv.iter().map(|(d, s)| ((*d).to_owned(), *s)).collect(),
        seen: BTreeMap::new(),
        records: records
            .iter()
            .map(|(k, r)| ((*k).to_owned(), r.clone()))
            .collect::<IndexMap<_, _>>(),
    }
}

fn written_by_a() -> SnapshotFile {
    snapshot(
        "A",
        NOW - 3_000,
        &[("A", 1)],
        &[(
            "kv:k",
            record(format_hlc(NOW - 4_000, 0, "A"), json!("v1"), "A", 1),
        )],
    )
}

fn deleted_by_b() -> SnapshotFile {
    snapshot("B", NOW - 2_000, &[("A", 1), ("B", 1)], &[])
}

fn pulled_in(order: &[(&str, &SnapshotFile)]) -> ScopeState {
    let mut state = holding_an_older_concurrent_write();
    let mut clock = Clock::with_now("D", None, fixed_now);
    let listed = Listed(
        order
            .iter()
            .map(|(id, file)| ((*id).to_owned(), snapshot_payload(file)))
            .collect(),
    );
    pull(
        &mut state,
        &listed,
        "s",
        &mut clock,
        NOW,
        &ScopeOptions::default(),
    )
    .expect("pull");
    state
}

#[test]
fn two_snapshots_converge_on_the_same_records_whatever_order_they_are_listed_in() {
    let (a, b) = (written_by_a(), deleted_by_b());
    let forward = pulled_in(&[("sa", &a), ("sb", &b)]);
    let backward = pulled_in(&[("sb", &b), ("sa", &a)]);
    assert_eq!(forward.records, backward.records);
    assert_eq!(forward.vv, backward.vv);
    assert!(
        forward
            .records
            .get("kv:k")
            .is_none_or(|r| r.v != json!("v1")),
        "the deleted write came back: {:?}",
        forward.records.get("kv:k")
    );
}

#[test]
fn a_snapshot_whose_write_is_already_applied_never_brings_it_back_over_a_local_record() {
    let mut state = holding_an_older_concurrent_write();
    let mut clock = Clock::with_now("D", None, fixed_now);
    let mut changed = IndexSet::new();
    ingest_snapshot(&mut state, &deleted_by_b(), &mut clock, &mut changed);
    ingest_snapshot(&mut state, &written_by_a(), &mut clock, &mut changed);
    assert_eq!(state.records["kv:k"].v, json!("vc"));
    assert!(!changed.contains("kv:k"));
}
