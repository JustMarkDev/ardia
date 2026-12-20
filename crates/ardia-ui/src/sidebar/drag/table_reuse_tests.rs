use ardia_state::actions::PageUpdate;
use ardia_state::windows::WindowKind;
use ardia_state::{Action, NewTab, TabId};
use gpui::{TestAppContext, WindowHandle};

use super::{drop_context_builds, drop_table_builds};
use crate::UiHost;
use crate::tests::support::Browser;
use crate::window::browser_window::BrowserWindowView;
use crate::{OpenWindowTarget, open_browser_window};

const TABS: usize = 500;

fn open_second(browser: &Browser, cx: &mut TestAppContext) -> WindowHandle<BrowserWindowView> {
    let window = browser
        .host
        .open_window(WindowKind::Main, Some("https://second.example/"))
        .expect("a second window");
    let handle = cx
        .update(|cx| {
            open_browser_window(
                browser.host.clone(),
                OpenWindowTarget {
                    window_id: window,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("the second window opens")
        .downcast::<BrowserWindowView>()
        .expect("a browser window");
    cx.run_until_parked();
    handle
}

fn redraw_both(
    browser: &Browser,
    second: WindowHandle<BrowserWindowView>,
    cx: &mut TestAppContext,
) {
    browser.redraw(cx);
    second
        .update(cx, |_, window, cx| {
            window.refresh();
            cx.notify();
        })
        .expect("the second window is open");
    cx.run_until_parked();
}

fn tick(browser: &Browser, tab: &TabId, at: usize) {
    let _ = browser.host.store().dispatch(Action::UpdatePage {
        tab: tab.clone(),
        update: PageUpdate {
            title: Some(format!("Tick {at}")),
            favicon: Some(Some(format!("https://row{at}.example.org/favicon.ico"))),
            loading: Some(at.is_multiple_of(2)),
            progress: Some((at % 10) as f32 / 10.0),
            ..PageUpdate::default()
        },
    });
}

fn open_with_tabs(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open(cx);
    for i in 1..TABS {
        browser.host.dispatch(Action::NewTab {
            window: browser.window.clone(),
            tab: NewTab {
                url: Some(format!("https://row{i}.example.org/")),
                background: true,
                ..Default::default()
            },
        });
    }
    cx.run_until_parked();
    browser
}

#[gpui::test]
fn page_ticks_and_tab_switches_in_two_windows_reuse_the_drop_tables(cx: &mut TestAppContext) {
    let browser = open_with_tabs(cx);
    let second = open_second(&browser, cx);
    redraw_both(&browser, second, cx);
    let tabs = browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default();
    assert_eq!(tabs.len(), TABS);
    let tables = drop_table_builds();
    let contexts = drop_context_builds();
    for (at, tab) in tabs.iter().take(12).enumerate() {
        tick(&browser, tab, at);
        cx.run_until_parked();
        redraw_both(&browser, second, cx);
    }
    browser.activate_tab(cx, &tabs[TABS / 2]);
    redraw_both(&browser, second, cx);
    browser.activate_tab(cx, &tabs[1]);
    redraw_both(&browser, second, cx);
    assert!(
        drop_context_builds() > contexts,
        "the sidebars drew drop contexts during the ticks"
    );
    assert_eq!(
        drop_table_builds() - tables,
        0,
        "title, favicon, progress and active-tab updates rebuilt the drop tables"
    );
    let before_open = drop_table_builds();
    browser.new_tab(cx, "https://structural.example/");
    redraw_both(&browser, second, cx);
    assert!(
        drop_table_builds() > before_open,
        "a new tab is a structural change and must rebuild the drop tables"
    );
}

#[gpui::test]
#[ignore = "@mantrakp04 until 2027-03-31: opt-in 500-tab page tick timing, cargo test --release -p ardia-ui table_reuse_tests -- --ignored --nocapture, #12439"]
fn page_tick_timing_with_two_windows(cx: &mut TestAppContext) {
    let browser = open_with_tabs(cx);
    let second = open_second(&browser, cx);
    redraw_both(&browser, second, cx);
    let tabs = browser
        .state()
        .window(browser.window.as_str())
        .map(|w| w.tab_ids.clone())
        .unwrap_or_default();
    let tables = drop_table_builds();
    let mut samples = Vec::new();
    for at in 0..60 {
        let started = std::time::Instant::now();
        tick(&browser, &tabs[at % 8], at);
        cx.run_until_parked();
        redraw_both(&browser, second, cx);
        samples.push(started.elapsed());
    }
    samples.sort();
    println!(
        "PERF\tpage-tick-two-windows\t{TABS}\t{:.1}\ttable-builds\t{}",
        samples[samples.len() / 2].as_secs_f64() * 1e6,
        drop_table_builds() - tables
    );
}
