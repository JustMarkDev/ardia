use std::sync::Arc;

use ardia_state::windows::WindowKind;
use gpui::Focusable;
use gpui::{TestAppContext, WindowHandle};

use super::support::{Browser, OpenWindow, bar_open};
use crate::omnibox::key_loss::BarKeyLoss;
use crate::window::browser_window::BrowserWindowView;
use crate::{OpenWindowTarget, UiHost, open_browser_window};

fn held(cx: &mut TestAppContext) -> Vec<ardia_state::WindowId> {
    cx.update(|cx| cx.try_global::<BarKeyLoss>().map(BarKeyLoss::held))
        .unwrap_or_default()
}

fn field_focused(handle: WindowHandle<BrowserWindowView>, cx: &mut TestAppContext) -> bool {
    handle.with_view(cx, |view, window, cx| {
        view.panel.input.focus_handle(cx).is_focused(window)
    })
}

fn second_window(browser: &Browser, cx: &mut TestAppContext) -> WindowHandle<BrowserWindowView> {
    let id = browser
        .host
        .open_window(WindowKind::Main, Some("https://two.example/"))
        .expect("a second window");
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = cx
        .update(|cx| {
            open_browser_window(
                shared,
                OpenWindowTarget {
                    window_id: id,
                    ..OpenWindowTarget::default()
                },
                cx,
            )
        })
        .expect("opens")
        .downcast::<BrowserWindowView>()
        .expect("a browser window");
    cx.run_until_parked();
    handle
}

#[gpui::test]
fn another_app_taking_key_keeps_the_bar_and_coming_back_gives_its_field_focus(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    assert!(bar_open(&browser, cx));
    let mut visual = browser.visual(cx);
    visual.deactivate_window();
    cx.run_until_parked();
    assert!(
        bar_open(&browser, cx),
        "Raycast taking the keyboard keeps the bar"
    );
    assert_eq!(held(cx), vec![browser.window.clone()]);
    browser.update(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    assert!(bar_open(&browser, cx));
    assert!(
        field_focused(browser.handle, cx),
        "the field has the keyboard again"
    );
    assert!(held(cx).is_empty());
}

#[gpui::test]
fn coming_back_through_another_ardia_window_closes_the_held_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.keys(cx, "cmd-l");
    let mut visual = browser.visual(cx);
    visual.deactivate_window();
    cx.run_until_parked();
    assert_eq!(held(cx), vec![browser.window.clone()]);
    let other = second_window(&browser, cx);
    other.with_view(cx, |_, window, _| window.activate_window());
    cx.run_until_parked();
    assert!(
        !bar_open(&browser, cx),
        "another window taking key closes the held bar"
    );
    assert!(held(cx).is_empty());
}
