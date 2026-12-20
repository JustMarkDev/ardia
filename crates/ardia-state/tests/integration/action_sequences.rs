use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, GroupPatch, NewTab, PageUpdate};
use ardia_state::ids::{GroupId, ProfileId, SplitId, TabId, WindowId};
use ardia_state::model::{Orientation, PageKind, TabPin};
use ardia_state::saved_layout::{
    LayoutFolder, LayoutGroup, LayoutPin, LayoutSlot, LayoutSplit, LayoutTab, SavedLayout,
};
use ardia_state::settings::{AfterClosingTab, NewTabPosition, SettingsPatch};
use ardia_state::splits::{PaneDirection, SplitSide};
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use proptest::prelude::*;

#[derive(Clone, Debug)]
enum Op {
    OpenWindow(u8, bool),
    CloseWindow(u8),
    FocusWindow(u8),
    NewTab(u8, bool, Option<u8>, bool),
    Activate(u8),
    Close(Vec<u8>, bool),
    Reopen(Option<u8>),
    Move(u8, u8, u8),
    MoveTabs(u8, Vec<u8>, Option<u8>),
    Pin(u8, u8),
    Navigate(u8),
    Commit(u8, bool),
    Sleep(u8),
    Duplicate(u8),
    Clear(u8),
    Undo(u8),
    Group(Vec<u8>),
    AddToGroup(u8, u8),
    Ungroup(u8),
    LeaveGroups(u8),
    CloseGroup(u8),
    PinGroup(u8, bool),
    Split(Vec<u8>, bool),
    MoveGroup(u8, Option<u8>, bool, Option<u8>),
    TileFolder(Vec<u8>, u8, Option<u8>),
    SplitPane(u8, u8),
    RemovePane(u8),
    Unsplit(u8),
    Swap(u8, u8),
    MovePane(u8, u8),
    FocusPane(u8, bool),
    Flip(u8),
    Resize(u8, u8),
    CreateProfile,
    SwitchProfile(u8, u8),
    DeleteProfile(u8),
    Settings(u8),
    Peek(u8),
    ClosePeek(u8),
    PromotePeek(u8),
    PromoteLittle(u8),
    Cycle(u8, bool),
    SelectAt(u8, Option<u8>),
    LastWindow,
    PinnedUrl(u8, bool),
    Download(u8, u8, u8),
    ClearDownloads(Option<u8>),
    ForgetTabs(Vec<u8>),
    TearOff(Vec<u8>),
    MoveGroupToProfile(u8, u8, bool),
    Tidy(u8),
    DuplicateGroup(u8),
    DeleteGroup(u8),
    ClearRecentlyClosed(Option<u8>),
    SplitLinkTab(u8, u8),
    RestoreLayout(u8, u8, bool),
    RestoreCrafted(u8, Box<Crafted>, bool),
}

type CraftedTab = (u8, Option<u8>, Option<u8>, Option<u8>, bool);
type CraftedSplit = (bool, Vec<(u8, Option<u8>)>);

#[derive(Clone, Debug)]
struct Crafted {
    tabs: Vec<CraftedTab>,
    groups: Vec<(Option<u8>, bool, bool)>,
    folders: u8,
    splits: Vec<CraftedSplit>,
    active: Option<u8>,
    wild: bool,
}

fn crafted() -> impl Strategy<Value = Crafted> {
    let n = 0u8..8;
    let maybe = || proptest::option::of(0u8..8);
    (
        proptest::collection::vec((0u8..3, maybe(), maybe(), maybe(), any::<bool>()), 0..7),
        proptest::collection::vec((maybe(), any::<bool>(), any::<bool>()), 0..4),
        0u8..3,
        proptest::collection::vec(
            (
                any::<bool>(),
                proptest::collection::vec((n.clone(), maybe()), 1..4),
            ),
            0..3,
        ),
        proptest::option::of(n),
        proptest::bool::weighted(0.2),
    )
        .prop_map(|(tabs, groups, folders, splits, active, wild)| Crafted {
            tabs,
            groups,
            folders,
            splits,
            active,
            wild,
        })
}

fn crafted_layout(spec: &Crafted, pin_keys: &[String]) -> SavedLayout {
    let layout = crafted_layout_as_drawn(spec, pin_keys);
    if spec.wild || layout.tabs.is_empty() {
        return layout;
    }
    tamed(layout)
}

fn tamed(mut layout: SavedLayout) -> SavedLayout {
    let tabs = layout.tabs.len();
    let groups = layout.groups.len();
    let folders = layout.folders.len();
    for (i, group) in layout.groups.iter_mut().enumerate() {
        group.parent = group.parent.filter(|_| i > 0).map(|p| p % i);
    }
    for tab in &mut layout.tabs {
        tab.group = tab.group.filter(|_| groups > 0).map(|g| g % groups);
        if tab.group.is_some() {
            tab.pin = None;
        }
        tab.folder = tab
            .folder
            .filter(|_| folders > 0 && tab.pin == Some(LayoutPin::Tile))
            .map(|f| f % folders);
    }
    for split in &mut layout.splits {
        for slot in &mut split.slots {
            match slot {
                LayoutSlot::Pane { tab, .. } => *tab %= tabs,
                LayoutSlot::Stack { stack, .. } => {
                    stack[0] %= tabs;
                    stack[1] %= tabs;
                }
            }
        }
    }
    layout.active = layout.active.map(|a| a % tabs);
    layout
}

fn crafted_layout_as_drawn(spec: &Crafted, pin_keys: &[String]) -> SavedLayout {
    SavedLayout {
        tabs: spec
            .tabs
            .iter()
            .enumerate()
            .map(|(i, (pin, group, folder, key, muted))| LayoutTab {
                url: SITES[i % SITES.len()].to_owned(),
                title: format!("Crafted {i}"),
                pin: [None, Some(LayoutPin::Tile), Some(LayoutPin::Row)][usize::from(*pin)],
                pin_key: key.and_then(|k| pin_keys.get(usize::from(k)).cloned()),
                muted: *muted,
                group: group.map(usize::from),
                folder: folder.map(usize::from),
                ..LayoutTab::default()
            })
            .collect(),
        groups: spec
            .groups
            .iter()
            .enumerate()
            .map(|(i, (parent, pinned, collapsed))| LayoutGroup {
                name: format!("Group {i}"),
                parent: parent.map(usize::from),
                pinned: *pinned,
                collapsed: *collapsed,
                ..LayoutGroup::default()
            })
            .collect(),
        folders: (0..spec.folders)
            .map(|i| LayoutFolder {
                id: None,
                name: format!("Folder {i}"),
            })
            .collect(),
        splits: spec
            .splits
            .iter()
            .map(|(vertical, slots)| LayoutSplit {
                id: None,
                orientation: if *vertical {
                    Orientation::Vertical
                } else {
                    Orientation::Horizontal
                },
                slots: slots
                    .iter()
                    .map(|(a, b)| match b {
                        Some(b) => LayoutSlot::Stack {
                            size: 0.5,
                            stack: [usize::from(*a), usize::from(*b)],
                            stack_sizes: [0.5, 0.5],
                        },
                        None => LayoutSlot::Pane {
                            size: 0.5,
                            tab: usize::from(*a),
                        },
                    })
                    .collect(),
            })
            .collect(),
        active: spec.active.map(usize::from),
        ..SavedLayout::default()
    }
}

fn op() -> impl Strategy<Value = Op> {
    let n = any::<u8>();
    prop_oneof![
        3 => (0u8..3, any::<bool>()).prop_map(|(k, url)| Op::OpenWindow(k, url)),
        1 => n.prop_map(Op::CloseWindow),
        1 => n.prop_map(Op::FocusWindow),
        8 => (n, any::<bool>(), proptest::option::of(n), any::<bool>()).prop_map(|(w, url, opener, bg)| Op::NewTab(w, url, opener, bg)),
        4 => n.prop_map(Op::Activate),
        4 => (proptest::collection::vec(n, 1..4), any::<bool>()).prop_map(|(t, last)| Op::Close(t, last)),
        2 => proptest::option::of(n).prop_map(Op::Reopen),
        2 => (n, n, n).prop_map(|(t, w, i)| Op::Move(t, w, i)),
        2 => (n, proptest::collection::vec(0u8..6, 1..5), proptest::option::of(n)).prop_map(|(w, ts, b)| Op::MoveTabs(w, ts, b)),
        2 => (n, 0u8..3).prop_map(|(t, p)| Op::Pin(t, p)),
        2 => n.prop_map(Op::Navigate),
        2 => (n, any::<bool>()).prop_map(|(t, audible)| Op::Commit(t, audible)),
        1 => n.prop_map(Op::Sleep),
        1 => n.prop_map(Op::Duplicate),
        1 => n.prop_map(Op::Clear),
        1 => n.prop_map(Op::Undo),
        2 => proptest::collection::vec(n, 1..4).prop_map(Op::Group),
        1 => (n, n).prop_map(|(g, t)| Op::AddToGroup(g, t)),
        1 => n.prop_map(Op::Ungroup),
        1 => n.prop_map(Op::LeaveGroups),
        1 => n.prop_map(Op::CloseGroup),
        1 => (n, any::<bool>()).prop_map(|(g, on)| Op::PinGroup(g, on)),
        2 => (proptest::collection::vec(n, 2..5), any::<bool>()).prop_map(|(t, h)| Op::Split(t, h)),
        2 => (n, proptest::option::of(n), any::<bool>(), proptest::option::of(n)).prop_map(|(g, b, pin, parent)| Op::MoveGroup(g, b, pin, parent)),
        2 => (proptest::collection::vec(n, 1..3), n, proptest::option::of(n)).prop_map(|(t, onto, b)| Op::TileFolder(t, onto, b)),
        2 => (n, 0u8..4).prop_map(|(w, side)| Op::SplitPane(w, side)),
        1 => n.prop_map(Op::RemovePane),
        1 => n.prop_map(Op::Unsplit),
        1 => (n, n).prop_map(|(a, b)| Op::Swap(a, b)),
        1 => (n, 0u8..4).prop_map(|(t, d)| Op::MovePane(t, d)),
        1 => (n, any::<bool>()).prop_map(|(w, f)| Op::FocusPane(w, f)),
        1 => n.prop_map(Op::Flip),
        1 => (n, n).prop_map(|(s, r)| Op::Resize(s, r)),
        1 => Just(Op::CreateProfile),
        2 => (n, n).prop_map(|(w, p)| Op::SwitchProfile(w, p)),
        1 => n.prop_map(Op::DeleteProfile),
        1 => n.prop_map(Op::Settings),
        1 => n.prop_map(Op::Peek),
        1 => n.prop_map(Op::ClosePeek),
        1 => n.prop_map(Op::PromotePeek),
        1 => n.prop_map(Op::PromoteLittle),
        1 => (n, any::<bool>()).prop_map(|(w, f)| Op::Cycle(w, f)),
        1 => (n, proptest::option::of(n)).prop_map(|(w, i)| Op::SelectAt(w, i)),
        1 => Just(Op::LastWindow),
        1 => (n, any::<bool>()).prop_map(|(t, typed)| Op::PinnedUrl(t, typed)),
        2 => (n, n, 0u8..4).prop_map(|(id, w, st)| Op::Download(id, w, st)),
        1 => proptest::option::of(n).prop_map(Op::ClearDownloads),
        1 => proptest::collection::vec(n, 1..3).prop_map(Op::ForgetTabs),
        1 => proptest::collection::vec(n, 1..3).prop_map(Op::TearOff),
        1 => (n, n, any::<bool>()).prop_map(|(g, p, bg)| Op::MoveGroupToProfile(g, p, bg)),
        1 => n.prop_map(Op::Tidy),
        1 => n.prop_map(Op::DuplicateGroup),
        1 => n.prop_map(Op::DeleteGroup),
        1 => proptest::option::of(n).prop_map(Op::ClearRecentlyClosed),
        1 => (n, n).prop_map(|(t, p)| Op::SplitLinkTab(t, p)),
        2 => (n, n, any::<bool>()).prop_map(|(from, to, close)| Op::RestoreLayout(from, to, close)),
        2 => (n, crafted(), any::<bool>()).prop_map(|(to, spec, close)| Op::RestoreCrafted(to, Box::new(spec), close)),
    ]
}

fn pick<T: Clone>(list: &[T], i: u8) -> Option<T> {
    (!list.is_empty()).then(|| list[usize::from(i) % list.len()].clone())
}

struct Pools {
    windows: Vec<WindowId>,
    tabs: Vec<TabId>,
    groups: Vec<GroupId>,
    splits: Vec<SplitId>,
    profiles: Vec<ProfileId>,
}

fn pools(s: &BrowserState) -> Pools {
    Pools {
        windows: s
            .window_order
            .iter()
            .chain(s.windows.keys())
            .fold(Vec::new(), |mut acc, w| {
                if !acc.contains(w) {
                    acc.push(w.clone());
                }
                acc
            }),
        tabs: s.tabs.keys().cloned().collect(),
        groups: s.groups.keys().cloned().collect(),
        splits: s.splits.keys().cloned().collect(),
        profiles: s.profile_order.iter().cloned().collect(),
    }
}

const SITES: [&str; 6] = [
    "a.com",
    "b.org",
    "c.dev",
    "search words",
    "localhost:8080/x",
    "https://d.io/path?q=1",
];

fn action(s: &BrowserState, op: &Op) -> Option<Action> {
    let p = pools(s);
    let tab = |i: &u8| pick(&p.tabs, *i);
    let window = |i: &u8| pick(&p.windows, *i);
    Some(match op {
        Op::OpenWindow(kind, url) => Action::OpenWindow {
            kind: [
                WindowKind::Main,
                WindowKind::Incognito,
                WindowKind::LittleArdia,
            ][usize::from(*kind)],
            profile: None,
            url: url.then(|| SITES[usize::from(*kind) % SITES.len()].to_owned()),
            frame: None,
        },
        Op::CloseWindow(w) => Action::CloseWindow { window: window(w)? },
        Op::FocusWindow(w) => Action::FocusWindow { window: window(w)? },
        Op::NewTab(w, url, opener, background) => Action::NewTab {
            window: window(w)?,
            tab: NewTab {
                url: url.then(|| SITES[usize::from(*w) % SITES.len()].to_owned()),
                opener: opener.as_ref().and_then(tab),
                background: *background,
                ..NewTab::default()
            },
        },
        Op::Activate(t) => Action::ActivateTab { tab: tab(t)? },
        Op::Close(ts, last) => Action::CloseTabs {
            tabs: ts.iter().filter_map(tab).collect(),
            last_closes_window: *last,
        },
        Op::Reopen(w) => Action::ReopenClosed {
            window: w.as_ref().and_then(window),
        },
        Op::Move(t, w, i) => Action::MoveTab {
            tab: tab(t)?,
            window: window(w)?,
            index: usize::from(*i) % 8,
        },
        Op::MoveTabs(w, ts, before) => {
            let window = window(w)?;
            let listed = &s.windows[&window].tab_ids;
            Action::MoveTabs {
                tabs: ts.iter().filter_map(|i| pick(listed, *i)).collect(),
                before: before.and_then(|i| pick(listed, i)),
                window,
            }
        }
        Op::Pin(t, kind) => Action::SetPin {
            tab: tab(t)?,
            pin: [None, Some(TabPin::TILE), Some(TabPin::Row)][usize::from(*kind)].clone(),
        },
        Op::Navigate(t) => Action::Navigate {
            tab: tab(t)?,
            input: SITES[usize::from(*t) % SITES.len()].to_owned(),
        },
        Op::Commit(t, audible) => Action::UpdatePage {
            tab: tab(t)?,
            update: PageUpdate {
                url: Some(format!("https://commit{}.com/", t % 5)),
                title: Some(format!("Page {t}")),
                audible: Some(*audible),
                loading: Some(false),
                ..PageUpdate::default()
            },
        },
        Op::Sleep(t) => Action::SleepTabs {
            tabs: vec![tab(t)?],
        },
        Op::Duplicate(t) => Action::DuplicateTab {
            tab: tab(t)?,
            background: false,
        },
        Op::Clear(w) => Action::ClearUnpinned { window: window(w)? },
        Op::Undo(w) => Action::UndoClear { window: window(w)? },
        Op::Group(ts) => Action::CreateGroup {
            tabs: ts.iter().filter_map(tab).collect(),
            name: "G".into(),
        },
        Op::MoveGroup(g, before, pinned, parent) => Action::MoveGroup {
            group: pick(&p.groups, *g)?,
            before: before.as_ref().and_then(tab),
            pinned: *pinned,
            parent: parent.and_then(|i| pick(&p.groups, i)),
        },
        Op::TileFolder(ts, onto, before) => Action::AddToTileFolder {
            tabs: ts.iter().filter_map(tab).collect(),
            onto: tab(onto)?,
            before: before.as_ref().and_then(tab),
        },
        Op::AddToGroup(g, t) => Action::AddToGroup {
            group: pick(&p.groups, *g)?,
            tabs: vec![tab(t)?],
        },
        Op::Ungroup(g) => Action::Ungroup {
            group: pick(&p.groups, *g)?,
        },
        Op::LeaveGroups(t) => Action::RemoveFromGroups {
            tabs: vec![tab(t)?],
        },
        Op::CloseGroup(g) => Action::CloseGroup {
            group: pick(&p.groups, *g)?,
        },
        Op::PinGroup(g, on) => Action::UpdateGroup {
            group: pick(&p.groups, *g)?,
            patch: GroupPatch {
                pinned: Some(*on),
                collapsed: Some(!*on),
                ..GroupPatch::default()
            },
        },
        Op::Split(ts, horizontal) => Action::SplitTabs {
            tabs: ts.iter().filter_map(tab).collect(),
            orientation: if *horizontal {
                Orientation::Horizontal
            } else {
                Orientation::Vertical
            },
        },
        Op::SplitPane(w, side) => Action::OpenSplitPane {
            window: window(w)?,
            side: SplitSide::ALL[usize::from(*side)],
            url: Some("pane.com".into()),
        },
        Op::RemovePane(t) => Action::RemoveFromSplit { tab: tab(t)? },
        Op::Unsplit(sp) => Action::Unsplit {
            split: pick(&p.splits, *sp)?,
        },
        Op::Swap(a, b) => Action::SwapPanes {
            a: tab(a)?,
            b: tab(b)?,
        },
        Op::MovePane(t, d) => Action::MovePane {
            tab: tab(t)?,
            direction: PaneDirection::ALL[usize::from(*d)],
        },
        Op::FocusPane(w, forward) => Action::FocusPane {
            window: window(w)?,
            delta: if *forward { 1 } else { -1 },
        },
        Op::Flip(sp) => Action::FlipSplit {
            split: pick(&p.splits, *sp)?,
        },
        Op::Resize(sp, r) => {
            let split = pick(&p.splits, *sp)?;
            let slots = s.splits[&split].slots.len();
            Action::ResizeSplit {
                split,
                sizes: (0..slots)
                    .map(|i| 1.0 + f64::from(*r % 7) * i as f64)
                    .collect(),
            }
        }
        Op::CreateProfile => Action::CreateProfile {
            name: format!("P{}", p.profiles.len()),
            color: None,
            icon: None,
        },
        Op::SwitchProfile(w, pr) => Action::SwitchProfile {
            window: window(w)?,
            profile: pick(&p.profiles, *pr)?,
        },
        Op::DeleteProfile(pr) => Action::DeleteProfile {
            profile: pick(&p.profiles, *pr)?,
        },
        Op::Settings(k) => Action::UpdateSettings {
            patch: match k % 7 {
                0 => SettingsPatch::new().set(
                    "newTabPosition",
                    NewTabPosition::ALL[usize::from(*k) / 7 % 3],
                ),
                1 => SettingsPatch::new().set(
                    "afterClosingTab",
                    AfterClosingTab::ALL[usize::from(*k) / 7 % 3],
                ),
                2 => SettingsPatch::new().set("autoHideTabs", k % 10 < 5),
                3 => SettingsPatch::new().set("pinnedTabsReopenAtPinnedUrl", k % 10 < 5),
                4 => SettingsPatch::new().set("shareTabsAcrossWindows", k % 10 < 5),
                5 => SettingsPatch::new().set("cmdClickCreatesTabGroup", k % 10 < 5),
                _ => SettingsPatch::new().set("restoreSession", k % 10 < 5),
            },
            from_sync: k % 7 == 0,
        },
        Op::Peek(w) => Action::OpenPeek {
            window: window(w)?,
            url: "peek.com".into(),
            source: (w % 3 == 0).then(|| tab(w)).flatten(),
        },
        Op::ClosePeek(w) => Action::ClosePeek { window: window(w)? },
        Op::PromotePeek(w) => Action::PromotePeek { window: window(w)? },
        Op::PromoteLittle(w) => Action::PromoteLittleArdia { window: window(w)? },
        Op::Cycle(w, forward) => Action::CycleTab {
            window: window(w)?,
            delta: if *forward { 1 } else { -1 },
        },
        Op::SelectAt(w, i) => Action::SelectTabAt {
            window: window(w)?,
            index: i.map(usize::from),
        },
        Op::LastWindow => Action::OpenLastWindowOrNew,
        Op::PinnedUrl(t, typed) => Action::SetPinnedUrl {
            tab: tab(t)?,
            url: typed.then(|| format!("https://home{}.com/", t % 3)),
        },
        Op::Download(id, w, st) => {
            let shown = &s.windows[&window(w)?];
            let incognito = shown.kind == WindowKind::Incognito;
            let profile = if incognito {
                s.engine_profile(&shown.profile_id.incognito_original())
            } else {
                s.engine_profile(&shown.profile_id)
            };
            let state = ["downloading", "finished", "failed", "cancelled"][usize::from(*st)];
            Action::UpsertDownload {
                download: Box::new(
                    serde_json::from_value(serde_json::json!({
                        "id": format!("d{}", id % 6),
                        "url": "https://dl.example/f",
                        "path": format!("/tmp/f{}", id % 6),
                        "state": state,
                        "profile": profile,
                        "offTheRecord": incognito,
                    }))
                    .unwrap(),
                ),
            }
        }
        Op::ClearDownloads(w) => Action::ClearDownloads {
            window: w.as_ref().and_then(window),
        },
        Op::ForgetTabs(ts) => Action::ForgetTabs {
            tabs: ts.iter().filter_map(tab).collect(),
        },
        Op::TearOff(ts) => Action::TearOffTabs {
            tabs: ts.iter().filter_map(tab).collect(),
            frame: None,
        },
        Op::MoveGroupToProfile(g, pr, background) => Action::MoveGroupToProfile {
            group: pick(&p.groups, *g)?,
            profile: pick(&p.profiles, *pr)?,
            background: *background,
            place: None,
        },
        Op::Tidy(w) => Action::TidyTabs {
            window: window(w)?,
            profile: None,
        },
        Op::DuplicateGroup(g) => Action::DuplicateGroup {
            group: pick(&p.groups, *g)?,
        },
        Op::DeleteGroup(g) => Action::DeleteGroup {
            group: pick(&p.groups, *g)?,
        },
        Op::ClearRecentlyClosed(w) => Action::ClearRecentlyClosed {
            window: w.as_ref().and_then(window),
        },
        Op::SplitLinkTab(t, page) => Action::SplitLinkTab {
            tab: tab(t)?,
            page: tab(page)?,
        },
        Op::RestoreLayout(from, to, close_others) => Action::RestoreLayout {
            window: window(to)?,
            layout: Box::new(SavedLayout::of(s, &window(from)?, None)?),
            close_others: *close_others,
        },
        Op::RestoreCrafted(to, spec, close_others) => {
            let window = window(to)?;
            let pin_keys: Vec<String> = s
                .windows
                .get(&window)?
                .tab_ids
                .iter()
                .filter_map(|id| s.tabs.get(id))
                .map(|t| t.pin_key().to_owned())
                .collect();
            Action::RestoreLayout {
                window,
                layout: Box::new(crafted_layout(spec, &pin_keys)),
                close_others: *close_others,
            }
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("ARDIA_STATE_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(400), max_shrink_iters: 4000, ..ProptestConfig::default() })]

    #[test]
    fn any_sequence_of_actions_keeps_the_state_consistent(ops in proptest::collection::vec(op(), 1..90)) {
        let mut w = World::new();
        w.open();
        for (step, op) in ops.iter().enumerate() {
            let Some(action) = action(&w.state, op) else { continue };
            let before = w.state.session_json();
            let shown = format!("{action:?}");
            let held = step.is_multiple_of(2).then(|| {
                let tabs: Vec<_> = w.state.tabs.iter().map(|(id, tab)| (id.clone(), (**tab).clone())).collect();
                (w.state.clone(), tabs)
            });
            let restored_into = match &action {
                Action::RestoreLayout { window, .. } if matches!(op, Op::RestoreCrafted(..)) && !has_split_unpinned_group(&w.state, window) => Some(window.clone()),
                _ => None,
            };
            match w.try_act(action) {
                Ok(_) => {
                    check_invariants(&w.state);
                    if let Some(window) = restored_into
                        && !has_split_across_groups(&w.state, &window)
                        && !has_multiple_splits_with_loose_and_grouped_panes(&w.state, &window)
                    {
                        prop_assert!(!has_split_unpinned_group(&w.state, &window), "{} cut a group in two", shown);
                    }
                }
                Err(_) => prop_assert_eq!(&w.state.session_json(), &before, "{} failed but changed the state", shown),
            }
            if let Some((held, tabs)) = held {
                prop_assert_eq!(&held.session_json(), &before, "{} changed a snapshot taken before it", shown);
                prop_assert!(
                    held.tabs.iter().map(|(id, tab)| (id, &**tab)).eq(tabs.iter().map(|(id, tab)| (id, tab))),
                    "{} changed a tab in a snapshot taken before it", shown
                );
            }
        }
        let once = reloaded(&w.state, w.now + 1);
        check_invariants(&once);
        let twice = reloaded(&once, w.now + 1);
        prop_assert_eq!(once.session_json(), twice.session_json());
    }
}

fn layout_shape(mut layout: SavedLayout) -> SavedLayout {
    layout.window = None;
    layout.profile = None;
    for tab in &mut layout.tabs {
        tab.id = None;
        tab.pin_key = None;
        tab.profile = None;
    }
    for group in &mut layout.groups {
        group.id = None;
    }
    for folder in &mut layout.folders {
        folder.id = None;
    }
    for split in &mut layout.splits {
        split.id = None;
    }
    layout
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("ARDIA_STATE_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(200), max_shrink_iters: 4000, ..ProptestConfig::default() })]

    #[test]
    fn any_window_s_layout_restores_into_a_new_window_unchanged(ops in proptest::collection::vec(op(), 1..60)) {
        restores_each_window_unchanged(&ops)?;
    }
}

fn restores_each_window_unchanged(ops: &[Op]) -> Result<(), TestCaseError> {
    let mut w = World::new();
    w.open();
    for op in ops
        .iter()
        .filter(|op| !matches!(op, Op::RestoreCrafted(..)))
    {
        if let Some(action) = action(&w.state, op) {
            let _ = w.try_act(action);
        }
    }
    let windows: Vec<WindowId> = w
        .state
        .window_order
        .iter()
        .filter(|id| w.state.windows[*id].kind == WindowKind::Main)
        .cloned()
        .collect();
    for from in windows {
        let Some(profile) = w.state.windows.get(&from).map(|win| win.profile_id.clone()) else {
            continue;
        };
        let to = w
            .act(Action::OpenWindow {
                kind: WindowKind::Main,
                profile: Some(profile),
                url: None,
                frame: None,
            })
            .window
            .expect("a window");
        let Some(saved) = SavedLayout::of(&w.state, &from, None) else {
            continue;
        };
        let split_unpinned_group = has_split_unpinned_group(&w.state, &from);
        if saved.tabs.is_empty() {
            continue;
        }
        let shown = format!("{saved:?}");
        let restored = w.try_act(Action::RestoreLayout {
            window: to.clone(),
            layout: Box::new(saved.clone()),
            close_others: true,
        });
        prop_assert!(restored.is_ok(), "{:?} refused {}", restored, shown);
        check_invariants(&w.state);
        let mut read =
            SavedLayout::of(&w.state, &to, saved.profile.as_ref()).expect("the new window");
        for (now, was) in read.tabs.iter_mut().zip(&saved.tabs) {
            let live = now.id.as_ref().is_some_and(|id| {
                !matches!(
                    w.state.tabs[id].page.kind,
                    PageKind::Idle | PageKind::Asleep
                )
            });
            if live {
                now.url = was.url.clone();
                now.title = was.title.clone();
                now.favicon = was.favicon.clone();
            }
            if was.url.is_empty() {
                now.pinned_url = was.pinned_url.clone();
            }
        }
        if !split_unpinned_group {
            prop_assert_eq!(layout_shape(read), layout_shape(saved));
        }
    }
    Ok(())
}

fn has_split_across_groups(state: &BrowserState, window: &WindowId) -> bool {
    state
        .splits
        .values()
        .filter(|s| s.window_id == *window)
        .any(|s| {
            let panes = s.tab_ids();
            let mut groups = panes.iter().filter_map(|id| state.group_of(id.as_str()));
            groups
                .next()
                .is_some_and(|first| groups.any(|g| g.id != first.id))
        })
}

fn has_multiple_splits_with_loose_and_grouped_panes(
    state: &BrowserState,
    window: &WindowId,
) -> bool {
    state
        .splits
        .values()
        .filter(|s| s.window_id == *window)
        .filter(|s| {
            let panes = s.tab_ids();
            let grouped = |id: &TabId| state.group_of(id.as_str()).is_some();
            panes.iter().any(grouped) && !panes.iter().all(grouped)
        })
        .nth(1)
        .is_some()
}

fn has_split_unpinned_group(state: &BrowserState, window: &WindowId) -> bool {
    let order = &state.windows[window].tab_ids;
    state
        .groups
        .values()
        .filter(|g| g.window_id == *window && !g.pinned)
        .any(|g| {
            let mut spots: Vec<usize> = g
                .tab_ids
                .iter()
                .filter_map(|t| order.iter().position(|o| o == t))
                .collect();
            spots.sort_unstable();
            match (spots.first(), spots.last()) {
                (Some(first), Some(last)) => last - first + 1 != spots.len(),
                _ => false,
            }
        })
}

fn replay(ops: &[Op]) {
    let mut w = World::new();
    w.open();
    for op in ops {
        let Some(action) = action(&w.state, op) else {
            continue;
        };
        if w.try_act(action).is_ok() {
            check_invariants(&w.state);
        }
    }
}

#[test]
fn a_pinned_group_tab_keeps_its_pinned_url_when_its_window_s_layout_is_restored() {
    use Op::*;
    restores_each_window_unchanged(&[
        Pin(0, 2),
        Group(vec![0]),
        Close(vec![0], false),
        OpenWindow(0, false),
        Navigate(28),
        SplitPane(0, 0),
        NewTab(0, false, None, false),
        NewTab(0, false, None, false),
        Pin(241, 0),
    ])
    .unwrap();
}

#[test]
fn moving_a_split_group_to_another_profile_keeps_its_panes_unpinned() {
    use Op::*;
    let mut w = World::new();
    w.open();
    for op in [
        CloseWindow(0),
        OpenWindow(2, false),
        OpenWindow(2, false),
        CreateProfile,
        Close(vec![0], false),
        OpenWindow(2, false),
        Move(158, 89, 0),
        Pin(90, 2),
        Group(vec![55]),
        Split(vec![187, 48], false),
    ] {
        w.act(action(&w.state, &op).expect("setup action"));
        check_invariants(&w.state);
    }
    let move_group = action(&w.state, &MoveGroupToProfile(0, 31, false)).expect("profile move");
    let moved = w.act(move_group).group.expect("the moved group");
    check_invariants(&w.state);
    let panes = &w.state.groups[&moved].tab_ids;
    assert_eq!(panes.len(), 2);
    let split = w
        .state
        .split_of(panes[0].as_str())
        .expect("the moved split");
    assert_eq!(&split.tab_ids(), panes);
}

#[test]
fn forgetting_a_tab_after_duplicating_a_pinned_automatic_group_keeps_pins_on_top() {
    use Op::*;
    replay(&[
        Settings(5),
        Close(vec![0], true),
        OpenWindow(0, false),
        NewTab(0, false, Some(0), true),
        OpenWindow(1, false),
        MoveGroup(0, None, true, None),
        DuplicateGroup(0),
        ForgetTabs(vec![5]),
    ]);
}

#[test]
fn a_moved_top_app_merged_with_its_blank_mirror_keeps_its_page_as_home() {
    use Op::*;
    for asleep in [false, true] {
        let mut ops = vec![
            OpenWindow(0, false),
            Pin(151, 1),
            Move(121, 188, 1),
            Commit(187, false),
        ];
        if asleep {
            ops.extend([Activate(0), Sleep(1)]);
        }
        ops.extend([Pin(0, 2), Group(vec![16, 189])]);
        let mut w = World::new();
        w.open();
        for op in &ops {
            if let Some(action) = action(&w.state, op) {
                w.act(action);
            }
        }
        let tiles: Vec<_> = w
            .state
            .tabs
            .values()
            .filter(|t| t.pin.is_some())
            .map(|t| (t.url.as_str(), t.pinned_url.as_deref()))
            .collect();
        assert_eq!(
            tiles,
            [("https://commit2.com/", Some("https://commit2.com/"))],
            "asleep: {asleep}"
        );
        restores_each_window_unchanged(&ops).unwrap();
    }
}

#[test]
fn moving_a_block_that_names_a_tab_twice_lists_it_once() {
    use Op::*;
    replay(&[
        NewTab(0, false, None, false),
        NewTab(0, false, None, false),
        MoveTabs(0, vec![1, 1], None),
        MoveTabs(0, vec![2, 0, 2], Some(1)),
    ]);
}

#[test]
fn unpinning_a_mirrored_tab_keeps_a_split_in_another_window_together() {
    use Op::*;
    replay(&[
        Activate(0),
        NewTab(0, false, None, false),
        Duplicate(0),
        Pin(3, 2),
        NewTab(0, false, None, false),
        NewTab(0, false, None, false),
        Duplicate(0),
        SplitPane(0, 0),
        OpenWindow(1, false),
        NewTab(2, false, None, false),
        OpenWindow(0, false),
        Split(vec![99, 192, 35], false),
        Move(2, 11, 104),
        Pin(251, 1),
        SplitPane(53, 0),
        Split(vec![15, 196, 70], false),
        Close(vec![18], false),
        OpenWindow(1, false),
        Swap(0, 0),
        RemovePane(6),
        NewTab(11, false, None, false),
        NewTab(19, false, None, false),
        NewTab(19, false, None, false),
        Peek(82),
        Clear(70),
        Pin(111, 0),
    ]);
}

#[test]
fn unpinning_a_mirrored_tab_hands_a_hidden_profile_its_next_tab() {
    use Op::*;
    replay(&[
        CreateProfile,
        OpenWindow(0, true),
        NewTab(103, false, None, false),
        Close(vec![3], false),
        NewTab(0, false, None, false),
        Pin(236, 1),
        Activate(4),
        Activate(89),
        SwitchProfile(8, 5),
        Pin(30, 0),
    ]);
}

#[test]
fn a_crafted_tile_naming_a_mirrored_grouped_pin_keeps_the_pinned_group_whole() {
    use Op::*;
    let crafted = |tabs: Vec<CraftedTab>, active: Option<u8>| {
        Box::new(Crafted {
            tabs,
            groups: Vec::new(),
            folders: 0,
            splits: Vec::new(),
            active,
            wild: false,
        })
    };
    let plain = (0, None, None, None, false);
    let tile = (1, None, None, None, false);
    let mut w = World::new();
    w.open();
    for op in [
        Navigate(0),
        Pin(0, 2),
        NewTab(0, false, None, false),
        SplitPane(0, 0),
        NewTab(0, false, None, false),
        Duplicate(0),
        RestoreCrafted(
            0,
            crafted(vec![plain, tile, tile, plain, plain], None),
            false,
        ),
        SplitPane(0, 0),
        Group(vec![33]),
        SplitPane(0, 0),
        FocusWindow(0),
        SplitPane(0, 0),
        OpenWindow(0, false),
        FocusWindow(0),
        FocusWindow(0),
    ] {
        if let Some(action) = action(&w.state, &op) {
            let _ = w.try_act(action);
        }
    }
    let last = RestoreCrafted(
        91,
        crafted(
            vec![plain, plain, plain, (1, None, None, Some(2), false)],
            Some(3),
        ),
        false,
    );
    let target = match action(&w.state, &last) {
        Some(Action::RestoreLayout { window, .. }) => window,
        other => panic!("the last restore names a window: {other:?}"),
    };
    let named = w.state.windows[&target]
        .tab_ids
        .get(2)
        .cloned()
        .expect("the window's third tab");
    let grouped_pin =
        w.state.group_of(named.as_str()).is_some() && w.state.in_pinned_container(named.as_str());
    let made = w
        .act(action(&w.state, &last).expect("the restore"))
        .layout
        .expect("restored");
    check_invariants(&w.state);
    let tile = &made.tabs[3];
    assert!(
        w.state.group_of(tile.as_str()).is_none(),
        "the tile sits outside any group"
    );
    assert!(grouped_pin, "the setup names a pin inside a pinned group");
    assert_ne!(
        *tile, named,
        "a grouped pin isn't pulled out to stand in for a tile"
    );
    assert!(
        w.state.group_of(named.as_str()).is_some(),
        "the grouped pin stays in its mirrored group"
    );
}

#[test]
fn with_tabs_shared_a_duplicated_folder_torn_off_and_moved_keeps_each_tab_in_one_folder_chain() {
    use Op::*;
    replay(&[
        Settings(4),
        NewTab(0, false, None, false),
        Group(vec![35]),
        Group(vec![1]),
        DuplicateGroup(0),
        NewTab(0, true, Some(32), false),
        TearOff(vec![181]),
        MoveGroup(127, None, false, None),
    ]);
}

#[test]
fn deleting_a_profile_two_windows_show_through_one_mirrored_tile_moves_both_off_it() {
    let mut w = World::new();
    let first = w.open();
    let tile = w.open_tab(&first, "a.example");
    w.act(Action::SetPin {
        tab: tile.clone(),
        pin: Some(TabPin::TILE),
    });
    w.open_tab(&first, "b.example");
    let second = w.open();
    w.open_tab(&second, "c.example");
    w.act(Action::ActivateTab { tab: tile });
    let mirror = w.state.windows[&second]
        .tab_ids
        .iter()
        .find(|t| w.state.in_pinned_container(t.as_str()))
        .cloned()
        .expect("the tile's mirror in the second window");
    w.act(Action::ActivateTab { tab: mirror });
    w.act(Action::CreateProfile {
        name: "P1".into(),
        color: None,
        icon: None,
    });
    let profile = w
        .state
        .profile_order
        .iter()
        .find(|p| p.as_str() != "default")
        .cloned()
        .expect("the new profile");
    for window in [&first, &second] {
        w.act(Action::SwitchProfile {
            window: window.clone(),
            profile: profile.clone(),
        });
    }
    w.act(Action::DeleteProfile {
        profile: profile.clone(),
    });
    check_invariants(&w.state);
    for window in [&first, &second] {
        assert_ne!(w.state.windows[window].profile_id, profile);
    }
}
