use gpui::{TestAppContext, px, size};

use super::support::Browser;
use crate::mock::HostCall;
use crate::window::page_overlays::{HandoffCard, PageOverlay};

fn card(id: &str) -> PageOverlay {
    PageOverlay {
        handoff: Some(HandoffCard {
            id: id.into(),
            site: "bank.example".into(),
            reason: "Solve the CAPTCHA".into(),
            hint: Some("when your account opens".into()),
            collapsed: false,
        }),
        ..Default::default()
    }
}

#[gpui::test]
fn a_handoff_card_names_the_site_and_answers_done_and_cancel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_page_overlay(tab.clone(), card("h1"));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "handoff-card").is_some(),
        "the card shows over the page"
    );
    assert!(browser.bounds(cx, "handoff-site").is_some());
    assert!(browser.bounds(cx, "handoff-reason").is_some());
    assert!(browser.bounds(cx, "handoff-hint").is_some());
    let cancel = browser.drawn(cx, "handoff-cancel");
    let done = browser.drawn(cx, "handoff-done");
    assert!(cancel.right() < done.left(), "Cancel sits before Done");

    browser.click(cx, "handoff-done");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::AnswerHandoff { tab: answered, id, done: true }
            if *answered == tab && id == "h1"
    )));

    browser.host.set_page_overlay(tab.clone(), card("h2"));
    browser.redraw(cx);
    browser.click(cx, "handoff-cancel");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::AnswerHandoff { tab: answered, id, done: false }
            if *answered == tab && id == "h2"
    )));
}

#[gpui::test]
fn a_handoff_card_keeps_its_buttons_inside_a_narrow_pane(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.host.set_page_overlay(tab, card("h1"));
    for width in [520.0, 440.0] {
        browser
            .visual(cx)
            .simulate_resize(size(px(width), px(600.0)));
        browser.redraw(cx);
        let window = browser.update(cx, |_, window, _| window.viewport_size());
        let card = browser.drawn(cx, "handoff-card");
        assert!(card.left() >= px(0.0), "the card starts inside the pane");
        assert!(
            card.right() <= window.width,
            "the card ends inside the pane: {card:?} in {window:?}"
        );
        for name in ["handoff-take-over", "handoff-cancel", "handoff-done"] {
            let button = browser.drawn(cx, name);
            assert!(
                button.left() >= card.left()
                    && button.right() <= card.right()
                    && button.bottom() <= card.bottom(),
                "{name} stays inside the card at width {width}: {button:?} in {card:?}"
            );
        }
    }
}

fn collapsed(id: &str) -> PageOverlay {
    let mut overlay = card(id);
    if let Some(card) = overlay.handoff.as_mut() {
        card.collapsed = true;
    }
    overlay
}

fn agent_row(tab: &ardia_state::TabId) -> &'static str {
    Box::leak(format!("agent-row:{tab}").into_boxed_str())
}

#[gpui::test]
fn take_over_asks_the_app_and_a_collapsed_card_keeps_done_and_cancel(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    let raw = std::ptr::NonNull::<u32>::dangling().as_ptr() as usize;
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void)),
        None,
    );
    browser.host.set_page_overlay(tab.clone(), card("h1"));
    browser.redraw(cx);
    let focused = browser.update(cx, |view, window, cx| view.natives.focus(&tab, window, cx));
    assert!(focused, "the page takes focus");
    let take_over = browser.drawn(cx, "handoff-take-over");
    let cancel = browser.drawn(cx, "handoff-cancel");
    assert!(
        take_over.right() < cancel.left(),
        "Take over sits before Cancel and Done"
    );
    browser.click(cx, "handoff-take-over");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::TakeOverHandoff { tab: taken, id } if *taken == tab && id == "h1"
    )));
    assert!(
        !browser
            .host
            .calls()
            .iter()
            .any(|call| matches!(call, HostCall::AnswerHandoff { .. })),
        "taking over doesn't answer the agent"
    );
    browser.redraw(cx);
    assert!(
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.natives
                    .focus_handle(&tab, cx)
                    .is_some_and(|handle| handle.is_focused(window))
            })
            .unwrap_or(false),
        "taking over puts the person back in the page"
    );

    browser.host.set_page_overlay(tab.clone(), collapsed("h1"));
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "handoff-card").is_none(),
        "the card collapsed"
    );
    let pill = browser.drawn(cx, "handoff-pill");
    let done = browser.drawn(cx, "handoff-pill-done");
    assert!(browser.bounds(cx, "handoff-pill-cancel").is_some());
    assert!(done.right() <= pill.right());
    browser.click(cx, "handoff-pill-done");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::AnswerHandoff { tab: answered, id, done: true } if *answered == tab && id == "h1"
    )));

    browser.host.set_page_overlay(tab.clone(), collapsed("h2"));
    browser.redraw(cx);
    browser.click(cx, "handoff-pill-cancel");
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::AnswerHandoff { tab: answered, id, done: false } if *answered == tab && id == "h2"
    )));
}

#[gpui::test]
fn an_agent_held_page_draws_a_quiet_edge_and_its_last_point(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.active();
    browser.redraw(cx);
    assert!(browser.bounds(cx, "agent-edge").is_none());
    assert!(browser.bounds(cx, "agent-cursor").is_none());
    browser.host.set_page_overlay(
        tab.clone(),
        PageOverlay {
            agent: true,
            cursor: Some((40, 60)),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    let edge = browser.drawn(cx, "agent-edge");
    let cursor = browser.drawn(cx, "agent-cursor");
    let middle = cursor.center();
    assert!(
        (middle.x - edge.left() - px(40.0)).abs() <= px(1.0),
        "{cursor:?} in {edge:?}"
    );
    assert!(
        (middle.y - edge.top() - px(60.0)).abs() <= px(1.0),
        "{cursor:?} in {edge:?}"
    );
    browser.host.set_page_overlay(
        tab,
        PageOverlay {
            agent: true,
            ..Default::default()
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "agent-edge").is_some());
    assert!(
        browser.bounds(cx, "agent-cursor").is_none(),
        "the cursor goes"
    );
}

#[gpui::test]
fn every_held_tab_row_is_marked_and_a_release_unmarks_only_its_own(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second.example/");
    browser.redraw(cx);
    assert!(browser.bounds(cx, agent_row(&first)).is_none());
    browser.host.set_agent_holds(first.clone(), true);
    browser.host.set_agent_holds(second.clone(), true);
    browser.redraw(cx);
    assert!(browser.bounds(cx, agent_row(&first)).is_some());
    assert!(browser.bounds(cx, agent_row(&second)).is_some());
    browser.host.set_agent_holds(first.clone(), false);
    browser.redraw(cx);
    assert!(browser.bounds(cx, agent_row(&first)).is_none(), "released");
    assert!(
        browser.bounds(cx, agent_row(&second)).is_some(),
        "still held"
    );
}

#[gpui::test]
fn a_held_pinned_tile_carries_the_agent_mark(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let pinned = browser.new_tab(cx, "https://pinned.example/");
    browser.act(
        cx,
        ardia_state::actions::Action::SetPin {
            tab: pinned.clone(),
            pin: Some(ardia_state::model::TabPin::TILE),
        },
    );
    browser.redraw(cx);
    let tile: &'static str = Box::leak(format!("tile:{pinned}").into_boxed_str());
    assert!(
        browser.bounds(cx, tile).is_some(),
        "the tab shows as a tile"
    );
    assert!(browser.bounds(cx, agent_row(&pinned)).is_none());
    browser.host.set_agent_holds(pinned.clone(), true);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, agent_row(&pinned)).is_some(),
        "a held tile is marked like a held row"
    );
}

#[gpui::test]
fn handoff_and_agent_overlays_cut_holes_in_a_native_page(cx: &mut TestAppContext) {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    browser.redraw(cx);
    cx.run_until_parked();
    let (tab, page) = browser.host.measured_page_slots()[0].clone();
    assert!(browser.host.measured_page_holes_for(&tab).is_empty());

    for (overlay, name) in [(card("h1"), "the card"), (collapsed("h1"), "the pill")] {
        browser.host.set_page_overlay(tab.clone(), overlay);
        browser.redraw(cx);
        cx.run_until_parked();
        let holes = browser.host.measured_page_holes_for(&tab);
        assert!(
            holes.iter().any(|hole| hole.radius > 0.0
                && hole.frame.x > page.x + page.width / 2.0
                && hole.frame.y < page.y + page.height / 3.0),
            "{name} cuts its hole at the top right of {page:?}: {holes:?}"
        );
    }

    browser.host.set_page_overlay(
        tab.clone(),
        PageOverlay {
            agent: true,
            cursor: Some((40, 60)),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    cx.run_until_parked();
    let holes = browser.host.measured_page_holes_for(&tab);
    assert!(
        holes.len() >= 5,
        "four edge strips and the cursor: {holes:?}"
    );
    assert!(
        holes
            .iter()
            .all(|hole| hole.frame.width.min(hole.frame.height) <= 32.0),
        "the edge and cursor cut only narrow holes: {holes:?}"
    );
    assert!(
        holes
            .iter()
            .any(|hole| (hole.frame.y - page.y).abs() < 0.5 && hole.frame.width > page.width / 2.0),
        "the top strip starts at the page's own top edge, under the painted border: {holes:?} in {page:?}"
    );
    assert!(
        holes.iter().any(
            |hole| (hole.frame.x - page.x).abs() < 0.5 && hole.frame.height > page.height / 2.0
        ),
        "the left strip starts at the page's own left edge: {holes:?} in {page:?}"
    );
}

#[gpui::test]
fn the_pane_beside_the_active_one_shows_its_own_agent_marks(cx: &mut TestAppContext) {
    use ardia_state::model::Orientation;
    let _clock = super::support::SteppedClock::start();
    let browser = Browser::open(cx);
    let left = browser.active();
    let right = browser.new_tab(cx, "https://right.example/");
    browser.split_tabs(
        cx,
        vec![left.clone(), right.clone()],
        Orientation::Horizontal,
    );
    browser.settle_split_motion(cx);
    browser.activate_tab(cx, &left);
    browser.host.set_page_overlay(
        right.clone(),
        PageOverlay {
            agent: true,
            cursor: Some((10, 10)),
            ..card("beside")
        },
    );
    browser.redraw(cx);
    assert_eq!(browser.active(), left, "the other pane is the active one");
    let edge = browser.drawn(cx, "agent-edge");
    let card = browser.drawn(cx, "handoff-card");
    assert!(browser.bounds(cx, "agent-cursor").is_some());
    assert!(
        card.left() >= edge.left() && card.right() <= edge.right(),
        "the card sits in its own pane: {card:?} in {edge:?}"
    );
    let window = browser.update(cx, |_, window, _| window.viewport_size());
    assert!(
        edge.left() > window.width * 0.33,
        "the right pane's edge is drawn on the right: {edge:?}"
    );
    browser.click(cx, "handoff-take-over");
    browser.redraw(cx);
    assert!(browser.host.calls().iter().any(|call| matches!(
        call,
        HostCall::TakeOverHandoff { tab, id } if *tab == right && id == "beside"
    )));
    assert_eq!(
        browser.active(),
        right,
        "taking over in the other pane puts the person in that pane"
    );
}
