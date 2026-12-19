use std::sync::Arc;

use ardia_state::windows::WindowKind;
use ardia_state::{TabId, WindowId};
use gpui::TestAppContext;

use super::support::Browser;
use crate::UiHost;
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;
use crate::msg::Msg;
use crate::sidebar::motion_clock;
use crate::window::page_overlays::HistoryDirection;
use crate::window::swipe_overlay::{
    LIST_IDLE, PageSwipe, SwipeItem, SwipeList, SwipeOverlay, SwipePhase,
};

fn history(count: usize) -> Vec<SwipeItem> {
    (0..count)
        .map(|i| SwipeItem {
            title: format!("Page {i}"),
            url: format!("https://e.com/{i}"),
            offset: Some(-(i as i32) - 1),
        })
        .collect()
}

fn hold_list_open(overlay: &mut SwipeOverlay, host: &dyn UiHost, window: &WindowId, tab: &TabId) {
    let now = motion_clock::now();
    let swipe = |phase, distance| PageSwipe {
        tab: tab.clone(),
        phase,
        direction: HistoryDirection::Back,
        distance,
        dy: 0.0,
        velocity: 0.0,
    };
    overlay.on_swipe(&swipe(SwipePhase::Began, 5.0), 600.0, |_| history(4), now);
    overlay.on_swipe(
        &swipe(SwipePhase::Changed, 90.0),
        600.0,
        |_| history(4),
        now,
    );
    let out = overlay.tick(now + LIST_IDLE);
    assert_eq!(
        out.list_open,
        Some(true),
        "holding the swipe opens the list"
    );
    host.note_swipe_list(window, SwipeList::Open);
}

fn browser_with_list(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let host = Arc::clone(&browser.host);
    let window = browser.window.clone();
    browser.update(cx, |view, _, _| {
        hold_list_open(&mut view.swipe, host.as_ref(), &window, &tab)
    });
    assert!(browser.view(cx, |view| view.swipe.list_open()));
    assert_eq!(
        browser.host.swipe_list_notes(&browser.window),
        vec![SwipeList::Open]
    );
    browser
}

fn assert_browser_list_gone(browser: &Browser, cx: &mut TestAppContext, how: &str) {
    cx.run_until_parked();
    assert!(
        browser.view(cx, |view| !view.swipe.list_open() && !view.swipe.engaged()),
        "{how} dismisses the stuck history list"
    );
    assert_eq!(
        browser.host.swipe_list_notes(&browser.window),
        vec![SwipeList::Open, SwipeList::Abandoned],
        "{how} drops the rest of the swipe gesture and lets the page scroll vertically again"
    );
}

#[gpui::test]
fn escape_dismisses_a_stuck_history_list(cx: &mut TestAppContext) {
    let browser = browser_with_list(cx);
    browser.update(cx, |view, window, cx| {
        view.handle(Msg::CloseOverlays, window, cx)
    });
    assert_browser_list_gone(&browser, cx, "Escape");
}

#[gpui::test]
fn a_page_press_dismisses_a_stuck_history_list(cx: &mut TestAppContext) {
    let browser = browser_with_list(cx);
    browser.host.press_page(&browser.window);
    assert_browser_list_gone(&browser, cx, "a press in the page");
}

#[gpui::test]
fn switching_tabs_dismisses_a_stuck_history_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    browser.new_tab(cx, "https://other.example/");
    browser.activate_tab(cx, &first);
    let host = Arc::clone(&browser.host);
    let window = browser.window.clone();
    browser.update(cx, |view, _, _| {
        hold_list_open(&mut view.swipe, host.as_ref(), &window, &first)
    });
    let other = browser
        .state()
        .window(browser.window.as_str())
        .and_then(|w| w.tab_ids.iter().find(|id| **id != first).cloned())
        .expect("a second tab");
    browser.activate_tab(cx, &other);
    assert_browser_list_gone(&browser, cx, "switching tabs");
}

#[gpui::test]
fn closing_the_swiped_tab_dismisses_its_history_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://other.example/");
    let swiped = browser.active();
    let host = Arc::clone(&browser.host);
    let window = browser.window.clone();
    browser.update(cx, |view, _, _| {
        hold_list_open(&mut view.swipe, host.as_ref(), &window, &swiped)
    });
    browser.close_tabs(cx, vec![swiped]);
    assert_browser_list_gone(&browser, cx, "closing the swiped tab");
}

#[gpui::test]
fn switching_profiles_dismisses_a_stuck_history_list(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("work profile");
    let tab = browser.active();
    let host = Arc::clone(&browser.host);
    let window = browser.window.clone();
    browser.update(cx, |view, _, _| {
        hold_list_open(&mut view.swipe, host.as_ref(), &window, &tab)
    });
    browser.switch_profile(cx, &work);
    assert_browser_list_gone(&browser, cx, "switching profiles");
}

#[gpui::test]
fn leaving_the_window_dismisses_a_stuck_history_list(cx: &mut TestAppContext) {
    let browser = browser_with_list(cx);
    let mut visual = browser.visual(cx);
    visual.deactivate_window();
    assert_browser_list_gone(&browser, cx, "leaving the window");
}

#[gpui::test]
fn a_redraw_keeps_a_held_history_list(cx: &mut TestAppContext) {
    let browser = browser_with_list(cx);
    browser.redraw(cx);
    cx.run_until_parked();
    assert!(
        browser.view(cx, |view| view.swipe.list_open()),
        "a redraw with the same tab and profile leaves the held list alone"
    );
    assert_eq!(
        browser.host.swipe_list_notes(&browser.window),
        vec![SwipeList::Open]
    );
}

fn little_with_list(
    cx: &mut TestAppContext,
) -> (
    Arc<MockUiHost>,
    WindowId,
    gpui::WindowHandle<LittleArdiaWindowView>,
) {
    let host = MockUiHost::fresh();
    let id = host
        .open_window(WindowKind::LittleArdia, Some("https://news.example/story"))
        .expect("a little window");
    let shared: Arc<dyn UiHost> = host.clone();
    let handle = cx
        .update(|cx| {
            crate::open_little_ardia_window(
                shared,
                crate::OpenWindowTarget {
                    window_id: id.clone(),
                    ..crate::OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("little ardia opens")
        .downcast::<LittleArdiaWindowView>()
        .expect("a little ardia window");
    handle
        .update(cx, |_, window, _| window.activate_window())
        .expect("the window is open");
    cx.run_until_parked();
    let tab = host
        .store()
        .snapshot()
        .active_tab(id.as_str())
        .map(|tab| tab.id.clone())
        .expect("a page");
    let shared = Arc::clone(&host);
    let window = id.clone();
    handle
        .update(cx, |view, _, _| {
            hold_list_open(&mut view.history_swipe, shared.as_ref(), &window, &tab)
        })
        .expect("the window is open");
    (host, id, handle)
}

fn assert_little_list_gone(
    cx: &mut TestAppContext,
    host: &MockUiHost,
    id: &WindowId,
    handle: gpui::WindowHandle<LittleArdiaWindowView>,
    how: &str,
) {
    cx.run_until_parked();
    let gone = handle
        .update(cx, |view, _, _| {
            !view.history_swipe.list_open() && !view.history_swipe.engaged()
        })
        .expect("the window is open");
    assert!(gone, "{how} dismisses Little Ardia's stuck history list");
    assert_eq!(
        host.swipe_list_notes(id),
        vec![SwipeList::Open, SwipeList::Abandoned]
    );
}

#[gpui::test]
fn escape_dismisses_little_ardias_stuck_history_list(cx: &mut TestAppContext) {
    let (host, id, handle) = little_with_list(cx);
    handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::CloseOverlays, window, cx)
        })
        .expect("the window is open");
    assert_little_list_gone(cx, &host, &id, handle, "Escape");
    assert!(
        host.store().snapshot().window(id.as_str()).is_some(),
        "the first Escape only dismisses the list, not the window"
    );
}

#[gpui::test]
fn a_page_press_dismisses_little_ardias_stuck_history_list(cx: &mut TestAppContext) {
    let (host, id, handle) = little_with_list(cx);
    host.press_page(&id);
    assert_little_list_gone(cx, &host, &id, handle, "a press in the page");
}

#[gpui::test]
fn leaving_little_ardia_dismisses_its_stuck_history_list(cx: &mut TestAppContext) {
    let (host, id, handle) = little_with_list(cx);
    let mut visual = gpui::VisualTestContext::from_window(handle.into(), cx);
    visual.deactivate_window();
    assert_little_list_gone(cx, &host, &id, handle, "leaving the window");
}
