use std::time::Instant;

use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Bounds, Pixels, ScrollDelta, ScrollEvent, TestAppContext, point, px};

use super::support::{Browser, float_the_sidebar};
use super::theme_layout::wear;
use crate::content::auto_hide::{GLIDE, STRIP_HEIGHT, with_motion};
use crate::scale::points;
use crate::sidebar::scroll_edge;
use crate::window::layout::ChromeLayout;

#[derive(Clone, Copy, Debug)]
enum FieldHidden {
    Minimalism,
    Theme,
}

#[derive(Clone, Copy, Debug)]
enum Placement {
    Docked,
    Floating,
}

fn open_with_overflowing_tabs(cx: &mut TestAppContext) -> Browser {
    for window in cx.update(|cx| cx.windows()) {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }
    cx.run_until_parked();
    let browser = Browser::open(cx);
    let first = browser.active();
    let _: Vec<TabId> = (0..40)
        .map(|i| browser.new_tab(cx, &format!("https://overflow{i}.test/")))
        .collect();
    browser.activate_tab(cx, &first);
    browser
}

fn set(browser: &Browser, cx: &mut TestAppContext, patch: SettingsPatch) {
    browser.act(
        cx,
        Action::UpdateSettings {
            patch,
            from_sync: false,
        },
    );
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    browser.redraw(cx);
    browser.settle_rows(cx);
    browser.redraw(cx);
}

fn layout(browser: &Browser, cx: &mut TestAppContext) -> ChromeLayout {
    browser.view(cx, |view| view.layout.expect("a layout"))
}

fn scroll_the_list(browser: &Browser, cx: &mut TestAppContext) -> Bounds<Pixels> {
    let list = browser.drawn(cx, "sidebar-list");
    let mut visual = browser.visual(cx);
    visual.simulate_event(ScrollEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-240.))),
        ..Default::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    browser.redraw(cx);
    let profile = browser.profile();
    let handle = scroll_edge::handle(&format!("{}:{profile}", browser.window.as_str()));
    assert!(
        scroll_edge::scrolled_past_top(-points(handle.offset().y)),
        "the wheel scrolls the list"
    );
    browser.drawn(cx, "sidebar-list")
}

fn assert_arc_list_clips_below_the_header(
    cx: &mut TestAppContext,
    hidden: FieldHidden,
    placement: Placement,
    side: &str,
    appearance: &str,
) {
    let case = format!("{hidden:?} {placement:?} {side} {appearance}");
    let browser = open_with_overflowing_tabs(cx);
    let _look = match hidden {
        FieldHidden::Minimalism => {
            set(
                &browser,
                cx,
                SettingsPatch::new().set("minimalismMode", true),
            );
            None
        }
        FieldHidden::Theme => {
            set(
                &browser,
                cx,
                SettingsPatch::new().set("addressBar", "sidebar"),
            );
            Some(wear(
                serde_json::json!({"layout": {"hide": ["addressField"]}}),
            ))
        }
    };
    set(
        &browser,
        cx,
        SettingsPatch::new()
            .set("sidebarSide", side)
            .set("appearance", appearance),
    );
    settle(&browser, cx);
    if matches!(placement, Placement::Floating) {
        float_the_sidebar(&browser, cx);
        settle(&browser, cx);
    }
    let chrome = layout(&browser, cx);
    assert_eq!(
        chrome.layout,
        ardia_state::model::EffectiveLayout::ArcSidebar,
        "{case}"
    );
    assert!(!chrome.sidebar_field, "{case}: the field row is hidden");
    assert_eq!(chrome.toolbar, 0.0, "{case}: no toolbar above the page");
    let sidebar = match placement {
        Placement::Docked => browser.bounds(cx, "sidebar"),
        Placement::Floating => browser.bounds(cx, "peek-sidebar"),
    }
    .unwrap_or_else(|| panic!("{case}: the sidebar"));
    let list = scroll_the_list(&browser, cx);
    let header_bottom = points(sidebar.top()) + chrome.header;
    assert!(
        points(list.top()) >= header_bottom - 0.5,
        "{case}: the scrolled list clips at {:?}, inside the {}pt header ending at {header_bottom}",
        list.top(),
        chrome.header
    );
    if let Some([_, lights_y]) = chrome.lights {
        assert!(
            points(list.top()) > lights_y,
            "{case}: the scrolled list clips at {:?}, under the traffic lights at {lights_y}",
            list.top()
        );
    }
}

#[gpui::test]
fn a_minimal_arc_sidebar_clips_scrolled_rows_below_its_header(cx: &mut TestAppContext) {
    for (placement, side, appearance) in [
        (Placement::Docked, "left", "light"),
        (Placement::Docked, "right", "dark"),
        (Placement::Floating, "left", "dark"),
        (Placement::Floating, "right", "light"),
    ] {
        assert_arc_list_clips_below_the_header(
            cx,
            FieldHidden::Minimalism,
            placement,
            side,
            appearance,
        );
    }
}

#[gpui::test]
fn an_arc_sidebar_whose_theme_hides_the_field_clips_scrolled_rows_below_its_header(
    cx: &mut TestAppContext,
) {
    for (placement, side, appearance) in [
        (Placement::Docked, "left", "dark"),
        (Placement::Docked, "right", "light"),
        (Placement::Floating, "left", "light"),
        (Placement::Floating, "right", "dark"),
    ] {
        assert_arc_list_clips_below_the_header(cx, FieldHidden::Theme, placement, side, appearance);
    }
}

#[gpui::test]
fn a_dia_sidebar_lifts_its_scrolled_list_to_the_full_toolbar_line(cx: &mut TestAppContext) {
    for compact in [false, true] {
        let browser = open_with_overflowing_tabs(cx);
        set(
            &browser,
            cx,
            SettingsPatch::new()
                .set("hideToolbarWhileScrolling", true)
                .set("compactToolbar", compact),
        );
        settle(&browser, cx);
        let full = layout(&browser, cx);
        assert_eq!(
            full.layout,
            ardia_state::model::EffectiveLayout::Sidebar,
            "compact {compact}"
        );
        assert!(full.toolbar > STRIP_HEIGHT, "compact {compact}");
        let lift = scroll_edge::toolbar_edge_lift(full.header, full.card.y, full.toolbar);
        assert!(
            lift > 0.0,
            "compact {compact}: Dia lifts to its toolbar line"
        );
        let sidebar = browser.drawn(cx, "sidebar");
        let list = scroll_the_list(&browser, cx);
        let lifted_top = points(sidebar.top()) + full.first_row_top - lift;
        assert!(
            (points(list.top()) - lifted_top).abs() < 0.5,
            "compact {compact}: the scrolled list clips at {:?}, not at the toolbar line {lifted_top}",
            list.top()
        );

        browser.host.scroll_toolbar_down(&browser.active());
        browser.redraw(cx);
        with_motion(&browser.window, |motion| {
            motion.start = Some(Instant::now() - GLIDE);
        });
        settle(&browser, cx);
        let collapsed = layout(&browser, cx);
        assert_eq!(collapsed.toolbar, STRIP_HEIGHT, "compact {compact}");
        let still = browser.drawn(cx, "sidebar-list");
        assert!(
            (points(still.top()) - lifted_top).abs() < 0.5,
            "compact {compact}: the collapsed toolbar moved the list clip from {lifted_top} to {:?}",
            still.top()
        );
        assert!(
            points(still.top()) >= points(sidebar.top()) + collapsed.header - lift - 0.5,
            "compact {compact}: the list clip rose into the header"
        );
    }
}
