use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ardia_import_core::BookmarkNode;
use ardia_state::import::{BookmarkSource, import_bookmarks_bytes};
use ardia_state::windows::WindowKind;
use ardia_ui::host_data::{ImportBrowserProfile, ImportPlan, StageState};
use serde_json::{Value, json};

use crate::coordinator::AppCoordinator;
use crate::import::{ImportRequest, stages_for};
use crate::import_readers::firefox;
use crate::import_readers::{
    HistoryEntry, ImportedTab, MAXIMUM_TIMESTAMP_MS, PinNode, SpaceSuggestion, arc_extras,
    arc_sidebar, chromium_sessions, dia_tabs,
};
use crate::import_run::{ReadProfile, read_plan_reading};

const MAX_TREE_DEPTH: usize = 64;
const LARGE_HISTORY_ROWS: usize = 6_500;
const HISTORY_BATCH_LIMIT: usize = 2_000;

fn check_timestamp(label: &str, ms: f64) -> Result<(), String> {
    if !ms.is_finite() || ms.abs() >= MAXIMUM_TIMESTAMP_MS {
        Err(format!(
            "{label}: timestamp {ms:?} is non-finite or outside +/-{MAXIMUM_TIMESTAMP_MS:.1e}ms"
        ))
    } else {
        Ok(())
    }
}

fn bookmark_tree_depth(node: &BookmarkNode) -> usize {
    match &node.children {
        Some(children) if !children.is_empty() => {
            1 + children.iter().map(bookmark_tree_depth).max().unwrap_or(0)
        }
        _ => 1,
    }
}

fn check_pin_tree(label: &str, nodes: &[PinNode]) -> Result<(), String> {
    let mut visited_folders = 0usize;
    fn walk(
        label: &str,
        node: &PinNode,
        depth: usize,
        visited_folders: &mut usize,
    ) -> Result<(), String> {
        if depth > MAX_TREE_DEPTH {
            return Err(format!(
                "{label}: pin tree exceeded max depth {MAX_TREE_DEPTH} at '{}'",
                node.title
            ));
        }
        if node.is_folder() {
            *visited_folders += 1;
            if *visited_folders > 20_000 {
                return Err(format!("{label}: runaway folder expansion (likely cycle)"));
            }
        }
        for child in &node.children {
            walk(label, child, depth + 1, visited_folders)?;
        }
        Ok(())
    }
    for node in nodes {
        walk(label, node, 1, &mut visited_folders)?;
    }
    Ok(())
}

fn check_bookmark_tree(label: &str, root: &BookmarkNode) -> Result<(), String> {
    let depth = bookmark_tree_depth(root);
    if depth > MAX_TREE_DEPTH + 2 {
        return Err(format!(
            "{label}: bookmark tree depth {depth} exceeds cap {}",
            MAX_TREE_DEPTH + 2
        ));
    }
    fn check_dates(label: &str, node: &BookmarkNode) -> Result<(), String> {
        if let Some(added) = node.date_added {
            check_timestamp(label, added)?;
        }
        for child in node.children.iter().flatten() {
            check_dates(label, child)?;
        }
        Ok(())
    }
    check_dates(label, root)
}

fn check_imported_tabs(label: &str, tabs: &[ImportedTab]) -> Result<(), String> {
    for (idx, tab) in tabs.iter().enumerate() {
        if let Some(ms) = tab.last_active {
            check_timestamp(&format!("{label}[{idx}]"), ms)?;
        }
    }
    Ok(())
}

fn check_window_budget(
    label: &str,
    main_windows_before: usize,
    main_windows_after: usize,
    forbidden_tabs_before: usize,
    forbidden_tabs_after: usize,
) -> Result<(), String> {
    let spawned = main_windows_after.saturating_sub(main_windows_before);
    let max_allowed = if main_windows_before == 0 { 1 } else { 0 };
    if spawned > max_allowed {
        return Err(format!(
            "{label}: opened {spawned} main window(s) (before={main_windows_before}, after={main_windows_after}, budget={max_allowed})"
        ));
    }
    if main_windows_after > 1 && main_windows_before <= 1 {
        return Err(format!(
            "{label}: ended with {main_windows_after} main windows (> 1)"
        ));
    }
    if forbidden_tabs_after > forbidden_tabs_before {
        return Err(format!(
            "{label}: imported {} tab(s) into Incognito or LittleArdia window",
            forbidden_tabs_after - forbidden_tabs_before
        ));
    }
    Ok(())
}

fn staging_dirs_for_prefix(root: &Path, prefix: &str) -> Vec<PathBuf> {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.starts_with(prefix))
        })
        .collect()
}

fn check_no_leaked_staging_dirs(
    label: &str,
    before: &HashSet<PathBuf>,
    after: &HashSet<PathBuf>,
) -> Result<(), String> {
    let leaked: Vec<&PathBuf> = after.difference(before).collect();
    if !leaked.is_empty() {
        return Err(format!(
            "{label}: leaked {} temp/staging dir(s): {leaked:?}",
            leaked.len()
        ));
    }
    Ok(())
}

fn adversarial_blobs() -> Vec<Vec<u8>> {
    vec![
        Vec::new(),
        b"{".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"{\"broken\": ".to_vec(),
        vec![0xFF, 0xFE, 0x00, 0x01, 0x80, 0xC0, 0xAF],
        b"bplist00truncated".to_vec(),
        b"SQLite format 3\0not-a-real-db".to_vec(),
        b"SNSS\x01\x00\x00\x00\xFF\xFF".to_vec(),
        b"mozLz40\0\xFF\xFF\xFF\x7Fbad".to_vec(),
    ]
}

fn adversarial_arc_sidebar_json() -> Vec<u8> {
    let mut items: Vec<Value> = vec![
        json!("PIN"),
        json!({
            "id": "PIN",
            "childrenIds": ["LOOP_A", "LOOP_A", "LOOP_B", "TAB_1", "TAB_1", "DEEP_0", "MISSING"]
        }),
        json!("LOOP_A"),
        json!({
            "id": "LOOP_A",
            "parentID": "PIN",
            "title": "Cycle A",
            "childrenIds": ["LOOP_A", "LOOP_B", "TAB_1"],
            "data": { "list": {} }
        }),
        json!("LOOP_B"),
        json!({
            "id": "LOOP_B",
            "parentID": "LOOP_A",
            "title": "Cycle B",
            "childrenIds": ["LOOP_A", "LOOP_B"],
            "data": { "list": {} }
        }),
        json!("TAB_1"),
        json!({
            "id": "TAB_1",
            "parentID": "LOOP_A",
            "data": {
                "tab": {
                    "savedURL": "https://arc-adversarial.example/",
                    "savedTitle": "Arc Tab",
                    "timeLastActiveAt": 1e308
                }
            }
        }),
        json!("TAB_HUGE"),
        json!({
            "id": "TAB_HUGE",
            "parentID": "PIN",
            "data": {
                "tab": {
                    "savedURL": "https://arc-huge-time.example/",
                    "savedTitle": "Huge Time",
                    "timeLastActiveAt": 1e20
                }
            }
        }),
    ];
    for depth in 0..80usize {
        let id = format!("DEEP_{depth}");
        let child = if depth + 1 < 80 {
            vec![format!("DEEP_{}", depth + 1)]
        } else {
            vec!["DEEP_LEAF".to_owned()]
        };
        items.push(json!(id));
        items.push(json!({
            "id": id,
            "parentID": if depth == 0 { "PIN".to_owned() } else { format!("DEEP_{}", depth - 1) },
            "title": format!("Arc Depth {depth}"),
            "childrenIds": child,
            "data": { "list": {} }
        }));
    }
    items.push(json!("DEEP_LEAF"));
    items.push(json!({
        "id": "DEEP_LEAF",
        "parentID": "DEEP_79",
        "data": {
            "tab": {
                "savedURL": "https://arc-deep.example/",
                "savedTitle": "Deep Leaf"
            }
        }
    }));
    serde_json::to_vec(&json!({
        "sidebar": {
            "containers": [
                { "global": {} },
                {
                    "items": items,
                    "spaces": [
                        {
                            "id": "SPACE_ADV",
                            "title": "Adversarial",
                            "profile": { "default": true },
                            "containerIDs": ["pinned", "PIN", "unpinned", "PIN"],
                            "customInfo": {
                                "iconType": { "emoji": 0x1_0000_0041u64 }
                            }
                        },
                        {
                            "id": "SPACE_SURROGATE",
                            "title": "Surrogate",
                            "profile": { "default": true },
                            "containerIDs": ["pinned", "PIN"],
                            "customInfo": {
                                "iconType": { "emoji": 0xD800u64 }
                            }
                        }
                    ]
                }
            ]
        }
    }))
    .expect("arc json")
}

fn adversarial_arc_archive_json() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "items": [
            {
                "archivedAt": 1e308,
                "sidebarItem": { "data": { "tab": { "savedURL": "https://inf.example/", "savedTitle": "Inf" } } }
            },
            {
                "archivedAt": 1e20,
                "sidebarItem": { "data": { "tab": { "savedURL": "https://huge.example/", "savedTitle": "Huge" } } }
            },
            {
                "archivedAt": 700_000_000.0,
                "sidebarItem": { "data": { "tab": { "savedURL": "https://valid.example/", "savedTitle": "Valid" } } }
            },
            "garbage",
            null
        ]
    }))
    .expect("arc archive json")
}

fn adversarial_chromium_bookmarks_json(depth: usize) -> Vec<u8> {
    let mut node = json!({
        "id": "leaf",
        "name": "Deep Bookmark",
        "type": "url",
        "url": "https://chromium-deep.example/",
        "date_added": "9223372036854775807"
    });
    for level in (0..depth).rev() {
        node = json!({
            "id": format!("folder-{level}"),
            "name": format!("Folder {level}"),
            "type": "folder",
            "children": [node]
        });
    }
    serde_json::to_vec(&json!({
        "version": 1,
        "roots": {
            "bookmark_bar": {
                "id": "1",
                "name": "Bookmarks Bar",
                "type": "folder",
                "children": [
                    node,
                    {
                        "id": "1",
                        "name": "Dup ID",
                        "type": "url",
                        "url": "https://dup.example/",
                        "date_added": "99999999999999999999999999"
                    }
                ]
            }
        }
    }))
    .expect("chromium bookmarks json")
}

fn adversarial_firefox_session_json() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "windows": [
            {
                "selected": 999,
                "tabs": [
                    {
                        "index": 1,
                        "lastAccessed": 1e308,
                        "entries": [{ "url": "https://ff-inf.example/", "title": "Inf" }]
                    },
                    {
                        "index": -50,
                        "lastAccessed": 9.5e15,
                        "entries": [{ "url": "https://ff-huge.example/", "title": "Huge" }]
                    },
                    {
                        "index": 1,
                        "entries": []
                    },
                    {
                        "index": 1,
                        "lastAccessed": 1_700_000_000_000.0,
                        "entries": [{ "url": "https://ff-ok.example/", "title": "OK" }]
                    }
                ],
                "groups": [
                    { "id": "g1", "name": "Group", "color": "blue" },
                    { "id": "g1", "name": "Dup Group", "color": "red" }
                ]
            }
        ]
    }))
    .expect("firefox session json")
}

fn coordinator_with_engine(
    setup: impl FnOnce(&ardia_engine::MockBrowserEngine),
) -> Arc<AppCoordinator> {
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("adv"),
    ));
    let mock = Arc::new(ardia_engine::MockBrowserEngine::started());
    setup(&mock);
    let engine: Arc<dyn ardia_engine::BrowserEngine> = mock;
    let app = AppCoordinator::new(store, engine, crate::CoordinatorConfig::default());
    app.start();
    app.pump();
    app
}

fn apply_sync(
    app: &AppCoordinator,
    plan: ImportPlan,
    read: Vec<ReadProfile>,
    cancel: Arc<AtomicBool>,
) {
    let run = app.begin_import(
        &plan.source_name,
        stages_for(&ImportRequest {
            source: plan.source_id.clone(),
            data: plan.kinds.clone(),
        }),
    );
    app.apply_import(run, &cancel, plan, Ok(read), None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !cancel.load(Ordering::Acquire) && !app.import_progress().is_some_and(|p| p.finished) {
        assert!(
            std::time::Instant::now() < deadline,
            "import did not finish"
        );
        app.pump();
        app.poll_parked();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    for _ in 0..20 {
        app.pump();
        app.poll_parked();
    }
}

#[test]
fn adversarial_arc_dia_chromium_firefox_parsers_satisfy_universal_postconditions() {
    for blob in adversarial_blobs() {
        let _ = arc_sidebar::parse(&blob);
        let _ = arc_extras::routing(&blob, &Default::default());
        let _ = arc_extras::archive(Some(&blob), None, &Default::default());
        let _ = chromium_sessions::parse(&blob, None);
        let _ = firefox::decompress_mozlz4(&blob);
        let _ = firefox::session(&blob);
        let _ = import_bookmarks_bytes(BookmarkSource::Chromium, &blob);
        let _ = import_bookmarks_bytes(BookmarkSource::NetscapeHtml, &blob);
        let _ = ardia_state::plist::parse_binary(&blob);
    }

    let arc = arc_sidebar::parse(&adversarial_arc_sidebar_json()).expect("arc parses");
    assert!(!arc.spaces.is_empty());
    for space in &arc.spaces {
        check_pin_tree("arc.pinned", &space.pinned).expect("arc pin tree valid");
        check_imported_tabs("arc.tabs", &space.tabs).expect("arc tabs timestamps valid");
        assert!(
            space.emoji.as_deref() != Some("A"),
            "codepoint > u32::MAX must not truncate into ASCII 'A'"
        );
    }

    let archive = arc_extras::archive(
        Some(&adversarial_arc_archive_json()),
        None,
        &Default::default(),
    )
    .expect("arc archive parses");
    for tab in &archive.tabs {
        check_timestamp("arc.archive", tab.archived_at).expect("arc archive timestamp bounded");
    }

    let bookmarks = import_bookmarks_bytes(
        BookmarkSource::Chromium,
        &adversarial_chromium_bookmarks_json(80),
    );
    if let Ok(tree) = bookmarks {
        check_bookmark_tree("chromium.bookmarks", &tree).expect("chromium bookmarks bounded");
    }

    let ff_session = firefox::session(&adversarial_firefox_session_json()).expect("ff session");
    check_imported_tabs("firefox.session", &ff_session.tabs)
        .expect("ff session timestamps bounded");

    let dia_reply = dia_tabs::build(&[dia_tabs::ScriptWindow {
        id: "w1".into(),
        name: "Main".into(),
        index: 1,
        profiles: vec![dia_tabs::ScriptProfile {
            name: "Work".into(),
            index: 1,
            tabs: vec![
                dia_tabs::ScriptTab {
                    id: "dup".into(),
                    title: "Valid".into(),
                    url: Some("https://dia.example/a".into()),
                    is_pinned: true,
                    is_focused: true,
                },
                dia_tabs::ScriptTab {
                    id: "dup".into(),
                    title: "Valid Dup".into(),
                    url: Some("https://dia.example/a".into()),
                    is_pinned: false,
                    is_focused: false,
                },
                dia_tabs::ScriptTab {
                    id: "bad".into(),
                    title: "Bad".into(),
                    url: Some("javascript:alert(1)".into()),
                    is_pinned: false,
                    is_focused: false,
                },
            ],
        }],
    }]);
    assert_eq!(dia_reply.profiles.len(), 1);
    assert_eq!(dia_reply.profiles[0].pinned.len(), 1);
    assert_eq!(dia_reply.profiles[0].tabs.len(), 0);
}

#[test]
fn multi_space_import_respects_window_budget_and_never_targets_incognito_or_little_ardia() {
    let _serial = crate::telemetry::test_client::serial();
    let app = coordinator_with_engine(|engine| {
        engine.set_service_handler("ac_history_import", |_, _| Ok(json!({ "ok": true })));
    });

    let incog_win = app
        .store()
        .dispatch(ardia_state::Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .expect("incognito window")
        .window
        .expect("incognito id");
    let little_win = app
        .store()
        .dispatch(ardia_state::Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: None,
            url: Some("https://little.example/".into()),
            frame: None,
        })
        .expect("little ardia window")
        .window
        .expect("little ardia id");

    let state_before = app.store().snapshot();
    let main_before = state_before
        .windows
        .values()
        .filter(|w| w.kind == WindowKind::Main)
        .count();
    let forbidden_before = state_before.view_tabs(incog_win.as_str(), None).len()
        + state_before.view_tabs(little_win.as_str(), None).len();

    let spaces: Vec<SpaceSuggestion> = (0..5)
        .map(|i| SpaceSuggestion {
            id: format!("space-{i}"),
            name: format!("Space {i}"),
            profile_id: "Default".into(),
            tabs: vec![ImportedTab {
                url: format!("https://space-{i}.example/tab"),
                title: format!("Space {i} Tab"),
                ..ImportedTab::default()
            }],
            pinned: vec![PinNode {
                title: format!("Pinned {i}"),
                url: Some(format!("https://space-{i}.example/pin")),
                ..PinNode::default()
            }],
            ..SpaceSuggestion::default()
        })
        .collect();

    let plan = ImportPlan {
        source_id: "arc".into(),
        source_name: "Arc".into(),
        kinds: vec!["tabs".into(), "pinnedTabs".into()],
        ..Default::default()
    };
    apply_sync(
        &app,
        plan,
        vec![ReadProfile {
            name: "Default".into(),
            spaces: Some(Ok(spaces)),
            ..ReadProfile::default()
        }],
        Arc::new(AtomicBool::new(false)),
    );

    let state_after = app.store().snapshot();
    let forbidden_tab_ids: HashSet<String> = state_after
        .view_tabs(incog_win.as_str(), None)
        .into_iter()
        .chain(state_after.view_tabs(little_win.as_str(), None))
        .map(|tab| tab.id.as_str().to_owned())
        .collect();
    let mut matched_profile_ids = HashSet::new();
    for i in 0..5 {
        let expected_tab_url = format!("https://space-{i}.example/tab");
        let expected_pin_url = format!("https://space-{i}.example/pin");
        let tab = state_after
            .tabs
            .values()
            .find(|t| t.url == expected_tab_url && !t.is_pinned())
            .unwrap_or_else(|| panic!("missing imported tab for space {i}: {expected_tab_url}"));
        let pin = state_after
            .tabs
            .values()
            .find(|t| t.url == expected_pin_url && t.is_pinned())
            .unwrap_or_else(|| panic!("missing imported pin for space {i}: {expected_pin_url}"));
        assert!(
            !forbidden_tab_ids.contains(tab.id.as_str()),
            "space {i} tab landed in a forbidden window"
        );
        assert!(
            !forbidden_tab_ids.contains(pin.id.as_str()),
            "space {i} pin landed in a forbidden window"
        );
        assert_eq!(
            tab.profile_id, pin.profile_id,
            "space {i} tab and pin must land in the same normal profile"
        );
        assert!(
            !tab.is_incognito() && !pin.is_incognito(),
            "space {i} must not land in an incognito profile"
        );
        let profile = state_after
            .profile(tab.profile_id.as_str())
            .unwrap_or_else(|| panic!("space {i} profile missing from state"));
        assert_eq!(
            profile.name,
            format!("Space {i}"),
            "space {i} should map to profile Space {i}"
        );
        matched_profile_ids.insert(tab.profile_id.as_str().to_owned());
    }
    assert_eq!(
        matched_profile_ids.len(),
        5,
        "all 5 spaces must land in 5 distinct normal profiles, got {matched_profile_ids:?}"
    );
    let main_after = state_after
        .windows
        .values()
        .filter(|w| w.kind == WindowKind::Main)
        .count();
    let forbidden_after = state_after.view_tabs(incog_win.as_str(), None).len()
        + state_after.view_tabs(little_win.as_str(), None).len();

    check_window_budget(
        "multi-space-arc-import",
        main_before,
        main_after,
        forbidden_before,
        forbidden_after,
    )
    .expect("multi-space import obeys window budget");
}

#[test]
fn large_history_import_batches_cleanly_cancels_promptly_and_allows_subsequent_import() {
    let _serial = crate::telemetry::test_client::serial();
    let batch_sizes = Arc::new(parking_lot::Mutex::new(Vec::<usize>::new()));
    let recorded = Arc::clone(&batch_sizes);
    let cancel_after_two = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&cancel_after_two);
    let active_cancel = Arc::new(parking_lot::Mutex::new(Arc::new(AtomicBool::new(false))));
    let active_for_cb = Arc::clone(&active_cancel);
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cb = Arc::clone(&calls);

    let app = coordinator_with_engine(move |engine| {
        engine.set_service_handler("ac_history_import", move |_, args| {
            let count = args["rows"].as_array().map_or(0, Vec::len);
            recorded.lock().push(count);
            let n = calls_cb.fetch_add(1, Ordering::SeqCst) + 1;
            if cancel_flag.load(Ordering::Acquire) && n >= 2 {
                active_for_cb.lock().store(true, Ordering::Release);
            }
            Ok(json!({ "ok": true }))
        });
    });

    let large_entries: Vec<HistoryEntry> = (0..LARGE_HISTORY_ROWS)
        .map(|i| HistoryEntry {
            url: format!("https://batch-{i}.example/page"),
            title: format!("Page {i}"),
            visits: 1,
            last_visit_ms: 1_700_000_000_000.0 + i as f64,
        })
        .collect();

    cancel_after_two.store(true, Ordering::Release);
    let cancel_first = Arc::new(AtomicBool::new(false));
    *active_cancel.lock() = Arc::clone(&cancel_first);
    let plan = ImportPlan {
        source_id: "chrome".into(),
        source_name: "Chrome".into(),
        kinds: vec!["history".into()],
        ..Default::default()
    };
    apply_sync(
        &app,
        plan.clone(),
        vec![ReadProfile {
            name: "Default".into(),
            history: Some(Ok(large_entries.clone())),
            ..ReadProfile::default()
        }],
        Arc::clone(&cancel_first),
    );
    assert!(
        cancel_first.load(Ordering::Acquire),
        "cancellation triggered"
    );
    let cancelled_calls = calls.load(Ordering::SeqCst);
    assert!(
        cancelled_calls >= 2 && cancelled_calls < LARGE_HISTORY_ROWS.div_ceil(HISTORY_BATCH_LIMIT),
        "mid-batch cancellation halted early (ran {cancelled_calls} batches)"
    );

    cancel_after_two.store(false, Ordering::Release);
    batch_sizes.lock().clear();
    calls.store(0, Ordering::SeqCst);
    let cancel_second = Arc::new(AtomicBool::new(false));
    *active_cancel.lock() = Arc::clone(&cancel_second);
    apply_sync(
        &app,
        plan,
        vec![ReadProfile {
            name: "Default".into(),
            history: Some(Ok(large_entries)),
            ..ReadProfile::default()
        }],
        cancel_second,
    );

    let sizes = batch_sizes.lock().clone();
    assert!(
        sizes.len() >= LARGE_HISTORY_ROWS.div_ceil(HISTORY_BATCH_LIMIT),
        "expected >= {} batches, got {}",
        LARGE_HISTORY_ROWS.div_ceil(HISTORY_BATCH_LIMIT),
        sizes.len()
    );
    assert!(
        sizes.iter().all(|&n| n > 0 && n <= HISTORY_BATCH_LIMIT),
        "batch sizes exceeded {HISTORY_BATCH_LIMIT}: {sizes:?}"
    );
    let total_sent: usize = sizes.iter().sum();
    assert_eq!(total_sent, LARGE_HISTORY_ROWS);
    let stage = app
        .import_progress()
        .and_then(|p| p.stage("history").cloned())
        .expect("history stage");
    assert_eq!(stage.state, StageState::Done);
    assert_eq!(stage.done, LARGE_HISTORY_ROWS);

    let pre_cancelled = AtomicBool::new(true);
    let staging_dir = tempfile::tempdir().expect("staging dir");
    let before: HashSet<PathBuf> = staging_dirs_for_prefix(staging_dir.path(), "ardia-import-")
        .into_iter()
        .collect();
    let cancelled_plan = ImportPlan {
        source_id: "chrome".into(),
        source_name: "Chrome".into(),
        profiles: vec![ImportBrowserProfile {
            id: "Default".into(),
            name: "Default".into(),
            path: "/nonexistent/profile".into(),
            is_default: true,
            ..Default::default()
        }],
        kinds: vec!["history".into(), "bookmarks".into(), "tabs".into()],
        ..Default::default()
    };
    let read = crate::import_readers::sqlite::with_staging_root(staging_dir.path(), || {
        read_plan_reading(&cancelled_plan, None, &pre_cancelled, None, false, &|| {
            Some(Err("stopped".into()))
        })
    });
    assert!(read.is_ok());
    let after: HashSet<PathBuf> = staging_dirs_for_prefix(staging_dir.path(), "ardia-import-")
        .into_iter()
        .collect();
    check_no_leaked_staging_dirs("cancelled-read-plan", &before, &after)
        .expect("cancelled read leaves 0 staging dirs");
}
