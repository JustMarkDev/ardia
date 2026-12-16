use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId, WindowId};
use gpui::{AppContext as _, Modifiers, TestAppContext, VisualTestContext, point, px};

use super::support::OpenWindow;
use crate::tests::support::Browser;
use crate::{OpenWindowTarget, UiHost, open_browser_window};

const ROUNDS: usize = 100;

fn kept(cx: &mut TestAppContext, window: &WindowId) -> Vec<(&'static str, usize)> {
    cx.update(|cx| crate::window::forget::kept_for(window, cx))
        .into_iter()
        .filter(|(_, count)| *count > 0)
        .collect()
}

fn open_second(browser: &Browser, cx: &mut TestAppContext) -> (WindowId, gpui::AnyWindowHandle) {
    let id = browser
        .host
        .open_window(WindowKind::Main, Some("https://example.com/second"))
        .expect("a second window");
    for url in ["https://example.org/a", "https://example.net/b"] {
        browser
            .host
            .store()
            .dispatch(Action::NewTab {
                window: id.clone(),
                tab: NewTab {
                    url: Some(url.to_owned()),
                    ..NewTab::default()
                },
            })
            .expect("a tab in the second window");
    }
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: id.clone(),
                    background: true,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the second window opens");
    (id, handle)
}

fn exercise(handle: gpui::AnyWindowHandle, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.run_until_parked();
    for (x, y) in [
        (60.0, 90.0),
        (90.0, 130.0),
        (90.0, 170.0),
        (600.0, 400.0),
        (4.0, 4.0),
    ] {
        visual.simulate_mouse_move(point(px(x), px(y)), None, Modifiers::none());
        visual.run_until_parked();
    }
}

#[gpui::test]
fn a_closed_browser_window_leaves_no_per_window_state_behind(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let mut closed = Vec::with_capacity(ROUNDS);
    for round in 0..ROUNDS {
        let (id, handle) = open_second(&browser, cx);
        exercise(handle, cx);
        cx.update(|cx| crate::bookmarks_bar::ui_for(&id, cx));
        if round == 0 {
            assert!(
                !kept(cx, &id).is_empty(),
                "an open window keeps state, or this test checks nothing"
            );
        }
        browser.act(cx, Action::CloseWindow { window: id.clone() });
        assert!(
            browser.state().window(id.as_str()).is_none(),
            "the store closed the window"
        );
        closed.push(id);
    }
    let left: Vec<(String, &'static str, usize)> = closed
        .iter()
        .flat_map(|id| {
            kept(cx, id)
                .into_iter()
                .map(|(map, count)| (id.as_str().to_owned(), map, count))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(left.is_empty(), "closed windows still hold {left:?}");
    assert!(
        browser.state().window(browser.window.as_str()).is_some(),
        "the first window stays open"
    );
}

struct Blank;

impl gpui::Render for Blank {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        gpui::div()
    }
}

#[gpui::test]
fn group_panel_bodies_stay_bounded_to_the_most_recent_few(cx: &mut TestAppContext) {
    let cap = crate::sidebar::group_list::KEPT_GROUP_PANELS;
    for n in 0..20 {
        let view = cx.update(|cx| gpui::AnyView::from(cx.new(|_| Blank)));
        crate::sidebar::group_list::remember_group_panel(
            "bounded",
            TabId::new(format!("group-panel:bounded-{n}")),
            view,
            None,
        );
        assert!(crate::sidebar::group_list::group_panel_count() <= cap);
    }
    assert_eq!(crate::sidebar::group_list::group_panel_count(), cap);
    let again = cx.update(|cx| gpui::AnyView::from(cx.new(|_| Blank)));
    crate::sidebar::group_list::remember_group_panel(
        "bounded",
        TabId::new("group-panel:bounded-19"),
        again,
        None,
    );
    assert_eq!(crate::sidebar::group_list::group_panel_count(), cap);
}

fn add_tab(browser: &Browser, window: &WindowId, url: &str) -> TabId {
    browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: window.clone(),
            tab: NewTab {
                url: Some(url.to_owned()),
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("a tab id")
}

fn draw(handle: gpui::AnyWindowHandle, cx: &mut TestAppContext) {
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.update(|window, _| window.refresh());
    visual.run_until_parked();
}

#[gpui::test]
fn a_hover_timer_that_fires_after_close_leaves_nothing_behind(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (id, handle) = open_second(&browser, cx);
    exercise(handle, cx);
    let mut visual = VisualTestContext::from_window(handle, cx);
    visual.simulate_mouse_move(point(px(90.0), px(130.0)), None, Modifiers::none());
    visual.run_until_parked();
    browser.act(cx, Action::CloseWindow { window: id.clone() });
    assert!(kept(cx, &id).is_empty(), "closing cleared the window");
    let wait = std::time::Duration::from_millis(
        ardia_theme::motion::HOVER_CARD_DELAY_MS
            + ardia_theme::motion::HOVER_CARD_FADE_MS
            + ardia_theme::motion::HOVER_CARD_LEAVE_TOWARD_MS
            + 500,
    );
    cx.executor().advance_clock(wait);
    cx.run_until_parked();
    let left = kept(cx, &id);
    assert!(left.is_empty(), "timers after close put back {left:?}");
}

#[gpui::test]
fn closing_a_window_drops_its_group_motion(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (id, handle) = open_second(&browser, cx);
    let tabs: Vec<TabId> = browser
        .state()
        .view_tabs(id.as_str(), None)
        .iter()
        .map(|tab| tab.id.clone())
        .collect();
    browser.act(
        cx,
        Action::CreateGroup {
            tabs,
            name: "Reading".into(),
        },
    );
    exercise(handle, cx);
    let gpui_window = handle.window_id();
    assert_eq!(
        cx.update(|cx| crate::sidebar::group_list::motion::kept_for(gpui_window, cx)),
        1,
        "an open window with a group keeps its group motion"
    );
    browser.act(cx, Action::CloseWindow { window: id });
    assert_eq!(
        cx.update(|cx| crate::sidebar::group_list::motion::kept_for(gpui_window, cx)),
        0,
        "a closed window's group motion is gone"
    );
}

#[gpui::test]
fn closing_a_window_drops_its_history_and_bookmarks_lists(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (id, handle) = open_second(&browser, cx);
    let history = add_tab(&browser, &id, "ardia://history");
    draw(handle, cx);
    let bookmarks = add_tab(&browser, &id, "ardia://bookmarks");
    draw(handle, cx);
    let keys = [
        format!("history-page:{history}"),
        format!("bookmarks-tree:{bookmarks}"),
    ];
    for key in &keys {
        assert!(
            crate::primitives::virtual_list::holds(key),
            "the open page keeps {key}"
        );
    }
    browser.act(cx, Action::CloseWindow { window: id });
    for key in &keys {
        assert!(
            !crate::primitives::virtual_list::holds(key),
            "a closed window still holds {key}"
        );
    }
}

#[gpui::test]
fn closing_a_window_with_its_app_menu_open_drops_the_menu_focus_return(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let (id, handle) = open_second(&browser, cx);
    exercise(handle, cx);
    let view = handle
        .downcast::<crate::window::browser_window::BrowserWindowView>()
        .expect("a browser window");
    view.with_view(cx, |view, window, cx| {
        view.handle(
            crate::msg::Msg::Menu(Some((
                crate::msg::MenuTarget::App,
                point(px(40.0), px(40.0)),
            ))),
            window,
            cx,
        )
    });
    draw(handle, cx);
    let gpui_window = handle.window_id();
    assert!(
        crate::popovers::context_menu::holds_focus_back(gpui_window),
        "the open app menu remembers where focus goes back to"
    );
    browser.act(cx, Action::CloseWindow { window: id });
    assert!(
        !crate::popovers::context_menu::holds_focus_back(gpui_window),
        "a closed window no longer holds its menu's focus handles"
    );
}
