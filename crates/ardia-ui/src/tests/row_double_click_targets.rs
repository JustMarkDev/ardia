use std::time::Duration;

use ardia_state::model::TabPin;
use ardia_state::{Action, TabId};
use gpui::{
    Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext, point, px,
};

use super::support::{Browser, CLICK_REACH, tab_row, tab_selector};
use crate::UiHost;
use crate::msg::RenameTarget;

const RAPID_SECOND_CLICK: Duration = Duration::from_millis(240);

fn press(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>, click_count: usize) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count,
        first_mouse: false,
    });
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: at,
        modifiers: Modifiers::none(),
        click_count,
    });
    visual.run_until_parked();
    browser.redraw(cx);
}

fn hover(browser: &Browser, cx: &mut TestAppContext, at: Point<Pixels>) {
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    browser.redraw(cx);
}

fn renaming(browser: &Browser, cx: &mut TestAppContext) -> Option<RenameTarget> {
    browser.view(cx, |view| view.ui.rename.clone())
}

fn close_of(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> Bounds<Pixels> {
    let row = tab_row(browser, cx, tab);
    hover(browser, cx, row.center());
    let close = browser
        .bounds(cx, "row-close")
        .expect("the hovered row shows its close button");
    assert!(
        row.contains(&close.center()),
        "the close button sits on {tab:?}"
    );
    close
}

fn top_down(browser: &Browser, cx: &mut TestAppContext, tabs: &[TabId]) -> Vec<TabId> {
    browser.redraw(cx);
    browser.settle_rows(cx);
    let mut placed: Vec<(Pixels, TabId)> = tabs
        .iter()
        .map(|tab| (tab_row(browser, cx, tab).top(), tab.clone()))
        .collect();
    placed.sort_by(|a, b| a.0.partial_cmp(&b.0).expect("row tops are numbers"));
    placed.into_iter().map(|(_, tab)| tab).collect()
}

fn tabs(cx: &mut TestAppContext, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let made: Vec<TabId> = (1..=count)
        .map(|n| browser.new_tab(cx, &format!("https://example.org/tab-{n}")))
        .collect();
    let made = top_down(&browser, cx, &made);
    cx.executor().advance_clock(CLICK_REACH);
    (browser, made)
}

fn close_then_press_beside_it(
    browser: &Browser,
    cx: &mut TestAppContext,
    closed: &TabId,
    next: &TabId,
) -> Point<Pixels> {
    let close = close_of(browser, cx, closed);
    press(browser, cx, close.center(), 1);
    assert!(
        browser.state().tab(closed.as_str()).is_none(),
        "the first click closes {closed:?}"
    );
    cx.executor().advance_clock(RAPID_SECOND_CLICK);
    browser.settle_rows(cx);
    let beside = point(close.left() - px(3.), close.center().y);
    assert!(
        tab_row(browser, cx, next).contains(&beside),
        "{next:?} slid under the pointer"
    );
    press(browser, cx, beside, 2);
    beside
}

#[gpui::test]
fn a_click_on_the_next_row_after_closing_a_tab_never_renames_it(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 3);
    let (first, second) = (&made[0], &made[1]);
    close_then_press_beside_it(&browser, cx, first, second);
    assert_eq!(
        renaming(&browser, cx),
        None,
        "a click on the row that slid under the pointer is a single click"
    );
    assert!(browser.bounds(cx, "rename-input").is_none());
    assert_eq!(
        browser.active(),
        *second,
        "the second click selects the row it landed on"
    );
}

#[gpui::test]
fn a_double_click_on_one_row_still_renames_it(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 3);
    let second = &made[1];
    let row = tab_row(&browser, cx, second);
    hover(&browser, cx, row.center());
    press(&browser, cx, row.center(), 1);
    press(&browser, cx, row.center(), 2);
    assert_eq!(
        renaming(&browser, cx),
        Some(RenameTarget::Tab(second.clone()))
    );
    assert!(browser.bounds(cx, "rename-input").is_some());
}

#[gpui::test]
fn a_double_click_on_the_row_that_slid_under_the_pointer_renames_it(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 3);
    let (first, second) = (&made[0], &made[1]);
    let beside = close_then_press_beside_it(&browser, cx, first, second);
    assert_eq!(renaming(&browser, cx), None);
    press(&browser, cx, beside, 3);
    assert_eq!(
        renaming(&browser, cx),
        Some(RenameTarget::Tab(second.clone())),
        "two clicks on the same row are a double click"
    );
}

#[gpui::test]
fn closing_tabs_in_a_folder_quickly_never_renames_the_next_one(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 3);
    browser.act(
        cx,
        Action::GroupTabs {
            tabs: made.clone(),
            name: "Reading".into(),
            pinned: false,
        },
    );
    let made = top_down(&browser, cx, &made);
    close_then_press_beside_it(&browser, cx, &made[0], &made[1]);
    assert_eq!(renaming(&browser, cx), None);
    close_then_press_beside_it(&browser, cx, &made[1], &made[2]);
    assert_eq!(renaming(&browser, cx), None);
}

#[gpui::test]
fn a_press_on_close_that_closes_nothing_never_arms_a_rename(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 2);
    let first = &made[0];
    let close = close_of(&browser, cx, first);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position: close.center(),
        modifiers: Modifiers::none(),
        click_count: 1,
        first_mouse: false,
    });
    let away = point(close.left() - px(3.), close.center().y);
    visual.simulate_mouse_move(away, Some(MouseButton::Left), Modifiers::none());
    visual.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position: away,
        modifiers: Modifiers::none(),
        click_count: 1,
    });
    visual.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.state().tab(first.as_str()).is_some(),
        "releasing off the close button keeps the tab"
    );
    press(&browser, cx, away, 2);
    assert_eq!(
        renaming(&browser, cx),
        None,
        "a press on the close button is not the first click of a rename"
    );
}

#[gpui::test]
fn a_click_on_the_next_pinned_tile_after_another_selects_it(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 3);
    let keep = made[2].clone();
    for tab in &made[..2] {
        browser.act(
            cx,
            Action::SetPin {
                tab: tab.clone(),
                pin: Some(TabPin::TILE),
            },
        );
    }
    browser.act(cx, Action::ActivateTab { tab: keep });
    browser.redraw(cx);
    browser.settle_rows(cx);
    let first = browser
        .bounds(cx, tab_selector("tile", &made[0]))
        .expect("the first tile");
    let second = browser
        .bounds(cx, tab_selector("tile", &made[1]))
        .expect("the second tile");
    press(&browser, cx, first.center(), 1);
    assert_eq!(browser.active(), made[0]);
    press(&browser, cx, second.center(), 2);
    assert_eq!(
        browser.active(),
        made[1],
        "a click on another tile is its own single click"
    );
}

#[gpui::test]
fn closing_a_tab_then_clicking_the_empty_sidebar_opens_no_tab(cx: &mut TestAppContext) {
    let (browser, made) = tabs(cx, 2);
    let last = &made[1];
    let close = close_of(&browser, cx, last);
    press(&browser, cx, close.center(), 1);
    assert!(browser.state().tab(last.as_str()).is_none());
    cx.executor().advance_clock(RAPID_SECOND_CLICK);
    browser.settle_rows(cx);
    let before = browser.tab_count();
    let empty = browser
        .bounds(cx, "sidebar-empty")
        .expect("the empty sidebar area");
    press(
        &browser,
        cx,
        point(close.center().x, empty.top() + px(4.)),
        2,
    );
    assert_eq!(
        browser.tab_count(),
        before,
        "a click on the empty area after closing a tab is a single click"
    );
}

#[gpui::test]
fn a_double_click_on_the_empty_sidebar_still_opens_a_tab(cx: &mut TestAppContext) {
    let (browser, _) = tabs(cx, 1);
    let before = browser.tab_count();
    let empty = browser
        .bounds(cx, "sidebar-empty")
        .expect("the empty sidebar area");
    let at = point(empty.center().x, empty.top() + px(4.));
    press(&browser, cx, at, 1);
    press(&browser, cx, at, 2);
    assert_eq!(browser.tab_count(), before + 1);
}

fn opened(browser: &Browser, url: &str) -> bool {
    browser.state().tabs.values().any(|tab| tab.url == url)
}

#[gpui::test]
fn a_click_on_the_next_bookmark_row_selects_it_and_only_its_own_double_click_opens_it(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let profile = super::support::active_profile(&browser);
    for name in ["Alpha", "Beta"] {
        crate::pages::bookmarks::edits::add_url_to_bar(
            browser.host.store(),
            &profile,
            name,
            &format!("https://{}.example/", name.to_lowercase()),
        )
        .expect("a bookmark");
    }
    browser.new_tab(cx, "ardia://bookmarks");
    let alpha = browser
        .bounds(cx, "bookmark-row:Alpha")
        .expect("the Alpha row");
    let beta = browser
        .bounds(cx, "bookmark-row:Beta")
        .expect("the Beta row");
    press(&browser, cx, alpha.center(), 1);
    press(&browser, cx, beta.center(), 2);
    assert!(
        !opened(&browser, "https://beta.example/"),
        "a click on another bookmark row is its own single click"
    );
    press(&browser, cx, beta.center(), 3);
    assert!(
        opened(&browser, "https://beta.example/"),
        "two clicks on the same bookmark row open it"
    );
}

#[gpui::test]
fn a_flattened_descendant_renames_in_its_visible_row(cx: &mut TestAppContext) {
    use super::nested_fold::{Active, Nested, nested, set_folded};
    let _clock = super::support::SteppedClock::start();
    let Nested { browser, outer, .. } = nested(cx, 20, Active::Inner);
    set_folded(&browser, cx, &outer, true);
    browser.redraw(cx);
    crate::sidebar::motion_clock::advance(Duration::from_millis(200));
    browser.redraw(cx);
    let tab = browser.active();
    let row = tab_row(&browser, cx, &tab);
    hover(&browser, cx, row.center());
    press(&browser, cx, row.center(), 1);
    press(&browser, cx, row.center(), 2);
    assert_eq!(renaming(&browser, cx), Some(RenameTarget::Tab(tab)));
    let input = browser.bounds(cx, "rename-input").expect("rename field");
    assert!(row.contains(&input.center()));
}
