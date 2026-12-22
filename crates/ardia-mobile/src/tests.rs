use std::sync::Arc;

use ardia_mobile_store::history::{Transition, VisitInput};
use ardia_mobile_store::{OpenRequest, SettingKey, SettingValue, TabAction, TabOrigin};
use parking_lot::Mutex;

use super::*;

pub(crate) fn config(dir: &Path, group: Option<&Path>) -> CoreConfig {
    CoreConfig {
        data_dir: dir.join("Core").to_string_lossy().into_owned(),
        app_group_dir: group.map(|g| g.to_string_lossy().into_owned()),
        legacy_expo_db: None,
        worker_threads: 1,
        check_integrity: true,
    }
}

fn open_request(url: &str) -> TabAction {
    TabAction::Open {
        request: OpenRequest::new(url, TabOrigin::Typed),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tabs_change_in_memory_and_announce_it() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let events = core.events();
    let change = core
        .tabs()
        .apply(open_request("https://a.example/"), 10)
        .unwrap();
    let opened = change.opened.unwrap();
    assert_eq!(change.selected_id.as_deref(), Some(opened.id.as_str()));
    assert_eq!(core.tabs().snapshot().open.len(), 1);
    assert_eq!(core.tabs().revision(), change.revision);
    assert_eq!(
        events.next().await,
        Some(CoreEvent::TabsChanged {
            revision: change.revision,
            change: None,
        })
    );
    core.close().await.unwrap();
    assert_eq!(events.next().await, None);
}

#[test]
fn every_problem_the_store_reports_reaches_the_app_without_its_content() {
    use ardia_mobile_store::{StoreError, StoreEvent};
    for (error, code) in [
        (StoreError::Full, crate::StorageCode::Full),
        (StoreError::Sqlite(1), crate::StorageCode::Io),
        (StoreError::Sqlite(19), crate::StorageCode::ChangeDropped),
        (
            StoreError::Invalid("url"),
            crate::StorageCode::ChangeDropped,
        ),
        (StoreError::Panicked, crate::StorageCode::ChangeDropped),
        (
            StoreError::TooLarge {
                field: "title",
                limit: 1,
            },
            crate::StorageCode::ChangeDropped,
        ),
    ] {
        assert_eq!(
            CoreEvent::from_store(StoreEvent::Problem { error }),
            CoreEvent::StorageProblem { code }
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_closed_stream_ends_and_a_cancelled_token_stops_work() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let events = core.events();
    let waiting = {
        let events = Arc::clone(&events);
        tokio::spawn(async move { events.next().await })
    };
    events.close();
    assert_eq!(waiting.await.unwrap(), None);
    let token = CancelToken::new();
    token.cancel();
    let refused = core
        .history()
        .page(None, String::new(), 10, Some(Arc::clone(&token)))
        .await;
    assert_eq!(refused, Err(CoreError::Cancelled));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_omnibox_finds_open_tabs_and_history() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    core.tabs()
        .apply(open_request("https://rust-lang.org/"), 1)
        .unwrap();
    let visit = core
        .history()
        .record_visit(VisitInput {
            url: "https://docs.rs/tokio".into(),
            title: "tokio docs".into(),
            transition: Transition::Typed,
            space_id: None,
            visited_ms: 5,
            is_private: false,
        })
        .await
        .unwrap()
        .unwrap();
    let omnibox = core.omnibox();
    crate::omnibox::refresh_index(&omnibox.inner).unwrap();
    let options = SuggestOptions {
        limit: 8,
        now_ms: 10,
        current_tab_id: None,
        current_url: None,
        prevent_inline: true,
        remote: RemoteSuggestions {
            queries: Vec::new(),
            sites: Vec::new(),
        },
    };
    let found = omnibox
        .suggest("docs".into(), options.clone(), None)
        .await
        .unwrap();
    assert!(found.items.iter().any(
        |item| matches!(item, Suggestion::Page { url, .. } if url.starts_with("https://docs.rs"))
    ));
    core.history()
        .amend_visit(
            visit.id,
            Some("https://docs.rs/tokio/latest".into()),
            Some("tokio latest".into()),
        )
        .await
        .unwrap();
    crate::omnibox::refresh_index(&omnibox.inner).unwrap();
    let pages: Vec<String> = omnibox
        .suggest("docs".into(), options.clone(), None)
        .await
        .unwrap()
        .items
        .into_iter()
        .filter_map(|item| match item {
            Suggestion::Page { url, .. } => Some(url),
            _ => None,
        })
        .collect();
    assert_eq!(pages, vec!["https://docs.rs/tokio/latest".to_owned()]);
    let tab = omnibox
        .suggest("rust-lang".into(), options, None)
        .await
        .unwrap();
    assert!(tab.items.iter().any(|item| matches!(
        item,
        Suggestion::Page {
            tab_id: Some(_),
            ..
        }
    )));
    assert_eq!(
        omnibox.classify("example.com".into()),
        InputKind::Url {
            url: "https://example.com".into()
        }
    );
    assert!(omnibox.resolve("hello world".into()).contains("hello"));
    assert_eq!(
        omnibox.parse_remote(vec![b'['; 300 * 1024]).queries.len(),
        0
    );
    let asked = omnibox.remote_request("sky".into()).unwrap();
    omnibox.remote_answered(asked.clone(), 200);
    assert_eq!(omnibox.remote_request("sky".into()), Some(asked.clone()));
    omnibox.remote_answered(asked, 429);
    assert_eq!(omnibox.remote_request("skye".into()), None);
    assert!(matches!(
        omnibox.load_bangs(vec![0xff, 0xfe]),
        Err(CoreError::InvalidInput {
            reason: InvalidReason::Malformed,
            ..
        })
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_outbox_opens_shared_pages_once() {
    let dir = tempfile::tempdir().unwrap();
    let group = tempfile::tempdir().unwrap();
    let group_text = group.path().to_string_lossy().into_owned();
    assert!(
        outbox_enqueue(
            group_text.clone(),
            OutboxAction::Open {
                url: "javascript:alert(1)".into()
            },
            ardia_mobile_store::now_ms()
        )
        .is_err()
    );
    outbox_enqueue(
        group_text.clone(),
        OutboxAction::AddTab {
            url: "https://shared.example/".into(),
            title: "Shared".into(),
            space_id: None,
        },
        ardia_mobile_store::now_ms(),
    )
    .unwrap();
    let core = Core::open(config(dir.path(), Some(group.path())))
        .await
        .unwrap();
    let report = core.ingest_outbox().await.unwrap();
    assert_eq!(report.applied, 1);
    assert_eq!(core.tabs().snapshot().open.len(), 1);
    assert_eq!(core.ingest_outbox().await.unwrap().applied, 0);
    assert_eq!(core.tabs().snapshot().open.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_round_trip_and_reject_bad_values() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let settings = core.settings();
    assert_eq!(
        settings.get(SettingKey::AutoArchiveInterval),
        SettingValue::Text("day".into())
    );
    settings
        .set(
            SettingKey::SwipeNavigation,
            SettingValue::Text("anywhere".into()),
        )
        .unwrap();
    assert!(
        settings
            .set(
                SettingKey::SwipeNavigation,
                SettingValue::Text("sideways".into())
            )
            .is_err()
    );
    let entry = settings
        .all()
        .into_iter()
        .find(|entry| entry.key == SettingKey::SwipeNavigation)
        .unwrap();
    assert!(entry.is_explicit);
    assert_eq!(entry.name, "browsing.swipeNavigation");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relative_or_parent_data_dir_is_refused() {
    let mut bad = config(Path::new("/tmp"), None);
    bad.data_dir = "relative/dir".into();
    assert!(matches!(
        Core::open(bad).await,
        Err(CoreError::InvalidInput { .. })
    ));
    let mut parent = config(Path::new("/tmp"), None);
    parent.data_dir = "/tmp/../etc".into();
    assert!(matches!(
        Core::open(parent).await,
        Err(CoreError::InvalidInput { .. })
    ));
}

#[test]
fn external_urls_are_gated_without_leaking_them_in_errors() {
    let refused = validate_external_url(
        "javascript:alert(document.cookie)".into(),
        UrlSource::DeepLinkUnsigned,
    )
    .unwrap_err();
    assert_eq!(
        refused,
        CoreError::InvalidInput {
            field: "url".into(),
            reason: InvalidReason::BlockedScheme
        }
    );
    assert!(!format!("{refused} {refused:?}").contains("cookie"));
    let ok =
        validate_external_url("https://example.com/a".into(), UrlSource::ShareExtension).unwrap();
    assert!(ok.from_another_app);
    assert!(display_url("https://xn--80ak6aa92e.com/".into()).host_is_lookalike);
}

#[test]
fn the_core_version_is_the_crate_version() {
    assert_eq!(core_version(), env!("CARGO_PKG_VERSION"));
}

#[test]
fn a_recovery_phrase_is_checked_word_by_word() {
    let entropy = phrase::generate_entropy().unwrap();
    let words: Vec<String> = phrase::words(&entropy)
        .iter()
        .map(|w| (*w).to_owned())
        .collect();
    let check = phrase_check(words.clone());
    assert!(check.is_valid);
    assert_eq!(check.word_count, 24);
    let mut wrong = words;
    wrong[3] = "zzzzqq".into();
    let check = phrase_check(wrong);
    assert!(!check.is_valid);
    assert_eq!(check.unknown_word_indexes, vec![3]);
}

struct Recorder(Mutex<Vec<(LogLevel, String)>>);

impl CoreLogger for Recorder {
    fn log(&self, level: LogLevel, code: String, _count: Option<i64>) {
        self.0.lock().push((level, code));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_logger_gets_codes_at_or_above_its_level() {
    let recorder = Arc::new(Recorder(Mutex::new(Vec::new())));
    set_logger(recorder.clone(), LogLevel::Info);
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    core.close().await.unwrap();
    clear_logger();
    let seen = recorder.0.lock().clone();
    assert!(seen.iter().any(|(_, code)| code == "core.open"));
    assert!(seen.iter().all(|(_, code)| !code.contains('/')));
}

pub(crate) const MAC: &str = "macaaaaaaaaaaaaaaaaaaaaaaa";
pub(crate) const PHONE: &str = "phoneaaaaaaaaaaaaaaaaaaaaa";

pub(crate) fn sync_entropy(seed: u8) -> Vec<u8> {
    (0..32u8)
        .map(|i| seed.wrapping_mul(31).wrapping_add(i))
        .collect()
}

pub(crate) fn mac_folder(dir: &Path, entropy: &[u8]) {
    use ardia_mobile_sync::SyncFolder as _;
    let keys = ardia_mobile_sync::SyncKeys::from_entropy(entropy).unwrap();
    let folder = ardia_mobile_sync::FsFolder::new(dir);
    let logs = [
        (
            "app",
            "maaaaaaaaaaaaaaaaaaaaaaaab",
            format!(
                r#"[{{"k":"dev:{MAC}","h":"0muorpc00.0000.{MAC}","v":{{"n":"MacBook","k":"mac","f":["send"]}}}},{{"k":"prof:personalaaaaaaaaaaaaaaaa","h":"0muorpc00.0001.{MAC}","v":{{"n":"Personal","d":true}}}}]"#
            ),
        ),
        (
            "p:personalaaaaaaaaaaaaaaaa",
            "maaaaaaaaaaaaaaaaaaaaaaaac",
            format!(
                r#"[{{"k":"h:https://mac.example/","h":"0muorpc00.0002.{MAC}","v":{{"t":"Mac","n":1,"vt":[1790812740000]}}}}]"#
            ),
        ),
    ];
    for (scope, id, ops) in logs {
        let payload = format!(
            r#"{{"v":1,"kind":"log","device":"{MAC}","seq":1,"at":1790812800000,"ops":{ops}}}"#
        );
        let scope_dir = format!("{}/{}", keys.chain_tag(), keys.scope_tag(scope));
        folder.create_directory(keys.chain_tag()).ok();
        folder.create_directory(&scope_dir).ok();
        let sealed = keys
            .seal(payload.as_bytes(), &keys.scope_tag(scope), id)
            .unwrap();
        folder
            .write(&format!("{scope_dir}/{id}.nns"), &sealed)
            .unwrap();
    }
}

pub(crate) fn phone_browsing() -> ardia_mobile_sync::LocalBrowsing {
    ardia_mobile_sync::LocalBrowsing {
        device_name: "iPhone".to_owned(),
        tabs: Some(vec![ardia_mobile_sync::LocalTabRecord {
            url: "https://phone.example/".to_owned(),
            title: "Phone".to_owned(),
            last_active_ms: 1_790_812_700_000,
            profile_sync_id: None,
        }]),
        visits: None,
        fetched_due: Vec::new(),
    }
}

pub(crate) fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(clippy::too_many_lines, reason = "one session's whole life in order")]
async fn a_phone_session_joins_the_mac_folder_and_announces_the_view() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("Shared");
    let local = dir.path().join("Local");
    let empty = dir.path().join("Empty");
    for d in [&shared, &local, &empty] {
        std::fs::create_dir_all(d).unwrap();
    }
    let entropy = sync_entropy(7);
    mac_folder(&shared, &entropy);
    let folder = sync_folder_at(path_text(&shared)).unwrap();
    let store = sync_store_at(path_text(&local)).unwrap();
    assert_eq!(
        sync_check_folder(entropy.clone(), Arc::clone(&folder)),
        ardia_mobile_sync::engine::FolderCheck::Matches
    );
    assert_eq!(
        sync_check_folder(sync_entropy(8), Arc::clone(&folder)),
        ardia_mobile_sync::engine::FolderCheck::Mismatch
    );
    assert_eq!(
        sync_check_folder(entropy.clone(), sync_folder_at(path_text(&empty)).unwrap()),
        ardia_mobile_sync::engine::FolderCheck::NoSyncData
    );
    let material = sync_material_of(entropy.clone()).unwrap();
    assert_eq!(material.len(), 64);
    assert_eq!(
        sync_check_folder(material.clone(), Arc::clone(&folder)),
        ardia_mobile_sync::engine::FolderCheck::Matches
    );
    sync_prepare_fresh(Arc::clone(&store), PHONE.to_owned(), Vec::new()).unwrap();

    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let events = core.events();
    let start = SyncStart {
        device_id: PHONE.to_owned(),
        secret: entropy.clone(),
        folder_identity: "file:///shared/".to_owned(),
        chain_seen: false,
    };
    let started = core
        .start_sync(start.clone(), Arc::clone(&folder), Arc::clone(&store))
        .await
        .unwrap();
    assert_eq!(started.cached, CachedSyncView::Missing);
    let session = started.session;
    let cycle = session.cycle(phone_browsing(), false, None).await.unwrap();
    assert_eq!(cycle.status, ardia_mobile_sync::ChainStatus::Ok);
    assert!(cycle.chain_seen);
    assert!(cycle.published > 0);
    let snapshot = cycle.snapshot.expect("the first cycle builds a view");
    assert_eq!(snapshot.view.devices.len(), 2);
    assert_eq!(snapshot.view.profiles.len(), 1);
    assert_eq!(
        events.next().await,
        Some(CoreEvent::SyncStatusChanged {
            status: ardia_mobile_sync::ChainStatus::Ok,
            chain_seen: true,
            pending: cycle.pending,
        })
    );
    assert_eq!(events.next().await, Some(CoreEvent::SyncViewChanged));
    assert!(matches!(
        session.cached_snapshot().await.unwrap(),
        CachedSyncView::Read { .. }
    ));

    let twin = core
        .start_sync(start.clone(), Arc::clone(&folder), Arc::clone(&store))
        .await;
    assert!(matches!(
        twin.err(),
        Some(CoreError::Sync {
            code: SyncCode::AlreadyRunning
        })
    ));
    assert_eq!(
        session.set_aside("../escape".to_owned()).await,
        Err(CoreError::invalid("reason", InvalidReason::NotAllowed))
    );
    session.retire().await.unwrap();
    assert!(matches!(
        session.cycle(phone_browsing(), false, None).await,
        Err(CoreError::Sync {
            code: SyncCode::Retired
        })
    ));
    let reads = Arc::new(CountingStore {
        inner: store,
        snapshot_reads: std::sync::atomic::AtomicUsize::new(0),
    });
    let from_material = SyncStart {
        secret: material.clone(),
        ..start
    };
    let again = core
        .start_sync(
            from_material,
            folder,
            Arc::clone(&reads) as Arc<dyn LocalStore>,
        )
        .await
        .unwrap();
    assert!(
        matches!(again.cached, CachedSyncView::Read { .. }),
        "a restart from key material reads the state the full keys saved"
    );
    assert_eq!(
        reads
            .snapshot_reads
            .load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    let again = again.session;
    let origin = "https://vault.example".to_owned();
    let sealed = again
        .seal_password(
            "hunter2".to_owned(),
            origin.clone(),
            "luke".to_owned(),
            entropy.clone(),
        )
        .await
        .unwrap();
    assert_eq!(
        again
            .open_password(
                sealed.clone(),
                origin.clone(),
                "luke".to_owned(),
                entropy.clone()
            )
            .await
            .unwrap(),
        "hunter2"
    );
    for wrong in [sync_entropy(8), material.clone()] {
        assert!(matches!(
            again
                .open_password(sealed.clone(), origin.clone(), "luke".to_owned(), wrong)
                .await,
            Err(CoreError::Sync {
                code: SyncCode::BadKeys
            })
        ));
    }
    let resumed = again.cycle(phone_browsing(), false, None).await.unwrap();
    assert_eq!(resumed.status, ardia_mobile_sync::ChainStatus::Ok);
    again.retire().await.unwrap();
    core.close().await.unwrap();
}

#[test]
fn a_sync_phrase_round_trips_and_a_wrong_one_is_named() {
    let entropy = sync_generate_entropy().unwrap();
    assert_eq!(entropy.len(), 32);
    let phrase = sync_phrase_of(entropy.clone()).unwrap();
    assert_eq!(phrase.split_whitespace().count(), 24);
    assert_eq!(
        sync_entropy_of(format!("  {}  ", phrase.to_uppercase())).unwrap(),
        entropy
    );
    assert_eq!(
        sync_entropy_of("not a phrase".to_owned()),
        Err(CoreError::Sync {
            code: SyncCode::WrongPhrase
        })
    );
    assert_eq!(
        sync_phrase_of(vec![1, 2, 3]),
        Err(CoreError::Sync {
            code: SyncCode::BadKeys
        })
    );
    assert_eq!(sync_new_device_id().unwrap().len(), 26);
}

struct OverlongFolder;

impl SyncFolder for OverlongFolder {
    fn list(&self, _: String) -> Result<Vec<ardia_mobile_sync::FolderEntry>, SyncFolderError> {
        Ok(Vec::new())
    }

    fn read(&self, _: String, max_bytes: u64) -> Result<Vec<u8>, SyncFolderError> {
        Ok(vec![0; usize::try_from(max_bytes).unwrap() + 1])
    }

    fn write(&self, _: String, _: Vec<u8>) -> Result<(), SyncFolderError> {
        Err(SyncFolderError::Unavailable)
    }

    fn create_directory(&self, _: String) -> Result<(), SyncFolderError> {
        Err(SyncFolderError::Exists)
    }

    fn remove(&self, _: String) -> Result<(), SyncFolderError> {
        Err(SyncFolderError::Missing)
    }

    fn start_download(&self, _: String) {}
}

#[test]
fn a_folder_that_returns_more_than_asked_is_refused() {
    use ardia_mobile_sync::SyncFolder as _;
    let bridge = crate::sync::FolderBridge(Arc::new(OverlongFolder));
    assert_eq!(
        bridge.read("a/b/c.nns", 16),
        Err(ardia_mobile_sync::FolderError::TooLarge)
    );
    assert_eq!(
        bridge.write("a/b/c.nns", b"x"),
        Err(ardia_mobile_sync::FolderError::Io("unavailable".to_owned()))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_navigation_commit_reaches_the_tab_and_history_through_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let tab = core
        .tabs()
        .apply(open_request("https://start.example/"), 10)
        .unwrap()
        .opened
        .unwrap();
    let commit = ardia_mobile_store::navigation::NavigationCommit {
        tab_id: tab.id.clone(),
        navigation_id: 1,
        url: "https://committed.example/".to_owned(),
        title: "Committed".to_owned(),
        favicon_url: None,
        transition: Transition::Link,
        can_go_back: true,
        can_go_forward: false,
        committed_ms: 20,
    };
    let first = core.tabs().commit_navigation(commit.clone()).await.unwrap();
    assert!(first.tab_changed && first.visit_id.is_some());
    let second = core.tabs().commit_navigation(commit).await.unwrap();
    assert_eq!(
        (second.tab_changed, second.visit_id),
        (false, first.visit_id)
    );
    assert_eq!(core.tabs().navigation(tab.id), Some(first.navigation));
    let visits = core
        .history()
        .page(None, String::new(), 10, None)
        .await
        .unwrap();
    assert_eq!(visits.len(), 1);
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn content_rules_come_back_as_named_versioned_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let rules = core
        .content_rules(
            Some(path_text(dir.path())),
            vec![
                FilterListInput {
                    id: "custom".to_owned(),
                    source: FilterListSource::Filters {
                        text: "||ads.example^\n".to_owned(),
                    },
                },
                FilterListInput {
                    id: "easylist".to_owned(),
                    source: FilterListSource::Bundled,
                },
            ],
        )
        .await
        .unwrap();
    let chunks = rules.chunks();
    assert_eq!(chunks.len(), 1);
    assert!(chunks[0].identifier.starts_with(&content_rules_prefix()));
    assert!(rules.json(chunks[0].identifier.clone()).is_some());
    assert_eq!(rules.json("ardia-phone-other-0of1".to_owned()), None);
    assert_eq!(
        rules.skipped(),
        vec![SkippedFilterList {
            id: "easylist".to_owned(),
            problem: FilterListProblem::Missing
        }]
    );
    assert!(
        core.content_rules(Some("relative/dir".to_owned()), Vec::new())
            .await
            .is_err()
    );
    core.close().await.unwrap();
}

struct CountingStore {
    inner: Arc<dyn LocalStore>,
    snapshot_reads: std::sync::atomic::AtomicUsize,
}

impl LocalStore for CountingStore {
    fn read(&self, file: ardia_mobile_sync::LocalFile) -> Result<Option<Vec<u8>>, LocalStoreError> {
        if file == ardia_mobile_sync::LocalFile::Snapshot {
            self.snapshot_reads
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.inner.read(file)
    }

    fn write(
        &self,
        file: ardia_mobile_sync::LocalFile,
        bytes: Vec<u8>,
    ) -> Result<(), LocalStoreError> {
        self.inner.write(file, bytes)
    }

    fn remove(&self, file: ardia_mobile_sync::LocalFile) -> Result<(), LocalStoreError> {
        self.inner.remove(file)
    }

    fn set_aside(
        &self,
        file: ardia_mobile_sync::LocalFile,
        reason: String,
    ) -> Result<(), LocalStoreError> {
        self.inner.set_aside(file, reason)
    }
}

struct GatedFolder {
    inner: Arc<dyn SyncFolder>,
    entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}

impl SyncFolder for GatedFolder {
    fn list(&self, path: String) -> Result<Vec<ardia_mobile_sync::FolderEntry>, SyncFolderError> {
        if let Some(entered) = self.entered.lock().take() {
            entered.send(()).unwrap();
            let release = self.release.lock().take().unwrap();
            release.recv().unwrap();
        }
        self.inner.list(path)
    }

    fn read(&self, path: String, max_bytes: u64) -> Result<Vec<u8>, SyncFolderError> {
        self.inner.read(path, max_bytes)
    }

    fn write(&self, path: String, bytes: Vec<u8>) -> Result<(), SyncFolderError> {
        self.inner.write(path, bytes)
    }

    fn create_directory(&self, path: String) -> Result<(), SyncFolderError> {
        self.inner.create_directory(path)
    }

    fn remove(&self, path: String) -> Result<(), SyncFolderError> {
        self.inner.remove(path)
    }

    fn start_download(&self, path: String) {
        self.inner.start_download(path);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_that_lands_while_a_cycle_waits_its_turn_stops_that_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("Shared");
    let local = dir.path().join("Local");
    for d in [&shared, &local] {
        std::fs::create_dir_all(d).unwrap();
    }
    let entropy = sync_entropy(11);
    mac_folder(&shared, &entropy);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let folder: Arc<dyn SyncFolder> = Arc::new(GatedFolder {
        inner: sync_folder_at(path_text(&shared)).unwrap(),
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    });
    let store = sync_store_at(path_text(&local)).unwrap();
    sync_prepare_fresh(
        Arc::clone(&store),
        "cancelphoneaaaaaaaaaaaaaa".to_owned(),
        Vec::new(),
    )
    .unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let start = SyncStart {
        device_id: "cancelphoneaaaaaaaaaaaaaa".to_owned(),
        secret: entropy,
        folder_identity: "file:///shared/".to_owned(),
        chain_seen: false,
    };
    let session = core.start_sync(start, folder, store).await.unwrap().session;
    let running = {
        let session = Arc::clone(&session);
        tokio::spawn(async move { session.cycle(phone_browsing(), false, None).await })
    };
    tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
        .await
        .unwrap();
    let queued = session.cycle(phone_browsing(), false, None);
    tokio::pin!(queued);
    tokio::select! {
        biased;
        _ = &mut queued => panic!("the queued cycle cannot finish while the first holds the engine"),
        () = std::future::ready(()) => {}
    }
    session.cancel();
    release_tx.send(()).unwrap();
    let first = running.await.unwrap();
    assert!(
        !matches!(&first, Ok(cycle) if cycle.status == ardia_mobile_sync::ChainStatus::Ok),
        "the running cycle stops: {first:?}"
    );
    assert_eq!(queued.await, Err(CoreError::Cancelled));
    let later = session.cycle(phone_browsing(), false, None).await.unwrap();
    assert_eq!(later.status, ardia_mobile_sync::ChainStatus::Ok);
    session.retire().await.unwrap();
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_calls_waiting_on_a_long_cycle_never_starve_the_rest_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("Shared");
    let local = dir.path().join("Local");
    for d in [&shared, &local] {
        std::fs::create_dir_all(d).unwrap();
    }
    let entropy = sync_entropy(12);
    mac_folder(&shared, &entropy);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let folder: Arc<dyn SyncFolder> = Arc::new(GatedFolder {
        inner: sync_folder_at(path_text(&shared)).unwrap(),
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    });
    let device = "starvephoneaaaaaaaaaaaaaa".to_owned();
    let store = sync_store_at(path_text(&local)).unwrap();
    sync_prepare_fresh(Arc::clone(&store), device.clone(), Vec::new()).unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let start = SyncStart {
        device_id: device,
        secret: entropy,
        folder_identity: "file:///shared/".to_owned(),
        chain_seen: false,
    };
    let session = core.start_sync(start, folder, store).await.unwrap().session;
    let running = {
        let session = Arc::clone(&session);
        tokio::spawn(async move { session.cycle(phone_browsing(), false, None).await })
    };
    tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
        .await
        .unwrap();
    let mut waiting: Vec<_> = (0..6)
        .map(|n| Box::pin(session.send_state(format!("key{n}"), None)))
        .collect();
    for call in &mut waiting {
        tokio::select! {
            biased;
            _ = call.as_mut() => panic!("the engine is held by the cycle"),
            () = std::future::ready(()) => {}
        }
    }
    let history =
        tokio::time::timeout(std::time::Duration::from_secs(10), core.history().clear()).await;
    drop(waiting);
    release_tx.send(()).unwrap();
    assert!(
        matches!(history, Ok(Ok(_))),
        "history waited behind sync: {history:?}"
    );
    running.await.unwrap().unwrap();
    session.retire().await.unwrap();
    core.close().await.unwrap();
}

#[test]
fn a_sync_start_never_prints_its_key() {
    let start = SyncStart {
        device_id: PHONE.to_owned(),
        secret: vec![0xab; 32],
        folder_identity: "file:///shared/".to_owned(),
        chain_seen: true,
    };
    let printed = format!("{start:?}");
    assert!(!printed.contains("171"), "{printed}");
    assert!(printed.contains(PHONE));
    assert!(printed.contains("secret: \"<redacted>\""), "{printed}");
}

fn database_in(dir: &Path) -> std::path::PathBuf {
    dir.join("Core").join(ardia_mobile_store::DATABASE_FILE)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_database_is_set_aside_on_request_and_the_core_starts_fresh() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Core")).unwrap();
    std::fs::write(database_in(dir.path()), vec![0x5a; 8192]).unwrap();
    assert_eq!(
        Core::open(config(dir.path(), None)).await.err(),
        Some(CoreError::Storage {
            code: StorageCode::Corrupt
        })
    );
    let core = Core::set_aside_and_reopen(config(dir.path(), None))
        .await
        .unwrap();
    assert_eq!(core.tabs().snapshot().open.len(), 0);
    core.close().await.unwrap();
    let kept = std::fs::read_dir(dir.path().join("Core"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".damaged-"))
        .count();
    assert_eq!(kept, 1, "the damaged file is kept beside the new one");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_healthy_database_is_never_set_aside() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    core.tabs()
        .apply(open_request("https://kept.example/"), 1)
        .unwrap();
    core.close().await.unwrap();
    let again = Core::set_aside_and_reopen(config(dir.path(), None))
        .await
        .unwrap();
    assert_eq!(again.tabs().snapshot().open.len(), 1);
    again.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_newer_database_is_named_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    core.close().await.unwrap();
    rusqlite::Connection::open(database_in(dir.path()))
        .unwrap()
        .execute_batch("PRAGMA user_version = 9999;")
        .unwrap();
    let newer = Some(CoreError::Storage {
        code: StorageCode::NewerSchema,
    });
    assert_eq!(Core::open(config(dir.path(), None)).await.err(), newer);
    assert_eq!(
        Core::set_aside_and_reopen(config(dir.path(), None))
            .await
            .err(),
        newer
    );
    assert!(database_in(dir.path()).exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_database_reads_as_protected_data_unavailable() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    core.close().await.unwrap();
    let path = database_in(dir.path());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let locked = Some(CoreError::Storage {
        code: StorageCode::ProtectedDataUnavailable,
    });
    let opened = Core::open(config(dir.path(), None)).await.err();
    let recovered = Core::set_aside_and_reopen(config(dir.path(), None))
        .await
        .err();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(opened, locked);
    assert_eq!(recovered, locked);
    assert!(path.exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deck_snapshot_matches_snapshot_and_deck_order_in_one_read() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let tabs = core.tabs();
    let first = tabs
        .apply(open_request("https://a.example/"), 10)
        .unwrap()
        .opened
        .unwrap();
    let second = tabs
        .apply(open_request("https://b.example/"), 20)
        .unwrap()
        .opened
        .unwrap();
    tabs.apply(open_request("https://c.example/"), 30).unwrap();
    tabs.apply(
        TabAction::Select {
            id: Some(first.id.clone()),
        },
        40,
    )
    .unwrap();
    tabs.apply(TabAction::Close { id: second.id }, 50).unwrap();
    let deck = tabs.deck_snapshot();
    let snapshot = tabs.snapshot();
    assert_eq!(deck.revision, snapshot.revision);
    assert_eq!(deck.order, tabs.deck_order());
    let stack: Vec<String> = tabs.stack_order().into_iter().map(|t| t.id).collect();
    assert_eq!(deck.stack, stack);
    assert_eq!(deck.stack.last(), Some(&first.id));
    assert_eq!(deck.order.len(), 2);
    assert_eq!(deck.selected_id, snapshot.selected_id);
    assert_eq!(deck.can_reopen, snapshot.can_reopen);
    assert!(deck.can_reopen);
    assert_eq!(deck.spaces, snapshot.spaces);
    assert_eq!(deck.archived_count, snapshot.archived_count);
    assert_eq!(deck.archived_count, 1);
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_refresh_shares_the_warm_index_with_readers() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    crate::omnibox::refresh_index(&core.inner).unwrap();
    let reader = core.inner.omnibox.read_index();
    let inner = Arc::clone(&core.inner);
    let (tx, rx) = std::sync::mpsc::channel();
    let refresh = std::thread::spawn(move || {
        tx.send(crate::omnibox::refresh_index(&inner)).unwrap();
    });
    let result = rx.recv_timeout(std::time::Duration::from_secs(2));
    drop(reader);
    refresh.join().unwrap();
    assert_eq!(result, Ok(Ok(())));
    core.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn visits_patch_the_live_index_into_what_a_rebuild_produces() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(config(dir.path(), None)).await.unwrap();
    let history = core.history();
    let visit = |page: u32, title: &str, at: i64| VisitInput {
        url: format!("https://patch{page}.example/"),
        title: title.to_owned(),
        transition: Transition::Link,
        space_id: None,
        visited_ms: at,
        is_private: false,
    };
    for page in 0..6 {
        history
            .record_visit(visit(page, &format!("Page {page}"), i64::from(page) + 1))
            .await
            .unwrap();
    }
    let omnibox = core.omnibox();
    crate::omnibox::refresh_index(&omnibox.inner).unwrap();
    for (n, page) in [2, 7, 2, 0, 9].into_iter().enumerate() {
        let title = if n == 2 { "" } else { "Revisited" };
        history
            .record_visit(visit(page, title, 100 + i64::try_from(n).unwrap()))
            .await
            .unwrap();
    }
    crate::omnibox::refresh_index(&omnibox.inner).unwrap();
    let rebuilt = crate::omnibox::build_index(&omnibox.inner).unwrap();
    assert!(omnibox.inner.omnibox.index_is(&rebuilt));
    core.close().await.unwrap();
}
