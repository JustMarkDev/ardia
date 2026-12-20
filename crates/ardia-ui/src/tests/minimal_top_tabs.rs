use ardia_state::model::EffectiveLayout;
use ardia_state::settings::SettingsPatch;
use gpui::TestAppContext;

use super::motion_check::with_view;
use super::support::{Browser, SteppedClock, active_profile};
use crate::UiHost;
use crate::pages::bookmarks::edits;
use crate::window::layout::ChromeLayout;
use crate::window::page_overlays::loading_glow_room;

fn laid_out(browser: &Browser, cx: &mut TestAppContext) -> ChromeLayout {
    browser.redraw(cx);
    with_view(browser, cx, |view, _, _| view.snap_dock(view.dock.target()));
    browser.redraw(cx);
    browser
        .view(cx, |view| view.chrome_layout())
        .expect("a laid out window")
}

fn minimalism(browser: &Browser, cx: &mut TestAppContext, on: bool) -> ChromeLayout {
    browser.patch(cx, SettingsPatch::new().set("minimalismMode", on));
    laid_out(browser, cx)
}

fn top_tabs_toggle_the_toolbar_with_minimalism(cx: &mut TestAppContext, auto_hide: bool) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("tabLayout", "top")
            .set("autoHideTabs", auto_hide),
    );
    let framed = laid_out(&browser, cx);
    assert_eq!(framed.layout, EffectiveLayout::TopStrip);
    assert!(framed.toolbar > 0.0 && !framed.toolbarless());
    assert!(browser.bounds(cx, "toolbar").is_some());
    assert_eq!(framed.strip.is_some(), !auto_hide);

    let minimal = minimalism(&browser, cx, true);
    assert_eq!(minimal.layout, EffectiveLayout::TopStrip);
    assert!(minimal.toolbarless(), "minimalism keeps the toolbar row");
    assert_eq!(minimal.toolbar, 0.0);
    assert_eq!(minimal.toolbar_row, 0.0);
    assert_eq!(minimal.page(), minimal.card);
    assert_eq!(minimal.strip.is_some(), !auto_hide);
    assert!(
        browser.bounds(cx, "toolbar").is_none(),
        "minimalism still draws the toolbar over the page"
    );
    let card = browser.drawn(cx, "content-card");
    assert_eq!(f32::from(card.top()), minimal.card.y);
    assert!(
        loading_glow_room(&minimal, false),
        "with no address field the page needs its loading glow"
    );

    let restored = minimalism(&browser, cx, false);
    assert_eq!(restored.toolbar, framed.toolbar);
    assert!(browser.bounds(cx, "toolbar").is_some());
}

#[gpui::test]
fn minimalism_hides_the_toolbar_under_docked_top_tabs(cx: &mut TestAppContext) {
    top_tabs_toggle_the_toolbar_with_minimalism(cx, false);
}

#[gpui::test]
fn minimalism_hides_the_toolbar_under_auto_hidden_top_tabs(cx: &mut TestAppContext) {
    top_tabs_toggle_the_toolbar_with_minimalism(cx, true);
}

#[gpui::test]
fn minimal_top_tabs_hang_the_bookmarks_bar_from_the_card_top(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    edits::add_url_to_bar(
        browser.host.store(),
        &active_profile(&browser),
        "Alpha",
        "https://alpha.example/",
    )
    .unwrap();
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("tabLayout", "top")
            .set("bookmarksBar", "always")
            .set("minimalismMode", true),
    );
    let layout = laid_out(&browser, cx);
    assert!(layout.toolbarless());
    assert_eq!(layout.toolbar_row, 0.0);
    assert!(browser.bounds(cx, "toolbar").is_none());
    let bar = browser.drawn(cx, "bookmarks-bar");
    let card = browser.drawn(cx, "content-card");
    assert_eq!(bar.top(), card.top());
    assert!((layout.toolbar - crate::bookmarks_bar::fit::HEIGHT).abs() < 0.5);
    assert!(
        loading_glow_room(&layout, false),
        "the bookmarks bar carries no address field, so the page keeps its loading glow"
    );
}

#[gpui::test]
fn minimal_top_tabs_open_the_command_bar_floating(cx: &mut TestAppContext) {
    use crate::omnibox::Variant;
    use crate::omnibox::hero::panel_variant;
    use ardia_state::windows::CommandBarPlacementState;
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        SettingsPatch::new()
            .set("tabLayout", "top")
            .set("minimalismMode", true),
    );
    let state = browser.state();
    let window = browser.window.as_str();
    assert_eq!(
        panel_variant(&state, window, false, &CommandBarPlacementState::Field),
        Variant::Floating
    );
    browser.patch(cx, SettingsPatch::new().set("minimalismMode", false));
    assert_eq!(
        panel_variant(
            &browser.state(),
            window,
            false,
            &CommandBarPlacementState::Field
        ),
        Variant::Panel
    );
}

#[test]
fn bars_in_minimalism_s_freed_row_give_lower_split_panes_no_toolbar_row() {
    use crate::content::toolbar::has_lower_row;
    use crate::window::layout::{AddressChrome, LayoutInput, chrome_layout};
    for layout in [EffectiveLayout::TopStrip, EffectiveLayout::Sidebar] {
        for (address, lower_row) in [(AddressChrome::Field, true), (AddressChrome::Bare, false)] {
            let mut laid = chrome_layout(LayoutInput {
                address,
                dock: 1.0,
                ..LayoutInput::for_tests(layout)
            });
            laid.toolbar += crate::bookmarks_bar::fit::HEIGHT;
            assert_eq!(
                has_lower_row(&laid, 200.0),
                lower_row,
                "{layout:?} {address:?}"
            );
            assert!(!has_lower_row(&laid, 0.0), "{layout:?} {address:?}");
        }
    }
}
