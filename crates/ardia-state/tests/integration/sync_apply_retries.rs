use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use ardia_state::sync_engine::apply_batches::{
    ApplyBatch, Launch, Overrides, batches_from_rest, compact_earlier_applying, failed_targets,
    finish_batch, is_apply_batch, recover_batches, rest_with_applying, start_applying,
    valid_batches,
};
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, CycleResult, ExtractContext, Extraction, Listing, ScopeOptions,
    ScopeState, SyncRecord, SyncScopeArgs, Transport, TransportError, sync_scope,
};
use ardia_state::sync_engine::{Clock, IndexMap, IndexSet, canonical};
use serde_json::{Value, json};

const LAUNCH: &str = "this-launch";
const KEYS: usize = 20;
const CYCLE_MS: i64 = 30_000;
const H: i64 = 3_600_000;
const M: i64 = 60_000;

struct Empty;

impl Transport for Empty {
    fn write(&self, _scope: &str, _payload: &str) -> Result<String, TransportError> {
        Ok("zzzzzzzzzzzzzzzzzzzzzzzzzz".into())
    }
    fn read(&self, _scope: &str, _known: &[String]) -> Result<Listing, TransportError> {
        Ok(Listing::default())
    }
    fn remove(&self, _scope: &str, _ids: &[String]) -> Result<(), TransportError> {
        Ok(())
    }
}

fn now() -> i64 {
    1_795_000_000_000
}

fn later() -> f64 {
    1_000_000.0
}

fn key(i: usize) -> String {
    format!("kv:{i:02}")
}

fn val(i: usize, v: &str) -> Value {
    json!({ "n": i, "v": v })
}

fn sorted(mut items: Vec<String>) -> Vec<String> {
    items.sort();
    items
}

fn remote_changes_waiting() -> (ScopeState, IndexMap<String, Value>) {
    let mut state = ScopeState {
        joined: true,
        ..ScopeState::default()
    };
    let mut local = IndexMap::new();
    for i in 0..KEYS {
        let k = key(i);
        state.put_record(
            &k,
            SyncRecord {
                h: "0mwwsalis.0000.REMOTE".into(),
                v: val(i, "new"),
                o: ("REMOTE".into(), 1),
            },
        );
        state.put_base(&k, canonical(&val(i, "old")));
        local.insert(k, val(i, "old"));
    }
    state.unapplied = (0..KEYS).map(key).collect();
    (state, local)
}

#[derive(Default)]
struct Probe {
    local: IndexMap<String, Value>,
    tries: usize,
    written_ahead: usize,
    accepts: bool,
    waits: bool,
    wait_checks: usize,
    saw_joined: Vec<bool>,
    applied_keys: Vec<String>,
    defer_key: Option<String>,
    apply_to_local: bool,
}

struct MockAdapter(Rc<RefCell<Probe>>);

impl Adapter for MockAdapter {
    fn prefix(&self) -> &str {
        "kv:"
    }

    fn extract(&mut self, _cx: &ExtractContext) -> Option<Extraction> {
        Some(Extraction::of(self.0.borrow().local.clone()))
    }

    fn apply_waits(&self) -> bool {
        let mut p = self.0.borrow_mut();
        p.wait_checks += 1;
        p.waits
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        let mut p = self.0.borrow_mut();
        p.tries += 1;
        if !p.accepts {
            return false;
        }
        p.saw_joined.push(records.joined);
        p.applied_keys.extend(changed.iter().cloned());
        let deferred = p.defer_key.clone();
        if let Some(k) = deferred.as_deref()
            && (!p.apply_to_local || changed.contains(k))
        {
            records.defer(k);
        }
        if p.apply_to_local {
            for k in changed {
                if deferred.as_deref() != Some(k.as_str())
                    && let Some(value) = visible.get(k)
                {
                    p.local.insert(k.clone(), value.clone());
                }
            }
        }
        true
    }
}

struct Harness {
    state: ScopeState,
    probe: Rc<RefCell<Probe>>,
    clock: Clock,
    at: i64,
    persist: Option<bool>,
}

impl Harness {
    fn new(head: Option<&str>) -> Self {
        let (state, local) = remote_changes_waiting();
        Self {
            state,
            probe: Rc::new(RefCell::new(Probe {
                local,
                ..Probe::default()
            })),
            clock: Clock::with_now("ME", head, now),
            at: now(),
            persist: Some(true),
        }
    }

    fn config(&mut self, f: impl FnOnce(&mut Probe)) {
        f(&mut self.probe.borrow_mut());
    }

    fn try_run(
        &mut self,
        step_ms: i64,
        before_apply: Option<Box<dyn FnMut()>>,
    ) -> Result<CycleResult, TransportError> {
        self.at += step_ms;
        let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(MockAdapter(self.probe.clone()))];
        let probe = self.probe.clone();
        let persist_applying = self.persist.map(|ok| {
            Box::new(move |_: &ApplyBatch| {
                probe.borrow_mut().written_ahead += 1;
                if ok {
                    Ok(())
                } else {
                    Err(TransportError::Failed("the disk is full".into()))
                }
            }) as Box<dyn FnMut(&ApplyBatch) -> Result<(), TransportError>>
        });
        let at = self.at;
        let scope_now = move || at;
        sync_scope(SyncScopeArgs {
            scope: "app",
            state: &mut self.state,
            transport: &Empty,
            adapters: &mut adapters,
            clock: &mut self.clock,
            device: "ME",
            now: &scope_now,
            options: ScopeOptions {
                persist_applying,
                before_apply,
                launch: LAUNCH.to_owned(),
                monotonic: later,
                ..ScopeOptions::default()
            },
        })
    }

    fn run(&mut self) -> CycleResult {
        self.try_run(0, None).unwrap()
    }
}

fn held_steps(state: &ScopeState) -> usize {
    state.applying.iter().flatten().map(|b| b.k.len()).sum()
}

fn map_batches<T>(state: &ScopeState, f: impl Fn(&ApplyBatch) -> T) -> Vec<T> {
    state.applying.iter().flatten().map(f).collect()
}

fn batch_summary(state: &ScopeState) -> Vec<(i64, Vec<String>, i64)> {
    map_batches(state, |b| (b.id, b.k.keys().cloned().collect(), b.at))
}

fn run_start(state: &mut ScopeState, at: i64, monotonic: f64) {
    start_applying(
        state,
        at,
        Launch {
            id: LAUNCH,
            monotonic,
            native_save_ms: 30_000.0,
        },
    );
}

fn reload_batches(state: &ScopeState, prev: Option<&Vec<ApplyBatch>>) -> Option<Vec<ApplyBatch>> {
    let mut rest = serde_json::Map::new();
    rest_with_applying(state, &mut rest);
    batches_from_rest(&rest, prev)
}

fn set_batches(state: &mut ScopeState, items: Vec<Value>) {
    state.applying = Some(valid_batches(Some(&Value::Array(items))));
}

fn state_with(items: Vec<Value>) -> ScopeState {
    let (mut state, _) = remote_changes_waiting();
    set_batches(&mut state, items);
    state
}

fn batch(id: i64, p: &str, l: &str, at: i64, keys: &[usize], to: &str, flags: &str) -> Value {
    let k: serde_json::Map<String, Value> = keys
        .iter()
        .map(|&i| {
            (
                format!("{p}{i:02}"),
                json!([canonical(&val(i, "old")), canonical(&val(i, to))]),
            )
        })
        .collect();
    let mut obj = json!({ "id": id, "p": p, "l": l, "at": at, "k": k });
    for (ch, field) in [('f', "f"), ('o', "ok")] {
        if flags.contains(ch) {
            obj["done"] = json!(1.0);
            obj[field] = json!(1);
        }
    }
    if flags.contains('r') {
        obj["r"] = json!(1);
    }
    obj
}

fn failed_batch(id: i64, launch: &str, keys: &[usize], to: &str) -> Value {
    batch(id, "kv:", launch, id, keys, to, "f")
}

fn one_key(id: i64, from: &str, to: &str, ok: bool) -> Value {
    let mut obj = json!({
        "id": id, "p": "kv:", "l": LAUNCH, "at": id,
        "k": { key(0): [canonical(&val(0, from)), canonical(&val(0, to))] },
    });
    if ok {
        obj["done"] = json!(later());
        obj["ok"] = json!(1);
    }
    obj
}

fn check_start_step(
    name: &str,
    t: i64,
    batches: Vec<Value>,
    keep_first: &[i64],
    reload: bool,
    later_step: Option<(i64, &[i64])>,
) {
    let mut state = state_with(batches);
    let initial = batch_summary(&state);
    let select = |ids: &[i64]| -> Vec<_> {
        ids.iter()
            .map(|&id| initial.iter().find(|r| r.0 == id).unwrap().clone())
            .collect()
    };
    let before = state.applying.clone();
    run_start(&mut state, t, later());
    assert_eq!(batch_summary(&state), select(keep_first), "{name}");
    if reload {
        let reloaded = reload_batches(&state, before.as_ref());
        assert_eq!(reloaded, state.applying, "{name} reload");
        state.applying = reloaded;
    }
    if let Some((delta, keep_later)) = later_step {
        run_start(&mut state, t + delta, later());
        assert_eq!(batch_summary(&state), select(keep_later), "{name} later");
    }
}

fn check_start(name: &str, t: i64, batches: Vec<Value>, keep: &[i64]) {
    check_start_step(name, t, batches, keep, false, None);
}

fn check_start_keys(name: &str, t: i64, batches: Vec<Value>, keep: &[(i64, &[usize], i64)]) {
    let mut state = state_with(batches);
    let prefix_of: std::collections::HashMap<i64, String> =
        map_batches(&state, |b| (b.id, b.p.clone()))
            .into_iter()
            .collect();
    let before = state.applying.clone();
    run_start(&mut state, t, later());
    let wanted: Vec<(i64, Vec<String>, i64)> = keep
        .iter()
        .map(|&(id, ks, at)| {
            (
                id,
                ks.iter()
                    .map(|&i| format!("{}{i:02}", prefix_of[&id]))
                    .collect(),
                at,
            )
        })
        .collect();
    assert_eq!(batch_summary(&state), wanted, "{name}");
    assert_eq!(
        reload_batches(&state, before.as_ref()),
        state.applying,
        "{name} reload"
    );
}

#[test]
fn refusing_repeated_and_failed_write_ahead_batches_stay_bounded() {
    let mut h = Harness::new(None);
    for _ in 0..50 {
        h.run();
        assert!(held_steps(&h.state) <= 2 * KEYS);
    }
    assert_eq!(
        (h.probe.borrow().written_ahead, h.state.unapplied.len()),
        (1, KEYS)
    );

    let mut h = Harness::new(None);
    let all: Vec<usize> = (0..KEYS).collect();
    let repeated = (0..300)
        .map(|n| failed_batch(now() - 1_000 + n, "an-earlier-launch", &all, "new"))
        .collect();
    set_batches(&mut h.state, repeated);
    h.run();
    assert!(held_steps(&h.state) <= 2 * KEYS);

    let mut h = Harness::new(None);
    h.persist = Some(false);
    let half: Vec<usize> = (0..KEYS / 2).collect();
    set_batches(
        &mut h.state,
        vec![failed_batch(now() - 1_000, LAUNCH, &half, "new")],
    );
    assert!(h.try_run(0, None).is_err());
    assert_eq!(
        (h.probe.borrow().written_ahead, held_steps(&h.state)),
        (1, KEYS / 2)
    );
    assert_eq!(map_batches(&h.state, |b| b.id), vec![now() - 1_000]);
    assert_eq!(
        sorted(h.state.unapplied),
        sorted((0..KEYS).map(key).collect())
    );
}

#[test]
fn waiting_adapter_skips_apply_and_preserves_joining_mode() {
    let mut h = Harness::new(None);
    h.config(|p| p.waits = true);
    for _ in 0..240 {
        h.try_run(CYCLE_MS, None).unwrap();
    }
    assert_eq!(
        (h.probe.borrow().tries, h.probe.borrow().written_ahead),
        (0, 0)
    );
    assert_eq!((held_steps(&h.state), h.state.unapplied.len()), (0, KEYS));
    h.config(|p| {
        p.waits = false;
        p.accepts = true;
    });
    h.try_run(CYCLE_MS, None).unwrap();
    assert_eq!((h.probe.borrow().tries, held_steps(&h.state)), (1, KEYS));
    assert!(h.state.unapplied.is_empty());

    let mut h = Harness::new(None);
    h.state.joined = false;
    h.persist = None;
    h.config(|p| {
        p.waits = true;
        p.accepts = true;
    });
    let apply_as = |s: &ScopeState| s.apply_as.as_ref().and_then(|m| m.get("kv:")).cloned();
    assert_eq!(h.run().applies_waited, 1);
    assert!(h.state.joined && apply_as(&h.state).as_deref() == Some("joining"));
    h.config(|p| p.waits = false);
    assert_eq!(h.run().applies_waited, 0);
    assert_eq!(h.probe.borrow().saw_joined, vec![false]);
    assert_eq!(apply_as(&h.state).as_deref(), Some("joined"));
    h.config(|p| {
        p.wait_checks = 0;
        p.waits = true;
    });
    assert_eq!(
        (h.run().applies_waited, h.probe.borrow().wait_checks),
        (0, 0)
    );
}

#[test]
fn a_held_batch_that_finally_applies_clears_its_failed_flag_in_memory_and_across_reload() {
    let mut h = Harness::new(None);
    for _ in 0..3 {
        h.try_run(CYCLE_MS, None).unwrap();
    }
    assert_eq!(h.probe.borrow().written_ahead, 1);
    let after_fail = reload_batches(&h.state, h.state.applying.as_ref()).unwrap();
    assert_eq!(after_fail.len(), 1);
    assert!(after_fail[0].f.is_some() && after_fail[0].ok.is_none());

    h.config(|p| p.accepts = true);
    h.try_run(CYCLE_MS, None).unwrap();
    assert!(h.state.unapplied.is_empty());
    assert_eq!(
        map_batches(&h.state, |b| (b.ok.is_some(), b.f.is_some())),
        vec![(true, false)]
    );
    let reloaded = reload_batches(&h.state, Some(&after_fail)).unwrap();
    assert_eq!(reloaded.len(), 1);
    assert!(reloaded[0].ok.is_some() && reloaded[0].f.is_none());
}

#[test]
fn finish_held_keeps_a_held_batch_failed_when_a_key_is_deferred_or_superseded() {
    let mut h = Harness::new(None);
    h.run();
    h.config(|p| {
        p.accepts = true;
        p.defer_key = Some(key(0));
    });
    h.run();
    assert_eq!(
        map_batches(&h.state, |b| (b.ok.is_some(), b.f.is_some())),
        vec![(false, true)]
    );

    let mut h2 = Harness::new(None);
    h2.run();
    let first_id = h2.state.applying.as_ref().unwrap()[0].id;
    h2.state.put_record(
        &key(0),
        SyncRecord {
            h: "0mwwsalit.0000.REMOTE".into(),
            v: val(0, "newer"),
            o: ("REMOTE".into(), 2),
        },
    );
    h2.config(|p| p.accepts = true);
    h2.run();
    let first = h2
        .state
        .applying
        .iter()
        .flatten()
        .find(|b| b.id == first_id)
        .unwrap();
    assert!(first.ok.is_none() && first.f.is_some());
}

#[test]
fn a_held_only_retry_refreshes_and_publishes_a_concurrent_local_edit_before_apply() {
    let mut h = Harness::new(Some("0mwwsalis.0000.REMOTE"));
    let refreshed = Rc::new(RefCell::new(0usize));
    let step = |h: &mut Harness, mutate: bool| {
        let ref_count = refreshed.clone();
        let probe = h.probe.clone();
        h.try_run(
            0,
            Some(Box::new(move || {
                *ref_count.borrow_mut() += 1;
                if mutate {
                    probe
                        .borrow_mut()
                        .local
                        .insert(key(0), val(0, "local-edit"));
                }
            })),
        )
        .unwrap();
    };
    step(&mut h, false);
    assert_eq!(h.probe.borrow().written_ahead, 1);
    h.config(|p| p.accepts = true);
    step(&mut h, true);
    assert_eq!(
        (h.probe.borrow().written_ahead, *refreshed.borrow()),
        (1, 1)
    );
    assert_eq!(
        sorted(h.probe.borrow().applied_keys.clone()),
        sorted((1..KEYS).map(key).collect())
    );
    assert_eq!(
        h.state.records.get(&key(0)).map(|r| &r.v),
        Some(&val(0, "local-edit"))
    );
}

#[test]
fn held_steps_do_not_reuse_a_failed_batch_across_intervening_succeeded_writes() {
    let mut h = Harness::new(None);
    set_batches(
        &mut h.state,
        vec![
            failed_batch(10, LAUNCH, &[0, 1], "new"),
            one_key(11, "old", "mid", true),
        ],
    );
    h.run();
    assert_eq!(h.probe.borrow().written_ahead, 1);
    let newest = h
        .state
        .applying
        .iter()
        .flatten()
        .max_by_key(|b| b.id)
        .unwrap();
    assert!(newest.k.contains_key(&key(0)) && !newest.k.contains_key(&key(1)));
}

#[test]
fn start_applying_compaction_dedupe_and_retention_cases() {
    let t = now();
    let t200 = 200 * H;
    let b = |id, at, ks, fl| batch(id, "kv:", "earlier", at, ks, "new", fl);
    let bp = |id, p, at, ks, fl| batch(id, p, "earlier", at, ks, "new", fl);

    check_start_keys(
        "repeats with a later deadline than their first step stay",
        t,
        vec![
            failed_batch(10, "an-earlier-launch", &[0, 1, 2], "new"),
            failed_batch(11, "an-earlier-launch", &[0, 1, 2], "new"),
            failed_batch(12, "an-earlier-launch", &[1], "old"),
            failed_batch(13, "an-earlier-launch", &[0, 1, 2, 3], "new"),
            failed_batch(14, LAUNCH, &[0, 1], "new"),
        ],
        &[
            (11, &[0, 1, 2], 11),
            (12, &[1], 12),
            (13, &[0, 1, 2, 3], 13),
            (14, &[0, 1], 14),
        ],
    );
    check_start(
        "recent recovered kept when 48h expires",
        t,
        vec![b(1, t - 48 * H, &[0, 1], "rf"), b(2, t - H, &[0, 1], "rf")],
        &[2],
    );
    check_start(
        "adjacent unrecovered duplicates keep newer timestamp",
        t,
        vec![b(1, t - 48 * H, &[0], "f"), b(2, t - H, &[0], "f")],
        &[2],
    );
    check_start_keys(
        "interleaved unrecovered repeat of an unchanged step moves its deadline to the first step",
        t,
        vec![
            b(1, t - 2 * H, &[0], "f"),
            b(2, t - H, &[1], "f"),
            b(3, t - H + 1_000, &[0], "f"),
        ],
        &[(1, &[0], t - H + 1_000), (2, &[1], t - H)],
    );
    check_start_keys(
        "unrecovered repeats after an intervening batch drop to the first step and keep the latest deadline",
        t,
        vec![
            b(1, t - 20 * H, &[0], "f"),
            b(2, t - 19 * H, &[1], "f"),
            b(3, t - H, &[0], "f"),
            b(4, t - H + 1_000, &[0], "f"),
        ],
        &[(1, &[0], t - H + 1_000), (2, &[1], t - 19 * H)],
    );
    check_start_keys(
        "overlapping unrecovered batches keep each key's latest deadline",
        t,
        vec![b(1, t - 23 * H, &[0, 1], "f"), b(2, t - H, &[0, 2], "f")],
        &[(1, &[0, 1], t - 23 * H), (2, &[0, 2], t - H)],
    );
    check_start_step(
        "newer recovered keeps full 24h window",
        t,
        vec![b(1, t - 23 * H, &[0, 1], "rf"), b(2, t - H, &[0, 1], "rf")],
        &[2],
        false,
        Some((2 * H, &[2])),
    );
    check_start_step(
        "interleaved-prefix 23h and 22h recovered survive reload and 90m",
        t,
        vec![
            b(1, t - 23 * H, &[0], "rf"),
            bp(2, "tab:", t - 22 * H - 10 * M, &[1], "rf"),
            b(3, t - 22 * H, &[0], "rf"),
        ],
        &[2, 3],
        true,
        Some((90 * M, &[2, 3])),
    );
    check_start_step(
        "strict subset ok batch keeps own deadline then expires",
        t,
        vec![
            b(1, t - 23 * H, &[0, 1], "ro"),
            b(2, t - H, &[0, 1, 2], "ro"),
        ],
        &[1, 2],
        false,
        Some((2 * H, &[2])),
    );
    check_start_step(
        "unrelated recovered step deadline not extended while repeats collapse",
        t200,
        vec![
            b(1, t200 - 23 * H, &[0, 1], "rf"),
            b(2, t200 - H, &[0], "rf"),
            bp(3, "tab:", t200 - 45 * M, &[2], "rf"),
            b(4, t200 - 30 * M, &[0], "rf"),
        ],
        &[1, 3, 4],
        false,
        Some((2 * H, &[3, 4])),
    );
    check_start_step(
        "recovered repeat not reordered across same-prefix batch",
        t200,
        vec![
            b(1, t200 - 23 * H, &[0], "rf"),
            b(2, t200 - 20 * H, &[1], "rf"),
            b(3, t200 - H, &[0], "rf"),
        ],
        &[1, 2, 3],
        false,
        Some((2 * H, &[2, 3])),
    );
}

#[test]
fn failed_targets_clears_superseded_keys_and_stays_cleared_after_expiry() {
    let failed = failed_batch(10, LAUNCH, &[0, 1], "new");
    let pending = state_with(vec![failed.clone(), one_key(11, "old", "c", false)]);
    assert!(
        failed_targets(&pending, "kv:", LAUNCH)
            .unwrap()
            .contains_key(&key(0))
    );

    let ok_later = state_with(vec![failed.clone(), one_key(12, "new", "b", true)]);
    let targets = failed_targets(&ok_later, "kv:", LAUNCH).unwrap();
    assert!(!targets.contains_key(&key(0)) && targets.contains_key(&key(1)));

    let mut expired = state_with(vec![failed, one_key(11, "old", "c", false)]);
    expired.unapplied = vec![key(1)];
    finish_batch(&mut expired, Some(11), true, 1_000.0);
    run_start(&mut expired, 20_000, 100_000.0);
    assert_eq!(map_batches(&expired, |b| b.id), vec![10]);
    assert!(expired.applying.as_ref().unwrap()[0].ok.is_none());
    let targets = failed_targets(&expired, "kv:", LAUNCH).unwrap();
    assert!(targets.contains_key(&key(1)) && !targets.contains_key(&key(0)));
}

#[test]
fn batch_id_validation_round_trip_and_i64_max_overflow() {
    let big_id: i64 = (1i64 << 53) + 1;
    let state = state_with(vec![failed_batch(big_id, LAUNCH, &[0], "new")]);
    let before = state.applying.as_ref().unwrap();
    assert_eq!(before[0].id, big_id);
    assert_eq!(reload_batches(&state, Some(before)).unwrap()[0].id, big_id);

    let mut h = Harness::new(None);
    set_batches(
        &mut h.state,
        vec![failed_batch(i64::MAX, LAUNCH, &[0], "new")],
    );
    assert!(h.try_run(0, None).is_err());

    let valid = failed_batch(10, LAUNCH, &[0], "new");
    assert!(is_apply_batch(&valid));
    for (field, bad) in [
        ("id", json!(10.5)),
        ("at", json!(10.5)),
        ("id", json!(1e30)),
    ] {
        let mut invalid = valid.clone();
        invalid[field] = bad;
        assert!(!is_apply_batch(&invalid));
    }
}

#[test]
fn deferred_keys_reuse_their_batch_and_do_not_suppress_already_applied_keys() {
    let mut h = Harness::new(None);
    h.config(|p| {
        p.accepts = true;
        p.defer_key = Some(key(0));
    });
    for _ in 0..10 {
        h.run();
    }
    assert_eq!(h.probe.borrow().written_ahead, 1);
    assert_eq!(h.state.unapplied, vec![key(0)]);

    let mut h = Harness::new(Some("0mwwsalis.0000.REMOTE"));
    h.config(|p| {
        p.accepts = true;
        p.apply_to_local = true;
        p.defer_key = Some(key(1));
    });
    h.run();
    assert_eq!(h.state.unapplied, vec![key(1)]);
    let targets = failed_targets(&h.state, "kv:", LAUNCH).unwrap();
    assert!(targets.contains_key(&key(1)) && !targets.contains_key(&key(0)));

    for edit in [val(0, "c"), val(0, "new")] {
        h.config(|p| {
            p.local.insert(key(0), edit.clone());
        });
        h.run();
        assert_eq!(h.state.records.get(&key(0)).map(|r| &r.v), Some(&edit));
    }

    h.config(|p| p.defer_key = None);
    h.run();
    assert!(h.state.unapplied.is_empty());
    assert!(failed_targets(&h.state, "kv:", LAUNCH).is_none());
    assert_eq!(h.probe.borrow().written_ahead, 1);
}

#[test]
fn compact_earlier_applying_expires_old_recovered_batches_before_deduping() {
    let t = 200 * H;
    let mut state = state_with(vec![
        batch(1, "kv:", "earlier", t - 25 * H, &[0], "new", "rf"),
        batch(2, "kv:", "earlier", t - 2 * H, &[1], "new", "rf"),
        batch(3, "kv:", "earlier", t - H, &[0], "new", "rf"),
        batch(4, "kv:", "earlier", t - 48 * H, &[2], "new", "f"),
    ]);
    assert_eq!(compact_earlier_applying(&mut state, t), 0);
    assert_eq!(
        map_batches(&state, |b| (b.id, b.at)),
        vec![(2, t - 2 * H), (3, t - H), (4, t - 48 * H)]
    );
}

fn growing_failed_batches(count: usize, first_keys: usize) -> Vec<Value> {
    (0..count)
        .map(|n| {
            let keys: Vec<usize> = (0..first_keys + n).collect();
            failed_batch(now() - 10_000 + n as i64, "an-earlier-launch", &keys, "new")
        })
        .collect()
}

#[test]
fn earlier_launch_batches_repeating_a_growing_failing_set_keep_one_step_per_key_change() {
    let mut state = state_with(growing_failed_batches(60, 5));
    let bloated = held_steps(&state);
    run_start(&mut state, now(), later());
    assert_eq!(bloated, (5..65).sum::<usize>());
    assert_eq!(held_steps(&state), 64);
    assert_eq!(
        map_batches(&state, |b| b.k.len()),
        std::iter::once(5)
            .chain(std::iter::repeat_n(1, 59))
            .collect::<Vec<_>>()
    );

    let mut migrated = state_with(growing_failed_batches(60, 5));
    assert_eq!(
        compact_earlier_applying(&mut migrated, now()),
        (bloated - 64) as u64
    );
    assert_eq!(batch_summary(&migrated), batch_summary(&state));
    assert!(
        map_batches(&migrated, |b| b.cut.is_none())
            .into_iter()
            .all(|none| none)
    );
    let before = state_with(growing_failed_batches(60, 5)).applying;
    assert_eq!(reload_batches(&state, before.as_ref()), state.applying);
}

#[test]
fn earlier_launch_per_key_compaction_keeps_changed_steps_and_flags_apart() {
    let t = now();
    let b = |id, ks: &[usize], to, fl| batch(id, "kv:", "earlier", t - 10 * H + id, ks, to, fl);
    let mut state = state_with(vec![
        b(1, &[0, 1], "new", "f"),
        b(2, &[0, 1, 2], "other", "f"),
        b(3, &[0, 1, 2], "other", "o"),
        b(4, &[0, 1, 2, 3], "other", "f"),
        b(5, &[0, 1, 2, 3], "new", "f"),
    ]);
    run_start(&mut state, t, later());
    let keys = |ks: &[usize]| ks.iter().map(|&i| key(i)).collect::<Vec<_>>();
    assert_eq!(
        map_batches(&state, |b| (b.id, b.k.keys().cloned().collect::<Vec<_>>())),
        vec![
            (1, keys(&[0, 1])),
            (2, keys(&[0, 1, 2])),
            (3, keys(&[0, 1, 2])),
            (4, keys(&[0, 1, 2, 3])),
            (5, keys(&[0, 1, 2, 3])),
        ]
    );
    let mut repeated = state_with(vec![
        b(1, &[0, 1], "new", "f"),
        b(2, &[0, 1, 2], "other", "f"),
        b(3, &[0, 1, 2, 3], "other", "f"),
        b(4, &[1], "new", "rf"),
        b(5, &[1], "new", "f"),
    ]);
    run_start(&mut repeated, t, later());
    assert_eq!(
        map_batches(&repeated, |b| (
            b.id,
            b.k.keys().cloned().collect::<Vec<_>>()
        )),
        vec![
            (1, keys(&[0, 1])),
            (2, keys(&[0, 1, 2])),
            (3, keys(&[3])),
            (4, keys(&[1])),
            (5, keys(&[1])),
        ]
    );
}

#[test]
fn a_repeated_unrecovered_key_outlives_its_first_batch_after_recovery() {
    let t = 200 * H;
    let b = |id, at, ks: &[usize]| batch(id, "kv:", "earlier", at, ks, "new", "f");
    let mut state = state_with(vec![b(1, t - 23 * H, &[0]), b(2, t - H, &[0, 2])]);
    run_start(&mut state, t, later());
    assert_eq!(
        batch_summary(&state),
        vec![(1, vec![key(0)], t - H), (2, vec![key(2)], t - H)]
    );
    for batch in state.applying.iter_mut().flatten() {
        batch.r = Some(1);
    }
    run_start(&mut state, t + 2 * H, later());
    assert_eq!(
        map_batches(&state, |b| (b.id, b.k.keys().cloned().collect::<Vec<_>>())),
        vec![(1, vec![key(0)]), (2, vec![key(2)])]
    );
    run_start(&mut state, t + 23 * H, later());
    assert_eq!(state.applying, None);
}

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

const STEPS: [(&str, &str); 3] = [("old", "new"), ("new", "old"), ("old", "mid")];
const HELD: [&str; 3] = ["old", "new", "mid"];

fn random_pile(rng: &mut Lcg, t: i64) -> Vec<Value> {
    let mut last_step: std::collections::HashMap<usize, usize> = Default::default();
    (1..=2 + rng.below(9) as i64)
        .map(|id| {
            let mut k = serde_json::Map::new();
            for i in 0..6 {
                if rng.below(3) == 0 {
                    continue;
                }
                let step = match last_step.get(&i) {
                    Some(&s) if rng.below(4) != 0 => s,
                    _ => rng.below(STEPS.len() as u64) as usize,
                };
                last_step.insert(i, step);
                let (from, to) = STEPS[step];
                k.insert(
                    key(i),
                    json!([canonical(&val(i, from)), canonical(&val(i, to))]),
                );
            }
            let mut obj = json!({
                "id": id, "p": "kv:", "l": "earlier", "at": t - rng.below(23 * 60) as i64 * M,
                "k": k, "f": 1, "done": 1.0,
            });
            if rng.below(3) == 0 {
                obj["ok"] = json!(1);
            }
            if rng.below(5) == 0 {
                obj["r"] = json!(1);
            }
            obj
        })
        .filter(|b| !b["k"].as_object().unwrap().is_empty())
        .collect()
}

fn deadlines(state: &ScopeState) -> std::collections::BTreeMap<String, i64> {
    let mut out = std::collections::BTreeMap::new();
    for b in state.applying.iter().flatten() {
        for k in b.k.keys() {
            let at = out.entry(k.clone()).or_insert(b.at);
            *at = (*at).max(b.at);
        }
    }
    out
}

fn held_extraction(values: IndexMap<String, Value>, ignored: &HashSet<String>) -> Extraction {
    let ignored = ignored.clone();
    Extraction {
        ignore: Some(Box::new(move |k: &str| ignored.contains(k))),
        ..Extraction::of(values)
    }
}

fn recovered(
    mut state: ScopeState,
    held: &IndexMap<String, Value>,
    ignored: &HashSet<String>,
    uses_base: bool,
) -> ScopeState {
    state.unapplied.clear();
    let mut extract_with = |_: &ScopeState, overrides: &Overrides| {
        let mut values = held.clone();
        for (k, json) in overrides {
            if !values.contains_key(k)
                && let Some(json) = json
            {
                values.insert(k.clone(), serde_json::from_str(json).unwrap());
            }
        }
        Some(held_extraction(values, ignored))
    };
    recover_batches(
        &mut state,
        "kv:",
        held_extraction(held.clone(), ignored),
        &mut extract_with,
        uses_base,
        uses_base,
        LAUNCH,
    )
    .unwrap();
    state
}

#[test]
fn per_key_compaction_keeps_every_key_deadline_and_the_recovery_verdict() {
    let t = 200 * H;
    let mut rng = Lcg(7369);
    let mut dropped = 0;
    let mut held_unresolved = 0;
    for round in 0..600 {
        let pile = random_pile(&mut rng, t);
        let held: IndexMap<String, Value> = (0..6)
            .filter_map(|i| {
                let pick = rng.below(HELD.len() as u64 + 1) as usize;
                HELD.get(pick).map(|v| (key(i), val(i, v)))
            })
            .collect();
        let ignored: HashSet<String> = (0..6).filter(|_| rng.below(3) == 0).map(key).collect();
        let uses_base = rng.below(2) == 0;
        let whole = state_with(pile.clone());
        let mut compacted = state_with(pile);
        dropped += compact_earlier_applying(&mut compacted, t);
        assert_eq!(
            deadlines(&compacted),
            deadlines(&whole),
            "round {round} deadlines"
        );
        let once = compacted.applying.clone();
        compact_earlier_applying(&mut compacted, t);
        assert_eq!(compacted.applying, once, "round {round} idempotent");

        let judged = recovered(whole, &held, &ignored, uses_base);
        let judged_compacted = recovered(compacted, &held, &ignored, uses_base);
        assert_eq!(judged_compacted.base, judged.base, "round {round} base");
        assert_eq!(
            judged_compacted.unapplied, judged.unapplied,
            "round {round} queued"
        );
        let unresolved = deadlines(&judged);
        held_unresolved += usize::from(!unresolved.is_empty());
        assert_eq!(
            deadlines(&judged_compacted),
            unresolved,
            "round {round} unresolved deadlines"
        );
    }
    assert!(
        held_unresolved > 200,
        "only {held_unresolved} rounds kept unresolved keys"
    );
    assert!(
        dropped > 600,
        "only {dropped} repeated steps were compacted"
    );
}
