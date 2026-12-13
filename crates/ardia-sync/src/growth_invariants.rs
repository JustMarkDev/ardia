use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_state::actions::{Action, ProfilePatch};
use ardia_state::bookmarks::{BookmarkNode, BookmarkTree};
use ardia_state::history::{History, HistoryEntry};
use ardia_state::ids::IdGen;
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;
use ardia_state::sync::{ProfileLink, SyncDoc};
use ardia_state::sync_api::SyncState;
use ardia_state::sync_engine::apply_batches::{ApplyBatch, NATIVE_SAVE_MS, Step, chunks_of};
use ardia_state::sync_engine::scope::{
    Adapter, ApplyRecords, ExtractContext, Extraction, ScopeOptions, ScopeState, SyncRecord,
    SyncScopeArgs, sync_scope,
};
use ardia_state::sync_engine::sync_core::SyncKeys;
use ardia_state::sync_engine::{Clock, IndexMap, IndexSet, canonical};
use ardia_state::{BookmarkId, BrowserState, BrowserStore, ProfileId};
use base64::Engine;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::adapters::data_engine::fake::FakeEngine;
use super::adapters::data_engine::{EngineHook, HOOK};
use super::adapters::extensions::extension_key;
use super::adapters::passwords::key_of as password_key;
use super::adapters::tests_support::MemoryTransport;
use super::adapters::{self, DeviceDetails};
use super::commits::ensure_sgen;
use super::keys::{FileKeyStore, KeyStore};
use super::store::invariants::{self, GrowthLimits, GrowthSample};
use super::store::{Entry, RealFs, SyncStore, Txn, store_root};
use super::vault::{PlainFolders, Ubiquity, Vault};
use super::{APP_SCOPE, SyncEngine, profile_scope};

const CYCLES: usize = 50;
const RELAUNCHES: usize = 10;

thread_local! {
    static TEST_MONOTONIC_MS: Cell<f64> = const { Cell::new(1_000.0) };
}

fn test_monotonic() -> f64 {
    TEST_MONOTONIC_MS.with(Cell::get)
}

fn reset_monotonic() {
    TEST_MONOTONIC_MS.with(|clock| clock.set(1_000.0));
}

fn advance_monotonic(ms: f64) {
    TEST_MONOTONIC_MS.with(|clock| clock.set(clock.get() + ms));
}
const ALL_SYNC_TYPES: [&str; 7] = [
    "settings",
    "pinned",
    "bookmarks",
    "history",
    "tabs",
    "passwords",
    "extensions",
];

#[derive(Default)]
pub(super) struct EngineData {
    extensions: Vec<Value>,
    installing_extensions: Vec<String>,
    extension_applies: Vec<Value>,
    pub(super) logins: Vec<(String, String, String)>,
    partial_origins: HashSet<String>,
    fail_extension_ids: HashSet<String>,
}

pub(super) struct Node {
    pub(super) engine: Arc<SyncEngine>,
    pub(super) store: Arc<BrowserStore>,
    pub(super) fake: Arc<FakeEngine>,
    pub(super) data: Arc<Mutex<EngineData>>,
    dir: tempfile::TempDir,
    _quiet: Option<ardia_telemetry::counts::CountingNothing>,
}

fn fresh_store(launch: &str) -> Arc<BrowserStore> {
    let mut state = BrowserState::from_session(
        SessionData::fresh(LoadOptions::default()),
        1_795_000_000_000,
    );
    let engine = state.engine_profile(&ProfileId::default_profile());
    Arc::make_mut(&mut state.bookmarks).insert(engine.clone(), Arc::new(empty_bookmark_tree()));
    Arc::make_mut(&mut state.history).insert(engine, Arc::new(History::from_entries(Vec::new())));
    Arc::new(BrowserStore::in_memory(state, IdGen::with_launch(launch)))
}

fn empty_bookmark_tree() -> BookmarkTree {
    bookmark_tree(Vec::new())
}

pub(super) fn bookmark_tree(nodes: Vec<(&str, &str, Option<&str>, &str)>) -> BookmarkTree {
    let mut list = Vec::new();
    let mut kids: IndexMap<String, Vec<BookmarkId>> = IndexMap::new();
    for (id, parent, url, title) in &nodes {
        kids.entry((*parent).to_owned())
            .or_default()
            .push(BookmarkId::new(*id));
        list.push(match url {
            Some(url) => BookmarkNode::Url {
                id: BookmarkId::new(*id),
                parent_id: BookmarkId::new(*parent),
                title: (*title).into(),
                url: (*url).into(),
                favicon: None,
                added_at: 10,
                sync_key: None,
            },
            None => BookmarkNode::Folder {
                id: BookmarkId::new(*id),
                parent_id: Some(BookmarkId::new(*parent)),
                title: (*title).into(),
                children: Vec::new(),
                added_at: 10,
                sync_key: None,
            },
        });
    }
    for root in ["bar@default", "other@default"] {
        list.push(BookmarkNode::Folder {
            id: BookmarkId::new(root),
            parent_id: None,
            title: root.into(),
            children: Vec::new(),
            added_at: 0,
            sync_key: None,
        });
    }
    for node in list.iter_mut() {
        if let BookmarkNode::Folder { id, children, .. } = node {
            *children = kids.get(id.as_str()).cloned().unwrap_or_default();
        }
    }
    BookmarkTree::from_nodes("", list, 0)
}

fn wire_fake_engine(fake: &Arc<FakeEngine>, data: Arc<Mutex<EngineData>>) {
    fake.answer(move |name, args| {
        let mut data = data.lock();
        match name {
            "ac_history_add" | "ac_history_delete_urls" => Some(json!({ "ok": true })),
            "ac_extensions_sync_state" => Some(json!({
                "ready": true,
                "extensions": data.extensions,
                "pending": data.installing_extensions,
                "settling": [],
                "queued": [],
                "intents": [],
            })),
            "ac_extensions_sync_apply" => {
                let id = args.get("id").and_then(Value::as_str)?;
                if data.fail_extension_ids.contains(id) {
                    return None;
                }
                data.extension_applies.push(args.clone());
                if args.get("installOnly") == Some(&Value::Bool(true)) {
                    if !data.installing_extensions.iter().any(|p| p == id) {
                        data.installing_extensions.push(id.to_owned());
                    }
                    Some(json!({ "state": "queued" }))
                } else {
                    Some(json!({ "ok": true }))
                }
            }
            "ac_passwords_logins" => {
                let list: Vec<Value> = data
                    .logins
                    .iter()
                    .map(|(o, u, p)| {
                        json!({
                            "realm": format!("{o}/"),
                            "username": u,
                            "password": p,
                            "created": 1000.0,
                            "modified": 1000.0,
                            "revision": format!("r:{o}:{u}"),
                        })
                    })
                    .collect();
                Some(json!({ "logins": list }))
            }
            "ac_passwords_replace" => {
                let origin = args["origin"].as_str()?.to_owned();
                let username = args["username"].as_str()?.to_owned();
                let password = args["password"].as_str()?.to_owned();
                if data.partial_origins.contains(&origin) {
                    if !data
                        .logins
                        .iter()
                        .any(|(o, u, p)| o == &origin && u == &username && p == &password)
                    {
                        data.logins
                            .push((origin.clone(), username.clone(), password));
                    }
                    return Some(json!({ "partial": [format!("r:{origin}:{username}")] }));
                }
                if let Some(existing) = data
                    .logins
                    .iter_mut()
                    .find(|(o, u, _)| o == &origin && u == &username)
                {
                    existing.2 = password;
                } else {
                    data.logins.push((origin, username, password));
                }
                Some(json!({ "ok": true }))
            }
            "ac_passwords_remove_synced" => {
                let origin = args["origin"].as_str()?.to_owned();
                let username = args["username"].as_str()?.to_owned();
                data.logins
                    .retain(|(o, u, _)| !(o == &origin && u == &username));
                Some(json!({ "ok": true }))
            }
            _ => None,
        }
    });
}

pub(super) fn install_fake(engine: &SyncEngine, fake: Arc<FakeEngine>) {
    engine.memory.lock().slot::<EngineHook>(HOOK).0 = Some(fake);
}

fn node_with_ubiquity(name: &str, ubiquity: Arc<dyn Ubiquity>) -> Node {
    let quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let dir = tempfile::tempdir().unwrap();
    let store = fresh_store(name);
    let engine = SyncEngine::with_parts(
        dir.path(),
        true,
        store.clone(),
        None,
        Box::new(FileKeyStore::new(dir.path())),
        ubiquity,
        name.to_owned(),
        DeviceDetails {
            version: Some("0.3.0".into()),
            os: Some("macOS 26.1".into()),
        },
    );
    let data = Arc::new(Mutex::new(EngineData::default()));
    let fake = FakeEngine::new();
    wire_fake_engine(&fake, data.clone());
    install_fake(&engine, fake.clone());
    engine.hooks.lock().monotonic = Some(test_monotonic);
    engine.prepare();
    Node {
        engine,
        store,
        fake,
        data,
        dir,
        _quiet: quiet,
    }
}

pub(super) fn node(name: &str) -> Node {
    node_with_ubiquity(name, Arc::new(PlainFolders))
}

fn reopen_node(
    dir: &Path,
    store: Arc<BrowserStore>,
    data: Arc<Mutex<EngineData>>,
    name: &str,
    launch: &str,
    failing: &[&str],
    closed: &[ProfileId],
) -> (Arc<SyncEngine>, Arc<FakeEngine>) {
    let engine = SyncEngine::with_parts(
        dir,
        true,
        store,
        None,
        Box::new(FileKeyStore::new(dir)),
        Arc::new(PlainFolders),
        name.to_owned(),
        DeviceDetails::default(),
    );
    let fake = FakeEngine::new();
    wire_fake_engine(&fake, data);
    fake.failing
        .lock()
        .extend(failing.iter().map(|s| (*s).to_owned()));
    fake.closed.lock().extend(closed.iter().cloned());
    install_fake(&engine, fake.clone());
    {
        let mut hooks = engine.hooks.lock();
        hooks.launch = Some(launch.to_owned());
        hooks.monotonic = Some(test_monotonic);
    }
    engine.prepare();
    (engine, fake)
}

pub(super) fn enable_all_types(engine: &SyncEngine) {
    for kind in ALL_SYNC_TYPES {
        assert!(engine.set_type_synced(kind, true));
    }
}

fn pair(a: &Node, b: &Node, folder: &Path) {
    let path = folder.to_string_lossy().into_owned();
    enable_all_types(&a.engine);
    enable_all_types(&b.engine);
    a.engine.turn_on(&path).unwrap();
    install_fake(&a.engine, a.fake.clone());
    a.engine.run_cycle_now(false, true);
    let phrase = a.engine.recovery_words().unwrap().join(" ");
    b.engine.enter_phrase(&path, &phrase).unwrap();
    install_fake(&b.engine, b.fake.clone());
    for _ in 0..3 {
        b.engine.run_cycle_now(false, true);
        a.engine.run_cycle_now(false, true);
    }
    assert!(!b.engine.published().joining);
    assert_eq!(a.engine.published().status.state, SyncState::Updated);
    assert_eq!(b.engine.published().status.state, SyncState::Updated);
}

fn head_of(engine: &SyncEngine) -> super::store::Head {
    engine.store.as_ref().unwrap().lock().head().clone()
}

fn sample_of(cycle: usize, engine: &SyncEngine, vault: Option<&Path>) -> GrowthSample {
    let head = head_of(engine);
    invariants::after_commit(&head).unwrap();
    GrowthSample::measure(cycle, &head, &store_root(engine.data_dir()), vault)
}

fn compact_engine_store(engine: &SyncEngine) {
    let mut inner = engine.inner.lock();
    let made = inner.writer.with_store(|store, at| store.compact(at));
    inner.writer.regenerated(made).unwrap();
}

fn history_entry(i: usize, now: i64) -> HistoryEntry {
    HistoryEntry {
        url: format!("https://example.com/page-{i:04}"),
        title: format!("Page {i}"),
        favicon: None,
        visits: 2,
        last_visit: now - (i as i64) * 1000,
        visit_times: vec![now - (i as i64) * 1000 - 500, now - (i as i64) * 1000],
    }
}

fn bookmark_uuid(i: usize) -> String {
    format!("{i:08x}-1111-4111-8111-{i:012x}")
}

fn ext_id(i: usize) -> String {
    let ch = char::from(b'a' + (i % 16) as u8);
    let next = char::from(b'a' + ((i + 1) % 16) as u8);
    format!(
        "{}{}",
        ch.to_string().repeat(30),
        next.to_string().repeat(2)
    )
}

fn ext_entry(id: &str) -> Value {
    json!({
        "id": id,
        "syncable": true,
        "version": "1.0.0",
        "approved": true,
        "userDisabled": false,
        "incognito": false,
        "pinned": true,
    })
}

fn seed_remote_engine_data(
    node: &Node,
    history_count: usize,
    bm_count: usize,
    ext_count: usize,
    pw_count: usize,
) {
    let now = ardia_state::store::now_ms();
    let default = ProfileId::default_profile();
    let mut next = (*node.store.snapshot()).clone();
    let engine = next.engine_profile(&default);
    let entries: Vec<HistoryEntry> = (0..history_count).map(|i| history_entry(i, now)).collect();
    Arc::make_mut(&mut next.history)
        .insert(engine.clone(), Arc::new(History::from_entries(entries)));
    let uuids: Vec<String> = (1..=bm_count).map(bookmark_uuid).collect();
    let urls: Vec<String> = (1..=bm_count)
        .map(|i| format!("https://bm.example.com/{i}"))
        .collect();
    let titles: Vec<String> = (1..=bm_count).map(|i| format!("Bookmark {i}")).collect();
    let bm_nodes: Vec<(&str, &str, Option<&str>, &str)> = (0..bm_count)
        .map(|i| {
            (
                uuids[i].as_str(),
                "bar@default",
                Some(urls[i].as_str()),
                titles[i].as_str(),
            )
        })
        .collect();
    Arc::make_mut(&mut next.bookmarks).insert(engine, Arc::new(bookmark_tree(bm_nodes)));
    node.store.replace(next);

    let mut data = node.data.lock();
    for i in 0..ext_count {
        data.extensions.push(ext_entry(&ext_id(i)));
    }
    for i in 0..pw_count {
        data.logins.push((
            format!("https://login-{i}.example.com"),
            format!("user-{i}"),
            format!("secret-{i}"),
        ));
    }
}

fn profile_scope_of(engine: &SyncEngine) -> String {
    let sync_id = engine.doc.lock().profiles["default"].sync_id.clone();
    profile_scope(&sync_id)
}

#[test]
fn closed_profile_waits_untried_with_o1_growth_then_applies_once_on_open() {
    reset_monotonic();
    let folder = tempfile::tempdir().unwrap();
    let a = node("Closed A");
    let b = node("Closed B");
    pair(&a, &b, folder.path());

    let default = ProfileId::default_profile();
    let settled_ext = ext_id(10);
    a.data.lock().extensions.push(ext_entry(&settled_ext));
    a.engine.run_cycle_now(false, true);
    b.engine.run_cycle_now(false, true);
    let scope_name = profile_scope_of(&b.engine);
    assert!(
        head_of(&b.engine).scopes[&scope_name]
            .base
            .contains_key(&extension_key(&settled_ext)),
        "settled extension key should be in base before closing profile"
    );
    {
        let mut data_b = b.data.lock();
        data_b.extensions.clear();
        data_b.installing_extensions.clear();
        data_b.extension_applies.clear();
    }

    b.fake.closed.lock().push(default.clone());
    b.fake.calls.lock().clear();

    seed_remote_engine_data(&a, 100, 25, 5, 5);
    a.engine.run_cycle_now(false, true);

    let before_close_batches = head_of(&b.engine).scopes[&scope_name]
        .applying
        .iter()
        .flatten()
        .count();
    let mut samples = Vec::new();
    for cycle in 1..=CYCLES {
        b.engine.run_cycle_now(false, cycle == 1 || cycle == CYCLES);
        let head = head_of(&b.engine);
        let sample = sample_of(cycle, &b.engine, Some(folder.path()));
        assert_eq!(
            sample.active_applying_batches, 0,
            "cycle {cycle}: {sample:?}"
        );
        assert_eq!(sample.active_applying_steps, 0, "cycle {cycle}: {sample:?}");
        let engine_batches: Vec<&str> = head.scopes[&scope_name]
            .applying
            .iter()
            .flatten()
            .filter(|batch| matches!(batch.p.as_str(), "h:" | "bm:" | "ext:" | "pws:"))
            .filter(|batch| batch.ok.is_none())
            .map(|batch| batch.p.as_str())
            .collect();
        assert!(
            engine_batches.is_empty(),
            "cycle {cycle}: closed profile journaled active applying batches for {engine_batches:?}"
        );
        assert!(
            head.scopes[&scope_name].applying.iter().flatten().count() <= before_close_batches,
            "cycle {cycle}: closed profile added applying batches"
        );
        samples.push(sample);
    }

    let limits = GrowthLimits::strict_settled(2, 0);
    invariants::check_growth_bound(&samples, &limits).unwrap();

    let head = head_of(&b.engine);
    let waiting = &head.scopes[&scope_name].unapplied;
    for prefix in ["h:", "bm:", "ext:", "pws:"] {
        assert!(
            waiting.iter().any(|k| k.starts_with(prefix)),
            "expected pending {prefix} keys while profile is closed: {waiting:?}"
        );
    }
    let closed_calls = b.fake.names();
    assert!(
        closed_calls.is_empty(),
        "closed profile must not call any native engine RPCs: {closed_calls:?}"
    );

    b.fake.closed.lock().clear();
    b.engine.run_cycle_now(false, true);
    let state = b.store.snapshot();
    assert_eq!(state.history_of(&default).unwrap().len(), 100);
    let bm = state.bookmarks_of(&default).unwrap();
    for i in 1..=25 {
        assert!(bm.get(&bookmark_uuid(i)).is_some(), "missing bookmark {i}");
    }
    let applied_ext_ids: BTreeSet<String> = b
        .data
        .lock()
        .extension_applies
        .iter()
        .filter_map(|args| args.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert!(
        applied_ext_ids.contains(&settled_ext),
        "already-settled extension missing locally must reconcile once profile opens: {applied_ext_ids:?}"
    );
    for i in 0..5 {
        assert!(
            applied_ext_ids.contains(&ext_id(i)),
            "waiting extension {i} must install once profile opens"
        );
    }
    assert_eq!(b.data.lock().extension_applies.len(), 6);
    assert_eq!(b.data.lock().logins.len(), 5);

    let after_open = head_of(&b.engine);
    let left = &after_open.scopes[&scope_name].unapplied;
    for prefix in ["h:", "bm:", "ext:", "pws:"] {
        assert!(
            !left.iter().any(|k| k.starts_with(prefix)),
            "expected {prefix} keys to clear once opened: {left:?}"
        );
    }

    let applies_after_open = b.data.lock().extension_applies.len();
    let mut steady = Vec::new();
    for cycle in 1..=10 {
        b.engine.run_cycle_now(false, false);
        steady.push(sample_of(cycle, &b.engine, Some(folder.path())));
    }
    invariants::check_growth_bound(&steady, &GrowthLimits::strict_settled(2, 0)).unwrap();
    assert_eq!(
        b.data.lock().extension_applies.len(),
        applies_after_open,
        "opened profile changes must apply only once"
    );

    let before_retire = steady.last().unwrap().clone();
    assert!(before_retire.applying_batches > 0);
    advance_monotonic(NATIVE_SAVE_MS + 1_000.0);
    b.engine.run_cycle_now(false, false);
    let after_retire = sample_of(1, &b.engine, Some(folder.path()));
    assert_eq!(
        after_retire.applying_batches, 0,
        "completed batches should retire once NATIVE_SAVE_MS elapses"
    );
    assert!(after_retire.snapshot_bytes < before_retire.snapshot_bytes);
}

#[test]
fn persistent_apply_refusal_stays_o1_across_50_cycles_and_10_relaunches() {
    reset_monotonic();
    let folder = tempfile::tempdir().unwrap();
    let a = node("Refuse A");
    let b = node("Refuse B");
    pair(&a, &b, folder.path());

    let default = ProfileId::default_profile();
    let saved_tree = b.store.snapshot().bookmarks_of(&default).unwrap().clone();
    {
        let mut next = (*b.store.snapshot()).clone();
        let engine = next.engine_profile(&default);
        Arc::make_mut(&mut next.bookmarks).shift_remove(&engine);
        b.store.replace(next);
    }
    let refusing_rpcs = [
        "ac_history_add",
        "ac_extensions_sync_apply",
        "ac_passwords_logins",
    ];
    b.fake
        .failing
        .lock()
        .extend(refusing_rpcs.iter().map(|s| (*s).to_owned()));
    b.engine.hooks.lock().launch = Some("launch-0".into());

    seed_remote_engine_data(&a, 60, 15, 4, 4);
    a.engine.run_cycle_now(false, true);

    let mut single_launch = Vec::new();
    for cycle in 1..=CYCLES {
        b.engine.run_cycle_now(false, false);
        let head = head_of(&b.engine);
        invariants::bounded_applying(&head, 1).unwrap();
        let sample = sample_of(cycle, &b.engine, Some(folder.path()));
        single_launch.push(sample);
    }
    assert!(
        single_launch.last().unwrap().active_applying_batches >= 1,
        "refusing adapters must write ahead at least one active batch"
    );
    let mut single_limits = GrowthLimits::strict_settled(2, 1);
    single_limits.max_applying_steps = Some(single_launch[0].active_applying_steps);
    invariants::check_growth_bound(&single_launch, &single_limits).unwrap();

    b.engine.shutdown();

    let mut relaunch_samples = Vec::new();
    let mut current: Option<Arc<SyncEngine>> = None;
    for r in 1..=RELAUNCHES {
        if let Some(prev) = current.take() {
            prev.shutdown();
        }
        let launch_id = format!("launch-{r}");
        let (reopened, _fake) = reopen_node(
            b.dir.path(),
            b.store.clone(),
            b.data.clone(),
            "Refuse B",
            &launch_id,
            &refusing_rpcs,
            &[],
        );
        let mut pre_compact = Vec::new();
        for cycle in 1..=5 {
            reopened.run_cycle_now(false, false);
            let head = head_of(&reopened);
            invariants::bounded_applying(&head, 3).unwrap();
            pre_compact.push(sample_of(cycle, &reopened, Some(folder.path())));
        }
        invariants::check_growth_bound(&pre_compact, &GrowthLimits::strict_settled(2, 3)).unwrap();
        compact_engine_store(&reopened);
        let head = head_of(&reopened);
        invariants::bounded_applying(&head, 3).unwrap();
        let scope_name = profile_scope_of(&reopened);
        let h_count = head.scopes[&scope_name]
            .applying
            .iter()
            .flatten()
            .filter(|batch| batch.p == "h:")
            .count();
        assert!(
            h_count <= 1,
            "relaunch {r} held {h_count} batches for recoverable prefix h:"
        );
        for unextracted in ["bm:", "pws:"] {
            let count = head.scopes[&scope_name]
                .applying
                .iter()
                .flatten()
                .filter(|batch| batch.p == unextracted)
                .count();
            assert!(
                count <= 2,
                "relaunch {r} held {count} batches for prefix {unextracted}"
            );
        }
        relaunch_samples.push(sample_of(r, &reopened, Some(folder.path())));
        current = Some(reopened);
    }
    let relaunch_limits = GrowthLimits::relaunch_bounded(3, 3);
    invariants::check_growth_bound(&relaunch_samples, &relaunch_limits).unwrap();

    if let Some(prev) = current.take() {
        prev.shutdown();
    }
    {
        let mut next = (*b.store.snapshot()).clone();
        let engine = next.engine_profile(&default);
        Arc::make_mut(&mut next.bookmarks).insert(engine, saved_tree);
        b.store.replace(next);
    }
    let (healed, _fake) = reopen_node(
        b.dir.path(),
        b.store.clone(),
        b.data.clone(),
        "Refuse B",
        "launch-healed",
        &[],
        &[],
    );
    healed.run_cycle_now(false, true);
    assert_eq!(b.store.snapshot().history_of(&default).unwrap().len(), 60);
    assert_eq!(b.data.lock().logins.len(), 4);
    healed.shutdown();
}

#[test]
fn partial_failure_settles_succeeding_keys_and_keeps_retrying_keys_o1() {
    reset_monotonic();
    let folder = tempfile::tempdir().unwrap();
    let a = node("Partial A");
    let b = node("Partial B");
    pair(&a, &b, folder.path());

    {
        let mut data_a = a.data.lock();
        data_a.logins.push((
            "https://ok-1.example.com".into(),
            "alice".into(),
            "pass-1".into(),
        ));
        data_a.logins.push((
            "https://ok-2.example.com".into(),
            "bob".into(),
            "pass-2".into(),
        ));
        data_a.logins.push((
            "https://partial-1.example.com".into(),
            "carol".into(),
            "pass-3".into(),
        ));
        data_a.logins.push((
            "https://partial-2.example.com".into(),
            "dave".into(),
            "pass-4".into(),
        ));
    }
    {
        let mut data_b = b.data.lock();
        data_b
            .partial_origins
            .insert("https://partial-1.example.com".into());
        data_b
            .partial_origins
            .insert("https://partial-2.example.com".into());
    }
    a.engine.run_cycle_now(false, true);

    b.engine.hooks.lock().launch = Some("partial-launch-0".into());
    let mut samples = Vec::new();
    for cycle in 1..=CYCLES {
        b.engine.run_cycle_now(false, false);
        let head = head_of(&b.engine);
        invariants::bounded_applying(&head, 1).unwrap();
        samples.push(sample_of(cycle, &b.engine, Some(folder.path())));
    }
    invariants::check_growth_bound(&samples, &GrowthLimits::strict_settled(2, 1)).unwrap();

    let scope_name = profile_scope_of(&b.engine);
    let head = head_of(&b.engine);
    let scope = &head.scopes[&scope_name];
    let ok1 = password_key("https://ok-1.example.com", "alice");
    let ok2 = password_key("https://ok-2.example.com", "bob");
    let p1 = password_key("https://partial-1.example.com", "carol");
    let p2 = password_key("https://partial-2.example.com", "dave");
    assert!(scope.base.contains_key(&ok1));
    assert!(scope.base.contains_key(&ok2));
    assert!(!scope.unapplied.contains(&ok1));
    assert!(!scope.unapplied.contains(&ok2));
    assert!(scope.unapplied.contains(&p1));
    assert!(scope.unapplied.contains(&p2));

    struct PartialAdapter {
        local: IndexMap<String, Value>,
        succeeds: HashSet<String>,
    }

    impl Adapter for PartialAdapter {
        fn prefix(&self) -> &str {
            "pf:"
        }

        fn extract(&mut self, _cx: &ExtractContext) -> Option<Extraction> {
            Some(Extraction::of(self.local.clone()))
        }

        fn apply(
            &mut self,
            visible: &IndexMap<String, Value>,
            changed: &IndexSet<String>,
            records: &ApplyRecords,
        ) -> bool {
            let mut all = true;
            for key in changed {
                if self.succeeds.contains(key) {
                    if let Some(value) = visible.get(key) {
                        self.local.insert(key.clone(), value.clone());
                    }
                    records.landed(key);
                } else {
                    all = false;
                }
            }
            all
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(SyncKeys::new(&[17u8; 32]));
    let mut store = SyncStore::open(dir.path(), Arc::new(RealFs)).unwrap();
    let doc = SyncDoc {
        enabled: true,
        device_id: Some("ME".into()),
        ..SyncDoc::default()
    };
    let mut state = ScopeState {
        joined: true,
        ..ScopeState::default()
    };
    let sgen = ensure_sgen(&mut state);
    for key in ["pf:ok-1", "pf:ok-2", "pf:bad-1", "pf:bad-2"] {
        state.put_record(
            key,
            SyncRecord {
                h: "0mwwsalis.0000.REMOTE".into(),
                v: json!({ "k": key, "v": 2 }),
                o: ("REMOTE".into(), 1),
            },
        );
        state.unapplied.push(key.to_owned());
    }
    let mut scopes = super::Scopes::new();
    scopes.insert(APP_SCOPE.to_owned(), state.clone());
    let mut sgens = std::collections::BTreeMap::new();
    sgens.insert(APP_SCOPE.to_owned(), sgen.clone());
    store
        .install(super::store::Generation {
            setup: Some("su-partial".into()),
            device: Some("ME".into()),
            doc,
            scopes,
            sgens,
            clock: None,
            effects: Vec::new(),
            carry_effects: false,
            keys: Some(keys),
        })
        .unwrap();

    let transport = MemoryTransport::default();
    let mut clock = Clock::new("ME", None);
    let mut adapter = PartialAdapter {
        local: IndexMap::new(),
        succeeds: HashSet::from(["pf:ok-1".to_owned(), "pf:ok-2".to_owned()]),
    };
    let mut partial_samples = Vec::new();
    let now = || 1_795_000_000_000i64;
    for cycle in 1..=CYCLES {
        let launch = if cycle <= 35 {
            "p-launch-1"
        } else {
            "p-launch-2"
        };
        run_scope_into_store(
            &mut store,
            APP_SCOPE,
            &sgen,
            &mut state,
            &transport,
            std::slice::from_mut(&mut adapter),
            &mut clock,
            "ME",
            launch,
            &now,
        );
        let head = store.head().clone();
        invariants::bounded_applying(&head, 1).unwrap();
        partial_samples.push(GrowthSample::measure(
            cycle,
            &head,
            &store_root(dir.path()),
            None,
        ));
    }
    assert!(state.base.contains_key("pf:ok-1"));
    assert!(state.base.contains_key("pf:ok-2"));
    assert!(!state.base.contains_key("pf:bad-1"));
    assert!(!state.base.contains_key("pf:bad-2"));
    assert_eq!(state.unapplied, vec!["pf:bad-1", "pf:bad-2"]);
    assert_eq!(state.applying.iter().flatten().count(), 1);
    invariants::check_growth_bound(&partial_samples[..35], &GrowthLimits::strict_settled(2, 1))
        .unwrap();
    invariants::check_growth_bound(&partial_samples[35..], &GrowthLimits::strict_settled(37, 1))
        .unwrap();
}

struct FailVaultWritesGuard;

impl FailVaultWritesGuard {
    fn enable() -> FailVaultWritesGuard {
        super::vault::FAIL_WRITES.with(|flag| flag.set(true));
        FailVaultWritesGuard
    }
}

impl Drop for FailVaultWritesGuard {
    fn drop(&mut self) {
        super::vault::FAIL_WRITES.with(|flag| flag.set(false));
    }
}

struct HeldUbiquity(Arc<Mutex<HashSet<PathBuf>>>);

impl Ubiquity for HeldUbiquity {
    fn downloading(&self, path: &Path) -> bool {
        self.0.lock().contains(path)
    }

    fn start_download(&self, _path: &Path) {}
}

#[test]
fn persistent_vault_and_transport_failure_keeps_local_edits_and_store_o1() {
    reset_monotonic();
    let folder = tempfile::tempdir().unwrap();
    let a = node("Net A");
    let b = node("Net B");
    pair(&a, &b, folder.path());

    let default = ProfileId::default_profile();
    let chain = {
        let words = a.engine.recovery_words().unwrap().join(" ");
        let keys = SyncKeys::new(
            &ardia_state::sync_engine::sync_core::phrase::entropy(&words).unwrap()[..],
        );
        folder.path().join(keys.chain_tag())
    };
    let aside = folder.path().join("chain-aside");
    std::fs::rename(&chain, &aside).unwrap();

    a.store
        .dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("searchEngine", "duckduckgo"),
            from_sync: false,
        })
        .unwrap();
    let window = a
        .store
        .dispatch(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: Some(default.clone()),
            url: Some("https://offline-edit.example.com/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let tab = a.store.snapshot().windows[&window].tab_ids[0].clone();
    a.store
        .dispatch(Action::SetPin {
            tab,
            pin: Some(TabPin::Row),
        })
        .unwrap();
    seed_remote_engine_data(&a, 20, 5, 2, 2);

    let mut missing_samples = Vec::new();
    for cycle in 1..=CYCLES {
        a.engine.run_cycle_now(false, false);
        assert_eq!(a.engine.published().status.state, SyncState::Stalled);
        missing_samples.push(sample_of(cycle, &a.engine, Some(folder.path())));
    }
    invariants::check_growth_bound(&missing_samples, &GrowthLimits::strict_settled(2, 0)).unwrap();
    assert_eq!(a.store.snapshot().settings.search_engine, "duckduckgo");
    assert_eq!(a.store.snapshot().history_of(&default).unwrap().len(), 20);

    std::fs::rename(&aside, &chain).unwrap();
    a.engine.run_cycle_now(false, true);
    assert_eq!(a.engine.published().status.state, SyncState::Updated);

    let scope_dirs: Vec<PathBuf> = std::fs::read_dir(&chain)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    assert!(!scope_dirs.is_empty());
    let fail_writes = FailVaultWritesGuard::enable();

    a.store
        .dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("searchEngine", "kagi"),
            from_sync: false,
        })
        .unwrap();

    let mut push_fail_samples = Vec::new();
    for cycle in 1..=CYCLES {
        a.engine.run_cycle_now(false, false);
        assert_eq!(a.engine.published().status.state, SyncState::Stalled);
        let sample = sample_of(cycle, &a.engine, Some(folder.path()));
        assert!(
            sample.journal_files <= 1,
            "cycle {cycle} accumulated {} journal files",
            sample.journal_files
        );
        assert_eq!(sample.outbox_ops, 0, "cycle {cycle} leaked outbox ops");
        push_fail_samples.push(sample);
    }
    invariants::check_growth_bound(&push_fail_samples, &GrowthLimits::strict_settled(2, 0))
        .unwrap();

    drop(fail_writes);
    a.engine.run_cycle_now(false, true);
    assert_eq!(a.engine.published().status.state, SyncState::Updated);
    let after_push = sample_of(1, &a.engine, Some(folder.path()));
    assert_eq!(after_push.journal_files, 0);
    assert_eq!(after_push.outbox_ops, 0);

    b.engine.run_cycle_now(false, true);
    assert_eq!(b.store.snapshot().settings.search_engine, "kagi");

    let held = Arc::new(Mutex::new(HashSet::new()));
    let c = node_with_ubiquity("Held C", Arc::new(HeldUbiquity(held.clone())));
    enable_all_types(&c.engine);
    let phrase = a.engine.recovery_words().unwrap().join(" ");
    c.engine
        .enter_phrase(&folder.path().to_string_lossy(), &phrase)
        .unwrap();
    install_fake(&c.engine, c.fake.clone());
    for dir in &scope_dirs {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.path().is_file() {
                held.lock().insert(entry.path());
            }
        }
    }
    assert!(!held.lock().is_empty());
    let wanted_cli_pill = !c.store.snapshot().settings.show_cli_pill;
    c.store
        .dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("showCliPill", wanted_cli_pill),
            from_sync: false,
        })
        .unwrap();
    let mut held_samples = Vec::new();
    for cycle in 1..=CYCLES {
        c.engine.run_cycle_now(false, false);
        let published = c.engine.published();
        assert!(
            published.status.pending > 0,
            "cycle {cycle} must report pending downloads while held"
        );
        assert!(
            published.view.first_sync,
            "cycle {cycle} must remain in first_sync while downloads are held"
        );
        let held_head = head_of(&c.engine);
        assert!(
            held_head
                .scopes
                .values()
                .any(|scope| scope.pending_since.as_ref().is_some_and(|p| !p.is_empty())),
            "cycle {cycle} must track held files in scope pending_since"
        );
        held_samples.push(sample_of(cycle, &c.engine, Some(folder.path())));
    }
    invariants::check_growth_bound(&held_samples, &GrowthLimits::strict_settled(2, 0)).unwrap();

    held.lock().clear();
    for _ in 0..4 {
        c.engine.run_cycle_now(false, true);
        a.engine.run_cycle_now(false, true);
    }
    let recovered = c.engine.published();
    assert_eq!(recovered.status.pending, 0);
    assert_eq!(recovered.status.state, SyncState::Updated);
    assert!(!recovered.joining);
    let recovered_head = head_of(&c.engine);
    assert!(
        recovered_head
            .scopes
            .values()
            .all(|scope| scope.pending_since.as_ref().is_none_or(IndexMap::is_empty)),
        "pending_since must drain once held downloads finish"
    );
    assert_eq!(c.store.snapshot().settings.search_engine, "kagi");
    assert_eq!(c.store.snapshot().history_of(&default).unwrap().len(), 20);
    assert_eq!(
        a.store.snapshot().settings.show_cli_pill,
        wanted_cli_pill,
        "pending local edit made while held must sync to peers once downloads finish"
    );
}

fn duplicate_history_batches(count: usize, keys_per_batch: usize, now: i64) -> Vec<ApplyBatch> {
    let mut k = IndexMap::new();
    for i in 0..keys_per_batch {
        let key = format!("h:https://bloated.example.com/item-{i:04}");
        let to = canonical(&json!({ "t": format!("Bloated {i}"), "n": 1, "vt": [now - i as i64] }));
        k.insert(key, (None, Some(to)));
    }
    (0..count)
        .map(|n| ApplyBatch {
            id: now - (count as i64) + n as i64,
            p: "h:".into(),
            l: format!("old-version-launch-{n}"),
            at: now - (count as i64) + n as i64,
            done: None,
            r: None,
            f: Some(1),
            ok: None,
            cut: None,
            k: k.clone(),
            settled: HashSet::new(),
            superseded: HashSet::new(),
        })
        .collect()
}

#[test]
fn upgrading_bloated_store_collapses_50_duplicate_batches_to_o1() {
    reset_monotonic();
    let now = ardia_state::store::now_ms();
    let folder = tempfile::tempdir().unwrap();
    let a = node("Upgrade A");
    let b = node("Upgrade B");
    pair(&a, &b, folder.path());

    let scope_name = profile_scope_of(&b.engine);
    let dup_batches = duplicate_history_batches(50, 40, now);
    b.engine.shutdown();

    let bloated_snapshot_bytes = {
        let keys = {
            let device = b.engine.doc.lock().device_id.clone().unwrap();
            let raw = FileKeyStore::new(b.dir.path()).load(&device).unwrap();
            Arc::new(SyncKeys::new(&raw))
        };
        let mut store = SyncStore::open(b.dir.path(), Arc::new(RealFs)).unwrap();
        store.unlock(keys).unwrap();
        let mut head = store.head().clone();
        let mut state = head.scopes[&scope_name].clone();
        for (key, (_, to)) in &dup_batches[0].k {
            state.put_record(
                key,
                SyncRecord {
                    h: "0mwwsalis.0000.REMOTE".into(),
                    v: serde_json::from_str(to.as_deref().unwrap()).unwrap(),
                    o: ("REMOTE".into(), 1),
                },
            );
            state.unapplied.push(key.clone());
        }
        state.applying = Some(dup_batches.clone());
        let sgen = head.sgens[&scope_name].clone();
        let base = head.id;
        store
            .commit(
                base,
                Txn {
                    setup: head.setup.clone(),
                    entries: vec![Entry::reset(&scope_name, &sgen, &state)],
                    ..Txn::default()
                },
            )
            .unwrap();
        let at = store.head().id;
        store.compact(at).unwrap();
        head = store.head().clone();
        let sample = GrowthSample::measure(0, &head, &store_root(b.dir.path()), None);
        assert_eq!(sample.active_applying_batches, 50);
        assert_eq!(sample.active_applying_steps, 2000);
        store.close();
        sample.snapshot_bytes
    };

    let (reopened, _fake) = reopen_node(
        b.dir.path(),
        b.store.clone(),
        b.data.clone(),
        "Upgrade B",
        "upgraded-launch",
        &["ac_history_add"],
        &[],
    );
    reopened.run_cycle_now(false, false);
    compact_engine_store(&reopened);

    let after_upgrade = sample_of(1, &reopened, Some(folder.path()));
    assert!(
        after_upgrade.active_applying_batches <= 1,
        "expected <= 1 active applying batch after upgrade collapse, got {}",
        after_upgrade.active_applying_batches
    );
    assert!(
        after_upgrade.active_applying_steps <= 40,
        "expected <= 40 active applying steps after collapse, got {}",
        after_upgrade.active_applying_steps
    );
    assert!(
        after_upgrade.snapshot_bytes * 10 < bloated_snapshot_bytes,
        "upgraded snapshot ({}) should shrink dramatically from bloated ({bloated_snapshot_bytes})",
        after_upgrade.snapshot_bytes
    );

    let mut samples = vec![after_upgrade];
    for cycle in 2..=CYCLES {
        reopened.run_cycle_now(false, false);
        samples.push(sample_of(cycle, &reopened, Some(folder.path())));
    }
    invariants::check_growth_bound(&samples, &GrowthLimits::strict_settled(2, 1)).unwrap();
    reopened.shutdown();

    let mut legacy_scope = ScopeState {
        joined: true,
        applying: Some(duplicate_history_batches(50, 40, now)),
        ..ScopeState::default()
    };
    hold_unapplied_history(&mut legacy_scope, &dup_batches[0].k);
    let legacy = migrate_legacy_scope(legacy_scope, "Legacy Upgrade");
    let after_migrate = sample_of(0, &legacy.engine, Some(legacy.vault.path()));
    assert_eq!(
        after_migrate.applying_batches, 1,
        "legacy migration must collapse 50 duplicate batches to 1 before installing generation 1"
    );
    assert_eq!(after_migrate.applying_steps, 40);
    assert!(
        after_migrate.snapshot_bytes * 5 < legacy.sealed_bytes,
        "migrated snapshot ({}) should be far smaller than bloated legacy state ({})",
        after_migrate.snapshot_bytes,
        legacy.sealed_bytes
    );
    legacy.cycles_stay_flat();
}

fn growing_history_batches(count: usize, first_keys: usize, now: i64) -> Vec<ApplyBatch> {
    let step = |i: usize| {
        let to = canonical(
            &json!({ "t": format!("Growing {i} {}", "x".repeat(512)), "n": 1, "vt": [now - i as i64] }),
        );
        (
            format!("h:https://growing.example.com/item-{i:04}"),
            (None, Some(to)),
        )
    };
    (0..count)
        .map(|n| ApplyBatch {
            id: now - (count as i64) + n as i64,
            p: "h:".into(),
            l: "a-0.2.50-launch".into(),
            at: now - (count as i64) + n as i64,
            done: None,
            r: None,
            f: Some(1),
            ok: None,
            cut: None,
            k: (0..first_keys + n).map(step).collect(),
            settled: HashSet::new(),
            superseded: HashSet::new(),
        })
        .collect()
}

fn hold_unapplied_history(state: &mut ScopeState, steps: &IndexMap<String, Step>) {
    for (key, (_, to)) in steps {
        state.put_record(
            key,
            SyncRecord {
                h: "0mwwsalis.0000.REMOTE".into(),
                v: serde_json::from_str(to.as_deref().unwrap()).unwrap(),
                o: ("REMOTE".into(), 1),
            },
        );
        state.unapplied.push(key.clone());
    }
}

struct LegacyMigration {
    engine: Arc<SyncEngine>,
    sealed_bytes: u64,
    vault: tempfile::TempDir,
    _dir: tempfile::TempDir,
}

impl LegacyMigration {
    fn cycles_stay_flat(self) {
        let mut samples = Vec::new();
        for cycle in 1..=CYCLES {
            self.engine.run_cycle_now(false, false);
            samples.push(sample_of(cycle, &self.engine, Some(self.vault.path())));
        }
        invariants::check_growth_bound(&samples, &GrowthLimits::strict_settled(2, 1)).unwrap();
        self.engine.shutdown();
    }
}

fn migrate_legacy_scope(legacy_scope: ScopeState, name: &str) -> LegacyMigration {
    let legacy_dir = tempfile::tempdir().unwrap();
    let legacy_vault = tempfile::tempdir().unwrap();
    let entropy = [23u8; 32];
    let keys = Arc::new(SyncKeys::new(&entropy));
    let vault = Vault::new(legacy_vault.path(), keys.clone(), Arc::new(PlainFolders));
    vault.create_chain().unwrap();
    let device = "LEGACYDEV".to_owned();
    assert!(FileKeyStore::new(legacy_dir.path()).save(&entropy, &device));

    let mut legacy_doc = SyncDoc {
        enabled: true,
        folder: Some(legacy_vault.path().to_string_lossy().into_owned()),
        device_id: Some(device.clone()),
        ..SyncDoc::default()
    };
    legacy_doc.profiles.insert(
        "default".into(),
        ProfileLink {
            sync_id: "sync-prof-1".into(),
            enabled: true,
            extra: Default::default(),
        },
    );
    for kind in ALL_SYNC_TYPES {
        legacy_doc.types.insert(kind.to_owned(), true);
    }
    std::fs::write(
        legacy_dir.path().join("sync.json"),
        serde_json::to_vec(&legacy_doc.to_value()).unwrap(),
    )
    .unwrap();

    let checkpoint = json!({
        "version": 1,
        "device": device,
        "covers": 0,
        "scopes": {
            "app": ScopeState { joined: true, ..ScopeState::default() }.to_value(),
            "p:sync-prof-1": legacy_scope.to_value(),
        },
    });
    let sealed = keys
        .seal_local(checkpoint.to_string().as_bytes(), "state")
        .unwrap();
    let encoded_legacy = base64::engine::general_purpose::STANDARD.encode(&sealed);
    std::fs::write(legacy_dir.path().join("sync-state.nns"), &encoded_legacy).unwrap();

    let (engine, _fake) = reopen_node(
        legacy_dir.path(),
        fresh_store(name),
        Arc::new(Mutex::new(EngineData::default())),
        name,
        "migrated-launch",
        &["ac_history_add"],
        &[],
    );
    LegacyMigration {
        engine,
        sealed_bytes: encoded_legacy.len() as u64,
        vault: legacy_vault,
        _dir: legacy_dir,
    }
}

#[test]
fn upgrading_from_a_legacy_state_bloated_by_a_growing_failing_set_keeps_one_step_per_change() {
    reset_monotonic();
    let now = ardia_state::store::now_ms();
    let batches = growing_history_batches(200, 40, now);
    let distinct = batches.last().unwrap().k.len();
    let mut legacy_scope = ScopeState {
        joined: true,
        ..ScopeState::default()
    };
    hold_unapplied_history(&mut legacy_scope, &batches.last().unwrap().k);
    let bloated_steps: usize = batches.iter().map(|b| b.k.len()).sum();
    legacy_scope.applying = Some(batches);
    let legacy = migrate_legacy_scope(legacy_scope, "Growing Legacy Upgrade");
    let after_migrate = sample_of(0, &legacy.engine, Some(legacy.vault.path()));
    assert!(bloated_steps > 50 * distinct);
    assert_eq!(
        after_migrate.applying_steps, distinct,
        "a legacy state whose failing set grew every cycle must keep one step per key change, not one per cycle"
    );
    assert!(
        after_migrate.snapshot_bytes * 20 < legacy.sealed_bytes,
        "migrated snapshot ({}) should be far smaller than the bloated legacy state ({})",
        after_migrate.snapshot_bytes,
        legacy.sealed_bytes
    );
    legacy.cycles_stay_flat();
}

struct RefusingWrapper {
    inner: Box<dyn Adapter>,
    refused: Arc<Mutex<BTreeSet<String>>>,
}

impl RefusingWrapper {
    fn new(inner: Box<dyn Adapter>, refused: Arc<Mutex<BTreeSet<String>>>) -> RefusingWrapper {
        RefusingWrapper { inner, refused }
    }
}

impl Adapter for RefusingWrapper {
    fn prefix(&self) -> &str {
        self.inner.prefix()
    }

    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        self.inner.extract(cx)
    }

    fn apply(
        &mut self,
        _visible: &IndexMap<String, Value>,
        _changed: &IndexSet<String>,
        _records: &ApplyRecords,
    ) -> bool {
        self.refused.lock().insert(self.inner.prefix().to_owned());
        false
    }

    fn apply_waits(&self) -> bool {
        self.inner.apply_waits()
    }

    fn edited_at(&self, value: &Value) -> Option<i64> {
        self.inner.edited_at(value)
    }

    fn extracts_only_from(&self) -> Option<u64> {
        self.inner.extracts_only_from()
    }

    fn adopt_remote_on_join(&self) -> bool {
        self.inner.adopt_remote_on_join()
    }

    fn publish_after_pull(&self) -> bool {
        self.inner.publish_after_pull()
    }

    fn session_backed(&self) -> bool {
        self.inner.session_backed()
    }

    fn extract_uses_base(&self) -> bool {
        self.inner.extract_uses_base()
    }

    fn saves_whole(&self) -> bool {
        self.inner.saves_whole()
    }
}

#[allow(clippy::too_many_arguments)]
fn run_scope_into_store<A: Adapter>(
    store: &mut SyncStore,
    scope: &str,
    sgen: &str,
    state: &mut ScopeState,
    transport: &MemoryTransport,
    adapters: &mut [A],
    clock: &mut Clock,
    device: &str,
    launch: &str,
    now: &dyn Fn() -> i64,
) {
    let mut boxed: Vec<Box<dyn Adapter + '_>> = adapters
        .iter_mut()
        .map(|a| Box::new(BorrowAdapter(a)) as Box<dyn Adapter + '_>)
        .collect();
    run_boxed_into_store(
        store, scope, sgen, state, transport, &mut boxed, clock, device, launch, now,
    );
}

struct BorrowAdapter<'a, A: Adapter>(&'a mut A);

impl<A: Adapter> Adapter for BorrowAdapter<'_, A> {
    fn prefix(&self) -> &str {
        self.0.prefix()
    }
    fn extract(&mut self, cx: &ExtractContext) -> Option<Extraction> {
        self.0.extract(cx)
    }
    fn apply(
        &mut self,
        visible: &IndexMap<String, Value>,
        changed: &IndexSet<String>,
        records: &ApplyRecords,
    ) -> bool {
        self.0.apply(visible, changed, records)
    }
    fn apply_waits(&self) -> bool {
        self.0.apply_waits()
    }
    fn edited_at(&self, value: &Value) -> Option<i64> {
        self.0.edited_at(value)
    }
    fn extracts_only_from(&self) -> Option<u64> {
        self.0.extracts_only_from()
    }
    fn adopt_remote_on_join(&self) -> bool {
        self.0.adopt_remote_on_join()
    }
    fn publish_after_pull(&self) -> bool {
        self.0.publish_after_pull()
    }
    fn session_backed(&self) -> bool {
        self.0.session_backed()
    }
    fn extract_uses_base(&self) -> bool {
        self.0.extract_uses_base()
    }
    fn saves_whole(&self) -> bool {
        self.0.saves_whole()
    }
}

#[allow(clippy::too_many_arguments)]
fn run_boxed_into_store<'b>(
    store: &mut SyncStore,
    scope: &str,
    sgen: &str,
    state: &mut ScopeState,
    transport: &MemoryTransport,
    adapters: &mut [Box<dyn Adapter + 'b>],
    clock: &mut Clock,
    device: &str,
    launch: &str,
    now: &dyn Fn() -> i64,
) {
    state.track_touched();
    let held_store = std::cell::RefCell::new(store);
    let persist_applying = |batch: &ApplyBatch| {
        let mut store = held_store.borrow_mut();
        let base = store.head().id;
        let setup = store.head().setup.clone();
        let entries = chunks_of(batch)
            .into_iter()
            .map(|chunk| Entry::Applying {
                scope: scope.to_owned(),
                sgen: sgen.to_owned(),
                chunk,
            })
            .collect();
        store
            .commit(
                base,
                Txn {
                    setup,
                    entries,
                    ..Txn::default()
                },
            )
            .map(|_| ())
            .map_err(|e| ardia_state::sync_engine::scope::TransportError::Failed(e.to_string()))
    };
    let options = ScopeOptions {
        persist_applying: Some(Box::new(persist_applying)),
        launch: launch.to_owned(),
        monotonic: test_monotonic,
        ..ScopeOptions::default()
    };
    sync_scope(SyncScopeArgs {
        scope,
        state,
        transport,
        adapters,
        clock,
        device,
        now,
        options,
    })
    .unwrap();
    let store = held_store.into_inner();
    let (records, base_keys) = state.take_touched();
    store.owe(scope, records, base_keys);
    let token = store.owed(scope);
    let unchanged = token.records.is_empty()
        && token.base.is_empty()
        && store
            .head()
            .scopes
            .get(scope)
            .is_some_and(|known| known.rest_value() == state.rest_value());
    if !unchanged {
        let base = store.head().id;
        let setup = store.head().setup.clone();
        store
            .commit(
                base,
                Txn {
                    setup,
                    entries: vec![Entry::delta(scope, sgen, state, &token)],
                    owed: vec![token],
                    ..Txn::default()
                },
            )
            .unwrap();
    }
}

#[test]
fn all_registered_sync_engine_adapters_are_enumerated_and_stay_o1() {
    reset_monotonic();
    let folder = tempfile::tempdir().unwrap();
    let a = node("All A");
    let b = node("All B");
    let default = ProfileId::default_profile();
    pair(&a, &b, folder.path());
    for node in [&a, &b] {
        node.store
            .dispatch(Action::UpdateProfile {
                profile: default.clone(),
                patch: ProfilePatch {
                    sync_tabs: Some(true),
                    ..ProfilePatch::default()
                },
            })
            .unwrap();
    }
    assert!(a.engine.set_open_tabs_synced(&default, true));
    assert!(b.engine.set_open_tabs_synced(&default, true));

    let (app_prefixes, profile_prefixes, waited_when_closed, waited_when_open) = {
        let inner = a.engine.inner.lock();
        let device = inner.doc.lock().device_id.clone().unwrap();
        let cx = a.engine.context(&inner, &device, None);
        let app_list = adapters::app_adapters(&cx, false);
        let profile_list = adapters::profile_adapters(&cx, &default, false, true);
        let app_prefixes: BTreeSet<String> =
            app_list.iter().map(|ad| ad.prefix().to_owned()).collect();
        let profile_prefixes: BTreeSet<String> = profile_list
            .iter()
            .map(|ad| ad.prefix().to_owned())
            .collect();
        let waited_when_open: BTreeSet<String> = app_list
            .iter()
            .chain(profile_list.iter())
            .filter(|ad| ad.apply_waits())
            .map(|ad| ad.prefix().to_owned())
            .collect();
        a.fake.closed.lock().push(default.clone());
        let waited_when_closed: BTreeSet<String> = app_list
            .iter()
            .chain(profile_list.iter())
            .filter(|ad| ad.apply_waits())
            .map(|ad| ad.prefix().to_owned())
            .collect();
        a.fake.closed.lock().clear();
        (
            app_prefixes,
            profile_prefixes,
            waited_when_closed,
            waited_when_open,
        )
    };

    let expected_app: BTreeSet<String> =
        ["set:", "share:", "prof:", "pth:", "pta:", "ptab:", "dev:"]
            .into_iter()
            .map(str::to_owned)
            .collect();
    let expected_profile: BTreeSet<String> = [
        "tilefold:",
        "pinrow:",
        "pord:g:",
        "pgc:",
        "pgh:",
        "pin",
        "plet:",
        "otab:",
        "bm:",
        "h:",
        "tabs:",
        "send:",
        "pws:",
        "ext:",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();

    assert_eq!(
        app_prefixes, expected_app,
        "registered app_adapters changed; update growth-invariant fixtures to cover every adapter"
    );
    assert_eq!(
        profile_prefixes, expected_profile,
        "registered profile_adapters changed; update growth-invariant fixtures to cover every adapter"
    );
    assert!(
        waited_when_open.is_empty(),
        "no adapter should wait while profile is open: {waited_when_open:?}"
    );
    assert_eq!(
        waited_when_closed,
        BTreeSet::from([
            "bm:".to_owned(),
            "ext:".to_owned(),
            "h:".to_owned(),
            "pws:".to_owned(),
        ]),
        "every engine-backed adapter must wait when profile is closed"
    );

    a.store
        .dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new().set("searchEngine", "duckduckgo"),
            from_sync: false,
        })
        .unwrap();
    let window = a
        .store
        .dispatch(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: Some(default.clone()),
            url: Some("https://pinned-all.example.com/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let tab = a.store.snapshot().windows[&window].tab_ids[0].clone();
    a.store
        .dispatch(Action::SetPin {
            tab,
            pin: Some(TabPin::Row),
        })
        .unwrap();
    let open_tab = a
        .store
        .dispatch(Action::OpenWindow {
            kind: ardia_state::windows::WindowKind::Main,
            profile: Some(default.clone()),
            url: Some("https://open-all.example.com/".into()),
            frame: None,
        })
        .unwrap()
        .window
        .unwrap();
    let open_tab_id = a.store.snapshot().windows[&open_tab].tab_ids[0].clone();
    let b_device = b.engine.published().device_id.unwrap();
    seed_remote_engine_data(&a, 15, 5, 2, 2);
    a.engine.run_cycle_now(false, true);
    b.engine.run_cycle_now(false, true);
    assert!(a.engine.send_tab(&open_tab_id, &b_device));
    for _ in 0..3 {
        a.engine.run_cycle_now(false, true);
        b.engine.run_cycle_now(false, true);
    }

    let mut steady_a = Vec::new();
    let mut steady_b = Vec::new();
    for cycle in 1..=CYCLES {
        a.engine.run_cycle_now(false, false);
        b.engine.run_cycle_now(false, false);
        steady_a.push(sample_of(cycle, &a.engine, Some(folder.path())));
        steady_b.push(sample_of(cycle, &b.engine, Some(folder.path())));
    }
    invariants::check_growth_bound(&steady_a, &GrowthLimits::strict_settled(2, 0)).unwrap();
    invariants::check_growth_bound(&steady_b, &GrowthLimits::strict_settled(2, 0)).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(SyncKeys::new(&[31u8; 32]));
    let mut store = SyncStore::open(dir.path(), Arc::new(RealFs)).unwrap();
    let device = a.engine.doc.lock().device_id.clone().unwrap();
    let sync_id = a.engine.doc.lock().profiles["default"].sync_id.clone();
    let mut app_state = ScopeState {
        joined: true,
        ..ScopeState::default()
    };
    let mut prof_state = ScopeState {
        joined: true,
        ..ScopeState::default()
    };
    let app_sgen = ensure_sgen(&mut app_state);
    let prof_sgen = ensure_sgen(&mut prof_state);
    let now_ts = ardia_state::store::now_ms();
    let remote_hlc = ardia_state::sync_engine::format_hlc(now_ts + 60_000, 0, "REMOTE");
    let remote_sync_id = "remote-sync-id-001";
    let remote_app: Vec<(String, Value)> = vec![
        ("set:remoteFixtureSetting".into(), json!({ "v": "brave" })),
        (format!("share:{remote_sync_id}"), json!({ "o": "other" })),
        (
            format!("prof:{remote_sync_id}"),
            json!({ "n": "Renamed", "c": "blue", "i": null }),
        ),
        (format!("pth:{remote_sync_id}"), json!({ "preset": true })),
        (format!("pta:{remote_sync_id}"), json!({ "on": true })),
        (format!("ptab:{remote_sync_id}"), json!({ "on": true })),
        (
            "dev:REMOTE".into(),
            json!({ "n": "Remote", "k": "mac", "f": ["send"] }),
        ),
    ];
    let remote_prof: Vec<(String, Value)> = vec![
        ("tilefold:f1".into(), json!({ "f": "folder-1" })),
        ("pinrow:r1".into(), json!({ "row": 1 })),
        ("pord:g:g1".into(), json!({ "o": ["t1"] })),
        ("pgc:g1".into(), json!({ "c": "none" })),
        ("pgh:g1".into(), json!({ "h": "https://home.example.com/" })),
        (
            "pin:t:t1".into(),
            json!({ "u": "https://pin.example.com/", "t": "Pin", "pos": "V" }),
        ),
        ("plet:t1".into(), json!({ "l": "P" })),
        (
            "otab:t:o1".into(),
            json!({ "u": "https://otab.example.com/", "t": "Open", "pos": "V", "a": now_ts }),
        ),
        (
            format!("bm:{}", bookmark_uuid(99)),
            json!({ "k": "u", "p": "bar", "t": "BM", "u": "https://bm99.example.com/", "a": 1, "pos": "V" }),
        ),
        (
            "h:https://hist99.example.com/".into(),
            json!({ "t": "H99", "n": 1, "vt": [now_ts] }),
        ),
        ("tabs:REMOTE".into(), json!({ "n": "Remote", "tabs": [] })),
        (
            "send:s99".into(),
            json!({ "u": "https://send99.example.com/", "t": "S99", "to": device, "from": "REMOTE", "at": now_ts }),
        ),
        (
            password_key("https://pw99.example.com", "u99"),
            json!({ "o": "https://pw99.example.com", "u": "u99", "s": "sealed-99" }),
        ),
        (
            extension_key(&ext_id(15)),
            json!({ "on": true, "inc": false, "pin": false }),
        ),
    ];

    let longest_prefix = |prefixes: &BTreeSet<String>, key: &str| -> Option<String> {
        prefixes
            .iter()
            .filter(|p| key.starts_with(p.as_str()))
            .max_by_key(|p| p.len())
            .cloned()
    };

    let mut covered_app = BTreeSet::new();
    for (key, value) in &remote_app {
        let matched = longest_prefix(&app_prefixes, key)
            .unwrap_or_else(|| panic!("unmatched app fixture key {key}"));
        covered_app.insert(matched);
        app_state.put_record(
            key,
            SyncRecord {
                h: remote_hlc.clone(),
                v: value.clone(),
                o: ("REMOTE".into(), 1),
            },
        );
        app_state.unapplied.push(key.clone());
    }
    let mut covered_profile = BTreeSet::new();
    for (key, value) in &remote_prof {
        let matched = longest_prefix(&profile_prefixes, key)
            .unwrap_or_else(|| panic!("unmatched profile fixture key {key}"));
        covered_profile.insert(matched);
        prof_state.put_record(
            key,
            SyncRecord {
                h: remote_hlc.clone(),
                v: value.clone(),
                o: ("REMOTE".into(), 1),
            },
        );
        prof_state.unapplied.push(key.clone());
    }
    assert_eq!(
        covered_app, app_prefixes,
        "every app adapter prefix must have a dedicated fixture key"
    );
    assert_eq!(
        covered_profile, profile_prefixes,
        "every profile adapter prefix must have a dedicated fixture key"
    );

    let prof_scope = profile_scope(&sync_id);
    let mut scopes = super::Scopes::new();
    scopes.insert(APP_SCOPE.to_owned(), app_state.clone());
    scopes.insert(prof_scope.clone(), prof_state.clone());
    let mut sgens = std::collections::BTreeMap::new();
    sgens.insert(APP_SCOPE.to_owned(), app_sgen.clone());
    sgens.insert(prof_scope.clone(), prof_sgen.clone());
    let doc = a.engine.doc.lock().clone();
    store
        .install(super::store::Generation {
            setup: Some("su-all".into()),
            device: Some(device.clone()),
            doc,
            scopes,
            sgens,
            clock: None,
            effects: Vec::new(),
            carry_effects: false,
            keys: Some(keys.clone()),
        })
        .unwrap();

    let transport = MemoryTransport::default();
    let mut clock = Clock::new(&device, None);
    let now = || ardia_state::store::now_ms();
    let refused_app = Arc::new(Mutex::new(BTreeSet::new()));
    let refused_prof = Arc::new(Mutex::new(BTreeSet::new()));
    let mut all_refusing_samples = Vec::new();
    for cycle in 1..=CYCLES {
        let cx = {
            let inner = a.engine.inner.lock();
            a.engine.context(&inner, &device, None)
        };
        let mut app_refusing: Vec<Box<dyn Adapter>> = adapters::app_adapters(&cx, false)
            .into_iter()
            .map(|ad| Box::new(RefusingWrapper::new(ad, refused_app.clone())) as Box<dyn Adapter>)
            .collect();
        let mut prof_refusing: Vec<Box<dyn Adapter>> =
            adapters::profile_adapters(&cx, &default, false, true)
                .into_iter()
                .map(|ad| {
                    Box::new(RefusingWrapper::new(ad, refused_prof.clone())) as Box<dyn Adapter>
                })
                .collect();
        run_boxed_into_store(
            &mut store,
            APP_SCOPE,
            &app_sgen,
            &mut app_state,
            &transport,
            &mut app_refusing,
            &mut clock,
            &device,
            "all-adapters-launch-1",
            &now,
        );
        run_boxed_into_store(
            &mut store,
            &prof_scope,
            &prof_sgen,
            &mut prof_state,
            &transport,
            &mut prof_refusing,
            &mut clock,
            &device,
            "all-adapters-launch-1",
            &now,
        );
        let head = store.head().clone();
        invariants::bounded_applying(&head, 1).unwrap();
        all_refusing_samples.push(GrowthSample::measure(
            cycle,
            &head,
            &store_root(dir.path()),
            None,
        ));
    }
    assert_eq!(
        *refused_app.lock(),
        expected_app,
        "every registered app adapter must observe refusal"
    );
    assert_eq!(
        *refused_prof.lock(),
        expected_profile,
        "every registered profile adapter must observe refusal"
    );
    let active_app_prefixes: BTreeSet<String> = store.head().scopes[APP_SCOPE]
        .applying
        .iter()
        .flatten()
        .filter(|b| b.ok.is_none())
        .map(|b| b.p.clone())
        .collect();
    let active_prof_prefixes: BTreeSet<String> = store.head().scopes[&prof_scope]
        .applying
        .iter()
        .flatten()
        .filter(|b| b.ok.is_none())
        .map(|b| b.p.clone())
        .collect();
    assert_eq!(
        active_app_prefixes, expected_app,
        "every registered app adapter must hold an active applying batch"
    );
    assert_eq!(
        active_prof_prefixes, expected_profile,
        "every registered profile adapter must hold an active applying batch"
    );
    assert_eq!(
        all_refusing_samples.last().unwrap().active_applying_batches,
        expected_app.len() + expected_profile.len(),
        "active applying batches must equal total registered adapter count"
    );
    invariants::check_growth_bound(&all_refusing_samples, &GrowthLimits::strict_settled(2, 1))
        .unwrap();

    let mut relaunch_all = Vec::new();
    for r in 1..=6 {
        store.close();
        drop(store);
        store = SyncStore::open(dir.path(), Arc::new(RealFs)).unwrap();
        store.unlock(keys.clone()).unwrap();
        app_state = store.head().scopes[APP_SCOPE].clone();
        prof_state = store.head().scopes[&prof_scope].clone();
        refused_app.lock().clear();
        refused_prof.lock().clear();

        let launch_id = format!("all-adapters-relaunch-{r}");
        let mut pre_compact = Vec::new();
        for cycle in 1..=5 {
            let cx = {
                let inner = a.engine.inner.lock();
                a.engine.context(&inner, &device, None)
            };
            let mut app_refusing: Vec<Box<dyn Adapter>> = adapters::app_adapters(&cx, false)
                .into_iter()
                .map(|ad| {
                    Box::new(RefusingWrapper::new(ad, refused_app.clone())) as Box<dyn Adapter>
                })
                .collect();
            let mut prof_refusing: Vec<Box<dyn Adapter>> =
                adapters::profile_adapters(&cx, &default, false, true)
                    .into_iter()
                    .map(|ad| {
                        Box::new(RefusingWrapper::new(ad, refused_prof.clone())) as Box<dyn Adapter>
                    })
                    .collect();
            run_boxed_into_store(
                &mut store,
                APP_SCOPE,
                &app_sgen,
                &mut app_state,
                &transport,
                &mut app_refusing,
                &mut clock,
                &device,
                &launch_id,
                &now,
            );
            run_boxed_into_store(
                &mut store,
                &prof_scope,
                &prof_sgen,
                &mut prof_state,
                &transport,
                &mut prof_refusing,
                &mut clock,
                &device,
                &launch_id,
                &now,
            );
            let head = store.head().clone();
            invariants::bounded_applying(&head, 3).unwrap();
            pre_compact.push(GrowthSample::measure(
                cycle,
                &head,
                &store_root(dir.path()),
                None,
            ));
        }
        assert_eq!(
            *refused_app.lock(),
            expected_app,
            "relaunch {r}: every registered app adapter must observe refusal after reopen"
        );
        assert_eq!(
            *refused_prof.lock(),
            expected_profile,
            "relaunch {r}: every registered profile adapter must observe refusal after reopen"
        );
        invariants::check_growth_bound(&pre_compact, &GrowthLimits::strict_settled(2, 3)).unwrap();
        let base = store.head().id;
        store.compact(base).unwrap();
        let head = store.head().clone();
        let compacted_app_prefixes: BTreeSet<String> = head.scopes[APP_SCOPE]
            .applying
            .iter()
            .flatten()
            .filter(|b| b.ok.is_none())
            .map(|b| b.p.clone())
            .collect();
        let compacted_prof_prefixes: BTreeSet<String> = head.scopes[&prof_scope]
            .applying
            .iter()
            .flatten()
            .filter(|b| b.ok.is_none())
            .map(|b| b.p.clone())
            .collect();
        assert_eq!(
            compacted_app_prefixes, expected_app,
            "relaunch {r}: every app adapter must retain pending work after compaction"
        );
        assert_eq!(
            compacted_prof_prefixes, expected_profile,
            "relaunch {r}: every profile adapter must retain pending work after compaction"
        );
        invariants::bounded_applying(&head, 3).unwrap();
        relaunch_all.push(GrowthSample::measure(
            r,
            &head,
            &store_root(dir.path()),
            None,
        ));
    }
    invariants::check_growth_bound(&relaunch_all, &GrowthLimits::relaunch_bounded(3, 3)).unwrap();
}

#[test]
fn growth_bound_invariant_catches_single_duplicate_batch_per_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(SyncKeys::new(&[41u8; 32]));
    let mut store = SyncStore::open(dir.path(), Arc::new(RealFs)).unwrap();
    let mut state = ScopeState {
        joined: true,
        ..ScopeState::default()
    };
    let sgen = ensure_sgen(&mut state);
    let mut scopes = super::Scopes::new();
    scopes.insert(APP_SCOPE.to_owned(), state);
    let mut sgens = std::collections::BTreeMap::new();
    sgens.insert(APP_SCOPE.to_owned(), sgen.clone());
    store
        .install(super::store::Generation {
            setup: Some("su-catch".into()),
            device: Some("ME".into()),
            doc: SyncDoc {
                enabled: true,
                device_id: Some("ME".into()),
                ..SyncDoc::default()
            },
            scopes,
            sgens,
            clock: None,
            effects: Vec::new(),
            carry_effects: false,
            keys: Some(keys),
        })
        .unwrap();

    let mut samples = Vec::new();
    let mut bounded_failed_at = None;
    let mut step = IndexMap::new();
    step.insert(
        "h:https://dup.example.com/1".to_owned(),
        (None, Some(r#"{"n":1,"t":"Dup","vt":[1000]}"#.to_owned())),
    );
    for cycle in 1..=10 {
        let batch = ApplyBatch {
            id: 1_795_000_000_000 + cycle as i64,
            p: "h:".into(),
            l: "same-launch".into(),
            at: 1_795_000_000_000 + cycle as i64,
            done: None,
            r: None,
            f: Some(1),
            ok: None,
            cut: None,
            k: step.clone(),
            settled: HashSet::new(),
            superseded: HashSet::new(),
        };
        let base = store.head().id;
        let setup = store.head().setup.clone();
        let entries = chunks_of(&batch)
            .into_iter()
            .map(|chunk| Entry::Applying {
                scope: APP_SCOPE.to_owned(),
                sgen: sgen.clone(),
                chunk,
            })
            .collect();
        store
            .commit(
                base,
                Txn {
                    setup,
                    entries,
                    ..Txn::default()
                },
            )
            .unwrap();
        let head = store.head().clone();
        if bounded_failed_at.is_none() && invariants::bounded_applying(&head, 1).is_err() {
            bounded_failed_at = Some(cycle);
        }
        samples.push(GrowthSample::measure(
            cycle,
            &head,
            &store_root(dir.path()),
            None,
        ));
    }
    assert_eq!(
        bounded_failed_at,
        Some(2),
        "bounded_applying must fail immediately on the 2nd duplicate batch"
    );
    let err = invariants::check_growth_bound(&samples, &GrowthLimits::strict_settled(2, 1))
        .expect_err("check_growth_bound must reject per-cycle duplicate batch growth");
    assert_eq!(err.invariant, 10);

    let mut frame_bloat = vec![
        GrowthSample {
            cycle: 1,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 2,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 3,
            snapshot_bytes: 2048,
            store_files: 4,
            store_bytes: 4500,
            ..GrowthSample::default()
        },
    ];
    let frame_err =
        invariants::check_growth_bound(&frame_bloat, &GrowthLimits::strict_settled(2, 0))
            .expect_err("check_growth_bound must reject steady-state disk frame growth");
    assert_eq!(frame_err.invariant, 10);

    frame_bloat[2].store_files = 3;
    frame_bloat[2].store_bytes = 4096;
    frame_bloat[2].snapshot_bytes = 3072;
    let snap_err =
        invariants::check_growth_bound(&frame_bloat, &GrowthLimits::strict_settled(2, 0))
            .expect_err("check_growth_bound must reject steady-state snapshot byte growth");
    assert_eq!(snap_err.invariant, 10);

    let empty_window_err =
        invariants::check_growth_bound(&frame_bloat[..2], &GrowthLimits::strict_settled(2, 0))
            .expect_err("check_growth_bound must reject an empty post-settle_after window");
    assert_eq!(empty_window_err.invariant, 10);

    let repeated_cycle = vec![
        GrowthSample {
            cycle: 1,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 2,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 2,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 4,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
    ];
    let repeat_err =
        invariants::check_growth_bound(&repeated_cycle, &GrowthLimits::strict_settled(2, 0))
            .expect_err("check_growth_bound must reject repeated cycle numbers");
    assert_eq!(repeat_err.invariant, 10);
    assert!(
        repeat_err.detail.contains("strictly greater"),
        "unexpected error detail: {}",
        repeat_err.detail
    );

    let descending_cycle = vec![
        GrowthSample {
            cycle: 1,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 3,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 2,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
        GrowthSample {
            cycle: 4,
            snapshot_bytes: 2048,
            store_files: 3,
            store_bytes: 4096,
            ..GrowthSample::default()
        },
    ];
    let order_err =
        invariants::check_growth_bound(&descending_cycle, &GrowthLimits::strict_settled(2, 0))
            .expect_err("check_growth_bound must reject non-increasing cycle numbers");
    assert_eq!(order_err.invariant, 10);
    assert!(
        order_err.detail.contains("strictly greater"),
        "unexpected error detail: {}",
        order_err.detail
    );

    let head = store.head().clone();
    let missing_store = dir.path().join("does-not-exist");
    assert!(
        GrowthSample::try_measure(1, &head, &missing_store, None).is_err(),
        "try_measure must fail when store_dir is missing"
    );
    let not_a_dir = dir.path().join("not-a-dir");
    std::fs::write(&not_a_dir, b"x").unwrap();
    assert!(
        GrowthSample::try_measure(1, &head, &not_a_dir, None).is_err(),
        "try_measure must fail when store_dir is not a directory"
    );
    assert!(
        GrowthSample::try_measure(1, &head, &store_root(dir.path()), Some(&not_a_dir)).is_err(),
        "try_measure must fail when vault_dir is not a directory"
    );
    assert!(
        invariants::next_snapshot_len_of(&head).unwrap()
            >= invariants::snapshot_len_of(&head).unwrap()
    );
}
