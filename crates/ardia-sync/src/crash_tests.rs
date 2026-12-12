use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::{fs, io, thread};

use ardia_state::sync::{ProfileLink, SyncDoc};
use ardia_state::sync_api::{PhraseProblem, SyncState};
use ardia_state::{BrowserState, BrowserStore, ProfileId};
use serde_json::Value;
use tempfile::TempDir;
use zeroize::Zeroizing;

use super::adapters::pinned::PIN_TAB;
use super::choices::{SyncChoice, write_choices_on};
use super::keys::{FileKeyStore, KeyStore};
use super::outside::EngineOutside;
use super::rebase_tests::{
    create_profile, cycles, default_profile, del_profile, fresh_state, insert_ghost_pin, key_path,
    owe_app_rebase, pin_urls, pinned_set, retired_has, store_of, without,
};
use super::store::harness::recording::{Image, Op, Recorder, RecordingFs, Variant};
use super::store::{self, Durable, Effect, Outside, RealFs, Txn, invariants};
use super::tests::{
    Mac, engine_fs, engine_on, fresh_store, mac_with_fs, open_engine, open_win, pstr, tmp,
};
use super::vault::PlainFolders;
use super::{APP_SCOPE, SyncEngine, profile_scope};

#[derive(Default)]
pub struct FaultFs {
    pub failing: AtomicBool,
    pub failing_dirs: AtomicBool,
    pub failing_current_flush: AtomicBool,
    renamed: parking_lot::Mutex<Option<PathBuf>>,
}

impl FaultFs {
    pub fn fail(&self, on: bool) {
        self.failing.store(on, Ordering::Release);
    }

    fn writing(&self) -> io::Result<()> {
        if self.failing.load(Ordering::Acquire) {
            return Err(io::Error::other("the disk refused this write"));
        }
        Ok(())
    }
}

impl Durable for FaultFs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        RealFs.read(path)
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        RealFs.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        RealFs.exists(path)
    }
    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.writing()?;
        RealFs.create_dir(path)
    }
    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.writing()?;
        RealFs.write_tmp(path, bytes)
    }
    fn fsync(&self, path: &Path) -> io::Result<()> {
        self.writing()?;
        RealFs.fsync(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.writing()?;
        *self.renamed.lock() = Some(to.to_path_buf());
        RealFs.rename(from, to)
    }
    fn fsync_dir(&self, dir: &Path) -> io::Result<()> {
        self.writing()?;
        let cur = self
            .renamed
            .lock()
            .as_deref()
            .is_some_and(|p| p.file_name().is_some_and(|n| n == "CURRENT"));
        if self.failing_dirs.load(Ordering::Acquire)
            || (cur && self.failing_current_flush.load(Ordering::Acquire))
        {
            return Err(io::Error::other("the disk didn't flush this folder"));
        }
        RealFs.fsync_dir(dir)
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        self.writing()?;
        RealFs.remove(path)
    }
    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        self.writing()?;
        RealFs.remove_dir_all(path)
    }
    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
        RealFs.lock(path)
    }
    fn ubiquitous(&self, dir: &Path) -> bool {
        RealFs.ubiquitous(dir)
    }
}

pub fn stored_doc(dir: &Path) -> Value {
    store::read_head_doc(&RealFs, dir)
        .unwrap()
        .unwrap()
        .to_value()
}

pub fn edit_stored_doc(dir: &Path, edit: impl FnOnce(&mut SyncDoc)) {
    let handle = store::shared(dir, Arc::new(RealFs)).unwrap();
    let mut sync = handle.lock();
    let mut doc = (*sync.head().doc).clone();
    edit(&mut doc);
    let base = sync.head().id;
    sync.commit(
        base,
        Txn {
            doc: Some(doc),
            ..Txn::default()
        },
    )
    .unwrap();
}

struct TestKeys {
    keys: FileKeyStore,
    watch: Option<Recorder>,
}

impl KeyStore for TestKeys {
    fn load(&self, account: &str) -> Option<Zeroizing<Vec<u8>>> {
        self.keys.load(account)
    }
    fn save(&self, secret: &[u8], account: &str) -> bool {
        let ok = self
            .watch
            .as_ref()
            .is_none_or(|r| r.step(Op::Outside(format!("key:save:{account}"))).is_ok());
        ok && self.keys.save(secret, account)
    }
    fn delete(&self, account: &str) {
        if let Some(r) = &self.watch
            && r.step(Op::Outside(format!("key:delete:{account}"))).is_ok()
        {
            self.keys.delete(account);
        }
    }
}

fn watched(dir: &Path, r: &Recorder) -> Box<dyn KeyStore> {
    Box::new(TestKeys {
        keys: FileKeyStore::new(dir),
        watch: Some(r.clone()),
    })
}

type Recorded = (
    Arc<SyncEngine>,
    Arc<BrowserStore>,
    Arc<RecordingFs>,
    Recorder,
);

fn open_recorded(
    dir: &Path,
    session: BrowserState,
    launch: &str,
    image: Option<&Image>,
) -> Recorded {
    let r = Recorder::default();
    let fs = Arc::new(match image {
        Some(img) => RecordingFs::from_image(dir, img, r.clone()),
        None => RecordingFs::new(dir, r.clone()),
    });
    let st = store_of(session, launch);
    let e = engine_on(dir, st.clone(), fs.clone(), watched(dir, &r), "Mac A");
    (e, st, fs, r)
}

fn sync_id(engine: &SyncEngine, profile: &ProfileId) -> String {
    engine.doc.lock().profiles[profile.as_str()].sync_id.clone()
}

fn head_of(engine: &SyncEngine) -> store::Head {
    engine.inner.lock().writer.head().expect("store open")
}

fn copy_tree(from: &Path, to: &Path) {
    if to.exists() {
        fs::remove_dir_all(to).unwrap();
    }
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let (path, target) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy_tree(&path, &target);
        } else {
            fs::copy(&path, &target).unwrap();
        }
    }
}

fn has_carried(engine: &SyncEngine, matches: impl Fn(&str) -> bool) -> bool {
    let head = head_of(engine);
    head.scopes
        .values()
        .flat_map(|s| s.records.values())
        .any(|r| matches(&r.o.0))
}

struct Rig {
    folder: TempDir,
    disk: Arc<FaultFs>,
    m: Mac,
}

impl Rig {
    fn new(launch: &str) -> Self {
        let disk = Arc::new(FaultFs::default());
        Self {
            folder: tmp(),
            disk: disk.clone(),
            m: mac_with_fs(launch, disk),
        }
    }
    fn started(launch: &str) -> Self {
        let rig = Self::new(launch);
        rig.start();
        rig
    }
    fn dir(&self) -> &Path {
        self.m.data.path()
    }
    fn start(&self) {
        self.m.turn_on_dir(self.folder.path());
    }
    fn reopen(&self, store: Arc<BrowserStore>) -> Arc<SyncEngine> {
        engine_fs(self.dir(), store, self.disk.clone(), "Mac A")
    }
    fn key(&self) -> PathBuf {
        key_path(self.dir(), &self.m.engine)
    }
    fn chain_in(&self, folder: &Path) -> PathBuf {
        let keys = self.m.engine.keys.keys().unwrap();
        super::vault::Vault::new(folder, keys, Arc::new(PlainFolders)).chain_path()
    }
    fn write_choices(&self, fs: Arc<dyn Durable>, choices: &[SyncChoice], quit: bool) {
        let keys = Arc::new(FileKeyStore::new(self.dir()));
        write_choices_on(&self.m.store, keys, fs, self.dir(), choices, quit);
    }
    fn queue_active_delete_chain(&self) -> PathBuf {
        let (device, chain) = (self.m.dev_id(), self.chain_in(self.folder.path()));
        self.m.engine.shutdown();
        let handle = store::shared(self.dir(), Arc::new(RealFs)).unwrap();
        let mut sync = handle.lock();
        let (base, setup) = (sync.head().id, sync.head().setup.clone());
        let folder = pstr(self.folder.path());
        let eff = Effect::DeleteChain { folder, device };
        let txn = Txn {
            setup,
            effects: vec![eff],
            ..Txn::default()
        };
        sync.commit(base, txn).unwrap();
        sync.close();
        chain
    }
}

struct Live {
    a: Arc<SyncEngine>,
    a_store: Arc<BrowserStore>,
    a_fs: Arc<RecordingFs>,
    recorder: Recorder,
    b: Arc<SyncEngine>,
    b_store: Arc<BrowserStore>,
}

impl Live {
    fn open(dirs: &[TempDir; 3], s: [BrowserState; 2], tag: &str, img: Option<&Image>) -> Self {
        let [s0, s1] = s;
        let (a, a_store, a_fs, recorder) =
            open_recorded(dirs[1].path(), s0, &format!("{tag}-a"), img);
        let b_store = store_of(s1, &format!("{tag}-b"));
        let b = open_engine(dirs[2].path(), b_store.clone(), "Mac B");
        Self {
            a,
            a_store,
            a_fs,
            recorder,
            b,
            b_store,
        }
    }
    fn finish(self) {
        self.a.shutdown();
        self.b.shutdown();
    }
}

struct Saved {
    dirs: [TempDir; 3],
    copies: [TempDir; 3],
    a_image: Image,
    sessions: [BrowserState; 2],
    work: Option<(ProfileId, String)>,
    device: String,
    b_pins: BTreeSet<String>,
}

fn building(work: bool) -> ([TempDir; 3], Live, Option<ProfileId>) {
    let dirs = [tmp(), tmp(), tmp()];
    let path = pstr(dirs[0].path());
    let live = Live::open(&dirs, [fresh_state(), fresh_state()], "crash", None);
    let (a, st) = (&live.a, &live.a_store);
    let made = work.then(|| create_profile(st, "Work"));
    if let Some(w) = &made {
        pin_urls(
            st,
            a,
            w,
            &["https://work-one.example/", "https://work-two.example/"],
        );
    }
    pin_urls(st, a, &default_profile(), &["https://a-one.example/"]);
    a.turn_on(&path).unwrap();
    cycles(a, 2);
    let words = a.recovery_words().unwrap().join(" ");
    live.b.enter_phrase(&path, &words).unwrap();
    cycles(&live.b, 2);
    cycles(a, 1);
    cycles(&live.b, 1);
    (dirs, live, made)
}

impl Saved {
    fn capture(dirs: [TempDir; 3], live: Live, work: Option<(ProfileId, String)>) -> Self {
        let device = live.a.doc.lock().device_id.clone().unwrap_or_default();
        let b_pins = pinned_set(&live.b_store, &default_profile());
        let sessions = [
            (*live.a_store.snapshot()).clone(),
            (*live.b_store.snapshot()).clone(),
        ];
        let a_fs = live.a_fs.clone();
        live.finish();
        let copies = std::array::from_fn(|i| {
            let dst = tmp();
            copy_tree(dirs[i].path(), dst.path());
            dst
        });
        let a_image = a_fs.image(Variant::Durable);
        Self {
            dirs,
            copies,
            a_image,
            sessions,
            work,
            device,
            b_pins,
        }
    }

    fn start(&self, crash_at: Option<usize>, fail_at: Option<usize>) -> Live {
        for i in 0..3 {
            copy_tree(self.copies[i].path(), self.dirs[i].path());
        }
        let img = Image {
            files: self.a_image.files.clone(),
            dirs: self.a_image.dirs.clone(),
        };
        let live = Live::open(&self.dirs, self.sessions.clone(), "run", Some(&img));
        if let Some(k) = crash_at {
            live.recorder.crash_at(live.recorder.boundaries() + k);
        }
        if let Some(k) = fail_at {
            live.recorder.fail_at(live.recorder.boundaries() + k);
        }
        live
    }
}

type Step<'a> = &'a dyn Fn(&Live);
type Check<'a> = &'a dyn Fn(&str, &Saved, &Live, &SyncEngine, &BrowserStore);

fn probe_points(saved: &Saved, step: Step, check: impl FnOnce(&Live, &str)) -> usize {
    let probe = saved.start(None, None);
    let before = probe.recorder.boundaries();
    let old = probe.a_store.snapshot().sync_mark().to_owned();
    step(&probe);
    let points = probe.recorder.boundaries() - before;
    check(&probe, &old);
    probe.finish();
    points
}

fn check_inv(e: &SyncEngine, at: &str) {
    if let Some(head) = e.inner.lock().writer.head() {
        invariants::after_commit(&head).unwrap_or_else(|b| panic!("{at}: {b:?}"));
    }
}

fn every_crash(saved: &Saved, step: Step, sessions: &[&str], check: Check) -> usize {
    let (points, mut runs) = (probe_points(saved, step, |_, _| {}), 0);
    for k in 0..points {
        let first = saved.start(Some(k), None);
        step(&first);
        let (dead, variants) = (first.recorder.is_dead(), first.a_fs.variants());
        first.finish();
        if !dead {
            continue;
        }
        for variant in variants {
            for which in sessions {
                let live = saved.start(Some(k), None);
                step(&live);
                let sess = if *which == "before" {
                    saved.sessions[0].clone()
                } else {
                    (*live.a_store.snapshot()).clone()
                };
                live.a.shutdown();
                let img = live.a_fs.image(variant);
                let (again, store, _, _) =
                    open_recorded(saved.dirs[1].path(), sess, "crash-a-again", Some(&img));
                let at = format!("crash op {k}/{points}, {variant:?}, {which}");
                check_inv(&again, &at);
                cycles(&again, 1);
                cycles(&live.b, 1);
                check(&at, saved, &live, &again, &store);
                check_inv(&again, &at);
                again.shutdown();
                live.finish();
                runs += 1;
            }
        }
    }
    runs
}

fn every_failure(saved: &Saved, step: Step, check: Check) -> usize {
    let points = probe_points(saved, step, |_, _| {});
    for k in 0..points {
        let live = saved.start(None, Some(k));
        step(&live);
        cycles(&live.a, 1);
        live.a.save();
        let at = format!("failed write op {k}/{points}");
        {
            let inner = live.a.inner.lock();
            let head = inner.writer.head().unwrap();
            invariants::after_commit(&head).unwrap_or_else(|b| panic!("{at}: {b:?}"));
            for (name, w) in &inner.scopes {
                let d = head
                    .scopes
                    .get(name)
                    .unwrap_or_else(|| panic!("{at}: {name}"));
                assert_eq!((&d.records, &d.base), (&w.records, &w.base), "{at}: {name}");
            }
        }
        check(&at, saved, &live, &live.a, &live.a_store);
        live.finish();
    }
    points
}

fn for_each_crash_doc(
    saved: &Saved,
    step: Step,
    probe_check: impl FnOnce(&Live, &str),
    crash_check: impl Fn(usize, usize, &Live, &str, Option<SyncDoc>),
) {
    let points = probe_points(saved, step, probe_check);
    let dir = saved.dirs[1].path();
    for k in 0..points {
        let live = saved.start(Some(k), None);
        let old = live.a_store.snapshot().sync_mark().to_owned();
        step(&live);
        let img = live.a_fs.image(Variant::Durable);
        let disk = RecordingFs::from_image(dir, &img, Recorder::default());
        let doc = store::read_head_doc(&disk, dir).ok().flatten();
        crash_check(k, points, &live, &old, doc);
        live.finish();
    }
}

#[test]
#[cfg(unix)]
fn cycle_pin_apply_and_session_mark_survive_every_crash_and_write_failure() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (dirs, live, _) = building(false);
    let b_urls = ["https://b-one.example/", "https://b-two.example/"];
    pin_urls(&live.b_store, &live.b, &default_profile(), &b_urls);
    cycles(&live.b, 2);
    let saved = Saved::capture(dirs, live, None);
    let step = |live: &Live| cycles(&live.a, 1);
    let pins_survive =
        |at: &str, saved: &Saved, live: &Live, _: &SyncEngine, store: &BrowserStore| {
            for (who, s) in [("Mac B", live.b_store.as_ref()), ("Mac A", store)] {
                assert!(
                    saved.b_pins.is_subset(&pinned_set(s, &default_profile())),
                    "{at}: {who}"
                );
            }
        };
    assert!(every_crash(&saved, &step, &["before", "after"], &pins_survive) > 0);
    assert!(every_failure(&saved, &step, &pins_survive) > 0);
    for_each_crash_doc(
        &saved,
        &step,
        |probe, old| assert_ne!(probe.a_store.snapshot().sync_mark(), old),
        |k, points, live, old, doc| {
            let held = doc.and_then(|d| d.extra.get("sessionMark")?.as_str().map(str::to_owned));
            let now = live.a_store.snapshot().sync_mark().to_owned();
            assert!(
                now == old || Some(&now) == held.as_ref(),
                "op {k}/{points}: {now}"
            );
        },
    );
}

#[test]
#[cfg(unix)]
fn readding_dormant_profile_survives_every_crash_and_write_failure() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (dirs, mut live, work) = building(true);
    let work = work.unwrap();
    let work_sync = sync_id(&live.a, &work);
    let session = without(&live.a_store.snapshot(), &work);
    live.a.shutdown();
    let a_store = store_of(session, "crash-a-dormant");
    let keys = watched(dirs[1].path(), &live.recorder);
    let a = engine_on(
        dirs[1].path(),
        a_store.clone(),
        live.a_fs.clone(),
        keys,
        "Mac A",
    );
    insert_ghost_pin(&a, &profile_scope(&work_sync), true);
    a.save();
    live.a = a;
    live.a_store = a_store;
    let saved = Saved::capture(dirs, live, Some((work, work_sync.clone())));

    let check = |at: &str, saved: &Saved, _: &Live, again: &SyncEngine, store: &BrowserStore| {
        let (work, ws) = saved.work.as_ref().unwrap();
        let (ghost, head) = (format!("{PIN_TAB}ghost"), head_of(again));
        if store.snapshot().profiles.contains_key(work) {
            let sc = head.scopes.get(&profile_scope(ws)).expect(at);
            assert!(
                !sc.records.contains_key(&ghost) && !sc.base.contains_key(&ghost),
                "{at}"
            );
            let tombs = sc
                .records
                .iter()
                .filter(|(k, r)| k.starts_with(PIN_TAB) && r.v.is_null());
            assert_eq!(tombs.count(), 0, "{at}");
        }
        assert!(
            head.doc
                .profiles
                .values()
                .filter(|l| l.sync_id == *ws)
                .count()
                <= 1,
            "{at}"
        );
    };
    let ws1 = work_sync.clone();
    let crash_step = move |live: &Live| {
        live.a.add_remote_profile(&ws1);
        cycles(&live.a, 1);
    };
    let fail_step = move |live: &Live| {
        live.a.add_remote_profile(&work_sync);
    };
    assert!(every_crash(&saved, &crash_step, &["after"], &check) > 0);
    assert!(every_failure(&saved, &fail_step, &check) > 0);
}

#[test]
#[cfg(unix)]
fn stopping_sync_and_profile_deletion_survive_every_crash_and_write_failure() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (dirs, live, _) = building(false);
    let saved = Saved::capture(dirs, live, None);
    let stop_step = |live: &Live| live.a.stop(false);
    let check_stop = |strict: bool| {
        move |at: &str, saved: &Saved, _: &Live, again: &SyncEngine, _: &BrowserStore| {
            let head = head_of(again);
            let key = saved.dirs[1]
                .path()
                .join(format!("sync-key-{}", saved.device))
                .exists();
            if head.enabled() {
                let unlocked = !strict || again.status().state != SyncState::Locked;
                assert!(key && unlocked, "{at}");
            } else {
                let cleared = !strict || !key;
                assert!(cleared && head.scopes.is_empty(), "{at}");
            }
        }
    };
    assert!(every_crash(&saved, &stop_step, &["after"], &check_stop(true)) > 0);
    assert!(every_failure(&saved, &stop_step, &check_stop(false)) > 0);

    let (dirs, live, work) = building(true);
    let work = work.unwrap();
    let saved = Saved::capture(dirs, live, None);
    let doomed = work.clone();
    let del_step = move |live: &Live| {
        del_profile(&live.a_store, &doomed);
        cycles(&live.a, 2);
    };
    for_each_crash_doc(
        &saved,
        &del_step,
        |probe, _| assert!(!retired_has(&probe.a_store, &work)),
        |k, points, live, _, doc| {
            let linked = doc.is_some_and(|d| d.profiles.contains_key(work.as_str()));
            assert!(
                retired_has(&live.a_store, &work) || !linked,
                "op {k}/{points}"
            );
        },
    );
}

#[test]
#[cfg(unix)]
fn deleting_a_profile_mid_cycle_publishes_no_pin_deletions() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    for during_apply in [false, true] {
        let (_dirs, live, work) = building(true);
        let work = work.unwrap();
        let (a, b, a_st, b_st) = (&live.a, &live.b, &live.a_store, &live.b_store);
        let on_b = b.add_remote_profile(&sync_id(a, &work)).unwrap();
        open_win(b_st, &on_b, None);
        cycles(b, 2);
        assert_eq!(pinned_set(b_st, &on_b).len(), 2);
        if during_apply {
            pin_urls(b_st, b, &on_b, &["https://work-three.example/"]);
            cycles(b, 2);
        }
        let (store, doomed, once) = (a_st.clone(), work.clone(), AtomicBool::new(false));
        let delete: Box<dyn Fn() + Send + Sync> = Box::new(move || {
            if !once.swap(true, Ordering::SeqCst) {
                del_profile(&store, &doomed);
            }
        });
        if during_apply {
            a.inner.lock().writer.wrote_ahead = Some(delete);
        } else {
            a.hooks.lock().snapshot_taken = Some(Arc::from(delete));
        }
        cycles(a, 1);
        a.inner.lock().writer.wrote_ahead = None;
        a.hooks.lock().snapshot_taken = None;
        cycles(a, 1);
        cycles(b, 2);
        assert!(!a_st.snapshot().profiles.contains_key(&work));
        assert_eq!(
            pinned_set(b_st, &on_b).len(),
            if during_apply { 3 } else { 2 }
        );
    }
}

#[test]
fn setup_isolation_marks_and_outlived_cycle_leave_no_old_records() {
    let rig = Rig::new("first-mark");
    rig.m.engine.turn_on(&pstr(rig.folder.path())).unwrap();
    let sm = stored_doc(rig.dir())["sessionMark"]
        .as_str()
        .map(str::to_owned);
    assert_eq!(sm.as_deref(), Some(rig.m.store.snapshot().sync_mark()));

    let (rig, second) = (Rig::new("setup-a"), tmp());
    let (e, st) = (&rig.m.engine, &rig.m.store);
    pin_urls(st, e, &default_profile(), &["https://old.example/"]);
    rig.start();
    let old_dev = rig.m.dev_id();
    e.stop(false);
    e.turn_on(&pstr(second.path())).unwrap();
    assert!(head_of(e).scopes.is_empty());
    rig.m.cycles(2);
    assert!(!has_carried(e, |o| o == old_dev) && head_of(e).scopes.contains_key(APP_SCOPE));

    let (rig, second) = (Rig::started("outlived"), tmp());
    let (e, weak, p2) = (
        &rig.m.engine,
        Arc::downgrade(&rig.m.engine),
        pstr(second.path()),
    );
    e.hooks.lock().vault_taken = Some(Arc::new(move || {
        let Some(eng) = weak.upgrade() else { return };
        let path = p2.clone();
        let h = thread::spawn(move || eng.turn_on(&path).unwrap());
        h.join().unwrap();
    }));
    rig.m.cycles(1);
    e.hooks.lock().vault_taken = None;
    let new_dev = rig.m.dev_id();
    assert!(!has_carried(e, |o| o != new_dev));
}

#[test]
fn join_errors_for_vanished_folder_and_failed_save() {
    use PhraseProblem::*;
    let rig = Rig::started("join-a");
    let words = rig.m.words();
    let (b_dir, disk) = (tmp(), Arc::new(FaultFs::default()));
    let b = engine_fs(b_dir.path(), fresh_store("join-b"), disk.clone(), "Mac B");
    let gone = pstr(&rig.folder.path().join("unplugged-drive"));
    assert_eq!(b.enter_phrase(&gone, &words), Err(FolderMissing));
    assert_eq!(b.enter_phrase(&pstr(tmp().path()), &words), Err(NoData));
    let (before, path) = (head_of(&b).id, pstr(rig.folder.path()));
    disk.fail(true);
    assert!(b.enter_phrase(&path, &words).is_err() && head_of(&b).id == before && !b.enabled());
    let mut entries = fs::read_dir(b_dir.path()).unwrap().flatten();
    assert!(!entries.any(|e| e.file_name().to_string_lossy().starts_with("sync-key-")));
    disk.fail(false);
    b.enter_phrase(&path, &words).unwrap();
    assert!(b.enabled());
}

#[test]
fn stop_races_unconfirmed_flushes_and_stubborn_keys() {
    let rig = Rig::started("race-stop");
    let (e, key, weak) = (&rig.m.engine, rig.key(), Arc::downgrade(&rig.m.engine));
    e.hooks.lock().retired = Some(Arc::new(move || {
        let Some(racer) = weak.upgrade() else { return };
        thread::spawn(move || {
            for _ in 0..20 {
                racer.doc.lock().types.insert("history".into(), false);
                racer.save();
            }
        })
        .join()
        .unwrap();
    }));
    e.stop(false);
    for _ in 0..5 {
        e.save();
    }
    let doc = stored_doc(rig.dir());
    assert!(!e.enabled() && doc["enabled"] == Value::Bool(false) && !key.exists());
    assert!(doc["types"]["history"] == Value::Bool(false) && head_of(e).setup.is_none());

    let rig = Rig::started("cold-stop");
    let (key, stop) = (rig.key(), [SyncChoice::Stop]);
    rig.m.engine.shutdown();
    rig.disk.fail(true);
    rig.write_choices(rig.disk.clone(), &stop, false);
    assert!(key.exists() && stored_doc(rig.dir())["enabled"] == Value::Bool(true));
    rig.disk.fail(false);
    rig.write_choices(rig.disk.clone(), &stop, true);
    assert!(!key.exists() && stored_doc(rig.dir())["enabled"] == Value::Bool(false));

    let rig = Rig::started("unsynced-stop");
    let (e, key) = (&rig.m.engine, rig.key());
    rig.disk.failing_dirs.store(true, Ordering::Release);
    assert!(e.stop_checked(false).is_err() && key.exists());
    rig.disk.failing_dirs.store(false, Ordering::Release);
    if head_of(e).enabled() {
        assert!(e.enabled());
        e.stop_checked(false).unwrap();
    } else {
        e.save();
    }
    e.shutdown();
    assert!(!rig.reopen(fresh_store("unsynced-stop-2")).enabled() && !key.exists());

    let (folder, dir) = (tmp(), tmp());
    let ks = Box::new(TestKeys {
        keys: FileKeyStore::new(dir.path()),
        watch: None,
    });
    let st = fresh_store("stubborn");
    let a = engine_on(dir.path(), st, Arc::new(RealFs), ks, "Mac A");
    a.turn_on(&pstr(folder.path())).unwrap();
    cycles(&a, 2);
    let key = key_path(dir.path(), &a);
    a.stop(false);
    assert!(key.exists());
    a.shutdown();
    let st2 = fresh_store("stubborn-2");
    assert!(!open_engine(dir.path(), st2, "Mac A").enabled() && !key.exists());

    let rig = Rig::started("stop-twice");
    let (e, cf) = (&rig.m.engine, &rig.disk.failing_current_flush);
    cf.store(true, Ordering::Release);
    assert!(e.stop_checked(false).is_err() && !e.enabled() && e.stop_checked(false).is_err());
    cf.store(false, Ordering::Release);
    if e.enabled() {
        e.stop_checked(false).unwrap();
    }
    assert!(e.stop_checked(false).is_ok());

    let rig = Rig::started("overlap-stop");
    let (e, second) = (&rig.m.engine, Arc::new(parking_lot::Mutex::new(None)));
    let (weak, slot, disk) = (Arc::downgrade(e), second.clone(), rig.disk.clone());
    e.hooks.lock().retired = Some(Arc::new(move || {
        let Some(eng) = weak.upgrade() else { return };
        disk.fail(true);
        *slot.lock() = Some(thread::spawn(move || eng.stop_checked(false)));
        thread::sleep(std::time::Duration::from_millis(100));
    }));
    let first = e.stop_checked(false);
    let second = second.lock().take().unwrap().join().unwrap();
    rig.disk.fail(false);
    assert!(first.is_err() && e.enabled() && second.is_err());
}

#[test]
fn waiting_chain_cleanups_protect_active_data_and_clean_old_setups() {
    let move_away_stop_return = |rig: &Rig| {
        let folder = rig.folder.path().join("Ardia Sync");
        let away = rig.folder.path().join("moved away");
        let path = rig.m.turn_on_dir(&folder);
        let (words, old_chain) = (rig.m.words(), rig.chain_in(&folder));
        fs::rename(&folder, &away).unwrap();
        rig.m.engine.stop(true);
        assert!(!rig.m.engine.enabled());
        fs::rename(&away, &folder).unwrap();
        (folder, path, words, old_chain)
    };

    let rig = Rig::new("rejoin-a");
    let (folder, path, words, _) = move_away_stop_return(&rig);
    rig.m.engine.enter_phrase(&path, &words).unwrap();
    rig.m.cycles(2);
    assert!(super::vault::has_sync_data(&folder) && rig.m.engine.enabled());
    assert!(rig.m.engine.keys.keys().is_some());
    rig.m.engine.shutdown();
    let again = open_engine(rig.dir(), fresh_store("rejoin-a2"), "Mac A");
    cycles(&again, 1);
    assert!(super::vault::has_sync_data(&folder) && again.status().state != SyncState::Locked);

    let rig = Rig::new("two-chains");
    let (folder, _, _, old_chain) = move_away_stop_return(&rig);
    rig.m.turn_on_dir(&folder);
    let new_chain = rig.chain_in(&folder);
    assert!(old_chain != new_chain && new_chain.exists() && !old_chain.exists());

    let rig = Rig::started("launch-cleanup");
    let chain = rig.queue_active_delete_chain();
    let again = open_engine(rig.dir(), fresh_store("launch-cleanup-2"), "Mac A");
    assert!(again.enabled() && chain.exists());

    let rig = Rig::started("quit-cleanup");
    let chain = rig.queue_active_delete_chain();
    let ch = [SyncChoice::Type("history".into(), false)];
    rig.write_choices(Arc::new(RealFs), &ch, true);
    assert!(chain.exists() && stored_doc(rig.dir())["types"]["history"] == Value::Bool(false));
}

#[test]
#[cfg(unix)]
fn replayed_choices_stale_reloads_and_profile_effects() {
    let off = Value::Bool(false);
    let disable_history = |d: &Path| {
        edit_stored_doc(d, |doc| {
            doc.types.insert("history".into(), false);
        });
    };
    let assert_both_off = |d: &Path| {
        let s = stored_doc(d);
        assert!(s["types"]["bookmarks"] == off && s["types"]["history"] == off);
    };

    let rig = Rig::new("acks");
    let work = create_profile(&rig.m.store, "Work");
    rig.start();
    del_profile(&rig.m.store, &work);
    assert!(retired_has(&rig.m.store, &work));
    rig.disk.fail(true);
    rig.m.cycles(3);
    assert!(retired_has(&rig.m.store, &work));
    rig.disk.fail(false);
    rig.m.cycles(3);
    assert!(!retired_has(&rig.m.store, &work));
    assert!(
        stored_doc(rig.dir())["profiles"]
            .get(work.as_str())
            .is_none()
    );

    let rig = Rig::started("stale-rebase");
    owe_app_rebase(&rig.m.engine);
    disable_history(rig.dir());
    rig.m.engine.save();
    let inner = rig.m.engine.inner.lock();
    assert!(inner.scopes[APP_SCOPE].rebase.is_some());
    let doc_r = !super::session_marks::rebase_scopes(&inner.doc.lock()).is_empty();
    let head = inner.writer.head().unwrap();
    assert!(doc_r || head.scopes[APP_SCOPE].rebase.is_some());
    drop(inner);

    let rig = Rig::started("replay-a");
    disable_history(rig.dir());
    rig.m.engine.set_type_synced("bookmarks", false);
    rig.m.cycles(2);
    assert_both_off(rig.dir());

    let rig = Rig::new("readd-keep");
    let work = create_profile(&rig.m.store, "Work");
    rig.start();
    let (ws, sess) = (
        sync_id(&rig.m.engine, &work),
        without(&rig.m.store.snapshot(), &work),
    );
    rig.m.engine.shutdown();
    let a = rig.reopen(store_of(sess, "readd-keep-2"));
    cycles(&a, 1);
    rig.disk.fail(true);
    a.edit_doc(|doc, _| doc.types.insert("bookmarks".into(), false) != Some(false));
    rig.disk.fail(false);
    disable_history(rig.dir());
    let _ = a.add_remote_profile(&ws);
    a.save();
    assert_both_off(rig.dir());

    let (store, dir) = (fresh_store("replay-add"), tmp());
    let work = create_profile(&store, "Work");
    let side = create_profile(&store, "Side");
    let host = super::host::SyncHost::detached(store.clone());
    let keys = Arc::new(FileKeyStore::new(dir.path()));
    let ks = Arc::new(super::keys::KeyState::default());
    let outside = EngineOutside::new(host, keys, ks, Arc::new(PlainFolders), dir.path());
    let details = serde_json::json!({
        "name": "Side", "color": "blue", "shareWith": work.as_str(), "topApps": false, "openTabs": true,
    });
    let profile = side.as_str().to_owned();
    let eff = Effect::CreateProfile {
        profile,
        sync_id: "S".into(),
        details,
    };
    assert_eq!(outside.run(&eff, true), store::EffectOutcome::Done);
    let state = store.snapshot();
    assert!(state.profiles[&side].data_id.is_some() && state.profiles[&side].sync_tabs);

    let doc = |enabled: bool, retire: bool| {
        let mut extra = serde_json::Map::new();
        if retire {
            extra.insert("tabsRetire".into(), Value::Bool(true));
        }
        let mut d = SyncDoc::default();
        let link = ProfileLink {
            sync_id: "S".into(),
            enabled,
            extra,
        };
        d.profiles.insert("p".into(), link);
        d
    };
    let replay = super::commits::replay_edits;
    let out = replay(&doc(true, false), &doc(false, false), &doc(true, true));
    let m = &out.profiles["p"];
    assert!(!m.enabled && m.extra.get("tabsRetire") == Some(&Value::Bool(true)));
    let empty = SyncDoc::default();
    assert!(
        replay(&doc(true, false), &doc(false, false), &empty)
            .profiles
            .is_empty()
    );
}
