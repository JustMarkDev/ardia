use super::*;

fn check_history_entries(label: &str, entries: &[HistoryEntry]) -> Result<(), String> {
    for (idx, entry) in entries.iter().enumerate() {
        check_timestamp(&format!("{label}[{idx}]"), entry.last_visit_ms)?;
    }
    Ok(())
}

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

#[test]
fn adversarial_sqlite_and_plist_importers_cover_all_five_browsers_without_leaks() {
    use crate::import_readers::{chromium_history, dia_sidebar, safari, sqlite, sqlite::Snapshot};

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
