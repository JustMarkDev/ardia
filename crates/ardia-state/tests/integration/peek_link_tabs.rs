use crate::common::{World, check_invariants};
use ardia_state::actions::Action;
use ardia_state::model::TabPin;
use ardia_state::settings::{NewTabPosition, SettingsPatch};
use ardia_state::{TabId, WindowId};

const POSITIONS: [NewTabPosition; 3] = [
    NewTabPosition::Top,
    NewTabPosition::NextToCurrent,
    NewTabPosition::Bottom,
];

fn set(w: &mut World, key: &str, value: impl serde::Serialize) {
    w.act(Action::UpdateSettings {
        patch: SettingsPatch::new().set(key, value),
        from_sync: false,
    });
}

fn peek(w: &mut World, win: &WindowId, source: &TabId) -> TabId {
    w.act(Action::OpenPeek {
        window: win.clone(),
        url: "peeked.com".into(),
        source: Some(source.clone()),
    })
    .tab
    .expect("a peek")
}

fn index_of(w: &World, win: &WindowId, tab: &TabId) -> usize {
    w.order(win)
        .iter()
        .position(|t| t == tab)
        .expect("the tab is in the window")
}

fn regular_window(position: NewTabPosition) -> (World, WindowId, TabId) {
    let mut w = World::new();
    let win = w.open();
    set(&mut w, "newTabPosition", position);
    let source = w.open_tab(&win, "source.com");
    w.open_tab(&win, "b.com");
    w.open_tab(&win, "c.com");
    w.act(Action::ActivateTab {
        tab: source.clone(),
    });
    (w, win, source)
}

#[test]
fn background_tabs_from_a_peek_open_beside_the_page_under_it() {
    for position in POSITIONS {
        let (mut w, win, source) = regular_window(position);
        let peeked = peek(&mut w, &win, &source);
        let first = w.open_child(&win, &peeked, "first.com", true);
        let second = w.open_child(&win, &peeked, "second.com", true);
        let at = index_of(&w, &win, &source);
        assert_eq!(
            w.order(&win)[at + 1..at + 3],
            [first.clone(), second],
            "{position:?}"
        );
        assert_eq!(w.state.tabs[&first].opener_id.as_ref(), Some(&source));
        assert_eq!(w.active(&win), source, "{position:?}");
        assert!(w.state.tabs[&peeked].live.peek, "{position:?}");
        check_invariants(&w.state);
    }
}

#[test]
fn background_tabs_from_a_pinned_tabs_peek_open_where_its_links_do() {
    for position in POSITIONS {
        let (mut w, win, source) = regular_window(position);
        let pinned = w.open_tab(&win, "pinned.com");
        w.act(Action::SetPin {
            tab: pinned.clone(),
            pin: Some(TabPin::Row),
        });
        w.act(Action::ActivateTab {
            tab: pinned.clone(),
        });
        let direct = w.open_child(&win, &pinned, "direct.com", true);
        let peeked = peek(&mut w, &win, &pinned);
        let through_peek = w.open_child(&win, &peeked, "through-peek.com", true);
        assert_eq!(
            index_of(&w, &win, &through_peek),
            index_of(&w, &win, &direct) + 1,
            "{position:?}"
        );
        assert!(index_of(&w, &win, &through_peek) < index_of(&w, &win, &source));
        check_invariants(&w.state);
    }
}

#[test]
fn cmd_click_groups_from_a_peek_hold_the_page_under_it_and_never_the_peek() {
    let (mut w, win, source) = regular_window(NewTabPosition::Top);
    set(&mut w, "cmdClickCreatesTabGroup", true);
    let peeked = peek(&mut w, &win, &source);
    let child = w.open_child(&win, &peeked, "child.com", true);
    let group = w
        .state
        .group_of(child.as_str())
        .expect("the ⌘-click made a group");
    assert_eq!(group.tab_ids, [source, child]);
    assert!(!w.order(&win).contains(&peeked));
    check_invariants(&w.state);
}
