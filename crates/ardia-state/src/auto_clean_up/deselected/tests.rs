use super::*;
use crate::{ProfileId, WindowId};

#[derive(Clone, Default)]
struct Reference {
    at: HashMap<Arc<str>, Millis>,
}

impl Reference {
    fn note(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        if s.tabs
            .values()
            .any(|t| t.profile_id.as_str().contains('\u{1}'))
        {
            self.note_by_encoded_keys(s, ids, at);
            return;
        }
        let open_families: HashSet<(&str, &str)> = s.tabs.values().map(|t| family_of(t)).collect();
        self.at.retain(|key, _| {
            s.tabs.contains_key(&**key)
                || key
                    .split_once('\u{1}')
                    .is_some_and(|family| open_families.contains(&family))
        });
        let left: Vec<&Tab> = ids
            .iter()
            .filter_map(|id| s.tabs.get(id))
            .map(|t| &**t)
            .collect();
        if left.is_empty() {
            return;
        }
        let left_families: HashSet<(&str, &str)> = left.iter().map(|t| family_of(t)).collect();
        for t in &left {
            self.at.insert(Arc::from(family_key(t)), at);
        }
        for t in s.tabs.values() {
            if left_families.contains(&family_of(t)) {
                self.at.insert(Arc::from(t.id.as_str()), at);
            }
        }
    }

    fn note_by_encoded_keys(&mut self, s: &BrowserState, ids: &[TabId], at: Millis) {
        let open: HashSet<String> = s
            .tabs
            .values()
            .flat_map(|t| [t.id.as_str().to_owned(), family_key(t)])
            .collect();
        self.at.retain(|key, _| open.contains(&**key));
        let left: HashSet<String> = ids
            .iter()
            .filter_map(|id| s.tabs.get(id))
            .map(|t| family_key(t))
            .collect();
        if left.is_empty() {
            return;
        }
        for key in &left {
            self.at.insert(Arc::from(key.as_str()), at);
        }
        for t in s.tabs.values() {
            if left.contains(&family_key(t)) {
                self.at.insert(Arc::from(t.id.as_str()), at);
            }
        }
    }

    fn entries(&self) -> HashMap<String, Millis> {
        self.at.iter().map(|(k, at)| (k.to_string(), *at)).collect()
    }
}

const IDS: [&str; 5] = ["t0", "t1", "t2", "t3", "t4"];
const PIN_KEYS: [Option<&str>; 4] = [None, Some("k"), Some("t0"), Some("b\u{1}c")];
const PROFILES: [&str; 3] = ["a", "b", "a\u{1}b"];

#[derive(Clone, Copy, Debug)]
enum Op {
    Leave(usize),
    LeaveTwo(usize, usize),
    LeaveNone,
    Close(usize),
    Open(usize, usize, usize),
    PinKey(usize, usize),
    Profile(usize, usize),
    Retitle(usize),
}

fn ops() -> Vec<Op> {
    let mut ops = vec![
        Op::Leave(0),
        Op::Leave(1),
        Op::Leave(2),
        Op::LeaveTwo(1, 3),
        Op::LeaveNone,
        Op::Close(0),
        Op::Close(2),
        Op::Open(4, 0, 1),
        Op::Open(0, 1, 0),
        Op::PinKey(1, 0),
        Op::PinKey(3, 2),
        Op::PinKey(2, 1),
        Op::Profile(1, 1),
        Op::Retitle(3),
    ];
    if cfg!(not(debug_assertions)) {
        ops.extend([Op::Profile(2, 2), Op::PinKey(0, 3), Op::Leave(4)]);
    }
    ops
}

fn tab(id: &str, profile: &str, pin_key: Option<&str>) -> Arc<Tab> {
    let mut t = Tab::new(
        TabId::new(id),
        WindowId::new("w"),
        ProfileId::new(profile),
        "https://x.example/",
        0,
    );
    t.pin_key = pin_key.map(Into::into);
    Arc::new(t)
}

fn start() -> BrowserState {
    let mut s = BrowserState::default();
    let tabs = Arc::make_mut(&mut s.tabs);
    for (id, profile, pin_key) in [
        ("t0", "a", None),
        ("t1", "a", Some("k")),
        ("t2", "a", Some("k")),
        ("t3", "b", Some("t0")),
    ] {
        tabs.insert(TabId::new(id), tab(id, profile, pin_key));
    }
    s
}

fn edit(s: &mut BrowserState, index: usize, change: impl FnOnce(&mut Tab)) {
    if let Some(t) = Arc::make_mut(&mut s.tabs).get_mut(IDS[index]) {
        change(Arc::make_mut(t));
    }
}

fn apply(
    op: Op,
    s: &BrowserState,
    mine: &mut Deselected,
    reference: &mut Reference,
    at: Millis,
) -> BrowserState {
    let mut next = s.clone();
    let left = |ids: &[usize]| ids.iter().map(|i| TabId::new(IDS[*i])).collect::<Vec<_>>();
    match op {
        Op::Leave(i) => {
            mine.note(&next, &left(&[i]), at);
            reference.note(&next, &left(&[i]), at);
        }
        Op::LeaveTwo(i, j) => {
            mine.note(&next, &left(&[i, j]), at);
            reference.note(&next, &left(&[i, j]), at);
        }
        Op::LeaveNone => {
            mine.note(&next, &[], at);
            reference.note(&next, &[], at);
        }
        Op::Close(i) => {
            Arc::make_mut(&mut next.tabs).shift_remove(IDS[i]);
        }
        Op::Open(i, profile, pin_key) => {
            Arc::make_mut(&mut next.tabs).insert(
                TabId::new(IDS[i]),
                tab(IDS[i], PROFILES[profile], PIN_KEYS[pin_key]),
            );
        }
        Op::PinKey(i, pin_key) => edit(&mut next, i, |t| {
            t.pin_key = PIN_KEYS[pin_key].map(Into::into)
        }),
        Op::Profile(i, profile) => edit(&mut next, i, |t| {
            t.profile_id = ProfileId::new(PROFILES[profile])
        }),
        Op::Retitle(i) => edit(&mut next, i, |t| t.title = format!("{at}")),
    }
    next
}

fn sweep(
    depth: usize,
    s: &BrowserState,
    mine: &Deselected,
    reference: &Reference,
    trail: &mut Vec<Op>,
    visited: &mut u64,
) {
    if trail.len() == depth {
        return;
    }
    for op in ops() {
        let mut next_mine = mine.clone();
        let mut next_reference = reference.clone();
        let before = mine.entries();
        trail.push(op);
        let at = trail.len() as Millis * 10 + 1;
        let next = apply(op, s, &mut next_mine, &mut next_reference, at);
        *visited += 1;
        assert_eq!(
            next_mine.entries(),
            next_reference.entries(),
            "after {trail:?}"
        );
        assert_eq!(
            mine.entries(),
            before,
            "noting after {trail:?} changed an earlier copy"
        );
        for t in next.tabs.values() {
            assert_eq!(
                next_mine.of(t.id.as_str()),
                next_reference.at.get(t.id.as_str()).copied().unwrap_or(0)
            );
            assert_eq!(
                next_mine.of(&family_key(t)),
                next_reference
                    .at
                    .get(family_key(t).as_str())
                    .copied()
                    .unwrap_or(0)
            );
        }
        sweep(depth, &next, &next_mine, &next_reference, trail, visited);
        trail.pop();
    }
}

#[test]
fn every_short_history_of_tabs_and_deselections_matches_the_whole_scan() {
    let mut visited = 0;
    let depth = 4;
    sweep(
        depth,
        &start(),
        &Deselected::default(),
        &Reference::default(),
        &mut Vec::new(),
        &mut visited,
    );
    let branching = ops().len() as u64;
    assert_eq!(
        visited,
        (1..=depth as u32).map(|d| branching.pow(d)).sum::<u64>()
    );
}

#[test]
fn a_second_deselection_reuses_the_family_index_while_tabs_keep_their_families() {
    let s = start();
    let mut deselected = Deselected::default();
    deselected.note(&s, &[TabId::new("t1")], 1);
    let first = Arc::clone(&deselected.families.as_ref().unwrap().members);
    let mut next = s.clone();
    edit(&mut next, 0, |t| t.title = "renamed".into());
    deselected.note(&next, &[TabId::new("t0")], 2);
    assert!(
        Arc::ptr_eq(&first, &deselected.families.as_ref().unwrap().members),
        "a title edit keeps every family, so the second deselection reuses the index"
    );
    edit(&mut next, 3, |t| t.pin_key = None);
    deselected.note(&next, &[TabId::new("t0")], 3);
    assert!(
        !Arc::ptr_eq(&first, &deselected.families.as_ref().unwrap().members),
        "a pin key change moves a tab to another family, so the index is rebuilt"
    );
    assert_eq!(deselected.of("t1"), 1);
    assert_eq!(deselected.of("t2"), 1);
    assert_eq!(deselected.of("t3"), 0);
    assert_eq!(deselected.of("t0"), 3);
}
