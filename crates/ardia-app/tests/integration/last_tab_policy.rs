use ardia_app::CoordinatorConfig;
use ardia_app::close_warnings::leaves_empty_window;
use ardia_app::control_scope::ControlScope;
use ardia_engine::{Adoption, BrowserEngine, EngineEvent, EngineTabId, MockBrowserEngine};
use ardia_state::actions::{Action, NewTab};
use ardia_state::settings::SettingsPatch;
use ardia_state::windows::{CommandBarState, WindowKind};
use ardia_state::{TabId, WindowId};
use serde_json::json;

use crate::common::{Harness, fresh_store};

fn harness(closes_window: Option<bool>) -> Harness {
    let engine = MockBrowserEngine::started();
    if let Some(closes_window) = closes_window {
        engine.set_service_handler("ac_tabs_last_tab_policy", move |_, _| {
            Ok(json!({ "closesWindow": closes_window }))
        });
    }
    let h = Harness::started(fresh_store("lasttab"), engine, CoordinatorConfig::default());
    h.settings(SettingsPatch::new().set("newTabOpens", "page"));
    h
}

fn lone_page(h: &Harness) -> (WindowId, TabId) {
    let window = h.window();
    let page = h.open(&window, "https://page.example/");
    let others: Vec<TabId> = h
        .state()
        .view_tabs(window.as_str(), None)
        .iter()
        .map(|t| t.id.clone())
        .filter(|t| *t != page)
        .collect();
    h.act(Action::CloseTabs {
        tabs: others,
        last_closes_window: false,
    });
    h.act(Action::ActivateTab { tab: page.clone() });
    h.act(Action::SetCommandBar {
        window: window.clone(),
        state: CommandBarState::default(),
    });
    (window, page)
}

#[test]
fn an_engine_set_to_never_keeps_the_window_when_cmd_w_closes_the_last_tab() {
    let h = harness(Some(false));
    assert!(h.state().last_tab_keeps_window);
    let (window, page) = lone_page(&h);
    assert!(leaves_empty_window(&h.state(), &page));
    h.app.run_menu_command("closeTab", None).unwrap();
    h.pump();
    let state = h.state();
    assert!(state.tab(page.as_str()).is_none());
    assert!(state.window(window.as_str()).is_some());
    assert!(
        state
            .active_tab(window.as_str())
            .is_some_and(|t| state.is_empty_card_tab(t))
    );
}

#[test]
fn an_engine_that_closes_windows_with_the_last_tab_keeps_the_default() {
    for policy in [Some(true), None] {
        let h = harness(policy);
        assert!(!h.state().last_tab_keeps_window, "{policy:?}");
        let (_, page) = lone_page(&h);
        assert!(!leaves_empty_window(&h.state(), &page), "{policy:?}");
    }
}

#[test]
fn a_cmd_w_waiting_on_beforeunload_keeps_the_window_after_the_other_tab_closes() {
    let h = harness(Some(false));
    let (window, draft) = lone_page(&h);
    let other = h.open(&window, "https://other.example/");
    h.act(Action::ActivateTab { tab: draft.clone() });
    let live = h.live(&draft);
    h.engine.set_asks_before_leaving(live, true).unwrap();
    assert!(!leaves_empty_window(&h.state(), &draft));
    h.app.run_menu_command("closeTab", None).unwrap();
    h.pump();
    assert_eq!(h.engine.leave_prompts(), vec![live]);
    assert!(h.state().tab(draft.as_str()).is_some());
    h.act(Action::CloseTabs {
        tabs: vec![other.clone()],
        last_closes_window: false,
    });
    assert!(h.state().tab(other.as_str()).is_none());
    assert!(h.engine.answer_leave_prompt(live, true));
    h.pump();
    let state = h.state();
    assert!(state.tab(draft.as_str()).is_none());
    assert!(state.window(window.as_str()).is_some());
    assert!(
        state
            .active_tab(window.as_str())
            .is_some_and(|t| state.is_empty_card_tab(t))
    );
}

fn private_page_sheltered_unadopted(h: &Harness) -> (WindowId, EngineTabId) {
    let main = h.window();
    let first_private = h
        .act(Action::OpenWindow {
            kind: WindowKind::Incognito,
            profile: None,
            url: None,
            frame: None,
        })
        .window
        .expect("a private window");
    h.pump();
    let private_page = h.open(&first_private, "https://private.example/");
    let private_profile = h
        .engine
        .tab_info(h.live(&private_page))
        .unwrap()
        .profile
        .expect("a private engine profile");
    let main_engine = h.app.engine_window(&main).expect("main window attached");
    let before = h.windows(WindowKind::Incognito);
    let stray = h
        .engine
        .simulate_extension_tab(main_engine, private_profile, "https://stray.example/")
        .unwrap();
    h.engine.force_adoption(stray, Some(Adoption::Busy));
    h.pump();
    let shelter = h
        .windows(WindowKind::Incognito)
        .into_iter()
        .find(|w| !before.contains(w))
        .expect("the private page gets its own private window");
    (shelter, stray)
}

#[test]
fn a_private_page_closing_before_adoption_closes_its_temporary_window_under_never() {
    let _scope = ControlScope::isolated();
    let h = harness(Some(false));
    let (shelter, stray) = private_page_sheltered_unadopted(&h);
    assert_eq!(h.state().window(shelter.as_str()).unwrap().tab_ids.len(), 1);
    let closed_windows = h.state().closed.windows.len();
    h.engine.emit(EngineEvent::TabWillClose { tab: stray });
    h.pump();
    let state = h.state();
    assert!(
        state.window(shelter.as_str()).is_none(),
        "the temporary window stayed open with a New Tab"
    );
    assert_eq!(state.closed.windows.len(), closed_windows);
}

#[test]
fn a_private_page_closing_before_adoption_keeps_other_tabs_in_its_temporary_window() {
    let _scope = ControlScope::isolated();
    let h = harness(Some(false));
    let (shelter, stray) = private_page_sheltered_unadopted(&h);
    let placeholder = h.state().window(shelter.as_str()).unwrap().tab_ids[0].clone();
    let kept = h.open(&shelter, "https://kept.example/");
    h.engine.emit(EngineEvent::TabWillClose { tab: stray });
    h.pump();
    let state = h.state();
    assert!(state.tab(placeholder.as_str()).is_none());
    assert_eq!(
        state.window(shelter.as_str()).map(|w| w.tab_ids.clone()),
        Some(vec![kept])
    );
}

#[test]
fn a_private_page_closing_before_adoption_closes_a_temporary_window_left_with_a_hidden_new_tab() {
    let _scope = ControlScope::isolated();
    let h = harness(Some(false));
    h.settings(SettingsPatch::new().set("newTabOpens", "commandBar"));
    let (shelter, stray) = private_page_sheltered_unadopted(&h);
    h.act(Action::NewTab {
        window: shelter.clone(),
        tab: NewTab::default(),
    });
    let state = h.state();
    let tabs = &state.window(shelter.as_str()).unwrap().tab_ids;
    assert_eq!(tabs.len(), 2);
    assert!(state.hidden_empty_card(state.tab(tabs[1].as_str()).unwrap()));
    h.engine.emit(EngineEvent::TabWillClose { tab: stray });
    h.pump();
    assert!(h.state().window(shelter.as_str()).is_none());
}
