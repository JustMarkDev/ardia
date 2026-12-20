use std::sync::Arc;

use ardia_state::actions::PageUpdate;
use ardia_state::{Action, TabId};
use gpui::TestAppContext;

use super::field_load::{self, FieldLoad};
use crate::UiHost as _;
use crate::tests::support::{Browser, setting};

const TICKS: usize = 12;

fn loading_page(cx: &mut TestAppContext, settings: &[(&str, &str)]) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    for (key, value) in settings {
        setting(&browser, cx, key, *value);
    }
    let tab = browser.new_tab(cx, "https://slow.test/page");
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            loading: Some(true),
            progress: Some(0.1),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
    (browser, tab)
}

fn tick(cx: &mut TestAppContext, browser: &Browser, tab: &TabId, progress: f32) {
    let _ = browser.host.store().dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            progress: Some(progress),
            ..PageUpdate::default()
        },
    });
    cx.run_until_parked();
}

fn sidebar_renders(cx: &mut TestAppContext, browser: &Browser) -> (u64, u64) {
    browser.update(cx, |view, _, cx| view.pane_render_counts(cx)[0])
}

#[gpui::test]
fn sidebar_address_progress_ticks_keep_the_sidebar_and_move_only_the_field_fill(
    cx: &mut TestAppContext,
) {
    let (browser, tab) = loading_page(cx, &[("addressBar", "sidebar")]);
    let window = browser.view(cx, |view| {
        assert!(view.sidebar_field, "the address field sits in the sidebar");
        view.gpui_window
    });
    let drawn = browser.view(cx, |view| view.sidebar_drawn().expect("a drawn sidebar"));
    let renders = sidebar_renders(cx, &browser);
    let rows = crate::sidebar::tab_row::rows_built();
    let sections = crate::sidebar::model::sections_built();
    let copies = crate::window::panes::chrome_copies();
    for i in 1..=TICKS {
        let progress = 0.1 + i as f32 * 0.05;
        tick(cx, &browser, &tab, progress);
        browser.view(cx, |view| {
            assert!(
                view.sidebar_drawn()
                    .is_some_and(|now| Arc::ptr_eq(&drawn, &now)),
                "tick {i}: a progress tick keeps the drawn sidebar"
            );
        });
        assert_eq!(
            field_load::drawn(window),
            Some(FieldLoad {
                tab: tab.clone(),
                loading: true,
                progress,
            }),
            "tick {i}: the field fill draws the newest progress"
        );
    }
    assert_eq!(
        sidebar_renders(cx, &browser),
        renders,
        "progress ticks never render the sidebar pane"
    );
    assert_eq!(crate::sidebar::tab_row::rows_built(), rows);
    assert_eq!(crate::sidebar::model::sections_built(), sections);
    assert_eq!(
        crate::window::panes::chrome_copies(),
        copies,
        "panes drawn for this window read its chrome without copying it"
    );
    browser.update_page(
        cx,
        &tab,
        PageUpdate {
            title: Some("Loaded".into()),
            loading: Some(false),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
    browser.view(cx, |view| {
        assert!(
            view.sidebar_drawn()
                .is_some_and(|now| !Arc::ptr_eq(&drawn, &now)),
            "a real page change still redraws the sidebar"
        );
    });
    assert_eq!(
        field_load::drawn(window).map(|shown| shown.loading),
        Some(false),
        "the fill hears the load finish"
    );
}

#[gpui::test]
fn toolbar_address_progress_ticks_still_leave_the_sidebar_alone(cx: &mut TestAppContext) {
    let (browser, tab) = loading_page(cx, &[("addressBar", "toolbar")]);
    let drawn = browser.view(cx, |view| view.sidebar_drawn().expect("a drawn sidebar"));
    let renders = sidebar_renders(cx, &browser);
    for i in 1..=TICKS {
        tick(cx, &browser, &tab, 0.1 + i as f32 * 0.05);
    }
    browser.view(cx, |view| {
        assert!(
            view.sidebar_drawn()
                .is_some_and(|now| Arc::ptr_eq(&drawn, &now))
        );
    });
    assert_eq!(sidebar_renders(cx, &browser), renders);
}
