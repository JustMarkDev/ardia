use ardia_state::actions::{NewTab, PageUpdate};
use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, TabId};
use gpui::{Modifiers, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, tab_selector as selector};
use crate::UiHost;
use crate::msg::{MenuTarget, Msg};

fn field(counts: &serde_json::Map<String, serde_json::Value>, name: &str) -> u64 {
    counts
        .get(name)
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
}

fn classic_strip(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::SetTabLayout {
            window: Some(browser.window.clone()),
            layout: TabLayout::Top,
        },
    );
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("tabStripMode", "classic"),
            from_sync: false,
        },
    );
    let first = browser.active();
    with_favicon(&browser, cx, &first, "https://first.example/favicon.ico");
    browser.redraw(cx);
    browser
}

fn with_favicon(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, favicon: &str) {
    browser.act(
        cx,
        Action::UpdatePage {
            tab: tab.clone(),
            update: PageUpdate {
                favicon: Some(Some(favicon.to_owned())),
                ..PageUpdate::default()
            },
        },
    );
}

fn background_tab(browser: &Browser, cx: &mut TestAppContext, i: usize) -> TabId {
    let tab = browser
        .host
        .store()
        .dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some(format!("https://site{i}.example/page")),
                background: true,
                ..NewTab::default()
            },
        })
        .expect("a tab")
        .tab
        .expect("a tab id");
    let favicon = if i < 2 {
        "https://same.example/favicon.ico".to_owned()
    } else {
        format!("https://site{i}.example/favicon.ico")
    };
    with_favicon(browser, cx, &tab, &favicon);
    tab
}

#[gpui::test]
fn a_growing_classic_strip_counts_its_layouts_and_its_most_tabs(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("strip-telemetry-layouts");
    let browser = classic_strip(cx);
    let mut tabs = vec![browser.active()];
    for i in 0..60 {
        tabs.push(background_tab(&browser, cx, i));
        if i % 3 == 0 {
            browser.redraw(cx);
        }
    }
    browser.redraw(cx);
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert!(
        field(&counts, "tab_strip_readable_layouts") >= 1,
        "{counts:?}"
    );
    assert!(
        field(&counts, "tab_strip_compact_layouts") >= 1,
        "{counts:?}"
    );
    assert_eq!(
        field(&counts, "tab_strip_most_tabs"),
        tabs.len() as u64,
        "{counts:?}"
    );
    assert_eq!(
        field(&counts, "tab_strip_most_titled_tabs"),
        2,
        "only the two tabs sharing a favicon keep titles in the compact strip: {counts:?}"
    );
    browser.redraw(cx);
    browser.redraw(cx);
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "tab_strip_compact_layouts"), 0, "{counts:?}");
    assert_eq!(
        field(&counts, "tab_strip_readable_layouts"),
        0,
        "{counts:?}"
    );
    assert_eq!(field(&counts, "tab_strip_most_tabs"), 0, "{counts:?}");
}

#[gpui::test]
fn a_strip_pick_after_a_wheel_scroll_counts_as_a_pick_after_scroll(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("strip-telemetry-scroll");
    let browser = classic_strip(cx);
    let mut tabs = vec![browser.active()];
    for i in 0..60 {
        tabs.push(background_tab(&browser, cx, i));
    }
    browser.redraw(cx);
    let shown = |browser: &Browser, cx: &mut TestAppContext| {
        let strip = browser.bounds(cx, "tab-strip").expect("the strip");
        let (from, to) = (strip.left() + px(120.), strip.right() - px(240.));
        tabs.iter()
            .filter(|t| **t != browser.active())
            .find_map(|t| {
                browser
                    .bounds(cx, selector("strip-tab", t))
                    .filter(|b| b.center().x > from && b.center().x < to)
                    .map(|b| (t.clone(), b))
            })
            .expect("a chip in view")
    };
    let (first, chip) = shown(&browser, cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(chip.center(), Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), first, "the press picked the tab");
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "tab_strip_picks"), 1, "{counts:?}");
    assert_eq!(
        field(&counts, "tab_strip_picks_after_scroll"),
        0,
        "{counts:?}"
    );
    assert_eq!(field(&counts, "tab_strip_scrolls"), 0, "{counts:?}");
    browser.redraw(cx);
    let (_, chip) = shown(&browser, cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(gpui::ScrollEvent {
        position: chip.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(-80.), px(0.))),
        ..gpui::ScrollEvent::default()
    });
    visual.run_until_parked();
    browser.redraw(cx);
    let (second, chip) = shown(&browser, cx);
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_click(chip.center(), Modifiers::none());
    visual.run_until_parked();
    assert_eq!(browser.active(), second);
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "tab_strip_scrolls"), 1, "{counts:?}");
    assert_eq!(field(&counts, "tab_strip_scroll_stalls"), 0, "{counts:?}");
    assert_eq!(field(&counts, "tab_strip_picks"), 1, "{counts:?}");
    assert_eq!(
        field(&counts, "tab_strip_picks_after_scroll"),
        1,
        "{counts:?}"
    );
}

#[gpui::test]
fn only_an_open_tab_picked_from_the_strip_overflow_menu_counts(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("strip-telemetry-menu");
    let browser = Browser::open(cx);
    let first = browser.active();
    browser.new_tab(cx, "https://example.org/second");
    let open = |browser: &Browser, cx: &mut TestAppContext, target: MenuTarget| {
        browser
            .host
            .set_menu_pick(Some(Some(format!("open:{}", first.as_str()))));
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(
                    Msg::Menu(Some((target, point(px(60.), px(80.))))),
                    window,
                    cx,
                )
            })
            .expect("open");
        browser.redraw(cx);
        cx.run_until_parked();
    };
    open(&browser, cx, MenuTarget::SidebarOverflow);
    assert_eq!(browser.active(), first, "the sidebar menu picked the tab");
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "tab_strip_menu_picks"), 0, "{counts:?}");
    let second = browser.new_tab(cx, "https://example.net/third");
    assert_eq!(browser.active(), second);
    open(&browser, cx, MenuTarget::StripOverflow);
    assert_eq!(browser.active(), first, "the strip menu picked the tab");
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "tab_strip_menu_picks"), 1, "{counts:?}");
}

#[gpui::test]
fn sidebar_rows_that_fade_in_are_counted_and_closed_rows_start_no_motion(cx: &mut TestAppContext) {
    let sharing = crate::tests::sharing::on("strip-telemetry-sidebar");
    let browser = Browser::open(cx);
    browser.redraw(cx);
    let _ = ardia_telemetry::counts::take(sharing.on.as_ref());
    let tab = browser.new_tab(cx, "https://example.org/opened");
    browser.redraw(cx);
    browser.redraw(cx);
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "sidebar_tab_open_motions"), 1, "{counts:?}");
    browser.act(
        cx,
        Action::CloseTabs {
            tabs: vec![tab],
            last_closes_window: false,
        },
    );
    browser.redraw(cx);
    browser.redraw(cx);
    let counts = ardia_telemetry::counts::take(sharing.on.as_ref());
    assert_eq!(field(&counts, "sidebar_tab_close_motions"), 0, "{counts:?}");
}
