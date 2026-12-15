use ardia_state::TabId;
use gpui::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, row_selector};
use crate::msg::Msg;

fn peeking_sidebar(cx: &mut TestAppContext) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..4)
        .map(|i| browser.new_tab(cx, &format!("https://auto{i}.test/")))
        .collect();
    reveal_floating_sidebar(&browser, cx);
    (browser, tabs)
}

fn reveal_floating_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    browser.settle_rows(cx);
    browser.keys(cx, "cmd-s");
    browser
        .handle
        .update(cx, |view, _, _| view.dock.snap(0.0))
        .expect("open");
    browser.redraw(cx);
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(true), window, cx);
            view.handle(Msg::EdgeHover(false), window, cx);
            view.handle(Msg::EdgeHover(true), window, cx);
            view.peek.snap(1.0);
        })
        .expect("open");
    browser.redraw(cx);
    browser.settle_rows(cx);
    assert!(
        browser.bounds(cx, "peek-sidebar").is_some(),
        "the floating sidebar is out"
    );
}

fn still_a_sidebar_drag(visual: &mut VisualTestContext, window: &str, step: &str) {
    let on_page = crate::sidebar::drag::with_drag(window, |s| s.page_hover.is_over());
    assert!(
        !on_page,
        "{step}: a pointer over the floating sidebar is over the sidebar, not the page under it"
    );
    assert!(
        visual.debug_bounds("pane-drop-preview").is_none(),
        "{step}: no split preview while the tab is still over the sidebar"
    );
}

#[gpui::test]
fn a_row_dragged_inside_the_auto_hidden_sidebar_stays_a_sidebar_drag(cx: &mut TestAppContext) {
    let (browser, tabs) = peeking_sidebar(cx);
    let from = browser
        .bounds(cx, row_selector(&tabs[0]))
        .expect("the first row shows in the floating sidebar");
    let onto = browser
        .bounds(cx, row_selector(&tabs[2]))
        .expect("the third row shows in the floating sidebar");
    let window = browser.window.as_str().to_owned();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        from.center() + point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    still_a_sidebar_drag(&mut visual, &window, "the lift");
    let target = onto.center() + point(px(0.), px(8.));
    for step in 0..3 {
        visual.simulate_mouse_move(target, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        still_a_sidebar_drag(&mut visual, &window, &format!("move {step}"));
    }
    visual.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    let state = browser.state();
    assert!(state.split_of(tabs[0].as_str()).is_none(), "no split");
    let order = state
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default();
    let at = |t: &TabId| order.iter().position(|o| o == t);
    assert!(
        at(&tabs[0]) > at(&tabs[2]),
        "the drop reorders the row: {order:?}"
    );
}

#[gpui::test]
fn once_the_floating_sidebar_closes_mid_drag_its_old_band_is_page_again(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (browser, tabs) = peeking_sidebar(cx);
    let from = browser
        .bounds(cx, row_selector(&tabs[0]))
        .expect("the first row shows in the floating sidebar");
    let page = browser.bounds(cx, "page").expect("the page");
    let window = browser.window.as_str().to_owned();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_down(from.center(), MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(
        from.center() + point(px(0.), px(12.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let out = point(page.right() - px(40.), page.center().y);
    for _ in 0..2 {
        visual.simulate_mouse_move(out, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::EdgeHover(false), window, cx);
            view.peek.snap(0.0);
        })
        .expect("open");
    browser.redraw(cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    assert!(
        visual.debug_bounds("peek-sidebar").is_none(),
        "the floating sidebar closed in one update, as with Reduce Motion"
    );
    let band = point(from.center().x, page.center().y);
    assert!(
        page.contains(&band),
        "the old sidebar band lies over the page"
    );
    for _ in 0..2 {
        visual.simulate_mouse_move(band, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
    }
    let page_hover = crate::sidebar::drag::with_drag(&window, |s| s.page_hover);
    assert_eq!(
        page_hover,
        crate::sidebar::drag::PageHover::Target,
        "with the sidebar gone, its old band is page again and offers a split ({page_hover:?})"
    );
}

#[gpui::test]
fn a_pane_dragged_over_the_floating_sidebar_aims_no_pane_under_it(cx: &mut TestAppContext) {
    use crate::sidebar::motion_clock;
    motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let left = browser.active();
    let right = browser.new_tab(cx, "https://right.test/");
    browser.act(
        cx,
        ardia_state::Action::SplitTabs {
            tabs: vec![left, right.clone()],
            orientation: ardia_state::model::Orientation::Horizontal,
        },
    );
    browser.act(cx, ardia_state::Action::ActivateTab { tab: right.clone() });
    reveal_floating_sidebar(&browser, cx);
    let page = browser.bounds(cx, "split-view").expect("the split");
    let sidebar = browser
        .bounds(cx, "peek-sidebar")
        .expect("the floating sidebar");
    let over_sidebar = point(sidebar.center().x, page.center().y);
    assert!(
        page.contains(&over_sidebar),
        "the floating sidebar lies over the split"
    );
    let look = crate::content::pane_drag::PaneButtonLook {
        size: 30.0,
        radius: 7.0,
        glyph: crate::primitives::icons::Icon::Split,
        glyph_size: 13.0,
        fill: gpui::black(),
        ink: gpui::white(),
    };
    let start = point(page.right() - px(200.), page.center().y);
    let left_pane_uncovered = point(page.center().x - px(30.), page.center().y);
    assert!(
        left_pane_uncovered.x > sidebar.right(),
        "the left pane shows beside the floating sidebar"
    );
    browser
        .handle
        .update(cx, |_, window, cx| {
            let down = gpui::MouseDownEvent {
                button: MouseButton::Left,
                position: start,
                modifiers: Modifiers::none(),
                click_count: 1,
                first_mouse: false,
            };
            crate::content::pane_drag::press(right.clone(), look, &down, window, cx);
        })
        .expect("open");
    let mut preview_after_move = |to| {
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        visual.run_until_parked();
        motion_clock::advance(crate::content::split_view::DROP_PREVIEW_FADE * 2);
        browser.redraw(cx);
        let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
        visual.debug_bounds("pane-drop-preview").is_some()
    };
    assert!(
        !preview_after_move(over_sidebar),
        "a pane dragged over the floating sidebar aims nothing under it"
    );
    assert!(
        preview_after_move(left_pane_uncovered),
        "a pane dragged onto the uncovered part of its neighbour aims it"
    );
    motion_clock::run_freely();
}
