use ardia_state::TabId;
use gpui::TestAppContext;

use super::support::{
    Browser, FRAME, InWindow, SteppedClock, outlast_page_focus_wait, page_holds_focus,
};
use crate::window::browser_window::PAGE_FOCUS_RETRY;

const SETTLE_FRAMES: usize = 20;
const WAIT_FRAMES: usize = 20;
const MAX_REBUILDING_FRAMES: usize = 1;

fn opened(cx: &mut TestAppContext, count: usize) -> (Browser, Vec<TabId>) {
    let browser = Browser::open(cx);
    let tabs: Vec<TabId> = (0..count)
        .map(|i| browser.new_tab(cx, &format!("https://focus{i}.test/page")))
        .collect();
    browser.redraw(cx);
    browser.settle_rows(cx);
    outlast_page_focus_wait(cx);
    frames_as_the_platform_asks(&browser, cx, 6);
    (browser, tabs)
}

fn frames_as_the_platform_asks(browser: &Browser, cx: &mut TestAppContext, frames: usize) -> u64 {
    rebuilds_per_frame(browser, cx, frames).iter().sum()
}

fn rebuilds_per_frame(browser: &Browser, cx: &mut TestAppContext, frames: usize) -> Vec<u64> {
    (0..frames)
        .map(|_| {
            let before = crate::sidebar::tab_row::rows_built();
            crate::sidebar::motion_clock::advance(FRAME);
            cx.executor().advance_clock(FRAME);
            cx.in_window(browser.handle.into(), |_, window, cx| {
                window.simulate_next_frame(cx);
            });
            cx.run_until_parked();
            crate::sidebar::tab_row::rows_built() - before
        })
        .collect()
}

fn waits(browser: &Browser, cx: &mut TestAppContext) -> bool {
    browser.view(cx, |view| view.waits_for_page_focus())
}

#[gpui::test]
fn waiting_for_a_page_to_take_focus_does_not_redraw_the_list_each_frame(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = opened(cx, 8);
    browser.activate_tab(cx, &tabs[2]);
    assert!(
        waits(&browser, cx),
        "the page has no view yet, so focus waits for it"
    );
    let settling = frames_as_the_platform_asks(&browser, cx, SETTLE_FRAMES);
    assert!(waits(&browser, cx), "still waiting inside the second");
    let waiting = rebuilds_per_frame(&browser, cx, WAIT_FRAMES);
    let rebuilding = waiting.iter().filter(|built| **built > 0).count();
    eprintln!(
        "rows built: {settling} in the activation's first {SETTLE_FRAMES} frames, {} in the next {WAIT_FRAMES} over {rebuilding} frames",
        waiting.iter().sum::<u64>()
    );
    assert!(
        rebuilding <= MAX_REBUILDING_FRAMES,
        "{rebuilding} of {WAIT_FRAMES} frames rebuilt rows while focus waited for the page ({waiting:?}); waiting must not redraw the list each frame"
    );
}

#[gpui::test]
fn focus_lands_on_the_page_once_its_view_is_ready(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = opened(cx, 4);
    let tab = tabs[1].clone();
    browser.activate_tab(cx, &tab);
    assert!(waits(&browser, cx));
    frames_as_the_platform_asks(&browser, cx, 10);
    assert!(!page_holds_focus(&browser, cx, &tab));
    browser.host.set_native_views(
        tab.clone(),
        Some(ardia_engine::NativeViewHandle(
            std::ptr::NonNull::<u8>::dangling().as_ptr().cast(),
        )),
        None,
    );
    let retry_frames = (PAGE_FOCUS_RETRY.as_micros() / FRAME.as_micros()) as usize + 3;
    frames_as_the_platform_asks(&browser, cx, retry_frames);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "the page takes focus within one retry of its view being ready"
    );
    assert!(!waits(&browser, cx));
}

#[gpui::test]
fn a_page_that_came_back_with_a_new_view_takes_focus_on_that_view(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let (browser, tabs) = opened(cx, 4);
    let tab = tabs[1].clone();
    let view_at = |raw: usize| Some(ardia_engine::NativeViewHandle(raw as *mut std::ffi::c_void));
    let retry_frames = (PAGE_FOCUS_RETRY.as_micros() / FRAME.as_micros()) as usize + 3;
    browser
        .host
        .set_native_views(tab.clone(), view_at(0x1000), None);
    browser.activate_tab(cx, &tab);
    frames_as_the_platform_asks(&browser, cx, retry_frames);
    assert!(page_holds_focus(&browser, cx, &tab));
    browser.activate_tab(cx, &tabs[0]);
    frames_as_the_platform_asks(&browser, cx, retry_frames);
    browser
        .host
        .set_native_views(tab.clone(), view_at(0x2000), None);
    browser.activate_tab(cx, &tab);
    frames_as_the_platform_asks(&browser, cx, retry_frames);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "an unloaded page reopens in a new view, and focus has to follow it there instead of the old one"
    );
    browser
        .host
        .set_native_views(tab.clone(), view_at(0x3000), None);
    browser.redraw(cx);
    frames_as_the_platform_asks(&browser, cx, 4);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "a page shown with focus that gets a new view, as when it changes engine, keeps focus on the new view"
    );
    browser.host.set_native_views(tab.clone(), None, None);
    browser.redraw(cx);
    frames_as_the_platform_asks(&browser, cx, 4);
    browser
        .host
        .set_native_views(tab.clone(), view_at(0x4000), None);
    frames_as_the_platform_asks(&browser, cx, retry_frames);
    assert!(
        page_holds_focus(&browser, cx, &tab),
        "a page whose old view went before its new one arrived, as when it changes engine without keeping the old page on screen, takes focus on the new view"
    );
}
