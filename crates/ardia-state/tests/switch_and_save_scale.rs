mod common;

use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_state::ids::TabId;
use ardia_state::model::TabPin;
use ardia_state::persistence::DataDir;
use ardia_state::persistence::session::{LoadOptions, SESSION, SessionFiles};
use ardia_state::store::BrowserStore;
use common::{World, data_dir_with};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::time::{Duration, Instant};

thread_local! {
    static ALLOCATED: Cell<u64> = const { Cell::new(0) };
}

struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get() + layout.size() as u64));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|bytes| bytes.set(bytes.get() + new_size as u64));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

fn allocated() -> u64 {
    ALLOCATED.try_with(Cell::get).unwrap_or(0)
}

struct Browsing {
    world: World,
    tabs: Vec<TabId>,
}

fn browsing(count: usize) -> Browsing {
    let mut world = World::new();
    let window = world.open();
    let tabs: Vec<TabId> = (0..count)
        .map(|index| {
            world
                .act(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!(
                            "https://site{}.example.com/page/{index}",
                            index % 60
                        )),
                        background: true,
                        ..NewTab::default()
                    },
                })
                .tab
                .expect("a tab")
        })
        .collect();
    for chunk in tabs.chunks(10).take(count / 20) {
        world.act(Action::GroupTabs {
            tabs: chunk.to_vec(),
            name: format!("Group {}", chunk[0].as_str()),
            pinned: false,
        });
    }
    for (rank, tab) in tabs.iter().rev().take(8.min(count / 2)).enumerate() {
        world.set_pin(tab, Some(if rank < 4 { TabPin::TILE } else { TabPin::Row }));
    }
    for (index, tab) in tabs.iter().enumerate() {
        world.act(navigation(tab, index));
        world.act(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                title: Some(format!("Page {index} with a readable title")),
                favicon: Some(Some(format!(
                    "https://site{}.example.com/favicon.ico",
                    index % 60
                ))),
                ..PageUpdate::default()
            },
        });
    }
    let tabs = tabs
        .into_iter()
        .filter(|tab| world.state.tabs[tab].pin.is_none())
        .collect();
    Browsing { world, tabs }
}

fn navigation(tab: &TabId, step: usize) -> Action {
    Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            url: Some(format!("https://news.example.com/story/{step}")),
            ..PageUpdate::default()
        },
    }
}

impl Browsing {
    fn pick(&self, step: usize) -> TabId {
        self.tabs[(step * 37 + 1) % self.tabs.len()].clone()
    }

    fn navigate_then_switch(&mut self, step: usize) -> (Duration, u64) {
        let background = self.pick(step + 1);
        self.world.act(navigation(&background, step));
        let switch = Action::ActivateTab {
            tab: self.pick(step),
        };
        let now = self.world.now + 1_000;
        let before = allocated();
        let started = Instant::now();
        let (next, _) = self
            .world
            .state
            .reduce(switch, now, &self.world.ids)
            .expect("the switch applies");
        let spent = started.elapsed();
        let bytes = allocated() - before;
        self.world.state = next;
        self.world.now = now;
        (spent, bytes)
    }
}

fn bytes_per_switch(count: usize) -> u64 {
    let mut browsing = browsing(count);
    for step in 0..4 {
        browsing.navigate_then_switch(step);
    }
    let rounds = 16;
    (4..4 + rounds)
        .map(|step| browsing.navigate_then_switch(step).1)
        .sum::<u64>()
        / rounds as u64
}

#[test]
fn a_tab_switch_after_a_page_navigates_allocates_the_same_at_any_tab_count() {
    let few = bytes_per_switch(26);
    let many = bytes_per_switch(502);
    let window_list_copies = 24 * 502;
    assert!(
        many <= few + window_list_copies,
        "a tab switch allocates {many} bytes at 502 tabs against {few} at 26, more than the window's own tab list copies: deselecting a tab rescans every tab or copies every deselection again"
    );
}

fn median(mut samples: Vec<Duration>) -> f64 {
    samples.sort_unstable();
    samples[samples.len() / 2].as_secs_f64() * 1e6
}

fn timed(runs: usize, mut op: impl FnMut()) -> f64 {
    median(
        (0..runs)
            .map(|_| {
                let started = Instant::now();
                op();
                started.elapsed()
            })
            .collect(),
    )
}

#[test]
#[ignore = "@mantrakp04 until 2027-06-30: opt-in 10/100/500-tab timing, cargo test --release -p ardia-state --test switch_and_save_scale -- --ignored --nocapture --test-threads=1, #11894"]
fn bench_tab_switch_and_session_save_at_10_100_and_500_tabs() {
    for count in [10, 100, 500] {
        let mut browsing = browsing(count);
        let mut switches = Vec::new();
        let mut switch_bytes = 0;
        for step in 0..200 {
            let (spent, bytes) = browsing.navigate_then_switch(step);
            if step >= 20 {
                switches.push(spent);
                switch_bytes += bytes;
            }
        }
        let state = std::sync::Arc::new(browsing.world.state.clone());
        let json_us = timed(41, || drop(black_box(state.session_json())));
        let json = state.session_json();
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut files = SessionFiles::new(DataDir::new(dir.path()), SESSION.to_owned());
        let mut flip = 0u64;
        let changed_us = timed(21, || {
            flip += 1;
            let _ = files.write_session(&format!("{json} {flip}"), 1_795_000_000_000);
        });
        let _ = files.write_session(&json, 1_795_000_000_000);
        let unchanged_us = timed(21, || {
            let _ = files.write_session(&json, 1_795_000_000_000);
        });
        let session =
            serde_json::to_vec(&browsing.world.state.to_session_value()).expect("a document");
        let (dir, data) = data_dir_with(&[(SESSION, &session)]);
        let (store, _) = BrowserStore::open(data, LoadOptions::default()).expect("a store");
        let tabs = browsing.tabs.clone();
        let mut step = 0;
        let commit_us = timed(101, || {
            step += 1;
            store
                .dispatch(Action::UpdatePage {
                    tab: tabs[(step * 37) % tabs.len()].clone(),
                    update: PageUpdate {
                        title: Some(format!("Title {step}")),
                        ..PageUpdate::default()
                    },
                })
                .expect("a title change");
        });
        drop(store);
        drop(dir);
        println!(
            "SCALE\ttabs={count}\tswitch_after_navigation_us={:.2}\tswitch_bytes={}\tsession_json_us={json_us:.0}\tsession_bytes={}\tsession_write_changed_us={changed_us:.0}\tsession_write_unchanged_us={unchanged_us:.0}\tstore_commit_us={commit_us:.2}",
            median(switches.clone()),
            switch_bytes / switches.len() as u64,
            json.len(),
        );
    }
}
