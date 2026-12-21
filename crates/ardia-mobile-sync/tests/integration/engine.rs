#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation
)]

use crate::common::{START, load, vectors};
use ardia_mobile_sync::engine::IdSource;
use ardia_mobile_sync::keys::SyncKeys;
use ardia_mobile_sync::vault::Vault;
use ardia_mobile_sync::{
    AsyncSyncEngine, CachedSnapshot, CancelToken, ChainStatus, EngineOptions, FolderEntry,
    FolderError, FsFolder, FsStore, Limits, LocalBrowsing, LocalFile, LocalStore, LocalTabRecord,
    LocalVisitRecord, MemoryFolder, MemoryStore, SyncEngine, SyncError, SyncFolder,
};
use ardia_sync_merge::scope::{ApplyRecords, parse_sync_file};
use ardia_sync_merge::{
    Adapter, Clock, ExtractContext, Extraction, IndexMap, IndexSet, Listing, ScopeOptions,
    ScopeState, SyncScopeArgs, Transport, TransportError, canonical, sync_scope,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MAC: &str = "macaaaaaaaaaaaaaaaaaaaaaaa";

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn entropy(seed: u8) -> Vec<u8> {
    (0..32)
        .map(|i| seed.wrapping_mul(31).wrapping_add(i))
        .collect()
}

fn counter_ids(prefix: char) -> IdSource {
    let next = Arc::new(AtomicU64::new(0));
    Arc::new(move || {
        let mut n = next.fetch_add(1, Ordering::SeqCst) + 1;
        let mut digits = Vec::new();
        while n > 0 {
            digits.push(b"abcdefghijklmnopqrstuvwxyz"[(n % 26) as usize]);
            n /= 26;
        }
        digits.reverse();
        Ok(format!(
            "{prefix}{:a>25}",
            String::from_utf8(digits).unwrap()
        ))
    })
}

fn options(now: i64, prefix: char) -> EngineOptions {
    EngineOptions {
        now: Arc::new(move || now),
        file_ids: counter_ids(prefix),
        ..EngineOptions::default()
    }
}

fn browsing(name: &str) -> LocalBrowsing {
    LocalBrowsing {
        device_name: name.into(),
        tabs: Some(vec![LocalTabRecord {
            url: "https://example.com/a".into(),
            title: "A".into(),
            last_active_ms: START - 1000,
            profile_sync_id: None,
        }]),
        visits: Some(vec![LocalVisitRecord {
            url: "https://example.com/a".into(),
            title: "A".into(),
            visited_at_ms: vec![START - 5000],
            profile_sync_id: None,
        }]),
        fetched_due: Vec::new(),
    }
}

fn mac_log(keys: &SyncKeys, folder: &MemoryFolder, scope: &str, seq: u64, ops: &Value, id: &str) {
    let payload =
        json!({ "v": 1, "kind": "log", "device": MAC, "seq": seq, "at": START, "ops": ops })
            .to_string();
    let path = format!("{}/{}/{id}.nns", keys.chain_tag(), keys.scope_tag(scope));
    folder.put(
        &path,
        &keys
            .seal(payload.as_bytes(), &keys.scope_tag(scope), id)
            .unwrap(),
        START,
        true,
    );
}

fn mac_world(seed: u8) -> (Arc<MemoryFolder>, Vec<u8>) {
    let folder = Arc::new(MemoryFolder::new());
    let entropy = entropy(seed);
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    let ops = json!([
        { "k": format!("dev:{MAC}"), "h": "0muorpc00.0000.macaaaaaaaaaaaaaaaaaaaaaaa", "v": { "n": "MacBook", "k": "mac", "f": ["send"] } },
        { "k": "prof:personalaaaaaaaaaaaaaaaa", "h": "0muorpc00.0001.macaaaaaaaaaaaaaaaaaaaaaaa", "v": { "n": "Personal", "d": true } },
        { "k": "zz:future", "h": "0muorpc00.0002.macaaaaaaaaaaaaaaaaaaaaaaa", "v": { "kept": true } },
    ]);
    mac_log(&keys, &folder, "app", 1, &ops, "maaaaaaaaaaaaaaaaaaaaaaaab");
    let profile = json!([{ "k": "h:https://mac.example/", "h": "0muorpc00.0003.macaaaaaaaaaaaaaaaaaaaaaaa", "v": { "t": "Mac", "n": 1, "vt": [START - 60_000] } }]);
    mac_log(
        &keys,
        &folder,
        "p:personalaaaaaaaaaaaaaaaa",
        1,
        &profile,
        "maaaaaaaaaaaaaaaaaaaaaaaac",
    );
    (folder, entropy)
}

fn phone(
    device: &str,
    folder: Arc<MemoryFolder>,
    store: Arc<MemoryStore>,
    entropy: &[u8],
    prefix: char,
) -> SyncEngine {
    SyncEngine::prepare_fresh(store.as_ref(), device, &[]).unwrap();
    SyncEngine::new(
        device,
        entropy,
        folder,
        "file:///sync/",
        store,
        options(START, prefix),
    )
    .unwrap()
}

fn files_under(folder: &MemoryFolder, keys: &SyncKeys) -> Vec<String> {
    folder
        .files()
        .into_iter()
        .filter(|f| f.starts_with(keys.chain_tag()))
        .collect()
}

#[test]
fn a_fresh_phone_joins_publishes_and_sees_the_mac() {
    let (folder, entropy) = mac_world(1);
    let store = Arc::new(MemoryStore::new());
    let mut engine = phone(
        "freshaaaaaaaaaaaaaaaaaaaaa",
        Arc::clone(&folder),
        Arc::clone(&store),
        &entropy,
        'p',
    );
    let outcome = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(outcome.status, ChainStatus::Ok);
    assert!(outcome.chain_seen);
    let snapshot = outcome.snapshot.expect("the first cycle builds a view");
    assert_eq!(snapshot.view.devices.len(), 2);
    assert_eq!(snapshot.view.profiles.len(), 1);
    assert!(
        snapshot.view.profiles[0]
            .history
            .iter()
            .any(|h| h.url == "https://mac.example/")
    );
    assert!(outcome.published > 0);
    assert!(
        store.raw(LocalFile::Fresh.name()).is_none(),
        "a saved state clears the fresh marker"
    );
    assert!(matches!(engine.cached_snapshot(), CachedSnapshot::Read(_)));
    let again = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert!(
        again.snapshot.is_none(),
        "an unchanged view isn't sent twice"
    );
    assert_eq!(again.published, 0, "nothing new to publish");
}

#[test]
fn a_phone_started_from_key_material_syncs_but_needs_the_phrase_for_passwords() {
    let (folder, entropy) = mac_world(9);
    let material = SyncKeys::from_entropy(&entropy).unwrap().material();
    let store = Arc::new(MemoryStore::new());
    let mut engine = phone(
        "materialaaaaaaaaaaaaaaaaaa",
        Arc::clone(&folder),
        Arc::clone(&store),
        material.as_slice(),
        'q',
    );
    let outcome = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(outcome.status, ChainStatus::Ok);
    let view = outcome
        .snapshot
        .expect("the first cycle builds a view")
        .view;
    assert!(
        view.profiles[0]
            .history
            .iter()
            .any(|h| h.url == "https://mac.example/")
    );
    let origin = "https://material.example";
    assert!(matches!(
        engine.seal_password("hunter2", origin, "luke", material.as_slice()),
        Err(SyncError::Keys)
    ));
    let sealed = engine
        .seal_password("hunter2", origin, "luke", &entropy)
        .unwrap();
    let mac_keys = SyncKeys::from_entropy(&entropy).unwrap();
    assert_eq!(
        mac_keys
            .open_password(&sealed, origin, "luke")
            .unwrap()
            .as_str(),
        "hunter2"
    );
    assert_eq!(
        engine
            .open_password(&sealed, origin, "luke", &entropy)
            .unwrap()
            .as_str(),
        "hunter2"
    );
    assert!(matches!(
        engine.open_password(&sealed, origin, "luke", &self::entropy(10)),
        Err(SyncError::Keys)
    ));
}

#[test]
fn one_engine_per_device() {
    let (folder, entropy) = mac_world(2);
    let store = Arc::new(MemoryStore::new());
    let engine = phone(
        "dupeaaaaaaaaaaaaaaaaaaaaaa",
        Arc::clone(&folder),
        Arc::clone(&store),
        &entropy,
        'p',
    );
    let second = SyncEngine::new(
        "dupeaaaaaaaaaaaaaaaaaaaaaa",
        &entropy,
        Arc::clone(&folder) as Arc<dyn SyncFolder>,
        "file:///sync/",
        Arc::clone(&store) as Arc<dyn LocalStore>,
        EngineOptions::default(),
    );
    assert_eq!(second.unwrap_err(), SyncError::EngineAlreadyRunning);
    drop(engine);
    assert!(
        SyncEngine::new(
            "dupeaaaaaaaaaaaaaaaaaaaaaa",
            &entropy,
            folder,
            "file:///sync/",
            store,
            EngineOptions::default()
        )
        .is_ok()
    );
}

#[test]
fn a_crash_before_the_state_save_replays_from_the_journal() {
    let (folder, entropy) = mac_world(3);
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    let store = Arc::new(MemoryStore::new());
    let device = "crashaaaaaaaaaaaaaaaaaaaaa";
    let mut engine = phone(
        device,
        Arc::clone(&folder),
        Arc::clone(&store),
        &entropy,
        'c',
    );
    engine.cycle(&browsing("iPhone"), false, None).unwrap();
    store.fail_writes(&[LocalFile::State]);
    let first = engine.cycle(&browsing("Renamed iPhone"), false, None);
    assert!(
        store.raw(LocalFile::Journal.name()).is_some(),
        "the journal was written before the folder: {first:?}"
    );
    let written = files_under(&folder, &keys).len();
    drop(engine);
    store.fail_writes(&[]);
    let mut engine = SyncEngine::new(
        device,
        &entropy,
        Arc::clone(&folder) as Arc<dyn SyncFolder>,
        "file:///sync/",
        Arc::clone(&store) as Arc<dyn LocalStore>,
        options(START, 'd'),
    )
    .unwrap();
    let second = engine
        .cycle(&browsing("Renamed iPhone"), false, None)
        .unwrap();
    assert_eq!(second.status, ChainStatus::Ok);
    let snapshot = second.snapshot.unwrap();
    assert_eq!(
        snapshot.view.devices.len(),
        2,
        "no duplicate device after the replay"
    );
    let third = engine
        .cycle(&browsing("Renamed iPhone"), false, None)
        .unwrap();
    assert_eq!(third.published, 0);
    let after = files_under(&folder, &keys).len();
    assert!(
        after <= written + 3,
        "the replay re-sends at most the journaled batches: {written} then {after}"
    );
    assert!(store.raw(LocalFile::State.name()).is_some());
    assert!(
        store.raw(LocalFile::Journal.name()).is_none(),
        "a saved state prunes the journal"
    );
}

#[test]
fn a_damaged_or_foreign_local_state_is_refused_not_overwritten() {
    let (folder, entropy) = mac_world(4);
    let store = Arc::new(MemoryStore::new());
    let device = "localaaaaaaaaaaaaaaaaaaaaa";
    let mut engine = phone(
        device,
        Arc::clone(&folder),
        Arc::clone(&store),
        &entropy,
        'l',
    );
    engine.cycle(&browsing("iPhone"), false, None).unwrap();
    drop(engine);
    let sealed = store.raw(LocalFile::State.name()).unwrap();
    for broken in [
        sealed[..sealed.len() / 2].to_vec(),
        b"not sealed".to_vec(),
        Vec::new(),
    ] {
        store.put_raw(LocalFile::State.name(), &broken);
        let mut engine = SyncEngine::new(
            device,
            &entropy,
            Arc::clone(&folder) as Arc<dyn SyncFolder>,
            "file:///sync/",
            Arc::clone(&store) as Arc<dyn LocalStore>,
            options(START, 'm'),
        )
        .unwrap();
        assert_eq!(
            engine.cycle(&browsing("iPhone"), false, None).unwrap_err(),
            SyncError::StateUnreadable
        );
        assert_eq!(
            store.raw(LocalFile::State.name()).unwrap(),
            broken,
            "the damaged state stays for recovery"
        );
    }
    store.fail_reads(&[LocalFile::State]);
    let mut engine = SyncEngine::new(
        device,
        &entropy,
        Arc::clone(&folder) as Arc<dyn SyncFolder>,
        "file:///sync/",
        Arc::clone(&store) as Arc<dyn LocalStore>,
        options(START, 'n'),
    )
    .unwrap();
    assert_eq!(
        engine.cycle(&browsing("iPhone"), false, None).unwrap_err(),
        SyncError::StateUnavailable
    );
    drop(engine);
    store.fail_reads(&[]);
    store.put_raw(LocalFile::State.name(), &sealed);
    let mut other = SyncEngine::new(
        "otheraaaaaaaaaaaaaaaaaaaaa",
        &entropy,
        Arc::clone(&folder) as Arc<dyn SyncFolder>,
        "file:///sync/",
        Arc::clone(&store) as Arc<dyn LocalStore>,
        options(START, 'o'),
    )
    .unwrap();
    assert_eq!(
        other.cycle(&browsing("iPhone"), false, None).unwrap_err(),
        SyncError::StateUnreadable,
        "another device's state is refused"
    );
    drop(other);
    SyncEngine::prepare_fresh(store.as_ref(), "otheraaaaaaaaaaaaaaaaaaaaa", &[]).unwrap();
    let mut other = SyncEngine::new(
        "otheraaaaaaaaaaaaaaaaaaaaa",
        &entropy,
        Arc::clone(&folder) as Arc<dyn SyncFolder>,
        "file:///sync/",
        Arc::clone(&store) as Arc<dyn LocalStore>,
        options(START, 'q'),
    )
    .unwrap();
    assert_eq!(
        other
            .cycle(&browsing("iPhone"), false, None)
            .unwrap()
            .status,
        ChainStatus::Ok,
        "a fresh start sets the old state aside"
    );
    assert_eq!(
        store.raw(&LocalFile::State.aside_name("previous")).unwrap(),
        sealed
    );
}

#[test]
fn a_wrong_phrase_writes_nothing() {
    let (folder, _) = mac_world(5);
    let before = folder.files();
    let store = Arc::new(MemoryStore::new());
    let mut engine = phone(
        "wrongaaaaaaaaaaaaaaaaaaaaa",
        Arc::clone(&folder),
        store,
        &entropy(99),
        'w',
    );
    let outcome = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(outcome.status, ChainStatus::Missing);
    assert_eq!(folder.files(), before);
}

struct Cancelling {
    inner: Arc<MemoryFolder>,
    token: Mutex<Option<CancelToken>>,
}

impl SyncFolder for Cancelling {
    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError> {
        self.inner.list(path)
    }
    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError> {
        if let Some(token) = self.token.lock().as_ref() {
            token.cancel();
        }
        self.inner.read(path, max_bytes)
    }
    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError> {
        self.inner.write(path, bytes)
    }
    fn create_directory(&self, path: &str) -> Result<(), FolderError> {
        self.inner.create_directory(path)
    }
    fn remove(&self, path: &str) -> Result<(), FolderError> {
        self.inner.remove(path)
    }
}

#[test]
fn cancelling_mid_cycle_ends_offline_and_the_next_cycle_finishes() {
    let (folder, entropy) = mac_world(6);
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    for seq in 2..6 {
        mac_log(
            &keys,
            &folder,
            "app",
            seq,
            &json!([{ "k": format!("zz:{seq}"), "h": format!("0muorpc00.000{seq}.{MAC}"), "v": seq }]),
            &format!("maaaaaaaaaaaaaaaaaaaaaaaa{}", (b'c' + seq as u8) as char),
        );
    }
    let cancelling = Arc::new(Cancelling {
        inner: Arc::clone(&folder),
        token: Mutex::new(None),
    });
    let store = Arc::new(MemoryStore::new());
    SyncEngine::prepare_fresh(store.as_ref(), "cancelaaaaaaaaaaaaaaaaaaa", &[]).unwrap();
    let mut engine = SyncEngine::new(
        "cancelaaaaaaaaaaaaaaaaaaa",
        &entropy,
        Arc::clone(&cancelling) as Arc<dyn SyncFolder>,
        "file:///sync/",
        store as Arc<dyn LocalStore>,
        options(START, 'x'),
    )
    .unwrap();
    *cancelling.token.lock() = Some(engine.cancel_token());
    let cut = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(cut.status, ChainStatus::Unavailable);
    *cancelling.token.lock() = None;
    let done = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(done.status, ChainStatus::Ok);
    assert_eq!(done.pending, 0);
    let past = engine
        .cycle(&browsing("Renamed"), false, Some(std::time::Instant::now()))
        .unwrap();
    assert_eq!(
        past.status,
        ChainStatus::Unavailable,
        "a passed deadline stops before writing"
    );
}

fn seed_odd_files(
    folder: &MemoryFolder,
    keys: &SyncKeys,
    app: &str,
) -> [(&'static str, Vec<u8>); 5] {
    let odd = [
        (
            "oaaaaaaaaaaaaaaaaaaaaaaaab",
            b"random bytes that are not sealed".to_vec(),
        ),
        (
            "oaaaaaaaaaaaaaaaaaaaaaaaac",
            keys.seal(
                b"{\"v\":2,\"kind\":\"log\",\"device\":\"future\",\"seq\":1,\"at\":5,\"ops\":[]}",
                &keys.scope_tag("app"),
                "oaaaaaaaaaaaaaaaaaaaaaaaac",
            )
            .unwrap(),
        ),
        (
            "oaaaaaaaaaaaaaaaaaaaaaaaad",
            keys.seal(
                b"{\"v\":1,\"kind\":\"delta\"}",
                &keys.scope_tag("app"),
                "oaaaaaaaaaaaaaaaaaaaaaaaad",
            )
            .unwrap(),
        ),
        (
            "oaaaaaaaaaaaaaaaaaaaaaaaae",
            keys.seal(
                b"{not json",
                &keys.scope_tag("app"),
                "oaaaaaaaaaaaaaaaaaaaaaaaae",
            )
            .unwrap(),
        ),
        (
            "oaaaaaaaaaaaaaaaaaaaaaaaaf",
            keys.seal(
                b"\xff\xfe",
                &keys.scope_tag("app"),
                "oaaaaaaaaaaaaaaaaaaaaaaaaf",
            )
            .unwrap(),
        ),
    ];
    for (id, bytes) in &odd {
        folder.put(&format!("{app}/{id}.nns"), bytes, START - 1000, true);
    }
    let mut truncated = keys
        .seal(b"{}", &keys.scope_tag("app"), "oaaaaaaaaaaaaaaaaaaaaaaaag")
        .unwrap();
    truncated.truncate(20);
    folder.put(
        &format!("{app}/oaaaaaaaaaaaaaaaaaaaaaaaag.nns"),
        &truncated,
        START - 1000,
        true,
    );
    folder.put(
        &format!("{app}/baaaaaaaaaaaaaaaaaaaaaaaab.nns"),
        &vec![0u8; 70_000],
        START,
        true,
    );
    folder.put(
        &format!("{app}/paaaaaaaaaaaaaaaaaaaaaaaab.nns"),
        b"",
        START,
        false,
    );
    folder.put_placeholder(&format!("{app}/.qaaaaaaaaaaaaaaaaaaaaaaaab.nns.icloud"));
    odd
}

#[test]
fn a_huge_folder_is_read_in_bounded_steps_and_odd_files_are_left_alone() {
    let (folder, entropy) = mac_world(7);
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    let filler = "x".repeat(3000);
    for seq in 2..122u64 {
        let id = format!(
            "n{:a>25}",
            seq.to_string()
                .chars()
                .map(|c| (b'a' + c.to_digit(10).unwrap() as u8) as char)
                .collect::<String>()
        );
        mac_log(
            &keys,
            &folder,
            "app",
            seq,
            &json!([{ "k": format!("zz:{seq}"), "h": format!("0muorpc00.{:04}.{MAC}", seq), "v": filler }]),
            &id,
        );
    }
    let app = format!("{}/{}", keys.chain_tag(), keys.scope_tag("app"));
    let odd = seed_odd_files(&folder, &keys, &app);
    let store = Arc::new(MemoryStore::new());
    SyncEngine::prepare_fresh(store.as_ref(), "hugeaaaaaaaaaaaaaaaaaaaaaa", &[]).unwrap();
    let limits = Limits {
        max_file_bytes: 64 * 1024,
        max_read_bytes: 100 * 1024,
    };
    let mut engine = SyncEngine::new(
        "hugeaaaaaaaaaaaaaaaaaaaaaa",
        &entropy,
        Arc::clone(&folder) as Arc<dyn SyncFolder>,
        "file:///sync/",
        store as Arc<dyn LocalStore>,
        EngineOptions {
            limits,
            ..options(START, 'h')
        },
    )
    .unwrap();
    let mut cycles = 0;
    let mut zz = 0;
    loop {
        cycles += 1;
        let outcome = engine.cycle(&browsing("iPhone"), false, None).unwrap();
        assert_eq!(outcome.status, ChainStatus::Ok);
        if let Some(snapshot) = outcome.snapshot {
            zz = snapshot.view.devices.len();
        }
        if outcome.pending <= 2 || cycles > 20 {
            break;
        }
    }
    assert!(
        cycles > 2,
        "a 100 KiB budget needs several cycles for 360 KiB of files, took {cycles}"
    );
    assert!(cycles <= 20);
    assert_eq!(zz, 2);
    for (id, bytes) in &odd {
        assert_eq!(
            folder.file(&format!("{app}/{id}.nns")).as_ref(),
            Some(bytes),
            "the phone never rewrites or deletes {id}"
        );
    }
    assert!(
        folder
            .downloads()
            .iter()
            .any(|d| d.contains("paaaaaaaaaaaaaaaaaaaaaaaab"))
    );
    assert!(
        folder
            .downloads()
            .iter()
            .any(|d| d.contains("qaaaaaaaaaaaaaaaaaaaaaaaab"))
    );
}

#[test]
fn two_phones_writing_at_once_converge() {
    let (folder, entropy) = mac_world(8);
    let a = Arc::new(Mutex::new(phone(
        "twoaaaaaaaaaaaaaaaaaaaaaaa",
        Arc::clone(&folder),
        Arc::new(MemoryStore::new()),
        &entropy,
        'a',
    )));
    let b = Arc::new(Mutex::new(phone(
        "twobbbbbbbbbbbbbbbbbbbbbbb",
        Arc::clone(&folder),
        Arc::new(MemoryStore::new()),
        &entropy,
        'b',
    )));
    for round in 0..4 {
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let threads: Vec<_> = [Arc::clone(&a), Arc::clone(&b)]
            .into_iter()
            .map(|engine| {
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    let mut local = browsing(&format!("Phone {round}"));
                    if let Some(tabs) = local.tabs.as_mut() {
                        tabs[0].url = format!("https://example.com/{round}");
                    }
                    engine.lock().cycle(&local, false, None).unwrap()
                })
            })
            .collect();
        for thread in threads {
            assert_eq!(thread.join().unwrap().status, ChainStatus::Ok);
        }
    }
    let view = |engine: &Arc<Mutex<SyncEngine>>| {
        let mut e = engine.lock();
        e.forget_view();
        e.cycle(&browsing("Phone 9"), false, None)
            .unwrap()
            .snapshot
            .unwrap()
            .view
    };
    let (left, right) = (view(&a), view(&b));
    assert_eq!(left.devices.len(), 3);
    assert_eq!(right.devices.len(), 3);
    let tabs = |v: &ardia_mobile_sync::companion::View| {
        v.profiles[0]
            .device_tabs
            .iter()
            .map(|d| d.tabs[0].url.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        tabs(&left),
        vec!["https://example.com/3".to_owned()],
        "the first phone sees the other's last write"
    );
    assert_eq!(
        tabs(&right),
        vec!["https://example.com/a".to_owned()],
        "and the other sees the first phone's"
    );
    for view in [&left, &right] {
        for device in &view.profiles[0].device_tabs {
            let seen = view
                .devices
                .iter()
                .find(|d| d.id == device.device_id)
                .and_then(|d| d.last_seen);
            assert!(
                device.last_seen.is_some(),
                "open tabs carry when their device was last seen"
            );
            assert_eq!(device.last_seen, seen, "and it matches the device list");
        }
    }
}

#[test]
fn async_cycles_run_off_the_caller() {
    let (folder, entropy) = mac_world(1);
    let engine = AsyncSyncEngine::new(phone(
        "asyncaaaaaaaaaaaaaaaaaaaaa",
        folder,
        Arc::new(MemoryStore::new()),
        &entropy,
        's',
    ));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .unwrap();
    let outcome = runtime
        .block_on(engine.cycle(browsing("iPhone"), None))
        .unwrap();
    assert_eq!(outcome.status, ChainStatus::Ok);
}

#[test]
fn stop_retires_and_forgets() {
    let (folder, entropy) = mac_world(10);
    let store = Arc::new(MemoryStore::new());
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    let mut engine = phone(
        "stopaaaaaaaaaaaaaaaaaaaaaa",
        Arc::clone(&folder),
        Arc::clone(&store),
        &entropy,
        't',
    );
    engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert!(engine.stop(&browsing("iPhone"), None).unwrap());
    assert!(
        store.names().is_empty(),
        "stopping removes this device's sync files"
    );
    assert_eq!(
        engine.cycle(&browsing("iPhone"), false, None).unwrap_err(),
        SyncError::Retired
    );
    let readers = typescript_style_merge(folder.as_ref(), &keys, "app", START);
    let device = &readers["dev:stopaaaaaaaaaaaaaaaaaaaaaa"];
    assert!(
        device.is_null(),
        "a retired phone leaves a tombstone for its device record: {device}"
    );
}

struct CollectAll {
    records: Arc<Mutex<IndexMap<String, Value>>>,
}

impl Adapter for CollectAll {
    fn prefix(&self) -> &'static str {
        ""
    }
    fn extract(&mut self, _: &ExtractContext) -> Option<Extraction> {
        None
    }
    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        _: &ApplyRecords,
    ) -> bool {
        let mut records = self.records.lock();
        for key in changed {
            match visible.get(key) {
                Some(v) => records.insert(key.clone(), v.clone()),
                None => records.insert(key.clone(), Value::Null),
            };
        }
        true
    }
}

struct VaultTransport<'a> {
    vault: Vault<'a>,
    scope: &'a str,
}

impl Transport for VaultTransport<'_> {
    fn write(&self, _: &str, _: &str) -> Result<String, TransportError> {
        Err(TransportError::Failed("read only".into()))
    }
    fn read(&self, _: &str, known: &[String]) -> Result<Listing, TransportError> {
        Ok(self.vault.read(self.scope, known).unwrap().listing)
    }
    fn remove(&self, _: &str, _: &[String]) -> Result<(), TransportError> {
        Err(TransportError::Failed("read only".into()))
    }
}

fn typescript_style_merge(
    folder: &dyn SyncFolder,
    keys: &SyncKeys,
    scope: &str,
    now: i64,
) -> IndexMap<String, Value> {
    let records = Arc::new(Mutex::new(IndexMap::new()));
    let cancel = CancelToken::new();
    let transport = VaultTransport {
        vault: Vault {
            folder,
            keys,
            cancel: &cancel,
            limits: Limits::default(),
            now,
        },
        scope,
    };
    let mut state = ScopeState::default();
    let mut adapters: Vec<Box<dyn Adapter>> = vec![Box::new(CollectAll {
        records: Arc::clone(&records),
    })];
    let mut clock: Clock = ardia_mobile_sync::clock::clock("verifieraaaaaaaaaaaaaaaaaa", None, now);
    let now_fn = move || now;
    sync_scope(SyncScopeArgs {
        scope,
        state: &mut state,
        transport: &transport,
        adapters: &mut adapters,
        clock: &mut clock,
        device: "verifieraaaaaaaaaaaaaaaaaa",
        now: &now_fn,
        options: ScopeOptions {
            compact_after_files: usize::MAX,
            ..ScopeOptions::default()
        },
    })
    .unwrap();

    records.lock().clone()
}

fn copy_tree(from: &Path, to: &MemoryFolder, prefix: &str) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), to, &path);
        } else {
            to.put(&path, &std::fs::read(entry.path()).unwrap(), START, true);
        }
    }
}

#[test]
fn a_folder_written_by_typescript_opens_and_syncs_in_rust() {
    let dir = vectors().join("ts-folder");
    let manifest = load("ts-folder/manifest.json");
    let entropy = hex(manifest["entropy"].as_str().unwrap());
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    assert_eq!(keys.chain_tag(), manifest["chainTag"].as_str().unwrap());
    let fs = FsFolder::new(&dir);
    let cancel = CancelToken::new();
    let vault = Vault {
        folder: &fs,
        keys: &keys,
        cancel: &cancel,
        limits: Limits::default(),
        now: START,
    };
    for file in manifest["files"].as_array().unwrap() {
        let listing = vault
            .read(file["scope"].as_str().unwrap(), &[])
            .unwrap()
            .listing;
        let found = listing
            .files
            .iter()
            .find(|(id, _)| id == file["id"].as_str().unwrap())
            .unwrap_or_else(|| {
                panic!(
                    "every TypeScript file opens: {:?} {:?} {:?}",
                    listing.pending,
                    listing.damaged,
                    listing.files.len()
                )
            });
        assert_eq!(found.1, file["payload"].as_str().unwrap());
        assert!(parse_sync_file(&found.1).is_some());
    }
    let local = std::fs::read(dir.join("local/sync-state.nns")).unwrap();
    let state: Value =
        serde_json::from_slice(&keys.open(&local, "local", "state").unwrap()).unwrap();
    assert_eq!(canonical(&state), canonical(&manifest["state"]));

    let folder = Arc::new(MemoryFolder::new());
    copy_tree(&dir, &folder, "");
    let store = Arc::new(MemoryStore::new());
    store.put_raw(LocalFile::State.name(), &local);
    let device = manifest["device"].as_str().unwrap();
    let mut engine = SyncEngine::new(
        device,
        &entropy,
        folder as Arc<dyn SyncFolder>,
        "file:///sync/",
        store as Arc<dyn LocalStore>,
        options(START, 'u'),
    )
    .unwrap();
    let outcome = engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(outcome.status, ChainStatus::Ok);
    let view = outcome.snapshot.unwrap().view;
    assert_eq!(
        view.profiles.len(),
        3,
        "the TypeScript phone's saved state loads and its profiles come back"
    );
}

fn write_rust_folder(out: &Path) {
    let manifest = load("ts-folder/manifest.json");
    let entropy = hex(manifest["entropy"].as_str().unwrap());
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    if out.exists() {
        std::fs::remove_dir_all(out).unwrap();
    }
    std::fs::create_dir_all(out).unwrap();
    let source = vectors().join("ts-folder").join(keys.chain_tag());
    let target = out.join(keys.chain_tag());
    for scope in std::fs::read_dir(&source).unwrap() {
        let scope = scope.unwrap();
        std::fs::create_dir_all(target.join(scope.file_name())).unwrap();
        for file in std::fs::read_dir(scope.path()).unwrap() {
            let file = file.unwrap();
            std::fs::copy(
                file.path(),
                target.join(scope.file_name()).join(file.file_name()),
            )
            .unwrap();
        }
    }
    let folder: Arc<dyn SyncFolder> = Arc::new(FsFolder::new(out));
    let store: Arc<dyn LocalStore> = Arc::new(FsStore::new(out.join("local")));
    let device = "rustphoneaaaaaaaaaaaaaaaaa";
    SyncEngine::prepare_fresh(store.as_ref(), device, &[]).unwrap();
    let now = START + 3_600_000;
    let mut engine = SyncEngine::new(
        device,
        &entropy,
        Arc::clone(&folder),
        "file:///rust-folder/",
        Arc::clone(&store),
        options(now, 'r'),
    )
    .unwrap();
    let mut local = browsing("Rust iPhone");
    local.visits = Some(vec![LocalVisitRecord {
        url: "https://rust.example/".into(),
        title: "Rust".into(),
        visited_at_ms: vec![now - 10_000, now - 5_000],
        profile_sync_id: None,
    }]);
    let first = engine.cycle(&local, false, None).unwrap();
    let view = first.snapshot.unwrap().view;
    let profile = view.profiles[0].sync_id.clone();
    let mac = view
        .devices
        .iter()
        .find(|d| d.kind == ardia_mobile_sync::companion::view::DeviceKind::Mac)
        .unwrap()
        .id
        .clone();
    engine
        .send(
            "https://rust.example/sent",
            "Sent",
            &mac,
            &profile,
            "rustsendaaaaaaaaaaaaaaaaaa",
            None,
        )
        .unwrap();
    engine
        .add_bookmark("https://rust.example/bookmark", "Bookmark", &profile)
        .unwrap();
    let owner = view.profiles[0].logins_owner.clone();
    let sealed = engine
        .seal_password("hunter2", "https://rust.example", "luke", &entropy)
        .unwrap();
    engine
        .save_login(&owner, "https://rust.example", "luke", &sealed, &profile)
        .unwrap();
    engine.cycle(&local, false, None).unwrap();
    engine.cycle(&local, false, None).unwrap();
    drop(engine);
    let scopes: serde_json::Map<String, Value> = manifest["scopes"].as_object().unwrap().clone();
    let mut visible = serde_json::Map::new();
    for scope in scopes.keys() {
        let merged = typescript_style_merge(folder.as_ref(), &keys, scope, now);
        let shown: serde_json::Map<String, Value> =
            merged.into_iter().filter(|(_, v)| !v.is_null()).collect();
        visible.insert(scope.clone(), Value::Object(shown));
    }
    let state: Value = serde_json::from_slice(
        &keys
            .open(
                &std::fs::read(out.join("local/sync-state.nns")).unwrap(),
                "local",
                "state",
            )
            .unwrap(),
    )
    .unwrap();
    let manifest = json!({ "entropy": manifest["entropy"], "chainTag": keys.chain_tag(), "scopes": scopes, "state": state, "now": now, "visible": visible });
    std::fs::write(
        out.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap() + "\n",
    )
    .unwrap();
}

#[test]
fn a_folder_written_by_rust_opens_in_rust_and_typescript_checks_it() {
    let out = vectors().join("rust-folder");
    if std::env::var_os("ARDIA_WRITE_RUST_FOLDER").is_some() {
        write_rust_folder(&out);
    }
    let manifest = load("rust-folder/manifest.json");
    let keys = SyncKeys::from_entropy(&hex(manifest["entropy"].as_str().unwrap())).unwrap();
    let folder = FsFolder::new(&out);
    let now = manifest["now"].as_i64().unwrap();
    let mut rust_files = 0;
    for (scope, tag) in manifest["scopes"].as_object().unwrap() {
        assert_eq!(keys.scope_tag(scope), tag.as_str().unwrap());
        let cancel = CancelToken::new();
        let listing = Vault {
            folder: &folder,
            keys: &keys,
            cancel: &cancel,
            limits: Limits::default(),
            now,
        }
        .read(scope, &[])
        .unwrap()
        .listing;
        assert!(listing.damaged.is_empty() && listing.pending.is_empty());
        for (_, payload) in &listing.files {
            assert!(parse_sync_file(payload).is_some());
            rust_files += usize::from(payload.contains("rustphoneaaaaaaaaaaaaaaaaa"));
        }
        let merged = typescript_style_merge(&folder, &keys, scope, now);
        let shown: serde_json::Map<String, Value> =
            merged.into_iter().filter(|(_, v)| !v.is_null()).collect();
        assert_eq!(
            canonical(&Value::Object(shown)),
            canonical(&manifest["visible"][scope]),
            "{scope}"
        );
    }
    assert!(
        rust_files >= 4,
        "the fixture holds files the Rust phone wrote"
    );
    let state: Value = serde_json::from_slice(
        &keys
            .open(
                &std::fs::read(out.join("local/sync-state.nns")).unwrap(),
                "local",
                "state",
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(canonical(&state), canonical(&manifest["state"]));
}

struct FlakyFolder {
    inner: Arc<MemoryFolder>,
    failing: std::sync::atomic::AtomicBool,
}

impl SyncFolder for FlakyFolder {
    fn list(&self, path: &str) -> Result<Vec<FolderEntry>, FolderError> {
        self.inner.list(path)
    }

    fn read(&self, path: &str, max_bytes: u64) -> Result<Vec<u8>, FolderError> {
        self.inner.read(path, max_bytes)
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), FolderError> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(FolderError::Io("disk full".into()));
        }
        self.inner.write(path, bytes)
    }

    fn create_directory(&self, path: &str) -> Result<(), FolderError> {
        self.inner.create_directory(path)
    }

    fn remove(&self, path: &str) -> Result<(), FolderError> {
        self.inner.remove(path)
    }
}

fn journaled_sends(store: &MemoryStore, keys: &SyncKeys) -> Vec<String> {
    let Some(sealed) = store.raw(LocalFile::Journal.name()) else {
        return Vec::new();
    };
    let opened = keys
        .open(
            &sealed,
            ardia_mobile_sync::keys::LOCAL_SCOPE_TAG,
            LocalFile::Journal.seal_id(),
        )
        .unwrap();
    let journal: Value = serde_json::from_slice(&opened).unwrap();
    journal["entries"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|entry| {
            let batch: Value = serde_json::from_str(entry["batch"].as_str().unwrap()).unwrap();
            batch["ops"].as_array().cloned().unwrap_or_default()
        })
        .filter_map(|op| op["k"].as_str().map(str::to_owned))
        .filter(|key| key.starts_with("send:"))
        .collect()
}

#[test]
fn a_trimmed_send_batch_is_journaled_before_it_goes_out_and_only_its_sends_count() {
    let (seeded, entropy) = mac_world(9);
    let keys = SyncKeys::from_entropy(&entropy).unwrap();
    let folder = Arc::new(FlakyFolder {
        inner: seeded,
        failing: std::sync::atomic::AtomicBool::new(false),
    });
    let store = Arc::new(MemoryStore::new());
    let clock = Arc::new(std::sync::atomic::AtomicI64::new(START));
    let device = "trimaaaaaaaaaaaaaaaaaaaaaa";
    let trimmed = "trimmedaaaaaaaaaaaaaaaaaaa";
    let carried = "carriedaaaaaaaaaaaaaaaaaaa";
    let day = 86_400_000;
    let week = 7 * day;
    SyncEngine::prepare_fresh(store.as_ref(), device, &[]).unwrap();
    let open = |prefix: char| {
        let now = Arc::clone(&clock);
        SyncEngine::new(
            device,
            &entropy,
            Arc::clone(&folder) as Arc<dyn SyncFolder>,
            "file:///sync/",
            Arc::clone(&store) as Arc<dyn LocalStore>,
            EngineOptions {
                now: Arc::new(move || now.load(Ordering::SeqCst)),
                file_ids: counter_ids(prefix),
                ..EngineOptions::default()
            },
        )
        .unwrap()
    };

    let mut engine = open('t');
    let view = engine
        .cycle(&browsing("iPhone"), false, None)
        .unwrap()
        .snapshot
        .unwrap()
        .view;
    let profile = view.profiles[0].sync_id.clone();
    engine
        .send(
            "https://trimmed.example/",
            "Trimmed",
            MAC,
            &profile,
            trimmed,
            Some(START),
        )
        .unwrap();
    engine
        .send(
            "https://carried.example/",
            "Carried",
            MAC,
            &profile,
            carried,
            Some(START + day),
        )
        .unwrap();
    folder.failing.store(true, Ordering::SeqCst);
    let unwritten = engine.cycle(&browsing("iPhone"), false, None);
    assert_eq!(
        journaled_sends(&store, &keys),
        vec![format!("send:{trimmed}"), format!("send:{carried}")],
        "{unwritten:?}"
    );
    drop(engine);

    folder.failing.store(false, Ordering::SeqCst);
    clock.store(START + week + 1, Ordering::SeqCst);
    store.fail_writes(&[LocalFile::State]);
    let mut engine = open('u');
    let unsaved = engine.cycle(&browsing("iPhone"), false, None);
    assert_eq!(
        journaled_sends(&store, &keys),
        vec![format!("send:{carried}")],
        "{unsaved:?}"
    );
    drop(engine);

    store.fail_writes(&[]);
    let mut engine = open('v');
    engine.cycle(&browsing("iPhone"), false, None).unwrap();
    assert_eq!(
        engine.send_state(carried, Some(&profile)).unwrap(),
        ardia_mobile_sync::companion::SendState::Published
    );
    assert_ne!(
        engine.send_state(trimmed, Some(&profile)).unwrap(),
        ardia_mobile_sync::companion::SendState::Published
    );
}
