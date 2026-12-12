use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::sync_engine::scope::{ScopeState, SyncRecord};
use ardia_state::{BrowserState, BrowserStore};
use serde_json::Value;

use super::adapters::DeviceDetails;
use super::keys::FileKeyStore;
use super::store::durable::{read_capped, read_regular_capped};
use super::vault::PlainFolders;
use super::{Durable, RealFs, SETTING_EDITS_REFUSED, SyncEngine};

struct CappedReads {
    cap: AtomicU64,
    refuse_steps: std::sync::atomic::AtomicBool,
}

impl CappedReads {
    fn lower_to(&self, cap: u64) {
        self.cap.store(cap, Ordering::SeqCst);
    }
}

impl Durable for CappedReads {
    fn read(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
        read_capped(path, self.read_cap())
    }
    fn read_regular(&self, path: &Path) -> std::io::Result<Option<Vec<u8>>> {
        read_regular_capped(path, self.read_cap())
    }
    fn read_cap(&self) -> u64 {
        self.cap.load(Ordering::SeqCst)
    }
    fn list(&self, dir: &Path) -> std::io::Result<Vec<String>> {
        RealFs.list(dir)
    }
    fn exists(&self, path: &Path) -> bool {
        RealFs.exists(path)
    }
    fn create_dir(&self, path: &Path) -> std::io::Result<()> {
        RealFs.create_dir(path)
    }
    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let step = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with(".f"));
        if step && self.refuse_steps.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("the disk refused this step"));
        }
        RealFs.write_tmp(path, bytes)
    }
    fn fsync(&self, path: &Path) -> std::io::Result<()> {
        RealFs.fsync(path)
    }
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        RealFs.rename(from, to)
    }
    fn fsync_dir(&self, dir: &Path) -> std::io::Result<()> {
        RealFs.fsync_dir(dir)
    }
    fn remove(&self, path: &Path) -> std::io::Result<()> {
        RealFs.remove(path)
    }
    fn remove_dir_all(&self, path: &Path) -> std::io::Result<()> {
        RealFs.remove_dir_all(path)
    }
    fn lock(&self, path: &Path) -> std::io::Result<Box<dyn Send + Sync>> {
        RealFs.lock(path)
    }
    fn ubiquitous(&self, _: &Path) -> bool {
        false
    }
}

const SMALL_CAP: u64 = 64 * 1024;

fn engine(data: &Path, fs: Arc<CappedReads>) -> Arc<SyncEngine> {
    let store = Arc::new(BrowserStore::in_memory(
        BrowserState::from_session(
            SessionData::fresh(LoadOptions::default()),
            1_795_000_000_000,
        ),
        IdGen::with_launch("capped"),
    ));
    let engine = SyncEngine::with_fs(
        data,
        true,
        store,
        None,
        Box::new(FileKeyStore::new(data)),
        Arc::new(PlainFolders),
        "Capped Mac".to_owned(),
        DeviceDetails::default(),
        fs,
    );
    engine.prepare();
    engine
}

fn set_up(
    cap: u64,
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    Arc<CappedReads>,
    Arc<SyncEngine>,
) {
    let data = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let fs = Arc::new(CappedReads {
        cap: AtomicU64::new(RealFs.read_cap()),
        refuse_steps: std::sync::atomic::AtomicBool::new(false),
    });
    let on = engine(data.path(), fs.clone());
    on.turn_on(&folder.path().to_string_lossy()).unwrap();
    on.run_cycle_now(false, false);
    fs.lower_to(cap);
    (data, folder, fs, on)
}

fn bulky_scope(records: usize) -> ScopeState {
    let mut state = ScopeState::default();
    for n in 0..records {
        let value: String = (0..512)
            .map(|i| char::from(b'a' + ((i * 7 + n * 13) % 26) as u8))
            .collect();
        state.records.insert(
            format!("pin:bulk{n}"),
            SyncRecord {
                h: format!("0001790000000000-{n:04}-DEV1"),
                v: Value::String(value),
                o: ("DEV1".into(), 1),
            },
        );
    }
    state
}

fn pend_a_bulk_scope_change(engine: &SyncEngine) {
    engine
        .inner
        .lock()
        .scopes
        .insert("bulk".to_owned(), bulky_scope(400));
}

fn history_synced(engine: &SyncEngine) -> bool {
    engine
        .doc
        .lock()
        .types
        .get("history")
        .copied()
        .unwrap_or(true)
}

fn refused_counted() -> u64 {
    ardia_telemetry::counts::take(ardia_telemetry::consent_now().as_ref())
        .get(SETTING_EDITS_REFUSED)
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

#[test]
fn a_setting_beside_a_bulk_change_over_the_read_cap_survives_quit_and_relaunch() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (data, _folder, fs, on) = set_up(SMALL_CAP);
    pend_a_bulk_scope_change(&on);
    on.queue_type_synced("history", false);
    assert!(on.setting_edits_saved());
    assert!(!history_synced(&on));
    assert!(!on.published().types["history"]);
    let drained = on.shutdown_by(std::time::Instant::now() + std::time::Duration::from_secs(5));
    assert!(drained.finished, "{drained:?}");
    drop(on);
    let relaunched = engine(data.path(), fs);
    assert!(
        !history_synced(&relaunched),
        "the accepted setting was lost after quit"
    );
    assert!(!relaunched.published().types["history"]);
}

#[test]
fn a_setting_whose_own_step_is_refused_is_never_shown_as_applied() {
    let _started = ardia_telemetry::test_client::start_shared(true);
    refused_counted();
    let (data, _folder, fs, on) = set_up(SMALL_CAP);
    fs.lower_to(64);
    on.queue_type_synced("history", false);
    assert!(on.setting_edits_saved());
    assert!(history_synced(&on), "a refused setting stayed applied");
    assert!(
        on.published().types["history"],
        "a refused setting was shown as applied"
    );
    assert_eq!(refused_counted(), 1);
    fs.lower_to(SMALL_CAP);
    on.queue_type_synced("history", false);
    assert!(on.setting_edits_saved());
    assert!(!history_synced(&on));
    assert!(!on.published().types["history"]);
    assert_eq!(refused_counted(), 0);
    drop(on);
    let relaunched = engine(data.path(), fs);
    assert!(!history_synced(&relaunched));
}

#[test]
fn a_background_save_while_a_setting_waits_never_carries_it_past_its_refusal() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (data, _folder, fs, on) = set_up(SMALL_CAP);
    let saver = Arc::downgrade(&on);
    let lowered = fs.clone();
    on.hooks.lock().setting_staged = Some(Arc::new(move || {
        if let Some(engine) = saver.upgrade() {
            assert!(engine.save_doc_now().is_ok());
        }
        lowered.lower_to(64);
    }));
    on.queue_type_synced("history", false);
    assert!(on.setting_edits_saved());
    assert!(history_synced(&on), "a refused setting stayed applied");
    fs.lower_to(SMALL_CAP);
    assert!(on.save_doc_now().is_ok());
    drop(on);
    let relaunched = engine(data.path(), fs);
    assert!(
        history_synced(&relaunched),
        "a background save wrote the refused setting"
    );
}

#[test]
fn a_setting_saved_while_the_old_sync_files_wait_writes_only_that_setting() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let data = tempfile::tempdir().unwrap();
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/store/fixtures/with-device");
    for entry in std::fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), data.path().join(entry.file_name())).unwrap();
    }
    let fs = Arc::new(CappedReads {
        cap: AtomicU64::new(RealFs.read_cap()),
        refuse_steps: std::sync::atomic::AtomicBool::new(false),
    });
    let waiting = engine(data.path(), fs);
    assert!(waiting.inner.lock().writer.deferred());
    waiting.doc.lock().folder = Some("/unsaved/elsewhere".into());
    let history_off: super::commits::DocOp = Arc::new(|doc: &mut ardia_state::sync::SyncDoc| {
        doc.types.insert("history".to_owned(), false);
        true
    });
    assert!(waiting.save_setting_alone(&history_off).is_ok());
    let saved = super::store::migrate::legacy_doc(&RealFs, data.path()).unwrap();
    assert_eq!(saved.types.get("history"), Some(&false));
    assert_ne!(
        saved.folder.as_deref(),
        Some("/unsaved/elsewhere"),
        "the setting's save carried an unrelated edit"
    );
    let live = waiting.doc.lock().clone();
    assert_eq!(live.types.get("history"), Some(&false));
    assert_eq!(live.folder.as_deref(), Some("/unsaved/elsewhere"));
}

#[test]
fn a_setting_already_in_the_working_doc_still_reaches_the_store() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (_data, _folder, _fs, on) = set_up(SMALL_CAP);
    pend_a_bulk_scope_change(&on);
    on.doc.lock().types.insert("history".to_owned(), false);
    on.queue_type_synced("history", false);
    assert!(on.setting_edits_saved());
    let saved = on
        .inner
        .lock()
        .writer
        .head()
        .and_then(|head| head.doc.types.get("history").copied());
    assert_eq!(
        saved,
        Some(false),
        "the setting was acknowledged without reaching the store"
    );
}

#[test]
fn a_profile_setting_for_a_link_that_is_gone_is_refused() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (_data, _folder, _fs, on) = set_up(SMALL_CAP);
    let (sent, answered) = std::sync::mpsc::channel();
    on.queue_profile_synced_then(
        &ardia_state::ProfileId::new("never-linked"),
        false,
        Some(super::choices::ChoiceAck::new(move |landed| {
            let _ = sent.send(landed);
        })),
    );
    assert!(on.setting_edits_saved());
    assert_eq!(answered.try_recv(), Ok(false));
}

#[test]
fn a_queued_setting_answers_only_once_its_step_lands_or_is_refused() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (_data, _folder, fs, on) = set_up(SMALL_CAP);
    let (sent, answered) = std::sync::mpsc::channel();
    let refused = sent.clone();
    fs.lower_to(64);
    on.queue_type_synced_then(
        "history",
        false,
        Some(super::choices::ChoiceAck::new(move |landed| {
            let _ = refused.send(landed);
        })),
    );
    assert!(on.setting_edits_saved());
    assert_eq!(answered.try_recv(), Ok(false));
    fs.lower_to(SMALL_CAP);
    on.queue_type_synced_then(
        "history",
        false,
        Some(super::choices::ChoiceAck::new(move |landed| {
            let _ = sent.send(landed);
        })),
    );
    assert!(on.setting_edits_saved());
    assert_eq!(answered.try_recv(), Ok(true));
    assert!(!history_synced(&on));
}

#[test]
fn an_acknowledgement_let_go_unanswered_answers_refused() {
    let (sent, answered) = std::sync::mpsc::channel();
    drop(super::choices::ChoiceAck::new(move |landed| {
        let _ = sent.send(landed);
    }));
    assert_eq!(answered.try_recv(), Ok(false));
}

fn swap_bulk_scope(engine: &SyncEngine, round: usize) {
    let mut inner = engine.inner.lock();
    inner.scopes.retain(|name, _| !name.starts_with("bulk"));
    inner
        .scopes
        .insert(format!("bulk{round}"), bulky_scope(40 + round));
}

fn saved_head(engine: &SyncEngine) -> super::store::Head {
    engine.inner.lock().writer.head().expect("a saved head")
}

#[test]
fn a_step_that_fails_after_its_compaction_keeps_the_unsaved_change_for_the_next_save() {
    let _quiet = ardia_telemetry::test_client::quiet_unless_counting();
    let (data, _folder, fs, on) = set_up(RealFs.read_cap());
    for round in 0..3 {
        swap_bulk_scope(&on, round);
        on.save();
    }
    let before = saved_head(&on).id;
    let generation_dir =
        super::store::store_root(data.path()).join(super::store::codec::gen_dir(before.generation));
    let chain: u64 = RealFs
        .list(&generation_dir)
        .unwrap()
        .iter()
        .map(|name| std::fs::metadata(generation_dir.join(name)).unwrap().len())
        .sum();
    fs.lower_to(chain);
    fs.refuse_steps.store(true, Ordering::SeqCst);
    swap_bulk_scope(&on, 3);
    on.save();
    let compacted = saved_head(&on);
    assert_eq!(
        compacted.id.generation,
        before.generation + 1,
        "compaction ran"
    );
    assert_eq!(compacted.id.n, 0, "the step itself was refused");
    assert!(!compacted.scopes.contains_key("bulk3"));
    fs.refuse_steps.store(false, Ordering::SeqCst);
    on.save();
    let landed = saved_head(&on);
    assert!(
        landed.scopes.contains_key("bulk3"),
        "the change the refused step carried was dropped"
    );
    assert!(!landed.scopes.contains_key("bulk2"));
    assert!(on.inner.lock().scopes.contains_key("bulk3"));
}
