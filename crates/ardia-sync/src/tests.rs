use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ardia_state::actions::Action;
use ardia_state::ids::IdGen;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::sync_api::{FolderRecreateResult, PhraseProblem, RemoteTab, SyncState};
use ardia_state::sync_engine::sync_core::{SyncKeys, vault as core_vault};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore, ProfileId, TabId, WindowId};
use serde_json::Value;
use tempfile::{TempDir, tempdir};

use super::adapters::DeviceDetails;
use super::keys::{FileKeyStore, KeyStore};
use super::store::{Durable, RealFs};
use super::vault::{PlainFolders, Ubiquity, Vault};
use super::vault_parallel::NextStep;
use super::{SYNC_FOLDERS_UNSUPPORTED, SyncEngine, SyncPlatformPolicy, TurnOnError};

pub(super) struct Mac {
    pub(super) engine: Arc<SyncEngine>,
    pub(super) store: Arc<BrowserStore>,
    pub(super) data: TempDir,
    pub(super) name: String,
    _quiet: Option<ardia_telemetry::counts::CountingNothing>,
}

pub(super) fn tmp() -> TempDir {
    tempdir().unwrap()
}

pub(super) fn pstr(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub(super) fn fresh_store(launch: &str) -> Arc<BrowserStore> {
    let s = BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        1_795_000_000_000,
    );
    Arc::new(BrowserStore::in_memory(s, IdGen::with_launch(launch)))
}

pub(super) fn engine_on(
    dir: &Path,
    store: Arc<BrowserStore>,
    fs: Arc<dyn Durable>,
    keys: Box<dyn KeyStore>,
    name: &str,
) -> Arc<SyncEngine> {
    let d = DeviceDetails {
        version: Some("0.3.0".into()),
        os: Some("macOS 26.1".into()),
    };
    let e = SyncEngine::with_fs(
        dir,
        true,
        store,
        None,
        keys,
        Arc::new(PlainFolders),
        name.to_owned(),
        d,
        fs,
    );
    e.prepare();
    e
}

pub(super) fn engine_fs(
    dir: &Path,
    st: Arc<BrowserStore>,
    fs: Arc<dyn Durable>,
    name: &str,
) -> Arc<SyncEngine> {
    engine_on(dir, st, fs, Box::new(FileKeyStore::new(dir)), name)
}

pub(super) fn open_engine(data: &Path, store: Arc<BrowserStore>, name: &str) -> Arc<SyncEngine> {
    engine_fs(data, store, Arc::new(RealFs), name)
}

pub(super) fn open_win(store: &BrowserStore, profile: &ProfileId, url: Option<&str>) -> WindowId {
    let act = Action::OpenWindow {
        kind: WindowKind::Main,
        profile: Some(profile.clone()),
        url: url.map(str::to_owned),
        frame: None,
    };
    store.dispatch(act).unwrap().window.unwrap()
}

pub(super) fn mac_with_fs(name: &str, fs: Arc<dyn Durable>) -> Mac {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (data, store) = (tmp(), fresh_store(name));
    let engine = engine_fs(data.path(), store.clone(), fs, name);
    Mac {
        engine,
        store,
        data,
        name: name.to_owned(),
        _quiet,
    }
}

pub(super) fn mac(name: &str) -> Mac {
    mac_with_fs(name, Arc::new(RealFs))
}

fn vault_at(folder: &Path, seed: u8) -> (Arc<SyncKeys>, Vault) {
    let keys = Arc::new(SyncKeys::new(&[seed; 32]));
    (
        keys.clone(),
        Vault::new(folder, keys, Arc::new(PlainFolders)),
    )
}

fn add_tab(m: &Mac, url: &str) -> TabId {
    let win = open_win(&m.store, &ProfileId::new("default"), Some(url));
    m.store.snapshot().windows[&win].tab_ids[0].clone()
}

fn gate() -> (
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
    impl Fn() + Send + Sync + 'static,
) {
    let ((in_tx, entered), (release, out_rx)) =
        (std::sync::mpsc::channel(), std::sync::mpsc::channel());
    let (in_tx, out_rx) = (
        parking_lot::Mutex::new(in_tx),
        parking_lot::Mutex::new(out_rx),
    );
    let enter = move || {
        in_tx.lock().send(()).unwrap();
        let _ = out_rx.lock().recv_timeout(Duration::from_secs(20));
    };
    (entered, release, enter)
}

fn wait_until(cond: impl Fn() -> bool, msg: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < deadline, "{msg}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn cycle(macs: &[&Mac]) {
    for m in macs {
        m.engine.run_cycle_now(false, false);
    }
}

fn folder_files(folder: &Path) -> Vec<PathBuf> {
    let (mut out, mut stack) = (Vec::new(), vec![folder.to_path_buf()]);
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

pub(super) fn counted(field: &str) -> u64 {
    let c = ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref());
    c.get(field).and_then(Value::as_u64).unwrap_or(0)
}

fn chain_of(m: &Mac, folder: &Path) -> PathBuf {
    let entropy = ardia_state::sync_engine::sync_core::phrase::entropy(&m.words()).unwrap();
    folder.join(SyncKeys::new(&*entropy).chain_tag())
}

fn paired() -> (TempDir, Mac, Mac) {
    let (an, bn) = ("Ann’s MacBook Pro", "Office Mac mini");
    let (folder, a, b) = (tmp(), mac(an), mac(bn));
    let path = pstr(folder.path());
    a.engine.turn_on(&path).unwrap();
    a.cycles(1);
    b.engine.enter_phrase(&path, &a.words()).unwrap();
    cycle(&[&b, &a, &b, &a]);
    (folder, a, b)
}

#[cfg(unix)]
fn in_place(
    dir: &Path,
    seed: u8,
    on: &'static str,
    f: impl Fn() + 'static,
) -> (Vault, Result<(), super::vault::NewFolderError>) {
    use super::vault::{IN_PLACE_STEP, RENAME_UNSUPPORTED};
    let (_, vault) = vault_at(dir, seed);
    RENAME_UNSUPPORTED.with(|c| c.set(true));
    IN_PLACE_STEP.with(|h| {
        *h.borrow_mut() = Some(Box::new(move |step| {
            if step == on {
                f();
            }
            Ok(())
        }));
    });
    let res = vault.create_chain_in_new_folder();
    IN_PLACE_STEP.with(|h| *h.borrow_mut() = None);
    RENAME_UNSUPPORTED.with(|c| c.set(false));
    (vault, res)
}

fn id_list<T>(items: &[(String, T)]) -> Vec<&str> {
    items.iter().map(|(id, _)| id.as_str()).collect()
}

impl Mac {
    pub(super) fn words(&self) -> String {
        self.engine.recovery_words().unwrap().join(" ")
    }
    pub(super) fn dev_id(&self) -> String {
        self.engine.doc.lock().device_id.clone().unwrap()
    }
    pub(super) fn turn_on_dir(&self, folder: &Path) -> String {
        let path = pstr(folder);
        self.engine.turn_on(&path).unwrap();
        self.cycles(2);
        path
    }
    pub(super) fn cycles(&self, n: usize) {
        for _ in 0..n {
            self.engine.run_cycle_now(false, false);
        }
    }
    fn state(&self) -> SyncState {
        self.engine.published().status.state
    }
    fn devs(&self) -> usize {
        self.engine.published().view.devices.len()
    }
    fn main_win(&self, profile: &ProfileId) -> WindowId {
        let s = self.store.snapshot();
        s.main_window_for(Some(profile)).cloned().unwrap()
    }
    fn remote_tabs(&self, device: &str) -> Vec<RemoteTab> {
        let list = &self.engine.published().view.remote_tabs[&ProfileId::new("default")];
        list.iter()
            .find(|d| d.device_id == device)
            .map(|d| d.tabs.clone())
            .unwrap_or_default()
    }
    fn open_remote(&self, win: WindowId, dev: &str, url: &str) -> (bool, isize) {
        let before = self.store.snapshot().tabs.len() as isize;
        let flag = super::remote_tab::open(
            &self.engine,
            win,
            ProfileId::new("default"),
            dev.to_owned(),
            url.to_owned(),
        );
        (flag, self.store.snapshot().tabs.len() as isize - before)
    }
}

#[test]
#[cfg(windows)]
fn windows_sync_turns_on_pairs_and_handles_vault_chain_states() {
    use super::vault::{ChainStatus, NewFolderError};
    let root = tmp();
    let sub = |n: &str| root.path().join(n);

    let shared = sub("turn-on");
    fs::create_dir(&shared).unwrap();
    let a = mac("Windows PC");
    let b = mac("Mac Studio");
    let path = pstr(&shared);
    a.engine.turn_on(&path).unwrap();
    assert!(a.engine.enabled());
    let words = a.engine.recovery_words().expect("words").join(" ");
    a.engine.run_cycle_now(false, false);
    b.engine.enter_phrase(&path, &words).unwrap();
    b.engine.run_cycle_now(false, false);
    a.engine.run_cycle_now(false, false);
    assert_eq!(b.engine.published().view.devices.len(), 2);
    assert!(!super::device_name().trim().is_empty());
    assert!(
        super::host::os_label()
            .as_deref()
            .is_some_and(|os| os.starts_with("Windows"))
    );

    let staged = sub("Staged");
    let (keys, vault) = vault_at(&staged, 11);
    let tag = keys.chain_tag();
    let scope = staged.join(tag).join(keys.scope_tag("bookmarks"));
    fs::create_dir_all(&scope).unwrap();
    let rec = keys.scope_tag("record");
    fs::write(scope.join(core_vault::file_name(&rec)), b"sealed").unwrap();
    let tmp_name = format!(".replace-{}", uuid::Uuid::new_v4().simple());
    fs::write(scope.join(tmp_name), b"half written").unwrap();
    vault.delete_chain().unwrap();
    assert!(!staged.join(tag).exists());

    let unplugged = sub("unplugged-drive");
    let (_, vault) = vault_at(&unplugged, 13);
    let kind = vault.local_chain_state().err().map(|e| e.kind());
    assert_eq!(kind, Some(std::io::ErrorKind::NotFound));
    assert!(!vault.chain_exists() && vault.status() == ChainStatus::Unavailable);
    fs::create_dir_all(&unplugged).unwrap();
    assert!(matches!(vault.local_chain_state(), Ok(false)));

    let locked = sub("Locked");
    let (keys, vault) = vault_at(&locked, 9);
    let chain = locked.join(keys.chain_tag());
    fs::create_dir_all(&chain).unwrap();
    assert_eq!(vault.status(), ChainStatus::Ok);
    let icacls = |args: &[&str]| {
        std::process::Command::new("icacls")
            .arg(&chain)
            .args(args)
            .status()
            .unwrap()
    };
    assert!(icacls(&["/deny", "*S-1-1-0:(RX)"]).success());
    let st = vault.status();
    let (ex, loc) = (vault.chain_exists(), vault.local_chain_state());
    let _ = icacls(&["/remove:d", "*S-1-1-0"]);
    assert!(st == ChainStatus::Unavailable && ex && loc.is_err());
    fs::remove_dir(&chain).unwrap();
    assert_eq!(vault.status(), ChainStatus::Missing);

    let fresh = sub("Fresh");
    let (keys, vault) = vault_at(&fresh, 7);
    vault.create_chain_in_new_folder().unwrap();
    assert!(fresh.join(keys.chain_tag()).is_dir());
    let mut dirs = fs::read_dir(root.path()).unwrap().flatten();
    assert!(!dirs.any(|e| e.file_name().to_string_lossy().starts_with(".ardia-vault-")));
    assert!(vault.create_chain_in_new_folder() == Err(NewFolderError::Exists));
}

#[test]
fn pin_choices_off_and_edit_clock_locking() {
    use std::sync::Barrier;
    let pin_tile = |m: &Mac| {
        let tab = add_tab(m, "https://a.example/");
        let before = m.store.snapshot();
        let act = Action::SetPin {
            tab,
            pin: Some(TabPin::TILE),
        };
        m.store.dispatch(act).unwrap();
        (before, m.store.snapshot())
    };

    let off = mac("pc-off");
    assert!(!off.engine.enabled());
    let (before, after) = pin_tile(&off);
    off.engine.note_pin_choices(&before, &after);
    let snap = off.store.snapshot();
    let map = snap.persisted.pin_choices.get("default");
    assert!(
        map.and_then(Value::as_object)
            .is_some_and(|m| !m.is_empty())
    );

    let locked = mac("pc-lock");
    locked.engine.doc.lock().device_id = Some("pc-lock-device".into());
    let (before, after) = pin_tile(&locked);
    let (clock_held, holds_doc) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let (b1, b2) = (clock_held.clone(), holds_doc.clone());
    locked.engine.hooks.lock().edit_clock_held = Some(Arc::new(move || {
        b1.wait();
        b2.wait();
    }));
    let engine = locked.engine.clone();
    let pinning = thread::spawn(move || engine.note_pin_choices(&before, &after));
    clock_held.wait();
    let doc = locked.engine.doc.lock();
    holds_doc.wait();
    let clock = &locked.engine.edit_clock;
    let reached = clock.try_lock_for(Duration::from_secs(5)).is_some();
    drop(doc);
    pinning.join().unwrap();
    locked.engine.hooks.lock().edit_clock_held = None;
    assert!(reached);
}

#[test]
fn sync_settings_never_wait_for_cycle_or_lose_to_stale_publication() {
    let hist = |m: &Mac| {
        let d = m.engine.doc.lock().types.get("history").copied();
        (d, m.engine.published().types.get("history").copied())
    };
    let settle = |m: &Mac| wait_until(|| !m.engine.setting_edits.lock().draining, "setting");

    let a = mac("Settings Mac");
    let (entered, release, enter) = gate();
    let e = a.engine.clone();
    let running = thread::spawn(move || {
        let _inner = e.inner.lock();
        enter();
    });
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let started = Instant::now();
    for on in [false, true, false] {
        a.engine.queue_type_synced("history", on);
    }
    assert!(started.elapsed() < Duration::from_secs(1));
    let (doc_h, pub_h) = hist(&a);
    assert!(pub_h == Some(false) && doc_h != Some(false));
    release.send(()).unwrap();
    running.join().unwrap();
    settle(&a);
    assert_eq!(hist(&a), (Some(false), Some(false)));

    let b = mac("Publishing Mac");
    let (entered, release, enter) = gate();
    b.engine.hooks.lock().publication_built = Some(Arc::new(enter));
    let e = b.engine.clone();
    let stale = thread::spawn(move || e.publish(None));
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    b.engine.queue_type_synced("history", false);
    settle(&b);
    assert_eq!(b.engine.doc.lock().types.get("history"), Some(&false));
    release.send(()).unwrap();
    stale.join().unwrap();
    assert_eq!(b.engine.published().types.get("history"), Some(&false));
}

#[test]
fn two_macs_pair_through_a_temporary_folder_and_send_a_tab() {
    use ardia_state::sync_engine::sync_core::{PhraseError, phrase};
    let (an, bn) = ("Ann’s MacBook Pro", "Office Mac mini");
    let (folder, a, b) = (tmp(), mac(an), mac(bn));
    let path = pstr(folder.path());

    a.engine.turn_on(&path).unwrap();
    assert_eq!(a.state(), SyncState::Starting);
    a.cycles(1);
    assert_eq!(a.state(), SyncState::Updated);
    let words = a.engine.recovery_words().unwrap();
    assert_eq!(words.len(), 24);

    let swapped = (1..words.len())
        .map(|i| {
            let mut s = words.clone();
            s.swap(0, i);
            s.join(" ")
        })
        .find(|s| matches!(phrase::entropy(s), Err(PhraseError::Checksum)))
        .unwrap();
    let mut unknown = words.clone();
    unknown[3] = "qqqqzz".into();
    let (empty, bad_word) = (tmp(), PhraseProblem::UnknownWord("qqqqzz".into()));
    let empty_path = pstr(empty.path());
    for (dir, p, err) in [
        (
            &path,
            phrase::phrase(&[5u8; 32]).to_string(),
            PhraseProblem::Mismatch,
        ),
        (&path, swapped, PhraseProblem::Checksum),
        (&path, words[..23].join(" "), PhraseProblem::WordCount(23)),
        (&path, unknown.join(" "), bad_word),
        (&empty_path, words.join(" "), PhraseProblem::NoData),
    ] {
        assert_eq!(b.engine.enter_phrase(dir, &p), Err(err));
    }

    let numbered: String = words
        .iter()
        .enumerate()
        .map(|(i, w)| format!("{}. {}\n", i + 1, w.to_uppercase()))
        .collect();
    b.engine.enter_phrase(&path, &numbered).unwrap();
    assert!(b.engine.published().joining);

    cycle(&[&b, &a, &b, &a]);
    let (av, bv) = (a.engine.published(), b.engine.published());
    assert!(!bv.joining && av.view.devices.len() == 2 && bv.view.devices.len() == 2);
    assert!(av.view.devices[0].current && av.view.devices[0].name == "Ann’s MacBook Pro");
    assert_eq!(av.view.devices[1].version.as_deref(), Some("0.3.0"));
    let a_sid = a.engine.doc.lock().profiles["default"].sync_id.clone();
    assert_eq!(a_sid, b.engine.doc.lock().profiles["default"].sync_id);

    let b_id = bv.device_id.unwrap();
    let targets = &av.view.send_targets[&ProfileId::new("default")];
    assert!(targets.len() == 1 && targets[0].id == b_id && targets[0].name == "Office Mac mini");

    let sent = "https://example.com/sent";
    assert!(a.engine.send_tab(&add_tab(&a, sent), &b_id));
    let before = b.store.snapshot().tabs.len();
    cycle(&[&a, &b]);
    let after = b.store.snapshot();
    assert!(after.tabs.len() == before + 1 && after.tabs.values().any(|t| t.url == sent));
    cycle(&[&b, &a, &b]);
    assert_eq!(b.store.snapshot().tabs.len(), before + 1);

    let keys = Arc::new(SyncKeys::new(&*phrase::entropy(&words.join(" ")).unwrap()));
    let vault = Vault::new(folder.path(), keys, Arc::new(PlainFolders));
    assert!(vault.chain_exists());
    let secrets = ["example.com", an, bn, "default"];
    for file in folder_files(folder.path()) {
        let bytes = fs::read(&file).unwrap();
        assert!(&bytes[..4] == b"NNS1" && (bytes.len() - 4 - 12 - 16) % 1024 == 0);
        let text = String::from_utf8_lossy(&bytes);
        assert!(secrets.iter().all(|s| !text.contains(s)), "{file:?}");
        let name = file.file_name().unwrap().to_string_lossy();
        let ok = matches!(core_vault::classify(&name), core_vault::Name::File(_));
        assert!(ok, "{name}");
    }

    b.engine.stop(false);
    assert!(b.state() == SyncState::Off && !b.engine.enabled());
    a.cycles(1);
    assert_eq!(a.devs(), 1);
    a.engine.stop(true);
    assert!(!vault.chain_exists());
}

#[test]
fn restart_missing_key_unusable_folder_and_missing_chain_recovery() {
    {
        let (unusable, file) = (mac("Unusable"), tempfile::NamedTempFile::new().unwrap());
        let res = unusable.engine.turn_on(&pstr(&file.path().join("x")));
        assert!(matches!(res, Err(TurnOnError::Folder(_))));
        assert!(unusable.engine.recovery_words().is_none() && !unusable.engine.enabled());
        let kc = TurnOnError::Keychain(super::SECRET_STORE.to_owned()).text();
        assert!(kc.ends_with(&format!("in {}.", super::SECRET_STORE)));

        let (folder, a) = (tmp(), mac("Mac A"));
        a.turn_on_dir(folder.path());
        let app_recs = |e: &SyncEngine| e.inner.lock().scopes["app"].records.clone();
        let records = app_recs(&a.engine);
        assert!(records.keys().any(|k| k.starts_with("dev:")));
        a.engine.shutdown();
        let again = open_engine(a.data.path(), a.store.clone(), "Mac A");
        assert!(
            app_recs(&again) == records && again.published().status.state == SyncState::Starting
        );
        let dev = again.doc.lock().device_id.clone().unwrap();
        fs::remove_file(a.data.path().join(format!("sync-key-{dev}"))).unwrap();
        let locked = open_engine(a.data.path(), a.store.clone(), "Mac A");
        let st = locked.published().status;
        let locked_msg = format!(
            "Enter your recovery phrase to keep syncing on this {}.",
            super::COMPUTER
        );
        assert!(st.state == SyncState::Locked && st.error.as_deref() == Some(locked_msg.as_str()));
    }

    let _started = ardia_telemetry::test_client::start(true);
    counted("sync_chain_missing_cycles");
    let (pair_dir, _a, b) = paired();
    let (chain, aside) = (chain_of(&b, pair_dir.path()), pair_dir.path().join("aside"));
    fs::rename(&chain, &aside).unwrap();
    let words = b.engine.recovery_words();
    b.cycles(2);
    let view = b.engine.published();
    assert_eq!(view.status.state, SyncState::Stalled);
    let msg = format!(
        "This device is out of sync. Sync may have been reset from another device, or the sync folder hasn’t finished syncing. Everything on this {} is kept, and sync carries on once its data is back. To set sync up again, choose Stop Syncing.",
        super::COMPUTER
    );
    assert_eq!(view.status.error.as_deref(), Some(msg.as_str()));
    assert!(view.enabled && view.view.data_missing && !chain.exists());
    assert!(b.engine.recovery_words() == words && view.view.devices.len() == 2);
    assert_eq!(counted("sync_chain_missing_cycles"), 1);
    b.engine.shutdown();
    let again = open_engine(b.data.path(), b.store.clone(), "B");
    again.run_cycle_now(false, false);
    assert_eq!(counted("sync_chain_missing_cycles"), 0);
    fs::rename(&aside, &chain).unwrap();
    again.run_cycle_now(false, false);
    let view = again.published();
    assert!(view.status.state == SyncState::Updated && !view.view.data_missing);
    assert_eq!(counted("sync_chain_returns"), 1);
}

#[test]
fn vanished_folder_recreate_and_returning_folder_guards() {
    let _started = ardia_telemetry::test_client::start(true);
    counted("sync_folder_unavailable");
    let root = tmp();
    let vanish = |name: &str, dir: &Path, reps: usize| {
        let m = mac(name);
        m.engine.turn_on(&pstr(dir)).unwrap();
        m.cycles(reps);
        fs::remove_dir_all(dir).unwrap();
        m.cycles(reps);
        m
    };

    let folder = root.path().join("Ardia Sync");
    let a = vanish("Recreating A", &folder, 2);
    let view = a.engine.published();
    assert_eq!(view.status.state, SyncState::Offline);
    let msg = "The sync folder is missing. Reconnect its drive, wait for it to finish syncing, or recreate it to resume syncing.";
    assert_eq!(view.status.error.as_deref(), Some(msg));
    use ardia_state::sync_api::status_line;
    let line = status_line(view.status.state, None, 0, |_| String::new(), false);
    assert_eq!(line, "Sync folder unavailable");
    assert_eq!(counted("sync_folder_unavailable"), 1);
    assert_eq!(a.engine.recreate_folder(), FolderRecreateResult::Recreated);
    assert_eq!(counted("sync_folder_recreates"), 1);
    assert!(chain_of(&a, &folder).is_dir() && a.state() == SyncState::Updated);
    assert!(!super::reseeding(&a.engine.doc.lock()));
    let b = mac("Recreating B");
    b.engine.enter_phrase(&pstr(&folder), &a.words()).unwrap();
    b.cycles(2);
    let b_devs = b.engine.published().view.devices;
    assert!(b_devs.iter().any(|d| d.name == "Recreating A"));
    assert_eq!(a.engine.recreate_folder(), FolderRecreateResult::Existing);

    let r_folder = root.path().join("Returning Sync");
    let r = vanish("Returning", &r_folder, 1);
    fs::create_dir(&r_folder).unwrap();
    fs::write(r_folder.join(".DS_Store"), b"x").unwrap();
    let reseed = || r.engine.doc.lock().extra.get(super::RESEED_SCOPES).cloned();
    let before = reseed();
    assert_eq!(r.engine.recreate_folder(), FolderRecreateResult::Exists);
    assert_eq!(folder_files(&r_folder), vec![r_folder.join(".DS_Store")]);
    assert_eq!(reseed(), before);
    fs::remove_dir_all(&r_folder).unwrap();
    fs::create_dir(&r_folder).unwrap();
    r.cycles(1);
    assert!(r.state() == SyncState::Stalled && r.engine.published().view.data_missing);
    assert_eq!(r.engine.recreate_folder(), FolderRecreateResult::Exists);
    assert!(folder_files(&r_folder).is_empty());
}

#[test]
#[cfg(unix)]
fn vault_creation_write_and_read_safety_guards() {
    use super::vault::{BEFORE_PLACE, NewFolderError};
    use ardia_state::sync_engine::{Transport, TransportError, sync_core::new_file_id};
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = tmp();
    let sub = |n: &str| root.path().join(n);
    let make_chain = |n: &str, seed: u8| {
        let p = sub(n);
        fs::create_dir(&p).unwrap();
        let (k, v) = vault_at(&p, seed);
        v.create_chain().unwrap();
        (p, k, v)
    };
    let read_s = |v: &Vault, s: &str| v.read_scope(s, &Default::default()).unwrap();
    let (payload, missing_err, exists_err) = (
        br#"{"ops":[{"k":"x","v":"ok"}]}"#,
        Some(TransportError::ChainMissing),
        Err(NewFolderError::Exists),
    );

    let (_, _, vault) = make_chain("Missing", 7);
    vault.write("app", "{}").unwrap();
    fs::remove_dir_all(vault.chain_path()).unwrap();
    assert_eq!(vault.write("app", "{}").err(), missing_err);
    assert!(!vault.chain_exists() && vault.read("app", &[]).err() == missing_err);

    let (_, nested) = vault_at(&sub("nested").join("Ardia Sync"), 9);
    nested.create_chain_in_new_folder().unwrap();
    assert!(nested.chain_exists() && nested.create_chain_in_new_folder() == exists_err);

    let empty = sub("Empty");
    fs::create_dir(&empty).unwrap();
    let (_, there) = vault_at(&empty, 9);
    assert!(there.create_chain_in_new_folder() == exists_err && folder_files(&empty).is_empty());
    assert!(!there.chain_exists());

    let raced = sub("Raced");
    let a = raced.join("arrived");
    let (rv, r) = in_place(&raced, 9, "made", move || fs::write(&a, b"x").unwrap());
    assert!(r == exists_err && raced.join("arrived").exists() && !rv.chain_exists());

    let refused = sub("Refused");
    let m = refused.clone();
    let (_, r) = in_place(&refused, 9, "opened", move || {
        fs::set_permissions(&m, fs::Permissions::from_mode(0o500)).unwrap();
    });
    assert!(matches!(r, Err(NewFolderError::Failed(_))) && !refused.exists());

    let swapped = sub("Swapped");
    let (m, aside) = (swapped.clone(), sub("Made"));
    let (sv, r) = in_place(&swapped, 11, "opened", move || {
        fs::rename(&m, &aside).unwrap();
        fs::create_dir(&m).unwrap();
        fs::write(m.join("notes.txt"), b"x").unwrap();
    });
    assert!(r.is_err() && !sv.chain_exists() && swapped.join("notes.txt").exists());

    let (vanishing, _, van_v) = make_chain("Vanishing", 12);
    van_v.write("app", "{}").unwrap();
    let gone = vanishing.clone();
    BEFORE_PLACE.with(|h| {
        *h.borrow_mut() = Some(Box::new(move |_| {
            let _ = fs::remove_dir_all(&gone);
        }));
    });
    let wrote = van_v.write("app", "{}");
    BEFORE_PLACE.with(|h| *h.borrow_mut() = None);
    assert!(wrote.err() == missing_err && !vanishing.exists());

    let (fifo_root, keys, f_vault) = make_chain("Fifo", 7);
    let sc = "fifo-scope";
    let mut ids = [new_file_id().unwrap(), new_file_id().unwrap()];
    ids.sort();
    let [fifo_id, good_id] = ids;
    f_vault.write_with_id(sc, payload, &good_id).unwrap();
    let dir = f_vault.chain_path().join(keys.scope_tag(sc));
    let fifo_path = dir.join(core_vault::file_name(&fifo_id));
    let fifo = std::ffi::CString::new(fifo_path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let (done, finished) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = done.send(f_vault.read_scope(sc, &Default::default()));
    });
    let r = finished.recv_timeout(Duration::from_secs(5)).unwrap();
    let listing = r.unwrap();
    assert_eq!(id_list(&listing.files), vec![good_id.as_str()]);
    assert_eq!(id_list(&listing.damaged), vec![fifo_id.as_str()]);
    fs::remove_file(&fifo_path).unwrap();
    let gf = dir.join(core_vault::file_name(&good_id));
    let len = fs::metadata(gf).unwrap().len() as usize;
    for (limit, expected) in [(len - 1, 0), (len, 1)] {
        let v = Vault::new(&fifo_root, keys.clone(), Arc::new(PlainFolders));
        let v = v.with_sealed_limit(limit);
        assert_eq!(read_s(&v, sc).files.len(), expected);
    }

    let (sym_root, keys, s_vault) = make_chain("Sym", 9);
    let (sc, id) = ("linked-scope", new_file_id().unwrap());
    s_vault.write_with_id(sc, payload, &id).unwrap();
    let dir = s_vault.chain_path().join(keys.scope_tag(sc));
    assert_eq!(read_s(&s_vault, sc).files.len(), 1);
    let elsewhere = sym_root.join("elsewhere");
    fs::rename(&dir, &elsewhere).unwrap();
    symlink(&elsewhere, &dir).unwrap();
    match s_vault.read_scope(sc, &Default::default()) {
        Ok(listing) => assert!(listing.files.is_empty()),
        Err(err) => assert!(matches!(err, TransportError::Unreadable(_)), "{err:?}"),
    }
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    let name = core_vault::file_name(&id);
    symlink(elsewhere.join(&name), dir.join(&name)).unwrap();
    let listing = read_s(&s_vault, sc);
    assert!(listing.files.is_empty() && id_list(&listing.damaged) == vec![id.as_str()]);
}

#[test]
fn cycle_consent_and_queued_setting_ordering() {
    let make_on = |name: &str| {
        let (f, m) = (tmp(), mac(name));
        m.engine.turn_on(&pstr(f.path())).unwrap();
        m.cycles(1);
        (f, m)
    };
    let run_held = |a: &Mac, force: bool, wait_ms: u64, mid: &dyn Fn()| {
        let (entered, release, enter) = gate();
        a.engine.hooks.lock().setting_edit_held = Some(Arc::new(enter));
        a.engine.queue_type_synced("history", false);
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        let e = a.engine.clone();
        let running = thread::spawn(move || e.run_cycle_now(false, force));
        thread::sleep(Duration::from_millis(wait_ms));
        mid();
        release.send(()).unwrap();
        running.join().unwrap();
    };

    {
        let started = ardia_telemetry::test_client::start_shared(false);
        let (folder, a) = make_on("Late consent");
        fs::rename(chain_of(&a, folder.path()), folder.path().join("aside")).unwrap();
        run_held(&a, false, 200, &|| {
            let c = &started.client;
            c.set_sharing(true, ardia_telemetry::SharingSource::Settings, None);
        });
        assert!(a.state() == SyncState::Stalled && counted("sync_chain_missing_cycles") == 0);
    }

    let (_f, a) = make_on("Opt-out Mac");
    let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
    let s = seen.clone();
    a.engine.hooks.lock().cycle_began = Some(Arc::new(move |doc| {
        s.lock().push(doc.types.get("history").copied())
    }));
    run_held(&a, true, 300, &|| {});
    a.engine.hooks.lock().cycle_began = None;
    assert_eq!(*seen.lock(), vec![Some(false)]);
}

#[test]
fn retirement_survives_quit_and_scheduled_cycle() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let assert_retired = |a: &Mac, b: &Mac| {
        assert!(!b.engine.enabled());
        a.cycles(1);
        assert_eq!(a.devs(), 1);
    };
    let (_f, a, b) = paired();
    assert_eq!(a.devs(), 2);
    let (entered, release, enter) = gate();
    let once = AtomicBool::new(false);
    b.engine.hooks.lock().cycle_began = Some(Arc::new(move |_| {
        if !once.swap(true, Ordering::SeqCst) {
            enter();
        }
    }));
    let spawn = |f: fn(&SyncEngine)| {
        let e = b.engine.clone();
        thread::spawn(move || f(&e))
    };
    let running = spawn(|e| e.run_cycle_now(false, false));
    entered.recv_timeout(Duration::from_secs(10)).unwrap();
    let stopping = spawn(|e| e.stop(false));
    thread::sleep(Duration::from_millis(150));
    let quitting = spawn(|e| {
        e.shutdown();
    });
    thread::sleep(Duration::from_millis(300));
    release.send(()).unwrap();
    for h in [running, stopping, quitting] {
        h.join().unwrap();
    }
    b.engine.hooks.lock().cycle_began = None;
    assert_retired(&a, &b);

    let (_f2, a, b) = paired();
    assert_eq!(a.devs(), 2);
    b.engine.schedule(Duration::from_secs(3600));
    let due_while_retiring = Arc::new(parking_lot::Mutex::new(None));
    let (weak, due) = (Arc::downgrade(&b.engine), due_while_retiring.clone());
    b.engine.hooks.lock().retired = Some(Arc::new(move || {
        let Some(e) = weak.upgrade() else { return };
        *due.lock() = Some(e.schedule.lock().due.is_some());
        e.run_cycle_now(false, false);
    }));
    b.engine.stop(false);
    assert_eq!(*due_while_retiring.lock(), Some(false));
    assert_retired(&a, &b);
}

struct HeldFiles(Arc<parking_lot::Mutex<HashSet<PathBuf>>>);

impl Ubiquity for HeldFiles {
    fn downloading(&self, path: &Path) -> bool {
        self.0.lock().contains(path)
    }
    fn start_download(&self, _path: &Path) {}
}

#[test]
fn a_joining_mac_waits_for_files_still_downloading() {
    let _started = ardia_telemetry::test_client::start(true);
    counted("sync_join_waits");
    let (folder, a) = (tmp(), mac("Waited A"));
    let path = pstr(folder.path());
    a.engine.turn_on(&path).unwrap();
    a.cycles(1);
    let files = || -> HashSet<_> { folder_files(folder.path()).into_iter().collect() };
    let first = files();
    let patch = SettingsPatch::new().set("searchEngine", "duckduckgo");
    let act = Action::UpdateSettings {
        patch,
        from_sync: false,
    };
    a.store.dispatch(act).unwrap();
    a.cycles(1);
    let later: HashSet<_> = files().into_iter().filter(|f| !first.contains(f)).collect();
    assert!(!later.is_empty());
    let (held, data) = (Arc::new(parking_lot::Mutex::new(later)), tmp());
    let b = SyncEngine::with_parts(
        data.path(),
        true,
        fresh_store("Waited B"),
        None,
        Box::new(FileKeyStore::new(data.path())),
        Arc::new(HeldFiles(held.clone())),
        "Waited B".into(),
        DeviceDetails::default(),
    );
    b.prepare();
    b.enter_phrase(&path, &a.words()).unwrap();
    b.run_cycle_now(false, false);
    b.run_cycle_now(false, false);
    let joined = || b.inner.lock().scopes.get("app").is_some_and(|s| s.joined);
    assert!(!joined() && b.published().view.first_sync && b.doc.lock().profiles.is_empty());
    assert_eq!(counted("sync_join_waits"), 1);
    held.lock().clear();
    b.run_cycle_now(false, false);
    assert!(joined());
}

#[test]
fn the_app_vault_reads_the_shared_vector_folder_exactly() {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packages/sync/tests/fixtures/sync-vectors");
    let read_j = |f: &str| -> Value {
        serde_json::from_str(&fs::read_to_string(root.join(f)).unwrap()).unwrap()
    };
    let (inputs, expected) = (read_j("inputs.json"), read_j("expected.json"));
    fn sort(mut v: Vec<&str>) -> Vec<&str> {
        v.sort();
        v
    }
    let (empty, scopes) = (Default::default(), inputs["scopes"].as_array().unwrap());
    for (name, entropy) in inputs["entropies"].as_object().unwrap() {
        let hex = entropy.as_str().unwrap();
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect();
        let keys = Arc::new(SyncKeys::new(&bytes));
        let vault = Vault::new(&root.join("vault"), keys, Arc::new(PlainFolders));
        assert!(vault.chain_exists());
        for scope in scopes.iter().filter_map(Value::as_str) {
            let listing = vault.read_scope(scope, &empty).unwrap();
            let pick = |k: &str| -> Vec<&Value> {
                let v = expected["vault"][k].as_array().unwrap();
                v.iter()
                    .filter(|e| e["entropy"] == *name && e["scope"] == scope)
                    .collect()
            };
            fn ids<'a>(xs: &[&'a Value]) -> Vec<&'a str> {
                sort(xs.iter().map(|e| e["id"].as_str().unwrap()).collect())
            }
            let files = pick("files");
            assert_eq!(sort(id_list(&listing.files)), ids(&files));
            for (id, payload) in &listing.files {
                let f = files.iter().find(|f| f["id"] == *id).unwrap();
                let p = f["payload"].as_str().unwrap();
                let enc = inputs["payloads"][p].as_str().unwrap();
                assert_eq!(payload, &String::from_utf8_lossy(&b64.decode(enc).unwrap()));
            }
            assert_eq!(sort(id_list(&listing.damaged)), ids(&pick("damaged")));
            let pend: Vec<&str> = listing.pending.iter().map(String::as_str).collect();
            assert_eq!(sort(pend), ids(&pick("pending")));
        }
    }
}

#[test]
fn a_sent_tab_or_a_recent_device_tab_opens_only_an_http_or_https_page() {
    use std::time::{SystemTime, UNIX_EPOCH};
    let (_f, a, b) = paired();
    let default = ProfileId::new("default");
    let (a_id, b_id) = (a.dev_id(), b.dev_id());
    let scope = super::profile_scope(&a.engine.doc.lock().profiles["default"].sync_id);
    let urls = [
        "https://\u{feff}bom.example/",
        "http://\u{feff}bom.example/",
        "https://\u{3000}wide-space.example/",
        "https://",
        "https://example.com/control",
    ];
    {
        let mut doc = a.engine.doc.lock();
        let dur = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = dur.as_millis() as i64;
        let outgoing: serde_json::Map<String, Value> = urls
            .iter()
            .enumerate()
            .map(|(i, u)| {
                let k = format!("{}{}", super::adapters::SEND, uuid::Uuid::new_v4().hyphenated());
                let v = serde_json::json!({ "u": u, "t": "", "to": b_id, "from": a_id, "at": now - 1_000 + i as i64 });
                (k, v)
            })
            .collect();
        let obj = || serde_json::json!({});
        let sends = doc.extra.entry("sends").or_insert_with(obj);
        sends[&scope] = serde_json::json!({ "outgoing": outgoing, "received": {} });
    }
    let before = b.store.snapshot().tabs.len();
    cycle(&[&a, &b]);
    let after = b.store.snapshot();
    let has = after
        .tabs
        .values()
        .any(|t| t.url == "https://example.com/control");
    assert!(after.tabs.len() == before + 1 && has);

    add_tab(&a, "file:///etc/hosts");
    add_tab(&a, "https://example.com/shown");
    cycle(&[&a, &b]);
    let (listed, win) = (b.remote_tabs(&a_id), b.main_win(&default));
    for (url, expected) in [
        ("https://example.com/shown", (true, 1)),
        ("file:///etc/hosts", (false, 0)),
    ] {
        assert!(listed.iter().any(|t| t.url == url), "{url}: {listed:?}");
        assert_eq!(b.open_remote(win.clone(), &a_id, url), expected);
    }
}

#[test]
fn recent_device_tab_guards_against_stale_list_and_profile_switches() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let _started = ardia_telemetry::test_client::start(true);
    let default = ProfileId::new("default");
    let (u1, u2) = ("https://example.com/first", "https://example.com/shown");
    let u3 = "https://example.com/later";

    let (_f, a, b) = paired();
    let a_id = a.dev_id();
    add_tab(&a, u1);
    let shown = add_tab(&a, u2);
    cycle(&[&a, &b]);
    let menu = b.remote_tabs(&a_id);
    let idx = menu.iter().position(|t| t.url == u2).unwrap();
    let close = Action::CloseTabs {
        tabs: vec![shown],
        last_closes_window: true,
    };
    a.store.dispatch(close).unwrap();
    add_tab(&a, u3);
    add_tab(&a, "https://example.com/later-still");
    add_tab(&b, "https://example.com/mini");
    add_tab(&b, "https://example.com/mini-too");
    cycle(&[&a, &b]);
    let now_menu = b.remote_tabs(&a_id);
    assert!(now_menu.get(idx).is_some_and(|t| t.url != u2) && now_menu.iter().any(|t| t.url == u3));
    let w = b.main_win(&default);
    assert_eq!(b.open_remote(w.clone(), &a_id, &menu[idx].url), (false, 0));
    let count_url = |u: &str| {
        let s = b.store.snapshot();
        s.tabs.values().filter(|t| t.url == u).count()
    };
    let before = count_url(u1);
    assert_eq!(b.open_remote(w.clone(), &a_id, u1), (true, 1));
    assert_eq!(count_url(u1), before + 1);

    let s = b.store.snapshot();
    assert!(
        s.windows
            .values()
            .any(|win| win.id != w && win.profile_id == default)
    );
    let work = ProfileId::new("work");
    let mk = Action::CreateProfileAs {
        id: work.clone(),
        name: "Work".into(),
        color: None,
        icon: None,
    };
    b.store.dispatch(mk).unwrap();

    counted("synced_tab_no_profile_window");
    let seen = Arc::new(AtomicUsize::new(usize::MAX));
    let (st, win, wp, tabs) = (b.store.clone(), w.clone(), work.clone(), seen.clone());
    super::remote_tab::BEFORE_REMOTE_TAB_OPENS.set(Some(Box::new(move || {
        let act = Action::SwitchProfile {
            window: win,
            profile: wp,
        };
        st.dispatch(act).unwrap();
        tabs.store(st.snapshot().tabs.len(), Ordering::SeqCst);
    })));
    let (ok, _) = b.open_remote(w.clone(), &a_id, u3);
    assert!(super::remote_tab::BEFORE_REMOTE_TAB_OPENS.take().is_none());
    let snap = b.store.snapshot();
    assert_eq!(snap.windows[&w].profile_id, work);
    assert!(!ok && snap.tabs.len() == seen.load(Ordering::SeqCst));
    assert!(snap.tabs.values().all(|t| t.url != u3));
    assert_eq!(counted("synced_tab_no_profile_window"), 1);

    let tab_urls = || {
        let s = b.store.snapshot();
        let mut u: Vec<_> = s
            .tabs
            .values()
            .map(|t| (t.url.clone(), t.profile_id.clone()))
            .collect();
        u.sort();
        u
    };
    let before = tab_urls();
    assert!(!b.open_remote(w, &a_id, u3).0 && tab_urls() == before);
    assert_eq!(counted("synced_tab_no_profile_window"), 1);

    let work_win = open_win(&b.store, &work, Some("https://example.com/work"));
    let s = b.store.snapshot();
    let def_wins: Vec<_> = s
        .windows
        .values()
        .filter(|w| w.profile_id == default)
        .map(|w| w.id.clone())
        .collect();
    assert!(!def_wins.is_empty());
    let st = &b.store;
    for dw in &def_wins {
        st.dispatch(Action::CloseWindow { window: dw.clone() })
            .unwrap();
    }
    let s = b.store.snapshot();
    assert!(s.windows.values().all(|w| w.profile_id != default));
    let work_tabs = s.windows[&work_win].tab_ids.len();
    assert_eq!(b.open_remote(def_wins[0].clone(), &a_id, u3), (false, 0));
    let wt = b.store.snapshot().windows[&work_win].tab_ids.len();
    assert_eq!(wt, work_tabs);
}

#[test]
fn a_send_checks_its_request_and_its_page_only_once_it_holds_the_document() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (_f, a, b) = paired();
    let (e, b_id, url) = (&a.engine, b.dev_id(), "https://example.com/checked");
    let tab = add_tab(&a, url);
    assert!(!e.send_tab_if(&tab, &b_id, Some("https://example.com/before"), || true));

    let wanted = Arc::new(AtomicBool::new(true));
    let held = e.doc.lock();
    let (ec, asked, tid, dev) = (e.clone(), wanted.clone(), tab.clone(), b_id.clone());
    let sending = thread::spawn(move || {
        ec.send_tab_if(&tid, &dev, Some(url), move || asked.load(Ordering::Acquire))
    });
    wait_until(|| e.inner.try_lock().is_none(), "send lock");
    assert!(!sending.is_finished());
    wanted.store(false, Ordering::Release);
    drop(held);
    assert!(!sending.join().unwrap());

    let doc = e.doc.clone();
    assert!(e.send_tab_if(&tab, &b_id, Some(url), || doc.try_lock().is_none()));
}

#[test]
fn only_the_mac_defaults_to_an_icloud_drive_sync_folder() {
    let home = tmp();
    assert_eq!(super::vault::icloud_default_folder(Path::new("")), None);
    let expected = super::vault::icloud_drive(home.path()).join(super::vault::FOLDER_NAME);
    assert_eq!(
        super::vault::icloud_default_folder_for(
            home.path(),
            SyncPlatformPolicy::mac().icloud_supported
        ),
        Some(expected.clone())
    );
    for policy in [SyncPlatformPolicy::linux(), SyncPlatformPolicy::windows()] {
        assert_eq!(
            super::vault::icloud_default_folder_for(home.path(), policy.icloud_supported),
            None,
            "{policy:?}"
        );
        let machine = mac("Default Folder");
        machine.engine.set_policy(policy);
        let chosen = home.path().join("Dropbox").join("Ardia Sync");
        let info = machine.engine.folder_info(Some(&pstr(&chosen)));
        assert!(!info.in_icloud && !info.path.is_empty(), "{policy:?}");
        assert!(!info.path.contains("com~apple~CloudDocs"), "{policy:?}");
    }
    assert_eq!(
        super::vault::icloud_default_folder(home.path()),
        SyncPlatformPolicy::current()
            .icloud_supported
            .then_some(expected)
    );
}

#[test]
fn sync_platform_policy_controls_icloud_and_folder_sync_support() {
    assert!(SyncPlatformPolicy::mac().icloud_supported);
    assert!(SyncPlatformPolicy::mac().folder_sync_supported);
    assert!(!SyncPlatformPolicy::linux().icloud_supported);
    assert!(SyncPlatformPolicy::linux().folder_sync_supported);
    assert!(!SyncPlatformPolicy::windows().icloud_supported);
    assert!(SyncPlatformPolicy::windows().folder_sync_supported);

    let data = tmp();
    let engine = SyncEngine::with_parts(
        data.path(),
        false,
        fresh_store("policy"),
        None,
        Box::new(FileKeyStore::new(data.path())),
        Arc::new(PlainFolders),
        "Policy Host".into(),
        DeviceDetails::default(),
    )
    .with_policy(SyncPlatformPolicy::linux());
    assert!(!engine.icloud_available());

    engine.set_policy(SyncPlatformPolicy::windows());
    assert!(!engine.icloud_available());

    let empty = tmp();
    let unsupported = SyncPlatformPolicy {
        folder_sync_supported: false,
        ..SyncPlatformPolicy::windows()
    };
    engine.set_policy(unsupported);
    let err = TurnOnError::Folder(SYNC_FOLDERS_UNSUPPORTED.to_owned());
    assert_eq!(engine.turn_on(&pstr(empty.path())), Err(err));
    assert!(!engine.enabled() && engine.recovery_words().is_none());
    assert_eq!(fs::read_dir(empty.path()).unwrap().count(), 0);
}

#[test]
fn a_pending_drive_cleanup_shows_only_where_google_drive_can_retry_it() {
    use ardia_state::sync_api::FolderInfo;
    assert_eq!(super::folder_answer_with(None, false, true, false), None);
    assert_eq!(super::folder_answer_with(None, true, false, false), None);
    let cleanup = super::folder_answer_with(None, true, true, false).expect("a cleanup answer");
    assert!(cleanup.drive_cleanup_pending && cleanup.path.is_empty() && !cleanup.exists);
    let chosen = FolderInfo {
        path: "/home/me/Dropbox/Ardia Sync".into(),
        ..FolderInfo::default()
    };
    assert_eq!(
        super::folder_answer_with(Some(chosen.clone()), true, false, false),
        Some(chosen)
    );
    let machine = mac("Folder Answer");
    let scratch = machine
        .engine
        .folder_answer(None)
        .expect("the scratch default folder");
    assert!(!scratch.path.is_empty());
    assert!(!scratch.drive_cleanup_pending);
    if !SyncPlatformPolicy::current().icloud_supported {
        assert!(!super::drive::configured());
    }
}

#[test]
fn an_enabled_sync_keeps_its_deleted_legacy_icloud_folder_so_settings_can_recreate_it() {
    use ardia_state::platform_copy::Platform;
    let legacy = "/home/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia Sync";
    for platform in [Platform::Windows, Platform::Linux] {
        assert_eq!(
            super::answer_folder_path(platform, Some(legacy.into()), Some(legacy), |_| false),
            Some(legacy.to_owned()),
            "{platform:?}"
        );
        assert_eq!(
            super::answer_folder_path(platform, Some(legacy.into()), None, |_| false),
            None,
            "{platform:?}"
        );
        assert_eq!(
            super::answer_folder_path(
                platform,
                Some(legacy.into()),
                Some("/home/me/Dropbox/Ardia Sync"),
                |_| false
            ),
            None,
            "{platform:?}"
        );
        assert_eq!(
            super::answer_folder_path(platform, Some(String::new()), Some(""), |_| false),
            None,
            "{platform:?}"
        );
        assert_eq!(
            super::answer_folder_path(platform, Some("  ".into()), Some("  "), |_| false),
            None,
            "{platform:?}"
        );
        let trailing = format!("{legacy}/");
        assert_eq!(
            super::answer_folder_path(platform, Some(trailing.clone()), Some(legacy), |_| false),
            Some(trailing),
            "{platform:?}"
        );
    }
    let windows_saved = "C:\\Users\\me\\Library\\Mobile Documents\\com~apple~CloudDocs\\Ardia Sync";
    let windows_asked =
        "c:\\users\\me\\Library\\Mobile Documents\\com~apple~CloudDocs/Ardia Sync\\";
    assert_eq!(
        super::answer_folder_path(
            Platform::Windows,
            Some(windows_asked.into()),
            Some(windows_saved),
            |_| false
        ),
        Some(windows_asked.to_owned())
    );
    assert_eq!(
        super::answer_folder_path(
            Platform::Linux,
            Some(legacy.replacen("/home/me/", "/home/ME/", 1)),
            Some(legacy),
            |_| false
        ),
        None
    );
}

#[test]
fn windows_folder_matching_folds_unicode_case_and_keeps_root_meaning() {
    use ardia_state::platform_copy::Platform::{Linux, Windows};
    let same = |a: &str, b: &str| super::folder_key(Windows, a) == super::folder_key(Windows, b);
    assert!(same(
        "C:\\Users\\Élodie\\Ardia Sync",
        "c:/users/élodie/Ardia Sync/"
    ));
    assert!(same("C:\\", "C:/"));
    assert!(same("C:\\", "c:\\\\"));
    assert!(!same("C:\\", "C:"));
    assert!(!same("C:/", "C:"));
    assert!(same("\\\\server\\share\\", "\\\\server\\share"));
    assert!(same("\\\\Server\\Share", "//server/share/"));
    assert!(!same("\\\\server\\share", "\\\\server\\other"));
    assert_eq!(super::folder_key(Windows, "C:\\"), "c:\\");
    assert_eq!(super::folder_key(Windows, "C:"), "c:");
    assert_eq!(super::folder_key(Windows, "\\\\"), "\\\\");
    assert_eq!(super::folder_key(Linux, "/"), "/");
    assert_eq!(super::folder_key(Linux, "//"), "/");
    assert_eq!(super::folder_key(Linux, "/home/Élodie/"), "/home/Élodie");
    assert_ne!(
        super::folder_key(Linux, "/home/Élodie"),
        super::folder_key(Linux, "/home/élodie")
    );
}

#[test]
fn an_enabled_sync_reports_its_deleted_legacy_icloud_folder_as_missing() {
    let root = tmp();
    let folder = root
        .path()
        .join("Library/Mobile Documents/com~apple~CloudDocs")
        .join(super::vault::FOLDER_NAME);
    let machine = mac("Deleted Legacy Folder");
    let path = machine.turn_on_dir(&folder);
    let words = machine.words();
    machine.engine.shutdown();
    let dev = machine.engine.doc.lock().device_id.clone().unwrap();
    fs::remove_file(machine.data.path().join(format!("sync-key-{dev}"))).unwrap();
    let locked = open_engine(
        machine.data.path(),
        machine.store.clone(),
        "Deleted Legacy Folder",
    );
    assert_eq!(locked.published().status.state, SyncState::Locked);
    let aside = root.path().join("unplugged");
    fs::rename(&folder, &aside).unwrap();
    let info = locked
        .folder_answer(Some(format!("{path}/")))
        .expect("the enabled sync's folder");
    assert_eq!(info.path, format!("{path}/"));
    assert!(!info.exists && !info.has_sync_data);
    assert_eq!(
        locked.enter_phrase(&path, &words),
        Err(PhraseProblem::FolderMissing)
    );
    fs::rename(&aside, &folder).unwrap();
    locked.enter_phrase(&path, &words).unwrap();
    assert!(locked.enabled());
}

#[test]
fn a_legacy_icloud_folder_counts_as_chosen_only_when_it_holds_sync_data() {
    let root = tmp();
    let machine = mac("Legacy Folder");
    for name in [super::vault::FOLDER_NAME, super::vault::LEGACY_FOLDER_NAME] {
        let legacy = root
            .path()
            .join("Library/Mobile Documents/com~apple~CloudDocs")
            .join(name);
        let path = pstr(&legacy);
        for policy in [
            SyncPlatformPolicy::mac(),
            SyncPlatformPolicy::linux(),
            SyncPlatformPolicy::windows(),
        ] {
            machine.engine.set_policy(policy);
            let empty = machine
                .engine
                .folder_answer(Some(path.clone()))
                .expect("a folder");
            assert_eq!(
                empty.path == path,
                policy.icloud_supported,
                "{policy:?} {name}"
            );
        }
        let (keys, _) = vault_at(&legacy, 7);
        fs::create_dir_all(legacy.join(keys.chain_tag())).unwrap();
        assert!(super::vault::has_sync_data(&legacy), "{name}");
        for policy in [
            SyncPlatformPolicy::mac(),
            SyncPlatformPolicy::linux(),
            SyncPlatformPolicy::windows(),
        ] {
            machine.engine.set_policy(policy);
            let populated = machine
                .engine
                .folder_answer(Some(path.clone()))
                .expect("a folder");
            assert_eq!(populated.path, path, "{policy:?} {name}");
            assert!(populated.has_sync_data, "{policy:?} {name}");
        }
    }
}

#[test]
fn windows_and_linux_os_version_helpers_format_cleanly() {
    for (build, display, expected) in [
        (26_100, Some("24H2"), "Windows 11 24H2"),
        (22_000, None, "Windows 11"),
        (19_045, Some("22H2"), "Windows 10 22H2"),
        (0, None, "Windows"),
    ] {
        assert_eq!(
            super::host::format_windows_os_version(build, display),
            expected
        );
    }
    assert_eq!(
        super::host::os_release::parse_linux_os_release(
            "NAME=\"Ubuntu\"\nPRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\n"
        ),
        Some("Linux (Ubuntu 24.04.1 LTS)".to_owned())
    );
    assert_eq!(
        super::host::os_release::format_linux_os_label("Linux Mint 22"),
        "Linux Mint 22"
    );
    assert_eq!(
        super::host::os_release::parse_linux_os_release("NAME=Arch Linux\n"),
        Some("Linux (Arch Linux)".to_owned())
    );
    assert_eq!(
        super::host::os_release::parse_linux_os_release("ID=custom\n"),
        None
    );
}

#[test]
fn folder_change_merges_into_longer_deadlines_and_parallel_decrypt_keeps_sorted_order() {
    let folder = tmp();
    let path = pstr(folder.path());
    let machine = mac("Wake Merge");
    machine.engine.turn_on(&path).unwrap();
    assert_eq!(
        machine.engine.watched_folder().as_deref(),
        Some(path.as_str())
    );
    let now = Instant::now();
    {
        let mut s = machine.engine.schedule.lock();
        s.running = true;
        s.due = Some(now + Duration::from_secs(30));
    }
    let reported = [pstr(&folder.path().join("arrived.nns"))];
    machine.engine.note_folder_changed_paths(&reported);
    let far_due = now + Duration::from_secs(30);
    {
        let mut s = machine.engine.schedule.lock();
        s.finish_run(true, now, true);
        let soon = now + Duration::from_millis(super::FOLDER_WATCH_DEBOUNCE_MS);
        assert!(matches!(s.next_step(now), NextStep::Wait(Some(due)) if due == soon));
        assert!(
            matches!(s.next_step(soon), NextStep::LookAtFolder(changed) if changed.paths.contains(&reported[0]))
        );
        assert!(matches!(s.next_step(soon), NextStep::Wait(Some(due)) if due == far_due));
    }
    machine.engine.exclusively(false, || {
        machine.engine.note_folder_changed_paths(&reported)
    });
    {
        let mut s = machine.engine.schedule.lock();
        assert!(matches!(s.next_step(now), NextStep::Wait(Some(due)) if due < far_due));
        s.forget_wakes();
        assert!(matches!(s.next_step(far_due), NextStep::Wait(None)));
    }

    let vault_dir = tmp();
    let (_, vault) = vault_at(vault_dir.path(), 42);
    vault.create_chain().unwrap();
    let mut ids: Vec<String> = (0..12)
        .map(|i| {
            let id = ardia_state::sync_engine::sync_core::new_file_id().unwrap();
            vault
                .write_with_id("personal", format!(r#"{{"v":1,"n":{i}}}"#).as_bytes(), &id)
                .unwrap();
            id
        })
        .collect();
    ids.sort();
    let listing = vault.read_scope("personal", &HashSet::new()).unwrap();
    assert!(listing.damaged.is_empty() && listing.pending.is_empty());
    assert_eq!(
        listing
            .files
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ids.iter().map(String::as_str).collect::<Vec<_>>()
    );
}

#[test]
fn timed_out_parallel_reads_stay_pending_and_keep_the_pull_unsettled() {
    use ardia_state::sync_engine::Clock;
    use ardia_state::sync_engine::scope::{ScopeOptions, ScopeState, pull, pull_settled};

    let vault_dir = tmp();
    let (_, vault) = vault_at(vault_dir.path(), 43);
    vault.create_chain().unwrap();
    let mut ids: Vec<String> = (0..12u64)
        .map(|seq| {
            let id = ardia_state::sync_engine::sync_core::new_file_id().unwrap();
            let payload = serde_json::json!({
                "v": 1,
                "device": "TIMEOUT-PEER",
                "at": 1_000 + seq,
                "kind": "log",
                "seq": seq + 1,
                "ops": [],
            })
            .to_string();
            vault
                .write_with_id("personal", payload.as_bytes(), &id)
                .unwrap();
            id
        })
        .collect();
    ids.sort();
    let timed_out: Vec<String> = vec![ids[2].clone(), ids[9].clone()];
    super::vault::TIMED_OUT_READS
        .lock()
        .extend(timed_out.iter().cloned());

    let listing = vault.read_scope("personal", &HashSet::new()).unwrap();
    for id in &timed_out {
        assert!(listing.pending.contains(id), "{id} must stay pending");
    }
    let mut accounted: Vec<&str> = listing
        .files
        .iter()
        .map(|(id, _)| id.as_str())
        .chain(listing.damaged.iter().map(|(id, _)| id.as_str()))
        .chain(listing.pending.iter().map(String::as_str))
        .collect();
    accounted.sort_unstable();
    assert_eq!(
        accounted,
        ids.iter().map(String::as_str).collect::<Vec<_>>(),
        "every present id must be read, damaged, or pending"
    );

    let mut clock = Clock::new("TIMEOUT-SELF", None);
    let options = ScopeOptions::default();
    let mut state = ScopeState::default();
    pull(&mut state, &vault, "personal", &mut clock, 5_000, &options).unwrap();
    assert!(state.pending >= timed_out.len() as u64);
    assert!(!pull_settled(&state));

    {
        let mut hook = super::vault::TIMED_OUT_READS.lock();
        for id in &timed_out {
            hook.remove(id);
        }
    }
    pull(&mut state, &vault, "personal", &mut clock, 6_000, &options).unwrap();
    assert_eq!(state.pending, 0);
    assert!(pull_settled(&state));
    assert_eq!(state.files.len(), ids.len());
}

#[cfg(unix)]
#[test]
fn idle_cycles_and_reobserved_files_never_rewrite_the_sync_folder() {
    use std::os::unix::fs::MetadataExt;
    let (folder, a, b) = paired();
    let profile = ProfileId::new("default");
    open_win(&a.store, &profile, Some("https://a.example/"));
    open_win(&b.store, &profile, Some("https://b.example/"));
    for _ in 0..4 {
        cycle(&[&a, &b]);
    }
    let files = folder_files(folder.path());
    let touched = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for file in &files {
        let handle = fs::File::options().write(true).open(file).unwrap();
        handle.set_modified(touched).unwrap();
    }
    let fingerprint = || {
        let mut seen: Vec<(PathBuf, u64, i64, i64, u64)> = folder_files(folder.path())
            .into_iter()
            .map(|path| {
                let meta = fs::metadata(&path).unwrap();
                (
                    path,
                    meta.len(),
                    meta.mtime(),
                    meta.mtime_nsec(),
                    meta.ino(),
                )
            })
            .collect();
        seen.sort();
        seen
    };
    let settled = fingerprint();
    assert!(!settled.is_empty());
    let reported: Vec<String> = files.iter().map(|path| pstr(path)).collect();
    for round in 0..12 {
        let who = if round % 2 == 0 { &a } else { &b };
        who.engine.note_folder_changed_paths(&reported);
        who.engine.run_cycle_now(false, false);
        assert_eq!(
            fingerprint(),
            settled,
            "round {round} rewrote the sync folder"
        );
    }
}
