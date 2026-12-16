use ardia_state::model::{Orientation, TabPin};
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use ardia_theme::layout::sidebar;
use gpui::{TestAppContext, px};

use super::support::{Browser, id_selector as selector};
use crate::sidebar::row_look;

fn top_apps(browser: &Browser, cx: &mut TestAppContext, urls: &[&str]) -> Vec<TabId> {
    let tiles: Vec<TabId> = urls.iter().map(|url| browser.new_tab(cx, url)).collect();
    for tab in &tiles {
        browser.set_pin(cx, tab, Some(TabPin::Tile { folder: None }));
    }
    browser.settle_rows(cx);
    tiles
}

fn split(browser: &Browser, cx: &mut TestAppContext, panes: &[&TabId]) -> &'static str {
    browser.split_tabs(
        cx,
        panes.iter().map(|tab| (*tab).clone()).collect(),
        Orientation::Horizontal,
    );
    browser.settle_rows(cx);
    let split = browser
        .state()
        .split_of(panes[0].as_str())
        .expect("a split")
        .id
        .clone();
    selector("tile-split", split.as_str())
}

fn focus(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) {
    browser.activate_tab(cx, tab);
    browser.settle_rows(cx);
}

#[gpui::test]
fn two_top_apps_in_a_split_draw_as_one_card_with_the_tiles_where_they_were(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    let tiles = top_apps(
        &browser,
        cx,
        &[
            "https://mail.test/",
            "https://chat-a.test/",
            "https://chat-b.test/",
        ],
    );
    let tile = |browser: &Browser, cx: &mut TestAppContext, tab: &TabId| {
        browser.drawn(cx, selector("tile", tab.as_str()))
    };
    let before: Vec<_> = tiles.iter().map(|tab| tile(&browser, cx, tab)).collect();
    let card = split(&browser, cx, &[&tiles[1], &tiles[2]]);
    let frame = browser.drawn(cx, card);
    let after: Vec<_> = tiles.iter().map(|tab| tile(&browser, cx, tab)).collect();
    assert_eq!(after, before, "joining moves no tile");
    assert_eq!(frame.left(), after[1].left());
    assert_eq!(frame.right(), after[2].right());
    assert!(after[0].right() < frame.left(), "Mail stays its own tile");
    let divider = browser.drawn(cx, "tile-split-divider");
    assert_eq!(divider.left(), after[1].right());
    assert_eq!(divider.size.width, px(sidebar::PINNED_TILE_GAP));
}

#[gpui::test]
fn the_split_card_stays_lit_whichever_pane_has_focus(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tiles = top_apps(
        &browser,
        cx,
        &[
            "https://mail.test/",
            "https://chat-a.test/",
            "https://chat-b.test/",
        ],
    );
    let card = split(&browser, cx, &[&tiles[1], &tiles[2]]);
    let frame = browser.drawn(cx, card);
    for pane in [&tiles[1], &tiles[2], &tiles[1]] {
        focus(&browser, cx, pane);
        assert_eq!(
            browser.bounds(cx, "tile-split-lit"),
            Some(frame),
            "the whole card is lit with {} focused",
            pane.as_str()
        );
    }
    focus(&browser, cx, &tiles[0]);
    assert_eq!(
        browser.bounds(cx, "tile-split-lit"),
        None,
        "the card rests once another page is shown"
    );
    assert_eq!(browser.bounds(cx, card), Some(frame), "and stays one card");
}

#[gpui::test]
fn split_top_apps_that_are_not_neighbours_stay_separate_tiles(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tiles = top_apps(
        &browser,
        cx,
        &[
            "https://chat-a.test/",
            "https://mail.test/",
            "https://chat-b.test/",
        ],
    );
    let card = split(&browser, cx, &[&tiles[0], &tiles[2]]);
    assert_eq!(browser.bounds(cx, card), None);
    assert_eq!(browser.bounds(cx, "tile-split-divider"), None);
}

#[gpui::test]
fn a_sleeping_split_with_no_closed_tiles_draws_no_divider(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.patch(cx, SettingsPatch::new().set("closedTopAppTiles", false));
    let tiles = top_apps(
        &browser,
        cx,
        &[
            "https://mail.test/",
            "https://chat-a.test/",
            "https://chat-b.test/",
        ],
    );
    split(&browser, cx, &[&tiles[1], &tiles[2]]);
    assert!(
        browser.bounds(cx, "tile-split-divider-line").is_some(),
        "a shown split draws its divider"
    );
    focus(&browser, cx, &tiles[0]);
    browser.act(
        cx,
        Action::ForgetPages {
            tabs: vec![tiles[1].clone(), tiles[2].clone()],
        },
    );
    browser.settle_rows(cx);
    let state = browser.state();
    for pane in &tiles[1..] {
        let tab = state.tab(pane.as_str()).expect("the pane");
        assert!(
            row_look::closed_top_app(&state, tab),
            "{} draws no closed tile",
            pane.as_str()
        );
    }
    assert_eq!(
        browser.bounds(cx, "tile-split-divider-line"),
        None,
        "no divider floats between closed panes"
    );
    assert!(
        browser.bounds(cx, "tile-split-divider").is_some(),
        "the gap keeps its place"
    );
}
