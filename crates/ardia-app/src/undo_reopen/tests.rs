use super::*;
use ardia_state::actions::NewTab;
use ardia_state::ids::IdGen;
use ardia_state::persistence::session::{LoadOptions, SessionData};
use ardia_state::settings::SettingsPatch;

fn act(state: &mut BrowserState, ids: &IdGen, action: Action) {
    state.apply(action, 2, ids).expect("action");
}

fn browser() -> (BrowserState, IdGen) {
    let ids = IdGen::with_launch("undo");
    let mut state = BrowserState::from_session(SessionData::fresh(LoadOptions::default()), 1);
    act(
        &mut state,
        &ids,
        Action::OpenWindow {
            kind: WindowKind::Main,
            profile: None,
            url: Some("https://a.example".into()),
            frame: None,
        },
    );
    (state, ids)
}

#[test]
fn an_open_find_bar_in_a_peek_keeps_undo_and_redo_off_the_tabs() {
    let (mut state, ids) = browser();
    act(
        &mut state,
        &ids,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("undoReopensClosedTab", true),
            from_sync: false,
        },
    );
    let window = state.window_order[0].clone();
    let source = state
        .active_tab(window.as_str())
        .map(|tab| tab.id.clone())
        .expect("a tab under the peek");
    let peek = state
        .apply(
            Action::OpenPeek {
                window: window.clone(),
                url: "https://peek.example/".into(),
                source: Some(source.clone()),
            },
            2,
            &ids,
        )
        .expect("peek")
        .tab
        .expect("a peek tab");
    assert!(state.shown_peek(window.as_str()).is_some());
    assert!(history_key_acts_on_tabs(&state, false, true, true));
    act(
        &mut state,
        &ids,
        Action::SetFind {
            tab: peek,
            find: ardia_state::tabs::FindState {
                open: true,
                ..Default::default()
            },
        },
    );
    assert!(
        state
            .tab(source.as_str())
            .is_some_and(|tab| !tab.live.find.open),
        "the tab under the peek has no Find bar"
    );
    assert!(!history_key_acts_on_tabs(&state, false, true, true));
    assert!(!history_key_acts_on_tabs(&state, false, false, true));
}

#[test]
fn undo_reopens_a_tab_only_when_asked_and_nothing_edits_text() {
    let (mut state, ids) = browser();
    assert!(!history_key_acts_on_tabs(&state, false, false, true));
    act(
        &mut state,
        &ids,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("undoReopensClosedTab", true),
            from_sync: false,
        },
    );
    assert!(history_key_acts_on_tabs(&state, false, false, true));
    assert!(!history_key_acts_on_tabs(&state, true, false, true));
    assert!(!history_key_acts_on_tabs(&state, false, false, false));
    let window = state.window_order[0].clone();
    act(
        &mut state,
        &ids,
        Action::SetCommandBar {
            window,
            state: ardia_state::windows::CommandBarState {
                open: true,
                ..Default::default()
            },
        },
    );
    assert!(!history_key_acts_on_tabs(&state, false, false, true));
    assert!(!history_key_acts_on_tabs(&state, false, true, true));
    let window = state.window_order[0].clone();
    act(
        &mut state,
        &ids,
        Action::NewTab {
            window: window.clone(),
            tab: NewTab::default(),
        },
    );
    act(
        &mut state,
        &ids,
        Action::SetCommandBar {
            window,
            state: ardia_state::windows::CommandBarState {
                open: true,
                ..Default::default()
            },
        },
    );
    assert!(history_key_acts_on_tabs(&state, false, true, true));
    assert!(!history_key_acts_on_tabs(&state, false, false, true));
}

fn open(state: &mut BrowserState, ids: &IdGen, url: &str) -> ardia_state::TabId {
    let window = state.window_order[0].clone();
    let tab = NewTab {
        url: Some(url.into()),
        ..NewTab::default()
    };
    state
        .apply(Action::NewTab { window, tab }, 2, ids)
        .expect("tab")
        .tab
        .expect("id")
}

fn close(tab: &ardia_state::TabId) -> Action {
    Action::CloseTabs {
        tabs: vec![tab.clone()],
        last_closes_window: true,
    }
}

fn reopen(state: &mut BrowserState, ids: &IdGen) -> Reopened {
    let window = Some(state.window_order[0].clone());
    state
        .apply(Action::ReopenClosed { window }, 2, ids)
        .expect("reopen")
        .reopened
        .expect("what came back")
}

fn two_reopened() -> (BrowserState, IdGen, KeyHistory) {
    let (mut state, ids) = browser();
    for url in ["https://b.example", "https://c.example"] {
        let tab = open(&mut state, &ids, url);
        act(&mut state, &ids, close(&tab));
    }
    let mut history = KeyHistory::default();
    for _ in 0..2 {
        history.reopened(&[], reopen(&mut state, &ids));
    }
    (state, ids, history)
}

#[test]
fn redo_closes_what_undo_reopened_newest_first() {
    let (mut state, ids, mut history) = two_reopened();
    for left in [2, 1] {
        let redo = history.next_redo(&state).expect("redo");
        assert_eq!(history.redo.len(), left);
        history.forget_redo_after(&state, &redo);
        assert_eq!(history.redo.len(), left, "its own close keeps the history");
        assert_eq!(history.next_redo(&state), Some(redo.clone()));
        act(&mut state, &ids, redo);
    }
    assert!(history.next_redo(&state).is_none());
}

#[test]
fn another_close_ends_the_redo_history() {
    let (mut state, ids, mut history) = two_reopened();
    let other = open(&mut state, &ids, "https://d.example");
    history.forget_redo_after(&state, &close(&other));
    assert!(history.redo.is_empty());
}

#[test]
fn same_profile_drops_and_leaving_a_folder_are_remembered() {
    let (state, _) = browser();
    let window = state.window_order[0].clone();
    let tab = state.window(window.as_str()).expect("window").tab_ids[0].clone();
    let profile = state.tab(tab.as_str()).expect("tab").profile_id.clone();
    let drop = Action::DropTabsInProfile {
        tabs: vec![tab.clone()],
        profile,
        before: None,
        lane: ardia_state::actions::ProfileLane::Row,
    };
    assert!(Arrangement::touched_by(&state, &drop).is_some());
    let leave = Action::LeaveTileFolder { tabs: vec![tab] };
    assert!(Arrangement::touched_by(&state, &leave).is_some());
}

#[test]
fn a_reopened_pin_can_be_closed_again_before_its_page_loads() {
    let (mut state, ids) = browser();
    let tab = open(&mut state, &ids, "https://b.example");
    act(
        &mut state,
        &ids,
        Action::SetPin {
            tab: tab.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        },
    );
    act(&mut state, &ids, close(&tab));
    let mut history = KeyHistory::default();
    history.reopened(&[], reopen(&mut state, &ids));
    assert!(history.next_redo(&state).is_some());
}

#[test]
fn what_is_already_closed_does_not_hide_older_redos() {
    let (mut state, ids, mut history) = two_reopened();
    let Some(Redoable::Close(Reopened::Tab(newest))) = history.redo.back() else {
        panic!("a reopened tab");
    };
    let newest = newest.clone();
    act(
        &mut state,
        &ids,
        Action::SetPin {
            tab: newest.clone(),
            pin: Some(ardia_state::model::TabPin::Row),
        },
    );
    act(&mut state, &ids, close(&newest));
    assert!(history.next_redo(&state).is_some());
    assert_eq!(history.redo.len(), 1);
}

#[test]
fn sidebar_moves_go_back_and_forth_around_a_closed_tab() {
    let (mut state, ids) = browser();
    let window = state.window_order[0].clone();
    let first = state.window(window.as_str()).expect("window").tab_ids[0].clone();
    let second = state
        .apply(
            Action::NewTab {
                window: window.clone(),
                tab: NewTab {
                    url: Some("https://b.example".into()),
                    ..NewTab::default()
                },
            },
            2,
            &ids,
        )
        .expect("tab")
        .tab
        .expect("id");
    let start = Instant::now();
    let mut history = KeyHistory::default();
    let mut shapes = Vec::new();
    for (step, action) in [
        Action::SetPin {
            tab: first,
            pin: Some(ardia_state::model::TabPin::Row),
        },
        Action::CreateGroup {
            tabs: vec![second.clone()],
            name: "Folder".into(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let before = Arrangement::touched_by(&state, &action).expect("tracked");
        shapes.push(before.clone());
        act(&mut state, &ids, action);
        history.record(before, &state, start + ONE_GESTURE * 2 * step as u32);
    }
    let end = shapes[0].current(&state).expect("window");
    act(
        &mut state,
        &ids,
        Action::CloseTabs {
            tabs: vec![second.clone()],
            last_closes_window: false,
        },
    );
    assert!(history.next_move_back(&state).is_none());
    let back = state
        .apply(
            Action::ReopenClosed {
                window: Some(window),
            },
            2,
            &ids,
        )
        .expect("reopen")
        .reopened;
    let Some(Reopened::Tab(returned)) = back else {
        panic!("reopened {back:?}");
    };
    history.reopened(
        &[(second.clone(), returned.clone())],
        Reopened::Tab(returned.clone()),
    );
    for expected in shapes.iter().rev() {
        let step = history.next_move_back(&state).expect("a move to undo");
        act(&mut state, &ids, step);
        history.moved_back();
        let mut expected = expected.clone();
        expected.rename_tab(&second, &returned);
        assert_eq!(expected.current(&state), Some(expected.clone()));
    }
    for _ in 0..2 {
        let step = history.next_redo(&state).expect("a move to redo");
        act(&mut state, &ids, step);
        history.moved_again(&state);
    }
    let mut end = end;
    end.rename_tab(&second, &returned);
    assert_eq!(end.current(&state), Some(end.clone()));
    assert!(matches!(
        history.next_redo(&state),
        Some(Action::CloseTabs { tabs, .. }) if tabs == [returned]
    ));
}
