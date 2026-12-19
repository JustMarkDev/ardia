use crate::Millis;
use crate::canon::utf16_len;
use crate::hlc::Hlc;
use crate::scope::{
    FileKind, FileMeta, LogFile, Op, RecoveryRead, ScopeOptions, ScopeState, SyncFile, Transport,
    TransportError, WriteDeadline, log_payload, mark_applied, mark_before_durable, parse_sync_file,
    settle_durable,
};
use indexmap::IndexSet;
use std::collections::{BTreeMap, HashMap, HashSet};

#[expect(
    clippy::cast_precision_loss,
    reason = "millisecond times are far below 2^53"
)]
#[must_use]
pub fn as_float(ms: Millis) -> f64 {
    ms as f64
}

fn append_outgoing(
    state: &mut ScopeState,
    device: &str,
    now: Millis,
    ops: Vec<Op>,
    update_origins: bool,
) {
    state.seq += 1;
    let seq = state.seq;
    if update_origins {
        for op in &ops {
            if let Some(mut record) = state
                .records
                .get(&op.k)
                .filter(|record| record.h == op.h)
                .cloned()
            {
                record.o = (device.to_owned(), seq);
                state.put_record(&op.k, record);
            }
        }
    }
    state.journal.get_or_insert_with(Vec::new).push(LogFile {
        v: 1,
        kind: "log".into(),
        device: device.to_owned(),
        seq,
        at: now,
        ops,
    });
}

fn discard_unsent(state: &mut ScopeState, ops: &[Op]) {
    for op in ops {
        if state
            .records
            .get(&op.k)
            .is_some_and(|record| record.h == op.h)
        {
            state.drop_record(&op.k);
            state.drop_base(&op.k);
        }
    }
}

fn queue_outgoing(
    state: &mut ScopeState,
    device: &str,
    now: Millis,
    limit: Option<usize>,
    write_deadline: Option<WriteDeadline<'_>>,
) -> Result<u64, TransportError> {
    if let Some(deadline_of) = write_deadline {
        let (expired, kept): (Vec<Op>, Vec<Op>) = std::mem::take(&mut state.outbox)
            .into_iter()
            .partition(|op| deadline_of(&op.k, &op.v).is_some_and(|at| at <= as_float(now)));
        discard_unsent(state, &expired);
        state.outbox = kept;
    }
    if state.outbox.is_empty() {
        return Ok(0);
    }
    let Some(limit) = limit else {
        let ops = std::mem::take(&mut state.outbox);
        append_outgoing(state, device, now, ops, false);
        return Ok(0);
    };
    let mut encoded = Vec::new();
    let sizes: Vec<usize> = state
        .outbox
        .iter()
        .map(|op| {
            encoded.clear();
            serde_json::to_writer(&mut encoded, op).map(|()| encoded.len() + 1)
        })
        .collect::<Result<_, _>>()
        .map_err(|_| TransportError::Failed("Sync couldn’t encode a change.".into()))?;
    let budget = limit.saturating_sub(1024);
    let mut batch = Vec::new();
    let mut bytes = 0;
    let mut skipped = 0;
    for (op, size) in std::mem::take(&mut state.outbox).into_iter().zip(sizes) {
        if size > budget {
            if state
                .records
                .get(&op.k)
                .is_some_and(|record| record.h == op.h)
            {
                state.skipped_oversized.insert(op.k, op.h);
                skipped += 1;
            }
            continue;
        }
        if bytes + size > budget {
            append_outgoing(state, device, now, std::mem::take(&mut batch), true);
            bytes = 0;
        }
        bytes += size;
        batch.push(op);
    }
    if !batch.is_empty() {
        append_outgoing(state, device, now, batch, true);
    }
    Ok(skipped)
}

struct Landed {
    id: Option<String>,
    bytes: u64,
    carried: Vec<Op>,
    uncarried: Vec<Op>,
}

impl Landed {
    fn written(id: String, payload: &str) -> Self {
        Landed {
            id: Some(id),
            bytes: utf16_len(payload),
            carried: Vec::new(),
            uncarried: Vec::new(),
        }
    }

    fn sorted(
        id: Option<String>,
        bytes: u64,
        file: &LogFile,
        carries: impl Fn(&Op) -> bool,
    ) -> Self {
        let (carried, uncarried) = file.ops.iter().cloned().partition(|op| carries(op));
        Landed {
            id,
            bytes,
            carried,
            uncarried,
        }
    }

    fn recovered(&self, file: &LogFile) -> LogFile {
        LogFile {
            ops: self.carried.clone(),
            ..file.clone()
        }
    }
}

enum Found {
    Landed(Landed),
    Absent,
    Pending,
}

struct LandedLog {
    id: String,
    bytes: u64,
    stamps: HashSet<(String, Hlc)>,
}

struct LandedSnapshot {
    vv: BTreeMap<String, u64>,
    stamps: HashMap<String, Hlc>,
}

struct OutgoingLookup {
    removed: bool,
    logs: HashMap<(String, u64), LandedLog>,
    snapshots: Vec<LandedSnapshot>,
    inspected: IndexSet<String>,
    read: bool,
    pending: bool,
}

fn carries_batch(entry: &FileMeta, journal: &[LogFile]) -> bool {
    match entry.k {
        FileKind::Log => journal
            .iter()
            .any(|batch| batch.device == entry.d && Some(batch.seq) == entry.s),
        FileKind::Snapshot => entry.vv.as_ref().is_some_and(|vv| {
            journal
                .iter()
                .any(|batch| vv.get(&batch.device).copied().unwrap_or(0) >= batch.seq)
        }),
        FileKind::Bad => false,
    }
}

impl OutgoingLookup {
    fn new(state: &ScopeState, removed: bool) -> Self {
        let inspected: IndexSet<String> =
            state.recovery_inspected.iter().flatten().cloned().collect();
        OutgoingLookup {
            removed,
            logs: HashMap::new(),
            snapshots: Vec::new(),
            inspected,
            read: false,
            pending: false,
        }
    }

    fn matching(&self, file: &LogFile) -> Option<Landed> {
        if let Some(log) = self.logs.get(&(file.device.clone(), file.seq)) {
            return Some(Landed::sorted(
                Some(log.id.clone()),
                log.bytes,
                file,
                |op| log.stamps.contains(&(op.k.clone(), op.h.clone())),
            ));
        }
        let covering: Vec<&LandedSnapshot> = self
            .snapshots
            .iter()
            .filter(|snapshot| snapshot.vv.get(&file.device).copied().unwrap_or(0) >= file.seq)
            .collect();
        (!covering.is_empty()).then(|| {
            Landed::sorted(None, 0, file, |op| {
                covering.iter().any(|snapshot| {
                    snapshot
                        .stamps
                        .get(&op.k)
                        .is_none_or(|stamp| *stamp >= op.h)
                })
            })
        })
    }

    fn find(
        &mut self,
        state: &mut ScopeState,
        transport: &dyn Transport,
        scope: &str,
        file: &LogFile,
    ) -> Result<Found, TransportError> {
        if let Some(landed) = self.matching(file) {
            return Ok(Found::Landed(landed));
        }
        if !self.read {
            self.read = true;
            self.inspect(state, transport, scope)?;
        }
        Ok(match self.matching(file) {
            Some(landed) => Found::Landed(landed),
            None if self.pending => Found::Pending,
            None => Found::Absent,
        })
    }

    fn inspect(
        &mut self,
        state: &mut ScopeState,
        transport: &dyn Transport,
        scope: &str,
    ) -> Result<(), TransportError> {
        let journal = state.journal.as_deref().unwrap_or_default();
        let known = |entry: &FileMeta| entry.k != FileKind::Bad && !carries_batch(entry, journal);
        let read = if self.inspected.is_empty() && state.files.values().all(known) {
            transport.read_for_recovery_known(scope, &state.files)
        } else {
            let mut ids: Vec<String> = self.inspected.iter().cloned().collect();
            ids.extend(
                state
                    .files
                    .iter()
                    .filter(|(id, entry)| !self.inspected.contains(*id) && known(entry))
                    .map(|(id, _)| id.clone()),
            );
            transport.read_for_recovery(scope, &ids)
        };
        let listing = match read {
            Ok(RecoveryRead::Listing(listing)) => listing,
            Ok(RecoveryRead::TimedOut) => {
                self.pending = true;
                return Ok(());
            }
            Err(TransportError::Cancelled) => return Err(TransportError::Cancelled),
            Err(_) if self.removed => {
                self.pending = true;
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let present: HashSet<&str> = listing.present.iter().map(String::as_str).collect();
        self.inspected.retain(|id| present.contains(id.as_str()));
        let unreadable: HashSet<&str> = listing
            .pending
            .iter()
            .map(String::as_str)
            .chain(listing.damaged.iter().map(|(id, _)| id.as_str()))
            .collect();
        self.pending = !unreadable.is_empty();
        for (id, payload) in &listing.files {
            let Some(entry) = parse_sync_file(payload) else {
                self.pending = true;
                continue;
            };
            let carries_journal = match entry {
                SyncFile::Log(log) => {
                    let carries = journal
                        .iter()
                        .any(|batch| batch.device == log.device && batch.seq == log.seq);
                    self.logs.insert(
                        (log.device, log.seq),
                        LandedLog {
                            id: id.clone(),
                            bytes: utf16_len(payload),
                            stamps: log.ops.into_iter().map(|op| (op.k, op.h)).collect(),
                        },
                    );
                    carries
                }
                SyncFile::Snapshot(snapshot) => {
                    let carries = journal.iter().any(|batch| {
                        snapshot.vv.get(&batch.device).copied().unwrap_or(0) >= batch.seq
                    });
                    self.snapshots.push(LandedSnapshot {
                        vv: snapshot.vv,
                        stamps: snapshot
                            .records
                            .into_iter()
                            .map(|(key, record)| (key, record.h))
                            .collect(),
                    });
                    carries
                }
            };
            if present.contains(id.as_str())
                && !unreadable.contains(id.as_str())
                && !carries_journal
            {
                self.inspected.insert(id.clone());
            }
        }
        state.recovery_inspected =
            (!self.inspected.is_empty()).then(|| self.inspected.iter().cloned().collect());
        Ok(())
    }
}

fn requeue_uncarried(state: &mut ScopeState, uncarried: &[Op], expired: &dyn Fn(&Op) -> bool) {
    let mut lapsed = Vec::new();
    for op in uncarried {
        if !state
            .records
            .get(&op.k)
            .is_some_and(|record| record.h == op.h)
        {
            continue;
        }
        if expired(op) {
            lapsed.push(op.clone());
        } else if !state.outbox.iter().any(|queued| queued.k == op.k) {
            state.outbox.push(op.clone());
        }
    }
    discard_unsent(state, &lapsed);
}

fn finish_outgoing(
    state: &mut ScopeState,
    file: &LogFile,
    landed: Option<String>,
    bytes: u64,
    now: Millis,
) {
    if let Some(id) = landed {
        state.files.insert(
            id,
            FileMeta {
                d: file.device.clone(),
                k: FileKind::Log,
                s: Some(file.seq),
                vv: None,
                at: file.at,
                b: Some(bytes),
            },
        );
    }
    mark_applied(state, &file.device, file.seq);
    state.see(&file.device, now);
}

pub fn recover_removed_outgoing(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    now: Millis,
    discard: &dyn Fn(&str) -> bool,
    discard_absent: bool,
    on_outgoing_recovery: &mut dyn FnMut(&LogFile),
) -> Result<bool, TransportError> {
    let journal = state.journal.clone().unwrap_or_default();
    let mut remaining = Vec::new();
    let mut absent = Vec::new();
    let mut landed = Vec::new();
    let mut lookup = OutgoingLookup::new(state, true);
    for file in journal {
        let dropped: Vec<Op> = file
            .ops
            .iter()
            .filter(|op| discard(&op.k))
            .cloned()
            .collect();
        if dropped.is_empty() {
            remaining.push(file);
            continue;
        }
        match lookup.find(state, transport, scope, &file)? {
            Found::Pending => remaining.push(file),
            Found::Absent if !discard_absent => remaining.push(file),
            Found::Absent => {
                absent.extend(dropped);
                let ops: Vec<Op> = file
                    .ops
                    .iter()
                    .filter(|op| !discard(&op.k))
                    .cloned()
                    .collect();
                if !ops.is_empty() {
                    remaining.push(LogFile { ops, ..file });
                }
            }
            Found::Landed(found) => landed.push((file, found)),
        }
    }
    if absent.is_empty() && landed.is_empty() {
        return Ok(false);
    }
    discard_unsent(state, &absent);
    for (file, found) in landed {
        requeue_uncarried(state, &found.uncarried, &|op| discard(&op.k));
        on_outgoing_recovery(&found.recovered(&file));
        finish_outgoing(state, &file, found.id, found.bytes, now);
    }
    if remaining.is_empty() {
        state.journal = None;
        state.recovery_inspected = None;
    } else {
        state.journal = Some(remaining);
    }
    Ok(true)
}

fn persist_journal(state: &ScopeState, options: &mut ScopeOptions) -> Result<(), TransportError> {
    match options.persist.as_mut() {
        Some(persist) => persist(state.journal.as_deref().unwrap_or_default()),
        None => Ok(()),
    }
}

pub fn flush(
    state: &mut ScopeState,
    transport: &dyn Transport,
    scope: &str,
    device: &str,
    now: &dyn Fn() -> Millis,
    options: &mut ScopeOptions,
) -> Result<(), TransportError> {
    let previous_seq = state.seq;
    let skipped = queue_outgoing(
        state,
        device,
        now(),
        transport.max_payload_bytes(),
        options.write_deadline,
    )?;
    if skipped > 0 {
        transport.count_oversized(skipped);
    }
    if state.journal.as_ref().is_none_or(Vec::is_empty) {
        state.journal = None;
        return Ok(());
    }
    if options.persist.is_some() {
        mark_before_durable(state, options.before_durable.as_mut())?;
        persist_journal(state, options)?;
        settle_durable(state);
    }
    let mut lookup: Option<OutgoingLookup> = None;
    let mut index = 0;
    while let Some(mut file) = state.journal.as_ref().and_then(|j| j.get(index)).cloned() {
        let mut payload = log_payload(&file);
        let mut landed: Option<Landed> = None;
        let mut checked_carrier = file.seq > previous_seq;
        let mut rejected_at = f64::NEG_INFINITY;
        while landed.is_none() {
            let at = as_float(now()).max(rejected_at);
            let mut expired = Vec::new();
            let mut not_after = f64::INFINITY;
            if let Some(deadline_of) = options.write_deadline {
                for (position, op) in file.ops.iter().enumerate() {
                    let Some(deadline) = deadline_of(&op.k, &op.v) else {
                        continue;
                    };
                    if deadline <= at {
                        expired.push(position);
                    } else if deadline < not_after {
                        not_after = deadline;
                    }
                }
            }
            if !expired.is_empty() {
                if !checked_carrier {
                    let finder = lookup.get_or_insert_with(|| OutgoingLookup::new(state, false));
                    match finder.find(state, transport, scope, &file)? {
                        Found::Pending => break,
                        Found::Landed(found) => {
                            let expired_by = |op: &Op| {
                                options.write_deadline.is_some_and(|deadline_of| {
                                    deadline_of(&op.k, &op.v).is_some_and(|deadline| deadline <= at)
                                })
                            };
                            requeue_uncarried(state, &found.uncarried, &expired_by);
                            if let Some(recovered) = options.on_outgoing_recovery.as_mut() {
                                recovered(&found.recovered(&file));
                            }
                            landed = Some(found);
                        }
                        Found::Absent => {}
                    }
                    checked_carrier = true;
                    continue;
                }
                let mut dropped = Vec::new();
                let mut kept = Vec::new();
                for (position, op) in std::mem::take(&mut file.ops).into_iter().enumerate() {
                    if expired.contains(&position) {
                        dropped.push(op);
                    } else {
                        kept.push(op);
                    }
                }
                file.ops = kept;
                if let Some(slot) = state.journal.as_mut().and_then(|j| j.get_mut(index)) {
                    *slot = file.clone();
                }
                discard_unsent(state, &dropped);
                persist_journal(state, options)?;
                payload = log_payload(&file);
                continue;
            }
            let limit = not_after.is_finite().then_some(not_after);
            match transport.write_before(scope, &payload, limit)? {
                Some(id) => landed = Some(Landed::written(id, &payload)),
                None if not_after.is_finite() => rejected_at = not_after,
                None => {
                    return Err(TransportError::Failed(
                        "the carrier write returned no file ID".into(),
                    ));
                }
            }
        }
        let Some(landed) = landed else {
            index += 1;
            continue;
        };
        finish_outgoing(state, &file, landed.id, landed.bytes, now());
        if let Some(journal) = state.journal.as_mut() {
            journal.remove(index);
        }
        if state.journal.as_ref().is_some_and(|j| !j.is_empty())
            && let Some(checkpoint) = options.checkpoint_outgoing.as_mut()
        {
            checkpoint()?;
        }
    }
    if state.journal.as_ref().is_some_and(|j| !j.is_empty()) {
        return Ok(());
    }
    state.journal = None;
    state.recovery_inspected = None;
    settle_durable(state);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_keeps_every_sendable_change_and_its_origin() {
        use crate::scope::SyncRecord;
        for mask in 0..8 {
            for limit in [0, 64, 128, 256] {
                let mut state = ScopeState::default();
                for i in 0..3 {
                    let k = format!("k{i}");
                    let h = crate::format_hlc(1, i, "d");
                    let v = if mask & (1 << i) == 0 {
                        serde_json::Value::Null
                    } else {
                        "文".repeat(100).into()
                    };
                    state.put_record(
                        &k,
                        SyncRecord {
                            h: h.clone(),
                            v: v.clone(),
                            o: ("d".into(), 1),
                        },
                    );
                    state.outbox.push(Op { k, h, v });
                }
                let original = state.outbox.clone();
                queue_outgoing(&mut state, "d", 1, Some(limit + 1024), None).unwrap();
                let mut sent = Vec::new();
                for file in state.journal.iter().flatten() {
                    assert_eq!(
                        parse_sync_file(&log_payload(file)),
                        Some(SyncFile::Log(file.clone()))
                    );
                    for op in &file.ops {
                        assert_eq!(state.records[&op.k].o.1, file.seq);
                        sent.push(op.clone());
                    }
                }
                let expected = original
                    .into_iter()
                    .filter(|op| serde_json::to_vec(op).unwrap().len() < limit)
                    .collect::<Vec<_>>();
                assert_eq!(sent, expected);
                assert_eq!(state.skipped_oversized.len() + sent.len(), 3);
            }
        }
    }
}
