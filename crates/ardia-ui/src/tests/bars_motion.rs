use std::time::Duration;

use ardia_state::TabId;
use ardia_state::settings::SettingsPatch;
use gpui::TestAppContext;

use super::support::{Browser, InWindow, SteppedClock, active_profile};
use crate::UiHost;
use crate::media::share::{SHARE_BAR_HEIGHT, TabShare};
use crate::pages::bookmarks::edits;

const FRAME: Duration = Duration::from_millis(8);

fn page_top(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    browser.redraw(cx);
    cx.in_window(browser.handle.into(), |_, window, _| {
        let scale = window.scale_factor();
        let scene = window.rendered_scene().flatten_groups();
        let page = scene
            .attached_native_views()
            .next()
            .expect("the native page");
        page.bounds.origin.y.0 / scale
    })
}

fn tick(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    crate::sidebar::motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    page_top(browser, cx)
}

fn frames(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<f32> {
    (0..count).map(|_| tick(browser, cx)).collect()
}

fn largest_step(values: &[f32]) -> f32 {
    values
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .fold(0.0, f32::max)
}

fn heads_one_way(values: &[f32], toward: f32) -> bool {
    values
        .windows(2)
        .all(|pair| (pair[1] - pair[0]) * toward >= -0.01)
}

fn browser_with_a_page(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open_with(cx, |host| host.enable_page_slots());
    browser.host.set_native_views(
        browser.active(),
        Some(ardia_engine::NativeViewHandle(
            0x4200_0a00 as *mut std::ffi::c_void,
        )),
        None,
    );
    browser.redraw(cx);
    browser
}

fn share(browser: &Browser, shared: &TabId, capturer: &TabId) {
    browser.host.set_share_bar(
        shared,
        capturer,
        TabShare {
            id: 1,
            switchable: true,
            captured: shared.clone(),
            origin: "https://meet.example".into(),
            dismissed: Default::default(),
        },
    );
}

#[gpui::test]
fn the_share_bar_turns_back_from_where_it_is_when_sharing_resumes_mid_slide(
    cx: &mut TestAppContext,
) {
    let _clock = SteppedClock::start();
    let browser = browser_with_a_page(cx);
    let shared = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    browser.activate_tab(cx, &shared);
    let resting = page_top(&browser, cx);
    share(&browser, &shared, &capturer);
    let mut tops = vec![page_top(&browser, cx)];
    tops.extend(frames(&browser, cx, 40));
    let open = *tops.last().unwrap();
    assert!(
        (open - resting - SHARE_BAR_HEIGHT).abs() < 0.5,
        "the bar pushes the page down by its height: {resting} -> {open}"
    );
    assert!(heads_one_way(&tops, 1.0), "{tops:?}");
    browser.host.clear_share_bar(&shared);
    let mut closing = vec![open, page_top(&browser, cx)];
    closing.extend(frames(&browser, cx, 3));
    let turned_at = *closing.last().unwrap();
    assert!(
        turned_at < open - 1.0 && turned_at > resting + 1.0,
        "the bar is mid-slide when sharing resumes: {closing:?}"
    );
    share(&browser, &shared, &capturer);
    let mut reopening = vec![turned_at, page_top(&browser, cx)];
    reopening.extend(frames(&browser, cx, 40));
    assert!(
        heads_one_way(&reopening, 1.0),
        "the page turns back down from where it was instead of jumping up first: {reopening:?}"
    );
    assert!(
        largest_step(&reopening) < SHARE_BAR_HEIGHT * 0.35,
        "no frame jumps: {reopening:?}"
    );
    assert!(
        (reopening.last().unwrap() - open).abs() < 0.5,
        "the last frame is the resting layout: {reopening:?}"
    );
}

#[gpui::test]
fn the_share_bar_jumps_under_reduce_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = browser_with_a_page(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let shared = browser.active();
    let capturer = browser.new_tab(cx, "https://meet.example/room");
    browser.activate_tab(cx, &shared);
    let resting = page_top(&browser, cx);
    share(&browser, &shared, &capturer);
    let shown = page_top(&browser, cx);
    assert!(
        (shown - resting - SHARE_BAR_HEIGHT).abs() < 0.5,
        "{resting} -> {shown}"
    );
    browser.host.clear_share_bar(&shared);
    let hidden = page_top(&browser, cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!((hidden - resting).abs() < 0.5, "{hidden} vs {resting}");
}

fn seed_folder(browser: &Browser) {
    let profile = active_profile(browser);
    let store = browser.host.store();
    let folder = edits::add_folder_to_bar(store, &profile, "Work").unwrap();
    edits::add_url(
        store,
        &profile,
        &folder,
        None,
        "Inside",
        "https://inside.example/",
    )
    .unwrap();
}

fn menu_top(browser: &Browser, cx: &mut TestAppContext) -> Option<f32> {
    browser
        .bounds(cx, "bookmark-folder-menu:0")
        .map(|bounds| f32::from(bounds.origin.y))
}

fn menu_frame(browser: &Browser, cx: &mut TestAppContext) -> Option<f32> {
    crate::sidebar::motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    browser.redraw(cx);
    menu_top(browser, cx)
}

fn toggle_folder(browser: &Browser, cx: &mut TestAppContext) {
    let folder = browser
        .host
        .store()
        .snapshot()
        .bookmarks_of(&active_profile(browser))
        .map(|tree| tree.children(tree.bar().as_str()).to_vec())
        .and_then(|children| children.first().cloned())
        .expect("the folder");
    cx.update(|cx| {
        crate::bookmarks_bar::ui_for(&browser.window, cx).update(cx, |ui, cx| {
            let anchor = ui
                .rect("menu-anchor")
                .unwrap_or(crate::bookmarks_bar::fit::Rect {
                    x: 120.0,
                    y: 80.0,
                    w: 60.0,
                    h: 24.0,
                });
            ui.toggle_panel(crate::bookmarks_bar::Panel {
                key: crate::bookmarks_bar::panel_key(&folder, 0),
                parent: folder,
                from: 0,
                anchor,
                level: 0,
            });
            cx.notify();
        })
    });
    browser.redraw(cx);
}

#[gpui::test]
fn a_folder_menu_reopened_while_it_closes_turns_back_from_where_it_is(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    seed_folder(&browser);
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", "always"));
    browser.redraw(cx);
    toggle_folder(&browser, cx);
    let mut opening = vec![menu_top(&browser, cx).expect("the menu opens")];
    opening.extend((0..30).filter_map(|_| menu_frame(&browser, cx)));
    let open = *opening.last().unwrap();
    toggle_folder(&browser, cx);
    let mut closing = vec![open];
    closing.extend((0..3).filter_map(|_| menu_frame(&browser, cx)));
    let turned_at = *closing.last().unwrap();
    assert!(turned_at < open - 0.1, "it is mid-close: {closing:?}");
    toggle_folder(&browser, cx);
    let mut reopening = vec![turned_at];
    reopening.extend(menu_top(&browser, cx));
    reopening.extend((0..30).filter_map(|_| menu_frame(&browser, cx)));
    let start = opening[0];
    assert!(
        heads_one_way(&reopening, open - start),
        "the menu turns back toward open from where it was instead of starting over: {reopening:?}"
    );
    assert!(
        (reopening.last().unwrap() - open).abs() < 0.01,
        "{reopening:?}"
    );
}

fn set_bar(browser: &Browser, cx: &mut TestAppContext, mode: &str) {
    browser.patch(cx, SettingsPatch::new().set("bookmarksBar", mode));
}

fn toolbar(browser: &Browser, cx: &mut TestAppContext) -> f32 {
    browser.redraw(cx);
    browser.view(cx, |view| view.layout.expect("a laid out window").toolbar)
}

fn toolbar_frames(browser: &Browser, cx: &mut TestAppContext, count: usize) -> Vec<f32> {
    (0..count)
        .map(|_| {
            crate::sidebar::motion_clock::advance(FRAME);
            cx.executor().advance_clock(FRAME);
            toolbar(browser, cx)
        })
        .collect()
}

fn new_tab_page(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    let tab = browser
        .host
        .store()
        .dispatch(ardia_state::Action::NewTab {
            window: browser.window.clone(),
            tab: ardia_state::NewTab::default(),
        })
        .expect("a new tab")
        .tab
        .expect("a tab id");
    browser.redraw(cx);
    tab
}

fn navigate(browser: &Browser, cx: &mut TestAppContext, tab: &TabId, url: &str) {
    browser.act(
        cx,
        ardia_state::Action::Navigate {
            tab: tab.clone(),
            input: url.into(),
        },
    );
}

#[gpui::test]
fn leaving_the_new_tab_page_eases_the_bookmarks_bar_away(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    seed_folder(&browser);
    set_bar(&browser, cx, "newTab");
    let without = toolbar(&browser, cx);
    let fresh = new_tab_page(&browser, cx);
    let with = toolbar(&browser, cx);
    assert!(
        (with - without - crate::bookmarks_bar::fit::HEIGHT).abs() < 0.5,
        "switching to a new tab page shows the bar with the page at once: {without} -> {with}"
    );
    navigate(&browser, cx, &fresh, "https://example.org/");
    let mut leaving = vec![with, toolbar(&browser, cx)];
    leaving.extend(toolbar_frames(&browser, cx, 40));
    assert!(heads_one_way(&leaving, -1.0), "{leaving:?}");
    assert!(
        largest_step(&leaving) < crate::bookmarks_bar::fit::HEIGHT * 0.35,
        "the page eases up instead of jumping the bar's height in one frame: {leaving:?}"
    );
    assert!(
        (leaving.last().unwrap() - without).abs() < 0.01,
        "the last frame is the resting layout: {leaving:?}"
    );
}

#[gpui::test]
fn a_bookmarks_bar_sent_back_mid_slide_turns_from_where_it_is(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    seed_folder(&browser);
    set_bar(&browser, cx, "newTab");
    let without = toolbar(&browser, cx);
    let fresh = new_tab_page(&browser, cx);
    let with = toolbar(&browser, cx);
    navigate(&browser, cx, &fresh, "https://example.org/");
    let mut leaving = vec![with, toolbar(&browser, cx)];
    leaving.extend(toolbar_frames(&browser, cx, 3));
    let turned_at = *leaving.last().unwrap();
    assert!(
        turned_at < with - 1.0 && turned_at > without + 1.0,
        "{leaving:?}"
    );
    browser.act(
        cx,
        ardia_state::Action::UpdatePage {
            tab: fresh.clone(),
            update: ardia_state::PageUpdate {
                url: Some(String::new()),
                ..Default::default()
            },
        },
    );
    let mut back = vec![turned_at, toolbar(&browser, cx)];
    back.extend(toolbar_frames(&browser, cx, 40));
    assert!(heads_one_way(&back, 1.0), "{back:?}");
    assert!(
        largest_step(&back) < crate::bookmarks_bar::fit::HEIGHT * 0.35,
        "{back:?}"
    );
    assert!((back.last().unwrap() - with).abs() < 0.01, "{back:?}");
}

#[gpui::test]
fn the_bookmarks_bar_jumps_under_reduce_motion(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    seed_folder(&browser);
    set_bar(&browser, cx, "newTab");
    cx.update(|cx| cx.set_reduce_motion(true));
    let without = toolbar(&browser, cx);
    let fresh = new_tab_page(&browser, cx);
    let with = toolbar(&browser, cx);
    navigate(&browser, cx, &fresh, "https://example.org/");
    let after = toolbar(&browser, cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    assert!(
        (with - without - crate::bookmarks_bar::fit::HEIGHT).abs() < 0.5
            && (after - without).abs() < 0.01,
        "{without} {with} {after}"
    );
}
