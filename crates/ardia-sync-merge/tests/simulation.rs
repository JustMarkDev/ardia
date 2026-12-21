use ardia_sync_merge::scope::{log_payload, snapshot_payload};
use ardia_sync_merge::sync_core::{base32_encode, vault};
use ardia_sync_merge::{
    Clock, IndexMap, Listing, LogFile, MOST_CLOCK_LEAD, Op, ScopeOptions, ScopeState, SnapshotFile,
    SyncRecord, Transport, TransportError, format_hlc, pull,
};
use ardia_sync_merge::{canonical, compact, flush, order::group_chain, restore_journal};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

const NOW: i64 = 1_790_000_000_000;
const SCOPE: &str = "profile";

#[derive(Default)]
struct Network {
    files: RefCell<IndexMap<String, String>>,
    delivery: RefCell<Option<Vec<usize>>>,
    lose_ack: Cell<bool>,
    reads: Cell<usize>,
}

impl Transport for Network {
    fn write(&self, _: &str, payload: &str) -> Result<String, TransportError> {
        let mut files = self.files.borrow_mut();
        let id = base32_encode(&(files.len() as u128).to_be_bytes());
        files.insert(id.clone(), payload.into());
        if self.lose_ack.replace(false) {
            return Err(TransportError::Cancelled);
        }
        Ok(id)
    }

    fn read(&self, _: &str, known: &[String]) -> Result<Listing, TransportError> {
        let files = self.files.borrow();
        let delivery = self.delivery.borrow();
        let ids = delivery.as_ref().map_or_else(
            || files.keys().collect::<Vec<_>>(),
            |indices| {
                indices
                    .iter()
                    .map(|&i| files.get_index(i).unwrap().0)
                    .collect()
            },
        );
        let names: Vec<_> = ids.iter().map(|id| vault::file_name(id)).collect();
        let known: Vec<_> = known.iter().map(String::as_str).collect();
        let listing = vault::list(names.iter().map(String::as_str), &known);
        self.reads.set(self.reads.get() + listing.open.len());
        let open: std::collections::HashSet<_> = listing.open.into_iter().collect();
        Ok(Listing {
            files: ids
                .into_iter()
                .filter(|id| open.contains(*id))
                .map(|id| (id.clone(), files[id].clone()))
                .collect(),
            present: listing.present,
            ..Default::default()
        })
    }

    fn remove(&self, _: &str, ids: &[String]) -> Result<(), TransportError> {
        assert!(ids.is_empty());
        Ok(())
    }
}

#[test]
fn clock_recovery_retries_logs_and_snapshots_even_after_restart() {
    for snapshot in [false, true] {
        let net = Network::default();
        let device = "ios".to_owned();
        let h = format_hlc(NOW + MOST_CLOCK_LEAD + 1, 0, &device);
        let k = "bm:k".to_owned();
        let v = json!("late");
        let payload = if snapshot {
            snapshot_payload(&SnapshotFile {
                v: 1,
                kind: "snapshot".into(),
                device: device.clone(),
                at: NOW,
                vv: BTreeMap::from([(device.clone(), 1)]),
                seen: BTreeMap::new(),
                records: IndexMap::from([(
                    k,
                    SyncRecord {
                        h,
                        v,
                        o: (device, 1),
                    },
                )]),
            })
        } else {
            log_payload(&LogFile {
                v: 1,
                kind: "log".into(),
                device,
                at: NOW,
                seq: 1,
                ops: vec![Op { k, h, v }],
            })
        };
        let id = net.write(SCOPE, &payload).unwrap();
        let mut state = ScopeState::default();
        for offset in [0, 0, 1, 2] {
            let mut clock = Clock::with_clock("mac", None, Arc::new(move || NOW + offset));
            let changed = pull(
                &mut state,
                &net,
                SCOPE,
                &mut clock,
                NOW + offset,
                &ScopeOptions::default(),
            )
            .unwrap();
            assert_eq!(
                changed.contains("bm:k"),
                offset == 1,
                "snapshot={snapshot} offset={offset}"
            );
            assert_eq!(state.vv.get("ios").copied(), (offset > 0).then_some(1));
            assert_eq!(ardia_sync_merge::pull_settled(&state), offset > 0);
            let checkpoint = ScopeState::from_value(&state.to_value()).unwrap();
            assert_eq!(ardia_sync_merge::pull_settled(&checkpoint), offset > 0);
            assert_eq!(state.files.contains_key(&id), offset > 0);
            assert_eq!(net.reads.get(), 1 + usize::from(offset > 0));
        }
        assert_eq!(state.records["bm:k"].v, "late");
        let mut legacy = state.to_value();
        legacy["vv"] = json!({});
        legacy["records"] = json!({});
        let mut restored = ScopeState::from_value(&legacy).unwrap();
        let mut clock = Clock::with_now("mac", None, || NOW + 1);
        let changed = pull(
            &mut restored,
            &net,
            SCOPE,
            &mut clock,
            NOW + 1,
            &ScopeOptions::default(),
        )
        .unwrap();
        assert!(changed.contains("bm:k"));
    }
}

const DEVICES: [&str; 5] = ["macos", "windows", "linux", "ios", "android"];
const PREFIXES: [&str; 5] = ["otab:t:", "otab:g:", "prof:", "bm:", "set:"];
const SEED: u64 = 0x5eed_3651;
const EDITS: usize = 10_000;

struct Random(u64);

impl Random {
    fn pick(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }

    fn shuffle(&mut self, packets: &mut [usize]) {
        for i in (1..packets.len()).rev() {
            packets.swap(i, self.pick(i + 1));
        }
    }

    fn edit(&mut self, step: usize) -> (String, Value) {
        let prefix = PREFIXES[self.pick(PREFIXES.len())];
        let key = format!("{prefix}{}", self.pick(20));
        let group = self.pick(24).to_string();
        let title = format!("edit-{step}");
        let value = if self.pick(5) == 0 {
            Value::Null
        } else {
            match prefix {
                "otab:t:" => {
                    json!({"u":"https://example.org/", "t": title, "pos":"V", "g":group, "a":NOW})
                }
                "otab:g:" => json!({"n":title, "p":group}),
                "prof:" => json!({"n":title, "c":"blue"}),
                "bm:" => {
                    json!({"k":"u", "p":"bar", "t":title, "u":"https://example.org/", "a":NOW, "pos":"V"})
                }
                _ => json!({"v":step}),
            }
        };
        (key, value)
    }
}

struct Replica {
    device: &'static str,
    wall: Arc<AtomicI64>,
    clock: Clock,
    state: ScopeState,
}

fn clock_for(device: &str, wall: Arc<AtomicI64>, last: Option<&str>) -> Clock {
    Clock::with_clock(device, last, Arc::new(move || wall.load(Ordering::Relaxed)))
}

impl Replica {
    fn new(device: &'static str) -> Self {
        let wall = Arc::new(AtomicI64::new(NOW));
        Self {
            device,
            clock: clock_for(device, wall.clone(), None),
            wall,
            state: ScopeState::default(),
        }
    }

    fn publish(&mut self, net: &Network, key: &str, value: Value, failure: usize) -> SyncRecord {
        let now = self.wall.load(Ordering::Relaxed);
        let crash = failure < 2;
        let checkpoint = crash.then(|| (self.state.to_value(), self.clock.last()));
        let record = SyncRecord {
            h: self.clock.tick(),
            v: value.clone(),
            o: (self.device.into(), self.state.seq + 1),
        };
        self.state.put_record(key, record.clone());
        self.state.outbox.push(Op {
            k: key.into(),
            h: record.h.clone(),
            v: value,
        });
        let mut journal = Vec::new();
        net.lose_ack.set(failure == 1);
        let result = flush(
            &mut self.state,
            net,
            SCOPE,
            self.device,
            &|| now,
            &mut ScopeOptions {
                persist: Some(Box::new(|logs| {
                    journal = serde_json::to_vec(logs).unwrap();
                    if failure == 0 {
                        Err(TransportError::Cancelled)
                    } else {
                        Ok(())
                    }
                })),
                ..Default::default()
            },
        );
        if let Some((saved, last)) = checkpoint {
            assert_eq!(result, Err(TransportError::Cancelled));
            self.state = ScopeState::from_value(&saved).unwrap();
            self.clock = clock_for(self.device, self.wall.clone(), Some(&last));
            let logs: Vec<LogFile> = serde_json::from_slice(&journal).unwrap();
            let written = self.state.written_seq();
            restore_journal(&mut self.state, &logs, &mut self.clock, written);
            flush(
                &mut self.state,
                net,
                SCOPE,
                self.device,
                &|| now,
                &mut ScopeOptions::default(),
            )
            .unwrap();
            assert_eq!(self.state.records[key], record);
        } else {
            result.unwrap();
        }
        record
    }

    fn receive(&mut self, net: &Network, packets: Vec<usize>) {
        *net.delivery.borrow_mut() = Some(packets);
        let deleted: Vec<_> = self
            .state
            .records
            .iter()
            .filter(|(_, r)| r.v.is_null())
            .map(|(k, r)| (k.clone(), r.h.clone()))
            .collect();
        pull(
            &mut self.state,
            net,
            SCOPE,
            &mut self.clock,
            self.wall.load(Ordering::Relaxed),
            &ScopeOptions::default(),
        )
        .unwrap();
        for (key, h) in deleted {
            let record = &self.state.records[&key];
            assert!(
                record.h > h || (record.h == h && record.v.is_null()),
                "stale resurrection on {} of {key}",
                self.device
            );
        }
        verify_groups(&self.state);
    }
}

fn verify_groups(state: &ScopeState) {
    let groups: IndexMap<_, _> = state
        .visible("otab:g:")
        .into_iter()
        .map(|(k, v)| (k["otab:g:".len()..].to_owned(), v))
        .collect();
    let tabs = state.visible("otab:t:");
    let targets = tabs
        .values()
        .filter_map(|v| v["g"].as_str())
        .chain(groups.keys().map(String::as_str));
    let mut parents = BTreeMap::new();
    for target in targets {
        let chain = group_chain(&groups, Some(target), |v| v["p"].as_str(), 32);
        assert_eq!(
            chain.last().map(String::as_str),
            groups.contains_key(target).then_some(target)
        );
        let mut seen = std::collections::HashSet::new();
        let mut parent = None;
        for key in &chain {
            assert!(seen.insert(key) && groups.contains_key(key));
            if let Some(previous) = parents.insert(key.clone(), parent.clone()) {
                assert_eq!(previous, parent, "inconsistent parent for {key}");
            }
            if let Some(expected) = parent {
                assert_eq!(groups[key]["p"], expected);
            }
            parent = Some(key.clone());
        }
    }
}

#[test]
fn five_devices_converge_after_ten_thousand_edits() {
    let mut rng = Random(SEED);
    let net = Network::default();
    let mut replicas = DEVICES.map(Replica::new);
    let mut oracle = BTreeMap::<String, SyncRecord>::new();
    let mut senders = Vec::new();
    let mut faults = [0usize; 5];
    let mut counts = [0usize; 5];
    let mut start = 0;
    for step in 0..EDITS {
        let writer = rng.pick(5);
        let replica = &mut replicas[writer];
        let skew = rng.pick(1_000_000) as i64 - 500_000;
        replica
            .wall
            .store(NOW + step as i64 + skew, Ordering::Relaxed);
        let (key, value) = rng.edit(step);
        let failure = rng.pick(50);
        if failure < 2 {
            faults[failure] += 1;
        }
        let record = replica.publish(&net, &key, value, failure);
        counts[writer] += 1;
        assert_eq!(record.o.1, counts[writer] as u64);
        if oracle.get(&key).is_none_or(|old| record.h > old.h) {
            oracle.insert(key, record);
        }
        if step % 500 == 499 {
            let mut options = ScopeOptions {
                prune_grace: i64::MAX,
                ..Default::default()
            };
            assert!(
                compact(
                    &mut replica.state,
                    &net,
                    SCOPE,
                    replica.device,
                    NOW,
                    &mut options,
                    true
                )
                .unwrap()
            );
        }
        senders.resize(net.files.borrow().len(), writer);
        if step % 50 != 49 {
            continue;
        }
        let blocked = (step / 250) % 5;
        for (reader, receiver) in replicas.iter_mut().enumerate() {
            let mut packets = Vec::new();
            for (i, &sender) in senders.iter().enumerate().skip(start) {
                if reader == sender {
                    continue;
                }
                if sender == blocked && reader == (blocked + 1) % 5 {
                    faults[2] += 1;
                } else if rng.pick(5) == 0 {
                    faults[3] += 1;
                } else {
                    packets.push(i);
                    if rng.pick(7) == 0 {
                        packets.push(i);
                        faults[4] += 1;
                    }
                }
            }
            rng.shuffle(&mut packets);
            receiver.receive(&net, packets);
        }
        start = senders.len();
    }
    assert!(faults.iter().all(|count| *count > 0));
    let vv: BTreeMap<_, _> = DEVICES.into_iter().zip(counts).collect();
    let deleted: Vec<_> = oracle
        .iter()
        .filter(|(_, r)| r.v.is_null())
        .map(|(k, _)| k)
        .collect();
    assert!(!deleted.is_empty());
    let expected = canonical(&json!([oracle, vv, {}]));
    for replica in &mut replicas {
        let mut all: Vec<_> = (0..senders.len()).collect();
        for _ in 0..2 {
            rng.shuffle(&mut all);
            for batch in all.chunks(200) {
                replica.receive(&net, batch.to_vec());
            }
            let state = &replica.state;
            assert!(state.journal.is_none() && state.outbox.is_empty());
            assert!(deleted.iter().all(|k| state.records[*k].v.is_null()));
            let actual = canonical(&json!([state.records, state.vv, state.extra]));
            assert_eq!(actual, expected, "seed={SEED} device={}", replica.device);
        }
    }
    println!(
        "seed {SEED:#x}, {EDITS} edits {counts:?}, crashes before/after write, blocked, dropped, duplicated {faults:?}, {} final tombstones",
        deleted.len()
    );
}
