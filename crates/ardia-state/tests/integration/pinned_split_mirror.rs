use crate::common::{World, check_invariants, reloaded};
use ardia_state::actions::{Action, NewTab};
use ardia_state::model::{Orientation, TabPin};
use ardia_state::persistence::session::{LoadOptions, session_from_doc};
use ardia_state::splits::SplitSide;
use ardia_state::state::BrowserState;
use ardia_state::windows::WindowKind;
use ardia_state::{SplitId, TabId, WindowId};

fn host(w: &World, id: &TabId) -> String {
    let t = &w.state.tabs[id];
    let url = t
        .pinned_url
        .as_deref()
        .filter(|u| !u.is_empty())
        .unwrap_or(&t.url);
    url.trim_start_matches("https://")
        .split(['.', '/'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn panes_of(w: &World, win: &WindowId) -> Vec<Vec<String>> {
    w.state
        .splits
        .values()
        .filter(|v| v.window_id == *win)
        .map(|v| v.tab_ids().iter().map(|id| host(w, id)).collect())
        .collect()
}

fn split_in(w: &World, win: &WindowId) -> SplitId {
    w.state
        .splits
        .values()
        .find(|v| v.window_id == *win)
        .map(|v| v.id.clone())
        .unwrap_or_else(|| panic!("a split in {win}"))
}

fn window_at(w: &mut World, url: &str) -> WindowId {
    w.act(Action::OpenWindow {
        kind: WindowKind::Main,
        profile: None,
        url: Some(url.into()),
        frame: None,
    })
    .window
    .unwrap()
}

fn background(w: &mut World, win: &WindowId, url: &str) -> TabId {
    w.act(Action::NewTab {
        window: win.clone(),
        tab: NewTab {
            url: Some(url.into()),
            background: true,
            ..NewTab::default()
        },
    })
    .tab
    .unwrap()
}

struct SplitWindow {
    w: WindowId,
    b: TabId,
    c: TabId,
    split: SplitId,
}

fn split_window(w: &mut World) -> SplitWindow {
    let win = window_at(w, "https://a.com/");
    let b = background(w, &win, "https://b.com/");
    let c = background(w, &win, "https://c.com/");
    background(w, &win, "https://d.com/");
    let split = w
        .act(Action::SplitTabs {
            tabs: vec![b.clone(), c.clone()],
            orientation: Orientation::Horizontal,
        })
        .split
        .unwrap();
    SplitWindow {
        w: win,
        b,
        c,
        split,
    }
}

fn pin_row(w: &mut World, tabs: &[&TabId]) {
    w.act(Action::PinTabs {
        tabs: tabs.iter().map(|t| (*t).clone()).collect(),
        pin: Some(TabPin::Row),
    });
}

fn pinned_split(w: &mut World) -> (SplitWindow, WindowId) {
    let x = split_window(w);
    pin_row(w, &[&x.b]);
    let other = window_at(w, "https://z.com/");
    (x, other)
}

fn listed_once(w: &World, win: &WindowId) {
    let keys: Vec<&str> = w.state.windows[win]
        .tab_ids
        .iter()
        .map(|id| w.state.tabs[id].pin_key())
        .collect();
    let unique: std::collections::HashSet<&str> = keys.iter().copied().collect();
    assert_eq!(unique.len(), keys.len(), "each tab is listed once in {win}");
}

fn panes_together(w: &World, win: &WindowId) {
    let order = &w.state.windows[win].tab_ids;
    for v in w.state.splits.values().filter(|v| v.window_id == *win) {
        let at: Vec<usize> = v
            .tab_ids()
            .iter()
            .map(|id| order.iter().position(|t| t == id).unwrap())
            .collect();
        assert_eq!(
            at.iter().max().unwrap() - at.iter().min().unwrap(),
            at.len() - 1,
            "a split's panes sit together in {win}"
        );
    }
}

#[test]
fn a_pinned_split_shows_as_a_split_in_every_window() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    assert!(
        w.state.tabs[&x.c].pin == Some(TabPin::Row),
        "pinning one pane pins the split"
    );
    assert_eq!(panes_of(&w, &other), [["b", "c"]]);
    let copy = split_in(&w, &other);
    assert_ne!(copy, x.split);
    for id in w.state.splits[&copy].tab_ids() {
        let t = &w.state.tabs[&id];
        assert_eq!(t.window_id, other, "its own copies");
        assert_eq!(t.pin, Some(TabPin::Row));
    }
    let third = window_at(&mut w, "https://y.com/");
    assert_eq!(panes_of(&w, &third), [["b", "c"]]);
    for win in [&x.w, &other, &third] {
        listed_once(&w, win);
        panes_together(&w, win);
    }
    check_invariants(&w.state);
}

#[test]
fn orientation_and_separating_follow_in_every_window() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    w.act(Action::FlipSplit {
        split: x.split.clone(),
    });
    let flipped = w.state.splits[&x.split].orientation;
    assert_ne!(flipped, Orientation::Horizontal);
    assert_eq!(
        w.state.splits[&split_in(&w, &other)].orientation,
        flipped,
        "orientation follows"
    );
    w.act(Action::RemoveFromSplit { tab: x.b.clone() });
    assert!(panes_of(&w, &x.w).is_empty());
    assert!(
        panes_of(&w, &other).is_empty(),
        "separating it in one window separates it everywhere"
    );
    let rows = |win: &WindowId| {
        w.state.windows[win]
            .tab_ids
            .iter()
            .filter(|id| w.state.tabs[*id].pin == Some(TabPin::Row))
            .count()
    };
    assert_eq!(rows(&other), 2, "two pinned rows remain");
    check_invariants(&w.state);
}

#[test]
fn unsplitting_in_the_mirror_window_follows_everywhere() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    w.act(Action::FocusWindow {
        window: other.clone(),
    });
    let copy = split_in(&w, &other);
    w.act(Action::Unsplit { split: copy });
    assert!(panes_of(&w, &other).is_empty());
    assert!(
        panes_of(&w, &x.w).is_empty(),
        "the source follows its mirror"
    );
    check_invariants(&w.state);
}

#[test]
fn a_pane_added_to_a_pinned_split_follows_in_the_other_window() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    w.act(Action::FocusWindow {
        window: x.w.clone(),
    });
    w.act(Action::ActivateTab { tab: x.c.clone() });
    let added = w
        .act(Action::OpenSplitPane {
            window: x.w.clone(),
            side: SplitSide::Bottom,
            url: Some("https://e.com/".into()),
        })
        .tab
        .unwrap();
    assert_eq!(w.state.tabs[&added].pin, Some(TabPin::Row));
    assert_eq!(panes_of(&w, &x.w), [["b", "c", "e"]]);
    assert_eq!(
        panes_of(&w, &other),
        [["b", "c", "e"]],
        "the other window keeps a split, now of three"
    );
    for win in [&x.w, &other] {
        listed_once(&w, win);
        panes_together(&w, win);
    }
    check_invariants(&w.state);
}

#[test]
fn closing_a_pane_in_the_mirror_keeps_the_split_everywhere() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    w.act(Action::FocusWindow {
        window: other.clone(),
    });
    let pane = w.state.splits[&split_in(&w, &other)].tab_ids()[0].clone();
    w.act(Action::ActivateTab { tab: pane.clone() });
    w.close(&[&pane]);
    assert_eq!(panes_of(&w, &other), [["b", "c"]]);
    assert_eq!(panes_of(&w, &x.w), [["b", "c"]]);
    assert!(w.state.splits.contains_key(&x.split));
    check_invariants(&w.state);
}

#[test]
fn unpinning_a_pinned_split_removes_it_from_every_window() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    w.act(Action::PinTabs {
        tabs: vec![x.b.clone()],
        pin: None,
    });
    assert_eq!(panes_of(&w, &x.w), [["b", "c"]], "the split stays a split");
    assert!(
        panes_of(&w, &other).is_empty(),
        "and leaves the other window"
    );
    assert!(
        w.urls(&other)
            .iter()
            .all(|u| !u.contains("b.com") && !u.contains("c.com"))
    );
    check_invariants(&w.state);
}

#[test]
fn a_split_inside_a_pinned_folder_is_mirrored() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://a.com/");
    let one = background(&mut w, &win, "https://one.com/");
    let two = background(&mut w, &win, "https://two.com/");
    let group = w
        .act(Action::GroupTabs {
            tabs: vec![one.clone(), two.clone()],
            name: "P".into(),
            pinned: true,
        })
        .group
        .unwrap();
    let other = window_at(&mut w, "https://z.com/");
    w.act(Action::FocusWindow {
        window: win.clone(),
    });
    w.act(Action::SplitTabs {
        tabs: vec![one, two],
        orientation: Orientation::Horizontal,
    });
    assert_eq!(panes_of(&w, &other), [["one", "two"]]);
    let key = w.state.groups[&group].pin_key().to_owned();
    let folder = w
        .state
        .groups
        .values()
        .find(|g| g.window_id == other && g.pin_key() == key)
        .expect("the folder in the other window");
    let panes = w.state.splits[&split_in(&w, &other)].tab_ids();
    assert!(
        panes.iter().all(|p| folder.tab_ids.contains(p)),
        "inside the folder"
    );
    panes_together(&w, &other);
    check_invariants(&w.state);
}

#[test]
fn a_split_with_a_top_app_or_an_unpinned_tab_stays_in_its_window() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://a.com/");
    let tile = background(&mut w, &win, "https://tile.com/");
    let row = background(&mut w, &win, "https://row.com/");
    w.act(Action::PinTabs {
        tabs: vec![tile.clone()],
        pin: Some(TabPin::TILE),
    });
    pin_row(&mut w, &[&row]);
    let other = window_at(&mut w, "https://z.com/");
    w.act(Action::FocusWindow {
        window: win.clone(),
    });
    w.act(Action::SplitTabs {
        tabs: vec![tile, row.clone()],
        orientation: Orientation::Horizontal,
    });
    assert_eq!(panes_of(&w, &win).len(), 1);
    assert!(panes_of(&w, &other).is_empty(), "a Top App's split stays");
    w.act(Action::Unsplit {
        split: split_in(&w, &win),
    });
    let loose = background(&mut w, &win, "https://loose.com/");
    let mut doc = session_doc(&w.state);
    let view = serde_json::json!({"id": "mixed", "windowId": win.as_str(), "orientation": "horizontal",
        "slots": [{"size": 0.5, "tabId": row}, {"size": 0.5, "tabId": loose}]});
    push_row(&mut doc, "splits", view);
    let w = World::from_state(loaded(doc, w.now + 1));
    assert_eq!(w.state.tabs[&loose].pin, None);
    assert_eq!(panes_of(&w, &win).len(), 1);
    assert!(
        panes_of(&w, &other).is_empty(),
        "a split with a list tab stays"
    );
    check_invariants(&w.state);
}

#[test]
fn resizing_is_not_mirrored() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    let copy = split_in(&w, &other);
    let before = w.state.splits[&copy].clone();
    w.act(Action::ResizeSplit {
        split: x.split,
        sizes: vec![0.3, 0.7],
    });
    assert_eq!(w.state.splits[&copy], before);
    check_invariants(&w.state);
}

#[test]
fn an_adopted_pinned_split_shows_in_the_other_window() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://a.com/");
    let row = background(&mut w, &win, "https://row.com/");
    let loose = background(&mut w, &win, "https://loose.com/");
    pin_row(&mut w, &[&row]);
    let other = window_at(&mut w, "https://z.com/");
    w.act(Action::FocusWindow {
        window: win.clone(),
    });
    w.act(Action::DropIntoSplit {
        tab: loose.clone(),
        anchor: row,
        side: SplitSide::Right,
    });
    assert_eq!(w.state.tabs[&loose].pin, Some(TabPin::Row));
    assert_eq!(panes_of(&w, &other), [["row", "loose"]]);
    check_invariants(&w.state);
}

fn session_doc(state: &BrowserState) -> serde_json::Map<String, serde_json::Value> {
    match state.to_session_value() {
        serde_json::Value::Object(doc) => doc,
        other => panic!("not an object: {other}"),
    }
}

fn row_mut<'a>(
    doc: &'a mut serde_json::Map<String, serde_json::Value>,
    table: &str,
    id: &str,
) -> &'a mut serde_json::Value {
    match doc.get_mut(table).unwrap() {
        serde_json::Value::Object(m) => m.get_mut(id).unwrap(),
        serde_json::Value::Array(a) => a.iter_mut().find(|v| v["id"] == id).unwrap(),
        _ => panic!("{table}"),
    }
}

fn push_row(
    doc: &mut serde_json::Map<String, serde_json::Value>,
    table: &str,
    row: serde_json::Value,
) {
    match doc.get_mut(table).unwrap() {
        serde_json::Value::Object(m) => {
            let id = row["id"].as_str().unwrap().to_owned();
            m.insert(id, row);
        }
        serde_json::Value::Array(a) => a.push(row),
        _ => panic!("{table}"),
    }
}

fn loaded(doc: serde_json::Map<String, serde_json::Value>, now: i64) -> BrowserState {
    let (data, _) = session_from_doc(doc, LoadOptions::default());
    BrowserState::from_session(data, now)
}

#[test]
fn a_pinned_split_survives_a_relaunch_in_every_window() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    let again = World::from_state(reloaded(&w.state, w.now + 1));
    assert_eq!(panes_of(&again, &x.w), [["b", "c"]]);
    assert_eq!(panes_of(&again, &other), [["b", "c"]]);
    let mut doc = session_doc(&w.state);
    let copy = split_in(&w, &other);
    match doc.get_mut("splits").unwrap() {
        serde_json::Value::Object(m) => {
            m.remove(copy.as_str());
        }
        serde_json::Value::Array(a) => a.retain(|v| v["id"] != copy.as_str()),
        _ => panic!("splits"),
    }
    let healed = World::from_state(loaded(doc, w.now + 2));
    assert_eq!(panes_of(&healed, &x.w), [["b", "c"]]);
    assert_eq!(
        panes_of(&healed, &other),
        [["b", "c"]],
        "a window that lost its copy of the split gets it back at load"
    );
    panes_together(&healed, &other);
    check_invariants(&healed.state);
}

#[test]
fn merging_never_folds_a_pinned_split_pane_into_another_windows_pin() {
    let mut w = World::new();
    let wa = window_at(&mut w, "https://y.com/");
    let a1 = background(&mut w, &wa, "https://x.com/");
    pin_row(&mut w, &[&a1]);
    let wb = window_at(&mut w, "https://z.com/");
    w.act(Action::FocusWindow { window: wa.clone() });
    let mut doc = session_doc(&w.state);
    let b_tabs: Vec<String> = w.state.windows[&wb]
        .tab_ids
        .iter()
        .map(|t| t.to_string())
        .collect();
    let copy = b_tabs
        .iter()
        .find(|t| w.state.tabs[t.as_str()].pin.is_some())
        .unwrap()
        .clone();
    let mut twin = row_mut(&mut doc, "tabs", &copy).clone();
    twin["id"] = "b2".into();
    twin.as_object_mut().unwrap().remove("pinKey");
    row_mut(&mut doc, "tabs", &copy)
        .as_object_mut()
        .unwrap()
        .remove("pinKey");
    push_row(&mut doc, "tabs", twin);
    let order = row_mut(&mut doc, "windows", wb.as_str())["tabIds"]
        .as_array_mut()
        .unwrap();
    let at = order.iter().position(|v| v == copy.as_str()).unwrap();
    order.insert(at + 1, "b2".into());
    let view = serde_json::json!({"id": "sp", "windowId": wb.as_str(), "orientation": "horizontal",
        "slots": [{"size": 0.5, "tabId": copy}, {"size": 0.5, "tabId": "b2"}]});
    push_row(&mut doc, "splits", view);
    let merged = World::from_state(loaded(doc, w.now + 1));
    let sp = &merged.state.splits[&SplitId::new("sp")];
    assert_eq!(sp.tab_ids().len(), 2, "B's split keeps its own two panes");
    assert_eq!(
        panes_of(&merged, &wa)
            .iter()
            .map(Vec::len)
            .collect::<Vec<_>>(),
        [2],
        "A gets the split too"
    );
    for win in [&wa, &wb] {
        let pins = merged.state.windows[win]
            .tab_ids
            .iter()
            .filter(|id| merged.state.tabs[*id].pin.is_some())
            .count();
        assert_eq!(pins, 3, "A's own pin and the split's two panes, in {win}");
        listed_once(&merged, win);
    }
    check_invariants(&merged.state);
}

#[test]
fn a_synced_pin_change_keeps_the_mirrored_splits() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    let ids_before: Vec<SplitId> = w.state.splits.keys().cloned().collect();
    let prev = w.state.clone();
    let mut next = w.state.clone();
    let key = w.state.tabs[&x.b].pin_key().to_owned();
    for t in std::sync::Arc::make_mut(&mut next.tabs).values_mut() {
        if t.pin_key() == key {
            std::sync::Arc::make_mut(t).custom_title = Some("Synced".into());
        }
    }
    let settled = next.settled_after(&prev, w.now + 1, &w.ids);
    let after = World::from_state(settled);
    assert_eq!(
        after.state.splits.keys().cloned().collect::<Vec<_>>(),
        ids_before,
        "the same splits, not rebuilt"
    );
    assert_eq!(panes_of(&after, &other), [["b", "c"]]);
    check_invariants(&after.state);
}

#[test]
fn unpinning_one_pane_of_a_three_pane_pinned_split_leaves_the_same_split_in_every_window() {
    let mut w = World::new();
    let (x, other) = pinned_split(&mut w);
    w.act(Action::FocusWindow {
        window: x.w.clone(),
    });
    w.act(Action::ActivateTab { tab: x.c.clone() });
    w.act(Action::OpenSplitPane {
        window: x.w.clone(),
        side: SplitSide::Bottom,
        url: Some("https://e.com/".into()),
    });
    assert_eq!(panes_of(&w, &other), [["b", "c", "e"]]);
    w.act(Action::SetPin {
        tab: x.c.clone(),
        pin: None,
    });
    let here: Vec<Vec<String>> = panes_of(&w, &x.w)
        .into_iter()
        .filter(|p| !p.contains(&"c".to_owned()))
        .collect();
    assert_eq!(
        here,
        panes_of(&w, &other),
        "the pinned panes form the same split in both windows"
    );
    for win in [&x.w, &other] {
        listed_once(&w, win);
        panes_together(&w, win);
    }
    check_invariants(&w.state);
}

#[test]
fn a_restored_split_of_two_pins_with_one_key_never_holds_a_tab_twice() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://a.com/");
    let one = background(&mut w, &win, "https://one.com/");
    let two = background(&mut w, &win, "https://two.com/");
    pin_row(&mut w, &[&one, &two]);
    let mut doc = session_doc(&w.state);
    row_mut(&mut doc, "tabs", two.as_str())["pinKey"] = one.as_str().into();
    let view = serde_json::json!({"id": "dup", "windowId": win.as_str(), "orientation": "horizontal",
        "slots": [{"size": 0.5, "tabId": one}, {"size": 0.5, "tabId": two}]});
    push_row(&mut doc, "splits", view);
    let w = World::from_state(loaded(doc, w.now + 1));
    for v in w.state.splits.values() {
        let panes = v.tab_ids();
        let unique: std::collections::HashSet<&TabId> = panes.iter().collect();
        assert_eq!(unique.len(), panes.len(), "a split holds each tab once");
    }
    listed_once(&w, &win);
    check_invariants(&w.state);
}

#[test]
fn a_restored_split_of_pins_with_one_key_never_erases_another_valid_split() {
    let mut w = World::new();
    let win = window_at(&mut w, "https://a.com/");
    let one = background(&mut w, &win, "https://one.com/");
    let two = background(&mut w, &win, "https://two.com/");
    let three = background(&mut w, &win, "https://three.com/");
    let four = background(&mut w, &win, "https://four.com/");
    pin_row(&mut w, &[&one, &two, &three, &four]);
    let other = window_at(&mut w, "https://z.com/");
    let mut doc = session_doc(&w.state);
    for t in [&two, &three] {
        row_mut(&mut doc, "tabs", t.as_str())["pinKey"] = one.as_str().into();
    }
    for (id, a, b) in [("dup", &one, &two), ("good", &three, &four)] {
        let view = serde_json::json!({"id": id, "windowId": win.as_str(), "orientation": "horizontal",
            "slots": [{"size": 0.5, "tabId": a}, {"size": 0.5, "tabId": b}]});
        push_row(&mut doc, "splits", view);
    }
    let w = World::from_state(loaded(doc, w.now + 1));
    for win in [&win, &other] {
        let keys: Vec<Vec<String>> = w
            .state
            .splits
            .values()
            .filter(|v| v.window_id == *win)
            .map(|v| {
                v.tab_ids()
                    .iter()
                    .map(|id| w.state.tabs[id].pin_key().to_owned())
                    .collect()
            })
            .collect();
        assert_eq!(
            keys,
            [[one.to_string(), four.to_string()]],
            "the valid split stays in {win}"
        );
        listed_once(&w, win);
    }
    check_invariants(&w.state);
}

#[test]
fn a_fresh_split_from_a_pinned_row_still_leaves_the_new_tab_unpinned() {
    let mut w = World::new();
    let x = split_window(&mut w);
    let a = w.state.windows[&x.w].tab_ids[0].clone();
    pin_row(&mut w, &[&a]);
    let other = window_at(&mut w, "https://z.com/");
    w.act(Action::FocusWindow {
        window: x.w.clone(),
    });
    w.act(Action::ActivateTab { tab: a.clone() });
    let fresh = w
        .act(Action::OpenSplitPane {
            window: x.w.clone(),
            side: SplitSide::Right,
            url: Some("https://e.com/".into()),
        })
        .tab
        .unwrap();
    assert_eq!(w.state.tabs[&fresh].pin, None);
    assert!(
        w.state
            .split_of(fresh.as_str())
            .is_some_and(|v| v.contains(a.as_str())),
        "the new tab splits with the row"
    );
    assert_eq!(w.state.tabs[&a].pin, Some(TabPin::Row));
    assert!(
        panes_of(&w, &other)
            .iter()
            .all(|p| !p.contains(&"e".to_owned())),
        "a split with a list tab stays in its window"
    );
    listed_once(&w, &x.w);
    check_invariants(&w.state);
}
