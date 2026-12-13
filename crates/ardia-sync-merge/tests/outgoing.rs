#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ardia_sync_merge::scope::{log_payload, snapshot_payload};
use ardia_sync_merge::{
    FileKind, IndexMap, Listing, LogFile, Op, RecoveryRead, ScopeOptions, ScopeState, SnapshotFile,
    SyncRecord, Transport, TransportError, flush, recover_removed_outgoing,
};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

const PHONE: &str = "phoneaaaaaaaaaaaaaaaaaaaaa";
const MAC: &str = "macaaaaaaaaaaaaaaaaaaaaaaa";
const SENT_AT: i64 = 1_790_812_800_000;
const LIFETIME: i64 = 7 * 86_400_000;
const EXPIRED: i64 = SENT_AT + LIFETIME + 1;

#[derive(Clone, Copy, PartialEq)]
enum Recovery {
    Reads,
    TimesOut,
    Fails,
    Cancelled,
}

struct Carrier {
    files: RefCell<IndexMap<String, String>>,
    downloading: RefCell<Vec<String>>,
    counter: Cell<u64>,
    recovery_reads: RefCell<Vec<Vec<String>>>,
    recovery: Cell<Recovery>,
    clock: Cell<i64>,
    write_takes: Cell<i64>,
}

impl Carrier {
    fn new(now: i64) -> Self {
        Carrier {
            files: RefCell::new(IndexMap::new()),
            downloading: RefCell::new(Vec::new()),
            counter: Cell::new(0),
            recovery_reads: RefCell::new(Vec::new()),
            recovery: Cell::new(Recovery::Reads),
            clock: Cell::new(now),
            write_takes: Cell::new(0),
        }
    }

    fn holding(&self, id: &str, payload: &str) {
        self.files
            .borrow_mut()
            .insert(id.to_owned(), payload.to_owned());
    }

    fn logs(&self) -> Vec<LogFile> {
        self.files
            .borrow()
            .values()
            .filter_map(|payload| serde_json::from_str(payload).ok())
            .collect()
    }
}

impl Transport for Carrier {
    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        Ok(self.write_before(scope, payload, None)?.unwrap())
    }

    fn write_before(
        &self,
        _: &str,
        payload: &str,
        not_after: Option<f64>,
    ) -> Result<Option<String>, TransportError> {
        self.clock.set(self.clock.get() + self.write_takes.get());
        #[expect(clippy::cast_precision_loss, reason = "test times are small")]
        if not_after.is_some_and(|limit| self.clock.get() as f64 >= limit) {
            return Ok(None);
        }
        self.counter.set(self.counter.get() + 1);
        let id = format!("written{}", self.counter.get());
        self.holding(&id, payload);
        Ok(Some(id))
    }

    fn read(&self, _: &str, known: &[String]) -> Result<Listing, TransportError> {
        let downloading = self.downloading.borrow();
        let mut listing = Listing::default();
        for id in downloading.iter() {
            listing.present.push(id.clone());
            if !known.contains(id) {
                listing.pending.push(id.clone());
            }
        }
        for (id, payload) in self.files.borrow().iter() {
            listing.present.push(id.clone());
            if !known.contains(id) {
                listing.files.push((id.clone(), payload.clone()));
            }
        }
        Ok(listing)
    }

    fn read_for_recovery(
        &self,
        scope: &str,
        known: &[String],
    ) -> Result<RecoveryRead, TransportError> {
        self.recovery_reads.borrow_mut().push(known.to_vec());
        match self.recovery.get() {
            Recovery::Reads => self.read(scope, known).map(RecoveryRead::Listing),
            Recovery::TimesOut => Ok(RecoveryRead::TimedOut),
            Recovery::Fails => Err(TransportError::Unreadable("offline".into())),
            Recovery::Cancelled => Err(TransportError::Cancelled),
        }
    }

    fn remove(&self, _: &str, _: &[String]) -> Result<(), TransportError> {
        Ok(())
    }
}

fn hlc(n: u32) -> String {
    format!("0muorpc00.{n:04}.{PHONE}")
}

fn send_op(key: &str, at: i64, n: u32) -> Op {
    Op {
        k: format!("send:{key}"),
        h: hlc(n),
        v: json!({ "u": format!("https://{key}.example/"), "to": MAC, "from": PHONE, "at": at }),
    }
}

fn tabs_op(n: u32) -> Op {
    Op {
        k: format!("tabs:{PHONE}"),
        h: hlc(n),
        v: json!({ "n": "iPhone" }),
    }
}

fn batch(seq: u64, ops: Vec<Op>) -> LogFile {
    LogFile {
        v: 1,
        kind: "log".into(),
        device: PHONE.into(),
        seq,
        at: SENT_AT,
        ops,
    }
}

fn restored(ops: Vec<Op>) -> ScopeState {
    let mut state = ScopeState::default();
    for op in &ops {
        state.put_record(
            &op.k,
            SyncRecord {
                h: op.h.clone(),
                v: op.v.clone(),
                o: (PHONE.into(), 1),
            },
        );
    }
    state.seq = 1;
    state.journal = Some(vec![batch(1, ops)]);
    state
}

fn deadline(key: &str, value: &Value) -> Option<f64> {
    if !key.starts_with("send:") || value.is_null() {
        return None;
    }
    #[expect(clippy::cast_precision_loss, reason = "test times are small")]
    Some(value["at"].as_f64().unwrap_or(f64::NAN) + LIFETIME as f64)
}

struct Flushed {
    recovered: Vec<String>,
    persisted: Vec<Vec<LogFile>>,
    result: Result<(), TransportError>,
}

fn flush_at(state: &mut ScopeState, carrier: &Carrier, now: i64) -> Flushed {
    let recovered = Rc::new(RefCell::new(Vec::new()));
    let persisted = Rc::new(RefCell::new(Vec::new()));
    let noted = Rc::clone(&recovered);
    let saved = Rc::clone(&persisted);
    let mut options = ScopeOptions {
        write_deadline: Some(&deadline),
        on_outgoing_recovery: Some(Box::new(move |file: &LogFile| {
            noted
                .borrow_mut()
                .extend(file.ops.iter().map(|op| op.k.clone()));
        })),
        persist: Some(Box::new(move |batches: &[LogFile]| {
            saved.borrow_mut().push(batches.to_vec());
            Ok(())
        })),
        ..ScopeOptions::default()
    };
    let at = || now.max(carrier.clock.get());
    let result = flush(state, carrier, "p:one", PHONE, &at, &mut options);
    drop(options);
    Flushed {
        recovered: recovered.take(),
        persisted: persisted.take(),
        result,
    }
}

#[test]
fn an_expired_send_written_before_a_crash_is_found_by_sender_and_sequence() {
    let send = send_op("crash", SENT_AT, 1);
    let mut state = restored(vec![send.clone()]);
    let carrier = Carrier::new(EXPIRED);
    carrier.holding("landed", &log_payload(&batch(1, vec![send.clone()])));

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert_eq!(flushed.recovered, vec![send.k.clone()]);
    assert_eq!(carrier.files.borrow().len(), 1);
    assert_eq!(state.journal, None);
    assert_eq!(state.recovery_inspected, None);
    assert_eq!(state.vv.get(PHONE), Some(&1));
    let meta = &state.files["landed"];
    assert_eq!((meta.k.clone(), meta.s), (FileKind::Log, Some(1)));
    assert!(state.records.contains_key(&send.k));
}

#[test]
fn an_expired_send_compacted_into_a_snapshot_counts_as_published() {
    let send = send_op("snapshotted", SENT_AT, 1);
    let mut state = restored(vec![send.clone()]);
    let carrier = Carrier::new(EXPIRED);
    let snapshot = SnapshotFile {
        v: 1,
        kind: "snapshot".into(),
        device: MAC.into(),
        at: SENT_AT,
        vv: BTreeMap::from([(PHONE.to_owned(), 3)]),
        seen: BTreeMap::new(),
        records: IndexMap::new(),
    };
    carrier.holding("snapshot", &snapshot_payload(&snapshot));

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert_eq!(flushed.recovered, vec![send.k]);
    assert_eq!(carrier.files.borrow().len(), 1);
    assert_eq!(state.journal, None);
    assert!(!state.files.contains_key("snapshot"));
    assert_eq!(state.vv.get(PHONE), Some(&1));
}

#[test]
fn an_expired_send_that_never_landed_is_dropped_and_the_rest_still_goes_out() {
    let send = send_op("lost", SENT_AT, 1);
    let tabs = tabs_op(2);
    let mut state = restored(vec![send.clone(), tabs.clone()]);
    let carrier = Carrier::new(EXPIRED);

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert!(flushed.recovered.is_empty());
    let logs = carrier.logs();
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].seq, 1);
    assert_eq!(logs[0].ops, vec![tabs.clone()]);
    assert!(!state.records.contains_key(&send.k));
    assert!(!state.base.contains_key(&send.k));
    assert!(state.records.contains_key(&tabs.k));
    assert_eq!(
        flushed.persisted.last().unwrap(),
        &vec![batch(1, vec![tabs])]
    );
    assert_eq!(state.journal, None);
}

#[test]
fn an_unread_file_holds_the_batch_and_inspected_files_are_skipped_next_time() {
    let send = send_op("waiting", SENT_AT, 1);
    let mut state = restored(vec![send.clone()]);
    let carrier = Carrier::new(EXPIRED);
    let other = LogFile {
        device: MAC.into(),
        ..batch(9, vec![])
    };
    carrier.holding("unrelated", &log_payload(&other));
    carrier.downloading.borrow_mut().push("cloud".into());

    let first = flush_at(&mut state, &carrier, EXPIRED);

    first.result.unwrap();
    assert!(first.recovered.is_empty());
    assert_eq!(carrier.files.borrow().len(), 1);
    assert_eq!(state.journal.as_ref().map(Vec::len), Some(1));
    assert!(state.records.contains_key(&send.k));
    assert_eq!(state.recovery_inspected, Some(vec!["unrelated".to_owned()]));

    carrier.downloading.borrow_mut().clear();
    carrier.holding("cloud", &log_payload(&batch(1, vec![send.clone()])));
    let second = flush_at(&mut state, &carrier, EXPIRED);

    second.result.unwrap();
    assert_eq!(second.recovered, vec![send.k]);
    assert!(carrier.recovery_reads.borrow()[1].contains(&"unrelated".to_owned()));
    assert_eq!(carrier.files.borrow().len(), 2);
    assert_eq!(state.journal, None);
    assert_eq!(state.recovery_inspected, None);
}

#[test]
fn a_recovery_read_that_times_out_waits_and_other_failures_stop_the_flush() {
    let send = send_op("slow", SENT_AT, 1);
    let mut state = restored(vec![send]);
    let carrier = Carrier::new(EXPIRED);
    carrier.recovery.set(Recovery::TimesOut);

    let timed_out = flush_at(&mut state, &carrier, EXPIRED);
    timed_out.result.unwrap();
    assert_eq!(state.journal.as_ref().map(Vec::len), Some(1));
    assert!(carrier.files.borrow().is_empty());

    carrier.recovery.set(Recovery::Fails);
    let failed = flush_at(&mut state, &carrier, EXPIRED);
    assert!(matches!(failed.result, Err(TransportError::Unreadable(_))));
    assert_eq!(state.journal.as_ref().map(Vec::len), Some(1));

    carrier.recovery.set(Recovery::Cancelled);
    let cancelled = flush_at(&mut state, &carrier, EXPIRED);
    assert_eq!(cancelled.result, Err(TransportError::Cancelled));
}

#[test]
fn a_send_that_expires_while_it_is_written_is_dropped_before_publication() {
    let now = SENT_AT + LIFETIME - 5;
    let send = send_op("late", SENT_AT, 1);
    let mut state = ScopeState::default();
    state.put_record(
        &send.k,
        SyncRecord {
            h: send.h.clone(),
            v: send.v.clone(),
            o: (PHONE.into(), 0),
        },
    );
    state.outbox.push(send.clone());
    let carrier = Carrier::new(now);
    carrier.write_takes.set(10);

    let flushed = flush_at(&mut state, &carrier, now);

    flushed.result.unwrap();
    let logs = carrier.logs();
    assert_eq!(logs.len(), 1);
    assert!(logs[0].ops.is_empty());
    assert!(!state.records.contains_key(&send.k));
    assert!(carrier.recovery_reads.borrow().is_empty());
    assert_eq!(state.journal, None);
}

#[test]
fn a_queued_send_past_its_deadline_is_never_journaled() {
    let send = send_op("stale", SENT_AT, 1);
    let mut state = ScopeState::default();
    state.put_record(
        &send.k,
        SyncRecord {
            h: send.h.clone(),
            v: send.v.clone(),
            o: (PHONE.into(), 0),
        },
    );
    state.outbox.push(send.clone());
    let carrier = Carrier::new(EXPIRED);

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert!(carrier.files.borrow().is_empty());
    assert!(flushed.persisted.is_empty());
    assert_eq!((state.seq, state.journal.clone()), (0, None));
    assert!(!state.records.contains_key(&send.k));
}

fn recover(
    state: &mut ScopeState,
    carrier: &Carrier,
    discard_absent: bool,
) -> (Result<bool, TransportError>, Vec<String>) {
    let mut recovered = Vec::new();
    let result = recover_removed_outgoing(
        state,
        carrier,
        "p:gone",
        EXPIRED,
        &|key| key.starts_with("send:"),
        discard_absent,
        &mut |file| recovered.extend(file.ops.iter().map(|op| op.k.clone())),
    );
    (result, recovered)
}

#[test]
fn a_removed_space_keeps_sends_that_landed_and_drops_those_that_did_not() {
    let landed = send_op("landed", SENT_AT, 1);
    let mut state = restored(vec![landed.clone()]);
    let carrier = Carrier::new(EXPIRED);
    carrier.holding("landed", &log_payload(&batch(1, vec![landed.clone()])));
    let (result, recovered) = recover(&mut state, &carrier, true);
    assert_eq!(result, Ok(true));
    assert_eq!(recovered, vec![landed.k]);
    assert_eq!(state.journal, None);
    assert_eq!(state.vv.get(PHONE), Some(&1));

    let lost = send_op("lost", SENT_AT, 1);
    let tabs = tabs_op(2);
    let mut state = restored(vec![lost.clone(), tabs.clone()]);
    let carrier = Carrier::new(EXPIRED);
    let (result, recovered) = recover(&mut state, &carrier, false);
    assert_eq!(result, Ok(false));
    assert!(recovered.is_empty());
    assert_eq!(state.journal.as_ref().map(|j| j[0].ops.len()), Some(2));

    let (result, recovered) = recover(&mut state, &carrier, true);
    assert_eq!(result, Ok(true));
    assert!(recovered.is_empty());
    assert_eq!(state.journal, Some(vec![batch(1, vec![tabs.clone()])]));
    assert!(!state.records.contains_key(&lost.k));
    assert!(state.records.contains_key(&tabs.k));
}

#[test]
fn a_removed_space_waits_when_the_folder_cannot_be_read_but_not_when_cancelled() {
    let send = send_op("unknown", SENT_AT, 1);
    let mut state = restored(vec![send.clone()]);
    let carrier = Carrier::new(EXPIRED);
    carrier.recovery.set(Recovery::Fails);
    assert_eq!(recover(&mut state, &carrier, true).0, Ok(false));
    assert!(state.records.contains_key(&send.k));
    assert_eq!(state.journal.as_ref().map(Vec::len), Some(1));

    carrier.recovery.set(Recovery::Cancelled);
    assert_eq!(
        recover(&mut state, &carrier, true).0,
        Err(TransportError::Cancelled)
    );
}

const DAY: i64 = 86_400_000;

#[test]
fn a_recovered_carrier_credits_only_the_ops_it_actually_holds() {
    let trimmed = send_op("trimmed", SENT_AT, 1);
    let carried = send_op("carried", SENT_AT + DAY, 2);
    let mut state = restored(vec![trimmed.clone(), carried.clone()]);
    let carrier = Carrier::new(EXPIRED);
    let landed = log_payload(&batch(1, vec![carried.clone()]));
    carrier.holding("landed", &landed);

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert_eq!(flushed.recovered, vec![carried.k.clone()]);
    assert_eq!(carrier.files.borrow().len(), 1);
    assert_eq!(state.journal, None);
    assert!(state.outbox.is_empty());
    assert!(!state.records.contains_key(&trimmed.k));
    assert!(!state.base.contains_key(&trimmed.k));
    assert!(state.records.contains_key(&carried.k));
    let meta = &state.files["landed"];
    assert_eq!((meta.k.clone(), meta.s), (FileKind::Log, Some(1)));
    assert_eq!(meta.b, Some(ardia_sync_merge::canon::utf16_len(&landed)));
}

#[test]
fn an_uncarried_op_that_has_not_expired_goes_back_to_the_outbox() {
    let trimmed = send_op("trimmed", SENT_AT, 1);
    let tabs = tabs_op(2);
    let mut state = restored(vec![trimmed.clone(), tabs.clone()]);
    let carrier = Carrier::new(EXPIRED);
    carrier.holding("landed", &log_payload(&batch(1, vec![])));

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert!(flushed.recovered.is_empty());
    assert!(!state.records.contains_key(&trimmed.k));
    assert_eq!(state.outbox, vec![tabs.clone()]);
    assert!(state.records.contains_key(&tabs.k));
    assert_eq!(state.journal, None);
}

#[test]
fn a_known_carrier_is_read_again_before_its_ops_are_credited() {
    let trimmed = send_op("trimmed", SENT_AT, 1);
    let carried = send_op("carried", SENT_AT + DAY, 2);
    let mut state = restored(vec![trimmed.clone(), carried.clone()]);
    state.files.insert(
        "landed".into(),
        serde_json::from_value(json!({ "d": PHONE, "k": "log", "s": 1, "at": SENT_AT, "b": 1 }))
            .unwrap(),
    );
    let carrier = Carrier::new(EXPIRED);
    carrier.holding("landed", &log_payload(&batch(1, vec![carried.clone()])));

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert_eq!(flushed.recovered, vec![carried.k]);
    assert!(!carrier.recovery_reads.borrow()[0].contains(&"landed".to_owned()));
    assert!(!state.records.contains_key(&trimmed.k));
}

#[test]
fn a_snapshot_holding_an_older_stamp_does_not_credit_the_newer_send() {
    let older = send_op("replaced", SENT_AT - DAY, 1);
    let newer = send_op("replaced", SENT_AT, 2);
    let mut state = restored(vec![newer.clone()]);
    let carrier = Carrier::new(EXPIRED);
    let snapshot = SnapshotFile {
        v: 1,
        kind: "snapshot".into(),
        device: MAC.into(),
        at: SENT_AT,
        vv: BTreeMap::from([(PHONE.to_owned(), 1)]),
        seen: BTreeMap::new(),
        records: IndexMap::from([(
            older.k.clone(),
            SyncRecord {
                h: older.h,
                v: older.v,
                o: (PHONE.into(), 0),
            },
        )]),
    };
    carrier.holding("snapshot", &snapshot_payload(&snapshot));

    let flushed = flush_at(&mut state, &carrier, EXPIRED);

    flushed.result.unwrap();
    assert!(flushed.recovered.is_empty());
    assert!(!state.records.contains_key(&newer.k));
    assert_eq!(state.journal, None);
}

#[test]
fn a_removed_space_credits_only_what_its_carrier_holds() {
    let trimmed = send_op("trimmed", SENT_AT, 1);
    let carried = send_op("carried", SENT_AT + DAY, 2);
    let mut state = restored(vec![trimmed.clone(), carried.clone()]);
    let carrier = Carrier::new(EXPIRED);
    carrier.holding("landed", &log_payload(&batch(1, vec![carried.clone()])));

    let (result, recovered) = recover(&mut state, &carrier, false);

    assert_eq!(result, Ok(true));
    assert_eq!(recovered, vec![carried.k]);
    assert_eq!(state.journal, None);
    assert!(!state.records.contains_key(&trimmed.k));
    assert!(state.outbox.is_empty());
}
