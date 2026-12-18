use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{fs, io};

use ardia_state::sync::{ProfileLink, SyncDoc};
use ardia_state::sync_engine::apply_batches::{ApplyBatch, chunks_of};
use ardia_state::sync_engine::scope::{LogFile, ScopeState, SyncRecord};
use ardia_state::sync_engine::sync_core::SyncKeys;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::codec::{CURRENT, ENCODES, MAX_CURRENT_BYTES, SNAPSHOT, frame_name, gen_dir};
use super::durable::{
    Durable, MAX_LOADED_STATE, RealFs, full_flush_may_fall_back, read_capped, read_regular_capped,
    too_large, write_atomic,
};
use super::effects::{EffectOutcome, Outside};
use super::fold::SNAPSHOT_BODIES;
use super::harness::recording::{Op as FsOp, Recorder, RecordingFs, Variant};
use super::model::{
    CommitError, Effect, Entry, Generation, Head, HeadId, OpenError, Owed, Scopes, Txn,
};
use super::writer::{
    COMPACTED_TO_FIT, OVERSIZED_OPENS, OVERSIZED_WRITES, SyncStore, loaded_state_cap,
    read_head_doc, store_root,
};

const SMALL_CAP: u64 = 16_384;
const ROOMY_CAP: u64 = SMALL_CAP * 4;
const BLOATED: u64 = 1_073_741_000;

fn data() -> &'static Path {
    Path::new("/data")
}

fn gen_path(base: &Path, g: u64) -> PathBuf {
    store_root(base).join(gen_dir(g))
}

fn keys() -> Arc<SyncKeys> {
    Arc::new(SyncKeys::new(&[9u8; 32]))
}

fn on_doc() -> SyncDoc {
    SyncDoc {
        enabled: true,
        device_id: Some("DEV1".into()),
        folder: Some("/chain".into()),
        ..SyncDoc::default()
    }
}

fn with_link(mut doc: SyncDoc, profile: &str, sync_id: &str, sgen: &str) -> SyncDoc {
    let mut link = ProfileLink {
        sync_id: sync_id.into(),
        enabled: true,
        extra: Default::default(),
    };
    link.extra.insert("scopeGen".into(), json!(sgen));
    doc.profiles.insert(profile.into(), link);
    doc
}

fn record(value: &str) -> SyncRecord {
    SyncRecord {
        h: "0001790000000000-0000-DEV1".into(),
        v: json!(value),
        o: ("DEV1".into(), 1),
    }
}

fn empty_gen() -> Generation {
    Generation {
        setup: None,
        device: None,
        doc: SyncDoc::default(),
        scopes: Scopes::new(),
        sgens: BTreeMap::new(),
        clock: None,
        effects: Vec::new(),
        carry_effects: false,
        keys: None,
    }
}

fn init_store(dir: &Path, durable: Arc<dyn Durable>) -> SyncStore {
    let mut store = SyncStore::open(dir, durable).unwrap();
    store.install(empty_gen()).unwrap();
    begin_setup(&mut store, "su-1", "DEV1").unwrap();
    store
}

fn new_store() -> (Arc<RecordingFs>, SyncStore) {
    let f = Arc::new(RecordingFs::new(data(), Recorder::default()));
    let s = init_store(data(), f.clone());
    (f, s)
}

fn reopen_at(dir: &Path, durable: Arc<dyn Durable>) -> SyncStore {
    let mut store = SyncStore::open(dir, durable).unwrap();
    store.unlock(keys()).unwrap();
    store
}

fn reopened(f: &Arc<RecordingFs>) -> SyncStore {
    reopen_at(data(), f.clone())
}

fn pins_scope() -> ScopeState {
    let mut s = ScopeState::default();
    s.records.insert("pin:a".into(), record("A"));
    s.base.insert("pin:a".into(), "\"A\"".into());
    s
}

fn begin_setup(s: &mut SyncStore, setup: &str, dev: &str) -> Result<HeadId, CommitError> {
    let base = s.head().id;
    s.begin_setup(base, setup.into(), dev.into(), on_doc(), keys())
}

fn setup2(s: &mut SyncStore) -> Result<HeadId, CommitError> {
    begin_setup(s, "su-2", "DEV2")
}

fn txn(setup: Option<&str>, doc: Option<SyncDoc>, entries: Vec<Entry>, fx: Vec<Effect>) -> Txn {
    Txn {
        setup: setup.map(str::to_owned),
        doc,
        entries,
        effects: fx,
        ..Txn::default()
    }
}

fn su(entries: Vec<Entry>) -> Txn {
    txn(Some("su-1"), None, entries, vec![])
}

fn commit(s: &mut SyncStore, t: Txn) -> Result<HeadId, CommitError> {
    let base = s.head().id;
    s.commit(base, t)
}

fn commit_doc(s: &mut SyncStore, doc: SyncDoc) -> Result<HeadId, CommitError> {
    commit(s, txn(None, Some(doc), vec![], vec![]))
}

fn commit_fx(s: &mut SyncStore, fx: Vec<Effect>) -> Result<HeadId, CommitError> {
    commit(s, txn(None, Some(on_doc()), vec![], fx))
}

fn link_reset(
    s: &mut SyncStore,
    setup: &str,
    sg: &str,
    st: &ScopeState,
    fx: Vec<Effect>,
) -> Result<HeadId, CommitError> {
    let doc = with_link(on_doc(), "p1", "S1", sg);
    commit(
        s,
        txn(
            Some(setup),
            Some(doc),
            vec![Entry::reset("p:S1", sg, st)],
            fx,
        ),
    )
}

fn commit_scope(s: &mut SyncStore, scope: &str, st: &ScopeState) -> Result<(), CommitError> {
    commit(s, su(vec![Entry::reset(scope, "sg-a", st)])).map(|_| ())
}

fn commit_delta(s: &mut SyncStore, st: &ScopeState, token: Owed) -> Result<HeadId, CommitError> {
    let mut t = su(vec![Entry::delta("app", "sg-a", st, &token)]);
    t.owed = vec![token];
    commit(s, t)
}

fn bulky_scope(tag: &str, n: usize) -> ScopeState {
    let mut st = ScopeState::default();
    for i in 0..n {
        let key = format!("pin:{tag}{i}");
        let val: String = (0..512)
            .map(|j| char::from(b'a' + ((j * 7 + i * 13) % 26) as u8))
            .collect();
        st.records.insert(key.clone(), record(&val));
        st.base.insert(key, format!("\"{val}\""));
    }
    st
}

fn commit_bulky(s: &mut SyncStore, scope: &str, tag: &str, n: usize) -> Result<(), CommitError> {
    commit_scope(s, scope, &bulky_scope(tag, n))
}

fn compact_head(s: &mut SyncStore) -> Result<HeadId, CommitError> {
    let base = s.head().id;
    s.compact(base)
}

fn stop_head(s: &mut SyncStore, doc: SyncDoc, folder: Option<&str>) -> Result<HeadId, CommitError> {
    let base = s.head().id;
    s.stop(base, doc, folder.map(str::to_owned))
}

fn mark(name: &str) -> Effect {
    Effect::StoreMark { mark: name.into() }
}

fn retired(profile: &str) -> Effect {
    Effect::ForgetRetired {
        profiles: vec![profile.into()],
    }
}

fn assert_unsynced<T: std::fmt::Debug>(res: Result<T, CommitError>) {
    assert!(matches!(res, Err(CommitError::Unsynced(_))), "{res:?}");
}

fn assert_io<T: std::fmt::Debug>(res: Result<T, CommitError>) {
    assert!(matches!(res, Err(CommitError::Io(_))), "{res:?}");
}

fn assert_invalid<T: std::fmt::Debug>(res: Result<T, CommitError>) {
    assert!(matches!(res, Err(CommitError::Invalid(_))), "{res:?}");
}

fn three_frames() -> (Arc<RecordingFs>, Head, PathBuf) {
    let (f, mut s) = new_store();
    for (id, sg) in [("S1", "a"), ("S2", "b"), ("S3", "c")] {
        commit_doc(&mut s, with_link(on_doc(), "p1", id, sg)).unwrap();
    }
    let h = s.head().clone();
    drop(s);
    let dir = gen_path(data(), h.id.generation);
    (f, h, dir)
}

fn tear(f: &Arc<RecordingFs>, dir: &Path, n: u64) {
    let whole = f.live_file(&dir.join(frame_name(n))).unwrap();
    write_atomic(f.as_ref(), dir, &frame_name(n), &whole[..whole.len() / 2]).unwrap();
}

fn durable_store(f: &Arc<RecordingFs>) -> SyncStore {
    let img = f.image(Variant::Durable);
    let d = Arc::new(RecordingFs::from_image(data(), &img, Recorder::default()));
    SyncStore::open(data(), d).unwrap()
}

fn take_counts() -> Map<String, Value> {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
}

fn count_of(counts: &Map<String, Value>, name: &str) -> u64 {
    counts.get(name).and_then(Value::as_u64).unwrap_or(0)
}

#[derive(Default)]
struct Log {
    ran: Mutex<Vec<(Effect, bool)>>,
    later: Mutex<Vec<String>>,
}

impl Outside for Log {
    fn quitting(&self) -> bool {
        false
    }

    fn run(&self, effect: &Effect, at_launch: bool) -> EffectOutcome {
        self.ran.lock().push((effect.clone(), at_launch));
        let blocked = matches!(
            effect,
            Effect::DeleteChain { folder, .. } if self.later.lock().contains(folder)
        );
        if blocked {
            EffectOutcome::Later
        } else {
            EffectOutcome::Done
        }
    }
}

fn run_fx(s: &mut SyncStore, at_launch: bool) -> (usize, Vec<(Effect, bool)>) {
    let log = Log::default();
    (s.run_effects(&log, at_launch), log.ran.into_inner())
}

#[derive(Default)]
struct MeterState {
    uncapped: Mutex<Vec<PathBuf>>,
    capped: Mutex<Vec<(PathBuf, u64)>>,
    returned: AtomicU64,
}

type PathObserver<'a> = Box<dyn Fn(&Path) + Send + Sync + 'a>;
type PathPredicate<'a> = Box<dyn Fn(&Path) -> bool + Send + Sync + 'a>;

#[derive(Default)]
struct ProxyFs<'a> {
    inner: Option<Arc<dyn Durable>>,
    cap: AtomicU64,
    stale_current: Mutex<Option<Vec<u8>>>,
    meter: Option<MeterState>,
    on_read: Option<PathObserver<'a>>,
    weak: Option<PathPredicate<'a>>,
}

impl<'a> ProxyFs<'a> {
    fn base(&self) -> &dyn Durable {
        self.inner.as_deref().unwrap_or(&RealFs)
    }

    fn capped(cap: u64) -> Arc<ProxyFs<'static>> {
        Arc::new(ProxyFs {
            cap: AtomicU64::new(cap),
            ..Default::default()
        })
    }

    fn metered() -> Arc<ProxyFs<'static>> {
        Arc::new(ProxyFs {
            meter: Some(MeterState::default()),
            ..Default::default()
        })
    }

    fn no_uncapped(&self) -> bool {
        self.meter.as_ref().unwrap().uncapped.lock().is_empty()
    }

    fn returned(&self) -> u64 {
        self.meter.as_ref().unwrap().returned.load(Ordering::SeqCst)
    }

    fn capped_reads_of(&self, path: &Path) -> Vec<u64> {
        let locked = self.meter.as_ref().unwrap().capped.lock();
        locked
            .iter()
            .filter_map(|(r, c)| (r == path).then_some(*c))
            .collect()
    }

    fn refuse_uncapped(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.meter
            .as_ref()
            .unwrap()
            .uncapped
            .lock()
            .push(path.to_path_buf());
        Err(io::Error::other(format!(
            "{} read uncapped",
            path.display()
        )))
    }
}

impl Durable for ProxyFs<'_> {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        if let Some(f) = &self.on_read {
            f(path);
        }
        if self.meter.is_some() {
            return self.refuse_uncapped(path);
        }
        let cap = self.cap.load(Ordering::SeqCst);
        if cap > 0 {
            return read_capped(path, cap);
        }
        if path.ends_with(CURRENT)
            && let Some(old) = self.stale_current.lock().take()
        {
            return Ok(Some(old));
        }
        self.base().read(path)
    }
    fn read_regular(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        if self.meter.is_some() {
            return self.refuse_uncapped(path);
        }
        let cap = self.cap.load(Ordering::SeqCst);
        if cap > 0 {
            read_regular_capped(path, cap)
        } else {
            self.read(path)
        }
    }
    fn read_cap(&self) -> u64 {
        let cap = self.cap.load(Ordering::SeqCst);
        if cap > 0 { cap } else { self.base().read_cap() }
    }
    fn read_up_to(&self, path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
        if let Some(m) = &self.meter {
            m.capped.lock().push((path.to_path_buf(), cap));
            let read = self.base().read_up_to(path, cap)?;
            if let Some(b) = &read {
                m.returned.fetch_add(b.len() as u64, Ordering::SeqCst);
            }
            return Ok(read);
        }
        match self.read(path)? {
            Some(b) if b.len() as u64 > cap => {
                Err(io::Error::new(io::ErrorKind::FileTooLarge, "over"))
            }
            other => Ok(other),
        }
    }
    fn present(&self, path: &Path) -> io::Result<bool> {
        if self.meter.is_some() {
            return self.base().present(path);
        }
        match self.read_up_to(path, 0) {
            Ok(found) => Ok(found.is_some()),
            Err(problem) if too_large(&problem) => Ok(true),
            Err(problem) => Err(problem),
        }
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        self.base().list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        self.base().exists(path)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.base().create_dir(path)
    }
    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.base().write_tmp(path, bytes)
    }
    fn fsync(&self, path: &Path) -> io::Result<()> {
        self.base().fsync(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.base().rename(from, to)
    }
    fn fsync_dir(&self, dir: &Path) -> io::Result<()> {
        if self.weak.as_ref().is_some_and(|w| w(dir)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.base().fsync_dir(dir)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        self.base().remove(path)
    }
    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        self.base().remove_dir_all(path)
    }
    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
        self.base().lock(path)
    }
    fn ubiquitous(&self, dir: &Path) -> bool {
        self.inner.as_ref().is_some_and(|i| i.ubiquitous(dir))
    }
}

fn current_flush_boundary(f: &Arc<RecordingFs>, step: impl FnOnce(&mut SyncStore)) -> usize {
    let counter = Recorder::default();
    let copy = Arc::new(RecordingFs::from_image(
        data(),
        &f.image(Variant::Flushed),
        counter.clone(),
    ));
    let mut store = reopen_at(data(), copy);
    let from = counter.boundaries();
    step(&mut store);
    let current = store_root(data()).join(CURRENT);
    let renamed = counter
        .log()
        .into_iter()
        .filter(FsOp::boundary)
        .position(|op| matches!(op, FsOp::Rename(_, to) if to == current))
        .expect("CURRENT renamed");
    f.recorder.boundaries() + renamed + 1 - from
}

fn unconfirmed_owed_delta() -> (Arc<RecordingFs>, SyncStore, Owed) {
    let (f, mut s) = new_store();
    commit_scope(&mut s, "app", &pins_scope()).unwrap();
    s.owe("app", ["pin:a".to_owned()], []);
    let tok = s.owed("app");
    f.recorder.fail_at(f.recorder.boundaries() + 3);
    assert_unsynced(commit_delta(&mut s, &pins_scope(), tok.clone()));
    (f, s, tok)
}

fn capped_store(cap: u64) -> (tempfile::TempDir, Arc<ProxyFs<'static>>, SyncStore) {
    let at = tempfile::tempdir().unwrap();
    let f = ProxyFs::capped(cap);
    let s = init_store(at.path(), f.clone());
    (at, f, s)
}

fn bloat(path: &Path) {
    let f = fs::File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .unwrap();
    f.set_len(BLOATED).unwrap();
}

fn head_gen_bytes(dir: &Path, g: u64) -> u64 {
    let gdir = gen_path(dir, g);
    let files = RealFs.list(&gdir).unwrap();
    files
        .iter()
        .map(|n| fs::metadata(gdir.join(n)).unwrap().len())
        .sum()
}

fn acked_chain() -> (tempfile::TempDir, Arc<ProxyFs<'static>>, SyncStore) {
    let (at, f, mut s) = capped_store(ROOMY_CAP);
    for step in 0..4 {
        commit_bulky(&mut s, "a", &format!("a{step}"), 1).unwrap();
    }
    let marks = (0..200).map(|i| mark(&format!("m{i}"))).collect();
    commit(&mut s, txn(Some("su-1"), None, vec![], marks)).unwrap();
    assert_eq!(run_fx(&mut s, false).0, 200);
    (at, f, s)
}

#[test]
fn every_kind_of_entry_reads_back_the_same_after_a_relaunch() {
    let (f, mut s) = new_store();
    link_reset(&mut s, "su-1", "sg-1", &pins_scope(), vec![]).unwrap();
    let mut working = (*s.head().scopes)["p:S1"].clone();
    working.records.insert("pin:b".into(), record("B"));
    working.base.insert("pin:b".into(), "\"B\"".into());
    working.records.shift_remove("pin:a");
    working.base.shift_remove("pin:a");
    let touched = ["pin:a".to_owned(), "pin:b".to_owned()];
    s.owe("p:S1", touched.clone(), touched);
    let owed = s.owed("p:S1");
    let log_file: LogFile = serde_json::from_value(json!({
        "v": 1, "kind": "log", "device": "DEV1", "seq": 1, "at": 1,
        "ops": [{"k": "pin:c", "h": "0001790000000001-0000-DEV1", "v": "C"}]
    }))
    .unwrap();
    let out = Entry::Outgoing {
        scope: "p:S1".into(),
        sgen: "sg-1".into(),
        files: vec![log_file],
    };
    let mut t = su(vec![Entry::delta("p:S1", "sg-1", &working, &owed), out]);
    t.owed = vec![owed];
    t.clock = Some("0001790000000005-0000-DEV1".into());
    commit(&mut s, t).unwrap();
    assert!(s.owed("p:S1").records.is_empty());
    let live = s.head().clone();
    let scope = &live.scopes["p:S1"];
    assert!(scope.records.contains_key("pin:b") && scope.records.contains_key("pin:c"));
    assert!(!scope.records.contains_key("pin:a") && scope.seq == 1);
    drop(s);
    let again = reopened(&f);
    assert!(again.head().same_contents(&live) && again.head().id == live.id);
    assert_eq!(again.head().clock, live.clock);
}

#[test]
fn refused_commits_failed_writes_and_locked_stores_preserve_state() {
    let (_f, mut s) = new_store();
    let old = s.head().id;
    commit_doc(&mut s, on_doc()).unwrap();
    let before = s.head().clone();
    let stale = txn(None, Some(SyncDoc::default()), vec![], vec![]);
    assert_eq!(s.commit(old, stale), Err(CommitError::Stale));
    let e = vec![Entry::reset("app", "sg-a", &ScopeState::default())];
    assert_eq!(
        commit(&mut s, txn(Some("su-other"), None, e, vec![])),
        Err(CommitError::WrongSetup)
    );
    let twice = with_link(with_link(on_doc(), "p1", "S1", "a"), "p2", "S1", "b");
    let bad_e = vec![
        Entry::Drop { scope: "x".into() },
        Entry::delta("app", "sg-z", &ScopeState::default(), &Owed::default()),
    ];
    for invalid in [su(bad_e), txn(None, Some(twice), vec![], vec![])] {
        assert_invalid(commit(&mut s, invalid));
    }
    assert!(s.head().same_contents(&before) && s.head().id == before.id);

    let (f, mut s) = new_store();
    commit_scope(&mut s, "app", &pins_scope()).unwrap();
    let before = s.head().clone();
    s.owe("app", ["pin:a".to_owned()], []);
    let tok = s.owed("app");
    f.recorder.fail_at(f.recorder.boundaries() + 2);
    assert_io(commit_delta(&mut s, &ScopeState::default(), tok.clone()));
    assert!(s.head().same_contents(&before) && s.owed("app") == tok);
    s.owe("app", ["pin:later".to_owned()], []);
    commit_delta(&mut s, &pins_scope(), tok).unwrap();
    let owed: Vec<_> = s.owed("app").records.into_iter().collect();
    assert!(owed == ["pin:later"] && reopened(&f).head().same_contents(s.head()));

    let (f, mut s) = new_store();
    link_reset(&mut s, "su-1", "sg-1", &pins_scope(), vec![retired("gone")]).unwrap();
    let full = s.head().clone();
    drop(s);
    let mut locked = SyncStore::open(data(), f.clone()).unwrap();
    let h = locked.head();
    assert!(h.locked && h.scopes.is_empty() && *h.doc == *full.doc && h.effects.len() == 1);
    assert_eq!(
        read_head_doc(f.as_ref(), data()).unwrap().as_ref(),
        Some(&*full.doc)
    );
    let drop_t = su(vec![Entry::Drop {
        scope: "p:S1".into(),
    }]);
    assert_eq!(commit(&mut locked, drop_t), Err(CommitError::Locked));
    assert_eq!(compact_head(&mut locked), Err(CommitError::Locked));
    commit_doc(&mut locked, on_doc()).unwrap();
    locked.unlock(keys()).unwrap();
    assert!(!locked.head().locked && *locked.head().doc == on_doc());
    let val = |h: &Head| h.scopes.get("p:S1").map(ScopeState::to_value);
    assert_eq!(val(locked.head()), val(&full));
}

#[test]
fn torn_damaged_unreadable_and_leftover_files_behave_safely_at_launch() {
    let (f, h, dir) = three_frames();
    tear(&f, &dir, h.id.n);
    let mut s = reopened(&f);
    assert_eq!(s.head().id.n, h.id.n - 1);
    commit_doc(&mut s, with_link(on_doc(), "p1", "S4", "d")).unwrap();
    let after = s.head().clone();
    drop(s);
    let again = reopened(&f);
    assert!(again.head().id == after.id && again.head().same_contents(&after));

    let (f, h, dir) = three_frames();
    tear(&f, &dir, h.id.n - 1);
    assert!(matches!(
        SyncStore::open(data(), f.clone()),
        Err(OpenError::Damaged(_))
    ));
    assert!(f.exists(&dir.join(frame_name(h.id.n))));

    let (f, h, dir) = three_frames();
    f.recorder.fail_reads_of(&dir.join(frame_name(2)));
    assert!(matches!(
        SyncStore::open(data(), f.clone()),
        Err(OpenError::Io(_))
    ));
    assert_eq!(reopened(&f).head().id, h.id);

    let (f, s) = new_store();
    drop(s);
    write_atomic(f.as_ref(), &store_root(data()), CURRENT, b"{\"v\":1,").unwrap();
    assert!(matches!(
        SyncStore::open(data(), f),
        Err(OpenError::Damaged(_))
    ));

    let (f, s) = new_store();
    let h = s.head().clone();
    drop(s);
    let next = gen_path(data(), h.id.generation + 1);
    write_atomic(f.as_ref(), &next, SNAPSHOT, b"{half").unwrap();
    assert!(reopened(&f).head().same_contents(&h));
    assert!(!f.exists(&next) && !Path::new("/nowhere").exists());
}

#[test]
fn effects_and_stops_respect_durability_close_acks_and_chain_order() {
    let (f, mut s) = new_store();
    let old_dir = gen_path(data(), s.head().id.generation);
    stop_head(&mut s, SyncDoc::default(), None).unwrap();
    drop(s);
    write_atomic(f.as_ref(), &old_dir, SNAPSHOT, b"kept").unwrap();
    f.recorder.fail_at(f.recorder.boundaries());
    let mut s = SyncStore::open(data(), f.clone()).unwrap();
    let (n, ran) = run_fx(&mut s, true);
    assert!(f.exists(&old_dir) && n == 1 && ran.len() == 1);

    let (_f, mut s) = new_store();
    stop_head(&mut s, SyncDoc::default(), Some("/chain")).unwrap();
    s.close();
    assert_eq!(run_fx(&mut s, false), (0, vec![]));

    let (f, mut s) = new_store();
    commit_fx(&mut s, vec![mark("m1")]).unwrap();
    drop(s);
    let at = f.recorder.boundaries();
    f.recorder.fail_at(at);
    f.recorder.fail_at(at + 1);
    let mut s = SyncStore::open(data(), f).unwrap();
    assert!(run_fx(&mut s, true).1.is_empty() && run_fx(&mut s, false).1.is_empty());

    let (f, mut s) = new_store();
    commit_fx(&mut s, vec![mark("m1"), retired("p9")]).unwrap();
    drop(s);
    let mut s = reopened(&f);
    assert_eq!(run_fx(&mut s, true), (2, vec![(retired("p9"), true)]));
    s.flush_acks().unwrap();
    assert!(s.head().effects.is_empty());
    drop(s);
    let mut s = reopened(&f);
    assert_eq!(run_fx(&mut s, true), (0, vec![]));
    commit_fx(&mut s, vec![mark("m2")]).unwrap();
    let log = Log::default();
    assert_eq!(
        (s.run_effects(&log, false), s.run_effects(&log, false)),
        (1, 0)
    );
    assert_eq!(log.ran.lock().len(), 1);

    let (f, mut s) = new_store();
    commit_scope(&mut s, "app", &pins_scope()).unwrap();
    let off = SyncDoc {
        folder: Some("/chain".into()),
        ..SyncDoc::default()
    };
    assert_invalid(stop_head(&mut s, on_doc(), None));
    stop_head(&mut s, off.clone(), Some("/chain")).unwrap();
    assert!(s.head().scopes.is_empty() && s.head().setup.is_none());
    let log = Log::default();
    log.later.lock().push("/chain".into());
    s.run_effects(&log, false);
    assert_eq!(log.ran.lock().len(), 1);
    s.flush_acks().unwrap();
    drop(s);
    let mut s = SyncStore::open(data(), f).unwrap();
    assert!(!s.head().locked && *s.head().doc == off);
    let ran: Vec<Effect> = run_fx(&mut s, true).1.into_iter().map(|(e, _)| e).collect();
    let del = Effect::DeleteChain {
        folder: "/chain".into(),
        device: "DEV1".into(),
    };
    assert_eq!(
        ran,
        [
            del,
            Effect::ForgetKey {
                device: "DEV1".into()
            }
        ]
    );
    let stale = su(vec![Entry::Drop {
        scope: "app".into(),
    }]);
    assert_eq!(commit(&mut s, stale), Err(CommitError::WrongSetup));
}

#[test]
fn compaction_keeps_contents_and_unacked_effects_and_sweeps_only_completed_legacy_copies() {
    let (f, mut s) = new_store();
    for n in 0..5 {
        let mut st = pins_scope();
        st.records.insert(format!("pin:{n}"), record("x"));
        let entry = if n == 0 {
            Entry::reset("app", "sg-a", &st)
        } else {
            let o = Owed {
                scope: "app".into(),
                records: [format!("pin:{n}")].into(),
                ..Owed::default()
            };
            Entry::delta("app", "sg-a", &st, &o)
        };
        let fx = (n == 2).then(|| retired("x")).into_iter().collect();
        commit(&mut s, txn(Some("su-1"), None, vec![entry], fx)).unwrap();
    }
    let before = s.head().clone();
    compact_head(&mut s).unwrap();
    assert!(s.head().same_contents(&before) && s.head().id.n == 0);
    assert!(!f.exists(&gen_path(data(), before.id.generation)));
    drop(s);
    let again = reopened(&f);
    assert!(again.head().same_contents(&before) && again.head().effects.len() == 1);

    let root = store_root(data());
    let gapped = [
        "sync.json",
        "sync-journal-1.nns",
        "sync-journal-2.nns",
        "sync-journal-4.nns",
    ];
    for (files, kept) in [(&["sync.json"][..], false), (&gapped[..], true)] {
        let (f, mut s) = new_store();
        let dir = root.join(format!("legacy-g{}", s.head().id.generation));
        for name in files {
            write_atomic(f.as_ref(), &dir, name, b"sealed").unwrap();
        }
        if !kept {
            write_atomic(f.as_ref(), &root.join("legacy-g99"), "sync.json", b"{}").unwrap();
        }
        compact_head(&mut s).unwrap();
        assert_eq!(f.exists(&dir), kept);
        if kept {
            assert!(
                f.exists(&dir.join("sync-journal-4.nns"))
                    && f.exists(&dir.join("sync-journal-1.nns"))
            );
        } else {
            assert!(f.exists(&root.join("legacy-g99")));
        }
    }
}

#[test]
fn write_ahead_batches_respect_scope_generation_and_require_every_part_once() {
    let mk = |sg: &str, chunk: Value| Entry::Applying {
        scope: "p:S1".into(),
        sgen: sg.into(),
        chunk,
    };
    let part = |sg: &str, id: i64, i: u64, k: Value| {
        mk(
            sg,
            json!({"id": id, "p": "pin:", "l": "o", "at": 1, "n": 2, "i": i, "k": k}),
        )
    };
    let applying = |id: i64, sg: &str| {
        let v =
            json!({"id": id, "p": "pin:", "l": "other", "at": 1, "k": {"pin:x": [null, "\"X\""]}});
        let b: ApplyBatch = serde_json::from_value(v).unwrap();
        chunks_of(&b)
            .into_iter()
            .map(|c| mk(sg, c))
            .collect::<Vec<_>>()
    };

    let (f, mut s) = new_store();
    link_reset(&mut s, "su-1", "sg-old", &pins_scope(), vec![]).unwrap();
    let mut entries = vec![Entry::reset("p:S1", "sg-new", &ScopeState::default())];
    entries.extend(applying(7, "sg-new"));
    let doc = with_link(on_doc(), "p1", "S1", "sg-new");
    commit(&mut s, txn(Some("su-1"), Some(doc), entries, vec![])).unwrap();
    let held = &s.head().scopes["p:S1"];
    assert!(held.records.is_empty() && held.applying.as_ref().map(|b| b[0].id) == Some(7));
    for bad in [applying(8, "sg-old"), vec![part("sg-new", 9, 0, json!({}))]] {
        assert_invalid(commit(&mut s, su(bad)));
    }
    let live = s.head().clone();
    drop(s);
    let again = reopened(&f);
    assert!(again.head().same_contents(&live) && again.head().sgens["p:S1"] == "sg-new");
    assert_eq!(
        again.head().scopes["p:S1"].applying.as_ref().map(Vec::len),
        Some(1)
    );

    let (f, mut s) = new_store();
    link_reset(&mut s, "su-1", "sg-1", &ScopeState::default(), vec![]).unwrap();
    let p = |i: u64| part("sg-1", 5, i, json!({"pin:x": [null, "\"X\""]}));
    for bad in [vec![p(0), p(0)], vec![p(0), p(2)], vec![p(1)]] {
        assert_invalid(commit(&mut s, su(bad)));
    }
    commit(&mut s, su(vec![p(1), p(0)])).unwrap();
    let live = s.head().clone();
    assert_eq!(live.scopes["p:S1"].applying.as_ref().map(Vec::len), Some(1));
    drop(s);
    assert!(reopened(&f).head().same_contents(&live));
}

#[test]
fn flush_barriers_retries_readers_and_fallback_rules_stay_sound() {
    for (errno, want) in [
        (libc::ENOTSUP, true),
        (libc::EINVAL, true),
        (libc::EIO, false),
        (libc::ENOSPC, false),
    ] {
        assert_eq!(full_flush_may_fall_back(errno), want);
    }

    let f = Arc::new(RecordingFs::new(data(), Recorder::default()));
    f.recorder.fail_at(1);
    let _ = SyncStore::open(data(), f.clone());
    let mut s = SyncStore::open(data(), f.clone()).unwrap();
    assert!(s.install(empty_gen()).is_ok() && durable_store(&f).initialized());

    let (f, mut s) = new_store();
    let old = s.head().id;
    f.recorder.dir_sync_unsupported();
    assert_io(stop_head(&mut s, SyncDoc::default(), Some("/chain")));
    assert!(s.head().id == old && run_fx(&mut s, false).1.is_empty());
    assert!(f.exists(&gen_path(data(), old.generation)));

    let (f, mut s) = new_store();
    let before = s.head().id;
    let at = f.recorder.boundaries();
    f.recorder.fail_at(at + 3);
    f.recorder.fail_at(at + 4);
    assert_unsynced(commit_doc(&mut s, with_link(on_doc(), "p1", "S1", "a")));
    let moved = s.head().id;
    assert_ne!(moved, before);
    assert_io(stop_head(&mut s, SyncDoc::default(), None));
    assert!(s.head().id == moved && s.head().enabled());

    let (f, mut s) = new_store();
    f.recorder.dir_sync_unsupported();
    let before = f.recorder.flush_attempts();
    for n in 0..20 {
        assert_unsynced(commit_doc(
            &mut s,
            with_link(on_doc(), "p1", &format!("S{n}"), "a"),
        ));
    }
    assert!(f.recorder.flush_attempts() - before <= 60);

    let (f, mut s) = new_store();
    let old_cur = f.live_file(&store_root(data()).join(CURRENT)).unwrap();
    stop_head(&mut s, SyncDoc::default(), None).unwrap();
    let reader = ProxyFs {
        inner: Some(f),
        stale_current: Mutex::new(Some(old_cur)),
        ..Default::default()
    };
    assert!(!read_head_doc(&reader, data()).unwrap().unwrap().enabled);

    let (f, mut s) = new_store();
    commit_doc(&mut s, on_doc()).unwrap();
    let s = Mutex::new(s);
    let wrapped = ProxyFs {
        inner: Some(f),
        on_read: Some(Box::new(|p: &Path| {
            if p.ends_with(frame_name(1)) {
                let mut w = s.lock();
                compact_head(&mut w).unwrap();
                commit_doc(&mut w, on_doc()).unwrap();
            }
        })),
        ..Default::default()
    };
    assert!(matches!(
        read_head_doc(&wrapped, data()),
        Err(OpenError::Io(_))
    ));
}

#[test]
fn weak_flushes_owed_keys_and_setup_switches_wait_for_flush_confirmation() {
    let (f, s) = new_store();
    let old = s.head().id;
    let old_dir = gen_path(data(), old.generation);
    let new_dir = gen_path(data(), old.generation + 1);
    drop(s);
    let wrapped = Arc::new(ProxyFs {
        inner: Some(f.clone()),
        weak: Some(Box::new(move |d: &Path| d == new_dir)),
        ..Default::default()
    });
    let mut s = SyncStore::open(data(), wrapped).unwrap();
    assert_io(stop_head(&mut s, SyncDoc::default(), Some("/chain")));
    assert!(s.head().id == old && run_fx(&mut s, false).1.is_empty());
    assert!(f.exists(&old_dir) && durable_store(&f).head().enabled());

    for with_io_first in [false, true] {
        let (f, s) = new_store();
        let before = s.head().id;
        drop(s);
        let weak = Arc::new(AtomicBool::new(false));
        let ctrl = weak.clone();
        let wrapped = Arc::new(ProxyFs {
            inner: Some(f.clone()),
            weak: Some(Box::new(move |_: &Path| ctrl.load(Ordering::Relaxed))),
            ..Default::default()
        });
        let mut s = SyncStore::open(data(), wrapped).unwrap();
        let tok = if with_io_first {
            s.owe("app", ["pin:a".to_owned()], []);
            let tok = s.owed("app");
            f.recorder.fail_at(f.recorder.boundaries() + 3);
            let mut t = txn(None, None, vec![], vec![mark("new")]);
            t.owed = vec![tok.clone()];
            assert_unsynced(s.commit(before, t));
            weak.store(true, Ordering::Relaxed);
            Some(tok)
        } else {
            weak.store(true, Ordering::Relaxed);
            let t = txn(None, Some(on_doc()), vec![], vec![mark("after")]);
            assert_unsynced(s.commit(before, t));
            None
        };
        assert!(!s.synced() && run_fx(&mut s, false) == (0, vec![]));
        if let Some(t) = &tok {
            assert_eq!(s.owed("app").records, t.records);
        }
        weak.store(false, Ordering::Relaxed);
        assert!(run_fx(&mut s, false).0 == 1 && s.synced());
        assert!(tok.is_none() || s.owed("app").records.is_empty());
        assert_eq!(durable_store(&f).head().id, s.head().id);
    }

    let (_f, mut s, tok) = unconfirmed_owed_delta();
    assert_eq!(s.owed("app"), tok);
    commit_doc(&mut s, on_doc()).unwrap();
    assert!(s.owed("app").records.is_empty());

    let (_f, mut s, _) = unconfirmed_owed_delta();
    s.owe("app", ["pin:a".to_owned()], []);
    run_fx(&mut s, false);
    assert!(s.synced() && s.owed("app").records.contains("pin:a"));

    let (f, mut s) = new_store();
    s.owe("app", ["pin:old".to_owned()], []);
    let at = current_flush_boundary(&f, |c| {
        let _ = setup2(c);
    });
    f.recorder.fail_at(at);
    assert_unsynced(setup2(&mut s));
    s.owe("app", ["pin:new".to_owned()], []);
    run_fx(&mut s, false);
    let owed = s.owed("app").records;
    assert!(s.synced() && owed.contains("pin:new") && !owed.contains("pin:old"));

    let (f, mut s) = new_store();
    let at = current_flush_boundary(&f, |c| {
        let _ = stop_head(c, SyncDoc::default(), Some("/chain"));
    });
    f.recorder.fail_at(at);
    assert_unsynced(stop_head(&mut s, SyncDoc::default(), Some("/chain")));
    f.recorder.lookups_fail_from(0);
    f.recorder.fail_at(f.recorder.boundaries());
    assert!(run_fx(&mut s, false) == (0, vec![]) && !s.synced());

    let (f, mut s) = new_store();
    let at = current_flush_boundary(&f, |c| {
        let _ = setup2(c);
    });
    f.recorder.unsupported_at(at);
    f.recorder.unsupported_at(at + 1);
    assert_unsynced(setup2(&mut s));
    let ahead = link_reset(&mut s, "su-2", "sg-1", &ScopeState::default(), vec![]);
    assert!(!s.synced());
    assert_unsynced(ahead);
    let doc = with_link(on_doc(), "p1", "S1", "sg-1");
    assert!(commit_doc(&mut s, doc).is_ok() && s.synced());
}

#[test]
fn oversized_snapshots_and_steps_are_refused_before_encoding_and_fits_compact_cleanly() {
    let _started = ardia_telemetry::test_client::start(true);
    take_counts();
    let (at, f, mut s) = capped_store(ROOMY_CAP);
    for scope in ["a", "b", "c"] {
        commit_bulky(&mut s, scope, scope, 5).unwrap();
    }
    f.cap.store(SMALL_CAP, Ordering::SeqCst);
    let root = store_root(at.path());
    let cur = fs::read(root.join(CURRENT)).unwrap();
    let before = s.head().clone();
    let g = before.id.generation;
    let built = (ENCODES.with(Cell::get), SNAPSHOT_BODIES.with(Cell::get));
    assert_io(s.compact(before.id));
    assert_eq!(
        (ENCODES.with(Cell::get), SNAPSHOT_BODIES.with(Cell::get)),
        built
    );
    assert_eq!(count_of(&take_counts(), OVERSIZED_WRITES), 1);
    assert!(s.head().same_contents(&before) && s.head().id == before.id);
    assert_eq!(fs::read(root.join(CURRENT)).unwrap(), cur);
    assert!(gen_path(at.path(), g).join(frame_name(3)).exists());
    assert!(!gen_path(at.path(), g + 1).exists());
    f.cap.store(ROOMY_CAP, Ordering::SeqCst);
    commit_bulky(&mut s, "d", "d", 1).unwrap();
    let landed = s.head().clone();
    drop(s);
    let again = reopen_at(at.path(), f);
    assert!(again.head().same_contents(&landed) && again.head().id.generation == g);
    assert_eq!(fs::read(root.join(CURRENT)).unwrap(), cur);

    take_counts();
    let (at, f, mut s) = capped_store(SMALL_CAP);
    commit_bulky(&mut s, "a", "a", 2).unwrap();
    let before = s.head().clone();
    let built = ENCODES.with(Cell::get);
    assert_io(commit_bulky(&mut s, "b", "b", 20));
    assert_eq!(ENCODES.with(Cell::get), built);
    assert_eq!(count_of(&take_counts(), OVERSIZED_WRITES), 1);
    assert!(s.head().same_contents(&before) && s.head().id == before.id);
    let dir = gen_path(at.path(), before.id.generation);
    assert!(!dir.join(frame_name(before.id.n + 1)).exists());
    assert!(
        RealFs
            .list(&dir)
            .unwrap()
            .iter()
            .all(|n| !n.ends_with(".tmp"))
    );
    commit_bulky(&mut s, "c", "c", 1).unwrap();
    let landed = s.head().clone();
    assert_eq!(landed.id.n, before.id.n + 1);
    drop(s);
    assert!(reopen_at(at.path(), f).head().same_contents(&landed));

    let (at, f, mut s) = capped_store(SMALL_CAP);
    for scope in ["a", "b"] {
        commit_bulky(&mut s, scope, scope, 1).unwrap();
    }
    let before = s.head().clone();
    assert_eq!(
        s.compact(before.id).unwrap().generation,
        before.id.generation + 1
    );
    assert!(s.head().same_contents(&before));
    drop(s);
    assert!(reopen_at(at.path(), f).head().same_contents(&before));
}

#[test]
fn oversized_on_disk_files_pause_sync_without_being_read_deleted_or_double_counted() {
    let _started = ardia_telemetry::test_client::start_isolated(true);
    let with_steps = |dir: &Path, steps: usize| {
        let mut s = init_store(dir, Arc::new(RealFs));
        for i in 0..steps {
            let name = format!("s{i}");
            commit_bulky(&mut s, &name, &name, 1).unwrap();
        }
        s.head().id.generation
    };
    for (snap, cap, max_ret) in [
        (true, MAX_LOADED_STATE, 4096),
        (false, MAX_CURRENT_BYTES, 1),
    ] {
        take_counts();
        let at = tempfile::tempdir().unwrap();
        let g = with_steps(at.path(), 1);
        let target = if snap {
            gen_path(at.path(), g).join(SNAPSHOT)
        } else {
            store_root(at.path()).join(CURRENT)
        };
        bloat(&target);
        let f = ProxyFs::metered();
        let Err(problem @ OpenError::Oversized(_)) = SyncStore::open(at.path(), f.clone()) else {
            panic!("oversized file must pause sync");
        };
        if snap {
            assert!(problem.to_string().contains("left on disk unread"));
        } else {
            assert_eq!(f.returned(), 0);
        }
        assert!(f.no_uncapped() && f.capped_reads_of(&target) == [cap]);
        assert!(f.returned() < max_ret && count_of(&take_counts(), OVERSIZED_OPENS) == 1);
        assert_eq!(fs::metadata(&target).unwrap().len(), BLOATED);
        assert!(matches!(
            read_head_doc(f.as_ref(), at.path()),
            Err(OpenError::Oversized(_))
        ));
        assert!(f.no_uncapped() && count_of(&take_counts(), OVERSIZED_OPENS) == 0);
    }

    let at = tempfile::tempdir().unwrap();
    let dir = gen_path(at.path(), with_steps(at.path(), 3));
    let torn = dir.join(frame_name(2));
    fs::write(
        &torn,
        vec![b'x'; fs::metadata(&torn).unwrap().len() as usize],
    )
    .unwrap();
    let succ = dir.join(frame_name(3));
    bloat(&succ);
    let f = ProxyFs::metered();
    let Err(OpenError::Damaged(problem)) = SyncStore::open(at.path(), f.clone()) else {
        panic!("torn step with later steps must pause");
    };
    assert!(problem.contains("later steps exist") && f.no_uncapped());
    assert!(f.capped_reads_of(&succ).is_empty() && f.returned() < 65_536);
    assert_eq!(fs::metadata(&succ).unwrap().len(), BLOATED);
}

#[test]
fn steps_stop_at_read_cap_and_compact_to_fit_when_reclaimable() {
    let _started = ardia_telemetry::test_client::start_isolated(true);
    take_counts();
    let (at, f, mut s) = capped_store(SMALL_CAP);
    let mut landed = s.head().clone();
    let mut refused = None;
    for i in 0..256 {
        let name = format!("s{i}");
        match commit_bulky(&mut s, &name, &name, 1) {
            Ok(()) => landed = s.head().clone(),
            Err(problem) => {
                refused = Some(problem);
                break;
            }
        }
    }
    assert!(matches!(refused, Some(CommitError::Io(_))));
    assert!(count_of(&take_counts(), OVERSIZED_WRITES) >= 1 && s.head().id == landed.id);
    assert!(head_gen_bytes(at.path(), landed.id.generation) <= SMALL_CAP);
    drop(s);
    for _ in 0..3 {
        let mut again = reopen_at(at.path(), f.clone());
        assert!(again.head().same_contents(&landed));
        assert!(commit_bulky(&mut again, "late", "late", 1).is_err());
    }

    take_counts();
    let (at, f, mut s) = capped_store(SMALL_CAP);
    let first = s.head().id.generation;
    for i in 0..8 {
        commit_bulky(&mut s, "a", &format!("a{i}"), 1).unwrap();
    }
    drop(s);
    let mut s = reopen_at(at.path(), f.clone());
    for i in 8..48 {
        commit_bulky(&mut s, "a", &format!("a{i}"), 1).unwrap();
        assert!(head_gen_bytes(at.path(), s.head().id.generation) <= SMALL_CAP);
    }
    let landed = s.head().clone();
    let counted = take_counts();
    assert!(landed.id.generation > first && count_of(&counted, COMPACTED_TO_FIT) >= 1);
    assert_eq!(count_of(&counted, OVERSIZED_WRITES), 0);
    drop(s);
    assert!(reopen_at(at.path(), f).head().same_contents(&landed));
}

fn check_exact_fit_compaction(
    with_step: bool,
    apply: impl Fn(&mut SyncStore) -> Result<HeadId, CommitError>,
) {
    let (probe, _pfs, mut probed) = acked_chain();
    let compacted = compact_head(&mut probed).unwrap();
    if with_step {
        commit_bulky(&mut probed, "b", "b", 1).unwrap();
    }
    let exact = head_gen_bytes(probe.path(), compacted.generation);

    let (at, f, mut s) = acked_chain();
    let before = s.head().clone();
    assert!(head_gen_bytes(at.path(), before.id.generation) > exact);
    f.cap.store(exact, Ordering::SeqCst);
    let res = apply(&mut s).unwrap();
    assert_eq!(
        (res.generation, res.n),
        (before.id.generation + 1, u64::from(with_step))
    );
    assert_eq!(head_gen_bytes(at.path(), res.generation), exact);
    if !with_step {
        assert!(s.acks_queued().is_empty() && s.head().effects.len() < before.effects.len());
    }
    let landed = s.head().clone();

    let (tight, tfs, mut refused) = acked_chain();
    let kept = refused.head().id;
    tfs.cap.store(exact - 1, Ordering::SeqCst);
    assert!(apply(&mut refused).is_err() && refused.head().id == kept);
    assert!(!gen_path(tight.path(), kept.generation + 1).exists());
    drop(s);
    assert!(reopen_at(at.path(), f).head().same_contents(&landed));
}

#[test]
fn queued_acks_fold_into_compaction_for_both_step_and_ack_only_exact_fits() {
    let _started = ardia_telemetry::test_client::start_isolated(true);
    check_exact_fit_compaction(true, |s| {
        commit_bulky(s, "b", "b", 1)?;
        Ok(s.head().id)
    });
    check_exact_fit_compaction(false, |s| Ok(s.flush_acks()?.unwrap()));
    assert_eq!(loaded_state_cap(&RealFs), MAX_LOADED_STATE);
    assert_eq!(
        loaded_state_cap(ProxyFs::capped(SMALL_CAP).as_ref()),
        SMALL_CAP
    );
}

fn sized_scope(tag: &str, payload_bytes: usize) -> ScopeState {
    let mut state = ScopeState::default();
    let key = format!("pin:{tag}");
    let value = "x".repeat(payload_bytes);
    state.records.insert(key, record(&value));
    state
}

#[test]
fn bytes_limit_scales_with_snapshot_size_after_compaction_and_reopen() {
    use super::writer::{BYTES_LIMIT, FRAMES_LIMIT, MAX_COMPACT_BYTES_LIMIT};
    let at = tempfile::tempdir().unwrap();
    let fs: Arc<dyn Durable> = Arc::new(RealFs);
    let mut store = SyncStore::open(at.path(), fs.clone()).unwrap();
    store
        .install(Generation {
            setup: Some("su-1".into()),
            device: Some("DEV1".into()),
            doc: on_doc(),
            scopes: Scopes::new(),
            sgens: BTreeMap::new(),
            clock: None,
            effects: Vec::new(),
            carry_effects: false,
            keys: Some(keys()),
        })
        .unwrap();
    let now = ardia_state::store::now_ms();
    assert_eq!(store.bytes_limit(), BYTES_LIMIT);
    assert!(!store.compaction_due(now));
    let big = sized_scope("a", 1_800_000);
    commit_scope(&mut store, "a", &big).unwrap();
    assert!(store.compaction_due(now));
    let base = store.head().id;
    let compacted = store.compact(base).unwrap();
    let snapshot_bytes = head_gen_bytes(at.path(), compacted.generation);
    let scaled = store.bytes_limit();
    assert_eq!(scaled, snapshot_bytes);
    assert!(
        scaled > BYTES_LIMIT,
        "expected > {BYTES_LIMIT}, got {scaled}"
    );
    assert!(
        scaled < MAX_COMPACT_BYTES_LIMIT,
        "expected < {MAX_COMPACT_BYTES_LIMIT}, got {scaled}"
    );
    assert!(!store.compaction_due(now));
    drop(store);
    let mut reopened = SyncStore::open(at.path(), fs).unwrap();
    reopened.unlock(keys()).unwrap();
    let now = ardia_state::store::now_ms();
    assert_eq!(reopened.bytes_limit(), scaled);
    assert!(!reopened.compaction_due(now));
    commit_scope(&mut reopened, "b", &sized_scope("b1", 900_000)).unwrap();
    let first_frame_bytes = head_gen_bytes(at.path(), compacted.generation) - snapshot_bytes;
    assert!(
        first_frame_bytes > BYTES_LIMIT && first_frame_bytes < scaled,
        "expected frame bytes between {BYTES_LIMIT} and {scaled}, got {first_frame_bytes}"
    );
    assert!(
        !reopened.compaction_due(now),
        "large snapshot must not trigger compaction at {first_frame_bytes} bytes when scaled limit is {scaled}"
    );
    commit_scope(&mut reopened, "b", &sized_scope("b2", 1_000_000)).unwrap();
    let total_frame_bytes = head_gen_bytes(at.path(), compacted.generation) - snapshot_bytes;
    assert!(
        total_frame_bytes >= scaled,
        "expected frame bytes >= {scaled}, got {total_frame_bytes}"
    );
    assert!(reopened.head().id.n < FRAMES_LIMIT);
    assert!(
        reopened.compaction_due(now),
        "expected compaction_due once frame bytes {total_frame_bytes} reached scaled limit {scaled}"
    );
}

#[test]
fn compaction_due_caps_byte_threshold_at_max_compact_bytes_limit() {
    use super::writer::{BYTES_LIMIT, FRAMES_LIMIT, MAX_COMPACT_BYTES_LIMIT};
    let at = tempfile::tempdir().unwrap();
    let fs: Arc<dyn Durable> = Arc::new(RealFs);
    let mut store = SyncStore::open(at.path(), fs.clone()).unwrap();
    let mut scopes = Scopes::new();
    scopes.insert("a".into(), sized_scope("a", 7_500_000));
    let mut sgens = BTreeMap::new();
    sgens.insert("a".into(), "sg-a".into());
    let installed = store
        .install(Generation {
            setup: Some("su-1".into()),
            device: Some("DEV1".into()),
            doc: on_doc(),
            scopes,
            sgens,
            clock: None,
            effects: Vec::new(),
            carry_effects: false,
            keys: Some(keys()),
        })
        .unwrap();
    let snapshot_bytes = head_gen_bytes(at.path(), installed.generation);
    assert!(
        snapshot_bytes > MAX_COMPACT_BYTES_LIMIT,
        "expected snapshot > {MAX_COMPACT_BYTES_LIMIT}, got {snapshot_bytes}"
    );
    assert_eq!(store.bytes_limit(), MAX_COMPACT_BYTES_LIMIT);
    drop(store);
    let mut reopened = SyncStore::open(at.path(), fs).unwrap();
    reopened.unlock(keys()).unwrap();
    let now = ardia_state::store::now_ms();
    assert_eq!(reopened.bytes_limit(), MAX_COMPACT_BYTES_LIMIT);
    assert!(!reopened.compaction_due(now));
    commit_scope(&mut reopened, "b", &sized_scope("b1", 5_000_000)).unwrap();
    let first_frame_bytes = head_gen_bytes(at.path(), installed.generation) - snapshot_bytes;
    assert!(
        first_frame_bytes > BYTES_LIMIT && first_frame_bytes < MAX_COMPACT_BYTES_LIMIT,
        "expected frame bytes between {BYTES_LIMIT} and {MAX_COMPACT_BYTES_LIMIT}, got {first_frame_bytes}"
    );
    assert!(
        !reopened.compaction_due(now),
        "capped snapshot must not trigger compaction at {first_frame_bytes} bytes before {MAX_COMPACT_BYTES_LIMIT}"
    );
    commit_scope(&mut reopened, "b", &sized_scope("b2", 1_200_000)).unwrap();
    let total_frame_bytes = head_gen_bytes(at.path(), installed.generation) - snapshot_bytes;
    assert!(
        total_frame_bytes >= MAX_COMPACT_BYTES_LIMIT && total_frame_bytes < snapshot_bytes,
        "expected frame bytes in [{MAX_COMPACT_BYTES_LIMIT}, {snapshot_bytes}), got {total_frame_bytes}"
    );
    assert!(reopened.head().id.n < FRAMES_LIMIT);
    assert!(
        reopened.compaction_due(now),
        "expected compaction_due once frame bytes {total_frame_bytes} hit cap {MAX_COMPACT_BYTES_LIMIT}"
    );
}

#[test]
fn compact_reuses_head_arcs_and_preserves_state_across_reopen() {
    let at = tempfile::tempdir().unwrap();
    let fs: Arc<dyn Durable> = Arc::new(RealFs);
    let mut store = SyncStore::open(at.path(), fs.clone()).unwrap();
    store
        .install(Generation {
            setup: Some("su-1".into()),
            device: Some("DEV1".into()),
            doc: on_doc(),
            scopes: Scopes::new(),
            sgens: BTreeMap::new(),
            clock: None,
            effects: Vec::new(),
            carry_effects: false,
            keys: Some(keys()),
        })
        .unwrap();
    let scope = bulky_scope("a", 50);
    commit_scope(&mut store, "a", &scope).unwrap();
    let before_doc = Arc::clone(&store.head().doc);
    let before_scopes = Arc::clone(&store.head().scopes);
    let before_sgens = Arc::clone(&store.head().sgens);
    let before_clock = store.head().clock.clone();
    let base = store.head().id;
    let compacted = store.compact(base).unwrap();
    assert_eq!(compacted.generation, base.generation + 1);
    assert_eq!(compacted.n, 0);
    assert!(Arc::ptr_eq(&before_doc, &store.head().doc));
    assert!(Arc::ptr_eq(&before_scopes, &store.head().scopes));
    assert!(Arc::ptr_eq(&before_sgens, &store.head().sgens));
    assert_eq!(store.head().clock, before_clock);
    drop(store);
    let mut reopened = SyncStore::open(at.path(), fs).unwrap();
    reopened.unlock(keys()).unwrap();
    assert_eq!(*reopened.head().doc, *before_doc);
    assert_eq!(*reopened.head().scopes, *before_scopes);
    assert_eq!(*reopened.head().sgens, *before_sgens);
    assert_eq!(reopened.head().clock, before_clock);
}

mod stateright_store;
