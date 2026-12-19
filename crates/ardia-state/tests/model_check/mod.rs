#[path = "../common/model.rs"]
mod bounded;

mod bookmarks;
mod desktop;
mod group_edits;
mod lifecycle;
mod panes;
mod profiles;
mod roundtrip;

use super::common;
use ardia_state::bookmarks::{BookmarkTree, MAX_BOOKMARK_DEPTH, is_bookmark_uuid};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::splits::SplitSlot;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, BrowserState, IdGen, ProfileId, TabId};
use common::{T0, World, check_invariants};
use rayon::prelude::*;
use roundtrip::{reload, reload_with_cache};
use stateright::{Checker, Model, Property};
use std::collections::HashMap;
use std::fmt::Write;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

fn canonical(s: &BrowserState) -> String {
    let mut key = format!(
        "{:?}",
        (
            &s.window_order,
            &s.focus_order,
            &s.profile_order,
            &s.profiles,
            &s.settings.default_profile_id,
            s.settings.after_closing_tab,
            &s.groups,
            &s.splits,
            &s.closed,
            &s.cleared,
            &s.persisted,
            &s.last_profile_id
        )
    );
    for id in s.window_order.iter() {
        let w = &s.windows[id];
        write!(
            key,
            "{:?}",
            (
                w.kind,
                &w.profile_id,
                &w.active_tab_ids,
                &w.tab_ids,
                &w.chrome.peek,
                &w.emptied_profiles,
                &w.chrome.strip_returns,
                &w.chrome.strip_detours
            )
        )
        .unwrap();
    }
    for t in s.tabs.values() {
        write!(
            key,
            "{:?}",
            (
                &t.id,
                &t.window_id,
                &t.profile_id,
                &t.url,
                &t.pin,
                &t.pin_key,
                &t.container_id,
                &t.page,
                t.live.peek,
                &t.opener_id,
                t.unseen,
                (
                    &t.close_return_to,
                    &t.link_opener_id,
                    &t.pinned_url,
                    t.last_active_at
                )
            )
        )
        .unwrap();
    }
    for tree in s.bookmarks.values() {
        for n in tree.nodes() {
            write!(key, "{n:?}{}", tree.is_pending_engine(n.id().as_str())).unwrap();
        }
    }
    let mut ids = HashMap::new();
    let mut result = String::with_capacity(key.len());
    for part in key.split_inclusive(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
        let token = part.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        if token.contains("-mc") || token.contains("-test-") || is_bookmark_uuid(token) {
            let index = ids.len();
            write!(
                result,
                "@{}{}",
                ids.entry(token).or_insert(index),
                &part[token.len()..]
            )
            .unwrap();
        } else {
            result.push_str(part);
        }
    }
    result
}

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Apply(Box<Action>),
    Reload,
}

#[derive(Clone)]
struct Node {
    s: BrowserState,
    key: Arc<str>,
    trace: Vec<Arc<Step>>,
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.trace.fmt(f)
    }
}

impl Hash for Node {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.key.hash(h)
    }
}

impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Node {}

struct Trace<'a>(&'a Node, &'a Step);
impl Drop for Trace<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("counterexample {:?} -> {:?}", self.0, self.1);
        }
    }
}

type Moves = dyn Fn(&BrowserState, &mut Vec<Action>) + Send + Sync;
type Witness = (&'static str, fn(&Search, &Node) -> bool);
struct Search {
    seed: BrowserState,
    moves: Box<Moves>,
    goals: &'static [Witness],
    coverage: parking_lot::Mutex<HashMap<std::mem::Discriminant<Action>, (Action, bool)>>,
}

impl Model for Search {
    type State = Node;
    type Action = (Step, Option<Node>);
    fn init_states(&self) -> Vec<Node> {
        reload(&self.seed);
        let key: Arc<str> = canonical(&self.seed).into();
        vec![Node {
            s: self.seed.clone(),
            key,
            trace: vec![],
        }]
    }
    fn actions(&self, n: &Node, out: &mut Vec<Self::Action>) {
        let mut moves = vec![];
        (self.moves)(&n.s, &mut moves);
        moves
            .into_par_iter()
            .map(|a| {
                let step = Step::Apply(Box::new(a));
                let next = self.step(n, step.clone());
                (step, next)
            })
            .collect_into_vec(out);
    }

    fn next_state(&self, _: &Node, (_, next): Self::Action) -> Option<Node> {
        next
    }

    fn properties(&self) -> Vec<Property<Self>> {
        let mut p = vec![
            Property::always("invariants", |_: &Self, n: &Node| {
                check_invariants(&n.s);
                true
            }),
            Property::sometimes("reload", |m, n| {
                m.goals[0].1(m, n) && m.step(n, Step::Reload).is_some()
            }),
        ];
        for &(name, condition) in self.goals {
            p.push(Property::sometimes(name, condition));
        }
        p
    }
}

impl Search {
    fn step(&self, n: &Node, step: Step) -> Option<Node> {
        let guard = Trace(n, &step);
        let s = match &step {
            Step::Reload => reload_with_cache(&n.s),
            Step::Apply(a) => {
                let mut s = n.s.clone();
                let ids = IdGen::with_launch(format!("mc{}", n.trace.len()));
                let result = s.apply(*a.clone(), T0 + 100_000, &ids);
                self.coverage
                    .lock()
                    .entry(std::mem::discriminant(a.as_ref()))
                    .or_insert_with(|| (*a.clone(), false))
                    .1 |= result.is_ok();
                if let Action::MoveBookmark {
                    profile,
                    id,
                    parent,
                    index,
                } = a.as_ref()
                {
                    let old = n.s.bookmarks_of(profile).unwrap();
                    let cycle = parent == id || old.ancestors(parent.as_str()).contains(id);
                    assert_eq!(result.is_err(), cycle);
                    if !cycle {
                        let mut expected = old.children(parent.as_str()).to_vec();
                        expected.retain(|child| child != id);
                        expected.insert(
                            index.unwrap_or(expected.len()).min(expected.len()),
                            id.clone(),
                        );
                        assert_eq!(
                            s.bookmarks_of(profile).unwrap().children(parent.as_str()),
                            expected
                        );
                    }
                }
                if result.is_err() {
                    assert_eq!(
                        canonical(&s).as_str(),
                        n.key.as_ref(),
                        "rejection mutated state"
                    );
                    return None;
                }
                reload(&s);
                s
            }
        };
        drop(guard);
        let key: Arc<str> = canonical(&s).into();
        let mut trace = n.trace.clone();
        trace.push(Arc::new(step));
        Some(Node { s, key, trace })
    }
}

fn explore(
    name: &str,
    w: World,
    moves: impl Fn(&BrowserState, &mut Vec<Action>) + Send + Sync + 'static,
    goals: &'static [Witness],
    step_limit: Option<usize>,
    _workers: usize,
) {
    let start = Instant::now();
    let checker = Search {
        seed: w.state,
        moves: Box::new(moves),
        goals,
        coverage: Default::default(),
    }
    .checker()
    .threads(1);
    let checker = match step_limit {
        Some(steps) => checker.target_max_depth(steps + 1),
        None => checker,
    };
    let c = bounded::explore(checker, 30_000);
    eprintln!(
        "{name}: {} distinct / {} visits, depth {}, {:.2?}",
        c.unique_state_count(),
        c.state_count(),
        c.max_depth(),
        start.elapsed()
    );
    assert!(c.state_count() > c.unique_state_count());
    assert!(c.max_depth() >= 6);
    for (action, accepted) in c.model().coverage.lock().values() {
        assert!(*accepted, "no successful {action:?}");
    }
}

fn open(kind: WindowKind) -> Action {
    Action::OpenWindow {
        kind,
        profile: None,
        url: Some("https://a.test/".into()),
        frame: None,
    }
}

fn pin(tab: &TabId, pin: Option<TabPin>) -> Action {
    Action::SetPin {
        tab: tab.clone(),
        pin,
    }
}

fn split(tabs: &[TabId]) -> Action {
    Action::SplitTabs {
        tabs: tabs.to_vec(),
        orientation: Orientation::Horizontal,
    }
}

fn close(tab: &TabId, last_closes_window: bool) -> Action {
    Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window,
    }
}

fn create_profile() -> Action {
    Action::CreateProfile {
        name: "Work".into(),
        color: None,
        icon: None,
    }
}

fn group(tabs: &[TabId], pinned: bool) -> Action {
    Action::GroupTabs {
        tabs: tabs.to_vec(),
        name: "G".into(),
        pinned,
    }
}

fn stacked(s: &BrowserState) -> bool {
    s.splits
        .values()
        .any(|v| v.slots.iter().any(SplitSlot::is_stack))
}

fn mirrored(s: &BrowserState) -> bool {
    s.tabs.values().any(|t| {
        t.pin.is_some()
            && s.tabs
                .values()
                .any(|u| u.window_id != t.window_id && u.pin == t.pin && u.pin_key() == t.pin_key())
    })
}

fn seed(n: usize) -> World {
    let mut w = World::new();
    let win = w.act(open(WindowKind::Main)).window.unwrap();
    for url in ["https://b.test/", "https://c.test/", "https://d.test/"]
        .into_iter()
        .take(n - 1)
    {
        w.open_tab(&win, url);
    }
    w
}
