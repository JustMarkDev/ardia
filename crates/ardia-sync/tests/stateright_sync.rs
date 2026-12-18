#[path = "../../ardia-state/tests/common/model.rs"]
mod bounded;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use ardia_state::sync_engine::scope::{is_applied, start_rebase};
use ardia_state::sync_engine::{
    Adapter, ApplyRecords, Clock, ExtractContext, Extraction, IndexMap, IndexSet, Listing, LogFile,
    ScopeOptions, ScopeState, SyncRecord, SyncScopeArgs, Transport, TransportError, sync_scope,
};
use serde_json::Value;
use stateright::{Checker, Model, Property};

#[path = "stateright_sync/bookmarks.rs"]
mod bookmarks;

const DEVICES: [&str; 2] = ["A", "B"];
const KEY: &str = "bm:aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

fn now() -> i64 {
    1_795_000_000_000
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Network {
    Normal,
    Delay(usize),
    LoseAck,
    ReverseAndDuplicate,
}

#[derive(Debug, PartialEq)]
struct Published {
    payload: String,
    log: LogFile,
}

impl std::hash::Hash for Published {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.payload.hash(state);
    }
}

struct Vault<'a> {
    files: RefCell<&'a mut Vec<Arc<Published>>>,
    network: Network,
    lost: Cell<bool>,
    reversed: Cell<bool>,
}

impl Transport for Vault<'_> {
    fn write(&self, _: &str, payload: &str) -> Result<String, TransportError> {
        let mut files = self.files.borrow_mut();
        let id = files.len().to_string();
        files.push(Arc::new(Published {
            payload: payload.to_owned(),
            log: serde_json::from_str(payload).unwrap(),
        }));
        if self.network == Network::LoseAck {
            self.lost.set(true);
            return Err(TransportError::Failed("lost acknowledgement".into()));
        }
        Ok(id)
    }

    fn read(&self, _: &str, known: &[String]) -> Result<Listing, TransportError> {
        let mut listing = Listing::default();
        for (index, file) in self.files.borrow().iter().enumerate() {
            let id = index.to_string();
            listing.present.push(id.clone());
            if known.contains(&id) {
                continue;
            }
            if self.network == Network::Delay(index) {
                listing.pending.push(id);
            } else {
                listing.files.push((id, file.payload.clone()));
            }
        }
        if self.network == Network::ReverseAndDuplicate && listing.files.len() >= 2 {
            listing.files.reverse();
            listing.files.extend_from_within(..);
            self.reversed.set(true);
        }
        Ok(listing)
    }

    fn remove(&self, _: &str, _: &[String]) -> Result<(), TransportError> {
        panic!("unexpected pruning of fresh logs")
    }
}

struct Session(Rc<RefCell<Option<String>>>);

impl Adapter for Session {
    fn prefix(&self) -> &str {
        "bm:"
    }

    fn session_backed(&self) -> bool {
        true
    }

    fn extract(&mut self, _: &ExtractContext) -> Option<Extraction> {
        let mut values = IndexMap::new();
        if let Some(title) = self.0.borrow().as_ref() {
            values.insert(KEY.into(), Value::String(title.clone()));
        }
        Some(Extraction::of(values))
    }

    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        _: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        *self.0.borrow_mut() = visible.get(KEY).map(|v| v.as_str().unwrap().to_owned());
        true
    }
}

#[derive(Clone, Debug, Default)]
struct Peer {
    scope: ScopeState,
    clock: Option<String>,
    title: Option<String>,
    dirty: bool,
    edits: u8,
}

impl Peer {
    fn identity(&self) -> (Vec<u8>, &Option<String>, &Option<String>, bool, u8) {
        (
            serde_json::to_vec(&self.scope).unwrap(),
            &self.clock,
            &self.title,
            self.dirty,
            self.edits,
        )
    }

    fn adopting(&self) -> bool {
        self.scope.rebase.as_ref().is_some_and(Vec::is_empty)
    }
}

impl PartialEq for Peer {
    fn eq(&self, other: &Self) -> bool {
        self.identity() == other.identity()
    }
}

impl std::hash::Hash for Peer {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.identity().hash(state);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Hash)]
struct World {
    peers: [Arc<Peer>; 2],
    files: Vec<Arc<Published>>,
    lost: bool,
    reversed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Edit(usize),
    Delete(usize),
    Rebase(usize),
    Sync(usize, Network),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Protocol {
    Session,
    Bookmarks,
}

impl World {
    fn winner(&self, peer: Option<usize>) -> Option<SyncRecord> {
        self.files
            .iter()
            .enumerate()
            .map(|(k, p)| (k, &p.log))
            .filter(|(k, f)| {
                peer.is_none_or(|i| {
                    f.device == DEVICES[i] || self.peers[i].scope.files.contains_key(&k.to_string())
                })
            })
            .map(|(_, f)| {
                assert_eq!(f.ops.len(), 1);
                let op = &f.ops[0];
                assert_eq!(op.k, KEY);
                SyncRecord {
                    h: op.h.clone(),
                    v: op.v.clone(),
                    o: (f.device.clone(), f.seq),
                }
            })
            .max_by(|a, b| a.h.cmp(&b.h))
    }

    fn safe(&self) -> bool {
        self.peers.iter().enumerate().all(|(i, p)| {
            let s = &p.scope;
            s.records.len() <= 1
                && s.base.len() <= 1
                && s.outbox.is_empty()
                && s.unapplied.len() <= 1
                && s.damaged.is_empty()
                && s.files.iter().all(|(id, meta)| {
                    let f = &self.files[id.parse::<usize>().unwrap()].log;
                    meta.d == f.device && meta.s == Some(f.seq) && is_applied(s, (&f.device, f.seq))
                })
                && s.journal
                    .iter()
                    .flatten()
                    .all(|f| self.files.iter().any(|payload| &payload.log == f))
                && s.seq + u64::from(p.dirty) == u64::from(p.edits)
                && s.vv.get(DEVICES[i]).copied().unwrap_or_default() == s.written_seq()
                && s.records.get(KEY) == self.winner(Some(i)).as_ref()
        })
    }
}

impl Protocol {
    fn sync(self, world: &mut World, i: usize, network: Network) {
        let peer = Arc::make_mut(&mut world.peers[i]);
        let device = DEVICES[i];
        let mut clock = Clock::with_now(device, peer.clock.as_deref(), now);
        let vault = Vault {
            files: RefCell::new(&mut world.files),
            network,
            lost: Cell::default(),
            reversed: Cell::default(),
        };
        let previous = peer.scope.seq;
        let mut cycle = |adapter: Box<dyn Adapter>| {
            sync_scope(SyncScopeArgs {
                scope: "p:test",
                state: &mut peer.scope,
                transport: &vault,
                adapters: &mut [adapter],
                clock: &mut clock,
                device,
                now: &now,
                options: ScopeOptions {
                    launch: device.to_owned(),
                    monotonic: || 1_000.0,
                    native_save_ms: 0.0,
                    persist_applying: (self == Self::Bookmarks).then_some(Box::new(|_| Ok(()))),
                    ..ScopeOptions::default()
                },
            })
        };
        let wanted = peer.title.clone();
        let (result, title) = match self {
            Self::Bookmarks => bookmarks::run(device, &wanted, cycle),
            Self::Session => {
                let value = Rc::new(RefCell::new(wanted.clone()));
                let result = cycle(Box::new(Session(value.clone())));
                (result, value.take())
            }
        };
        if vault.lost.get() {
            assert_eq!(
                result.unwrap_err(),
                TransportError::Failed("lost acknowledgement".into())
            );
            assert!(peer.scope.journal.is_some());
            world.lost = true;
        } else {
            result.unwrap();
        }
        world.reversed |= vault.reversed.get();
        peer.clock = Some(clock.last());
        peer.title = title;
        if peer.dirty {
            assert_eq!(peer.scope.seq, previous + 1);
            let file = &world.files.last().unwrap().log;
            assert_eq!(file.device, device);
            assert_eq!(self.title(&file.ops[0].v), wanted);
            peer.dirty = false;
        } else {
            assert_eq!(peer.scope.seq, previous);
        }
    }

    fn title(self, value: &Value) -> Option<String> {
        if value.is_null() {
            return None;
        }
        Some(
            match self {
                Self::Bookmarks => value["t"].as_str(),
                Self::Session => value.as_str(),
            }
            .unwrap()
            .to_owned(),
        )
    }

    fn quiescent(world: &World) -> bool {
        world.peers.iter().all(|p| {
            p.clock.is_some()
                && !p.dirty
                && !p.adopting()
                && p.scope.journal.is_none()
                && p.scope.files.len() == world.files.len()
                && p.scope.applying.is_none()
        })
    }

    fn settles(self, world: &World) -> bool {
        if !Self::quiescent(world) {
            return true;
        }
        let expected = world.winner(None);
        for p in &world.peers {
            if !p.scope.unapplied.is_empty()
                || p.scope.records.get(KEY) != expected.as_ref()
                || p.title != expected.as_ref().and_then(|r| self.title(&r.v))
            {
                return false;
            }
        }
        let mut extra = world.clone();
        for i in 0..2 {
            self.sync(&mut extra, i, Network::Normal);
        }
        if self == Self::Bookmarks {
            bookmarks::growth(world, &extra);
        }
        extra == *world
    }
}

impl Model for Protocol {
    type State = World;
    type Action = Action;

    fn init_states(&self) -> Vec<World> {
        vec![World::default()]
    }

    fn actions(&self, w: &World, actions: &mut Vec<Action>) {
        for (i, p) in w.peers.iter().enumerate() {
            if !p.dirty && !p.adopting() && p.edits < 2 {
                actions.push(Action::Edit(i));
                if p.title.is_some() {
                    actions.push(Action::Delete(i));
                }
            }
            if *self == Self::Session
                && !p.dirty
                && !p.adopting()
                && w.peers[1 - i].scope.rebase.is_none()
                && !p.scope.records.is_empty()
            {
                actions.push(Action::Rebase(i));
            }
            if p.dirty
                || p.adopting()
                || p.scope.journal.is_some()
                || p.scope.files.len() < w.files.len()
                || p.scope.applying.is_some()
            {
                actions.push(Action::Sync(i, Network::Normal));
            }
            if *self == Self::Bookmarks {
                continue;
            }
            if !w.lost && p.dirty {
                actions.push(Action::Sync(i, Network::LoseAck));
            }
            let unknown =
                (0..w.files.len()).filter(|k| !p.scope.files.contains_key(&k.to_string()));
            if unknown.clone().count() >= 2 {
                actions.push(Action::Sync(i, Network::ReverseAndDuplicate));
            }
            if !w.peers.iter().any(|q| q.scope.pending_since.is_some()) {
                actions.extend(unknown.take(1).map(|k| Action::Sync(i, Network::Delay(k))));
            }
        }
    }

    fn next_state(&self, w: &World, action: Action) -> Option<World> {
        let mut next = w.clone();
        match action {
            Action::Edit(i) | Action::Delete(i) => {
                let p = Arc::make_mut(&mut next.peers[i]);
                p.edits += 1;
                p.title =
                    (action == Action::Edit(i)).then(|| format!("{}-{}", DEVICES[i], p.edits));
                p.dirty = true;
            }
            Action::Rebase(i) => {
                let p = Arc::make_mut(&mut next.peers[i]);
                p.title = Some("stale session".into());
                start_rebase(&mut p.scope, Some("restore".into()));
            }
            Action::Sync(i, network) => self.sync(&mut next, i, network),
        }
        Some(next)
    }

    fn properties(&self) -> Vec<Property<Self>> {
        let mut properties: Vec<Property<Self>> = vec![
            Property::<Self>::always("applied records match published winners", |_, w| w.safe()),
            Property::<Self>::always("delivery converges to LWW and is idempotent", |m, w| {
                m.settles(w)
            }),
            Property::<Self>::sometimes("tombstone", |_, w| {
                w.files.iter().any(|f| f.log.ops[0].v.is_null())
            }),
            Property::<Self>::sometimes("re-add after observed deletion", |_, w| {
                w.peers.iter().any(|p| {
                    p.dirty
                        && p.title.is_some()
                        && p.scope.records.get(KEY).is_some_and(|r| r.v.is_null())
                })
            }),
            Property::<Self>::sometimes("multi-edit conflict", |_, w| {
                w.peers.iter().all(|p| p.scope.seq == 2)
                    && w.files.iter().any(|a| {
                        w.files.iter().any(|b| {
                            let (a, b) = (&a.log, &b.log);
                            a.device != b.device && a.ops[0].h[..14] == b.ops[0].h[..14]
                        })
                    })
            }),
        ];
        if *self == Self::Session {
            properties.extend([
                Property::<Self>::sometimes("completed rebase", |_, w| {
                    w.peers
                        .iter()
                        .any(|p| p.scope.rebase.as_ref().is_some_and(|r| !r.is_empty()))
                }),
                Property::<Self>::sometimes("lost write ack", |_, w| {
                    w.lost && w.peers.iter().any(|p| p.scope.journal.is_some())
                }),
                Property::<Self>::sometimes("reverse and duplicate delivery", |_, w| w.reversed),
                Property::<Self>::sometimes("retry stored duplicate log", |_, w| {
                    w.lost
                        && w.files
                            .iter()
                            .enumerate()
                            .any(|(i, p)| w.files[..i].contains(p))
                }),
                Property::<Self>::sometimes("rebase waits for a delayed read", |_, w| {
                    w.peers.iter().any(|p| p.adopting() && p.scope.pending > 0)
                }),
                Property::<Self>::sometimes("out of order gap", |_, w| {
                    w.peers.iter().any(|p| !p.scope.extra.is_empty())
                }),
            ]);
        }
        properties
    }
}

fn verify(model: Protocol) {
    let start = Instant::now();
    let workers = if model == Protocol::Session { 8 } else { 2 };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(workers));
    let limit = if model == Protocol::Session {
        1_000_000
    } else {
        3_000
    };
    let checker = bounded::explore(model.checker().threads(threads), limit);
    eprintln!(
        "{model:?}: {} distinct / {} visits, depth {}, {:?}",
        checker.unique_state_count(),
        checker.state_count(),
        checker.max_depth(),
        start.elapsed()
    );
}

#[test]
fn stateright_sync() {
    verify(Protocol::Session);
}

#[test]
fn stateright_bookmarks() {
    verify(Protocol::Bookmarks);
}
