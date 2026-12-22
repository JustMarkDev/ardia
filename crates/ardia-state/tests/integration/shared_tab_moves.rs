use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, NewTab};
use ardia_state::arrangement::Arrangement;
use ardia_state::ids::IdGen;
use ardia_state::model::{Orientation, PageKind, TabPin};
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, TabId, WindowId};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

type Row = (String, Vec<String>);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Layout {
    Loose,
    Folders,
    Pinned,
}

fn listed(s: &BrowserState, id: &TabId) -> bool {
    let tab = &s.tabs[id];
    !tab.url.is_empty() && !s.in_pinned_container(id.as_str())
}

fn row(s: &BrowserState, id: &TabId) -> Row {
    let folders = s.group_of(id.as_str()).map_or_else(Vec::new, |g| {
        std::iter::once(g.id.clone())
            .chain(ardia_state::groups::ancestors(&s.groups, g.id.as_str()))
            .map(|g| s.groups[&g].name.clone())
            .collect()
    });
    (s.tabs[id].url.clone(), folders)
}

fn rows(s: &BrowserState, window: &WindowId) -> Vec<Row> {
    s.windows[window]
        .tab_ids
        .iter()
        .filter(|id| listed(s, id))
        .map(|id| row(s, id))
        .collect()
}

fn pins(s: &BrowserState, window: &WindowId) -> Vec<(Row, Option<TabPin>)> {
    s.windows[window]
        .tab_ids
        .iter()
        .filter(|id| s.in_pinned_container(id.as_str()))
        .map(|id| (row(s, id), s.tabs[id].pin.clone()))
        .collect()
}

fn pages(s: &BrowserState) -> Vec<(TabId, String)> {
    s.tabs
        .values()
        .filter(|t| t.page.has_page() && !t.url.is_empty())
        .map(|t| (t.id.clone(), t.url.clone()))
        .collect()
}

struct Want {
    here: Vec<Row>,
    elsewhere: BTreeMap<WindowId, Vec<Row>>,
    pins: Vec<(Row, Option<TabPin>)>,
    shown: String,
}

fn dropped_rows(
    before: &BrowserState,
    action: &Action,
    moved: &[TabId],
    to: &WindowId,
) -> Vec<Row> {
    let mut unshared = before.clone();
    Arc::make_mut(&mut unshared.settings).share_tabs_across_windows = false;
    unshared
        .apply(action.clone(), 1, &IdGen::with_launch("unshared"))
        .unwrap_or_else(|e| panic!("{action:?} failed without sharing: {e}"));
    let urls: HashSet<&str> = moved.iter().map(|t| before.tabs[t].url.as_str()).collect();
    unshared.windows[to]
        .tab_ids
        .iter()
        .filter(|id| listed(&unshared, id))
        .filter(|id| moved.contains(id) || !urls.contains(unshared.tabs[*id].url.as_str()))
        .map(|id| row(&unshared, id))
        .collect()
}

fn dropped_pins(
    before: &BrowserState,
    action: &Action,
    moved: &[TabId],
    to: &WindowId,
) -> Vec<(Row, Option<TabPin>)> {
    let order = &before.windows[to].tab_ids;
    let copies: Vec<TabId> = moved
        .iter()
        .filter(|t| before.in_pinned_container(t.as_str()))
        .map(|t| {
            let same = |c: &&TabId| before.tabs[*c].url == before.tabs[t].url;
            order.iter().find(same).expect("a copy of the pin").clone()
        })
        .collect();
    let at = match action {
        Action::MoveTab { index, .. } => *index,
        Action::MoveTabs {
            before: Some(before),
            ..
        } => order.iter().position(|t| t == before).expect("an anchor"),
        _ => usize::MAX,
    };
    let anchor = order.iter().skip(at).find(|t| !copies.contains(t));
    if copies.is_empty() {
        return pins(before, to);
    }
    let mut inside = before.clone();
    let action = Action::MoveTabs {
        tabs: copies,
        window: to.clone(),
        before: anchor.cloned(),
    };
    inside
        .apply(action, 1, &IdGen::with_launch("inside"))
        .expect("a move inside one window");
    pins(&inside, to)
}

fn wanted(
    before: &BrowserState,
    action: &Action,
    moved: &[TabId],
    (from, to): (&WindowId, &WindowId),
) -> Want {
    let here = dropped_rows(before, action, moved, to);
    let shared = before.settings.share_tabs_across_windows;
    let elsewhere = before
        .windows
        .keys()
        .filter(|w| *w != to)
        .map(|w| {
            let mut left = rows(before, w);
            if w == from {
                left.retain(|(url, _)| !moved.iter().any(|t| before.tabs[t].url == *url));
            }
            (w.clone(), if shared { here.clone() } else { left })
        })
        .collect();
    Want {
        here,
        elsewhere,
        pins: dropped_pins(before, action, moved, to),
        shown: before.tabs[moved.last().expect("a moved tab")].url.clone(),
    }
}

fn problems(
    before: &BrowserState,
    after: &BrowserState,
    want: &Want,
    to: &WindowId,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let got = rows(after, to);
    if got != want.here {
        out.push((
            "the receiving window lists it elsewhere",
            format!("{got:?}, not {:?}", want.here),
        ));
    }
    for window in after.windows.keys() {
        let other = rows(after, window);
        if window != to && other != want.elsewhere[window] {
            out.push((
                "another window's list is wrong",
                format!("{window} lists {other:?}"),
            ));
        }
        let kept = pins(after, window);
        if kept != want.pins {
            out.push((
                "the pins are wrong",
                format!("{window} pins {kept:?}, not {:?}", want.pins),
            ));
        }
        let mut seen = HashSet::new();
        let pinned = kept.iter().map(|((url, _), _)| url);
        for url in other.iter().map(|(url, _)| url).chain(pinned) {
            if !seen.insert(url) {
                out.push((
                    "a tab is listed twice",
                    format!("{window} lists {url} twice"),
                ));
            }
        }
    }
    let live = pages(after);
    for (id, url) in pages(before) {
        let kept = live.iter().any(|(page, _)| *page == id);
        if !kept {
            out.push(("a page was lost", format!("{url} on {id}")));
        }
        if live.iter().filter(|(_, u)| *u == url).count() > 1 {
            out.push(("a page opened twice", url));
        }
    }
    let active = after.active_tab(to.as_str()).map(|t| t.url.clone());
    if active.as_deref() != Some(want.shown.as_str()) {
        out.push((
            "the receiving window shows another tab",
            format!("{active:?}, not {}", want.shown),
        ));
    }
    out
}

fn world(count: usize, layout: Layout) -> (World, Vec<WindowId>) {
    world_sharing(count, layout, true)
}

fn world_sharing(count: usize, layout: Layout, shared: bool) -> (World, Vec<WindowId>) {
    let mut w = World::new();
    let ids: Vec<WindowId> = (0..count).map(|_| w.open()).collect();
    w.set_setting("shareTabsAcrossWindows", shared);
    w.open_tab(&ids[0], "one.com");
    w.open_tab(&ids[1], "two.com");
    w.open_tab(&ids[2 % count], "three.com");
    if layout == Layout::Folders {
        let outer = [
            w.open_tab(&ids[1], "outer.com"),
            w.open_tab(&ids[1], "both.com"),
        ];
        let inner = w.open_tab(&ids[1], "inner.com");
        let outer = folder(&mut w, outer.to_vec(), "Outer");
        let inner = folder(&mut w, vec![inner], "Inner");
        w.act(Action::MoveGroup {
            group: inner,
            before: None,
            pinned: false,
            parent: Some(outer),
        });
        w.open_tab(&ids[0], "last.com");
    }
    if layout == Layout::Pinned {
        for (url, at, pin) in [
            ("row.com", 0, TabPin::Row),
            ("line.com", 1, TabPin::Row),
            ("tile.com", 1, TabPin::TILE),
            ("app.com", 0, TabPin::TILE),
        ] {
            let tab = w.open_tab(&ids[at], url);
            w.set_pin(&tab, Some(pin));
        }
        let kept = ["kept.com", "held.com"].map(|url| w.open_tab(&ids[0], url));
        w.act(Action::GroupTabs {
            tabs: kept.to_vec(),
            name: "Kept".into(),
            pinned: true,
        });
    }
    for id in &ids {
        if shared {
            assert_eq!(rows(&w.state, id), rows(&w.state, &ids[0]));
        }
        assert_eq!(pins(&w.state, id), pins(&w.state, &ids[0]));
    }
    (w, ids)
}

fn folder(w: &mut World, tabs: Vec<TabId>, name: &str) -> GroupId {
    w.act(Action::CreateGroup {
        tabs,
        name: name.into(),
    })
    .group
    .expect("a folder")
}

fn together(s: &BrowserState, to: &WindowId, tabs: &[TabId]) -> Vec<(Action, Vec<TabId>)> {
    std::iter::once(None)
        .chain(s.windows[to].tab_ids.iter().cloned().map(Some))
        .map(|before| {
            let action = Action::MoveTabs {
                tabs: tabs.to_vec(),
                window: to.clone(),
                before,
            };
            (action, tabs.to_vec())
        })
        .collect()
}

fn moves(
    s: &BrowserState,
    from: &WindowId,
    to: &WindowId,
    pairs: bool,
) -> Vec<(Action, Vec<TabId>)> {
    let source = &s.windows[from].tab_ids;
    let mut out = Vec::new();
    for (n, tab) in source.iter().enumerate() {
        out.extend(together(s, to, std::slice::from_ref(tab)));
        for second in source[n + 1..].iter().filter(|_| pairs) {
            out.extend(together(s, to, &[tab.clone(), second.clone()]));
        }
        for index in 0..=s.windows[to].tab_ids.len() + 1 {
            let action = Action::MoveTab {
                tab: tab.clone(),
                window: to.clone(),
                index,
            };
            out.push((action, vec![tab.clone()]));
        }
    }
    let folders = s.groups.values().filter(|g| g.window_id == *from);
    for g in folders {
        out.extend(together(s, to, &g.tab_ids));
        let action = Action::MoveGroupToWindow {
            group: g.id.clone(),
            window: to.clone(),
        };
        out.push((action, g.tab_ids.clone()));
    }
    out
}

fn walk(count: usize, layout: Layout, restored: bool, pairs: bool) {
    walk_sharing(count, layout, restored, pairs, true);
}

fn walk_sharing(count: usize, layout: Layout, restored: bool, pairs: bool, shared: bool) {
    let (mut w, ids) = world_sharing(count, layout, shared);
    if restored {
        w = World::from_state(reloaded(&w.state, w.now));
        w.ids = IdGen::with_launch("restored");
    }
    let mut found: BTreeMap<&'static str, (usize, String)> = BTreeMap::new();
    let mut tried = 0;
    for focused in &ids {
        let mut start = w.state.clone();
        start
            .apply(
                Action::FocusWindow {
                    window: focused.clone(),
                },
                w.now,
                &w.ids,
            )
            .expect("a focused window");
        for (from, to) in ids
            .iter()
            .flat_map(|from| ids.iter().map(move |to| (from, to)))
            .filter(|(from, to)| from != to)
        {
            for (action, moved) in moves(&start, from, to, pairs) {
                tried += 1;
                let mut after = start.clone();
                after
                    .apply(action.clone(), w.now + 1, &w.ids)
                    .unwrap_or_else(|e| panic!("{action:?} failed: {e}"));
                check_invariants(&after);
                let want = wanted(&start, &action, &moved, (from, to));
                for (what, detail) in problems(&start, &after, &want, to) {
                    let seen = found.entry(what).or_insert_with(|| {
                        let had = rows(&start, to);
                        (
                            0,
                            format!(
                                "{action:?} from {from}, {focused} focused, over {had:?}: {detail}"
                            ),
                        )
                    });
                    seen.0 += 1;
                }
            }
        }
    }
    assert!(tried > 0);
    assert!(
        found.is_empty(),
        "{layout:?}, {count} windows, shared {shared}, {tried} moves: {found:#?}"
    );
}

#[test]
fn every_move_of_loose_tabs_keeps_them_where_they_were_dropped() {
    walk(2, Layout::Loose, false, true);
    walk(3, Layout::Loose, false, true);
}

#[test]
fn every_move_with_folders_keeps_the_tabs_where_they_were_dropped() {
    walk(2, Layout::Folders, false, true);
    walk(3, Layout::Folders, false, false);
}

#[test]
fn every_move_with_pinned_tabs_keeps_the_tabs_where_they_were_dropped() {
    for shared in [true, false] {
        walk_sharing(2, Layout::Pinned, false, true, shared);
        walk_sharing(3, Layout::Pinned, false, false, shared);
    }
}

#[test]
fn every_move_after_a_relaunch_keeps_the_tabs_where_they_were_dropped() {
    for layout in [Layout::Loose, Layout::Folders, Layout::Pinned] {
        walk(2, layout, true, false);
        walk(3, layout, true, false);
    }
    walk_sharing(2, Layout::Pinned, true, false, false);
    walk_sharing(3, Layout::Pinned, true, false, false);
}

fn tab_at(w: &World, window: &WindowId, url: &str) -> TabId {
    tab_at_in(&w.state, window, url)
}

fn tab_at_in(s: &BrowserState, window: &WindowId, url: &str) -> TabId {
    let mut order = s.windows[window].tab_ids.iter();
    let found = order.find(|id| s.tabs[*id].url == url);
    found
        .unwrap_or_else(|| panic!("{window} lists no {url}"))
        .clone()
}

fn urls(w: &World, window: &WindowId) -> Vec<String> {
    rows(&w.state, window)
        .into_iter()
        .map(|(url, _)| url)
        .collect()
}

fn assert_pages_kept(before: &BrowserState, w: &World, why: &str) {
    let live = pages(&w.state);
    for (id, url) in pages(before) {
        assert!(
            live.iter().any(|(page, _)| *page == id),
            "{why}: {url} was lost"
        );
    }
    check_invariants(&w.state);
}

#[test]
fn a_tab_dropped_first_in_a_background_window_stays_first() {
    let mut w = World::new();
    let a = w.open();
    let b = w.open();
    w.set_setting("shareTabsAcrossWindows", true);
    let p = w.open_tab(&a, "p.com");
    w.open_tab(&a, "q.com");
    w.act(Action::FocusWindow { window: a.clone() });
    assert_eq!(urls(&w, &b), ["https://p.com", "https://q.com"]);
    w.act(Action::MoveTab {
        tab: p.clone(),
        window: b.clone(),
        index: 0,
    });
    for window in [&a, &b] {
        assert_eq!(
            urls(&w, window),
            ["https://p.com", "https://q.com"],
            "{window}"
        );
    }
    assert!(w.state.tabs[&p].page.has_page());
    check_invariants(&w.state);
}

#[test]
fn a_shared_tab_moved_into_a_window_showing_another_profile_is_kept_everywhere() {
    for source in [0, 1] {
        for url in ["https://one.com", "https://two.com", "https://three.com"] {
            for index in 0..=2 {
                for bulk in [false, true] {
                    let (mut w, ids) = world(2, Layout::Loose);
                    let work = w.create_profile("Work");
                    let other = w
                        .act(Action::OpenWindow {
                            kind: WindowKind::Main,
                            profile: Some(work),
                            url: None,
                            frame: None,
                        })
                        .window
                        .expect("a window");
                    assert!(urls(&w, &other).is_empty());
                    let tab = tab_at(&w, &ids[source], url);
                    let before = w.state.clone();
                    let mut had = urls(&w, &ids[0]);
                    had.sort();
                    w.act(if bulk {
                        Action::MoveTabs {
                            tabs: vec![tab],
                            window: other.clone(),
                            before: w.order(&other).get(index).cloned(),
                        }
                    } else {
                        Action::MoveTab {
                            tab,
                            window: other.clone(),
                            index,
                        }
                    });
                    let why = format!("{url} from {source} at {index}, bulk {bulk}");
                    for window in ids.iter().chain([&other]) {
                        assert_eq!(rows(&w.state, window), rows(&w.state, &other), "{why}");
                        let mut lists = urls(&w, window);
                        lists.sort();
                        assert_eq!(lists, had, "{why}: {window}");
                    }
                    assert_eq!(w.active_url(&other), url, "{why}");
                    assert_pages_kept(&before, &w, &why);
                }
            }
        }
    }
}

#[test]
fn a_page_from_a_little_window_joins_the_lists_without_closing_any() {
    let (mut w, ids) = world(2, Layout::Loose);
    let work = w.create_profile("Work");
    let other = w
        .act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: Some(work),
            url: None,
            frame: None,
        })
        .window
        .expect("a window");
    let profile = w.default_profile();
    let little = w
        .act(Action::OpenWindow {
            kind: WindowKind::LittleArdia,
            profile: Some(profile),
            url: Some("https://little.com".into()),
            frame: None,
        })
        .window
        .expect("a little window");
    let tab = w.active(&little);
    let before = w.state.clone();
    w.act(Action::MoveTab {
        tab,
        window: other.clone(),
        index: 0,
    });
    for window in ids.iter().chain([&other]) {
        let mut lists = urls(&w, window);
        lists.sort();
        assert_eq!(
            lists,
            [
                "https://little.com",
                "https://one.com",
                "https://three.com",
                "https://two.com"
            ],
            "{window}"
        );
    }
    assert_pages_kept(&before, &w, "a little window");
}

#[test]
fn a_shared_tab_moved_then_put_in_a_folder_there_is_in_that_folder_everywhere() {
    for focused in 0..2 {
        let (mut w, ids) = world(2, Layout::Folders);
        w.act(Action::FocusWindow {
            window: ids[focused].clone(),
        });
        let tab = tab_at(&w, &ids[0], "https://one.com");
        let before = w.state.clone();
        w.act(Action::MoveTabs {
            tabs: vec![tab.clone()],
            window: ids[1].clone(),
            before: None,
        });
        let inside = tab_at(&w, &ids[1], "https://outer.com");
        let group = w
            .state
            .group_of(inside.as_str())
            .expect("a folder")
            .id
            .clone();
        w.act(Action::AddToGroup {
            group,
            tabs: vec![tab],
        });
        let expected = ("https://one.com".to_owned(), vec!["Outer".to_owned()]);
        assert!(rows(&w.state, &ids[1]).contains(&expected));
        assert_eq!(rows(&w.state, &ids[0]), rows(&w.state, &ids[1]));
        assert_pages_kept(&before, &w, "into a folder");
    }
}

#[test]
fn a_shared_tab_moved_to_another_profile_leaves_every_list_and_stays_open_there() {
    for source in [0, 1] {
        for url in ["https://one.com", "https://two.com", "https://three.com"] {
            for background in [false, true] {
                let (mut w, ids) = world(2, Layout::Loose);
                let work = w.create_profile("Work");
                let tab = tab_at(&w, &ids[source], url);
                let before = pages(&w.state);
                w.act(Action::MoveTabsToProfile {
                    tabs: vec![tab],
                    profile: work.clone(),
                    before: None,
                    background,
                });
                let moved: Vec<_> = w.state.tabs.values().filter(|t| t.url == url).collect();
                assert!(!moved.is_empty(), "{url} from {source}");
                assert!(moved.iter().all(|t| t.profile_id == work));
                assert!(moved.iter().any(|t| t.window_id == ids[source]));
                let live = pages(&w.state);
                for (id, _) in before.iter().filter(|(_, u)| u != url) {
                    assert!(live.iter().any(|(page, _)| page == id));
                }
                check_invariants(&w.state);
            }
        }
    }
}

#[test]
fn undoing_a_move_inside_one_window_restores_every_list() {
    for focused in 0..2 {
        let (mut w, ids) = world(2, Layout::Folders);
        w.act(Action::FocusWindow {
            window: ids[focused].clone(),
        });
        for tab in w.order(&ids[0]) {
            for index in 0..w.order(&ids[0]).len() {
                let start = w.state.clone();
                let action = Action::MoveTab {
                    tab: tab.clone(),
                    window: ids[0].clone(),
                    index,
                };
                let from = Arrangement::touched_by(&w.state, &action).expect("an arrangement");
                w.act(action);
                let to = from.current(&w.state).expect("an arrangement");
                assert!(to.same_tabs(&from), "a move in one window keeps its tabs");
                w.act(Action::Rearrange {
                    from: Box::new(to),
                    to: Box::new(from),
                });
                for window in &ids {
                    assert_eq!(
                        rows(&w.state, window),
                        rows(&start, &ids[0]),
                        "{tab} {index}"
                    );
                }
                assert_pages_kept(&start, &w, "an undone move");
                w.state = start;
            }
        }
    }
}

#[test]
fn a_move_to_another_window_is_never_undone_from_a_stale_arrangement() {
    let (w, ids) = world(2, Layout::Loose);
    for tab in w.order(&ids[0]).into_iter().filter(|t| listed(&w.state, t)) {
        let mut after = World::from_state(w.state.clone());
        after.ids = IdGen::with_launch("stale");
        let action = Action::MoveTabs {
            tabs: vec![tab],
            window: ids[1].clone(),
            before: None,
        };
        let from = Arrangement::touched_by(&after.state, &action).expect("an arrangement");
        after.act(action);
        let to = from.current(&after.state).expect("an arrangement");
        assert!(!to.same_tabs(&from), "the source window lists a new copy");
    }
}

#[test]
fn merging_windows_keeps_every_tab_and_pin_once() {
    for count in [2, 3] {
        for layout in [Layout::Loose, Layout::Folders, Layout::Pinned] {
            for (focused, shared) in (0..count).flat_map(|f| [(f, true), (f, false)]) {
                let (mut w, ids) = world_sharing(count, layout, shared);
                w.act(Action::FocusWindow {
                    window: ids[focused].clone(),
                });
                let before = w.state.clone();
                let had: BTreeSet<String> = ids.iter().flat_map(|id| urls(&w, id)).collect();
                for from in &ids[1..] {
                    w.act(Action::MoveTabs {
                        tabs: w.order(from),
                        window: ids[0].clone(),
                        before: None,
                    });
                }
                let why =
                    format!("{count} windows, {layout:?}, {focused} focused, shared {shared}");
                assert_eq!(w.state.windows.len(), 1, "{why}");
                let mut lists = urls(&w, &ids[0]);
                lists.sort();
                assert_eq!(lists, Vec::from_iter(had), "{why}");
                assert_eq!(pins(&w.state, &ids[0]), pins(&before, &ids[0]), "{why}");
                assert_pages_kept(&before, &w, &why);
            }
        }
    }
}

#[test]
fn a_pin_moved_into_a_window_showing_another_profile_stays_in_every_window() {
    for shared in [true, false] {
        for url in ["row.com", "tile.com", "kept.com"].map(|u| format!("https://{u}")) {
            for source in 0..2 {
                let (mut w, ids) = world_sharing(2, Layout::Pinned, shared);
                let work = w.create_profile("Work");
                let other = w
                    .act(Action::OpenWindow {
                        kind: WindowKind::Main,
                        profile: Some(work),
                        url: None,
                        frame: None,
                    })
                    .window
                    .expect("a window");
                let before = w.state.clone();
                w.act(Action::MoveTabs {
                    tabs: vec![tab_at(&w, &ids[source], &url)],
                    window: other.clone(),
                    before: None,
                });
                let why = format!("{url} from {source}, shared {shared}");
                for window in ids.iter().chain([&other]) {
                    assert_eq!(pins(&w.state, window), pins(&before, &ids[0]), "{why}");
                    assert!(!urls(&w, window).contains(&url), "{why}: {window}");
                }
                assert_eq!(w.active_url(&other), url, "{why}");
                assert_pages_kept(&before, &w, &why);
            }
        }
    }
}

const PANES: [&str; 2] = ["https://row.com", "https://line.com"];

fn pinned_split() -> (World, Vec<WindowId>) {
    let (mut w, ids) = world_sharing(2, Layout::Pinned, false);
    let holders = PANES.map(|url| {
        let pages = pages(&w.state);
        pages.into_iter().find(|(_, u)| u == url).expect("a page").0
    });
    for holder in holders {
        if w.state.tabs[&holder].window_id != ids[0] {
            let here = tab_at(&w, &ids[0], &w.state.tabs[&holder].url.clone());
            w.act(Action::ActivateTab { tab: here });
        }
    }
    let panes = PANES.map(|url| tab_at(&w, &ids[0], url));
    assert!(panes.iter().all(|t| w.state.tabs[t].page.has_page()));
    w.act(Action::SplitTabs {
        tabs: panes.to_vec(),
        orientation: Orientation::Horizontal,
    });
    assert_eq!(w.state.splits.len(), 2, "both windows list the split");
    (w, ids)
}

fn load(w: &mut World, tab: &TabId) {
    let tabs = Arc::make_mut(&mut w.state.tabs);
    Arc::make_mut(tabs.get_mut(tab).expect("a tab")).page.kind = PageKind::Loaded;
}

#[test]
fn moving_a_pane_of_a_pinned_split_brings_its_page() {
    for (source, both) in [(0, false), (1, false), (0, true), (1, true)] {
        for url in PANES {
            let (mut w, ids) = pinned_split();
            let (from, to) = (&ids[source], &ids[1 - source]);
            if both {
                let copy = tab_at(&w, &ids[1], url);
                load(&mut w, &copy);
            }
            let before = w.state.clone();
            let page = tab_at(&w, if both { from } else { &ids[0] }, url);
            let tab = tab_at(&w, from, url);
            let action = Action::MoveTabs {
                tabs: vec![tab.clone()],
                window: to.clone(),
                before: None,
            };
            let want = dropped_pins(&before, &action, &[tab], to);
            w.act(action);
            let why = format!("{url} from {source}, both live {both}");
            for window in &ids {
                assert_eq!(pins(&w.state, window), want, "{why}");
            }
            assert_pages_kept(&before, &w, &why);
            assert_eq!(w.state.tabs[&page].window_id, *to, "{why}");
            assert_eq!(w.active(to), page, "{why}");
            assert_eq!(w.state.splits.len(), 2, "{why}");
        }
    }
}

#[test]
fn a_tab_opened_from_a_moved_split_pane_keeps_its_opener_in_its_own_window() {
    let (mut w, ids) = pinned_split();
    let page = tab_at(&w, &ids[0], PANES[0]);
    let child = w.open_child(&ids[0], &page, "child.com", true);
    assert_eq!(w.state.tabs[&child].opener_id.as_ref(), Some(&page));
    w.act(Action::MoveTabs {
        tabs: vec![page.clone()],
        window: ids[1].clone(),
        before: None,
    });
    assert_eq!(w.state.tabs[&page].window_id, ids[1]);
    let left = tab_at(&w, &ids[0], PANES[0]);
    assert_eq!(w.state.tabs[&child].opener_id, Some(left));
    check_invariants(&w.state);
}

#[test]
fn merging_a_window_with_a_pinned_split_brings_its_pages() {
    for (source, both) in [(0, false), (1, false), (0, true), (1, true)] {
        let (mut w, ids) = pinned_split();
        let (from, to) = (&ids[source], &ids[1 - source]);
        if both {
            for url in PANES {
                let copy = tab_at(&w, &ids[1], url);
                load(&mut w, &copy);
            }
        }
        let before = w.state.clone();
        w.act(Action::MoveTabs {
            tabs: w.order(from),
            window: to.clone(),
            before: None,
        });
        let why = format!("from {source}, both live {both}");
        assert_eq!(w.state.windows.len(), 1, "{why}");
        assert_eq!(pins(&w.state, to), pins(&before, to), "{why}");
        for url in PANES {
            let page = tab_at_in(&before, if both { from } else { &ids[0] }, url);
            assert!(w.state.tabs[&page].page.has_page(), "{why}: {url}");
            assert_eq!(w.state.tabs[&page].window_id, *to, "{why}: {url}");
        }
        assert_eq!(w.state.splits.len(), 1, "{why}");
        check_invariants(&w.state);
    }
}

#[test]
fn a_pin_dropped_last_in_a_window_with_only_pins_ends_up_last_everywhere() {
    for focused in 0..2 {
        for bulk in [false, true] {
            let mut w = World::new();
            let ids = [w.open(), w.open()];
            for url in ["one.com", "two.com", "three.com"] {
                let tab = w.open_tab(&ids[0], url);
                w.set_pin(&tab, Some(TabPin::Row));
            }
            let first = tab_at(&w, &ids[0], "https://one.com");
            let shown = tab_at(&w, &ids[1], "https://two.com");
            w.act(Action::ActivateTab { tab: shown });
            let blank = tab_at(&w, &ids[1], "");
            w.close(&[&blank]);
            assert_eq!(pins(&w.state, &ids[1]).len(), w.order(&ids[1]).len());
            w.act(Action::FocusWindow {
                window: ids[focused].clone(),
            });
            let window = ids[1].clone();
            w.act(if bulk {
                Action::MoveTabs {
                    tabs: vec![first.clone()],
                    window,
                    before: None,
                }
            } else {
                Action::MoveTab {
                    tab: first.clone(),
                    window,
                    index: 3,
                }
            });
            for id in &ids {
                let order: Vec<String> = pins(&w.state, id)
                    .into_iter()
                    .map(|((u, _), _)| u)
                    .collect();
                assert_eq!(
                    order,
                    ["https://two.com", "https://three.com", "https://one.com"],
                    "{id}, {focused} focused, bulk {bulk}"
                );
            }
            assert_eq!(w.state.tabs[&first].window_id, ids[1]);
            assert!(w.state.tabs[&first].page.has_page());
            check_invariants(&w.state);
        }
    }
}

#[test]
fn tearing_shared_tabs_off_keeps_them_in_every_window() {
    for layout in [Layout::Loose, Layout::Folders, Layout::Pinned] {
        for source in 0..2 {
            let (mut w, ids) = world(2, layout);
            for tab in w.order(&ids[source]) {
                let start = w.state.clone();
                let url = w.state.tabs[&tab].url.clone();
                let mut had = urls(&w, &ids[0]);
                had.sort();
                let torn = w
                    .act(Action::TearOffTabs {
                        tabs: vec![tab],
                        frame: None,
                    })
                    .window
                    .expect("a window");
                for window in ids.iter().chain([&torn]) {
                    let mut lists = urls(&w, window);
                    lists.sort();
                    assert_eq!(lists, had, "{url}: {window}");
                    assert_eq!(pins(&w.state, window), pins(&start, &ids[0]), "{url}");
                }
                assert_eq!(w.active_url(&torn), url);
                assert_pages_kept(&start, &w, &url);
                w.state = start;
            }
        }
    }
}

#[test]
fn a_split_pane_moved_to_another_window_lands_where_it_was_dropped() {
    for focused in 0..2 {
        for index in 0..=5 {
            let (mut w, ids) = world(2, Layout::Loose);
            let first = tab_at(&w, &ids[0], "https://one.com");
            let second = w
                .act(Action::NewTab {
                    window: ids[0].clone(),
                    tab: NewTab {
                        url: Some("https://pane.com".into()),
                        ..NewTab::default()
                    },
                })
                .tab
                .expect("a tab");
            w.act(Action::SplitTabs {
                tabs: vec![first.clone(), second],
                orientation: Orientation::Horizontal,
            });
            w.act(Action::FocusWindow {
                window: ids[focused].clone(),
            });
            let before = w.state.clone();
            let action = Action::MoveTab {
                tab: first.clone(),
                window: ids[1].clone(),
                index,
            };
            let want: Vec<Row> = dropped_rows(&before, &action, &[first], &ids[1]);
            w.act(action);
            let mut got = rows(&w.state, &ids[1]);
            assert_eq!(rows(&w.state, &ids[0]), got);
            got.retain(|(url, _)| url != "https://pane.com");
            assert_eq!(got, want, "{focused} focused, dropped at {index}");
            assert_pages_kept(&before, &w, "a split pane");
        }
    }
}
