use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, NewTab};
use ardia_state::arrangement::Arrangement;
use ardia_state::ids::IdGen;
use ardia_state::model::{Orientation, TabPin};
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use ardia_state::{GroupId, TabId, WindowId};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

type Row = (String, Vec<String>);

const PAGE_LOST: &str = "a page was lost";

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

fn pinned_urls(s: &BrowserState, window: &WindowId) -> Vec<String> {
    let mut urls: Vec<String> = s.windows[window]
        .tab_ids
        .iter()
        .filter(|id| s.in_pinned_container(id.as_str()))
        .map(|id| s.tabs[id].url.clone())
        .collect();
    urls.sort();
    urls
}

fn pages(s: &BrowserState) -> Vec<(TabId, String)> {
    s.tabs
        .values()
        .filter(|t| t.page.has_page() && !t.url.is_empty())
        .map(|t| (t.id.clone(), t.url.clone()))
        .collect()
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

fn problems(
    before: &BrowserState,
    after: &BrowserState,
    want: &[Row],
    shown: &str,
    to: &WindowId,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let got = rows(after, to);
    if got != want {
        out.push((
            "the receiving window lists it elsewhere",
            format!("{got:?}, not {want:?}"),
        ));
    }
    for window in after.windows.keys().filter(|w| *w != to) {
        let other = rows(after, window);
        if other != got {
            out.push(("the windows disagree", format!("{window} lists {other:?}")));
        }
        let pins = pinned_urls(after, window);
        if pins != pinned_urls(before, window) {
            out.push(("the pins changed", format!("{window} pins {pins:?}")));
        }
    }
    let live = pages(after);
    for (id, url) in pages(before) {
        let kept = live.iter().any(|(page, _)| *page == id);
        if !kept {
            out.push((PAGE_LOST, format!("{url} on {id}")));
        }
        if live.iter().filter(|(_, u)| *u == url).count() > 1 {
            out.push(("a page opened twice", url));
        }
    }
    let active = after.active_tab(to.as_str()).map(|t| t.url.clone());
    if active.as_deref() != Some(shown) {
        out.push((
            "the receiving window shows another tab",
            format!("{active:?}, not {shown}"),
        ));
    }
    out
}

fn world(count: usize, layout: Layout) -> (World, Vec<WindowId>) {
    let mut w = World::new();
    let ids: Vec<WindowId> = (0..count).map(|_| w.open()).collect();
    w.set_setting("shareTabsAcrossWindows", true);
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
        let line = w.open_tab(&ids[0], "row.com");
        w.set_pin(&line, Some(TabPin::Row));
        let tile = w.open_tab(&ids[1], "tile.com");
        w.set_pin(&tile, Some(TabPin::TILE));
        let kept = w.open_tab(&ids[0], "kept.com");
        w.act(Action::GroupTabs {
            tabs: vec![kept],
            name: "Kept".into(),
            pinned: true,
        });
    }
    for id in &ids {
        assert_eq!(rows(&w.state, id), rows(&w.state, &ids[0]));
        assert_eq!(pinned_urls(&w.state, id), pinned_urls(&w.state, &ids[0]));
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
    let folders = s
        .groups
        .values()
        .filter(|g| g.window_id == *from && !g.pinned);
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
    let (mut w, ids) = world(count, layout);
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
                let want = dropped_rows(&start, &action, &moved, to);
                let shown = start.tabs[moved.last().expect("a moved tab")].url.clone();
                let pinned = moved.iter().any(|t| start.in_pinned_container(t.as_str()));
                let checked = problems(&start, &after, &want, &shown, to)
                    .into_iter()
                    .filter(|(what, _)| !pinned || *what == PAGE_LOST);
                for (what, detail) in checked {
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
        "{layout:?}, {count} windows, {tried} moves: {found:#?}"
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
    walk(2, Layout::Pinned, false, true);
    walk(3, Layout::Pinned, false, false);
}

#[test]
fn every_move_after_a_relaunch_keeps_the_tabs_where_they_were_dropped() {
    for layout in [Layout::Loose, Layout::Folders, Layout::Pinned] {
        walk(2, layout, true, false);
        walk(3, layout, true, false);
    }
}

fn tab_at(w: &World, window: &WindowId, url: &str) -> TabId {
    w.order(window)
        .into_iter()
        .find(|id| w.state.tabs[id].url == url)
        .unwrap_or_else(|| panic!("{window} lists no {url}"))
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
fn merging_shared_windows_keeps_every_tab_once() {
    for count in [2, 3] {
        for layout in [Layout::Loose, Layout::Folders, Layout::Pinned] {
            for focused in 0..count {
                let (mut w, ids) = world(count, layout);
                w.act(Action::FocusWindow {
                    window: ids[focused].clone(),
                });
                let before = w.state.clone();
                let mut had = urls(&w, &ids[0]);
                had.sort();
                for from in &ids[1..] {
                    w.act(Action::MoveTabs {
                        tabs: w.order(from),
                        window: ids[0].clone(),
                        before: None,
                    });
                }
                let why = format!("{count} windows, {layout:?}, {focused} focused");
                let merged = w.state.windows.keys().filter(|_| layout != Layout::Pinned);
                for window in merged {
                    let mut lists = urls(&w, window);
                    lists.sort();
                    assert_eq!(lists, had, "{why}: {window}");
                }
                assert_pages_kept(&before, &w, &why);
            }
        }
    }
}

#[test]
fn tearing_shared_tabs_off_keeps_them_in_every_window() {
    for layout in [Layout::Loose, Layout::Folders] {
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
