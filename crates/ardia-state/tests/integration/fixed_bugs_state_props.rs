use crate::common::{T0, World, check_invariants, reloaded};
use ardia_state::actions::{Action, GroupPatch, PageUpdate};
use ardia_state::bookmarks::{BAR_ROOT, BookmarkNode, BookmarkTree, OTHER_ROOT};
use ardia_state::downloads::{Download, DownloadList, DownloadState, engine_profile_of_folder};
use ardia_state::group_unload::{Minus, unload_group};
use ardia_state::groups::{GroupColor, MAX_GROUP_DEPTH, TabGroup, depth, fold_past_the_limit};
use ardia_state::ids::{BookmarkId, GroupId, ProfileId, SplitId, TabId, WindowId};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::settings::{AfterClosingTab, SettingsPatch};
use ardia_state::splits::{SplitSlot, SplitView};
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use indexmap::IndexMap;
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

fn finite_or_wild_size() -> impl Strategy<Value = f64> {
    prop_oneof![
        4 => 0.001f64..100.0,
        1 => -10.0f64..=0.0,
        1 => Just(1e-12),
        1 => Just(1e12),
        1 => Just(0.5),
    ]
}

fn any_doc_with_split(
    sizes: Vec<f64>,
    duplicate_tab: bool,
) -> (Map<String, Value>, WindowId, Vec<TabId>) {
    let mut w = World::new();
    let win = w.open();
    let mut ids = Vec::new();
    for i in 0..sizes.len().clamp(2, 4) {
        ids.push(w.open_tab(&win, &format!("https://pane{i}.example/")));
    }
    let mut doc = match w.state.to_session_value() {
        Value::Object(map) => map,
        _ => unreachable!(),
    };
    let slots: Vec<Value> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let tab_id = if duplicate_tab && i == 1 { &ids[0] } else { id };
            json!({
                "size": sizes.get(i).copied().unwrap_or(0.5),
                "tabId": tab_id.as_str(),
            })
        })
        .collect();
    doc.insert(
        "splits".into(),
        json!([{
            "id": "sp-prop",
            "windowId": win.as_str(),
            "orientation": "horizontal",
            "slots": slots,
        }]),
    );
    (doc, win, ids)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 120, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn saved_splits_with_arbitrary_sizes_restore_normalized_panes(
        sizes in proptest::collection::vec(finite_or_wild_size(), 2..=3)
    ) {
        let all_positive = sizes.iter().all(|s| s.is_finite() && *s > 0.0);
        let (doc, win, ids) = any_doc_with_split(sizes.clone(), false);
        let (mut data, dropped) = session_from_doc(doc, LoadOptions::default());
        if all_positive {
            prop_assert_eq!(data.splits.len(), 1);
            let state = BrowserState::from_session(data, T0);
            check_invariants(&state);
            prop_assert_eq!(state.splits.len(), 1);
            let split = state.splits.values().next().unwrap();
            prop_assert_eq!(split.slots.len(), sizes.len());
            let total: f64 = split.slots.iter().map(SplitSlot::size).sum();
            prop_assert!((total - 1.0).abs() <= 1e-4, "total={}", total);
            for slot in &split.slots {
                prop_assert!(slot.size().is_finite() && slot.size() > 0.0);
            }
        } else {
            prop_assert_eq!(data.splits.len(), 0);
            prop_assert!(dropped >= 1);
            let raw_slots: Vec<SplitSlot> = ids
                .iter()
                .zip(sizes.iter())
                .map(|(id, &size)| SplitSlot::Pane {
                    size,
                    tab_id: id.clone(),
                })
                .collect();
            let sid = SplitId::new("sp-wild");
            data.splits.insert(
                sid.clone(),
                SplitView::new(sid, win, Orientation::Horizontal, raw_slots),
            );
            let state = BrowserState::from_session(data, T0);
            check_invariants(&state);
            prop_assert_eq!(state.splits.len(), 1);
            let split = state.splits.values().next().unwrap();
            let total: f64 = split.slots.iter().map(SplitSlot::size).sum();
            prop_assert!((total - 1.0).abs() <= 1e-4, "total={}", total);
            for slot in &split.slots {
                prop_assert!(slot.size().is_finite() && slot.size() > 0.0);
            }
        }
    }

    #[test]
    fn saved_splits_never_restore_a_tab_in_two_panes(
        sizes in proptest::collection::vec(0.1f64..5.0, 2..=4)
    ) {
        let count = sizes.len();
        let (doc, _, ids) = any_doc_with_split(sizes, true);
        let (data, _) = session_from_doc(doc, LoadOptions::default());
        prop_assert_eq!(data.splits.len(), 1);
        let (state, repaired) = BrowserState::hydrate(data, T0);
        check_invariants(&state);
        prop_assert!(repaired > 0);
        if count <= 3 {
            prop_assert!(state.splits.is_empty());
        } else {
            prop_assert_eq!(state.splits.len(), 1);
            let panes = state.splits.values().next().unwrap().tab_ids();
            let unique: HashSet<&TabId> = panes.iter().collect();
            prop_assert_eq!(panes.len(), 2);
            prop_assert_eq!(unique.len(), 2);
            prop_assert!(!panes.contains(&ids[0]));
        }
    }

    #[test]
    fn split_made_with_shared_tabs_across_windows_lists_each_tab_once(
        extra_tabs in 1usize..4,
        pin_first in any::<bool>(),
        focus_other in any::<bool>(),
        horizontal in any::<bool>(),
    ) {
        let mut w = World::new();
        let w1 = w.open();
        w.open_tab(&w1, "https://shared-a.example/");
        let w2 = w.act(Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://shared-b.example/".into()),
            frame: None,
        }).window.unwrap();
        for i in 0..extra_tabs {
            let t = w.open_tab(&w1, &format!("https://shared{i}.example/"));
            if pin_first && i == 0 {
                let _ = w.try_act(Action::SetPin { tab: t, pin: Some(TabPin::Row) });
            }
        }
        w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("shareTabsAcrossWindows", true),
            from_sync: false,
        });
        if focus_other {
            w.act(Action::FocusWindow { window: w2.clone() });
        }
        let w2_keys: HashSet<String> = w
            .order(&w2)
            .into_iter()
            .map(|t| w.state.tabs[&t].pin_key().to_owned())
            .collect();
        let mirrored_in_w1: Vec<TabId> = w
            .order(&w1)
            .into_iter()
            .filter(|t| {
                let tab = &w.state.tabs[t];
                tab.pin.is_none() && w2_keys.contains(tab.pin_key())
            })
            .take(2)
            .collect();
        prop_assert_eq!(mirrored_in_w1.len(), 2);
        let shared_keys: Vec<String> = mirrored_in_w1
            .iter()
            .map(|t| w.state.tabs[t].pin_key().to_owned())
            .collect();
        for key in &shared_keys {
            prop_assert!(w2_keys.contains(key));
        }
        let orientation = if horizontal { Orientation::Horizontal } else { Orientation::Vertical };
        let res = w.try_act(Action::SplitTabs { tabs: mirrored_in_w1, orientation });
        prop_assert!(res.is_ok(), "shared split failed: {:?}", res.err());
        prop_assert!(!w.state.splits.is_empty());
        check_invariants(&w.state);
        for win in w.state.windows.values() {
            let unique_ids: HashSet<&TabId> = win.tab_ids.iter().collect();
            prop_assert_eq!(unique_ids.len(), win.tab_ids.len());
            let unique_keys: HashSet<&str> = win
                .tab_ids
                .iter()
                .map(|t| w.state.tabs[t].pin_key())
                .collect();
            prop_assert_eq!(unique_keys.len(), win.tab_ids.len());
        }
        for split in w.state.splits.values() {
            let panes = split.tab_ids();
            let unique: HashSet<&TabId> = panes.iter().collect();
            prop_assert_eq!(unique.len(), panes.len());
        }
    }

    #[test]
    fn stored_bookmark_folder_cycles_always_load_acyclic_under_roots(
        folder_count in 1usize..12,
        parent_edges in proptest::collection::vec(0usize..15, 12),
        url_count in 0usize..8,
        url_parents in proptest::collection::vec(0usize..14, 8),
    ) {
        let bar = BookmarkId::new(format!("{BAR_ROOT}@default"));
        let other = BookmarkId::new(format!("{OTHER_ROOT}@default"));
        let folder_ids: Vec<BookmarkId> = (0..folder_count)
            .map(|i| BookmarkId::new(format!("f{i}")))
            .collect();
        let mut children_map: HashMap<BookmarkId, Vec<BookmarkId>> = HashMap::new();
        let mut nodes: Vec<BookmarkNode> = Vec::new();
        let mut parents_chosen: Vec<BookmarkId> = Vec::new();
        for (i, fid) in folder_ids.iter().enumerate() {
            let edge = parent_edges[i] % (folder_count + 2);
            let parent = if edge == folder_count {
                bar.clone()
            } else if edge == folder_count + 1 {
                other.clone()
            } else {
                folder_ids[edge].clone()
            };
            children_map.entry(parent.clone()).or_default().push(fid.clone());
            parents_chosen.push(parent);
        }
        for (i, parent_pick) in url_parents.iter().enumerate().take(url_count) {
            let uid = BookmarkId::new(format!("u{i}"));
            let edge = *parent_pick % (folder_count + 2);
            let parent = if edge == folder_count {
                bar.clone()
            } else if edge == folder_count + 1 {
                other.clone()
            } else {
                folder_ids[edge].clone()
            };
            children_map.entry(parent.clone()).or_default().push(uid.clone());
            nodes.push(BookmarkNode::Url {
                id: uid,
                parent_id: parent,
                title: format!("Site {i}"),
                url: format!("https://b{i}.example/"),
                favicon: None,
                added_at: T0,
                sync_key: None,
            });
        }
        for (i, fid) in folder_ids.iter().enumerate() {
            nodes.push(BookmarkNode::Folder {
                id: fid.clone(),
                parent_id: Some(parents_chosen[i].clone()),
                title: format!("Folder {i}"),
                children: children_map.remove(fid).unwrap_or_default(),
                added_at: T0,
                sync_key: None,
            });
        }
        nodes.push(BookmarkNode::Folder {
            id: bar.clone(),
            parent_id: None,
            title: "Bookmarks Bar".into(),
            children: children_map.remove(&bar).unwrap_or_default(),
            added_at: T0,
            sync_key: None,
        });
        nodes.push(BookmarkNode::Folder {
            id: other.clone(),
            parent_id: None,
            title: "Other Bookmarks".into(),
            children: children_map.remove(&other).unwrap_or_default(),
            added_at: T0,
            sync_key: None,
        });
        let tree = BookmarkTree::from_nodes("default", nodes, T0);
        for fid in &folder_ids {
            let mut seen = HashSet::new();
            let mut cursor = Some(fid.clone());
            while let Some(id) = cursor {
                prop_assert!(seen.insert(id.clone()), "cycle detected at {id}");
                if id == bar || id == other {
                    break;
                }
                cursor = tree.get(id.as_str()).and_then(BookmarkNode::parent).cloned();
            }
            prop_assert!(
                seen.contains(&bar) || seen.contains(&other),
                "folder {fid} did not reach a root: {seen:?}"
            );
        }
    }

    #[test]
    fn saved_profile_and_window_orders_dedup_ids_and_count_missing_window_repairs(
        extra_profiles in 1usize..4,
        extra_windows in 1usize..4,
        dup_mask in proptest::collection::vec(0usize..10, 2..16),
        missing_count in 0usize..5,
    ) {
        let mut w = World::new();
        let _ = w.open();
        for i in 0..extra_profiles {
            let _ = w.act(Action::CreateProfile {
                name: format!("P{i}"),
                color: None,
                icon: None,
            });
        }
        for _ in 0..extra_windows {
            let _ = w.open();
        }
        let mut doc = match w.state.to_session_value() {
            Value::Object(m) => m,
            _ => unreachable!(),
        };
        let real_windows: Vec<String> = w.state.window_order.iter().map(|id| id.as_str().to_owned()).collect();
        let real_profiles: Vec<String> = w.state.profile_order.iter().map(|id| id.as_str().to_owned()).collect();
        let mut corrupted_windows: Vec<Value> = dup_mask
            .iter()
            .map(|i| Value::String(real_windows[*i % real_windows.len()].clone()))
            .collect();
        for m in 0..missing_count {
            corrupted_windows.push(Value::String(format!("missing-window-{m}")));
        }
        let corrupted_profiles: Vec<Value> = dup_mask
            .iter()
            .map(|i| Value::String(real_profiles[*i % real_profiles.len()].clone()))
            .collect();
        doc.insert("windowOrder".into(), Value::Array(corrupted_windows));
        doc.insert("profileOrder".into(), Value::Array(corrupted_profiles));

        let (data, _) = session_from_doc(doc, LoadOptions::default());
        let (state, repaired) = BrowserState::hydrate(data, T0);
        let unique_w: HashSet<&WindowId> = state.window_order.iter().collect();
        let unique_p: HashSet<&ProfileId> = state.profile_order.iter().collect();
        prop_assert_eq!(unique_w.len(), state.window_order.len());
        prop_assert_eq!(unique_p.len(), state.profile_order.len());
        prop_assert!(repaired >= missing_count);
        check_invariants(&state);
    }

    #[test]
    fn nested_groups_always_fold_to_max_group_depth(chain_len in 1usize..64) {
        let win = WindowId::new("w1");
        let prof = ProfileId::new("p1");
        let tab = TabId::new("t1");
        let mut groups: ardia_state::groups::Groups = IndexMap::new();
        for i in 0..chain_len {
            let id = GroupId::new(format!("g{i}"));
            let mut g = TabGroup::new(
                id.clone(),
                win.clone(),
                prof.clone(),
                vec![tab.clone()],
                T0,
            );
            g.name = format!("G{i}");
            if i > 0 {
                g.parent_id = Some(GroupId::new(format!("g{}", i - 1)));
            }
            groups.insert(id, Arc::new(g));
        }
        let _ = fold_past_the_limit(&mut groups);
        for id in groups.keys() {
            prop_assert!(depth(&groups, id.as_str()) <= MAX_GROUP_DEPTH);
            let mut seen = HashSet::from([id]);
            let mut cursor = groups[id].parent_id.as_ref();
            while let Some(parent) = cursor {
                prop_assert!(seen.insert(parent), "cycle through {}", parent);
                cursor = groups.get(parent).and_then(|g| g.parent_id.as_ref());
            }
        }
    }

    #[test]
    fn closing_last_tab_of_one_profile_keeps_window_and_other_profiles_tabs(
        other_profile_tabs in 1usize..5,
    ) {
        let mut w = World::new();
        let win = w.open();
        let p2 = w
            .act(Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        let _ = w.act(Action::SwitchProfile {
            window: win.clone(),
            profile: p2.clone(),
        });
        let mut p2_urls = Vec::new();
        for i in 0..other_profile_tabs {
            let url = format!("https://work{i}.example/");
            let _ = w.open_tab(&win, &url);
            p2_urls.push(url);
        }
        let p1 = w.default_profile();
        let _ = w.act(Action::SwitchProfile {
            window: win.clone(),
            profile: p1.clone(),
        });
        let p1_tabs: Vec<TabId> = w
            .state
            .view_tabs(win.as_str(), Some(&p1))
            .iter()
            .map(|t| t.id.clone())
            .collect();
        let _ = w.act(Action::CloseTabs {
            tabs: p1_tabs,
            last_closes_window: true,
        });
        check_invariants(&w.state);
        prop_assert!(w.state.windows.contains_key(&win));
        let remaining_p2: Vec<String> = w
            .state
            .view_tabs(win.as_str(), Some(&p2))
            .iter()
            .map(|t| t.url.clone())
            .collect();
        for url in &p2_urls {
            prop_assert!(remaining_p2.contains(url));
        }
    }

    #[test]
    fn closing_tab_opened_over_top_app_returns_to_that_top_app(
        extra_regular in 0usize..4,
        via_link in any::<bool>(),
    ) {
        let mut w = World::new();
        let win = w.open();
        let _ = w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
            from_sync: false,
        });
        let top_app = w.open_tab(&win, "https://mail.example/");
        let _ = w.act(Action::SetPin {
            tab: top_app.clone(),
            pin: Some(TabPin::TILE),
        });
        for i in 0..extra_regular {
            let _ = w.open_tab(&win, &format!("https://other{i}.example/"));
        }
        let _ = w.act(Action::ActivateTab { tab: top_app.clone() });
        let child = if via_link {
            w.open_child(&win, &top_app, "https://thread.example/", false)
        } else {
            w.open_tab(&win, "https://thread.example/")
        };
        prop_assert_eq!(&w.active(&win), &child);
        let _ = w.act(Action::CloseTabs {
            tabs: vec![child],
            last_closes_window: false,
        });
        check_invariants(&w.state);
        prop_assert_eq!(w.active(&win), top_app);
    }

    #[test]
    fn repeated_cmd_w_always_terminates_without_looping(
        pins in proptest::collection::vec((0u8..3, any::<bool>()), 1..6),
        regulars in 0usize..4,
    ) {
        let mut w = World::new();
        let win = w.open();
        for (i, (kind, audible)) in pins.iter().enumerate() {
            let t = w.open_tab(&win, &format!("https://pin{i}.example/"));
            let _ = w.act(Action::UpdatePage {
                tab: t.clone(),
                update: PageUpdate {
                    url: Some(format!("https://pin{i}.example/")),
                    audible: Some(*audible),
                    loading: Some(false),
                    ..PageUpdate::default()
                },
            });
            let pin = match kind % 2 {
                0 => Some(TabPin::TILE),
                _ => Some(TabPin::Row),
            };
            let _ = w.act(Action::SetPin { tab: t, pin });
        }
        for i in 0..regulars {
            let _ = w.open_tab(&win, &format!("https://reg{i}.example/"));
        }
        let limit = (pins.len() + regulars + 4) * 3;
        let mut closed_window = false;
        for _ in 0..limit {
            let Some(active) = w.state.active_tab(win.as_str()).map(|t| t.id.clone()) else {
                closed_window = true;
                break;
            };
            let _ = w.try_act(Action::CloseTabs {
                tabs: vec![active],
                last_closes_window: true,
            });
            check_invariants(&w.state);
            if !w.state.windows.contains_key(&win) {
                closed_window = true;
                break;
            }
        }
        prop_assert!(closed_window, "Cmd+W looped without closing window after {limit} presses");
    }

    #[test]
    fn forget_tabs_never_adds_recently_closed_entries(
        tab_count in 2usize..7,
        forget_mask in proptest::collection::vec(any::<bool>(), 2..7),
    ) {
        let mut w = World::new();
        let win = w.open();
        let mut tabs = Vec::new();
        for i in 0..tab_count {
            tabs.push(w.open_tab(&win, &format!("https://forget{i}.example/")));
        }
        let before_closed = w.state.closed.tabs.len();
        let to_forget: Vec<TabId> = tabs
            .iter()
            .zip(forget_mask.iter())
            .filter(|&(_, keep)| *keep)
            .map(|(t, _)| t.clone())
            .collect();
        if !to_forget.is_empty() {
            let _ = w.try_act(Action::ForgetTabs { tabs: to_forget.clone() });
            check_invariants(&w.state);
            prop_assert_eq!(w.state.closed.tabs.len(), before_closed);
            for t in &to_forget {
                prop_assert!(!w.state.tabs.contains_key(t));
            }
        }
    }

    #[test]
    fn reopen_closed_tab_from_group_returns_to_its_group(
        group_size in 2usize..6,
        close_idx in 0usize..6,
    ) {
        let mut w = World::new();
        let win = w.open();
        let mut tabs = Vec::new();
        for i in 0..group_size {
            tabs.push(w.open_tab(&win, &format!("https://grp{i}.example/")));
        }
        let gid = w
            .act(Action::CreateGroup {
                tabs: tabs.clone(),
                name: "Work".into(),
            })
            .group
            .unwrap();
        let target = tabs[close_idx % tabs.len()].clone();
        let target_url = w.state.tabs[&target].url.clone();
        let _ = w.act(Action::CloseTabs {
            tabs: vec![target],
            last_closes_window: false,
        });
        let reopened = w
            .act(Action::ReopenClosed {
                window: Some(win.clone()),
            })
            .tab
            .unwrap();
        check_invariants(&w.state);
        prop_assert_eq!(&w.state.tabs[&reopened].url, &target_url);
        prop_assert!(
            w.state.groups.get(&gid).is_some_and(|g| g.tab_ids.contains(&reopened)),
            "reopened tab did not return to group {gid}"
        );
    }

    #[test]
    fn cycle_tab_reaches_restored_and_asleep_tabs_and_skips_unloaded_pins(
        regular_count in 1usize..5,
        sleep_mask in proptest::collection::vec(any::<bool>(), 1..5),
        pin_count in 1usize..4,
        forward in any::<bool>(),
    ) {
        let mut w = World::new();
        let win = w.open();
        let mut unloaded_pins = HashSet::new();
        for i in 0..pin_count {
            let p = w.open_tab(&win, &format!("https://pin{i}.example/"));
            let _ = w.act(Action::SetPin { tab: p.clone(), pin: Some(TabPin::Row) });
            let _ = w.act(Action::SleepTabs { tabs: vec![p.clone()] });
            let _ = w.act(Action::ForgetPages { tabs: vec![p.clone()] });
            unloaded_pins.insert(p);
        }
        let mut regular_ids = Vec::new();
        for i in 0..regular_count {
            let t = w.open_tab(&win, &format!("https://reg{i}.example/"));
            let _ = w.act(Action::ForgetPages { tabs: vec![t.clone()] });
            if sleep_mask[i % sleep_mask.len()] {
                let _ = w.act(Action::SleepTabs { tabs: vec![t.clone()] });
            }
            regular_ids.push(t);
        }
        for pin in &unloaded_pins {
            prop_assert!(ardia_state::pin_share::is_unloaded_pin(&w.state, pin));
        }
        for reg in &regular_ids {
            prop_assert!(!ardia_state::pin_share::is_unloaded_pin(&w.state, reg));
        }
        let _ = w.act(Action::ActivateTab { tab: regular_ids[0].clone() });
        let mut visited = HashSet::new();
        visited.insert(w.active(&win));
        let delta = if forward { 1 } else { -1 };
        for _ in 0..(regular_count + pin_count + 4) {
            let _ = w.act(Action::CycleTab { window: win.clone(), delta });
            check_invariants(&w.state);
            visited.insert(w.active(&win));
        }
        for reg in &regular_ids {
            prop_assert!(visited.contains(reg), "CycleTab missed regular tab {reg}");
        }
    }

    #[test]
    fn moving_group_to_another_profile_moves_whole_subtree_and_keeps_invariants(
        root_tabs in 2usize..5,
        child_tabs in 1usize..4,
        pinned in any::<bool>(),
    ) {
        let mut w = World::new();
        let win = w.open();
        let p2 = w
            .act(Action::CreateProfile {
                name: "Target".into(),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        let mut all_tabs = Vec::new();
        for i in 0..(root_tabs + child_tabs) {
            all_tabs.push(w.open_tab(&win, &format!("https://sub{i}.example/")));
        }
        let parent_group = w
            .act(Action::GroupTabs {
                tabs: all_tabs.clone(),
                name: "Parent".into(),
                pinned,
            })
            .group
            .unwrap();
        let sub_slice = all_tabs[root_tabs..].to_vec();
        let child_group = w
            .act(Action::GroupTabs {
                tabs: sub_slice.clone(),
                name: "Child".into(),
                pinned,
            })
            .group
            .unwrap();
        let moved = w
            .try_act(Action::MoveGroupToProfile {
                group: parent_group.clone(),
                profile: p2.clone(),
                background: false,
                place: None,
            })
            .expect("MoveGroupToProfile should succeed");
        check_invariants(&w.state);
        let new_root = moved.group.expect("MoveGroupToProfile returns fresh root id");
        prop_assert!(!w.state.groups.contains_key(&parent_group));
        prop_assert!(!w.state.groups.contains_key(&child_group));
        let pg = w.state.groups.get(&new_root).expect("moved root group exists");
        prop_assert_eq!(&pg.profile_id, &p2);
        prop_assert_eq!(pg.tab_ids.len(), all_tabs.len());
        for t in &all_tabs {
            prop_assert!(pg.tab_ids.contains(t));
            prop_assert_eq!(&w.state.tabs[t].profile_id, &p2);
        }
        let moved_child = w
            .state
            .groups
            .values()
            .find(|g| g.parent_id.as_ref() == Some(&new_root))
            .expect("moved child group exists under fresh root");
        prop_assert_eq!(&moved_child.profile_id, &p2);
        prop_assert_eq!(moved_child.tab_ids.len(), sub_slice.len());
        for t in &sub_slice {
            prop_assert!(moved_child.tab_ids.contains(t));
        }
    }

    #[test]
    fn pinned_folder_minus_folds_and_unloads_tabs_preserving_invariants(
        tab_count in 2usize..6,
        shown_when_folded in any::<bool>(),
    ) {
        let mut w = World::new();
        let win = w.open();
        let mut tabs = Vec::new();
        for i in 0..tab_count {
            let t = w.open_tab(&win, &format!("https://pf{i}.example/"));
            let _ = w.act(Action::MarkPageMade { tab: t.clone(), engine: None });
            tabs.push(t);
        }
        let gid = w
            .act(Action::GroupTabs {
                tabs: tabs.clone(),
                name: "PinnedFolder".into(),
                pinned: true,
            })
            .group
            .unwrap();
        let minus = if shown_when_folded {
            Minus::ShownWhenFolded
        } else {
            Minus::HiddenWhenFolded
        };
        let actions = unload_group(&w.state, &gid, minus);
        prop_assert!(!actions.is_empty());
        for act in actions {
            let _ = w.try_act(act);
            check_invariants(&w.state);
        }
        if let Some(g) = w.state.groups.get(&gid) {
            prop_assert!(g.collapsed);
        }
    }

    #[test]
    fn switching_profile_clears_previous_peek_and_focuses_non_parked_tab(
        p1_tabs in 1usize..4,
        p2_tabs in 1usize..4,
    ) {
        let mut w = World::new();
        let win = w.open();
        let p2 = w
            .act(Action::CreateProfile {
                name: "Second".into(),
                color: None,
                icon: None,
            })
            .profile
            .unwrap();
        for i in 0..p1_tabs {
            let _ = w.open_tab(&win, &format!("https://p1-{i}.example/"));
        }
        let _ = w.act(Action::OpenPeek {
            window: win.clone(),
            url: "https://peeked.example/".into(),
            source: None,
        });
        prop_assert!(w.state.shown_peek(win.as_str()).is_some());
        let _ = w.act(Action::SwitchProfile {
            window: win.clone(),
            profile: p2,
        });
        check_invariants(&w.state);
        prop_assert!(w.state.shown_peek(win.as_str()).is_none());
        for i in 0..p2_tabs {
            let _ = w.open_tab(&win, &format!("https://p2-{i}.example/"));
        }
        check_invariants(&w.state);
    }

    #[test]
    fn download_profile_path_normalization_is_idempotent_and_newest_first(
        starts in proptest::collection::vec(1_000f64..9_000_000.0, 2..12),
        folder in prop_oneof![
            Just("Default"),
            Just("Profile 1"),
            Just("/Users/test/Library/Application Support/Ardia/Chromium/Profile 2"),
            Just("C:\\Users\\test\\AppData\\Local\\Ardia\\Chromium\\Profile 3\\"),
            Just("profile/nested/Custom"),
        ],
    ) {
        let norm1 = engine_profile_of_folder(folder);
        let norm2 = engine_profile_of_folder(norm1);
        prop_assert_eq!(norm1, norm2);
        prop_assert!(!norm1.contains('/'));
        prop_assert!(!norm1.contains('\\'));

        let mut list = DownloadList::default();
        for (i, start_time) in starts.iter().enumerate() {
            let dl: Download = serde_json::from_value(json!({
                "id": format!("dl-{i}"),
                "url": format!("https://dl.example/f{i}"),
                "path": format!("/tmp/f{i}"),
                "state": "finished",
                "profile": norm1,
                "startTime": start_time,
            }))
            .unwrap();
            list.upsert(dl);
        }
        let saved = list.saved();
        let live: Vec<&Download> = list.items().iter().collect();
        for pair in live.windows(2) {
            prop_assert!(
                pair[0].start_time >= pair[1].start_time,
                "live download list not newest-first: {:?} < {:?}",
                pair[0].start_time,
                pair[1].start_time
            );
        }
        let reloaded_list = DownloadList::from_saved(saved);
        prop_assert_eq!(reloaded_list.len(), starts.len());
        let reloaded: Vec<&Download> = reloaded_list.items().iter().collect();
        for pair in reloaded.windows(2) {
            prop_assert!(
                pair[0].start_time >= pair[1].start_time,
                "reloaded download list not newest-first: {:?} < {:?}",
                pair[0].start_time,
                pair[1].start_time
            );
        }
        for item in reloaded_list.items() {
            prop_assert_ne!(item.state, DownloadState::Downloading);
        }
    }

    #[test]
    fn session_reload_is_idempotent_with_groups_splits_and_colors(
        color_idx in 0usize..9,
        tabs_n in 2usize..6,
    ) {
        let mut w = World::new();
        let win = w.open();
        let mut tabs = Vec::new();
        for i in 0..tabs_n {
            tabs.push(w.open_tab(&win, &format!("https://idem{i}.example/")));
        }
        let gid = w
            .act(Action::CreateGroup {
                tabs: tabs[..2].to_vec(),
                name: "Colors".into(),
            })
            .group
            .unwrap();
        let color = GroupColor::ALL[color_idx % GroupColor::ALL.len()];
        let _ = w.act(Action::UpdateGroup {
            group: gid,
            patch: GroupPatch {
                color: Some(Some(color)),
                icon: Some(Some("star".into())),
                ..GroupPatch::default()
            },
        });
        if tabs.len() >= 4 {
            let _ = w.try_act(Action::SplitTabs {
                tabs: tabs[2..4].to_vec(),
                orientation: Orientation::Horizontal,
            });
        }
        check_invariants(&w.state);
        let once = reloaded(&w.state, w.now + 1);
        check_invariants(&once);
        let twice = reloaded(&once, w.now + 1);
        prop_assert_eq!(once.session_json(), twice.session_json());
        let _ = SplitView::row_is_valid(&Value::Null);
    }

    #[test]
    fn bookmark_folder_looks_persist_across_moves_and_clear_on_delete(
        color_idx in 0usize..9,
        icon in prop_oneof![Just("star"), Just("heart"), Just("folder"), Just("rocket")],
    ) {
        let mut w = World::new();
        let _ = w.open();
        let profile = w.default_profile();
        let folder = w
            .act(Action::AddBookmarkFolder {
                profile: profile.clone(),
                parent: None,
                title: "Saved".into(),
                index: None,
            })
            .bookmark
            .unwrap();
        let color = GroupColor::ALL[color_idx % GroupColor::ALL.len()];
        let look = ardia_state::groups::FolderLook::new(Some(icon.into()), Some(color)).unwrap();
        let _ = w.act(Action::RememberFolderLooks {
            looks: vec![(folder.clone(), look.clone())],
        });
        prop_assert_eq!(w.state.folder_look(&folder), Some(look.clone()));

        let other_root = w.state.bookmarks_of(&profile).unwrap().other();
        let _ = w.act(Action::MoveBookmark {
            profile: profile.clone(),
            id: folder.clone(),
            parent: other_root,
            index: None,
        });
        prop_assert_eq!(w.state.folder_look(&folder), Some(look));

        let engine = w.state.engine_profile(&profile);
        let _ = w.act(Action::RemoveBookmark {
            profile,
            id: folder.clone(),
        });
        check_invariants(&w.state);
        let orphaned = w.state.orphaned_folder_looks(&engine);
        prop_assert!(
            orphaned.contains(&folder),
            "deleted bookmark folder was not reported as orphaned"
        );
        let _ = w.act(Action::ForgetFolderLooks {
            engine,
            folders: orphaned,
        });
        prop_assert_eq!(
            w.state.folder_look(&folder),
            None,
            "forgotten bookmark folder kept its saved icon/color"
        );
    }

    #[test]
    fn previously_active_close_skips_sleeping_tabs_when_awake_tab_exists(
        sleeper_count in 1usize..5,
    ) {
        let mut w = World::new();
        let win = w.open();
        let _ = w.act(Action::UpdateSettings {
            patch: SettingsPatch::new().set("afterClosingTab", AfterClosingTab::PreviouslyActive),
            from_sync: false,
        });
        let awake = w.open_tab(&win, "https://awake.example/");
        let _ = w.act(Action::MarkPageMade { tab: awake.clone(), engine: None });
        let mut sleepers = Vec::new();
        for i in 0..sleeper_count {
            let t = w.open_tab(&win, &format!("https://sleep{i}.example/"));
            let _ = w.act(Action::MarkPageMade { tab: t.clone(), engine: None });
            let _ = w.act(Action::ActivateTab { tab: t.clone() });
            sleepers.push(t);
        }
        let closing = w.open_tab(&win, "https://closing.example/");
        let _ = w.act(Action::SleepTabs { tabs: sleepers.clone() });
        let _ = w.act(Action::CloseTabs {
            tabs: vec![closing],
            last_closes_window: false,
        });
        check_invariants(&w.state);
        let active = w.active(&win);
        prop_assert!(
            !sleepers.contains(&active),
            "PreviouslyActive picked sleeping tab {} instead of awake {}",
            active,
            awake
        );
    }

    #[test]
    fn duplicate_tab_in_group_stays_in_group_and_honors_background_flag(
        group_size in 2usize..6,
        dup_idx in 0usize..6,
        background in any::<bool>(),
    ) {
        let mut w = World::new();
        let win = w.open();
        let mut tabs = Vec::new();
        for i in 0..group_size {
            tabs.push(w.open_tab(&win, &format!("https://dup{i}.example/")));
        }
        let gid = w
            .act(Action::CreateGroup {
                tabs: tabs.clone(),
                name: "DupGroup".into(),
            })
            .group
            .unwrap();
        let source = tabs[dup_idx % tabs.len()].clone();
        let _ = w.act(Action::ActivateTab { tab: source.clone() });
        let copy = w
            .act(Action::DuplicateTab {
                tab: source.clone(),
                background,
            })
            .tab
            .unwrap();
        check_invariants(&w.state);
        let group = w.state.groups.get(&gid).expect("group kept");
        let src_pos = group.tab_ids.iter().position(|t| t == &source).unwrap();
        let copy_pos = group.tab_ids.iter().position(|t| t == &copy).unwrap();
        prop_assert_eq!(copy_pos, src_pos + 1, "duplicate did not land right after source");
        if background {
            prop_assert_eq!(w.active(&win), source);
        } else {
            prop_assert_eq!(w.active(&win), copy);
        }
    }

    #[test]
    fn same_url_page_update_waking_asleep_tab_or_changing_title_is_not_progress_only(
        title in "[a-zA-Z0-9 ]{2,20}",
        can_go_back in any::<bool>(),
    ) {
        let mut w = World::new();
        let win = w.open();
        let tab = w.open_tab(&win, "https://same.example/");
        let _ = w.act(Action::MarkPageMade { tab: tab.clone(), engine: None });
        let _ = w.act(Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                url: Some("https://same.example/".into()),
                title: Some("Initial".into()),
                can_go_back: Some(!can_go_back),
                loading: Some(true),
                progress: Some(0.2),
                ..PageUpdate::default()
            },
        });
        let other = w.open_tab(&win, "https://other.example/");
        let _ = w.act(Action::ActivateTab { tab: other });
        let _ = w.act(Action::SleepTabs { tabs: vec![tab.clone()] });
        let out = w.act(Action::UpdatePage {
            tab,
            update: PageUpdate {
                url: Some("https://same.example/".into()),
                title: Some(title),
                can_go_back: Some(can_go_back),
                progress: Some(0.5),
                ..PageUpdate::default()
            },
        });
        prop_assert!(!out.changes.progress_only, "waking same-URL update was marked progress_only");
        prop_assert!(!out.changes.page_details_only, "waking same-URL update was marked page_details_only");
    }

    #[test]
    fn full_screen_remove_frame_keeps_frame_while_menu_bar_is_shown(
        menu_bar_shown in any::<bool>(),
        frame_size in 2u8..20,
    ) {
        let mut w = World::new();
        let win = w.open();
        let _ = w.act(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("pageFrame", frame_size)
                .set("pageFrameZeroInFullScreen", true),
            from_sync: false,
        });
        let inset = w.state.page_frame_inset_under_menu_bar(win.as_str(), true, menu_bar_shown);
        if menu_bar_shown {
            prop_assert!(inset > 0.0, "Remove dropped frame while menu bar was shown");
        } else {
            prop_assert_eq!(inset, 0.0);
        }
    }

    #[test]
    fn ctrl_tab_overrides_always_restore_switcher_control(
        rebind_next in any::<bool>(),
        rebind_prev in any::<bool>(),
    ) {
        use ardia_state::ctrl_tab_keys::{CtrlTabKeys, ctrl_tab_combos, ctrl_tab_keys, ctrl_tab_overrides};
        use ardia_state::shortcuts::{Platform, ShortcutMap, default_sources, set_override};
        let sources = default_sources(Platform::Mac, &[]);
        let base_map = ShortcutMap::resolve(&sources, &IndexMap::new());
        let combos = ctrl_tab_combos(&base_map).expect("mac combos");
        let mut overrides = IndexMap::new();
        if rebind_next {
            set_override(&mut overrides, "nextTab", Some(&combos.forward));
        }
        if rebind_prev {
            set_override(&mut overrides, "previousTab", Some(&combos.backward));
        }
        let custom_map = ShortcutMap::resolve(&sources, &overrides);
        if rebind_next || rebind_prev {
            prop_assert_eq!(ctrl_tab_keys(&custom_map), CtrlTabKeys::Custom);
        }
        let restored = ctrl_tab_overrides(&overrides, combos, &custom_map);
        let restored_map = ShortcutMap::resolve(&sources, &restored);
        prop_assert_eq!(ctrl_tab_keys(&restored_map), CtrlTabKeys::Switcher);
    }
}
