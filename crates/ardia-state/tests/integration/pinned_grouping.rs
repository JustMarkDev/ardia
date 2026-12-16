use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::model::TabPin;
use ardia_state::{GroupId, TabId, WindowId};
use serde_json::{Value, json};

fn pin(w: &mut World, tab: &TabId, pin: TabPin) {
    w.act(Action::SetPin {
        tab: tab.clone(),
        pin: Some(pin),
    });
}

fn group(w: &mut World, tabs: &[&TabId], pinned: Option<bool>) -> GroupId {
    let tabs: Vec<TabId> = tabs.iter().map(|t| (*t).clone()).collect();
    let action = match pinned {
        Some(pinned) => Action::GroupTabs {
            tabs,
            name: "G".into(),
            pinned,
        },
        None => Action::CreateGroup {
            tabs,
            name: "G".into(),
        },
    };
    w.act(action).group.expect("a group")
}

fn add(w: &mut World, group: &GroupId, tab: &TabId) {
    w.act(Action::DropIntoGroup {
        group: group.clone(),
        tabs: vec![tab.clone()],
    });
}

fn setup() -> (World, WindowId) {
    let mut w = World::new();
    let win = w.open();
    (w, win)
}

#[test]
fn a_pinned_row_dropped_into_a_normal_group_joins_it_unpinned_without_a_home() {
    let (mut w, win) = setup();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let row = w.open_tab(&win, "row.com");
    pin(&mut w, &row, TabPin::Row);
    let g = group(&mut w, &[&a, &b], Some(false));
    assert!(!w.state.groups[&g].pinned);
    add(&mut w, &g, &row);
    let t = &w.state.tabs[&row];
    assert!(t.pin.is_none());
    assert!(t.pinned_url.is_none());
    assert!(w.state.groups[&g].tab_ids.contains(&row));
    check_invariants(&w.state);
}

#[test]
fn a_tile_dropped_into_a_pinned_group_joins_it_and_keeps_its_home() {
    let (mut w, win) = setup();
    let row = w.open_tab(&win, "row.com");
    let tile = w.open_tab(&win, "tile.com");
    pin(&mut w, &row, TabPin::Row);
    pin(&mut w, &tile, TabPin::TILE);
    let g = group(&mut w, &[&row], None);
    assert!(w.state.groups[&g].pinned);
    add(&mut w, &g, &tile);
    let t = &w.state.tabs[&tile];
    assert!(t.pin.is_none());
    assert_eq!(t.pinned_url.as_deref(), Some("https://tile.com"));
    assert!(w.state.groups[&g].tab_ids.contains(&tile));
    check_invariants(&w.state);
}

#[test]
fn new_group_with_selection_makes_a_pinned_group_and_homes_its_tabs() {
    let (mut w, win) = setup();
    let a = w.open_tab(&win, "a.com");
    let b = w.open_tab(&win, "b.com");
    let g = group(&mut w, &[&a, &b], Some(true));
    assert!(w.state.groups[&g].pinned);
    assert_eq!(
        w.state.tabs[&a].pinned_url.as_deref(),
        Some("https://a.com")
    );
    let c = w.open_tab(&win, "c.com");
    let d = w.open_tab(&win, "d.com");
    let plain = group(&mut w, &[&c, &d], None);
    assert!(!w.state.groups[&plain].pinned);
    assert!(w.state.tabs[&c].pinned_url.is_none());
    check_invariants(&w.state);
}

#[test]
fn a_closed_pinned_row_is_removed_with_an_undo_that_brings_it_back() {
    let (mut w, win) = setup();
    let keep = w.open_tab(&win, "keep.com");
    let row = w.open_tab(&win, "row.com");
    pin(&mut w, &row, TabPin::Row);
    w.act(Action::ActivateTab { tab: keep });
    assert!(
        w.try_act(Action::RemoveClosedPin { tab: row.clone() })
            .is_err(),
        "a pinned row with a live page isn't a closed pin"
    );
    w.close(&[&row]);
    assert!(ardia_state::closed::is_closed_pin(&w.state, &row));
    w.act(Action::RemoveClosedPin { tab: row.clone() });
    assert!(!w.state.tabs.contains_key(&row));
    assert!(ardia_state::closed::can_undo_clear(&w.state, &win));
    w.act(Action::UndoClear {
        window: win.clone(),
    });
    let back: Vec<TabId> = w
        .order(&win)
        .into_iter()
        .filter(|id| w.state.tabs[id].url == "https://row.com")
        .collect();
    assert_eq!(back.len(), 1);
    assert_eq!(w.state.tabs[&back[0]].pin, Some(TabPin::Row));
    check_invariants(&w.state);
}

#[test]
fn a_removed_pin_can_no_longer_be_undone_once_the_window_changes() {
    let (mut w, win) = setup();
    let keep = w.open_tab(&win, "keep.com");
    let row = w.open_tab(&win, "row.com");
    pin(&mut w, &row, TabPin::Row);
    w.act(Action::ActivateTab { tab: keep });
    w.close(&[&row]);
    w.act(Action::RemoveClosedPin { tab: row });
    w.open_tab(&win, "other.com");
    assert!(!ardia_state::closed::can_undo_clear(&w.state, &win));
}

#[test]
fn pin_choices_forget_tabs_that_are_no_longer_pinned() {
    let (mut w, win) = setup();
    let row = w.open_tab(&win, "row.com");
    let other = w.open_tab(&win, "other.com");
    pin(&mut w, &row, TabPin::Row);
    pin(&mut w, &other, TabPin::Row);
    let profile = w.default_profile();
    let mut next = w.state.clone();
    let persisted = std::sync::Arc::make_mut(&mut next.persisted);
    persisted.pin_choices.insert(
        profile.as_str().to_owned(),
        json!({
            row.as_str(): "s1",
            format!("place:{}", row.as_str()): "s2",
            other.as_str(): "s3",
        }),
    );
    persisted
        .pin_choices
        .insert("gone-profile".into(), json!({"x": "s4"}));
    w.state = next;
    w.act(Action::SetPin {
        tab: row.clone(),
        pin: None,
    });
    let mine = &w.state.persisted.pin_choices[profile.as_str()];
    assert_eq!(mine.get(row.as_str()), None);
    assert_eq!(mine.get(format!("place:{}", row.as_str())), None);
    assert_eq!(mine.get(other.as_str()), Some(&Value::String("s3".into())));
    assert!(!w.state.persisted.pin_choices.contains_key("gone-profile"));
}
