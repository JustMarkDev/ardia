use std::time::Duration;

use ardia_state::model::SidebarSide;
use gpui::{Bounds, Modifiers, TestAppContext, VisualTestContext, point, px, size};

use super::support::Browser;
use crate::sidebar::hover_card::{CardReach, card_reach, left_away_from_card, shown_tab};

#[test]
fn the_safe_triangle_runs_from_the_exit_to_the_cards_near_edge() {
    let card = Bounds::new(point(px(200.), px(100.)), size(px(264.), px(160.)));
    let exit = point(px(150.), px(120.));
    assert_eq!(
        card_reach(card, exit, point(px(210.), px(150.))),
        CardReach::Covered
    );
    assert_eq!(
        card_reach(card, exit, point(px(170.), px(140.))),
        CardReach::Aiming
    );
    assert_eq!(
        card_reach(card, exit, point(px(190.), px(230.))),
        CardReach::Aiming
    );
    assert_eq!(
        card_reach(card, exit, point(px(140.), px(130.))),
        CardReach::Away,
        "moving back"
    );
    assert_eq!(
        card_reach(card, exit, point(px(160.), px(60.))),
        CardReach::Away,
        "above the card"
    );
}

#[test]
fn only_an_exit_behind_or_above_the_row_dismisses_at_once() {
    let anchor = Bounds::new(point(px(10.), px(100.)), size(px(170.), px(34.)));
    let card = Some(Bounds::new(
        point(px(188.), px(100.)),
        size(px(264.), px(160.)),
    ));
    let left = SidebarSide::Left;
    assert!(
        left_away_from_card(anchor, card, point(px(10.), px(115.)), left),
        "behind"
    );
    assert!(
        left_away_from_card(anchor, card, point(px(90.), px(100.)), left),
        "above"
    );
    assert!(
        !left_away_from_card(anchor, card, point(px(120.), px(134.)), left),
        "below"
    );
    assert!(
        !left_away_from_card(anchor, card, point(px(180.), px(120.)), left),
        "toward"
    );
}

#[gpui::test]
fn a_card_stays_while_the_pointer_heads_for_it_through_the_row_below(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://example.org/");
    let second = browser.new_tab(cx, "https://example.net/");
    browser.new_tab(cx, "https://example.com/");
    browser.settle_rows(cx);
    let row_selector: &'static str =
        Box::leak(format!("tab-row:{}", first.as_str()).into_boxed_str());
    let row = browser.bounds(cx, row_selector).expect("the row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    while visual.debug_bounds("tab-hover-card").is_none() {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 2000, "the card shows once the pointer rests");
    }
    let window = browser.window.as_str().to_owned();
    assert_eq!(shown_tab(&window), Some(first.clone()));
    let below = point(row.center().x + px(12.), row.bottom() + px(4.));
    visual.simulate_mouse_move(below, None, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        shown_tab(&window),
        Some(first.clone()),
        "leaving the row downward, toward the card, keeps it, as the old app's aim hold did"
    );
    visual.executor().advance_clock(Duration::from_millis(180));
    visual.run_until_parked();
    assert_eq!(
        shown_tab(&window),
        Some(first.clone()),
        "the 160 ms leave grace doesn't end an aim hold early"
    );
    visual.executor().advance_clock(Duration::from_millis(
        crate::sidebar::hover_card::AIM_HOLD_MS,
    ));
    visual.run_until_parked();
    assert_ne!(
        shown_tab(&window),
        Some(first),
        "a pointer that never reaches the card lets it go once the aim hold ends"
    );
    assert!(
        crate::sidebar::hover_card::holds_card(&window, &second),
        "the row the pointer stopped on takes the hover, so its own card follows"
    );
    let mut waited = 0;
    while shown_tab(&window) != Some(second.clone()) {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(
            waited < 2000,
            "the crossed row's own card opens with no further pointer movement"
        );
    }
}

#[gpui::test]
fn a_hold_that_is_overtaken_never_cancels_the_next_rows_hover(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.new_tab(cx, "https://example.org/");
    browser.new_tab(cx, "https://example.net/");
    let third = browser.new_tab(cx, "https://example.com/");
    browser.settle_rows(cx);
    let selector = |tab: &ardia_state::TabId| -> &'static str {
        Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str())
    };
    let row = browser.bounds(cx, selector(&first)).expect("the row");
    let far = browser.bounds(cx, selector(&third)).expect("the third row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    while visual.debug_bounds("tab-hover-card").is_none() {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 2000, "the card shows once the pointer rests");
    }
    let window = browser.window.as_str().to_owned();
    let below = point(row.center().x + px(12.), row.bottom() + px(4.));
    visual.simulate_mouse_move(below, None, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(shown_tab(&window), Some(first));
    let away = point(far.origin.x + px(4.), far.center().y);
    visual.simulate_mouse_move(away, None, Modifiers::none());
    visual.run_until_parked();
    visual.executor().advance_clock(Duration::from_millis(
        crate::sidebar::hover_card::AIM_HOLD_MS + 20,
    ));
    visual.run_until_parked();
    assert!(
        crate::sidebar::hover_card::holds_card(&window, &third),
        "the earlier hold's timer doesn't clear the hover of the row the pointer went on to"
    );
}

#[gpui::test]
fn a_calendar_preview_stays_reachable_across_the_top_of_the_next_tile(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let calendar = browser.new_tab(cx, "https://calendar.google.com/");
    let neighbour = browser.new_tab(cx, "https://example.org/");
    browser.host.stage(|staged| {
        staged.live = Some(std::sync::Arc::new(ardia_state::live::LiveState::default()));
        staged.calendar = Some(std::sync::Arc::new(crate::live::CalendarView {
            access: crate::live::CalendarAccess::FullAccess,
            ..Default::default()
        }));
    });
    for tab in [&calendar, &neighbour] {
        browser.act(
            cx,
            ardia_state::Action::SetPin {
                tab: tab.clone(),
                pin: Some(ardia_state::model::TabPin::TILE),
            },
        );
    }
    browser.settle_rows(cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    let tile = |id: &ardia_state::TabId| -> &'static str {
        Box::leak(format!("tile:{id}").into_boxed_str())
    };
    let origin = visual.debug_bounds(tile(&calendar)).unwrap();
    let adjacent = visual.debug_bounds(tile(&neighbour)).unwrap();
    let enter = point(origin.right() - px(6.), origin.origin.y + px(2.));
    visual.simulate_mouse_move(enter, None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(enter + point(px(1.), px(0.)), None, Modifiers::none());
    visual.run_until_parked();
    visual.executor().advance_clock(Duration::from_millis(900));
    visual.run_until_parked();
    let preview = visual
        .debug_bounds("tab-hover-card")
        .expect("calendar preview");
    assert!(preview.origin.x > adjacent.right());
    let crossing = point(adjacent.origin.x + px(2.), origin.origin.y + px(1.));
    visual.simulate_mouse_move(crossing, None, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(shown_tab(browser.window.as_str()), Some(calendar.clone()));
    visual.executor().advance_clock(Duration::from_millis(245));
    visual.run_until_parked();
    assert_eq!(
        shown_tab(browser.window.as_str()),
        Some(calendar.clone()),
        "the preview remains available during the 245 ms crossing"
    );
    visual.simulate_mouse_move(preview.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.executor().advance_clock(Duration::from_millis(250));
    visual.run_until_parked();
    assert_eq!(shown_tab(browser.window.as_str()), Some(calendar));
}

#[gpui::test]
fn clicking_the_page_while_a_tab_hover_card_is_open_dismisses_it_immediately(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.org/");
    browser.settle_rows(cx);
    let page = browser.bounds(cx, "page").expect("the page").center();
    let row_selector: &'static str =
        Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str());
    let row = browser.bounds(cx, row_selector).expect("the row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    while visual.debug_bounds("tab-hover-card").is_none() {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        assert!(waited < 2000, "the card shows once the pointer rests");
    }
    let window = browser.window.as_str().to_owned();
    assert_eq!(shown_tab(&window), Some(tab));

    visual.simulate_mouse_move(page, None, Modifiers::none());
    visual.simulate_mouse_down(page, gpui::MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(page, gpui::MouseButton::Left, Modifiers::none());
    visual.run_until_parked();
    assert_eq!(
        shown_tab(&window),
        None,
        "clicking outside the tab hover card dismisses it right away"
    );
}
