mod common;

use ardia_state::actions::{Action, NewTab, Outcome, PageUpdate, Topics};
use ardia_state::ids::{ProfileId, TabId, WindowId};
use ardia_state::model::TabPin;
use ardia_state::persistence::session::{LoadOptions, SESSION};
use ardia_state::state::BrowserState;
use ardia_state::store::{BrowserStore, Interest, Subscription, Update};
use ardia_state::windows::WindowKind;
use common::{World, data_dir_with};
use parking_lot::Mutex;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const STEP_MS: i64 = 1_000;
const PINS: usize = 8;
const TILES: usize = 4;
const GROUP_SIZE: usize = 10;
const TICKS_PER_LOAD: usize = 20;
const NEW_TAB_EVERY_ROUNDS: usize = 5;

thread_local! {
    static ALLOCATED: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

fn note_allocation(bytes: usize) {
    let _ = ALLOCATED.try_with(|total| {
        let (count, sum) = total.get();
        total.set((count + 1, sum + bytes as u64));
    });
}

fn allocated_on_this_thread() -> (u64, u64) {
    ALLOCATED.try_with(Cell::get).unwrap_or((0, 0))
}

struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_allocation(new_size);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

static TIMING_TURN: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy)]
struct Scale {
    profiles: usize,
    tabs: usize,
    windows: usize,
    iters: usize,
    persist: bool,
    owned: bool,
}

impl Scale {
    fn from_env() -> Scale {
        let env = |name: &str, default: usize| match std::env::var(name) {
            Ok(value) => value
                .trim()
                .parse()
                .unwrap_or_else(|_| panic!("{name}={value} is not a whole number")),
            Err(_) => default,
        };
        Scale {
            profiles: env("PROFILES", 3),
            tabs: env("TABS", 400),
            windows: env("WINDOWS", 1),
            iters: env("ITERS", 2000),
            persist: env("PERSIST", 0) != 0,
            owned: env("OWNED", 0) != 0,
        }
    }

    fn small(windows: usize, persist: bool, owned: bool) -> Scale {
        Scale {
            profiles: 2,
            tabs: 24,
            windows,
            iters: 6,
            persist,
            owned,
        }
    }

    fn path(self) -> &'static str {
        match (self.owned, self.persist) {
            (true, _) => "owned",
            (false, true) => "store+persist",
            (false, false) => "store",
        }
    }
}

#[derive(Default)]
struct Samples {
    label: &'static str,
    times: Vec<Duration>,
    allocations: u64,
    bytes: u64,
}

impl Samples {
    fn new(label: &'static str) -> Samples {
        Samples {
            label,
            ..Samples::default()
        }
    }

    fn time<R>(&mut self, op: impl FnOnce() -> R) -> R {
        let (allocations, bytes) = allocated_on_this_thread();
        let started = Instant::now();
        let out = op();
        let elapsed = started.elapsed();
        let (allocations_after, bytes_after) = allocated_on_this_thread();
        self.times.push(elapsed);
        self.allocations += allocations_after - allocations;
        self.bytes += bytes_after - bytes;
        out
    }

    fn report(mut self, shape: &str) {
        self.times.sort_unstable();
        let n = self.times.len();
        let micros_at = |percent: usize| self.times[n * percent / 100].as_secs_f64() * 1e6;
        let mean = self.times.iter().sum::<Duration>().as_secs_f64() * 1e6 / n as f64;
        println!(
            "store_scale\t{shape}\tphase={}\tn={n}\tmedian_us={:.2}\tp10_us={:.2}\tp90_us={:.2}\tmean_us={mean:.2}\tallocs_per_op={:.1}\tbytes_per_op={:.0}",
            self.label,
            micros_at(50),
            micros_at(10),
            micros_at(90),
            self.allocations as f64 / n as f64,
            self.bytes as f64 / n as f64,
        );
    }
}

type Held = Arc<Mutex<Option<Arc<BrowserState>>>>;

struct Ui {
    _subscriptions: Vec<Subscription>,
    updates: Vec<mpsc::Receiver<Topics>>,
    held: Vec<Held>,
}

fn listen(store: &BrowserStore, windows: &[WindowId]) -> Ui {
    let coordinator = store.subscribe(Interest::Topics(Topics::ALL), |update: &Update| {
        let tabs = &update.changes.tabs;
        black_box(
            tabs.iter()
                .filter_map(|tab| update.state.tab(tab.as_str()))
                .map(|tab| &tab.window_id)
                .chain(&update.changes.windows)
                .count(),
        );
    });
    let mut subscriptions = vec![coordinator];
    for topics in [
        Topics::TABS | Topics::WINDOWS | Topics::SPLITS,
        Topics::TABS | Topics::WINDOWS | Topics::FOCUS | Topics::PROFILES,
        Topics::FOCUS | Topics::WINDOWS,
        Topics::CHROME | Topics::WINDOWS | Topics::FOCUS,
        Topics::SETTINGS,
        Topics::ALL,
    ] {
        subscriptions.push(
            store.subscribe(Interest::Topics(topics), |update: &Update| {
                black_box(update.changes.tabs.len());
            }),
        );
    }
    let mut updates = Vec::new();
    let mut held = Vec::new();
    for window in windows {
        let (sender, receiver) = mpsc::channel();
        let latest = Held::default();
        let slot = Arc::clone(&latest);
        subscriptions.push(store.subscribe(
            Interest::Topics(Topics::ALL),
            move |update: &Update| {
                let _ = sender.send(update.changes.topics);
                *slot.lock() = Some(Arc::clone(&update.state));
            },
        ));
        subscriptions.push(store.subscribe(Interest::Window(window.clone()), |update| {
            black_box(update.changes.topics);
        }));
        updates.push(receiver);
        held.push(latest);
    }
    store.on_commit(|state| {
        black_box(state.settings.cli_control);
    });
    store.carry_with_each_update(|| None, |_, run| run());
    Ui {
        _subscriptions: subscriptions,
        updates,
        held,
    }
}

enum Target {
    Owned(World),
    Store {
        store: BrowserStore,
        ui: Ui,
        _dir: Option<tempfile::TempDir>,
    },
}

impl Target {
    fn dispatch(&mut self, action: Action) -> Outcome {
        match self {
            Target::Owned(world) => world.try_act(action),
            Target::Store { store, .. } => store.dispatch(action),
        }
        .unwrap_or_else(|error| panic!("dispatch failed: {error}"))
    }

    fn read<R>(&self, read: impl FnOnce(&BrowserState) -> R) -> R {
        match self {
            Target::Owned(world) => read(&world.state),
            Target::Store { store, .. } => read(&store.snapshot()),
        }
    }

    fn revision(&self) -> u64 {
        match self {
            Target::Owned(_) => 0,
            Target::Store { store, .. } => store.revision(),
        }
    }

    fn drain(&self) {
        if let Target::Store { ui, .. } = self {
            for updates in &ui.updates {
                black_box(
                    updates
                        .try_iter()
                        .fold(Topics::NONE, |all, topics| all | topics),
                );
            }
        }
    }

    fn assert_listeners_hold_latest(&self, revision_before: u64) {
        let Target::Store { store, ui, .. } = self else {
            return;
        };
        if store.revision() == revision_before {
            return;
        }
        let latest = store.snapshot();
        for held in &ui.held {
            assert!(
                held.lock()
                    .as_ref()
                    .is_some_and(|held| Arc::ptr_eq(held, &latest)),
                "a window listener holds a stale snapshot"
            );
        }
    }

    fn mixed_round(&mut self, window: &WindowId, tabs: &[TabId], round: usize) {
        let tab = &tabs[spread(round, 37, tabs.len())];
        self.dispatch(Action::ActivateTab { tab: tab.clone() });
        for tick in 0..TICKS_PER_LOAD {
            self.dispatch(page(tab, |update| {
                update.progress = Some(tick as f32 / TICKS_PER_LOAD as f32)
            }));
        }
        self.dispatch(page(&tabs[spread(round, 13, tabs.len())], |update| {
            update.title = Some(format!("Inbox ({round})"))
        }));
        self.dispatch(page(tab, |update| {
            update.loading = Some(round.is_multiple_of(2))
        }));
        if round.is_multiple_of(NEW_TAB_EVERY_ROUNDS) {
            let fresh = self.cmd_t(window);
            self.dispatch(page(&fresh, |update| {
                update.url = Some(format!("https://news.example.com/story/{round}"))
            }));
            self.dispatch(page(&fresh, |update| {
                update.title = Some(format!("Story {round}"));
                update.favicon = Some(Some("https://news.example.com/favicon.ico".into()));
            }));
            self.dispatch(cmd_w(fresh));
        }
    }

    fn cmd_t(&mut self, window: &WindowId) -> TabId {
        self.dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab::default(),
        })
        .tab
        .expect("Cmd-T opens a tab")
    }
}

fn spread(index: usize, stride: usize, len: usize) -> usize {
    fn gcd(a: usize, b: usize) -> usize {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let step = (stride..)
        .find(|step| gcd(*step, len) == 1)
        .expect("some stride is coprime with the tab count");
    (index * step) % len
}

fn page(tab: &TabId, change: impl FnOnce(&mut PageUpdate)) -> Action {
    let mut update = PageUpdate::default();
    change(&mut update);
    Action::UpdatePage {
        tab: tab.clone(),
        update,
    }
}

fn cmd_w(tab: TabId) -> Action {
    Action::CloseTabs {
        tabs: vec![tab],
        last_closes_window: false,
    }
}

struct Bench {
    target: Target,
    window: WindowId,
    profiles: Vec<ProfileId>,
}

impl Bench {
    fn build(scale: Scale) -> Bench {
        assert!(
            scale.profiles > 0 && scale.windows > 0 && scale.iters > 0 && scale.tabs > PINS + 1,
            "PROFILES, WINDOWS and ITERS must be positive and TABS must leave two unpinned tabs beside {PINS} pins"
        );
        let mut world = World::new();
        let mut profiles = vec![world.default_profile()];
        for index in 1..scale.profiles {
            let id = ProfileId::new(format!("p{index}"));
            world.act(Action::CreateProfileAs {
                id: id.clone(),
                name: format!("Profile {index}"),
                color: None,
                icon: None,
            });
            profiles.push(id);
        }
        let windows: Vec<WindowId> = (0..scale.windows)
            .map(|index| {
                world
                    .act(Action::OpenWindow {
                        kind: WindowKind::Main,
                        profile: (scale.windows > 1)
                            .then(|| profiles[index % profiles.len()].clone()),
                        url: None,
                        frame: None,
                    })
                    .window
                    .expect("a window")
            })
            .collect();
        for (index, profile) in profiles.iter().enumerate() {
            let window = &windows[index % windows.len()];
            world.act(Action::SwitchProfile {
                window: window.clone(),
                profile: profile.clone(),
            });
            fill(&mut world, window, index, scale.tabs);
        }
        world.act(Action::SwitchProfile {
            window: windows[0].clone(),
            profile: profiles[0].clone(),
        });
        for profile in &profiles {
            let owned = world
                .state
                .tabs
                .values()
                .filter(|tab| tab.profile_id == *profile)
                .count();
            assert!(
                owned >= scale.tabs,
                "profile {} holds {owned} tabs, fewer than the {} it was filled with",
                profile.as_str(),
                scale.tabs
            );
        }
        let target = if scale.owned {
            Target::Owned(world)
        } else {
            let (store, dir) = if scale.persist {
                let session = serde_json::to_vec(&world.state.to_session_value())
                    .expect("a session document");
                let (dir, data) = data_dir_with(&[(SESSION, &session)]);
                let (store, _) = BrowserStore::open(data, LoadOptions::default())
                    .expect("the store opens the saved session");
                (store, Some(dir))
            } else {
                let World { state, ids, now } = world;
                let clock = AtomicI64::new(now);
                let store = BrowserStore::in_memory_with_clock(state, ids, move || {
                    clock.fetch_add(STEP_MS, Ordering::Relaxed) + STEP_MS
                });
                (store, None)
            };
            Target::Store {
                ui: listen(&store, &windows),
                store,
                _dir: dir,
            }
        };
        Bench {
            target,
            window: windows[0].clone(),
            profiles,
        }
    }

    fn timed(
        &mut self,
        label: &'static str,
        iters: usize,
        mut next: impl FnMut(usize) -> Action,
    ) -> Samples {
        let mut samples = Samples::new(label);
        for index in 0..iters {
            let action = next(index);
            samples.time(|| self.target.dispatch(action));
            self.target.drain();
        }
        samples
    }

    fn run(&mut self, phase: &'static str, iters: usize) -> Vec<Samples> {
        let window = self.window.clone();
        let profiles = self.profiles.clone();
        let (tabs, active, tabs_before) = self.target.read(|state| {
            let profile = &state.windows[&window].profile_id;
            let tabs: Vec<TabId> = state.windows[&window]
                .tab_ids
                .iter()
                .filter(|tab| {
                    state.tabs[*tab].profile_id == *profile && state.tabs[*tab].pin.is_none()
                })
                .cloned()
                .collect();
            let active = state
                .active_tab(window.as_str())
                .expect("the window has an active tab")
                .id
                .clone();
            (tabs, active, state.tabs.len())
        });
        assert!(tabs.len() >= 2, "window 0 needs unpinned tabs to measure");
        let revision_before = self.target.revision();
        let pick = |index: usize, stride: usize| &tabs[spread(index, stride, tabs.len())];
        let rows = match phase {
            "progress-tick" => vec![self.timed(phase, iters, |index| {
                page(&active, |update| {
                    update.progress = Some((index % 100 + 1) as f32 / 100.0)
                })
            })],
            "title" => vec![self.timed(phase, iters, |index| {
                page(pick(index, 13), |update| {
                    update.title = Some(format!("Inbox ({index})"))
                })
            })],
            "loading" => vec![self.timed(phase, iters, |index| {
                page(&active, |update| {
                    update.loading = Some(index.is_multiple_of(2));
                    update.can_go_back = Some(true);
                })
            })],
            "activate-tab" => vec![self.timed(phase, iters, |index| Action::ActivateTab {
                tab: pick(index, 37).clone(),
            })],
            "cycle-tab" => vec![self.timed(phase, iters, |_| Action::CycleTab {
                window: window.clone(),
                delta: 1,
            })],
            "navigation" => vec![self.timed(phase, iters, |index| {
                page(&active, |update| {
                    update.url = Some(format!("https://news.example.com/story/{index}"))
                })
            })],
            "cmd-t-and-cmd-w" => {
                let mut opens = Samples::new("cmd-t");
                let mut closes = Samples::new("cmd-w");
                for _ in 0..iters {
                    let tab = opens.time(|| self.target.cmd_t(&window));
                    self.target.drain();
                    let close = cmd_w(tab);
                    closes.time(|| self.target.dispatch(close));
                    self.target.drain();
                }
                vec![opens, closes]
            }
            "switch-profile" => {
                assert!(
                    profiles.len() >= 2,
                    "switch-profile needs PROFILES of 2 or more, or it times switching to the profile already shown"
                );
                let samples = self.timed(phase, iters, |index| Action::SwitchProfile {
                    window: window.clone(),
                    profile: profiles[(index + 1) % profiles.len()].clone(),
                });
                self.target.dispatch(Action::SwitchProfile {
                    window: window.clone(),
                    profile: profiles[0].clone(),
                });
                self.target.drain();
                vec![samples]
            }
            "mixed-round" => {
                let mut samples = Samples::new(phase);
                for round in 0..iters {
                    samples.time(|| self.target.mixed_round(&window, &tabs, round));
                    self.target.drain();
                }
                vec![samples]
            }
            unknown => panic!("no phase named {unknown}"),
        };
        if phase != "switch-profile" {
            assert_eq!(
                self.target.read(|state| state.tabs.len()),
                tabs_before,
                "{phase} leaves as many tabs as it found"
            );
        }
        if phase == "progress-tick" && matches!(self.target, Target::Store { .. }) {
            assert_eq!(
                self.target.revision(),
                revision_before + iters as u64,
                "every progress tick commits a new progress value"
            );
        }
        self.target.assert_listeners_hold_latest(revision_before);
        rows
    }
}

fn fill(world: &mut World, window: &WindowId, profile: usize, count: usize) {
    let tabs: Vec<TabId> = (0..count)
        .map(|index| {
            world
                .act(Action::NewTab {
                    window: window.clone(),
                    tab: NewTab {
                        url: Some(format!(
                            "https://site{}.example.com/p{profile}/page/{index}",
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
    for chunk in tabs.chunks(GROUP_SIZE).take(count / (GROUP_SIZE * 2)) {
        world.act(Action::GroupTabs {
            tabs: chunk.to_vec(),
            name: format!("Group {}", chunk[0].as_str()),
            pinned: false,
        });
    }
    for (rank, tab) in tabs.iter().rev().take(PINS).enumerate() {
        world.act(Action::SetPin {
            tab: tab.clone(),
            pin: Some(if rank < TILES {
                TabPin::TILE
            } else {
                TabPin::Row
            }),
        });
    }
    for (index, tab) in tabs.iter().enumerate().step_by(3) {
        world.act(page(tab, |update| {
            update.title = Some(format!("Page {index} of profile {profile}"));
            update.favicon = Some(Some(format!(
                "https://site{}.example.com/favicon.ico",
                index % 60
            )));
        }));
    }
}

fn measure(phase: &'static str) {
    let _turn = TIMING_TURN.lock();
    let scale = Scale::from_env();
    let started = Instant::now();
    let mut bench = Bench::build(scale);
    let (tabs, groups) = bench
        .target
        .read(|state| (state.tabs.len(), state.groups.len()));
    let shape = format!(
        "path={}\tprofiles={}\ttabs_per_profile={}\twindows={}\ttotal_tabs={tabs}",
        scale.path(),
        scale.profiles,
        scale.tabs,
        scale.windows
    );
    println!(
        "\nstore_scale\t{shape}\tphase=setup\tgroups={groups}\tsetup_ms={:.0}",
        started.elapsed().as_secs_f64() * 1e3
    );
    for samples in bench.run(phase, scale.iters) {
        samples.report(&shape);
    }
}

macro_rules! store_scale_benches {
    ($($name:ident => $phase:literal),+ $(,)?) => {
        const PHASES: &[&str] = &[$($phase),+];
        $(
            #[test]
            #[ignore = "@deevee47 until 2027-06-30: opt-in store-path timing, PROFILES=3 TABS=400 WINDOWS=1 ITERS=2000 PERSIST=0 OWNED=0 cargo test --release -p ardia-state --test store_scale -- --ignored --nocapture --test-threads=1, #10113"]
            fn $name() {
                measure($phase);
            }
        )+
    };
}

store_scale_benches! {
    store_scale_progress_tick => "progress-tick",
    store_scale_title => "title",
    store_scale_loading => "loading",
    store_scale_activate_tab => "activate-tab",
    store_scale_cycle_tab => "cycle-tab",
    store_scale_navigation => "navigation",
    store_scale_cmd_t_and_cmd_w => "cmd-t-and-cmd-w",
    store_scale_switch_profile => "switch-profile",
    store_scale_mixed_round => "mixed-round",
}

fn bytes_per_store_op(tabs: usize, phase: &'static str) -> u64 {
    let scale = Scale {
        tabs,
        iters: 16,
        ..Scale::small(1, false, false)
    };
    let samples = Bench::build(scale).run(phase, scale.iters).remove(0);
    samples.bytes / samples.times.len() as u64
}

#[test]
fn a_page_update_through_the_store_allocates_the_same_at_any_tab_count() {
    for phase in ["progress-tick", "title", "loading", "navigation"] {
        let few = bytes_per_store_op(12, phase);
        let many = bytes_per_store_op(100, phase);
        assert!(
            many <= few + 512,
            "{phase} allocates {many} bytes per update at 202 tabs against {few} at 26: one tab's update copies the whole tab map again"
        );
    }
}

#[test]
fn every_store_scale_phase_runs_on_the_store_and_owned_paths() {
    let mut progress_bytes = Vec::new();
    for scale in [
        Scale::small(1, false, false),
        Scale::small(2, false, false),
        Scale {
            profiles: 3,
            ..Scale::small(2, false, false)
        },
        Scale::small(1, true, false),
        Scale::small(1, false, true),
    ] {
        let mut bench = Bench::build(scale);
        for &phase in PHASES {
            for samples in bench.run(phase, scale.iters) {
                if phase == "title" {
                    assert!(samples.allocations > 0 && samples.bytes > 0);
                }
                if phase == "progress-tick" && scale.windows == 1 && scale.profiles == 2 {
                    progress_bytes.push((scale.path(), samples.bytes / scale.iters as u64));
                }
                assert_eq!(
                    samples.times.len(),
                    scale.iters,
                    "{} on {} times every iteration",
                    samples.label,
                    scale.path()
                );
            }
        }
    }
    let bytes_on = |path: &str| {
        progress_bytes
            .iter()
            .find(|(measured, _)| *measured == path)
            .map(|(_, bytes)| *bytes)
            .unwrap_or_else(|| panic!("a progress tick was measured on the {path} path"))
    };
    let (store, owned) = (bytes_on("store"), bytes_on("owned"));
    assert!(
        store > owned * 4,
        "a progress tick through the store allocates {store} B per op, not more than four times the owned path's {owned} B per op"
    );
}

#[test]
fn tab_picks_visit_every_tab_before_repeating_at_any_tab_count() {
    for len in 2..=400 {
        for stride in [13, 37] {
            let mut seen = vec![false; len];
            for index in 0..len {
                let pick = spread(index, stride, len);
                assert!(
                    !seen[pick],
                    "with {len} tabs the stride-{stride} picker repeats tab {pick} after {index} picks"
                );
                seen[pick] = true;
            }
        }
    }
}
