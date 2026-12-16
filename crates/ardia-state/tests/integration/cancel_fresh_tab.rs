use crate::common::{World, check_invariants};
use ardia_state::actions::{Action, NewTab, PageUpdate};
use ardia_state::ids::{TabId, WindowId};
use ardia_state::model::TabPin;

fn blank_tab(w: &mut World, window: &WindowId) -> TabId {
    w.act(Action::NewTab {
        window: window.clone(),
        tab: NewTab::default(),
    })
    .tab
    .expect("a blank tab")
}

fn page_then_blank() -> (World, WindowId, TabId, TabId) {
    let mut w = World::new();
    let window = w.open();
    let page = w.open_tab(&window, "https://page.test/");
    let blank = blank_tab(&mut w, &window);
    assert_eq!(w.active(&window), blank);
    (w, window, page, blank)
}

fn cancel(w: &mut World, tab: &TabId, previous: &TabId) -> bool {
    w.try_act(Action::CancelFreshTab {
        tab: tab.clone(),
        previous: previous.clone(),
    })
    .is_ok()
}

fn profile_tabs(w: &World, window: &WindowId) -> Vec<TabId> {
    let profile = w
        .state
        .window(window.as_str())
        .map(|win| win.profile_id.clone())
        .expect("the window");
    w.state
        .view_tabs(window.as_str(), Some(&profile))
        .iter()
        .map(|tab| tab.id.clone())
        .collect()
}

#[test]
fn cancelling_a_fresh_blank_tab_goes_back_and_leaves_no_recently_closed_entry() {
    let (mut w, window, page, blank) = page_then_blank();
    let closed_before = w.state.closed.tabs.len();
    assert!(cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_none());
    assert_eq!(w.active(&window), page);
    assert_eq!(w.state.closed.tabs.len(), closed_before);
    check_invariants(&w.state);
}

#[test]
fn a_blank_tab_that_navigated_before_the_cancel_ran_is_kept() {
    let (mut w, window, page, blank) = page_then_blank();
    w.act(Action::Navigate {
        tab: blank.clone(),
        input: "https://typed.test/".into(),
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
    assert_eq!(w.active(&window), blank);
    check_invariants(&w.state);
}

#[test]
fn a_blank_tab_whose_engine_committed_a_page_is_kept() {
    let (mut w, window, page, blank) = page_then_blank();
    w.act(Action::UpdatePage {
        tab: blank.clone(),
        update: PageUpdate {
            url: Some("https://committed.test/".into()),
            ..PageUpdate::default()
        },
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
    assert_eq!(w.active(&window), blank);
}

#[test]
fn a_blank_tab_with_history_is_kept() {
    let (mut w, _, page, blank) = page_then_blank();
    w.act(Action::UpdatePage {
        tab: blank.clone(),
        update: PageUpdate {
            can_go_back: Some(true),
            ..PageUpdate::default()
        },
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
}

#[test]
fn a_blank_tab_that_is_no_longer_in_front_is_kept() {
    let (mut w, window, page, blank) = page_then_blank();
    w.act(Action::ActivateTab { tab: page.clone() });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
    assert_eq!(w.active(&window), page);
}

#[test]
fn a_blank_tab_put_in_a_group_is_kept() {
    let (mut w, _, page, blank) = page_then_blank();
    w.act(Action::CreateGroup {
        tabs: vec![blank.clone()],
        name: "Group".into(),
    });
    assert!(w.state.group_of(blank.as_str()).is_some());
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
}

#[test]
fn a_pinned_blank_tab_is_kept() {
    let (mut w, _, page, blank) = page_then_blank();
    w.act(Action::SetPin {
        tab: blank.clone(),
        pin: Some(TabPin::Row),
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
}

#[test]
fn a_previous_tab_that_moved_to_another_profile_is_not_gone_back_to() {
    let (mut w, window, page, blank) = page_then_blank();
    let other = w
        .act(Action::CreateProfile {
            name: "Work".into(),
            color: None,
            icon: None,
        })
        .profile
        .expect("a profile");
    w.act(Action::MoveTabsToProfile {
        tabs: vec![page.clone()],
        profile: other,
        before: None,
        background: true,
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
    assert_eq!(w.active(&window), blank);
}

#[test]
fn a_previous_tab_that_closed_is_not_gone_back_to() {
    let (mut w, _, page, blank) = page_then_blank();
    w.act(Action::ForgetTabs {
        tabs: vec![page.clone()],
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
}

#[test]
fn cancelling_back_to_a_top_app_opens_no_replacement_tab() {
    let mut w = World::new();
    let window = w.open();
    let top_app = w.active(&window);
    w.act(Action::Navigate {
        tab: top_app.clone(),
        input: "https://top-app.test/".into(),
    });
    w.act(Action::SetPin {
        tab: top_app.clone(),
        pin: Some(TabPin::TILE),
    });
    assert_eq!(profile_tabs(&w, &window), vec![top_app.clone()]);
    let blank = blank_tab(&mut w, &window);
    assert!(cancel(&mut w, &blank, &top_app));
    assert_eq!(w.active(&window), top_app);
    assert_eq!(
        profile_tabs(&w, &window),
        vec![top_app.clone()],
        "no blank tab takes the cancelled one's place"
    );
    assert!(w.state.window(window.as_str()).is_some());
    check_invariants(&w.state);
}

#[test]
fn a_blank_tab_that_started_loading_is_kept() {
    let (mut w, window, page, blank) = page_then_blank();
    w.act(Action::UpdatePage {
        tab: blank.clone(),
        update: PageUpdate {
            loading: Some(true),
            ..PageUpdate::default()
        },
    });
    assert!(!cancel(&mut w, &blank, &page));
    assert!(w.state.tab(blank.as_str()).is_some());
    assert_eq!(w.active(&window), blank);
}

#[test]
fn a_peek_is_never_the_tab_to_go_back_to() {
    let (mut w, window, _, blank) = page_then_blank();
    let peek = w
        .act(Action::OpenPeek {
            window,
            url: "https://peek.test/".into(),
            source: Some(blank.clone()),
        })
        .tab
        .expect("a peek tab");
    assert!(w.state.tab(peek.as_str()).is_some_and(|t| t.live.peek));
    assert!(!cancel(&mut w, &blank, &peek));
    assert!(w.state.tab(blank.as_str()).is_some());
    assert!(w.state.tab(peek.as_str()).is_some());
    check_invariants(&w.state);
}
