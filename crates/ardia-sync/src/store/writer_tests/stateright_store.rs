#[path = "../../../../ardia-state/tests/common/model.rs"]
mod bounded;

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use ardia_state::sync_engine::{Op, format_hlc};
use stateright::{Checker, Model, Property};

use super::*;
use crate::store::harness::recording::Image;
use crate::store::invariants::{after_commit, bounded_applying};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Restart,
    Locked,
    Ready,
    Deferred,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Open,
    Unlock,
    Install,
    Setup,
    Reset,
    Delta,
    Journal,
    Compact,
    Stop,
    Replace,
    Defer,
    Retry,
}

#[derive(Clone)]
struct State {
    disk: Arc<Image>,
    head: Head,
    phase: Phase,
    completed: BTreeSet<String>,
}

impl State {
    fn identity(&self) -> impl Hash + PartialEq + std::fmt::Debug + '_ {
        let h = &self.head;
        let files = self
            .disk
            .files
            .iter()
            .map(|(path, bytes)| {
                let name = path.to_str().unwrap();
                let stable = name
                    .strip_suffix(".tmp")
                    .and_then(|p| p.rsplit_once('.'))
                    .map_or(name, |(p, _)| p);
                (stable, bytes.len())
            })
            .collect::<Vec<_>>();
        let body = serde_json::to_vec(&(&h.doc, &h.scopes, &h.sgens, &h.effects)).unwrap();
        (
            self.phase,
            h.id,
            &h.setup,
            &h.device,
            &h.clock,
            body,
            files,
            &self.disk.dirs,
            &self.completed,
        )
    }

    fn steps(&self) -> Vec<Step> {
        match self.phase {
            Phase::Restart => return vec![Step::Open],
            Phase::Locked if !self.head.effects.is_empty() => {
                return vec![Step::Unlock, Step::Retry];
            }
            Phase::Locked => return vec![Step::Unlock],
            Phase::Deferred => return vec![Step::Retry],
            Phase::Ready => {}
        }
        let h = &self.head;
        let mut steps = Vec::new();
        if !h.effects.is_empty() {
            steps.extend([Step::Defer, Step::Retry]);
        }
        match h.setup.as_deref() {
            None if h.id.generation == 0 => steps.push(Step::Install),
            None if h.id.generation == 1 => steps.push(Step::Setup),
            None => steps.push(Step::Replace),
            Some("su-1") => {
                steps.push(Step::Stop);
                if h.id.generation == 2 && h.id.n > 0 {
                    steps.push(Step::Compact);
                }
                match h.scopes.get("p:S1") {
                    None => steps.push(Step::Reset),
                    Some(s) if s.records["pin:a"].v == "A" => steps.push(Step::Delta),
                    Some(s) if s.journal.is_none() => steps.push(Step::Journal),
                    _ => {}
                }
            }
            _ => {}
        }
        steps
    }

    fn filesystem(&self) -> Arc<RecordingFs> {
        Arc::new(RecordingFs::from_image(
            data(),
            &self.disk,
            Recorder::default(),
        ))
    }
}

impl Hash for State {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.identity().hash(state);
    }
}

impl PartialEq for State {
    fn eq(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Store")
            .field(&self.phase)
            .field(&self.head.id)
            .field(&self.completed)
            .finish()
    }
}

struct Effects {
    recorder: Recorder,
    completed: Mutex<BTreeSet<String>>,
    defer: bool,
}

impl Outside for Effects {
    fn quitting(&self) -> bool {
        false
    }

    fn run(&self, effect: &Effect, _: bool) -> EffectOutcome {
        let name = serde_json::to_string(effect).unwrap();
        if self.recorder.step(FsOp::Outside(name.clone())).is_err() || self.defer {
            return EffectOutcome::Later;
        }
        let mut done = self.completed.lock();
        if matches!(effect, Effect::ForgetKey { .. }) {
            assert!(
                done.contains(
                    &serde_json::to_string(&Effect::DeleteChain {
                        folder: "/chain".into(),
                        device: "DEV1".into(),
                    })
                    .unwrap()
                )
            );
        }
        done.insert(name);
        EffectOutcome::Done
    }
}

fn model_keys() -> Arc<SyncKeys> {
    static KEYS: std::sync::LazyLock<Arc<SyncKeys>> = std::sync::LazyLock::new(keys);
    KEYS.clone()
}

fn write(step: Step, store: &mut SyncStore, effects: &Effects) -> Result<HeadId, CommitError> {
    match step {
        Step::Install => store.install(empty_gen()),
        Step::Setup => begin_setup(store, "su-1", "DEV1"),
        Step::Reset => link_reset(store, "su-1", "sg-a", &pins_scope(), vec![retired("old")]),
        Step::Delta => {
            let mut scope = store.head().scopes["p:S1"].clone();
            scope.put_record("pin:a", record("B"));
            scope.put_base("pin:a", "\"B\"".into());
            store.owe("p:S1", ["pin:a".into()], ["pin:a".into()]);
            let token = store.owed("p:S1");
            let mut txn = su(vec![Entry::delta("p:S1", "sg-a", &scope, &token)]);
            txn.entries.push(Entry::Applying {
                scope: "p:S1".into(), sgen: "sg-a".into(),
                chunk: json!({"id": 7, "p": "pin:", "l": "previous", "at": 1, "k": {"pin:a": ["\"A\"", "\"B\""]}}),
            });
            txn.owed.push(token);
            commit(store, txn)
        }
        Step::Journal => {
            let file = LogFile {
                v: 1,
                kind: "log".into(),
                device: "DEV1".into(),
                seq: 1,
                at: 123,
                ops: vec![Op {
                    k: "pin:b".into(),
                    h: format_hlc(123, 0, "DEV1"),
                    v: json!("C"),
                }],
            };
            commit(
                store,
                su(vec![Entry::Outgoing {
                    scope: "p:S1".into(),
                    sgen: "sg-a".into(),
                    files: vec![file],
                }]),
            )
        }
        Step::Compact => compact_head(store),
        Step::Stop => stop_head(store, SyncDoc::default(), Some("/chain")),
        Step::Replace => {
            let doc = SyncDoc {
                device_id: Some("DEV2".into()),
                ..on_doc()
            };
            store.begin_setup(
                store.head().id,
                "su-2".into(),
                "DEV2".into(),
                doc,
                model_keys(),
            )
        }
        Step::Defer | Step::Retry => {
            store.run_effects(effects, true);
            store.flush_acks().map(|id| id.unwrap_or(store.head().id))
        }
        Step::Open | Step::Unlock => unreachable!(),
    }
}

fn same(a: &Head, b: &Head) -> bool {
    a.id == b.id && a.clock == b.clock && a.locked == b.locked && a.same_contents(b)
}

fn verify_head(head: &Head) {
    after_commit(head).unwrap();
    bounded_applying(head, 1).unwrap();
}

struct Attempt {
    fs: Arc<RecordingFs>,
    head: Head,
    completed: BTreeSet<String>,
    boundaries: usize,
    uncertain: bool,
}

fn attempt(state: &State, step: Step, cut: Option<usize>) -> Attempt {
    let fs = state.filesystem();
    let rec = &fs.recorder;
    if step == Step::Open
        && let Some(k) = cut
    {
        rec.crash_at(k);
    }
    let mut store = match SyncStore::open(data(), fs.clone()) {
        Ok(store) => store,
        Err(OpenError::Io(_)) if rec.is_dead() && state.head.id == HeadId::default() => {
            return Attempt {
                boundaries: rec.boundaries(),
                fs,
                head: state.head.clone(),
                completed: state.completed.clone(),
                uncertain: false,
            };
        }
        Err(e) => panic!("{step:?} cut {cut:?}: {e:?}"),
    };
    verify_head(store.head());
    assert_eq!(store.head().id, state.head.id);
    assert_eq!(store.head().locked, state.head.setup.is_some());
    let mut boundaries = rec.boundaries();
    let mut completed = state.completed.clone();
    let mut uncertain = false;
    if step == Step::Unlock {
        assert!(store.head().scopes.is_empty());
        assert_eq!(compact_head(&mut store), Err(CommitError::Locked));
        assert_eq!(
            store.unlock(Arc::new(SyncKeys::new(&[8; 32]))),
            Err(CommitError::Locked)
        );
        assert!(store.head().locked);
    }
    if step != Step::Open {
        let locked_retry = state.phase == Phase::Locked && step == Step::Retry;
        if store.head().locked && !locked_retry {
            store.unlock(model_keys()).unwrap();
        }
        if !locked_retry {
            assert!(same(store.head(), &state.head));
        }
        if step != Step::Unlock {
            if let Some(k) = cut {
                rec.crash_at(boundaries + k);
            }
            let effects = Effects {
                recorder: rec.clone(),
                completed: Mutex::new(completed),
                defer: step == Step::Defer,
            };
            let result = write(step, &mut store, &effects);
            if locked_retry {
                assert!(store.head().locked);
                store.unlock(model_keys()).unwrap();
            }
            completed = effects.completed.into_inner();
            boundaries = rec.boundaries() - boundaries;
            match result {
                Ok(id) => {
                    assert_eq!(id, store.head().id);
                    assert!(store.synced());
                    if !rec.is_dead() {
                        if step == Step::Defer {
                            assert!(same(store.head(), &state.head));
                        } else {
                            assert!(id > state.head.id);
                            assert_eq!(
                                store.commit(state.head.id, Txn::default()),
                                Err(CommitError::Stale)
                            );
                        }
                        match step {
                            Step::Compact => assert!(store.head().same_contents(&state.head)),
                            Step::Retry => assert!(store.head().effects.is_empty()),
                            Step::Delta => {
                                let scope = &store.head().scopes["p:S1"];
                                assert!(store.owed("p:S1").records.is_empty());
                                assert_eq!(scope.base_value("pin:a"), Some(json!("B")));
                                assert_eq!(scope.records["pin:a"].v, "B");
                                assert_eq!(scope.applying.as_ref().unwrap()[0].id, 7);
                            }
                            Step::Reset => {
                                assert_eq!(store.head().scopes["p:S1"].records["pin:a"].v, "A")
                            }
                            Step::Stop => {
                                assert!(store.head().setup.is_none());
                                assert!(store.head().scopes.is_empty());
                                assert_eq!(
                                    store.head().effects.len(),
                                    state.head.effects.len() + 2
                                );
                            }
                            Step::Journal => {
                                let scope = &store.head().scopes["p:S1"];
                                assert_eq!(scope.journal.as_ref().unwrap().len(), 1);
                                assert_eq!(scope.records["pin:b"].v, "C");
                            }
                            _ => {}
                        }
                    }
                }
                Err(CommitError::Io(_)) if rec.is_dead() => {
                    assert!(same(store.head(), &state.head))
                }
                Err(CommitError::Unsynced(_)) if rec.is_dead() => uncertain = true,
                err => panic!("{step:?} cut {cut:?}: {err:?}"),
            }
        } else {
            boundaries = 0;
        }
    }
    verify_head(store.head());
    let head = if step == Step::Open {
        state.head.clone()
    } else {
        store.head().clone()
    };
    Attempt {
        fs,
        head,
        completed,
        boundaries,
        uncertain,
    }
}

#[derive(Clone, PartialEq, Debug)]
struct Action {
    step: Step,
    cut: Option<usize>,
    variant: Variant,
    outcome: State,
}

struct StoreModel;

impl Model for StoreModel {
    type State = State;
    type Action = Action;

    fn init_states(&self) -> Vec<State> {
        let fs = RecordingFs::new(data(), Recorder::default());
        vec![State {
            disk: Arc::new(fs.image(Variant::Durable)),
            head: Head::default(),
            phase: Phase::Restart,
            completed: BTreeSet::new(),
        }]
    }

    fn actions(&self, state: &State, actions: &mut Vec<Action>) {
        let _quiet = ardia_telemetry::counts::counting_nothing();
        let mut verified = vec![(state.disk.clone(), state.head.clone())];
        for step in state.steps() {
            let clean = attempt(state, step, None);
            assert!(!clean.fs.recorder.is_dead());
            for k in 0..=clean.boundaries {
                let cut = (k < clean.boundaries).then_some(k);
                let crashed;
                let run = if cut.is_some() {
                    crashed = attempt(state, step, cut);
                    assert!(crashed.fs.recorder.is_dead());
                    assert!(same(&crashed.head, &state.head) || same(&crashed.head, &clean.head));
                    &crashed
                } else {
                    &clean
                };
                for variant in run.fs.variants() {
                    let image = run.fs.image(variant);
                    let (disk, h) = if let Some(previous) = verified
                        .iter()
                        .find(|(disk, _)| disk.files == image.files && disk.dirs == image.dirs)
                    {
                        previous
                    } else {
                        let fs =
                            Arc::new(RecordingFs::from_image(data(), &image, Recorder::default()));
                        let doc = read_head_doc(fs.as_ref(), data()).unwrap();
                        let recovered = reopened(&fs);
                        let h = recovered.head();
                        verify_head(h);
                        assert_eq!(
                            doc.as_ref(),
                            recovered.initialized().then_some(h.doc.as_ref())
                        );
                        verified.push((Arc::new(image), h.clone()));
                        verified.last().unwrap()
                    };
                    assert!(
                        same(h, &run.head) || (run.uncertain && same(h, &state.head)),
                        "{state:?} {step:?} cut {cut:?} {variant:?} recovered {:?}",
                        h.id
                    );
                    for item in state.head.effects.iter() {
                        assert!(
                            h.effects.contains(item)
                                || run
                                    .completed
                                    .contains(&serde_json::to_string(&item.effect).unwrap())
                        );
                    }
                    let phase = match (step, cut) {
                        (_, Some(_)) => Phase::Restart,
                        (Step::Open, None) if h.setup.is_some() => Phase::Locked,
                        (Step::Open | Step::Unlock, None) => Phase::Ready,
                        (Step::Defer, None) => Phase::Deferred,
                        _ => Phase::Restart,
                    };
                    actions.push(Action {
                        step,
                        cut,
                        variant,
                        outcome: State {
                            disk: disk.clone(),
                            head: h.clone(),
                            phase,
                            completed: run.completed.clone(),
                        },
                    });
                }
            }
        }
    }

    fn next_state(&self, _: &State, action: Action) -> Option<State> {
        Some(action.outcome)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::always("valid recovered heads", |_, s| {
                after_commit(&s.head).is_ok() && bounded_applying(&s.head, 1).is_ok()
            }),
            Property::<Self>::sometimes("locked restart", |_, s| s.phase == Phase::Locked),
            Property::<Self>::sometimes("deferred effects", |_, s| s.phase == Phase::Deferred),
            Property::<Self>::sometimes("unacknowledged external work", |_, s| {
                s.head.effects.iter().any(|e| {
                    s.completed
                        .contains(&serde_json::to_string(&e.effect).unwrap())
                })
            }),
            Property::<Self>::sometimes("compacted outgoing journal", |_, s| {
                s.head.id.generation == 3
                    && s.head.id.n == 0
                    && s.head.scopes.values().any(|scope| scope.journal.is_some())
            }),
            Property::<Self>::sometimes("replacement setup cleaned", |_, s| {
                s.head.setup.as_deref() == Some("su-2")
                    && s.head.effects.is_empty()
                    && s.completed.len() == 3
            }),
        ]
    }
}

#[test]
fn stateright_store() {
    let start = Instant::now();
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(12));
    let checker = bounded::explore(StoreModel.checker().threads(threads), 500_000);
    eprintln!(
        "Store: {} distinct / {} visits, depth {}, {:?}",
        checker.unique_state_count(),
        checker.state_count(),
        checker.max_depth(),
        start.elapsed()
    );
}
