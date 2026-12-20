use ardia_storage::BootTarget;
use ardia_storage::layout::{GroupList, Layout, Moved, TabHome, WindowList};
use ardia_storage::tiers::{boot_window, merge_ordered};

const TABS: u8 = 3;
const WINDOWS: [u8; 2] = [10, 11];

fn subset(mask: u8) -> Vec<u8> {
    (0..TABS).filter(|t| mask & (1 << t) != 0).collect()
}

fn listed(layout: &Layout<u8>, tab: u8) -> usize {
    layout
        .windows
        .iter()
        .map(|w| w.tabs.iter().filter(|t| **t == tab).count())
        .sum()
}

fn every_layout(mut visit: impl FnMut(&Layout<u8>)) -> usize {
    let mut count = 0;
    for first in 0..8u8 {
        for second in 0..8u8 {
            for (a_active, b_active) in (0..TABS).flat_map(|a| (0..TABS).map(move |b| (a, b))) {
                for groups in 0..1024u16 {
                    let group = |bits: u16, id: u8, other: u8| GroupList {
                        id,
                        window: Some(WINDOWS[usize::from(bits & 1)]),
                        parent: (bits & 2 != 0).then_some(other),
                        members: subset(((bits >> 2) & 7) as u8),
                    };
                    let windows = vec![
                        WindowList {
                            id: 10,
                            tabs: subset(first),
                            active: vec![(30, a_active)],
                        },
                        WindowList {
                            id: 11,
                            tabs: subset(second),
                            active: vec![(30, b_active)],
                        },
                    ];
                    let tabs = (0..TABS)
                        .map(|id| TabHome {
                            id,
                            window: Some(if first & (1 << id) != 0 { 10 } else { 11 }),
                        })
                        .collect();
                    let layout = Layout {
                        windows,
                        groups: vec![group(groups & 31, 20, 21), group(groups >> 5, 21, 20)],
                        tabs,
                    };
                    visit(&layout);
                    count += 1;
                }
            }
        }
    }
    count
}

fn check_group_move(before: &Layout<u8>, group: u8, dest: u8) {
    let mut layout = before.clone();
    let family = before.family(&group);
    assert_eq!(layout.move_group(&group, &dest), Moved::Applied);
    let home = before
        .groups
        .iter()
        .find(|g| g.id == group)
        .and_then(|g| g.window);
    if home == Some(dest) {
        assert_eq!(&layout, before);
        return;
    }
    let members = before
        .groups
        .iter()
        .find(|g| g.id == group)
        .map(|g| g.members.clone())
        .unwrap_or_default();
    for (was, now) in before.groups.iter().zip(&layout.groups) {
        if now.id == group {
            assert_eq!(
                (&now.members, now.window, now.parent),
                (&members, Some(dest), None)
            );
        } else if family.contains(&now.id) {
            let kept: Vec<u8> = was
                .members
                .iter()
                .copied()
                .filter(|t| members.contains(t))
                .collect();
            assert_eq!(
                (&now.members, now.window, now.parent),
                (&kept, Some(dest), was.parent)
            );
        } else {
            let kept: Vec<u8> = was
                .members
                .iter()
                .copied()
                .filter(|t| !members.contains(t))
                .collect();
            assert_eq!(
                (&now.members, now.window, now.parent),
                (&kept, was.window, was.parent)
            );
        }
    }
    for tab in 0..TABS {
        if members.contains(&tab) {
            assert_eq!(listed(&layout, tab), 1);
            assert!(
                layout
                    .windows
                    .iter()
                    .any(|w| w.id == dest && w.tabs.contains(&tab))
            );
            assert!(
                layout
                    .tabs
                    .iter()
                    .all(|h| h.id != tab || h.window == Some(dest))
            );
            assert!(
                layout
                    .groups
                    .iter()
                    .all(|g| !g.members.contains(&tab) || g.window == Some(dest))
            );
            assert!(
                layout
                    .windows
                    .iter()
                    .all(|w| w.id == dest || w.active.iter().all(|(_, a)| *a != tab))
            );
        } else {
            assert_eq!(listed(&layout, tab), listed(before, tab));
        }
    }
    assert_eq!(layout.tabs.len(), before.tabs.len());
}

fn check_tab_move(before: &Layout<u8>, tab: u8, dest: u8, index: usize) {
    let mut layout = before.clone();
    assert_eq!(layout.move_tab(&tab, &dest, index), Moved::Applied);
    assert_eq!(listed(&layout, tab), 1);
    assert!(
        layout
            .windows
            .iter()
            .any(|w| w.id == dest && w.tabs.contains(&tab))
    );
    for other in (0..TABS).filter(|o| *o != tab) {
        assert_eq!(listed(&layout, other), listed(before, other));
    }
    for group in &layout.groups {
        if group.members.contains(&tab) {
            assert_eq!(group.window, Some(dest));
        }
    }
    for window in layout.windows.iter().filter(|w| w.id != dest) {
        assert!(window.active.iter().all(|(_, a)| *a != tab));
    }
    let settled = layout.clone();
    assert_eq!(layout.move_tab(&tab, &99, 0), Moved::MissingWindow);
    assert_eq!(layout.move_tab(&9, &dest, 0), Moved::MissingTab);
    assert_eq!(layout, settled);
}

fn check_removal(before: &Layout<u8>, tab: u8) {
    let mut removed = before.clone();
    removed.remove_tab(&tab);
    assert_eq!(listed(&removed, tab), 0);
    assert!(
        removed
            .windows
            .iter()
            .all(|w| w.active.iter().all(|(_, a)| *a != tab))
    );
    assert!(removed.groups.iter().all(|g| !g.members.contains(&tab)));
    for other in (0..TABS).filter(|o| *o != tab) {
        assert_eq!(listed(&removed, other), listed(before, other));
    }
    let mut unchanged = before.clone();
    assert_eq!(unchanged.move_group(&99, &10), Moved::MissingGroup);
    assert_eq!(&unchanged, before);
}

#[test]
fn every_small_layout_keeps_its_tabs_through_moves_and_removals() {
    let visited = every_layout(|before| {
        for group in [20, 21] {
            for dest in WINDOWS {
                check_group_move(before, group, dest);
            }
            let mut away = before.clone();
            let home = before
                .groups
                .iter()
                .find(|g| g.id == group)
                .and_then(|g| g.window);
            if home != Some(99) {
                assert_eq!(away.move_group(&group, &99), Moved::MissingWindow);
                assert_eq!(&away, before);
            }
        }
        for tab in 0..TABS {
            for dest in WINDOWS {
                for index in [0, 1, 9] {
                    check_tab_move(before, tab, dest, index);
                }
            }
            check_removal(before, tab);
        }
    });
    assert_eq!(visited, 8 * 8 * 9 * 1024);
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ModelTab {
    key: u8,
    position: u8,
    window: Option<u8>,
    profile: Option<u8>,
}

const PLACES: [Option<u8>; 4] = [Some(10), Some(11), Some(12), None];
const PROFILES: [Option<u8>; 3] = [Some(30), Some(31), None];

#[test]
fn every_small_topology_splits_into_tiers_that_merge_back() {
    let mut cases = 0usize;
    for two_windows in [false, true] {
        let windows: Vec<u8> = if two_windows { vec![10, 11] } else { vec![10] };
        for order in [[10u8, 11], [11, 10]] {
            for focused in PLACES {
                let picked = boot_window(focused.as_ref(), &order, &windows).copied();
                assert!(picked.is_some_and(|w| windows.contains(&w)));
                if let Some(f) = focused.filter(|f| windows.contains(f)) {
                    assert_eq!(picked, Some(f));
                }
                for profile in PROFILES {
                    for active in [None, Some(0u8), Some(1), Some(2)] {
                        let target = BootTarget {
                            window: picked,
                            profile,
                            active_tab: active,
                        };
                        for homes in 0..1728u32 {
                            for positions in 0..8u8 {
                                let full: Vec<ModelTab> = (0..TABS)
                                    .map(|key| {
                                        let home = (homes / 12u32.pow(u32::from(key))) % 12;
                                        ModelTab {
                                            key,
                                            position: (positions >> key) & 1,
                                            window: PLACES[(home / 3) as usize],
                                            profile: PROFILES[(home % 3) as usize],
                                        }
                                    })
                                    .collect();
                                let eager_of = |t: &ModelTab| {
                                    target.eager_tab(&t.key, t.window.as_ref(), t.profile.as_ref())
                                };
                                let eager: Vec<ModelTab> =
                                    full.iter().copied().filter(|t| eager_of(t)).collect();
                                let deferred: Vec<ModelTab> =
                                    full.iter().copied().filter(|t| !eager_of(t)).collect();
                                let order_rows = |a: &ModelTab, b: &ModelTab| {
                                    a.position.cmp(&b.position).then(a.key.cmp(&b.key))
                                };
                                let merged = merge_ordered(eager, deferred, order_rows);
                                let mut expected = full.clone();
                                expected.sort_by(order_rows);
                                assert_eq!(merged, expected);
                                if let Some(a) = active {
                                    assert!(full.iter().filter(|t| t.key == a).all(&eager_of));
                                }
                                for t in
                                    full.iter().filter(|t| eager_of(t) && Some(t.key) != active)
                                {
                                    assert_eq!(
                                        (t.window, t.profile),
                                        (target.window, target.profile)
                                    );
                                }
                                cases += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 2 * 2 * 4 * 3 * 4 * 1728 * 8);
}
