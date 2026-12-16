use crate::common::{World, check_invariants};
use ardia_state::actions::Action;

#[test]
fn forgetting_tabs_removes_them_without_a_recently_closed_entry() {
    let mut w = World::new();
    let window = w.open();
    let kept = w.open_tab(&window, "kept.example");
    let gone = w.open_tab(&window, "gone.example");
    let closed_before = w.state.closed.tabs.len();
    let outcome = w.act(Action::ForgetTabs {
        tabs: vec![gone.clone()],
    });
    assert!(outcome.changes.persists_session());
    assert!(w.state.tab(gone.as_str()).is_none());
    assert!(w.state.tab(kept.as_str()).is_some());
    assert_eq!(w.state.closed.tabs.len(), closed_before);
    assert!(
        !w.state
            .window(window.as_str())
            .is_some_and(|win| win.tab_ids.contains(&gone))
    );
    check_invariants(&w.state);
}

#[test]
fn forgetting_the_last_tab_keeps_the_window() {
    let mut w = World::new();
    let window = w.open();
    let tabs: Vec<_> = w
        .state
        .window(window.as_str())
        .map(|win| win.tab_ids.clone())
        .unwrap_or_default();
    w.act(Action::ForgetTabs { tabs });
    assert!(w.state.window(window.as_str()).is_some());
    assert!(w.state.closed.windows.is_empty());
    check_invariants(&w.state);
}

#[test]
fn forgetting_an_unknown_tab_changes_nothing() {
    let mut w = World::new();
    let window = w.open();
    let before = w
        .state
        .window(window.as_str())
        .map(|win| win.tab_ids.clone());
    let _ = w.try_act(Action::ForgetTabs {
        tabs: vec![ardia_state::TabId::new("nobody")],
    });
    let after = w
        .state
        .window(window.as_str())
        .map(|win| win.tab_ids.clone());
    assert_eq!(before, after);
    assert!(w.state.closed.tabs.is_empty());
}
