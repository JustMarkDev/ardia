use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use ardia_import_core::BookmarkNode;
use ardia_state::import::{BookmarkSource, import_bookmarks_bytes};
use ardia_state::windows::WindowKind;
use ardia_ui::host_data::{ImportBrowserProfile, ImportPlan, StageState};
use serde_json::{Value, json};

#[cfg(target_os = "macos")]
use super::firefox;
use super::{
    HistoryEntry, ImportedTab, MAXIMUM_TIMESTAMP_MS, PinNode, SpaceSuggestion, arc_extras,
    arc_sidebar, chromium_sessions, dia_tabs,
};
use crate::coordinator::AppCoordinator;
use crate::import::{ImportRequest, stages_for};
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

#[cfg(target_os = "macos")]
fn check_history_entries(label: &str, entries: &[HistoryEntry]) -> Result<(), String> {
    for (idx, entry) in entries.iter().enumerate() {
        check_timestamp(&format!("{label}[{idx}]"), entry.last_visit_ms)?;
    }
    Ok(())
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

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
mod sqlite_fixtures {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::path::Path;

    #[repr(C)]
    struct RawDb {
        _private: [u8; 0],
    }

    const SQLITE_OK: c_int = 0;
    const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;
    const SQLITE_OPEN_CREATE: c_int = 0x0000_0004;

    #[link(name = "sqlite3")]
    unsafe extern "C" {
        fn sqlite3_open_v2(
            filename: *const c_char,
            db: *mut *mut RawDb,
            flags: c_int,
            vfs: *const c_char,
        ) -> c_int;
        fn sqlite3_close(db: *mut RawDb) -> c_int;
        fn sqlite3_exec(
            db: *mut RawDb,
            sql: *const c_char,
            callback: *const c_void,
            argument: *mut c_void,
            error: *mut *mut c_char,
        ) -> c_int;
        fn sqlite3_free(ptr: *mut c_void);
    }

    pub fn create_db(path: &Path, sql: &str) {
        let c_path = CString::new(path.to_string_lossy().as_bytes()).expect("c path");
        let c_sql = CString::new(sql).expect("c sql");
        let mut db = std::ptr::null_mut();
        let status = unsafe {
            sqlite3_open_v2(
                c_path.as_ptr(),
                &mut db,
                SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE,
                std::ptr::null(),
            )
        };
        assert_eq!(status, SQLITE_OK, "sqlite3_open_v2 failed for {path:?}");
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        let exec = unsafe {
            sqlite3_exec(
                db,
                c_sql.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut err_ptr,
            )
        };
        if !err_ptr.is_null() {
            let msg = unsafe { std::ffi::CStr::from_ptr(err_ptr) }
                .to_string_lossy()
                .into_owned();
            unsafe {
                sqlite3_free(err_ptr.cast());
                sqlite3_close(db);
            }
            panic!("sqlite3_exec failed for {path:?}: {msg}");
        }
        assert_eq!(exec, SQLITE_OK, "sqlite3_exec status {exec}");
        unsafe { sqlite3_close(db) };
    }
}

#[cfg(target_os = "macos")]
fn find_bookmark_by_url<'a>(node: &'a BookmarkNode, url: &str) -> Option<&'a BookmarkNode> {
    if node.url.as_deref() == Some(url) {
        return Some(node);
    }
    for child in node.children.iter().flatten() {
        if let Some(found) = find_bookmark_by_url(child, url) {
            return Some(found);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn build_deep_safari_bookmarks_plist(depth: usize) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = Vec::new();
    let add_ascii = |objs: &mut Vec<Vec<u8>>, s: &str| -> usize {
        let idx = objs.len();
        let mut buf = Vec::new();
        let len = s.len();
        if len < 15 {
            buf.push(0x50 | (len as u8));
        } else {
            buf.push(0x5F);
            buf.push(0x10);
            buf.push(len as u8);
        }
        buf.extend_from_slice(s.as_bytes());
        objs.push(buf);
        idx
    };
    let k_type = add_ascii(&mut objects, "WebBookmarkType");
    let v_list = add_ascii(&mut objects, "WebBookmarkTypeList");
    let v_leaf = add_ascii(&mut objects, "WebBookmarkTypeLeaf");
    let k_children = add_ascii(&mut objects, "Children");
    let k_title = add_ascii(&mut objects, "Title");
    let v_folder_name = add_ascii(&mut objects, "Nested");
    let k_url = add_ascii(&mut objects, "URLString");
    let v_url = add_ascii(&mut objects, "https://safari-deep.example/");
    let v_shallow_inf_url = add_ascii(&mut objects, "https://safari-reading-list.example/");
    let v_shallow_huge_url = add_ascii(&mut objects, "https://safari-reading-list-huge.example/");
    let k_reading = add_ascii(&mut objects, "ReadingList");
    let k_date = add_ascii(&mut objects, "DateAdded");
    let inf_date_idx = objects.len();
    let mut inf_date_obj = vec![0x33u8];
    inf_date_obj.extend_from_slice(&f64::INFINITY.to_be_bytes());
    objects.push(inf_date_obj);
    let inf_reading_dict = objects.len();
    objects.push(vec![0xD1, k_date as u8, inf_date_idx as u8]);
    let huge_date_idx = objects.len();
    let mut huge_date_obj = vec![0x33u8];
    huge_date_obj.extend_from_slice(&1e20f64.to_be_bytes());
    objects.push(huge_date_obj);
    let huge_reading_dict = objects.len();
    objects.push(vec![0xD1, k_date as u8, huge_date_idx as u8]);
    let shallow_inf_leaf = objects.len();
    objects.push(vec![
        0xD3,
        k_type as u8,
        k_url as u8,
        k_reading as u8,
        v_leaf as u8,
        v_shallow_inf_url as u8,
        inf_reading_dict as u8,
    ]);
    let shallow_huge_leaf = objects.len();
    objects.push(vec![
        0xD3,
        k_type as u8,
        k_url as u8,
        k_reading as u8,
        v_leaf as u8,
        v_shallow_huge_url as u8,
        huge_reading_dict as u8,
    ]);
    let mut current = objects.len();
    objects.push(vec![
        0xD3,
        k_type as u8,
        k_url as u8,
        k_reading as u8,
        v_leaf as u8,
        v_url as u8,
        inf_reading_dict as u8,
    ]);
    for _ in 0..depth {
        let arr = objects.len();
        objects.push(vec![0xA1, current as u8]);
        let folder = objects.len();
        objects.push(vec![
            0xD3,
            k_type as u8,
            k_title as u8,
            k_children as u8,
            v_list as u8,
            v_folder_name as u8,
            arr as u8,
        ]);
        current = folder;
    }
    let root_arr = objects.len();
    objects.push(vec![
        0xA3,
        current as u8,
        shallow_inf_leaf as u8,
        shallow_huge_leaf as u8,
    ]);
    let root = objects.len();
    objects.push(vec![0xD1, k_children as u8, root_arr as u8]);

    let ref_size: u8 = if objects.len() <= 255 { 1 } else { 2 };
    assert_eq!(ref_size, 1, "keep object count under 256 for 1-byte refs");

    let mut out = b"bplist00".to_vec();
    let mut offsets: Vec<u32> = Vec::with_capacity(objects.len());
    for obj in &objects {
        offsets.push(out.len() as u32);
        out.extend_from_slice(obj);
    }
    let table_offset = out.len() as u64;
    for off in &offsets {
        out.extend_from_slice(&off.to_be_bytes());
    }
    let mut trailer = [0u8; 32];
    trailer[6] = 4;
    trailer[7] = 1;
    trailer[8..16].copy_from_slice(&(objects.len() as u64).to_be_bytes());
    trailer[16..24].copy_from_slice(&(root as u64).to_be_bytes());
    trailer[24..32].copy_from_slice(&table_offset.to_be_bytes());
    out.extend_from_slice(&trailer);
    out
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
        #[cfg(target_os = "macos")]
        {
            let _ = firefox::decompress_mozlz4(&blob);
            let _ = firefox::session(&blob);
        }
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

    #[cfg(target_os = "macos")]
    {
        let ff_session = firefox::session(&adversarial_firefox_session_json()).expect("ff session");
        check_imported_tabs("firefox.session", &ff_session.tabs)
            .expect("ff session timestamps bounded");
    }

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

#[cfg(target_os = "macos")]
#[test]
fn adversarial_sqlite_and_plist_importers_cover_all_five_browsers_without_leaks() {
    use super::{chromium_history, dia_sidebar, safari, sqlite, sqlite::Snapshot};

    let dir = tempfile::tempdir().expect("tempdir");
    let staging_root = dir.path().join("staging");
    std::fs::create_dir_all(&staging_root).expect("staging root");
    let staging_before: HashSet<PathBuf> = staging_dirs_for_prefix(&staging_root, "ardia-import-")
        .into_iter()
        .collect();

    sqlite::with_staging_root(&staging_root, || {
        let empty_dir = dir.path().join("empty-profile");
        std::fs::create_dir_all(&empty_dir).expect("empty dir");
        assert!(chromium_history::read(&empty_dir).is_err());
        assert!(firefox::bookmarks(&empty_dir.join("places.sqlite")).is_err());
        assert!(firefox::history(&empty_dir.join("places.sqlite")).is_err());
        assert!(safari::bookmarks(&empty_dir.join("Bookmarks.plist")).is_err());
        assert!(safari::history(&empty_dir.join("History.db")).is_err());
        assert!(arc_sidebar::load(&empty_dir).is_none());

        let corrupt_dir = dir.path().join("corrupt");
        std::fs::create_dir_all(&corrupt_dir).expect("corrupt dir");
        for (idx, blob) in adversarial_blobs().iter().enumerate() {
            let p = corrupt_dir.join(format!("blob-{idx}"));
            std::fs::write(&p, blob).expect("write blob");
            let _ = Snapshot::copying(&p);
            let _ = Snapshot::from_bytes(blob, "blob");
            let _ = safari::bookmarks(&p);
            let _ = safari::history(&p);
            let _ = safari::tabs(&p);
            let _ = safari::load_export(&p);
            let _ = firefox::bookmarks(&p);
            let _ = firefox::history(&p);
        }

        let chrome_dir = dir.path().join("chrome-adv");
        std::fs::create_dir_all(&chrome_dir).expect("chrome dir");
        let mut chrome_sql = String::from(
            "CREATE TABLE urls (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_time INTEGER);\
             INSERT INTO urls VALUES (1, 'https://huge-webkit.example/', 'Huge', 1, 0, 9223372036854775807);\
             INSERT INTO urls VALUES (2, 'https://neg-webkit.example/', 'Neg', -5, 0, -100);\
             INSERT INTO urls VALUES (3, 'javascript:void(0)', 'JS', 1, 0, 13350000000000000);",
        );
        for i in 0..LARGE_HISTORY_ROWS {
            chrome_sql.push_str(&format!(
                "INSERT INTO urls VALUES ({}, 'https://chrome-row-{i}.example/', 'Row {i}', 2, 0, {});",
                i + 10,
                13_350_000_000_000_000i64 + (i as i64) * 1_000_000
            ));
        }
        sqlite_fixtures::create_db(&chrome_dir.join("History"), &chrome_sql);
        let cancel_copy = AtomicBool::new(true);
        assert!(Snapshot::copying_cancellable(&chrome_dir.join("History"), &cancel_copy).is_err());
        assert!(chromium_history::read_cancellable(&chrome_dir, &cancel_copy).is_err());

        let cancel_query = AtomicBool::new(false);
        let query_snap = Snapshot::copying_cancellable(&chrome_dir.join("History"), &cancel_query)
            .expect("snap");
        assert_eq!(
            staging_dirs_for_prefix(&staging_root, "ardia-import-").len(),
            1,
            "active snapshot must stage inside the test staging root"
        );
        let mut seen_rows = 0usize;
        let query_res = query_snap.query_cancellable(
            "SELECT url FROM urls ORDER BY last_visit_time DESC",
            &cancel_query,
            |_| {
                seen_rows += 1;
                if seen_rows >= 50 {
                    cancel_query.store(true, Ordering::Release);
                }
                true
            },
        );
        drop(query_snap);
        assert!(query_res.is_err(), "mid-query cancellation returns error");
        assert!(
            seen_rows < LARGE_HISTORY_ROWS / 2,
            "mid-query cancellation halted promptly at {seen_rows} rows"
        );

        let chrome_history = chromium_history::read(&chrome_dir).expect("chrome history");
        assert!(chrome_history.len() >= LARGE_HISTORY_ROWS);
        check_history_entries("chrome.history", &chrome_history)
            .expect("chrome timestamps bounded");

        let dia_db_path = dir.path().join("dia-tabs.sqlite");
        let mut dia_sql = String::from(
            "CREATE TABLE spaces (id TEXT, title TEXT, theme TEXT, creation_date REAL);\
             CREATE TABLE nodes (id INTEGER, kind TEXT, entity_id TEXT, parent_id INTEGER, space_id TEXT, \"order\" INTEGER, deleted_at INTEGER);\
             CREATE TABLE tab_groups (id TEXT, node_id INTEGER, title TEXT, icon TEXT, theme TEXT);\
             CREATE TABLE content_panes (id TEXT, node_id INTEGER, custom_title TEXT);\
             CREATE TABLE web_contents (id INTEGER, content_pane_id TEXT, url TEXT, title TEXT);\
             INSERT INTO spaces VALUES ('sp1', 'Dia Space', 'blue', 1.0);\
             INSERT INTO nodes VALUES (1, 'pinned_container', 'pc1', NULL, 'sp1', 0, NULL);\
             INSERT INTO nodes VALUES (2, 'group', 'g1', 1, 'sp1', 1, NULL);\
             INSERT INTO nodes VALUES (3, 'group', 'g2', 2, 'sp1', 2, NULL);\
             INSERT INTO nodes VALUES (2, 'group', 'g1-dup', 3, 'sp1', 3, NULL);\
             INSERT INTO nodes VALUES (4, 'tab', 't1', 2, 'sp1', 4, NULL);\
             INSERT INTO nodes VALUES (5, 'content_pane', 'cp1', 4, 'sp1', 5, NULL);\
             INSERT INTO tab_groups VALUES ('g1', 2, 'Loop A', '{\"emoji\":\"😀😀😀😀😀\"}', 'blue');\
             INSERT INTO tab_groups VALUES ('g2', 3, 'Loop B', NULL, 'red');\
             INSERT INTO content_panes VALUES ('cp1', 5, NULL);\
             INSERT INTO web_contents VALUES (1, 'cp1', 'https://dia-cycle.example/', 'Dia Cycle');",
        );
        let mut parent = 1i64;
        for depth in 0..80i64 {
            let id = 100 + depth;
            dia_sql.push_str(&format!(
                "INSERT INTO nodes VALUES ({id}, 'group', 'dg{depth}', {parent}, 'sp1', {depth}, NULL);\
                 INSERT INTO tab_groups VALUES ('dg{depth}', {id}, 'Deep {depth}', NULL, 'green');"
            ));
            parent = id;
        }
        dia_sql.push_str(&format!(
            "INSERT INTO nodes VALUES (500, 'tab', 'dt', {parent}, 'sp1', 1, NULL);\
             INSERT INTO nodes VALUES (501, 'content_pane', 'dcp', 500, 'sp1', 1, NULL);\
             INSERT INTO content_panes VALUES ('dcp', 501, NULL);\
             INSERT INTO web_contents VALUES (2, 'dcp', 'https://dia-deep.example/', 'Deep');"
        ));
        sqlite_fixtures::create_db(&dia_db_path, &dia_sql);
        let dia_snap = Snapshot::copying(&dia_db_path).expect("dia snap");
        let dia_parsed = dia_sidebar::read(&dia_snap, "Default").expect("dia read");
        drop(dia_snap);
        for space in &dia_parsed.spaces {
            check_pin_tree("dia.pinned", &space.pinned).expect("dia pin tree acyclic & bounded");
            check_pin_tree("dia.open_groups", &space.open_groups).expect("dia open groups bounded");
        }

        let ff_db_path = dir.path().join("places.sqlite");
        let mut ff_sql = String::from(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visit_count INTEGER, hidden INTEGER, last_visit_date INTEGER);\
             CREATE TABLE moz_bookmarks (id INTEGER, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, title TEXT, dateAdded INTEGER, guid TEXT);\
             INSERT INTO moz_places VALUES (1, 'https://ff-cycle.example/', 'Cycle', 3, 0, 9223372036854775807);\
             INSERT INTO moz_places VALUES (2, 'https://ff-normal.example/', 'Normal', 2, 0, 1700000000000000);\
             INSERT INTO moz_bookmarks VALUES (1, 2, NULL, 0, 0, '', 0, 'root________');\
             INSERT INTO moz_bookmarks VALUES (2, 2, NULL, 1, 0, 'Toolbar', 1700000000000000, 'toolbar_____');\
             INSERT INTO moz_bookmarks VALUES (10, 2, NULL, 2, 0, 'Cycle A', 9223372036854775807, 'cyc_a_______');\
             INSERT INTO moz_bookmarks VALUES (11, 2, NULL, 10, 0, 'Cycle B', 1700000000000000, 'cyc_b_______');\
             INSERT INTO moz_bookmarks VALUES (10, 2, NULL, 11, 0, 'Cycle A Dup', 1700000000000000, 'cyc_a_dup___');\
             INSERT INTO moz_bookmarks VALUES (12, 1, 1, 10, 1, 'Link', 1700000000000000, 'lnk1________');",
        );
        let mut ff_parent = 2i64;
        for depth in 0..80i64 {
            let id = 100 + depth;
            ff_sql.push_str(&format!(
                "INSERT INTO moz_bookmarks VALUES ({id}, 2, NULL, {ff_parent}, 0, 'FF Deep {depth}', 1700000000000000, 'ffd{depth:09}');"
            ));
            ff_parent = id;
        }
        ff_sql.push_str(&format!(
            "INSERT INTO moz_bookmarks VALUES (500, 1, 2, {ff_parent}, 0, 'Deep Leaf', 1700000000000000, 'ffleaf______');"
        ));
        sqlite_fixtures::create_db(&ff_db_path, &ff_sql);
        let ff_bm = firefox::bookmarks(&ff_db_path).expect("ff bookmarks");
        check_bookmark_tree("firefox.bookmarks", &ff_bm).expect("ff bookmarks acyclic & bounded");
        let ff_hist = firefox::history(&ff_db_path).expect("ff history");
        check_history_entries("firefox.history", &ff_hist).expect("ff history timestamps bounded");

        let safari_plist = dir.path().join("Bookmarks.plist");
        std::fs::write(&safari_plist, build_deep_safari_bookmarks_plist(75)).expect("safari plist");
        let safari_bm = safari::bookmarks(&safari_plist).expect("safari bookmarks");
        check_bookmark_tree("safari.bookmarks", &safari_bm).expect("safari bookmarks bounded");
        let shallow_inf = find_bookmark_by_url(&safari_bm, "https://safari-reading-list.example/")
            .expect("shallow safari reading list entry with infinite DateAdded survives");
        assert_eq!(
            shallow_inf.date_added, None,
            "infinite Safari Reading List DateAdded must be dropped"
        );
        let shallow_huge =
            find_bookmark_by_url(&safari_bm, "https://safari-reading-list-huge.example/")
                .expect("shallow safari reading list entry with out-of-range DateAdded survives");
        assert_eq!(
            shallow_huge.date_added, None,
            "out-of-range Safari Reading List DateAdded must be dropped"
        );

        let safari_hist_path = dir.path().join("History.db");
        sqlite_fixtures::create_db(
            &safari_hist_path,
            "CREATE TABLE history_items (id INTEGER PRIMARY KEY, url TEXT, visit_count INTEGER);\
             CREATE TABLE history_visits (id INTEGER PRIMARY KEY, history_item INTEGER, title TEXT, visit_time INTEGER);\
             INSERT INTO history_items VALUES (1, 'https://safari-huge.example/', 5);\
             INSERT INTO history_visits VALUES (1, 1, 'Huge', 9223372036854775807);\
             INSERT INTO history_items VALUES (2, 'https://safari-ok.example/', 2);\
             INSERT INTO history_visits VALUES (2, 2, 'OK', 700000000);",
        );
        let safari_hist = safari::history(&safari_hist_path).expect("safari history");
        check_history_entries("safari.history", &safari_hist)
            .expect("safari history timestamps bounded");

        let safari_export_hist = safari::export_history(&[
            json!({ "url": "https://exp-huge.example/", "title": "Huge", "time_usec": i64::MAX, "visit_count": 2 }),
            json!({ "url": "https://exp-ok.example/", "title": "OK", "time_usec": 1_700_000_000_000_000i64, "visit_count": 1 }),
        ]);
        check_history_entries("safari.export_history", &safari_export_hist)
            .expect("safari export timestamps bounded");
    });

    let staging_after: HashSet<PathBuf> = staging_dirs_for_prefix(&staging_root, "ardia-import-")
        .into_iter()
        .collect();
    check_no_leaked_staging_dirs("sqlite-importers", &staging_before, &staging_after)
        .expect("no staging dirs leaked");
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
    let read = super::sqlite::with_staging_root(staging_dir.path(), || {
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
