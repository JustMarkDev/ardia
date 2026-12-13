use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ardia_mobile_store::Store;
use ardia_mobile_store::legacy::ImportOutcome;
use base64::Engine as _;
use rusqlite::{Connection, params};

struct Peak;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static HIGHEST: AtomicUsize = AtomicUsize::new(0);

#[expect(
    unsafe_code,
    reason = "a counting allocator measures the import's peak heap"
)]
unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            HIGHEST.fetch_max(live, Ordering::Relaxed);
        }
        block
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) };
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: Peak = Peak;

const TABS: usize = 48;
const STATE_BYTES: usize = 1536 * 1024;
const VISITS: i64 = 30_000;
const MEGABYTE: usize = 1024 * 1024;

fn heavy_expo_db(path: &Path) {
    let mut conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "CREATE TABLE tabs (id TEXT PRIMARY KEY, url TEXT, title TEXT, created INTEGER, lastActive INTEGER,
           archivedAt INTEGER, position REAL, profileSyncId TEXT, faviconUrl TEXT, themeColorHex TEXT,
           snapshotFileName TEXT, origin TEXT, receivedKey TEXT, receivedFromDevice TEXT, pinnedKey TEXT);
         CREATE TABLE tab_state (id TEXT PRIMARY KEY, data TEXT);
         CREATE TABLE visits (id INTEGER PRIMARY KEY, url TEXT, title TEXT, visitedAt INTEGER, profileSyncId TEXT, transition TEXT);
         CREATE TABLE preferences (key TEXT PRIMARY KEY, value TEXT);
         INSERT INTO preferences VALUES ('browsing.swipeNavigation', 'edges');
         PRAGMA user_version = 2;",
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    for n in 0..TABS {
        let id = format!("T{n:04}");
        tx.execute(
            "INSERT INTO tabs VALUES (?1, ?2, 'Tab', 1, 2, NULL, ?3, NULL, NULL, NULL, NULL, 'typed', NULL, NULL, NULL)",
            params![id, format!("https://tab{n}.example/"), n as f64],
        )
        .unwrap();
        let state =
            base64::engine::general_purpose::STANDARD.encode(vec![n as u8 | 1; STATE_BYTES]);
        tx.execute("INSERT INTO tab_state VALUES (?1, ?2)", params![id, state])
            .unwrap();
    }
    for n in 0..VISITS {
        tx.execute(
            "INSERT INTO visits VALUES (?1, ?2, 'Visit', ?3, NULL, 'link')",
            params![
                n + 1,
                format!("https://visit{}.example/page", n % 5000),
                1_000 + n
            ],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

#[test]
fn a_heavy_expo_profile_imports_in_bounded_memory() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let source = legacy.path().join("browser.db");
    heavy_expo_db(&source);
    let store = Store::open(dir.path(), true, Arc::new(|_| {})).unwrap();
    HIGHEST.store(LIVE.load(Ordering::Relaxed), Ordering::Relaxed);
    let before = LIVE.load(Ordering::Relaxed);
    let outcome = store.import_legacy(&source, 100).unwrap();
    let peak = HIGHEST.load(Ordering::Relaxed).saturating_sub(before);
    let ImportOutcome::Imported(report) = outcome else {
        panic!("expected an import, got {outcome:?}");
    };
    assert_eq!(report.tabs, u32::try_from(TABS).unwrap());
    assert_eq!(report.states, u32::try_from(TABS).unwrap());
    assert_eq!(i64::from(report.visits), VISITS);
    assert_eq!(report.settings, 1);
    assert!(
        peak < 40 * MEGABYTE,
        "the import held {} MiB at once for {} MiB of tab state",
        peak / MEGABYTE,
        TABS * STATE_BYTES / MEGABYTE
    );
    assert_eq!(
        store.load_tab_state("T0007").unwrap().map(|s| s.len()),
        Some(STATE_BYTES)
    );
}
