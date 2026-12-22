use ardia_state::model::Orientation;
use ardia_state::{Action, PageUpdate, TabId};
use gpui::TestAppContext;

use super::support::send_and_park as send;
use crate::msg::Msg;
use crate::site::model::{PageSelection, PermissionAsk, SelectionRect};
use crate::site::{SiteMsg, SitePage};
use crate::tests::support::{Browser, SteppedClock};
use crate::window::layout::Rect;

fn split_browser(
    cx: &mut TestAppContext,
    orientation: Orientation,
) -> (SteppedClock, Browser, TabId, TabId) {
    let clock = SteppedClock::start();
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://first-pane.example/");
    let second = browser.new_tab(cx, "https://second-pane.example/");
    let tabs = vec![first.clone(), second.clone()];
    browser.act(cx, Action::SplitTabs { tabs, orientation });
    browser.act(
        cx,
        Action::ActivateTab {
            tab: second.clone(),
        },
    );
    browser.settle_split_motion(cx);
    browser.redraw(cx);
    (clock, browser, first, second)
}

fn pane_of(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Rect {
    browser.view(cx, |view| {
        let page = view.layout.expect("laid out").page();
        view.active_pane(page, tab)
    })
}

fn inside(bounds: gpui::Bounds<gpui::Pixels>, pane: Rect) -> bool {
    let (left, top) = (f32::from(bounds.left()), f32::from(bounds.top()));
    let (right, bottom) = (f32::from(bounds.right()), f32::from(bounds.bottom()));
    left >= pane.x - 0.5
        && right <= pane.right() + 0.5
        && top >= pane.y - 0.5
        && bottom <= pane.y + pane.h + 0.5
}

#[gpui::test]
fn selection_bar_follows_the_selection_into_the_focused_pane(cx: &mut TestAppContext) {
    let (_clock, browser, first, second) = split_browser(cx, Orientation::Horizontal);
    let (left, right) = (
        pane_of(&browser, cx, &first),
        pane_of(&browser, cx, &second),
    );
    assert!(right.x > left.right(), "the second tab is the right pane");
    browser.host.set_page_selection(
        second,
        Some(PageSelection {
            text: "split view".into(),
            rect: SelectionRect {
                x: 40.0,
                y: 160.0,
                width: 80.0,
                height: 16.0,
            },
        }),
    );
    send(&browser, cx, Msg::Site(SiteMsg::SelectionChanged));
    cx.executor()
        .advance_clock(std::time::Duration::from_millis(200));
    cx.run_until_parked();
    browser.redraw(cx);
    let bar = browser.drawn(cx, "selection-bar");
    assert!(
        inside(bar, right),
        "the bar sits over the right pane's selection, not over the left pane: {bar:?} vs {right:?}"
    );
}

#[gpui::test]
fn permission_prompt_opens_in_the_pane_that_asks(cx: &mut TestAppContext) {
    let (_clock, browser, first, second) = split_browser(cx, Orientation::Horizontal);
    let right = pane_of(&browser, cx, &second);
    assert!(right.x > pane_of(&browser, cx, &first).right());
    browser.host.set_site_page(
        second,
        Some(SitePage {
            permission: Some(PermissionAsk {
                id: "req-split".into(),
                origin: "https://second-pane.example".into(),
                permissions: vec!["camera".into()],
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    let prompt = browser.drawn(cx, "site-permission-prompt");
    assert!(
        inside(prompt, right),
        "the prompt belongs to the right pane: {prompt:?} vs {right:?}"
    );
}

#[gpui::test]
fn prompts_in_a_lower_pane_clear_its_own_toolbar(cx: &mut TestAppContext) {
    let (_clock, browser, _, second) = split_browser(cx, Orientation::Vertical);
    let (lower, bar) = browser.view(cx, |view| {
        let layout = view.layout.expect("laid out");
        let page = layout.page();
        let pane = view.active_pane(page, &second);
        let local = Rect::new(pane.x - page.x, pane.y - page.y, pane.w, pane.h);
        let tab = view.state.tab(second.as_str()).expect("tab").clone();
        let bar = crate::content::toolbar::PaneBadges::new(&tab, false).bar_height(
            &view.state,
            &layout,
            local,
        );
        (pane, bar)
    });
    browser.host.set_site_page(
        second,
        Some(SitePage {
            permission: Some(PermissionAsk {
                id: "req-lower".into(),
                origin: "https://second-pane.example".into(),
                permissions: vec!["camera".into()],
            }),
            ..SitePage::default()
        }),
    );
    browser.redraw(cx);
    let prompt = browser.drawn(cx, "site-permission-prompt");
    assert!(
        f32::from(prompt.top()) >= lower.y + bar - 0.5,
        "the prompt sits below the lower pane's own bar ({bar}): {prompt:?} vs {lower:?}"
    );
    assert!(inside(prompt, lower));
}

#[gpui::test]
fn a_peek_starts_at_the_click_in_the_pane_below_its_toolbar_at_any_scale(cx: &mut TestAppContext) {
    for orientation in [Orientation::Horizontal, Orientation::Vertical] {
        let (_clock, browser, first, second) = split_browser(cx, orientation);
        let lower = orientation == Orientation::Vertical;
        browser.view(cx, |view| {
            let layout = view.layout.expect("laid out");
            let page = layout.page();
            let start = |source: Option<&TabId>, scale: f32, window_scale: f32| {
                let before = crate::scale::current();
                crate::scale::set(scale);
                let peek = ardia_state::windows::PeekCard {
                    tab_id: TabId::new("p"),
                    source_tab_id: source.cloned(),
                    click_px: Some([100.0, 50.0]),
                };
                let at = view.peek_start(&layout, page, &peek, window_scale);
                crate::scale::set(before);
                at.expect("a start point")
            };
            for (scale, window_scale) in [
                (1.0, 1.0),
                (1.0, 1.5),
                (1.0, 2.0),
                (1.25, 1.0),
                (1.25, 1.5),
                (1.25, 2.0),
            ] {
                let (x, y) = (100.0 / window_scale / scale, 50.0 / window_scale / scale);
                for tab in [&first, &second] {
                    let pane = view.active_pane(page, tab);
                    let local = Rect::new(pane.x - page.x, pane.y - page.y, pane.w, pane.h);
                    let listed = view.state.tab(tab.as_str()).expect("tab");
                    let bar = crate::content::toolbar::PaneBadges::new(listed, false).bar_height(
                        &view.state,
                        &layout,
                        local,
                    );
                    assert_eq!(bar > 0.0, lower && tab == &second);
                    let [left, top] = start(Some(tab), scale, window_scale);
                    assert!(
                        (left - (pane.x + x)).abs() < 0.01,
                        "{tab} at {scale}, {window_scale}"
                    );
                    assert!(
                        (top - (pane.y + bar + y)).abs() < 0.01,
                        "{tab} at {scale}, {window_scale}"
                    );
                }
                let [left, top] = start(None, scale, window_scale);
                assert!((left - (page.x + x)).abs() < 0.01 && (top - (page.y + y)).abs() < 0.01);
            }
        });
    }
}

#[gpui::test]
fn a_peek_from_a_full_screen_pane_starts_from_the_page_it_fills(cx: &mut TestAppContext) {
    let (_clock, browser, _, second) = split_browser(cx, Orientation::Horizontal);
    let update = PageUpdate {
        fullscreen: Some(true),
        ..PageUpdate::default()
    };
    browser.update_page(cx, &second, update);
    browser.redraw(cx);
    browser.view(cx, |view| {
        let layout = view.layout.expect("laid out");
        let page = layout.page();
        let peek = ardia_state::windows::PeekCard {
            tab_id: TabId::new("p"),
            source_tab_id: Some(second.clone()),
            click_px: Some([100.0, 50.0]),
        };
        let [left, top] = view.peek_start(&layout, page, &peek, 2.0).expect("a start");
        let scale = crate::scale::current();
        assert!((left - (page.x + 50.0 / scale)).abs() < 0.01);
        assert!((top - (page.y + 25.0 / scale)).abs() < 0.01);
    });
}

fn ask_camera(browser: &Browser, tab: &TabId, id: &str) {
    browser.host.set_site_page(
        tab.clone(),
        Some(SitePage {
            permission: Some(PermissionAsk {
                id: id.into(),
                origin: "https://pane.example".into(),
                permissions: vec!["camera".into()],
            }),
            ..SitePage::default()
        }),
    );
}

#[gpui::test]
fn a_full_screen_pane_shows_its_own_prompt_over_the_whole_page(cx: &mut TestAppContext) {
    let (_clock, browser, first, second) = split_browser(cx, Orientation::Horizontal);
    let fullscreen = Some(true);
    let update = PageUpdate {
        fullscreen,
        ..PageUpdate::default()
    };
    browser.update_page(cx, &first, update);
    browser.redraw(cx);
    ask_camera(&browser, &first, "req-full");
    browser.redraw(cx);
    let page = browser.view(cx, |view| view.layout.expect("laid out").page());
    let prompt = browser.drawn(cx, "site-permission-prompt");
    assert!(
        inside(prompt, page),
        "the full-screen tab's prompt shows over the page it fills: {prompt:?} vs {page:?}"
    );
    browser.host.set_site_page(first, None);
    ask_camera(&browser, &second, "req-hidden");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "site-permission-prompt").is_none(),
        "the active pane is hidden behind the full-screen tab, so its prompt waits"
    );
}
