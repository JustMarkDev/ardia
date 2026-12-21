mod common;

use ardia_state::actions::{Action, Topics};
use ardia_state::bookmarks::BookmarkTree;
use ardia_state::downloads::{Download, DownloadList};
use ardia_state::history::{History, HistoryEntry};
use ardia_state::ids::{IdGen, ProfileId};
use ardia_state::model::Millis;
use ardia_state::persistence::DataDir;
use ardia_state::persistence::documents;
use ardia_state::persistence::session::LoadOptions;
use ardia_state::state::BrowserState;
use ardia_state::store::{BrowserStore, Interest};
use ardia_state::windows::WindowKind;
use common::World;
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

fn count_allocation() {
    let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_allocation();
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn allocations() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

const START: f64 = common::T0 as f64;
const NOW: Millis = 1_795_656_501_578;
const TOTAL: f64 = 600_000_000.0;
const MB: f64 = 1_048_576.0;

fn saved_row(i: usize) -> Download {
    serde_json::from_value(json!({
        "id": format!("row-{i}"),
        "url": format!("https://cdn{}.example.com/releases/{i}/package-{i}.zip", i % 37),
        "filename": format!("package-{i}.zip"),
        "path": format!("/Users/me/Downloads/package-{i}.zip"),
        "state": if i % 9 == 4 { "cancelled" } else { "finished" },
        "paused": false,
        "received": MB * (i % 50 + 1) as f64,
        "total": MB * (i % 50 + 1) as f64,
        "speed": 0,
        "mimeType": "application/zip",
        "profile": "",
        "startTime": START - i as f64 * 60_000.0,
        "sha256": format!("{i:064x}"),
        "error": null,
    }))
    .unwrap()
}

fn live(received: f64, speed: f64) -> Download {
    serde_json::from_value(json!({
        "id": "live",
        "url": "https://cdn.example.com/releases/big/installer.dmg",
        "filename": "installer.dmg",
        "path": "/Users/me/Downloads/installer.dmg",
        "state": "downloading",
        "paused": false,
        "received": received,
        "total": TOTAL,
        "speed": speed,
        "mimeType": "application/x-apple-diskimage",
        "profile": "",
        "startTime": START + 1_000.0,
    }))
    .unwrap()
}

fn tick(i: usize) -> Action {
    Action::UpsertDownload {
        download: Box::new(live(MB * (i + 1) as f64, MB + i as f64)),
    }
}

fn finish() -> Action {
    let mut done = live(TOTAL, 0.0);
    done.state = ardia_state::downloads::DownloadState::Finished;
    Action::UpsertDownload {
        download: Box::new(done),
    }
}

fn history(n: usize) -> History {
    History::from_entries((0..n).map(|i| {
        let last = NOW - (i as i64) * 60_000;
        HistoryEntry {
            url: format!("https://site-{}.example.org/path/{i}/index.html", i % 5_000),
            title: format!("Article Alpha Beta Gamma {i}"),
            favicon: None,
            visits: (i % 40) as u32 + 1,
            last_visit: last,
            visit_times: (0..10).map(|k| last - k * 3_600_000).collect(),
        }
    }))
}

fn bookmarks(engine: &str, n: usize) -> BookmarkTree {
    let mut tree = BookmarkTree::new(engine, NOW);
    let ids = IdGen::with_launch("bench-bm");
    let bar = tree.bar();
    for i in 0..n {
        tree.add_url(
            &ids,
            &bar,
            None,
            &format!("Bookmark {i}"),
            &format!("https://bm-{i}.example.com/item/{i}"),
            NOW - i as i64,
        )
        .unwrap();
    }
    tree
}

struct Scale {
    name: &'static str,
    profiles: usize,
    tabs_per_profile: usize,
    history: usize,
    bookmarks: usize,
    downloads: usize,
}

const REALISTIC: Scale = Scale {
    name: "realistic",
    profiles: 3,
    tabs_per_profile: 400,
    history: 5_000,
    bookmarks: 1_000,
    downloads: 1_000,
};

const STRESS: Scale = Scale {
    name: "stress",
    profiles: 4,
    tabs_per_profile: 500,
    history: 100_000,
    bookmarks: 5_000,
    downloads: 5_000,
};

fn world(scale: &Scale) -> World {
    let mut w = World::new();
    let mut profiles = vec![w.default_profile()];
    for p in 1..scale.profiles {
        profiles.push(w.create_profile(&format!("Profile {p}")));
    }
    for (p, profile) in profiles.iter().enumerate() {
        let window = w
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: Some(format!("https://p{p}.example.com/0")),
                frame: None,
            })
            .window
            .unwrap();
        for t in 1..scale.tabs_per_profile {
            w.open_tab(&window, &format!("https://p{p}-site{t}.example.com/page"));
        }
    }
    w
}

fn with_downloads(state: &mut BrowserState, n: usize) {
    state.downloads = Arc::new(DownloadList::from_saved((0..n).map(saved_row).collect()));
}

fn store_at(dir: &std::path::Path, scale: &Scale) -> BrowserStore {
    let mut w = world(scale);
    with_downloads(&mut w.state, scale.downloads);
    let (store, _) = BrowserStore::open(DataDir::new(dir), LoadOptions::default()).unwrap();
    store.replace(w.state);
    let state = store.snapshot();
    let profile: ProfileId = state.profile_order[0].clone();
    let engine = state.engine_profile(&profile);
    store.replace_history_if_current(&profile, &engine, None, Arc::new(history(scale.history)));
    store.replace_bookmarks_if_current(
        &engine,
        state.bookmarks.get(&engine),
        Arc::new(bookmarks(&engine, scale.bookmarks)),
    );
    store.dispatch(tick(0)).unwrap();
    assert!(store.flush(Duration::from_secs(30)));
    store
}

fn median_and_spread(mut spent: Vec<f64>) -> (f64, f64, f64) {
    spent.sort_by(f64::total_cmp);
    let at = |q: f64| spent[((spent.len() - 1) as f64 * q).round() as usize];
    (at(0.5), at(0.1), at(0.9))
}

fn report(name: &str, spent: Vec<f64>) {
    let (median, p10, p90) = median_and_spread(spent);
    println!("BENCH {name}_us median={median:.3} p10={p10:.3} p90={p90:.3}");
}

fn reduce_ticks(state: &BrowserState, runs: usize) -> (Vec<f64>, u64) {
    let ids = IdGen::with_launch("bench");
    let (mut current, _) = state.reduce(tick(0), NOW, &ids).unwrap();
    let mut spent = Vec::with_capacity(runs);
    let mut allocated = 0;
    for i in 1..=runs {
        let before = allocations();
        let began = Instant::now();
        let (next, out) = current.reduce(tick(i), NOW + i as i64, &ids).unwrap();
        current = black_box(next);
        drop(black_box(out));
        spent.push(began.elapsed().as_secs_f64() * 1e6);
        allocated += allocations() - before;
    }
    (spent, allocated / runs as u64)
}

fn dispatch_ticks(store: &BrowserStore, runs: usize) -> (Vec<f64>, u64) {
    let seen = Arc::new(AtomicU64::new(0));
    let heard = Arc::clone(&seen);
    let _listener = store.subscribe(Interest::Topics(Topics::DOWNLOADS), move |update| {
        let shown = update.state.downloads.get("live").map(|d| d.received);
        heard.fetch_add(shown.map_or(0, |r| r as u64 & 1) + 1, Ordering::Relaxed);
    });
    store.hold_saves();
    let mut spent = Vec::with_capacity(runs);
    let mut allocated = 0;
    for i in 1..=runs {
        let before = allocations();
        let began = Instant::now();
        store.dispatch(tick(i)).unwrap();
        spent.push(began.elapsed().as_secs_f64() * 1e6);
        allocated += allocations() - before;
    }
    store.release_saves();
    assert!(seen.load(Ordering::Relaxed) >= runs as u64);
    (spent, allocated / runs as u64)
}

#[test]
fn bench_download_progress_timing() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    for scale in [&REALISTIC, &STRESS] {
        let base = world(scale);
        for rows in [100, 1_000, 5_000] {
            if scale.name == "stress" && rows != scale.downloads {
                continue;
            }
            let mut state = base.state.clone();
            with_downloads(&mut state, rows);
            let (spent, allocated) = reduce_ticks(&state, 300);
            report(&format!("reduce_tick_{}_rows{rows}", scale.name), spent);
            println!(
                "BENCH reduce_tick_{}_rows{rows}_allocs value={allocated}",
                scale.name
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let store = store_at(dir.path(), scale);
        let (spent, allocated) = dispatch_ticks(&store, 300);
        report(&format!("dispatch_tick_{}", scale.name), spent);
        println!(
            "BENCH dispatch_tick_{}_allocs value={allocated}",
            scale.name
        );
        let list = store.snapshot().downloads.clone();
        let saving = tempfile::tempdir().unwrap();
        let target = DataDir::new(saving.path());
        let mut spent = Vec::new();
        let mut bytes = 0;
        let mut allocated = 0;
        for _ in 0..15 {
            let before = allocations();
            let began = Instant::now();
            bytes = documents::save_downloads(&target, &list).unwrap().unwrap();
            spent.push(began.elapsed().as_secs_f64() * 1e6);
            allocated = allocations() - before;
        }
        report(&format!("save_downloads_{}", scale.name), spent);
        println!("BENCH save_downloads_{}_bytes value={bytes}", scale.name);
        println!(
            "BENCH save_downloads_{}_allocs value={allocated}",
            scale.name
        );
    }
}

fn progress_writes(rows: usize, ticks: usize) -> (u64, u64, u64) {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
    let mut state = (*store.snapshot()).clone();
    with_downloads(&mut state, rows);
    store.replace(state);
    assert!(store.flush(Duration::from_secs(10)));
    let seen = Arc::new(AtomicU64::new(0));
    let heard = Arc::clone(&seen);
    let _listener = store.subscribe(Interest::Topics(Topics::DOWNLOADS), move |_| {
        heard.fetch_add(1, Ordering::Relaxed);
    });
    let base = store.download_history_writes();
    for i in 0..ticks {
        store.dispatch(tick(i)).unwrap();
        assert!(store.flush(Duration::from_secs(10)));
    }
    store.dispatch(finish()).unwrap();
    assert!(store.flush(Duration::from_secs(10)));
    let done = store.download_history_writes();
    (
        done.writes - base.writes,
        done.bytes - base.bytes,
        seen.load(Ordering::Relaxed),
    )
}

#[test]
fn bench_download_progress_counts() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    let (writes, bytes, updates) = progress_writes(1_000, 600);
    println!("BENCH progress_writes_rows1000_ticks600 value={writes}");
    println!("BENCH progress_bytes_rows1000_ticks600 value={bytes}");
    println!("BENCH progress_updates_rows1000_ticks600 value={updates}");
}

#[test]
fn bench_download_progress_wall_clock() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let store = store_at(dir.path(), &REALISTIC);
    let base = store.download_history_writes();
    let began = Instant::now();
    let mut i = 1;
    while began.elapsed() < Duration::from_secs(5) {
        store.dispatch(tick(i)).unwrap();
        i += 1;
        std::thread::sleep(Duration::from_millis(100));
    }
    store.dispatch(finish()).unwrap();
    assert!(store.flush(Duration::from_secs(10)));
    let done = store.download_history_writes();
    println!(
        "BENCH wall_clock_writes_5s value={} bytes={} ticks={i}",
        done.writes - base.writes,
        done.bytes - base.bytes
    );
}

fn fresh_store(dir: &std::path::Path, rows: usize) -> BrowserStore {
    let (store, _) = BrowserStore::open(DataDir::new(dir), LoadOptions::default()).unwrap();
    let mut state = (*store.snapshot()).clone();
    with_downloads(&mut state, rows);
    store.replace(state);
    assert!(store.flush(Duration::from_secs(10)));
    store
}

fn reopened_live(dir: &std::path::Path) -> Download {
    let (store, _) = BrowserStore::open(DataDir::new(dir), LoadOptions::default()).unwrap();
    let state = store.snapshot();
    let url = live(0.0, 0.0).url;
    state
        .downloads
        .items()
        .iter()
        .find(|d| d.url == url)
        .cloned()
        .expect("the live row was saved")
}

#[test]
fn a_download_progress_tick_does_not_rewrite_download_history() {
    let dir = tempfile::tempdir().unwrap();
    let store = fresh_store(dir.path(), 200);
    let base = store.download_history_writes();
    let seen = Arc::new(AtomicU64::new(0));
    let heard = Arc::clone(&seen);
    let listener = store.subscribe(Interest::Topics(Topics::DOWNLOADS), move |_| {
        heard.fetch_add(1, Ordering::Relaxed);
    });
    for i in 0..300 {
        store.dispatch(tick(i)).unwrap();
        assert!(store.flush(Duration::from_secs(10)));
    }
    store.dispatch(finish()).unwrap();
    assert!(store.flush(Duration::from_secs(10)));
    drop(listener);
    let done = store.download_history_writes();
    assert_eq!(
        done.writes - base.writes,
        2,
        "only the start and the finish rewrite the file"
    );
    let size = std::fs::metadata(dir.path().join("downloads.json"))
        .unwrap()
        .len();
    let bytes = done.bytes - base.bytes;
    assert!(
        bytes <= 2 * size + 512,
        "{bytes} bytes for a {size} byte file"
    );
    assert_eq!(
        seen.load(Ordering::Relaxed),
        301,
        "every tick still redraws the downloads UI"
    );
    drop(store);
    let saved = reopened_live(dir.path());
    assert_eq!(saved.state, ardia_state::downloads::DownloadState::Finished);
    assert_eq!(saved.received, TOTAL);
}

#[test]
fn a_shutdown_saves_the_latest_download_progress() {
    for close in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let store = fresh_store(dir.path(), 20);
        store.dispatch(tick(0)).unwrap();
        assert!(store.flush(Duration::from_secs(10)));
        let started = store.download_history_writes();
        for i in 1..=25 {
            store.dispatch(tick(i)).unwrap();
            assert!(store.flush(Duration::from_secs(10)));
        }
        assert_eq!(store.download_history_writes(), started);
        if close {
            let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(10));
            assert!(settled.finished && settled.succeeded);
            assert_eq!(store.download_history_writes().writes, started.writes + 1);
        }
        drop(store);
        let saved = reopened_live(dir.path());
        assert_eq!(saved.state, ardia_state::downloads::DownloadState::Failed);
        assert_eq!(saved.received, MB * 26.0, "closed: {close}");
    }
}

#[test]
fn a_quit_flush_saves_the_latest_download_progress_before_the_store_closes() {
    let dir = tempfile::tempdir().unwrap();
    let store = fresh_store(dir.path(), 20);
    store.dispatch(tick(0)).unwrap();
    assert!(store.flush(Duration::from_secs(10)));
    let started = store.download_history_writes();
    for i in 1..=25 {
        store.dispatch(tick(i)).unwrap();
    }
    assert!(store.flush(Duration::from_secs(10)));
    assert_eq!(store.download_history_writes(), started);
    assert!(store.flush_before_quit(Duration::from_secs(10)));
    assert_eq!(store.download_history_writes().writes, started.writes + 1);
    assert!(store.flush_before_quit(Duration::from_secs(10)));
    assert_eq!(store.download_history_writes().writes, started.writes + 1);
    let on_disk = std::fs::read_to_string(dir.path().join("downloads.json")).unwrap();
    assert!(
        on_disk.contains(&format!("{}", MB * 26.0)),
        "the quit flush wrote the last tick before the store closed"
    );
    drop(store);
    let saved = reopened_live(dir.path());
    assert_eq!(saved.received, MB * 26.0);
}

#[test]
fn a_shutdown_without_unsaved_progress_leaves_download_history_alone() {
    let dir = tempfile::tempdir().unwrap();
    let store = fresh_store(dir.path(), 20);
    store.dispatch(tick(0)).unwrap();
    store.dispatch(finish()).unwrap();
    assert!(store.flush(Duration::from_secs(10)));
    let saved = store.download_history_writes();
    let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(10));
    assert!(settled.finished && settled.succeeded);
    assert_eq!(store.download_history_writes(), saved);
}

#[test]
fn a_close_while_saves_are_held_reports_held_back_progress_as_unsaved() {
    let dir = tempfile::tempdir().unwrap();
    let store = fresh_store(dir.path(), 20);
    store.dispatch(tick(0)).unwrap();
    assert!(store.flush(Duration::from_secs(10)));
    let started = store.download_history_writes();
    store.hold_saves();
    store.dispatch(tick(1)).unwrap();
    let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(10));
    assert!(settled.finished);
    assert!(!settled.succeeded, "the held-back tick was never written");
    assert!(store.has_unsaved_changes());
    assert_eq!(store.download_history_writes(), started);
}

#[test]
fn a_row_whose_extra_repeats_a_field_writes_that_field_once() {
    let mut row = saved_row(1);
    row.state = ardia_state::downloads::DownloadState::Failed;
    row.failure_reason = Some(ardia_state::downloads::DownloadFailureReason::DiskFull);
    row.extra.insert("failureReason".into(), json!("raw error"));
    row.extra
        .insert("url".into(), json!("https://extra.example/kept"));
    let mut list = DownloadList::default();
    list.upsert(row);
    let dir = tempfile::tempdir().unwrap();
    documents::save_downloads(&DataDir::new(dir.path()), &list)
        .unwrap()
        .unwrap();
    let written = std::fs::read_to_string(dir.path().join(documents::DOWNLOADS)).unwrap();
    assert_eq!(written.matches("\"url\"").count(), 1, "{written}");
    assert_eq!(written.matches("\"failureReason\"").count(), 1);
    assert!(written.contains("\"diskFull\""));
    assert!(!written.contains("raw error"));
    assert!(written.contains("https://extra.example/kept"), "{written}");
    let old_writer = serde_json::to_string(&ardia_state::persistence::versioned(
        json!({ "downloads": list.saved(), "engineListed": list.engine_listed() }),
        "version",
        documents::DOWNLOADS_VERSION,
    ))
    .unwrap();
    assert_eq!(written, old_writer);
}

fn persists(state: &BrowserState, download: Download) -> (bool, bool) {
    let ids = IdGen::with_launch("persists");
    let (_, out) = state
        .reduce(
            Action::UpsertDownload {
                download: Box::new(download),
            },
            NOW,
            &ids,
        )
        .unwrap();
    (
        out.changes.topics.contains(Topics::DOWNLOADS),
        out.changes.persists_downloads(),
    )
}

fn live_state() -> BrowserState {
    let mut w = World::new();
    with_downloads(&mut w.state, 3);
    w.act(tick(0));
    w.state
}

type Edit = Box<dyn Fn(&mut Download)>;

#[test]
fn only_a_progress_tick_skips_saving_download_history() {
    use ardia_state::downloads::{DownloadFailureReason, DownloadState};
    let state = live_state();
    let shown = || Download::clone(state.downloads.get("live").unwrap());
    let mut progress = shown();
    progress.received += MB;
    progress.speed += 1.0;
    assert_eq!(persists(&state, progress), (true, false));
    let mut new_row = live(0.0, 0.0);
    new_row.id = ardia_state::DownloadId::new("another");
    let transitions: Vec<(&str, Edit)> = vec![
        ("new row", Box::new(move |d| *d = new_row.clone())),
        ("paused", Box::new(|d| d.paused = true)),
        (
            "failure reason",
            Box::new(|d| d.failure_reason = Some(DownloadFailureReason::DiskFull)),
        ),
        ("dangerous", Box::new(|d| d.dangerous = Some(true))),
        (
            "path",
            Box::new(|d| d.path = "/Users/me/Downloads/b.dmg".into()),
        ),
        ("filename", Box::new(|d| d.filename = "b.dmg".into())),
        (
            "url",
            Box::new(|d| d.url = "https://b.example/b.dmg".into()),
        ),
        ("total", Box::new(|d| d.total = TOTAL * 2.0)),
        ("start time", Box::new(|d| d.start_time = Some(START + 5.0))),
        ("mime type", Box::new(|d| d.mime_type = "text/plain".into())),
        (
            "profile",
            Box::new(|d| d.profile = Some("Profile 2".into())),
        ),
        (
            "off the record",
            Box::new(|d| d.off_the_record = Some(false)),
        ),
        ("staging", Box::new(|d| d.staging = Some("stage".into()))),
        (
            "extra",
            Box::new(|d| {
                d.extra.insert("sha256".into(), json!("ab"));
            }),
        ),
        ("finished", Box::new(|d| d.state = DownloadState::Finished)),
        ("failed", Box::new(|d| d.state = DownloadState::Failed)),
        (
            "cancelled",
            Box::new(|d| d.state = DownloadState::Cancelled),
        ),
        (
            "finished with progress",
            Box::new(|d| {
                d.state = DownloadState::Finished;
                d.received = TOTAL;
            }),
        ),
    ];
    for (name, edit) in transitions {
        let mut changed = shown();
        edit(&mut changed);
        assert_eq!(persists(&state, changed), (true, true), "{name}");
    }
    let mut w = World::from_state(state.clone());
    let mut done = shown();
    done.state = DownloadState::Finished;
    w.act(Action::UpsertDownload {
        download: Box::new(done),
    });
    let mut again = Download::clone(w.state.downloads.get("live").unwrap());
    again.received += 1.0;
    assert_eq!(persists(&w.state, again), (true, true), "a finished row");
}

#[test]
fn an_identical_download_upsert_changes_nothing() {
    let store = BrowserStore::in_memory(live_state(), IdGen::with_launch("same"));
    let seen = Arc::new(AtomicU64::new(0));
    let heard = Arc::clone(&seen);
    let _listener = store.subscribe(Interest::Topics(Topics::ALL), move |_| {
        heard.fetch_add(1, Ordering::Relaxed);
    });
    let before = store.snapshot();
    let same = Download::clone(before.downloads.get("live").unwrap());
    let out = store
        .dispatch(Action::UpsertDownload {
            download: Box::new(same),
        })
        .unwrap();
    assert!(out.changes.is_empty());
    assert!(Arc::ptr_eq(&before, &store.snapshot()));
    assert_eq!(seen.load(Ordering::Relaxed), 0);
    store.dispatch(tick(7)).unwrap();
    assert_eq!(seen.load(Ordering::Relaxed), 1);
    assert_eq!(before.downloads.get("live").unwrap().received, MB);
    assert_eq!(
        store.snapshot().downloads.get("live").unwrap().received,
        MB * 8.0
    );
}

#[test]
fn a_batch_saves_download_history_when_any_part_needs_it() {
    let upsert_other = || {
        let mut row = saved_row(99);
        row.id = ardia_state::DownloadId::new("other");
        Action::UpsertDownload {
            download: Box::new(row),
        }
    };
    let remove = || Action::RemoveDownload {
        id: "saved-0".into(),
    };
    let clear = || Action::ClearDownloads { window: None };
    let cases: Vec<(Vec<Action>, bool)> = vec![
        (vec![tick(1), tick(2)], false),
        (vec![tick(1), upsert_other()], true),
        (vec![upsert_other(), tick(1)], true),
        (vec![tick(1), remove()], true),
        (vec![remove(), tick(1)], true),
        (vec![tick(1), clear()], true),
        (vec![clear(), tick(1)], true),
        (vec![tick(1), finish()], true),
    ];
    for (actions, persisted) in cases {
        let shown = format!("{actions:?}");
        let store = BrowserStore::in_memory(live_state(), IdGen::with_launch("batch"));
        let changes = store.dispatch_batch(actions).unwrap().changes;
        assert!(changes.topics.contains(Topics::DOWNLOADS), "{shown}");
        assert_eq!(changes.persists_downloads(), persisted, "{shown}");
    }
}

#[test]
fn merged_changes_save_download_history_when_either_side_does() {
    use ardia_state::ChangeSet;
    use ardia_state::actions::DownloadChange;
    let progress = ChangeSet {
        topics: Topics::DOWNLOADS,
        download_change: DownloadChange::ProgressOnly,
        ..ChangeSet::default()
    };
    let saved = ChangeSet {
        topics: Topics::DOWNLOADS,
        ..ChangeSet::default()
    };
    let tabs = ChangeSet {
        topics: Topics::TABS,
        ..ChangeSet::default()
    };
    let none = ChangeSet::default();
    for (first, second, persisted) in [
        (&progress, &progress, false),
        (&progress, &saved, true),
        (&saved, &progress, true),
        (&progress, &tabs, false),
        (&tabs, &progress, false),
        (&saved, &tabs, true),
        (&tabs, &saved, true),
        (&none, &progress, false),
        (&progress, &none, false),
    ] {
        let mut merged = first.clone();
        merged.merge(second);
        assert!(merged.topics.contains(Topics::DOWNLOADS));
        assert_eq!(merged.persists_downloads(), persisted);
    }
}

#[test]
fn a_progress_tick_allocates_the_same_at_any_download_count() {
    let world = World::new();
    let per_tick = |rows: usize| {
        let mut state = world.state.clone();
        with_downloads(&mut state, rows);
        reduce_ticks(&state, 20).1
    };
    let small = per_tick(10);
    let large = per_tick(2_000);
    assert!(
        large <= small + 4,
        "{large} allocations per tick at 2,000 rows against {small} at 10"
    );
    assert!(small <= 120, "{small} allocations per tick");
}

mod differential {
    use super::*;
    use ardia_state::downloads::DownloadState;
    use proptest::prelude::*;
    use std::collections::HashSet;

    #[derive(Default)]
    struct Reference {
        items: Vec<Download>,
        ended: HashSet<String>,
        removed: HashSet<String>,
    }

    fn start(d: &Download) -> Option<f64> {
        d.start_time.filter(|t| t.is_finite())
    }

    impl Reference {
        fn upsert(&mut self, download: Download) {
            if let Some(index) = self.items.iter().position(|d| d.id == download.id) {
                if start(&self.items[index]) == start(&download) {
                    self.items[index] = download;
                    return;
                }
                self.items.remove(index);
            }
            let at = match start(&download) {
                Some(s) => self
                    .items
                    .iter()
                    .rposition(|d| start(d).is_some_and(|other| other > s))
                    .map_or(0, |last| last + 1),
                None => 0,
            };
            self.items.insert(at, download);
        }

        fn drop_where(&mut self, gone: impl Fn(&Download) -> bool) -> usize {
            let before = self.items.len();
            let (ended, removed) = (&mut self.ended, &mut self.removed);
            self.items.retain(|d| {
                if !gone(d) {
                    return true;
                }
                removed.insert(d.id.to_string());
                if d.is_private() {
                    ended.insert(d.id.to_string());
                }
                false
            });
            before - self.items.len()
        }

        fn forget(&mut self, gone: impl Fn(&Download) -> bool) -> Vec<Download> {
            let (forgotten, kept): (Vec<Download>, Vec<Download>) =
                std::mem::take(&mut self.items).into_iter().partition(gone);
            self.items = kept;
            self.ended
                .extend(forgotten.iter().map(|d| d.id.to_string()));
            forgotten
        }
    }

    #[derive(Clone, Debug)]
    enum Op {
        Upsert(u8, u8, u8, bool, u8, bool),
        Progress(u8),
        Repeat(u8),
        Remove(u8),
        Clear,
        Forget(u8),
        End(u8),
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            3 => (0u8..4, 0u8..4, 0u8..3, any::<bool>(), 0u8..3, any::<bool>())
                .prop_map(|(id, state, total, paused, start, private)| {
                    Op::Upsert(id, state, total, paused, start, private)
                }),
            4 => (0u8..4).prop_map(Op::Progress),
            1 => (0u8..4).prop_map(Op::Repeat),
            1 => (0u8..4).prop_map(Op::Remove),
            1 => Just(Op::Clear),
            1 => (0u8..4).prop_map(Op::Forget),
            1 => (0u8..4).prop_map(Op::End),
        ]
    }

    fn row(id: u8, state: u8, total: u8, paused: bool, start: u8, private: bool) -> Download {
        let mut d = live(0.0, 0.0);
        d.id = ardia_state::DownloadId::new(format!("d{id}"));
        d.url = format!("https://dl.example/{id}");
        d.state = [
            DownloadState::Downloading,
            DownloadState::Finished,
            DownloadState::Failed,
            DownloadState::Cancelled,
        ][state as usize];
        d.total = 1_000.0 * f64::from(total);
        d.paused = paused;
        d.start_time = [None, Some(START), Some(START + 9.0)][start as usize];
        d.off_the_record = private.then_some(true);
        d
    }

    fn next_row(shown: Option<&Download>, op: &Op) -> Option<Download> {
        match op {
            Op::Upsert(id, state, total, paused, start, private) => {
                Some(row(*id, *state, *total, *paused, *start, *private))
            }
            Op::Progress(_) => shown.map(|d| {
                let mut d = d.clone();
                d.received += 100.0;
                d.speed += 1.0;
                d
            }),
            Op::Repeat(_) => shown.cloned(),
            _ => None,
        }
    }

    fn id_of(op: &Op) -> Option<String> {
        match op {
            Op::Upsert(id, ..)
            | Op::Progress(id)
            | Op::Repeat(id)
            | Op::Remove(id)
            | Op::Forget(id)
            | Op::End(id) => Some(format!("d{id}")),
            Op::Clear => None,
        }
    }

    fn rows(list: &DownloadList) -> Vec<Download> {
        list.items().iter().cloned().collect()
    }

    fn disk_rows(dir: &std::path::Path) -> Vec<serde_json::Value> {
        match std::fs::read(dir.join("downloads.json")) {
            Ok(bytes) => {
                let doc: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                doc["downloads"].as_array().cloned().unwrap_or_default()
            }
            Err(_) => Vec::new(),
        }
    }

    fn without_progress(mut value: serde_json::Value) -> serde_json::Value {
        let fields = value.as_object_mut().unwrap();
        fields.remove("received");
        fields.remove("speed");
        value
    }

    fn shown_rows(
        list: &DownloadList,
        rows: Vec<serde_json::Value>,
        mask_active: bool,
    ) -> Vec<serde_json::Value> {
        let active: Vec<bool> = list
            .items()
            .iter()
            .filter(|d| !d.is_private())
            .map(|d| d.is_active())
            .collect();
        rows.into_iter()
            .enumerate()
            .map(|(i, value)| {
                if mask_active && active.get(i).copied().unwrap_or(false) {
                    without_progress(value)
                } else {
                    value
                }
            })
            .collect()
    }

    fn memory_rows(list: &DownloadList) -> Vec<serde_json::Value> {
        list.saved()
            .iter()
            .map(|d| serde_json::to_value(d).unwrap())
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 200, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn shared_rows_match_the_owned_row_list(ops in proptest::collection::vec(op(), 1..40)) {
            let mut list = DownloadList::default();
            let mut reference = Reference::default();
            for op in &ops {
                let snapshot = list.clone();
                let before = rows(&list);
                let id = id_of(op);
                let shown = id.as_deref().and_then(|id| list.get(id)).cloned();
                match (op, id) {
                    (Op::Remove(_), Some(id)) => {
                        let gone = list.remove(&id);
                        prop_assert_eq!(gone, reference.drop_where(|d| d.id == id.as_str()) > 0);
                    }
                    (Op::Clear, _) => {
                        prop_assert_eq!(
                            list.clear_inactive(),
                            reference.drop_where(|d| !d.is_active())
                        );
                    }
                    (Op::Forget(_), Some(id)) => {
                        prop_assert_eq!(
                            list.forget_ended(|d| d.id == id.as_str()),
                            reference.forget(|d| d.id == id.as_str())
                        );
                    }
                    (Op::End(_), Some(id)) => {
                        list.end(ardia_state::DownloadId::new(&id));
                        reference.ended.insert(id);
                    }
                    _ => {
                        if let Some(next) = next_row(shown.as_ref(), op) {
                            list.upsert(next.clone());
                            reference.upsert(next);
                        }
                    }
                }
                prop_assert_eq!(rows(&snapshot), before);
                prop_assert_eq!(rows(&list), reference.items.clone());
                let saved: Vec<Download> = reference
                    .items
                    .iter()
                    .filter(|d| !d.is_private())
                    .map(Download::saved)
                    .collect();
                prop_assert_eq!(list.saved(), saved);
                prop_assert_eq!(list.len(), reference.items.len());
                for n in 0..4 {
                    let id = format!("d{n}");
                    prop_assert_eq!(list.get(&id), reference.items.iter().find(|d| d.id == id.as_str()));
                    prop_assert_eq!(list.has_ended(&id), reference.ended.contains(&id));
                    prop_assert_eq!(list.was_removed(&id), reference.removed.contains(&id));
                }
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 24, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn saved_download_history_matches_memory_after_every_flush(
            ops in proptest::collection::vec(op(), 1..24),
            close in any::<bool>(),
        ) {
            let dir = tempfile::tempdir().unwrap();
            let (store, _) = BrowserStore::open(DataDir::new(dir.path()), LoadOptions::default()).unwrap();
            for op in &ops {
                let state = store.snapshot();
                let id = id_of(op);
                let shown = id.as_deref().and_then(|id| state.downloads.get(id)).cloned();
                let action = match (op, id) {
                    (Op::Remove(_), Some(id)) => Some(Action::RemoveDownload { id }),
                    (Op::Clear, _) => Some(Action::ClearDownloads { window: None }),
                    (Op::Forget(_) | Op::End(_), _) => None,
                    _ => next_row(shown.as_ref(), op).map(|d| Action::UpsertDownload { download: Box::new(d) }),
                };
                if let Some(action) = action {
                    let _ = store.dispatch(action);
                }
                prop_assert!(store.flush(Duration::from_secs(10)));
                let list = Arc::clone(&store.snapshot().downloads);
                prop_assert_eq!(
                    shown_rows(&list, disk_rows(dir.path()), true),
                    shown_rows(&list, memory_rows(&list), true)
                );
            }
            let list = Arc::clone(&store.snapshot().downloads);
            if close {
                let settled = store.save_and_close_by(Instant::now() + Duration::from_secs(10));
                prop_assert!(settled.finished && settled.succeeded);
            }
            drop(store);
            prop_assert_eq!(disk_rows(dir.path()), memory_rows(&list));
        }
    }

    const STATES: [&str; 4] = ["downloading", "finished", "failed", "cancelled"];

    fn varied_row(i: usize, state: u8, private: bool, whole: bool, extras: u8) -> Download {
        let received = if whole {
            1_024.0 * i as f64
        } else {
            1_024.5 * i as f64 + 0.25
        };
        let mut row = json!({
            "id": format!("v{i}"),
            "url": format!("https://dl.example/\u{fc}/{i}?q=\"x\"&t=\t"),
            "filename": format!("file \\ {i} \u{1f600}.bin"),
            "path": format!("/tmp/{i}"),
            "state": STATES[state as usize],
            "paused": i.is_multiple_of(2),
            "received": received,
            "total": if whole { received * 2.0 } else { -1.0 },
            "speed": if whole { 0.0 } else { 3.75 },
            "mimeType": "application/octet-stream",
        });
        let fields = row.as_object_mut().unwrap();
        if STATES[state as usize] == "failed" {
            fields.insert("failureReason".into(), json!("diskFull"));
        }
        if private {
            fields.insert("offTheRecord".into(), json!(true));
        }
        if extras & 1 == 1 {
            fields.insert("profile".into(), json!("Profile 2"));
            fields.insert("dangerous".into(), json!(true));
            fields.insert("startTime".into(), json!(START + i as f64 + 0.5));
            fields.insert(
                "file".into(),
                json!({"device": 1, "inode": i, "size": 3, "modifiedNs": 9}),
            );
        }
        if extras & 2 == 2 {
            fields.insert("staging".into(), json!("/tmp/stage"));
            fields.insert("stagingId".into(), json!("s1"));
            fields.insert("destination".into(), json!("/tmp/dest"));
            fields.insert("sha256".into(), json!("dd6b"));
            fields.insert("error".into(), serde_json::Value::Null);
            fields.insert("nested".into(), json!({"a": [1, 2.5, "x"]}));
        }
        serde_json::from_value(row).unwrap()
    }

    fn repeat_fields_in_extra(row: &mut Download, repeats: u8) {
        let mut plain = row.clone();
        plain.extra.clear();
        let written = serde_json::to_value(&plain).unwrap();
        for (i, key) in written.as_object().unwrap().keys().enumerate() {
            if repeats == 2 || (repeats == 1 && key == "url") {
                row.extra.insert(key.clone(), json!(format!("extra {i}")));
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 64, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn saved_download_history_bytes_match_the_value_tree_writer(
            rows in proptest::collection::vec((0u8..4, any::<bool>(), any::<bool>(), 0u8..4, 0u8..3), 0..12),
        ) {
            let mut list = DownloadList::default();
            for (i, (state, private, whole, extras, repeats)) in rows.into_iter().enumerate() {
                let mut row = varied_row(i, state, private, whole, extras);
                repeat_fields_in_extra(&mut row, repeats);
                list.upsert(row);
            }
            let expected = serde_json::to_vec(&ardia_state::persistence::versioned(
                json!({ "downloads": list.saved(), "engineListed": list.engine_listed() }),
                "version",
                documents::DOWNLOADS_VERSION,
            ))
            .unwrap();
            let dir = tempfile::tempdir().unwrap();
            let written = documents::save_downloads(&DataDir::new(dir.path()), &list)
                .unwrap()
                .unwrap();
            let bytes = std::fs::read(dir.path().join(documents::DOWNLOADS)).unwrap();
            prop_assert_eq!(written, bytes.len());
            prop_assert_eq!(String::from_utf8(bytes).unwrap(), String::from_utf8(expected).unwrap());
        }
    }
}
