use std::rc::Rc;
use std::sync::Arc;

use ardia_state::groups::{self, TabGroup};
use ardia_state::splits::SplitView;
use ardia_state::tabs::Tab;
use ardia_state::{BrowserState, GroupId, TabId};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug)]
pub enum Entry {
    Tab {
        tab: Arc<Tab>,
        depth: usize,
    },
    Split {
        split: Arc<SplitView>,
        tabs: Vec<Arc<Tab>>,
        depth: usize,
    },
    Group {
        group: Arc<TabGroup>,
        depth: usize,
        count: usize,
        children: Vec<Entry>,
    },
}

impl Entry {
    pub fn tab_ids(&self) -> Vec<TabId> {
        match self {
            Entry::Tab { tab, .. } => vec![tab.id.clone()],
            Entry::Split { tabs, .. } => tabs.iter().map(|t| t.id.clone()).collect(),
            Entry::Group { children, .. } => children.iter().flat_map(Entry::tab_ids).collect(),
        }
    }

    pub fn most_recent_tab(&self, active: Option<&TabId>) -> Option<&Tab> {
        let rank = |tab: &&Tab| (Some(&tab.id) == active, tab.last_active_at);
        match self {
            Entry::Tab { tab, .. } => Some(tab),
            Entry::Split { tabs, .. } => tabs.iter().map(Arc::as_ref).max_by_key(rank),
            Entry::Group { children, .. } => children
                .iter()
                .filter_map(|child| child.most_recent_tab(active))
                .max_by_key(rank),
        }
    }

    pub fn tab_count(&self) -> usize {
        match self {
            Entry::Tab { .. } => 1,
            Entry::Split { tabs, .. } => tabs.len(),
            Entry::Group { count, .. } => *count,
        }
    }

    pub fn rows(&self) -> usize {
        match self {
            Entry::Tab { .. } | Entry::Split { .. } => 1,
            Entry::Group {
                group, children, ..
            } => {
                1 + if group.collapsed {
                    0
                } else {
                    children.iter().map(Entry::rows).sum()
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Sections {
    pub tiles: Vec<Arc<Tab>>,
    pub pinned: Vec<Entry>,
    pub unpinned: Vec<Entry>,
    pub generation: u64,
    pub structural_generation: u64,
    pub(super) strip: std::sync::OnceLock<Arc<super::tab_strip::StripRows>>,
    pub profile: Option<ardia_state::ProfileId>,
}

impl Sections {
    pub fn ordered_tabs(&self) -> Vec<TabId> {
        let mut out: Vec<TabId> = self.tiles.iter().map(|t| t.id.clone()).collect();
        for entry in self.pinned.iter().chain(&self.unpinned) {
            out.extend(entry.tab_ids());
        }
        out
    }
}

struct BuildIndex<'a> {
    innermost: HashMap<&'a str, (usize, &'a GroupId)>,
    chains: HashMap<&'a GroupId, Vec<GroupId>>,
    splits: HashMap<&'a str, &'a Arc<SplitView>>,
}

impl<'a> BuildIndex<'a> {
    fn new(state: &'a BrowserState) -> Self {
        let mut innermost: HashMap<&str, (usize, &GroupId)> = HashMap::new();
        for group in state.groups.values() {
            let depth = groups::depth(&state.groups, group.id.as_str());
            for tab in &group.tab_ids {
                let deeper = innermost
                    .get(tab.as_str())
                    .is_none_or(|(known, _)| depth >= *known);
                if deeper {
                    innermost.insert(tab.as_str(), (depth, &group.id));
                }
            }
        }
        let mut splits: HashMap<&str, &Arc<SplitView>> = HashMap::new();
        for split in state.splits.values() {
            for slot in &split.slots {
                for tab in slot.tab_ids() {
                    splits.entry(tab.as_str()).or_insert(split);
                }
            }
        }
        BuildIndex {
            innermost,
            chains: HashMap::new(),
            splits,
        }
    }

    fn group_chain(&mut self, state: &BrowserState, tab: &str) -> &[GroupId] {
        let Some((_, innermost)) = self.innermost.get(tab).copied() else {
            return &[];
        };
        self.chains
            .entry(innermost)
            .or_insert_with(|| {
                let mut chain = groups::ancestors(&state.groups, innermost.as_str());
                chain.reverse();
                chain.push(innermost.clone());
                chain
            })
            .as_slice()
    }
}

struct Open {
    group: Arc<TabGroup>,
    depth: usize,
    children: Vec<Entry>,
}

fn close(stack: &mut Vec<Open>, out: &mut Vec<Entry>) {
    if let Some(open) = stack.pop() {
        let count = open.children.iter().map(Entry::tab_count).sum::<usize>();
        let entry = Entry::Group {
            group: open.group,
            depth: open.depth,
            count,
            children: open.children,
        };
        match stack.last_mut() {
            Some(parent) => parent.children.push(entry),
            None => out.push(entry),
        }
    }
}

fn push(stack: &mut [Open], out: &mut Vec<Entry>, entry: Entry) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(entry),
        None => out.push(entry),
    }
}

fn build(state: &BrowserState, tabs: &[Arc<Tab>]) -> Vec<Entry> {
    if tabs.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut seen_splits: HashSet<&str> = HashSet::new();
    let mut index = BuildIndex::new(state);
    for tab in tabs {
        {
            let chain = index.group_chain(state, tab.id.as_str());
            let shared = stack
                .iter()
                .zip(chain)
                .take_while(|(open, id)| &open.group.id == *id)
                .count();
            while stack.len() > shared {
                close(&mut stack, &mut out);
            }
            for id in &chain[shared..] {
                if let Some(group) = state.group(id.as_str()) {
                    stack.push(Open {
                        group: Arc::clone(group),
                        depth: stack.len(),
                        children: Vec::new(),
                    });
                }
            }
        }
        let depth = stack.len();
        let split = index.splits.get(tab.id.as_str()).copied();
        let panes = split.map_or_else(Vec::new, |split| {
            ardia_state::tidy::split_row_panes_of(state, split)
        });
        match split.filter(|_| panes.contains(&tab.id)) {
            Some(split) => {
                if seen_splits.insert(split.id.as_str()) {
                    let members: Vec<Arc<Tab>> = panes
                        .iter()
                        .filter_map(|id| state.tab(id.as_str()).cloned())
                        .collect();
                    push(
                        &mut stack,
                        &mut out,
                        Entry::Split {
                            split: Arc::clone(split),
                            tabs: members,
                            depth,
                        },
                    );
                }
            }
            None => push(
                &mut stack,
                &mut out,
                Entry::Tab {
                    tab: Arc::clone(tab),
                    depth,
                },
            ),
        }
    }
    while !stack.is_empty() {
        close(&mut stack, &mut out);
    }
    out
}

pub fn sections(state: &BrowserState, window: &str) -> Sections {
    sections_for(state, window, None)
}

struct SectionsMemo {
    window: Arc<ardia_state::windows::BrowserWindow>,
    tabs: Arc<ardia_state::state::TabMap>,
    groups: Arc<ardia_state::groups::Groups>,
    splits: Arc<ardia_state::state::SplitMap>,
    hides_empty_cards: bool,
    sections: Rc<Sections>,
}

const MEMO_LIMIT: usize = 8;

crate::window::forget::window_state! {
    static SECTIONS: Vec<SectionsMemo> where |m: &SectionsMemo, key: &str| m.window.id.as_str() == key;
}

thread_local! {
    static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

pub fn sections_built() -> u64 {
    GENERATION.with(std::cell::Cell::get)
}

pub fn sections_for(
    state: &BrowserState,
    window: &str,
    profile: Option<&ardia_state::ProfileId>,
) -> Sections {
    (*shared_sections_for(state, window, profile)).clone()
}

pub fn shared_sections(state: &BrowserState, window: &str) -> Rc<Sections> {
    shared_sections_for(state, window, None)
}

pub fn shared_sections_for(
    state: &BrowserState,
    window: &str,
    profile: Option<&ardia_state::ProfileId>,
) -> Rc<Sections> {
    let Some(view) = state.window(window) else {
        return Rc::new(Sections {
            profile: profile.cloned(),
            ..Sections::default()
        });
    };
    SECTIONS.with_borrow_mut(|memo| {
        if let Some(index) = memo
            .iter()
            .rposition(|m| m.window.id == view.id && m.sections.profile.as_ref() == profile)
        {
            let mut previous = memo.remove(index);
            if Arc::ptr_eq(&previous.window, view)
                && Arc::ptr_eq(&previous.groups, &state.groups)
                && Arc::ptr_eq(&previous.splits, &state.splits)
                && previous.hides_empty_cards == state.new_tab_opens_bar()
                && previous.refresh_tabs(state)
            {
                let sections = Rc::clone(&previous.sections);
                memo.push(previous);
                return sections;
            }
        }
        let generation = next_generation();
        let sections = Rc::new(Sections {
            generation,
            structural_generation: generation,
            profile: profile.cloned(),
            ..build_sections(state, window, profile)
        });
        if memo.len() == MEMO_LIMIT {
            memo.remove(0);
        }
        memo.push(SectionsMemo {
            window: Arc::clone(view),
            tabs: Arc::clone(&state.tabs),
            groups: Arc::clone(&state.groups),
            splits: Arc::clone(&state.splits),
            hides_empty_cards: state.new_tab_opens_bar(),
            sections: Rc::clone(&sections),
        });
        sections
    })
}

fn next_generation() -> u64 {
    GENERATION.with(|g| {
        g.set(g.get() + 1);
        g.get()
    })
}

impl SectionsMemo {
    fn refresh_tabs(&mut self, state: &BrowserState) -> bool {
        if Arc::ptr_eq(&self.tabs, &state.tabs) {
            return true;
        }
        let profile = self
            .sections
            .profile
            .as_ref()
            .unwrap_or(&self.window.profile_id);
        let mut changed = false;
        for id in &self.window.tab_ids {
            let (Some(old), Some(new)) = (self.tabs.get(id), state.tabs.get(id)) else {
                return false;
            };
            if Arc::ptr_eq(old, new) {
                continue;
            }
            if old.profile_id != new.profile_id || old.pin != new.pin {
                return false;
            }
            if &new.profile_id == profile {
                if new.live.peek != old.live.peek
                    || state.hidden_empty_card(new) != state.hidden_empty_card(old)
                    || has_sidebar_row(state, new) != has_sidebar_row(state, old)
                {
                    return false;
                }
                changed = true;
            }
        }
        if changed {
            let sections = Rc::make_mut(&mut self.sections);
            sections.generation = next_generation();
            for tab in &mut sections.tiles {
                refresh_tab(state, tab);
            }
            refresh_entries(state, &mut sections.pinned);
            refresh_entries(state, &mut sections.unpinned);
        }
        self.tabs = Arc::clone(&state.tabs);
        true
    }
}

fn refresh_tab(state: &BrowserState, tab: &mut Arc<Tab>) {
    if let Some(next) = state.tabs.get(&tab.id)
        && !Arc::ptr_eq(tab, next)
    {
        *tab = Arc::clone(next);
    }
}

fn refresh_entries(state: &BrowserState, entries: &mut [Entry]) {
    for entry in entries {
        match entry {
            Entry::Tab { tab, .. } => refresh_tab(state, tab),
            Entry::Split { tabs, .. } => {
                for tab in tabs {
                    refresh_tab(state, tab);
                }
            }
            Entry::Group { children, .. } => refresh_entries(state, children),
        }
    }
}

pub(super) fn has_sidebar_row(state: &BrowserState, tab: &Tab) -> bool {
    !tab.live.peek && !state.hidden_empty_card(tab) && (tab.live_item.is_none() || tab.is_pinned())
}

fn build_sections(
    state: &BrowserState,
    window: &str,
    profile: Option<&ardia_state::ProfileId>,
) -> Sections {
    let tabs = state.view_tabs(window, profile);
    let pinned_members = groups::pinned_group_members(&state.groups);
    let mut tiles = Vec::new();
    let mut pinned = Vec::new();
    let mut unpinned = Vec::new();
    for tab in tabs
        .into_iter()
        .filter(|t| has_sidebar_row(state, t))
        .cloned()
    {
        match &tab.pin {
            Some(pin) if pin.is_tile() => tiles.push(tab),
            Some(_) => pinned.push(tab),
            None if pinned_members.contains(&tab.id) => pinned.push(tab),
            None => unpinned.push(tab),
        }
    }
    Sections {
        pinned: build(state, &pinned),
        unpinned: build(state, &unpinned),
        tiles,
        generation: 0,
        structural_generation: 0,
        strip: Default::default(),
        profile: None,
    }
}

pub fn clearable(state: &BrowserState, window: &str) -> Vec<TabId> {
    clearable_in(&sections(state, window), state, window)
}

pub fn clearable_in(sections: &Sections, state: &BrowserState, window: &str) -> Vec<TabId> {
    let active = state.active_tab(window).map(|t| t.id.clone());
    sections
        .unpinned
        .iter()
        .flat_map(Entry::tab_ids)
        .filter(|id| Some(id) != active.as_ref())
        .filter(|id| state.tab(id.as_str()).is_some_and(|t| !t.live.audible))
        .collect()
}

pub fn entry_holds(entry: &Entry, tab: &TabId) -> bool {
    match entry {
        Entry::Tab { tab: t, .. } => &t.id == tab,
        Entry::Split { tabs, .. } => tabs.iter().any(|t| &t.id == tab),
        Entry::Group { group, .. } => group.tab_ids.contains(tab),
    }
}

thread_local! {
    static FOLDED_PIN_KEPT: std::cell::RefCell<Option<TabId>> = const { std::cell::RefCell::new(None) };
}

pub fn with_folded_pin_kept<R>(tab: Option<&TabId>, run: impl FnOnce() -> R) -> R {
    if tab.is_none() {
        return run();
    }
    struct Restore(Option<TabId>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FOLDED_PIN_KEPT.with(|kept| kept.replace(self.0.take()));
        }
    }
    let _restore = Restore(FOLDED_PIN_KEPT.with(|kept| kept.replace(tab.cloned())));
    run()
}

fn page_active(state: &BrowserState, window: &str, group: &TabGroup) -> Option<TabId> {
    FOLDED_PIN_KEPT
        .with(|kept| kept.borrow().clone())
        .filter(|tab| group.tab_ids.contains(tab))
        .or_else(|| {
            state
                .window(window)?
                .active_tab_ids
                .get(&group.profile_id)
                .cloned()
        })
}

pub(super) struct FoldedRows<'a> {
    active: Option<TabId>,
    shown: &'a [TabId],
}

impl<'a> FoldedRows<'a> {
    pub(super) fn new(state: &BrowserState, window: &str, group: &'a TabGroup) -> Self {
        Self {
            active: page_active(state, window, group),
            shown: group.shown_tab_ids.as_deref().unwrap_or_default(),
        }
    }

    pub(super) fn keeps(&self, child: &Entry) -> bool {
        let held = |id: &TabId| self.active.as_ref() == Some(id) || self.shown.contains(id);
        match child {
            Entry::Tab { tab, .. } => held(&tab.id),
            Entry::Split { tabs, .. } => tabs.iter().any(|t| held(&t.id)),
            Entry::Group { group, .. } => group.tab_ids.iter().any(held),
        }
    }

    pub(super) fn summary(&self, children: &[Entry]) -> (usize, bool) {
        let mut count = 0;
        let mut extra = false;
        for child in children {
            if let Entry::Group { children, .. } = child {
                let (nested, more) = self.summary(children);
                count += nested;
                extra |= more;
            } else if self.keeps(child) {
                count += 1;
                extra |= self
                    .active
                    .as_ref()
                    .is_none_or(|id| !entry_holds(child, id));
            }
        }
        (count, extra)
    }
}

pub(super) fn folded_height(count: usize) -> f32 {
    use ardia_theme::layout::sidebar;
    sidebar::row_height() * count as f32
        + sidebar::row_gap() * count.saturating_sub(1) as f32
        + members_pad_bottom(count)
}

pub fn head_gap(first: Option<&Entry>) -> f32 {
    if matches!(first, Some(Entry::Group { .. })) {
        ardia_theme::layout::sidebar::row_gap()
    } else {
        0.0
    }
}

pub fn members_pad_bottom(shown: usize) -> f32 {
    use ardia_theme::layout::sidebar;
    if shown > 0 {
        sidebar::GROUP_INSET - sidebar::GROUP_BORDER
    } else {
        0.0
    }
}

pub fn stack_height(heights: &[f32], first: Option<&Entry>) -> f32 {
    stack_metrics(heights.iter().copied(), first)
}

pub(super) fn stack_metrics(heights: impl Iterator<Item = f32>, first: Option<&Entry>) -> f32 {
    let mut count = 0;
    let height = heights.inspect(|_| count += 1).sum::<f32>();
    if count == 0 {
        return 0.0;
    }
    let gap = ardia_theme::layout::sidebar::row_gap();
    head_gap(first) + height + gap * (count - 1) as f32 + members_pad_bottom(count)
}

pub fn entry_height(state: &BrowserState, window: &str, entry: &Entry) -> f32 {
    use ardia_theme::layout::sidebar;
    match entry {
        Entry::Tab { .. } | Entry::Split { .. } => sidebar::row_height(),
        Entry::Group {
            group, children, ..
        } => {
            let body = if group.collapsed {
                folded_height(FoldedRows::new(state, window, group).summary(children).0)
            } else {
                stack_metrics(
                    children
                        .iter()
                        .map(|child| entry_height(state, window, child)),
                    children.first(),
                )
            };
            sidebar::GROUP_BORDER * 2.0 + sidebar::row_height() + body
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::actions::{Action, NewTab};
    use ardia_state::ids::IdGen;
    use ardia_state::model::TabPin;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use ardia_state::windows::WindowKind;

    struct World {
        state: BrowserState,
        ids: IdGen,
        now: i64,
    }

    impl World {
        fn new() -> World {
            World {
                state: BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 0),
                ids: IdGen::with_launch("model"),
                now: 1_000,
            }
        }

        fn act(&mut self, action: Action) -> ardia_state::Outcome {
            self.now += 1_000;
            self.state.apply(action, self.now, &self.ids).expect("acts")
        }
    }

    fn tab(world: &mut World, window: &ardia_state::WindowId, url: &str) -> TabId {
        world
            .act(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some(url.into()),
                    ..NewTab::default()
                },
            })
            .tab
            .expect("a tab")
    }

    #[test]
    fn detail_changes_refresh_rows_without_rebuilding_other_windows_or_list_geometry() {
        let mut world = World::new();
        let mut open = || {
            world
                .act(Action::OpenWindow {
                    kind: WindowKind::Main,
                    profile: None,
                    url: Some("https://a.example".into()),
                    frame: None,
                })
                .window
                .expect("a window")
        };
        let first = open();
        let second = open();
        let id = tab(&mut world, &first, "https://b.example");
        let before = shared_sections(&world.state, first.as_str());
        let other = shared_sections(&world.state, second.as_str());
        world.act(Action::UpdatePage {
            tab: id.clone(),
            update: ardia_state::actions::PageUpdate {
                title: Some("Changed".into()),
                progress: Some(0.42),
                loading: Some(true),
                audible: Some(true),
                ..Default::default()
            },
        });
        let after = shared_sections(&world.state, first.as_str());
        assert_eq!(before.structural_generation, after.structural_generation);
        assert_ne!(before.generation, after.generation);
        assert!(after.unpinned.iter().any(|entry| matches!(entry, Entry::Tab { tab, .. } if tab.id == id && tab.title == "Changed" && tab.live.audible)));
        assert!(Rc::ptr_eq(
            &other,
            &shared_sections(&world.state, second.as_str())
        ));
        world.act(Action::SetPin {
            tab: id.clone(),
            pin: Some(TabPin::TILE),
        });
        let pinned = shared_sections(&world.state, first.as_str());
        assert_ne!(pinned.structural_generation, after.structural_generation);
        assert_eq!(pinned.tiles[0].id, id);
    }

    #[test]
    fn empty_cards_leave_the_sidebar_and_strip_when_new_tab_opens_the_bar() {
        let mut world = World::new();
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            })
            .window
            .expect("a window");
        let card = tab(&mut world, &window, "");
        let listed = |w: &World| {
            let in_rows = shared_sections(&w.state, window.as_str())
                .unpinned
                .iter()
                .flat_map(Entry::tab_ids)
                .any(|id| id == card);
            let in_strip = crate::sidebar::strip_layout::strip_entries(&w.state, window.as_str())
                .into_iter()
                .flat_map(|e| match e {
                    crate::sidebar::strip_layout::Entry::Dock(ids) => ids,
                    crate::sidebar::strip_layout::Entry::Group { members, .. } => {
                        members.iter().flat_map(|m| m.tabs()).collect()
                    }
                    crate::sidebar::strip_layout::Entry::Member(m) => m.tabs(),
                })
                .any(|id| id == card);
            (in_rows, in_strip)
        };
        let setting = |w: &mut World, key: &str, value: serde_json::Value| {
            w.act(Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(key, value),
                from_sync: false,
            });
        };
        setting(&mut world, "newTabOpens", "page".into());
        assert_eq!(listed(&world), (true, true));
        setting(&mut world, "newTabOpens", "commandBar".into());
        assert_eq!(listed(&world), (false, false));
        setting(&mut world, "newTabOpens", "page".into());
        setting(&mut world, "minimalismMode", true.into());
        assert_eq!(listed(&world), (false, false));
    }

    #[test]
    fn a_blank_tab_a_page_opened_stays_listed_when_new_tab_opens_the_bar() {
        let mut world = World::new();
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://docs.example".into()),
                frame: None,
            })
            .window
            .expect("a window");
        world.act(Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
            from_sync: false,
        });
        let page = world
            .state
            .active_tab(window.as_str())
            .expect("the page")
            .id
            .clone();
        let popup = world
            .act(Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    opener: Some(page),
                    by_page: true,
                    ..NewTab::default()
                },
            })
            .tab
            .expect("a popup");
        let listed = world.state.tab(popup.as_str()).expect("listed").clone();
        assert!(listed.url.is_empty());
        assert!(!world.state.is_empty_card_tab(&listed));
        assert!(!world.state.hidden_empty_card(&listed));
        assert!(
            shared_sections(&world.state, window.as_str())
                .unpinned
                .iter()
                .flat_map(Entry::tab_ids)
                .any(|id| id == popup),
            "a page's popup is a real tab in the sidebar"
        );
        let card = tab(&mut world, &window, "");
        let card = world.state.tab(card.as_str()).expect("card").clone();
        assert!(world.state.hidden_empty_card(&card));
    }

    #[test]
    fn pinning_one_pane_of_a_split_pins_its_whole_row() {
        let mut world = World::new();
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            })
            .window
            .expect("a window");
        let b = tab(&mut world, &window, "https://b.example");
        let c = tab(&mut world, &window, "https://c.example");
        let d = tab(&mut world, &window, "https://d.example");
        world.act(Action::SplitTabs {
            tabs: vec![b.clone(), c.clone(), d.clone()],
            orientation: ardia_state::model::Orientation::Horizontal,
        });
        world.act(Action::PinTabs {
            tabs: vec![d.clone()],
            pin: Some(TabPin::Row),
        });
        assert_eq!(
            world.state.split_of(b.as_str()).map(|s| s.pane_count()),
            Some(3)
        );
        for id in [&b, &c, &d] {
            assert_eq!(world.state.tabs[id].pin, Some(TabPin::Row), "{id:?}");
        }
        let sections = sections(&world.state, window.as_str());
        let pinned_splits: Vec<Vec<TabId>> = sections
            .pinned
            .iter()
            .filter(|e| matches!(e, Entry::Split { .. }))
            .map(Entry::tab_ids)
            .collect();
        assert_eq!(pinned_splits, vec![vec![b.clone(), c.clone(), d.clone()]]);
        assert!(
            !sections
                .unpinned
                .iter()
                .any(|e| e.tab_ids().iter().any(|t| [&b, &c, &d].contains(&t)))
        );
        let all = sections.ordered_tabs();
        for id in [&b, &c, &d] {
            assert_eq!(all.iter().filter(|t| *t == id).count(), 1, "{id:?}");
        }
    }

    #[test]
    fn sections_split_tiles_pins_groups_and_rows() {
        let mut world = World::new();
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            })
            .window
            .expect("a window");
        let b = tab(&mut world, &window, "https://b.example");
        let c = tab(&mut world, &window, "https://c.example");
        let d = tab(&mut world, &window, "https://d.example");
        let e = tab(&mut world, &window, "https://e.example");
        let f = tab(&mut world, &window, "https://f.example");
        world.act(Action::SetPin {
            tab: b.clone(),
            pin: Some(TabPin::TILE),
        });
        world.act(Action::CreateGroup {
            tabs: vec![c.clone(), d.clone()],
            name: "Work".into(),
        });
        world.act(Action::SplitTabs {
            tabs: vec![e.clone(), f.clone()],
            orientation: ardia_state::model::Orientation::Horizontal,
        });
        let sections = sections(&world.state, window.as_str());
        assert_eq!(sections.tiles.len(), 1);
        assert_eq!(sections.tiles[0].id, b);
        assert!(sections.pinned.is_empty());
        let groups: Vec<&Entry> = sections
            .unpinned
            .iter()
            .filter(|e| matches!(e, Entry::Group { .. }))
            .collect();
        assert_eq!(groups.len(), 1);
        if let Entry::Group {
            count, children, ..
        } = groups[0]
        {
            assert!(*count >= 1);
            assert!(!children.is_empty());
        }
        let splits = sections
            .unpinned
            .iter()
            .filter(|e| matches!(e, Entry::Split { tabs, .. } if tabs.len() == 2))
            .count();
        assert_eq!(splits, 1);
        let all = sections.ordered_tabs();
        assert_eq!(all.iter().filter(|id| **id == c).count(), 1);
        assert!(all.contains(&e) && all.contains(&d) && all.contains(&f));
    }

    #[test]
    fn an_open_live_folder_item_stays_out_of_the_tab_list() {
        let mut world = World::new();
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            })
            .window
            .expect("a window");
        let item = tab(&mut world, &window, "https://github.com/o/r/pull/1");
        world.act(Action::SetTabLiveItem {
            tab: item.clone(),
            live_item: Some(ardia_state::model::LiveItem {
                folder_id: "lf".into(),
                item_id: "1".into(),
                completed: false,
            }),
            home: None,
        });
        let sections = sections(&world.state, window.as_str());
        assert!(!sections.ordered_tabs().contains(&item));
        assert_eq!(sections.unpinned.len(), 1);
    }

    #[test]
    fn clearing_keeps_the_selected_and_audible_tabs() {
        let mut world = World::new();
        let window = world
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: None,
                url: Some("https://a.example".into()),
                frame: None,
            })
            .window
            .expect("a window");
        let b = tab(&mut world, &window, "https://b.example");
        let c = tab(&mut world, &window, "https://c.example");
        world.act(Action::UpdatePage {
            tab: b.clone(),
            update: ardia_state::PageUpdate {
                audible: Some(true),
                ..Default::default()
            },
        });
        let ids = clearable(&world.state, window.as_str());
        assert!(!ids.contains(&b));
        assert!(!ids.contains(&c));
        assert_eq!(ids.len(), 1);
    }
}
