use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::sync_api::SyncState;
use ardia_state::{BrowserState, BrowserStore, ProfileId};
use serde_json::Value;
use tempfile::TempDir;

use super::adapters::DeviceDetails;
use super::adapters::pinned::PIN_TAB;
use super::crash_tests::{FaultFs, edit_stored_doc, stored_doc};
use super::keys::FileKeyStore;
use super::session_marks::session_mark;
use super::store::codec::LOCK;
use super::store::{Durable, RealFs, store_root};
use super::tests::{Mac, counted, mac, mac_with_fs, open_engine, open_win, tmp};
use super::vault::PlainFolders;
use super::{APP_SCOPE, SyncEngine, profile_scope};

pub(super) fn store_of(state: BrowserState, launch: &str) -> Arc<BrowserStore> {
    Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(launch)))
}

pub(super) fn fresh_state() -> BrowserState {
    BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        1_795_000_000_000,
    )
}

pub(super) fn default_profile() -> ProfileId {
    ProfileId::new("default")
}

pub(super) fn cycles(engine: &SyncEngine, n: usize) {
    for _ in 0..n {
        engine.run_cycle_now(false, false);
    }
}

pub(super) fn create_profile(store: &BrowserStore, name: &str) -> ProfileId {
    let act = Action::CreateProfile {
        name: name.to_owned(),
        color: None,
        icon: None,
    };
    store.dispatch(act).unwrap().profile.unwrap()
}

pub(super) fn del_profile(store: &BrowserStore, profile: &ProfileId) {
    let _ = store.dispatch(Action::DeleteProfile {
        profile: profile.clone(),
    });
}

pub(super) fn retired_has(store: &BrowserStore, profile: &ProfileId) -> bool {
    store
        .snapshot()
        .sync_retired()
        .iter()
        .any(|p| p == profile.as_str())
}

pub(super) fn pin_urls(
    store: &BrowserStore,
    engine: &SyncEngine,
    profile: &ProfileId,
    urls: &[&str],
) {
    for url in urls {
        let before = store.snapshot();
        let win = open_win(store, profile, Some(url));
        let s = store.snapshot();
        let tab = s.windows[&win]
            .tab_ids
            .iter()
            .find(|id| s.tabs[*id].url == *url)
            .cloned()
            .unwrap();
        store
            .dispatch(Action::SetPin {
                tab,
                pin: Some(TabPin::Row),
            })
            .unwrap();
        engine.note_pin_choices(&before, &store.snapshot());
    }
}

pub(super) fn pinned_set(store: &BrowserStore, profile: &ProfileId) -> BTreeSet<String> {
    let s = store.snapshot();
    let mut urls: BTreeSet<String> = s
        .tabs
        .values()
        .filter(|t| &t.profile_id == profile && t.pin.is_some())
        .map(|t| t.pinned_url.clone().unwrap_or_else(|| t.url.clone()))
        .collect();
    if let Some(p) = s.persisted.parked_pins.get(profile) {
        urls.extend(p.tabs.iter().map(|t| t.snapshot.url.clone()));
    }
    urls
}

pub(super) fn insert_ghost_pin(engine: &SyncEngine, scope: &str, with_base: bool) {
    let mut inner = engine.inner.lock();
    let stale = inner.scopes.entry(scope.to_owned()).or_default();
    let key = format!("{PIN_TAB}ghost");
    let rec = ardia_state::sync_engine::scope::SyncRecord {
        h: "0000000000001-0000-ghost".into(),
        v: serde_json::json!({"u": "https://ghost.example/"}),
        o: ("ghost".into(), 1),
    };
    stale.records.insert(key.clone(), rec);
    if with_base {
        stale
            .base
            .insert(key, "{\"u\":\"https://ghost.example/\"}".into());
    }
}

pub(super) fn owe_app_rebase(engine: &SyncEngine) {
    let mut inner = engine.inner.lock();
    let names = vec![APP_SCOPE.to_owned()];
    let super::Inner { doc, scopes, .. } = &mut *inner;
    super::session_marks::owe_rebase(&mut doc.lock(), scopes, &names);
}

pub(super) fn key_path(dir: &Path, engine: &SyncEngine) -> PathBuf {
    dir.join(format!(
        "sync-key-{}",
        engine.doc.lock().device_id.as_deref().unwrap()
    ))
}

pub(super) fn without(session: &BrowserState, profile: &ProfileId) -> BrowserState {
    let mut s = session.clone();
    Arc::make_mut(&mut s.profiles).shift_remove(profile);
    Arc::make_mut(&mut s.profile_order).retain(|p| p != profile);
    Arc::make_mut(&mut s.tabs).retain(|_, t| &t.profile_id != profile);
    Arc::make_mut(&mut s.windows).retain(|_, w| &w.profile_id != profile);
    Arc::make_mut(&mut s.window_order).retain(|w| s.windows.contains_key(w));
    Arc::make_mut(&mut s.focus_order).retain(|w| s.windows.contains_key(w));
    s
}

fn urls(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| (*s).to_owned()).collect()
}

fn shut_down(engine: &SyncEngine, wait: Duration) -> Result<(), String> {
    let again = engine.quitting.load(Ordering::Acquire);
    let s = engine.shutdown_by(Instant::now() + wait);
    if s.finished && (s.succeeded || again) {
        return Ok(());
    }
    let msg = format!(
        "the engine didn't shut down cleanly within {wait:?}: settled and closed its store {}, saved its state {}, so its sync store may still be open",
        s.finished, s.succeeded
    );
    Err(msg)
}

fn reopened(engine: &SyncEngine) -> Result<(), String> {
    let st = engine.status();
    if st.state != SyncState::Stalled {
        return Ok(());
    }
    let why = st.error.as_deref().unwrap_or("no reason given");
    Err(format!(
        "the relaunched engine stalled opening its saved sync state: {why}"
    ))
}

fn session(m: &Mac) -> BrowserState {
    (*m.store.snapshot()).clone()
}

fn relaunch(m: &mut Mac, sess: BrowserState, launch: &str) {
    shut_down(&m.engine, super::QUIT_WAIT).unwrap_or_else(|w| panic!("{}: {w}", m.name));
    m.store = store_of(sess, launch);
    m.engine = open_engine(m.data.path(), m.store.clone(), &m.name);
    reopened(&m.engine).unwrap_or_else(|w| panic!("{}: {w}", m.name));
}

fn join(m: &Mac, path: &str, words: &str) {
    m.engine.enter_phrase(path, words).unwrap();
    m.cycles(2);
}

fn pinned(m: &Mac, p: &ProfileId) -> Vec<String> {
    pinned_set(&m.store, p).into_iter().collect()
}

fn sync_id(m: &Mac, p: &ProfileId) -> Option<String> {
    let d = m.engine.doc.lock();
    d.profiles.get(p.as_str()).map(|l| l.sync_id.clone())
}

fn pin_tombstones(m: &Mac) -> usize {
    let inner = m.engine.inner.lock();
    let recs = inner.scopes.values().flat_map(|s| s.records.iter());
    recs.filter(|(k, r)| k.starts_with(PIN_TAB) && r.v.is_null())
        .count()
}

fn has_remote(m: &Mac, name: &str) -> bool {
    m.engine
        .published()
        .view
        .remote_profiles
        .iter()
        .any(|p| p.name == name)
}

fn links_to(m: &Mac, sid: &str) -> Vec<String> {
    let d = m.engine.doc.lock();
    d.profiles
        .iter()
        .filter(|(_, l)| l.sync_id == sid)
        .map(|(id, _)| id.clone())
        .collect()
}

fn work_mac(name: &str) -> (TempDir, Mac, ProfileId, String, String) {
    let (folder, a) = (tmp(), mac(name));
    let work = create_profile(&a.store, "Work");
    let path = a.turn_on_dir(folder.path());
    let work_sync = sync_id(&a, &work).unwrap();
    (folder, a, work, work_sync, path)
}

fn missing_work(prefix: &str, cycle_after: bool) -> (TempDir, Mac, ProfileId, String) {
    let (folder, mut a, work, work_sync, _) = work_mac(&format!("{prefix}-a"));
    let without_work = without(&session(&a), &work);
    relaunch(&mut a, without_work, &format!("{prefix}-2"));
    if cycle_after {
        a.cycles(1);
    }
    (folder, a, work, work_sync)
}

#[test]
#[cfg(unix)]
fn missing_and_readded_profiles_preserve_or_replace_links_cleanly() {
    let _started = ardia_telemetry::test_client::start(true);
    counted("sync_profiles_missing_here");
    let (_f, mut a, work, work_sync, _) = work_mac("missing-a");
    let full = session(&a);
    relaunch(&mut a, without(&full, &work), "missing-2");
    assert_eq!(counted("sync_profiles_missing_here"), 1);
    a.cycles(1);
    let saved_id = stored_doc(a.data.path())["profiles"][work.as_str()]["syncId"]
        .as_str()
        .map(str::to_owned);
    assert!(saved_id.as_deref() == Some(work_sync.as_str()) && has_remote(&a, "Work"));
    assert_eq!(a.engine.published().view.remote_profiles.len(), 1);
    let mut back = full;
    let mark = a.store.snapshot().sync_mark().to_owned();
    Arc::make_mut(&mut back.persisted)
        .extra
        .insert("syncMark".into(), Value::String(mark));
    relaunch(&mut a, back, "missing-3");
    a.cycles(1);
    assert!(
        sync_id(&a, &work).as_deref() == Some(work_sync.as_str())
            && a.engine.published().view.remote_profiles.is_empty()
    );

    let (_f, a, work, work_sync) = missing_work("readd", true);
    assert_eq!(a.engine.add_remote_profile(&work_sync), Some(work.clone()));
    assert_eq!(
        stored_doc(a.data.path())["profiles"][work.as_str()]["syncId"].as_str(),
        Some(work_sync.as_str())
    );

    let (_f, mut a, work, work_sync, _) = work_mac("fallback-a");
    let mut sess = without(&session(&a), &work);
    Arc::make_mut(&mut sess.persisted)
        .orphaned_profile_data
        .push(work.as_str().to_owned());
    relaunch(&mut a, sess, "fallback-2");
    let added = a.engine.add_remote_profile(&work_sync).unwrap();
    assert!(added != work && links_to(&a, &work_sync) == urls(&[added.as_str()]));
    a.cycles(1);
    assert_eq!(links_to(&a, &work_sync), urls(&[added.as_str()]));

    let (_f, a, work, _, _) = work_mac("deleted-a");
    del_profile(&a.store, &work);
    a.cycles(1);
    assert!(a.engine.doc.lock().profiles.get(work.as_str()).is_none() && has_remote(&a, "Work"));
}

#[test]
#[cfg(unix)]
fn older_and_legacy_sessions_rebase_without_pin_deletions() {
    let _started = ardia_telemetry::test_client::start(true);
    let me = default_profile();
    let (p1, p2, p3) = (
        "https://one.example/",
        "https://two.example/",
        "https://three.example/",
    );
    let all = urls(&[p1, p3, p2]);

    for (prefix, relaunch_between, cut_short) in [
        ("older", true, false),
        ("same", false, false),
        ("cut", false, true),
    ] {
        let (folder, mut a) = (tmp(), mac(&format!("{prefix}-a")));
        pin_urls(&a.store, &a.engine, &me, &[p1]);
        let path = a.turn_on_dir(folder.path());
        let older = session(&a);
        if relaunch_between {
            let snap = session(&a);
            relaunch(&mut a, snap, &format!("{prefix}-a2"));
        }
        pin_urls(&a.store, &a.engine, &me, &[p2, p3]);
        a.cycles(2);
        assert_eq!(pinned(&a, &me), all);
        if !relaunch_between && !cut_short {
            assert_ne!(a.store.snapshot().sync_mark(), older.sync_mark());
        }
        let b = mac(&format!("{prefix}-b"));
        open_win(&b.store, &me, None);
        join(&b, &path, &a.words());
        b.cycles(2);
        assert_eq!(pinned(&b, &me), all);

        counted("sync_session_rebases");
        if cut_short {
            relaunch(&mut a, older.clone(), &format!("{prefix}-a3"));
            let on_disk = stored_doc(a.data.path());
            let sm = a.store.snapshot().sync_mark().to_owned();
            assert_ne!(on_disk["sessionMark"].as_str(), Some(sm.as_str()));
            relaunch(&mut a, older, &format!("{prefix}-a4"));
            a.cycles(1);
        } else {
            relaunch(&mut a, older, &format!("{prefix}-a3"));
            if relaunch_between {
                assert_eq!(counted("sync_session_rebases"), 1);
            }
            a.cycles(2);
        }
        assert!(pinned(&a, &me) == all && pin_tombstones(&a) == 0);
        b.cycles(1);
        assert_eq!(pinned(&b, &me), all);
    }

    let (folder, mut a) = (tmp(), mac("legacy-a"));
    pin_urls(&a.store, &a.engine, &me, &[p1]);
    a.turn_on_dir(folder.path());
    let mut older = session(&a);
    pin_urls(&a.store, &a.engine, &me, &[p2]);
    a.cycles(2);
    shut_down(&a.engine, super::QUIT_WAIT).unwrap();
    edit_stored_doc(a.data.path(), |doc| {
        doc.extra.shift_remove("sessionMark");
    });
    Arc::make_mut(&mut older.persisted)
        .extra
        .shift_remove("syncMark");
    relaunch(&mut a, older, "legacy-a2");
    assert!(session_mark(&a.engine.doc.lock()).is_some());
    a.cycles(1);
    assert!(pinned(&a, &me) == urls(&[p1, p2]) && pin_tombstones(&a) == 0);
}

#[test]
#[cfg(unix)]
fn readded_profile_sequence_busy_delete_and_shared_data_guards() {
    let (p1, p2) = ("https://one.example/", "https://two.example/");
    let (_f, mut a, work, work_sync, path) = work_mac("queued-a");
    pin_urls(&a.store, &a.engine, &work, &[p1]);
    a.cycles(2);
    let b = mac("queued-b");
    join(&b, &path, &a.words());
    let work_b = b.engine.add_remote_profile(&work_sync).unwrap();
    open_win(&b.store, &work_b, None);
    b.cycles(2);
    assert_eq!(pinned(&b, &work_b), urls(&[p1]));

    let without_work = without(&session(&a), &work);
    relaunch(&mut a, without_work, "queued-a2");
    a.cycles(1);
    assert_eq!(a.engine.add_remote_profile(&work_sync), Some(work.clone()));
    open_win(&a.store, &work, None);
    a.cycles(2);
    assert_eq!(pinned(&a, &work), urls(&[p1]));
    pin_urls(&a.store, &a.engine, &work, &[p2]);
    a.cycles(2);
    b.cycles(2);
    assert_eq!(pinned(&b, &work_b), urls(&[p1, p2]));
    let sc = profile_scope(&work_sync);
    assert!(a.engine.inner.lock().scopes.contains_key(&sc));

    let (_f, mut a, work, work_sync, _) = work_mac("busy-a");
    let (done, finished) = std::sync::mpsc::channel();
    {
        let _busy = a.engine.inner.lock();
        let (store, deleting) = (a.store.clone(), work.clone());
        thread::spawn(move || {
            del_profile(&store, &deleting);
            let _ = done.send(());
        });
        assert!(finished.recv_timeout(Duration::from_secs(2)).is_ok());
    }
    let snap = session(&a);
    relaunch(&mut a, snap, "busy-a2");
    assert_eq!(links_to(&a, &work_sync).len(), 1);
    a.cycles(1);
    assert!(links_to(&a, &work_sync).is_empty() && has_remote(&a, "Work"));
    assert!(retired_has(&a.store, &work));
    a.cycles(1);
    assert!(a.store.snapshot().sync_retired().is_empty());

    for (delete_owner, name) in [(false, "retiring-a"), (true, "owner-a")] {
        let (folder, mut a) = (tmp(), mac(name));
        let st = &a.store;
        let (work, side) = (create_profile(st, "Work"), create_profile(st, "Side"));
        let act = Action::ShareProfileData {
            profile: side.clone(),
            with: work.clone(),
        };
        st.dispatch(act).unwrap();
        a.turn_on_dir(folder.path());
        a.cycles(2);
        let (ws, ss) = (sync_id(&a, &work).unwrap(), sync_id(&a, &side).unwrap());
        let without_side = without(&session(&a), &side);
        relaunch(&mut a, without_side, "shared-a2");
        a.cycles(1);
        let e = &a.engine;
        if delete_owner {
            del_profile(&a.store, &work);
            assert!(e.add_remote_profile(&ss).is_none() && e.add_remote_profile(&ws).is_none());
            assert!(!a.store.snapshot().profiles.contains_key(&work));
        } else {
            assert_eq!(links_to(&a, &ws), urls(&[work.as_str()]));
            e.set_profile_synced(&work, false);
            assert!(e.add_remote_profile(&ws).is_none() && e.add_remote_profile(&ss).is_none());
            assert_eq!(links_to(&a, &ws), urls(&[work.as_str()]));
            assert_eq!(links_to(&a, &ss), urls(&[side.as_str()]));
        }
    }
}

#[test]
#[cfg(unix)]
fn relaunch_diagnostics_unanswered_apply_and_ghost_scope_replacement() {
    let (folder, a) = (tmp(), mac("busy-store-a"));
    a.turn_on_dir(folder.path());
    assert_eq!(reopened(&a.engine), Ok(()));
    let busy_why = {
        let _busy = a.engine.inner.lock();
        shut_down(&a.engine, Duration::from_millis(50)).unwrap_err()
    };
    assert!(
        busy_why.contains("didn't shut down cleanly")
            && busy_why.contains("closed its store false")
    );
    shut_down(&a.engine, super::QUIT_WAIT).unwrap();
    let held = RealFs.lock(&store_root(a.data.path()).join(LOCK)).unwrap();
    let st = store_of(session(&a), "busy-store-a2");
    let rel = open_engine(a.data.path(), st, &a.name);
    let why = reopened(&rel).unwrap_err();
    assert!(why.contains("another copy of Ardia is using this sync state"));
    assert!(why.contains("relaunched engine stalled"));
    drop(held);
    rel.shutdown();

    let (folder, a, b) = (tmp(), mac("unanswered-a"), mac("unanswered-b"));
    let path = a.turn_on_dir(folder.path());
    join(&b, &path, &a.words());
    b.cycles(2);
    let patch = SettingsPatch::new().set("searchEngine", "duckduckgo");
    a.store
        .dispatch(Action::UpdateSettings {
            patch,
            from_sync: false,
        })
        .unwrap();
    a.cycles(2);
    owe_app_rebase(&b.engine);
    b.engine.host.unanswered.store(1_000, Ordering::Release);
    b.cycles(1);
    let has_set_rebase = || {
        let inner = b.engine.inner.lock();
        let r = inner.scopes.get(APP_SCOPE).and_then(|s| s.rebase.as_ref());
        r.is_some_and(|r| r.iter().any(|p| p == "set:"))
    };
    assert!(!has_set_rebase());
    b.engine.host.unanswered.store(0, Ordering::Release);
    b.cycles(1);
    let got = b.store.snapshot().settings.get("searchEngine");
    assert!(got == Some(serde_json::json!("duckduckgo")) && has_set_rebase());

    for run_cycle in [true, false] {
        let (_f, a, work, work_sync) = missing_work(if run_cycle { "whole" } else { "gen" }, false);
        let scope = profile_scope(&work_sync);
        insert_ghost_pin(&a.engine, &scope, false);
        a.engine.save();
        assert_eq!(a.engine.add_remote_profile(&work_sync), Some(work));
        if run_cycle {
            a.cycles(1);
        }
        let crashed = open_engine(a.data.path(), a.store.clone(), &a.name);
        let inner = crashed.inner.lock();
        let ghost = format!("{PIN_TAB}ghost");
        let sc = inner.scopes.get(&scope);
        if run_cycle {
            assert!(!sc.is_some_and(|s| s.records.contains_key(&ghost)));
        } else {
            let back = sc.expect("scope exists");
            assert!(!back.records.contains_key(&ghost) && back.rebase.is_some());
        }
    }
}

#[test]
fn cold_start_and_quit_mark_races_and_failed_stop_save() {
    let (folder, a) = (tmp(), mac("cold-a"));
    a.turn_on_dir(folder.path());
    shut_down(&a.engine, super::QUIT_WAIT).unwrap();
    edit_stored_doc(a.data.path(), |doc| {
        doc.extra.shift_remove("sessionMark");
    });
    let late = SyncEngine::with_parts(
        a.data.path(),
        true,
        a.store.clone(),
        None,
        Box::new(FileKeyStore::new(a.data.path())),
        Arc::new(PlainFolders),
        a.name.clone(),
        DeviceDetails::default(),
    );
    {
        let quit = super::store::shared(a.data.path(), Arc::new(RealFs)).unwrap();
        let mut sync = quit.lock();
        let base = sync.head().id;
        let off = ardia_state::sync::SyncDoc {
            folder: sync.head().doc.folder.clone(),
            ..Default::default()
        };
        sync.stop(base, off, None).unwrap();
        sync.close();
    }
    late.prepare();
    late.save();
    assert_eq!(stored_doc(a.data.path())["enabled"], Value::Bool(false));

    let (folder, disk) = (tmp(), Arc::new(FaultFs::default()));
    let a = mac_with_fs("stop-a", disk.clone());
    a.turn_on_dir(folder.path());
    a.cycles(2);
    a.engine.save();
    let key = key_path(a.data.path(), &a.engine);
    assert!(key.exists());
    disk.fail(true);
    assert!(a.engine.stop_checked(false).is_err() && key.exists() && a.engine.enabled());
    disk.fail(false);
    a.engine.save();
    assert_eq!(stored_doc(a.data.path())["enabled"], Value::Bool(true));
    let shared = super::store::shared(a.data.path(), Arc::new(RealFs)).unwrap();
    let has_recs = shared
        .lock()
        .head()
        .scopes
        .values()
        .any(|s| !s.records.is_empty());
    assert!(has_recs && a.engine.stop_checked(false).is_ok() && !key.exists());
}

#[test]
#[cfg(unix)]
fn remote_profile_edit_and_stop_guards() {
    let (_f, a, _work, ws) = missing_work("remote-guards", true);
    let e = &a.engine;
    assert!(has_remote(&a, "Work"));
    e.stopping.store(true, Ordering::Release);
    assert!(e.add_remote_profile(&ws).is_none() && e.remove_remote_profile_saved(&ws).is_none());
    e.stopping.store(false, Ordering::Release);

    let wanted = Arc::new(AtomicBool::new(true));
    let in_flight = e.remote_edits.lock();
    let (ec, asked, sid) = (e.clone(), wanted.clone(), ws.clone());
    let queued = thread::spawn(move || {
        ec.add_remote_profile_if(&sid, move || asked.load(Ordering::Acquire))
    });
    thread::sleep(Duration::from_millis(100));
    assert!(!queued.is_finished());
    wanted.store(false, Ordering::Release);
    drop(in_flight);
    assert!(queued.join().unwrap().is_none() && has_remote(&a, "Work"));

    let in_flight = e.remote_edits.lock();
    let ec = e.clone();
    let stopping = thread::spawn(move || ec.stop_checked(false));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !e.stopping() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(e.stopping());
    thread::sleep(Duration::from_millis(200));
    assert!(e.enabled() && !stopping.is_finished());
    drop(in_flight);
    stopping.join().unwrap().unwrap();
    assert!(!e.enabled() && e.remove_remote_profile_saved(&ws).is_none());

    let (_f2, a, _work, ws) = missing_work("remote-rm", true);
    assert_eq!(a.engine.remove_remote_profile_saved(&ws), Some(true));
    let gone = a.engine.add_remote_profile(&ws).is_none();
    assert!(gone && !has_remote(&a, "Work"));

    let (_f3, a, _work, ws) = missing_work("remote-doc", true);
    let doc = a.engine.doc.clone();
    assert!(
        a.engine
            .add_remote_profile_if(&ws, || doc.try_lock().is_none())
            .is_some()
    );
}

fn shared_import(m: &Mac, folder: &Path) -> (ProfileId, ProfileId, String, String) {
    let owner = create_profile(&m.store, "Arc Work");
    let side = create_profile(&m.store, "Projects");
    m.store
        .dispatch(Action::ShareProfileData {
            profile: side.clone(),
            with: owner.clone(),
        })
        .unwrap();
    m.turn_on_dir(folder);
    let ws = sync_id(m, &owner).unwrap();
    let ss = sync_id(m, &side).unwrap();
    (owner, side, ws, ss)
}

#[test]
fn stale_share_after_reimport_does_not_lock_the_old_owner() {
    let (folder, a) = (tmp(), mac("import-a"));
    let (owner, side, ws, ss) = shared_import(&a, folder.path());
    del_profile(&a.store, &owner);
    let replacement = create_profile(&a.store, "Arc Work");
    a.cycles(3);
    let state = a.store.snapshot();
    assert_ne!(
        state.engine_profile(&side),
        state.engine_profile(&replacement)
    );
    let remote = a.engine.published().view.remote_profiles;
    assert_eq!(remote.len(), 1);
    assert_eq!(remote[0].sync_id, ws);
    assert!(!remote[0].shared_by_others);
    assert!(a.engine.remove_remote_profile(&ws));
    a.cycles(3);
    assert!(a.engine.published().view.remote_profiles.is_empty());
    let app = &a.engine.inner.lock().scopes[APP_SCOPE];
    assert!(app.records[&format!("share:{ss}")].v.is_null());
    assert!(!app.records[&format!("prof:{ss}")].v.is_null());
    assert_eq!(
        a.store.snapshot().engine_profile(&side),
        state.engine_profile(&side)
    );
}

#[test]
fn stale_share_stops_blocking_only_after_the_other_mac_deletes_its_copy() {
    let (folder, a, b) = (tmp(), mac("import-a"), mac("import-b"));
    let (owner, side, ws, ss) = shared_import(&a, folder.path());
    join(&b, folder.path().to_str().unwrap(), &a.words());
    let blocked = || {
        b.engine
            .published()
            .view
            .remote_profiles
            .into_iter()
            .find(|p| p.sync_id == ws)
            .unwrap()
            .shared_by_others
    };
    assert!(blocked());
    assert!(!b.engine.remove_remote_profile(&ws));
    del_profile(&a.store, &side);
    del_profile(&a.store, &owner);
    a.cycles(3);
    b.cycles(2);
    assert!(!blocked());
    assert!(b.engine.remove_remote_profile(&ws));
    assert!(b.engine.add_remote_profile(&ss).is_none());
    b.cycles(3);
    let remaining = b.engine.published().view.remote_profiles;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].sync_id, ss);
    assert!(!remaining[0].waiting);
    assert!(remaining[0].shares_with.is_none());
    assert!(b.engine.add_remote_profile(&ss).is_some());
}

#[test]
fn stale_share_cleanup_only_targets_the_confirmed_version() {
    use ardia_state::sync_engine::scope::{Adapter, ExtractContext, ScopeState};

    let (folder, a) = (tmp(), mac("import-a"));
    let (_, _, ws, ss) = shared_import(&a, folder.path());
    let mut doc = a.engine.doc.lock().clone();
    let mut scopes = a.engine.inner.lock().scopes.clone();
    let state = a.store.snapshot();
    assert!(super::links::shares_its_data(&doc, &scopes, &state, &ws));
    doc.profiles.clear();
    let share = format!("share:{ss}");
    scopes[APP_SCOPE].records[&format!("prof:{ss}")].v = Value::Null;
    assert!(super::links::mark_removed(&mut doc, &scopes, &state, &ws));
    let mut cycle = a.engine.context(&a.engine.inner.lock(), "import-a", None);
    cycle.removed_profile_keys = Arc::new(super::links::removed_record_keys(&doc, &scopes, &state));
    let mut adapter = super::adapters::app::SharedDataAdapter::new(&cycle);
    let mut ignores_share = |app: &ScopeState| {
        let extraction = adapter.extract(&ExtractContext::new(app, 0)).unwrap();
        extraction.ignore.unwrap()(&share)
    };
    assert!(!ignores_share(&scopes[APP_SCOPE]));
    let record = &mut scopes[APP_SCOPE].records[&share];
    record.h = "1795000000001-0000-new".into();
    record.v = serde_json::json!({"o": "replacement"});
    assert!(ignores_share(&scopes[APP_SCOPE]));
    assert!(!super::links::removed_record_keys(&doc, &scopes, &state).contains(&share));
}
