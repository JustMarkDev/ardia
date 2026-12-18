mod common;

use ardia_state::actions::Action;
use ardia_state::bookmarks::BookmarkTree;
use ardia_state::history::{History, HistoryEntry, MAX_ENTRIES};
use ardia_state::ids::{IdGen, ProfileId};
use ardia_state::model::Millis;
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore};
use common::World;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<u64> = const { Cell::new(0) };
}

fn note_allocation() {
    let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
}

fn allocations() -> u64 {
    ALLOCATIONS.with(Cell::get)
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note_allocation();
        unsafe { System.realloc(block, layout, size) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const NOW: Millis = 1_795_656_501_578;
const DAY_MS: Millis = 86_400_000;
const PROFILES: usize = 3;
const TABS_PER_PROFILE: usize = 400;
const SIDE_HISTORY: usize = 5_000;
const BOOKMARKS: usize = 1_000;

fn history_rows(n: usize, tag: &str) -> impl Iterator<Item = HistoryEntry> + '_ {
    (0..n).map(move |i| {
        let last = NOW - ((i as i64 % 120) * DAY_MS) - (i as i64);
        let host = if i % 7 == 0 {
            format!("host{}.github.com", i % 500)
        } else if i % 11 == 0 {
            format!("docs{}.rs", i % 500)
        } else {
            format!("site-{}.example.org", i % 50_000)
        };
        let title = if i % 5 == 0 {
            format!("Rust Serde Guide Page {i}")
        } else {
            format!("Article Alpha Beta Gamma {i}")
        };
        HistoryEntry {
            url: format!("https://{host}/{tag}/{i}/index.html"),
            title,
            favicon: None,
            visits: ((i % 40) + 1) as u32,
            last_visit: last,
            visit_times: (0..10).map(|k| last - k * 3_600_000).collect(),
        }
    })
}

fn bookmarks(ids: &IdGen) -> BookmarkTree {
    let mut tree = BookmarkTree::new("bench", NOW);
    let bar = tree.bar();
    for i in 0..BOOKMARKS {
        tree.add_url(
            ids,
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

fn browser_with_tabs() -> (BrowserState, Vec<ProfileId>) {
    let mut world = World::new();
    let mut profiles = vec![world.default_profile()];
    for p in 1..PROFILES {
        let created = world.act(Action::CreateProfile {
            name: format!("Profile {p}"),
            color: None,
            icon: None,
        });
        profiles.push(created.profile.expect("a profile"));
    }
    for profile in &profiles {
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile.clone()),
                url: None,
                frame: None,
            })
            .window
            .expect("a window");
        for t in 0..TABS_PER_PROFILE {
            world.open_tab(&window, &format!("https://tab-{t}.example.net/"));
        }
    }
    (world.state, profiles)
}

fn capped_store(rows: usize) -> (BrowserStore, ProfileId) {
    let (mut state, profiles) = browser_with_tabs();
    let ids = IdGen::with_launch("bench");
    for (p, profile) in profiles.iter().enumerate() {
        let key = state.engine_profile(profile);
        let history = if p == 0 {
            History::from_entries(history_rows(rows, "capped"))
        } else {
            History::from_entries(history_rows(SIDE_HISTORY, "side"))
        };
        Arc::make_mut(&mut state.history).insert(key.clone(), Arc::new(history));
        Arc::make_mut(&mut state.bookmarks).insert(key, Arc::new(bookmarks(&ids)));
    }
    let profile = profiles[0].clone();
    assert_eq!(
        state.history_of(&profile).unwrap().len(),
        rows.min(MAX_ENTRIES)
    );
    (BrowserStore::in_memory(state, ids), profile)
}

fn visit(profile: &ProfileId, url: String) -> Action {
    Action::RecordVisit {
        profile: profile.clone(),
        url,
        title: "New".into(),
        favicon: None,
    }
}

struct Spent {
    micros: Vec<f64>,
    allocations: u64,
}

impl Spent {
    fn report(mut self, name: &str, scale: &str, rows: usize) {
        let visits = self.micros.len();
        let mean = self.micros.iter().sum::<f64>() / visits as f64;
        self.micros.sort_by(f64::total_cmp);
        let at = |q: f64| self.micros[((visits - 1) as f64 * q).round() as usize];
        println!(
            "PERF {name} scale={scale} rows={rows} visits={visits} mean_us={mean:.2} p50_us={:.2} p99_us={:.2} max_us={:.2} allocs_per_visit={:.2}",
            at(0.5),
            at(0.99),
            at(1.0),
            self.allocations as f64 / visits as f64,
        );
    }
}

fn new_url_visits(store: &BrowserStore, profile: &ProfileId, visits: usize, from: i64) -> Spent {
    let mut spent = Spent {
        micros: Vec::with_capacity(visits),
        allocations: 0,
    };
    for k in 0..visits {
        let url = format!("https://new-{from}-{k}.example/");
        let action = visit(profile, url.clone());
        let held = store.snapshot();
        let allocated = allocations();
        let start = Instant::now();
        store.dispatch_at(action, NOW + from + k as i64).unwrap();
        spent.micros.push(start.elapsed().as_secs_f64() * 1e6);
        spent.allocations += allocations() - allocated;
        drop(held);
        let history = store.snapshot();
        let history = history.history_of(profile).unwrap();
        assert_eq!(history.len(), MAX_ENTRIES);
        assert!(history.get(&url).is_some());
    }
    spent
}

fn existing_url_visits(store: &BrowserStore, profile: &ProfileId, visits: usize) -> Spent {
    let urls: Vec<String> = store
        .snapshot()
        .history_of(profile)
        .unwrap()
        .entries()
        .step_by(37)
        .take(visits)
        .map(|e| e.url.clone())
        .collect();
    let mut spent = Spent {
        micros: Vec::with_capacity(urls.len()),
        allocations: 0,
    };
    for (k, url) in urls.into_iter().enumerate() {
        let action = visit(profile, url);
        let held = store.snapshot();
        let allocated = allocations();
        let start = Instant::now();
        store.dispatch_at(action, NOW - DAY_MS + k as i64).unwrap();
        spent.micros.push(start.elapsed().as_secs_f64() * 1e6);
        spent.allocations += allocations() - allocated;
        drop(held);
    }
    assert_eq!(
        store.snapshot().history_of(profile).unwrap().len(),
        MAX_ENTRIES
    );
    spent
}

fn bench_visits() -> usize {
    std::env::var("ARDIA_HISTORY_CAP_VISITS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2_000)
}

#[test]
fn bench_history_new_url_at_cap() {
    if std::env::var_os("ARDIA_RUNTIME_BENCH").is_none() {
        return;
    }
    let visits = bench_visits();
    for (scale, rows) in [("A", MAX_ENTRIES), ("B", MAX_ENTRIES + 40_000)] {
        let (store, profile) = capped_store(rows);
        new_url_visits(&store, &profile, visits, 1).report("history_new_url_at_cap", scale, rows);
        existing_url_visits(&store, &profile, visits).report(
            "history_existing_url_at_cap",
            scale,
            rows,
        );
    }
    let rows = MAX_ENTRIES + 49_990;
    let (store, profile) = capped_store(rows);
    new_url_visits(&store, &profile, 20, 1).report("history_new_url_at_cap", "C", rows);
}
