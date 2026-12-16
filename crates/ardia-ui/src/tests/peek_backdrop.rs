use ardia_engine::{PageHole, Rect};
use ardia_state::{Action, TabId};
use gpui::{ForeignWindowShade, TestAppContext};

use super::support::Browser;
use crate::content::peek_overlay::{SCRIM_DARK, SCRIM_LIGHT};
use crate::host::UiHost;
use crate::msg::Msg;

fn slotted(cx: &mut TestAppContext, shades: bool) -> Browser {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    cx.set_shades_foreign_windows(browser.handle.into(), shades);
    let visual = browser.visual(cx);
    visual.simulate_resize(gpui::size(gpui::px(1150.0), gpui::px(820.0)));
    visual.simulate_scale_factor_change(1.0);
    browser.redraw(cx);
    cx.run_until_parked();
    browser
}

fn open_peek(browser: &Browser, cx: &mut TestAppContext) -> (TabId, TabId) {
    let source = browser.active();
    let peek = browser
        .host
        .store()
        .dispatch(Action::OpenPeek {
            window: browser.window.clone(),
            url: "https://peek.example/article".into(),
            source: Some(source.clone()),
        })
        .expect("a peek")
        .tab
        .expect("a peek tab");
    cx.run_until_parked();
    browser.open_peek_fully(cx);
    browser.redraw(cx);
    cx.run_until_parked();
    (source, peek)
}

fn shades(browser: &Browser, cx: &mut TestAppContext) -> Vec<ForeignWindowShade> {
    browser.redraw(cx);
    cx.run_until_parked();
    browser.update(cx, |_, window, _| window.foreign_window_shades().to_vec())
}

fn page_of(browser: &Browser, tab: &TabId) -> Rect {
    browser
        .host
        .measured_page_slots()
        .into_iter()
        .find(|(slot, _)| slot == tab)
        .map(|(_, frame)| frame)
        .expect("the page is placed")
}

fn shades_page(shade: &ForeignWindowShade, page: Rect) -> bool {
    shade.bounds.origin.x.0 == page.x.round() as i32
        && shade.bounds.origin.y.0 == page.y.round() as i32
        && shade.bounds.size.width.0 == page.width.round() as i32
        && shade.bounds.size.height.0 == page.height.round() as i32
}

fn covers(hole: &PageHole, page: Rect) -> bool {
    hole.frame.x <= page.x + 1.0
        && hole.frame.y <= page.y + 1.0
        && hole.frame.x + hole.frame.width >= page.x + page.width - 1.0
        && hole.frame.y + hole.frame.height >= page.y + page.height - 1.0
}

fn card_bar_is_cut(browser: &Browser, cx: &mut TestAppContext, holes: &[PageHole]) -> bool {
    let card = browser.drawn(cx, "peek-card");
    let x = f64::from(f32::from(card.origin.x)) + 30.0;
    let y = f64::from(f32::from(card.origin.y)) + 12.0;
    holes.iter().any(|hole| {
        hole.frame.x <= x
            && hole.frame.y <= y
            && x < hole.frame.x + hole.frame.width
            && y < hole.frame.y + hole.frame.height
    })
}

fn wait_until_closed(browser: &Browser, cx: &mut TestAppContext, why: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while browser
        .state()
        .shown_peek(browser.window.as_str())
        .is_some()
    {
        assert!(std::time::Instant::now() < deadline, "{why}");
        std::thread::sleep(std::time::Duration::from_millis(8));
        browser.redraw(cx);
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_peek_shades_the_live_page_behind_it_instead_of_cutting_it_away(cx: &mut TestAppContext) {
    let browser = slotted(cx, true);
    let (source, peek) = open_peek(&browser, cx);
    let page = page_of(&browser, &source);
    let holes = browser.host.measured_page_holes_for(&source);
    assert!(
        holes.iter().all(|hole| !covers(hole, page)),
        "the scrim cut the whole page away, leaving the app's empty window under it: {holes:?}"
    );
    assert!(
        card_bar_is_cut(&browser, cx, &holes),
        "the Peek card draws over the shaded page: {holes:?}"
    );
    let shaded = shades(&browser, cx);
    let shade = shaded
        .iter()
        .find(|shade| shades_page(shade, page))
        .expect("the page behind the Peek is shaded where it sits");
    assert!(
        [SCRIM_LIGHT, SCRIM_DARK]
            .iter()
            .any(|scrim| (shade.opacity - scrim).abs() < 0.02),
        "the shade is as dark as the scrim: {}",
        shade.opacity
    );
    let peek_page = page_of(&browser, &peek);
    assert!(
        shaded.iter().all(|shade| !shades_page(shade, peek_page)),
        "the Peek's own page is never shaded: {shaded:?}"
    );
}

#[gpui::test]
fn closing_the_peek_lifts_the_shade_and_gives_the_page_back(cx: &mut TestAppContext) {
    let browser = slotted(cx, true);
    let (source, _) = open_peek(&browser, cx);
    assert!(!shades(&browser, cx).is_empty());
    let window = browser.window.clone();
    browser.update(cx, |view, window_ref, cx| {
        view.handle(Msg::Store(Action::ClosePeek { window }), window_ref, cx)
    });
    wait_until_closed(&browser, cx, "the Peek never finished closing");
    assert!(
        shades(&browser, cx).is_empty(),
        "the shade outlived the Peek"
    );
    assert!(browser.host.measured_page_holes_for(&source).is_empty());
}

#[gpui::test]
fn a_press_on_the_shaded_page_closes_the_peek(cx: &mut TestAppContext) {
    let browser = slotted(cx, true);
    let (source, _) = open_peek(&browser, cx);
    let page = page_of(&browser, &source);
    let card = browser.drawn(cx, "peek-card");
    let at = gpui::point(
        gpui::px(((page.x as f32) + f32::from(card.origin.x)) / 2.0),
        gpui::px(f32::from(card.origin.y) + f32::from(card.size.height) / 2.0),
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    visual.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::none());
    wait_until_closed(
        &browser,
        cx,
        "a press on the dimmed page left the Peek open",
    );
    assert_eq!(browser.active(), source);
}

#[gpui::test]
fn every_split_pane_behind_the_peek_is_shaded(cx: &mut TestAppContext) {
    let browser = slotted(cx, true);
    let first = browser.active();
    let second = browser.new_tab(cx, "https://second-pane.test/");
    browser.split_tabs(
        cx,
        vec![first.clone(), second.clone()],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    cx.run_until_parked();
    open_peek(&browser, cx);
    let shaded = shades(&browser, cx);
    for pane in [&first, &second] {
        let page = page_of(&browser, pane);
        assert!(
            shaded.iter().any(|shade| shades_page(shade, page)),
            "{pane} is left bright behind the Peek: {shaded:?}"
        );
    }
}

#[gpui::test]
fn a_platform_that_cannot_shade_keeps_the_live_page_instead_of_cutting_it_away(
    cx: &mut TestAppContext,
) {
    let browser = slotted(cx, false);
    let (source, _) = open_peek(&browser, cx);
    let page = page_of(&browser, &source);
    let holes = browser.host.measured_page_holes_for(&source);
    assert!(
        holes.iter().all(|hole| !covers(hole, page)),
        "without a shade the scrim cut the whole page away to black: {holes:?}"
    );
    assert!(
        card_bar_is_cut(&browser, cx, &holes),
        "the Peek card still draws over the live page: {holes:?}"
    );
    assert!(shades(&browser, cx).is_empty());
}

#[gpui::test]
fn pages_drawn_under_the_app_keep_the_scrim_drawn_over_them(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    open_peek(&browser, cx);
    assert!(browser.bounds(cx, "peek-scrim").is_some());
    assert!(shades(&browser, cx).is_empty());
}
