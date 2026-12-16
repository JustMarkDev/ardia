use ardia_state::{Action, PageUpdate, TabId};
use gpui::{Focusable as _, TestAppContext};

use super::support::{
    Browser, advance_frames as frames, outlast_page_focus_wait, page_holds_focus,
};

fn shown_page(cx: &mut TestAppContext) -> (Browser, TabId) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://video.test/watch");
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames(&browser, cx, 12);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the shown page starts with keyboard focus"
    );
    (browser, tab)
}

fn empty_sidebar(browser: &Browser, cx: &mut TestAppContext) -> gpui::Point<gpui::Pixels> {
    browser.drawn(cx, "sidebar-empty").center()
}

fn press(
    browser: &Browser,
    cx: &mut TestAppContext,
    at: gpui::Point<gpui::Pixels>,
    button: gpui::MouseButton,
) {
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, button, gpui::Modifiers::none());
    visual.simulate_mouse_up(at, button, gpui::Modifiers::none());
    visual.run_until_parked();
}

fn press_empty_sidebar(browser: &Browser, cx: &mut TestAppContext) {
    let at = empty_sidebar(browser, cx);
    press(browser, cx, at, gpui::MouseButton::Middle);
}

fn request_full_screen_as_chromium_admits_it(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
) -> bool {
    if !page_holds_focus(browser, cx, tab) {
        return false;
    }
    browser.update_page(
        cx,
        tab,
        PageUpdate {
            fullscreen: Some(true),
            ..PageUpdate::default()
        },
    );
    browser.redraw(cx);
    frames(browser, cx, 4);
    true
}

fn window_full(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.update(cx, |_, window, _| window.is_fullscreen())
}

#[gpui::test]
fn a_press_on_empty_sidebar_space_leaves_keyboard_focus_on_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    press_empty_sidebar(&browser, cx);
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "a press on chrome that takes no keys must not take focus from the page"
    );
}

#[gpui::test]
fn the_page_keeps_focus_while_a_press_on_empty_sidebar_space_is_held(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    let at = empty_sidebar(&browser, cx);
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_down(at, gpui::MouseButton::Middle, gpui::Modifiers::none());
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the press itself must not blur the page, even for a moment"
    );
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_up(at, gpui::MouseButton::Middle, gpui::Modifiers::none());
}

#[gpui::test]
fn the_page_keeps_focus_through_a_sidebar_menu(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    let at = empty_sidebar(&browser, cx);
    press(&browser, cx, at, gpui::MouseButton::Right);
    browser.keys(cx, "escape");
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "opening and closing a sidebar menu leaves the page its keyboard"
    );
}

#[gpui::test]
fn a_press_on_chrome_leaves_a_focused_field_alone(cx: &mut TestAppContext) {
    let (browser, _) = shown_page(cx);
    let find = browser.update(cx, |view, window, cx| {
        let handle = view.find_input.focus_handle(cx);
        window.focus(&handle, cx);
        handle
    });
    press_empty_sidebar(&browser, cx);
    let kept = browser.update(cx, |_, window, _| find.is_focused(window));
    assert!(
        kept,
        "a press on chrome that takes no keys keeps the field's caret"
    );
}

#[gpui::test]
fn page_full_screen_after_a_sidebar_press_takes_the_window(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    press_empty_sidebar(&browser, cx);
    frames(&browser, cx, 4);
    assert!(
        request_full_screen_as_chromium_admits_it(&browser, cx, &tab),
        "Chromium refuses element full screen unless the page's view has focus"
    );
    assert!(
        window_full(&browser, cx),
        "the admitted request takes the window into full screen"
    );
}

#[gpui::test]
fn focus_that_lands_on_the_window_goes_back_to_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    frames(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the window's own focus stands for the page"
    );
}

#[gpui::test]
fn escape_returns_focus_to_the_page(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    browser.update(cx, |view, window, cx| {
        window.focus(&view.focus, cx);
        view.dismiss(window, cx);
    });
    frames(&browser, cx, 4);
    assert!(page_holds_focus(&browser, cx, &tab));
}

fn bookmarks_bar_shown(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser
        .bounds(cx, "bookmarks-bar")
        .is_some_and(|bar| bar.size.height > gpui::px(0.0))
}

#[gpui::test]
fn the_bookmarks_bar_stays_in_window_full_screen_and_hides_for_a_full_screen_page(
    cx: &mut TestAppContext,
) {
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new()
            .set("addressBar", "toolbar")
            .set("bookmarksBar", "always"),
    );
    let tab = browser.new_tab(cx, "https://shown.test/");
    let profile = browser.profile();
    crate::pages::bookmarks::edits::add_url_to_bar(
        crate::UiHost::store(&*browser.host),
        &profile,
        "Alpha",
        "https://alpha.example/",
    )
    .expect("a bar bookmark");
    browser.redraw(cx);
    assert!(bookmarks_bar_shown(&browser, cx), "the bar is on");
    browser.update(cx, |_, window, _| window.toggle_fullscreen());
    browser.redraw(cx);
    frames(&browser, cx, 4);
    assert!(window_full(&browser, cx), "the window went full screen");
    assert!(
        bookmarks_bar_shown(&browser, cx),
        "macOS full screen keeps the bookmarks bar, as the old app did"
    );
    browser.act(
        cx,
        Action::UpdatePage {
            tab,
            update: PageUpdate {
                fullscreen: Some(true),
                ..PageUpdate::default()
            },
        },
    );
    browser.redraw(cx);
    frames(&browser, cx, 4);
    assert!(
        !bookmarks_bar_shown(&browser, cx),
        "a full-screen page covers the bar"
    );
}

#[gpui::test]
fn closing_a_peek_gives_its_source_page_the_keyboard_back(cx: &mut TestAppContext) {
    let (browser, tab) = shown_page(cx);
    browser.open_peek(cx, "https://peek.example", Some(tab.clone()));
    assert!(browser.bounds(cx, "peek-overlay").is_some());
    browser.update(cx, |view, window, cx| window.focus(&view.focus, cx));
    browser.keys(cx, "escape");
    browser.settle_peek(cx);
    frames(&browser, cx, 6);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the source page takes the keyboard back when its peek closes"
    );
}
