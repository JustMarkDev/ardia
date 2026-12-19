use std::sync::Arc;

use ardia_state::actions::Action;
use ardia_ui::{OpenWindowTarget, UiHost};
use gpui::{AnyWindowHandle, TestAppContext, VisualTestContext};

use crate::coordinator::AppCoordinator;
use crate::handoff::{Outcome, Pending, next_id, site_of};
use ardia_state::TabId;
use ardia_ui::window::page_overlays::HandoffCard;
use futures::channel::oneshot;

fn settle(app: &AppCoordinator, cx: &mut TestAppContext) {
    for _ in 0..3 {
        app.pump();
        cx.run_until_parked();
    }
}

fn opened(cx: &mut TestAppContext) -> (Arc<AppCoordinator>, TabId, AnyWindowHandle) {
    cx.update(ardia_ui::bind_global_keybindings);
    let store = Arc::new(crate::test_fixtures::fresh_store(
        ardia_state::ids::IdGen::with_launch("handoff-card"),
    ));
    let engine: Arc<dyn ardia_engine::BrowserEngine> =
        Arc::new(ardia_engine::MockBrowserEngine::started());
    let app = AppCoordinator::new(
        store,
        engine,
        crate::CoordinatorConfig {
            background: true,
            scratch: true,
            ..crate::CoordinatorConfig::default()
        },
    );
    app.start();
    app.pump();
    let window = app.focused_window().expect("a window");
    let tab = app
        .dispatch_action(Action::NewTab {
            window: window.clone(),
            tab: ardia_state::NewTab {
                url: Some("https://bank.example/login".into()),
                ..ardia_state::NewTab::default()
            },
        })
        .expect("a page")
        .tab
        .expect("a tab");
    let host: Arc<dyn UiHost> = app.clone();
    let handle = cx
        .update(|cx| {
            ardia_ui::open_browser_window(
                host,
                OpenWindowTarget {
                    window_id: window,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the window opens");
    settle(&app, cx);
    (app, tab, handle)
}

fn press(
    app: &AppCoordinator,
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    selector: &'static str,
) {
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    settle(app, cx);
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.run_until_parked();
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"));
    visual.simulate_click(bounds.center(), gpui::Modifiers::none());
    visual.run_until_parked();
    settle(app, cx);
}

fn handed(app: &AppCoordinator, tab: &TabId) -> oneshot::Receiver<Outcome> {
    let (reply, answer) = oneshot::channel();
    let id = next_id();
    app.begin_handoff(
        tab.clone(),
        Pending {
            id: id.clone(),
            connection: 1,
            card: HandoffCard {
                id,
                site: site_of("https://bank.example/login"),
                reason: "Solve the CAPTCHA".into(),
                hint: None,
                collapsed: false,
            },
            reply,
        },
    )
    .expect("the tab is handed over");
    answer
}

#[gpui::test]
fn pressing_done_on_the_card_answers_through_the_app(cx: &mut TestAppContext) {
    let (app, tab, handle) = opened(cx);
    let mut answer = handed(&app, &tab);
    settle(&app, cx);
    press(&app, cx, handle, "handoff-done");
    assert_eq!(answer.try_recv(), Ok(Some(Outcome::Done)));
    assert!(!app.handoff_held(&tab), "the card goes with the answer");
}

#[gpui::test]
fn pressing_cancel_on_the_card_answers_through_the_app(cx: &mut TestAppContext) {
    let (app, tab, handle) = opened(cx);
    let mut answer = handed(&app, &tab);
    settle(&app, cx);
    press(&app, cx, handle, "handoff-cancel");
    assert_eq!(answer.try_recv(), Ok(Some(Outcome::Cancelled)));
    assert!(!app.handoff_held(&tab));
}

fn shows(cx: &mut TestAppContext, handle: AnyWindowHandle, selector: &'static str) -> bool {
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.run_until_parked();
    visual.debug_bounds(selector).is_some()
}

#[gpui::test]
fn take_over_folds_the_card_and_the_pill_still_answers_done(cx: &mut TestAppContext) {
    let (app, tab, handle) = opened(cx);
    let mut answer = handed(&app, &tab);
    settle(&app, cx);
    press(&app, cx, handle, "handoff-take-over");
    assert!(app.handoff_card(&tab).is_some_and(|card| card.collapsed));
    assert!(!shows(cx, handle, "handoff-card"), "the card folds away");
    assert_eq!(answer.try_recv(), Ok(None), "the agent keeps waiting");
    press(&app, cx, handle, "handoff-pill-done");
    assert_eq!(answer.try_recv(), Ok(Some(Outcome::Done)));
    assert!(!app.handoff_held(&tab));
}

#[gpui::test]
fn a_press_in_the_page_folds_the_card_and_cancel_still_answers(cx: &mut TestAppContext) {
    let (app, tab, handle) = opened(cx);
    let mut answer = handed(&app, &tab);
    settle(&app, cx);
    app.person_pressed_page(&tab);
    settle(&app, cx);
    assert!(
        shows(cx, handle, "handoff-pill"),
        "the pill replaces the card"
    );
    press(&app, cx, handle, "handoff-pill-cancel");
    assert_eq!(answer.try_recv(), Ok(Some(Outcome::Cancelled)));
}

#[gpui::test]
fn the_agents_own_input_never_folds_the_card(cx: &mut TestAppContext) {
    let (app, tab, handle) = opened(cx);
    let _answer = handed(&app, &tab);
    settle(&app, cx);
    let stamp = app.note_agent_input(7, tab.clone());
    app.land_agent_input(7, tab.clone(), stamp, Some((20, 30)));
    app.person_pressed_page(&tab);
    settle(&app, cx);
    assert!(shows(cx, handle, "handoff-card"), "the card stays open");
    assert!(!app.handoff_card(&tab).is_some_and(|card| card.collapsed));
}
