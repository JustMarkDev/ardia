use ardia_engine::PageFrame;
use ardia_state::{Action, TabId};
use gpui::{NativeViewId, TestAppContext};

use super::support::{Browser, InWindow, handle_of};
use crate::host::UiHost;
use crate::window::switch_hold::{LOST_DRAW_TIMEOUT, SWITCH_ACTIVATE_AFTER, SWITCH_HOLD_MAX};

fn cold(mark: u64) -> Option<PageFrame> {
    Some(PageFrame {
        mark,
        widget_hidden: true,
    })
}

fn drawn(mark: u64) -> Option<PageFrame> {
    Some(PageFrame {
        mark,
        widget_hidden: false,
    })
}

fn view_id(browser: &Browser, cx: &mut TestAppContext, tab: &TabId) -> NativeViewId {
    browser
        .update(cx, |view, window, cx| {
            let me = window.window_handle().window_id();
            view.natives.view_of(tab, me, cx).map(|view| view.id())
        })
        .expect("the tab's page is attached")
}

fn painted(browser: &Browser, cx: &mut TestAppContext) -> Vec<(NativeViewId, f32)> {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window
            .rendered_scene()
            .attached_native_views()
            .map(|view| (view.id, view.opacity))
            .collect()
    })
}

fn two_pages(cx: &mut TestAppContext) -> (Browser, TabId, TabId) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("slidingTabHighlight", true),
    );
    let first = browser.new_tab(cx, "https://first.example/a");
    let second = browser.new_tab(cx, "https://second.example/b");
    browser
        .host
        .set_native_views(first.clone(), Some(handle_of(0x4100_0100)), None);
    browser
        .host
        .set_native_views(second.clone(), Some(handle_of(0x4100_0200)), None);
    browser.activate_tab(cx, &second);
    browser.redraw(cx);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    (browser, first, second)
}

#[gpui::test]
fn a_surface_switch_keeps_the_old_page_under_the_new_one_until_its_frame(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let old = view_id(&browser, cx, &first);
    let new = view_id(&browser, cx, &second);
    let window = browser.handle.into();
    let middle = browser.drawn(cx, "page").center();
    cx.set_native_view_placements_shown(window, false);
    browser.activate_tab(cx, &second);
    assert_eq!(painted(&browser, cx), [(old, 1.0), (new, 1.0)]);
    assert_eq!(cx.hit_test_native_view(window, middle), None);
    cx.set_native_view_placements_shown(window, true);
    assert_eq!(painted(&browser, cx), [(new, 1.0)]);
    assert_eq!(cx.hit_test_native_view(window, middle), Some(new));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_surface_switch_can_reverse_or_time_out_without_leaving_input_blocked(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let old = view_id(&browser, cx, &first);
    let new = view_id(&browser, cx, &second);
    let window = browser.handle.into();
    let middle = browser.drawn(cx, "page").center();
    cx.set_native_view_placements_shown(window, false);
    browser.activate_tab(cx, &second);
    assert_eq!(painted(&browser, cx), [(old, 1.0), (new, 1.0)]);
    browser.activate_tab(cx, &first);
    assert_eq!(painted(&browser, cx), [(old, 1.0)]);
    assert_eq!(cx.hit_test_native_view(window, middle), Some(old));
    browser.activate_tab(cx, &second);
    crate::sidebar::motion_clock::advance(SWITCH_HOLD_MAX);
    assert_eq!(painted(&browser, cx), [(new, 1.0)]);
    assert_eq!(cx.hit_test_native_view(window, middle), Some(new));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn switching_to_a_cold_page_keeps_the_outgoing_page_up_until_the_new_one_draws(
    cx: &mut TestAppContext,
) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    browser.host.set_page_frame(second.clone(), cold(11));

    browser.activate_tab(cx, &second);
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)],
        "the outgoing page stays up over the new one until the new one draws"
    );

    let page = browser.drawn(cx, "page");
    let middle = page.center();
    assert_eq!(
        cx.hit_test_native_view(browser.handle.into(), middle),
        None,
        "a click on the held page reaches neither the tab you left nor the hidden new one"
    );

    browser.host.set_page_frame(second.clone(), drawn(11));
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)],
        "an unhidden page that hasn't drawn a new frame is still held"
    );

    browser.host.set_page_frame(second.clone(), drawn(12));
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 1.0)],
        "the new page's first frame swaps it in, in the same frame"
    );
    assert_eq!(
        cx.hit_test_native_view(browser.handle.into(), middle),
        Some(second_view),
        "once swapped in, the new page takes clicks"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_page_that_never_draws_is_shown_once_the_hold_runs_out(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    browser.host.set_page_frame(second.clone(), cold(21));
    browser.activate_tab(cx, &second);
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)]
    );
    crate::sidebar::motion_clock::advance(SWITCH_HOLD_MAX);
    assert_eq!(painted(&browser, cx), [(second_view, 1.0)]);
    crate::sidebar::motion_clock::run_freely();
}

fn elapse_without_frame(cx: &mut TestAppContext, by: std::time::Duration) {
    crate::sidebar::motion_clock::advance(by);
    cx.executor().advance_clock(by);
    cx.run_until_parked();
}

#[gpui::test]
fn a_stalled_switch_releases_the_engine_and_restores_input_without_display_ticks(
    cx: &mut TestAppContext,
) {
    let (browser, _, second) = two_pages(cx);
    let target = view_id(&browser, cx, &second);
    let window = browser.handle.into();
    let mut visual = gpui::VisualTestContext::from_window(window, cx);
    let old_title = visual.window_title();
    let middle = browser.drawn(cx, "page").center();
    let _ = browser.host.take_finished_tab_switches();
    browser.host.set_page_frame(second.clone(), cold(21));
    browser.activate_tab(cx, &second);
    assert_eq!(cx.hit_test_native_view(window, middle), None);
    assert_eq!(visual.window_title(), old_title);

    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER);
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), second)]
    );
    assert_eq!(visual.window_title(), old_title);
    elapse_without_frame(cx, SWITCH_HOLD_MAX - SWITCH_ACTIVATE_AFTER);
    assert_ne!(visual.window_title(), old_title);
    assert_eq!(cx.hit_test_native_view(window, middle), Some(target));
    assert!(browser.host.take_finished_tab_switches().is_empty());
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_switch_whose_draws_are_all_lost_gives_input_back(cx: &mut TestAppContext) {
    let (browser, _, second) = two_pages(cx);
    let target = view_id(&browser, cx, &second);
    let window = browser.handle.into();
    let middle = browser.drawn(cx, "page").center();
    let _ = browser.host.take_finished_tab_switches();
    browser.host.set_page_frame(second.clone(), cold(21));
    browser.activate_tab(cx, &second);
    assert_eq!(cx.hit_test_native_view(window, middle), None);

    cx.set_loses_draws(window, true);
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER);
    elapse_without_frame(cx, SWITCH_HOLD_MAX - SWITCH_ACTIVATE_AFTER);
    assert_eq!(
        cx.hit_test_native_view(window, middle),
        None,
        "the draw at the limit is lost"
    );
    elapse_without_frame(cx, LOST_DRAW_TIMEOUT);
    assert_eq!(cx.hit_test_native_view(window, middle), Some(target));
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), second)]
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_stalled_switch_shows_a_ready_page_without_display_ticks(cx: &mut TestAppContext) {
    let (browser, _, second) = two_pages(cx);
    let target = view_id(&browser, cx, &second);
    let middle = browser.drawn(cx, "page").center();
    browser.host.set_page_frame(second.clone(), cold(21));
    browser.activate_tab(cx, &second);
    browser.host.set_page_frame(second, drawn(22));
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER);
    assert_eq!(
        cx.hit_test_native_view(browser.handle.into(), middle),
        Some(target)
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_second_switch_to_the_same_tab_cancels_the_old_deadline(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let target = view_id(&browser, cx, &second);
    let middle = browser.drawn(cx, "page").center();
    let window = browser.handle.into();
    browser.host.set_page_frame(second.clone(), cold(21));
    browser.activate_tab(cx, &second);
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER / 2);
    browser.activate_tab(cx, &first);
    browser.activate_tab(cx, &second);
    browser.host.set_page_frame(second, drawn(22));

    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER / 2);
    assert_eq!(cx.hit_test_native_view(window, middle), None);
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER / 2);
    assert_eq!(cx.hit_test_native_view(window, middle), Some(target));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_stalled_switch_finishes_the_sidebar_glide_without_a_page_hold(cx: &mut TestAppContext) {
    use crate::sidebar::active_indicator::{GLIDE_MS, current_vertical_glide};

    let (browser, _, second) = two_pages(cx);
    let profile = browser
        .state()
        .tab(second.as_str())
        .unwrap()
        .profile_id
        .clone();
    let glide = || current_vertical_glide(browser.window.as_str(), profile.as_str());
    elapse_without_frame(cx, SWITCH_HOLD_MAX);
    browser.redraw(cx);
    browser.host.set_page_frame(second.clone(), drawn(23));
    browser.activate_tab(cx, &second);
    let start = glide().expect("first sidebar frame");
    assert!(start.moving);
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER);
    elapse_without_frame(cx, std::time::Duration::from_millis(GLIDE_MS * 2));
    let end = glide().expect("last sidebar frame");
    assert!(!end.moving);
    assert_ne!(end.top, start.top);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn the_selected_tab_highlight_slides_by_default_and_moves_at_once_when_turned_off(
    cx: &mut TestAppContext,
) {
    use crate::sidebar::active_indicator::current_vertical_glide;

    assert!(ardia_state::settings::Settings::default().sliding_tab_highlight);
    let (browser, _, second) = two_pages(cx);
    browser.patch(
        cx,
        ardia_state::settings::SettingsPatch::new().set("slidingTabHighlight", false),
    );
    let profile = browser
        .state()
        .tab(second.as_str())
        .unwrap()
        .profile_id
        .clone();
    elapse_without_frame(cx, SWITCH_HOLD_MAX);
    browser.redraw(cx);
    browser.host.set_page_frame(second.clone(), drawn(23));
    browser.activate_tab(cx, &second);
    browser.redraw(cx);
    assert_eq!(
        current_vertical_glide(browser.window.as_str(), profile.as_str()),
        None
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_stalled_switch_finishes_a_glide_that_starts_as_the_page_hold_ends(cx: &mut TestAppContext) {
    use crate::sidebar::active_indicator::{GLIDE_MS, update_vertical};
    use crate::sidebar::list_motion::pass;
    use std::time::Duration;

    let (browser, _, second) = two_pages(cx);
    let window = browser.window.as_str();
    elapse_without_frame(cx, SWITCH_HOLD_MAX);
    browser.redraw(cx);
    browser.host.set_page_frame(second.clone(), cold(24));
    browser.activate_tab(cx, &second);
    let late_start = SWITCH_HOLD_MAX - Duration::from_millis(GLIDE_MS + 35);
    elapse_without_frame(cx, late_start);
    browser.host.set_page_frame(second, drawn(25));
    browser.redraw(cx);
    let lane = "late-glide";
    let (from, to) = (TabId::from("late-from"), TabId::from("late-to"));
    update_vertical(
        window,
        lane,
        &from,
        None,
        Some((0.0, 0.0, 100.0)),
        true,
        true,
    );
    let started = update_vertical(
        window,
        lane,
        &to,
        None,
        Some((80.0, 0.0, 100.0)),
        true,
        true,
    );
    assert!(started.is_some_and(|glide| glide.moving));
    let passes_before_glide_end = pass(window);

    elapse_without_frame(cx, SWITCH_HOLD_MAX - late_start);
    assert_eq!(pass(window), passes_before_glide_end);
    elapse_without_frame(cx, Duration::from_millis(GLIDE_MS));
    assert!(
        pass(window) > passes_before_glide_end,
        "a glide that ends past the page hold limit still gets its closing frame"
    );
    crate::sidebar::motion_clock::run_freely();
}

fn start_an_unfinished_glide(window: &str, lane: &str) {
    use crate::sidebar::active_indicator::update_vertical;

    let (from, to) = (
        TabId::from(format!("{lane}-from")),
        TabId::from(format!("{lane}-to")),
    );
    update_vertical(
        window,
        lane,
        &from,
        None,
        Some((0.0, 0.0, 100.0)),
        true,
        true,
    );
    let started = update_vertical(
        window,
        lane,
        &to,
        None,
        Some((80.0, 0.0, 100.0)),
        true,
        true,
    );
    assert!(started.is_some_and(|glide| glide.moving));
}

fn switch_whose_sidebar_draws_late(cx: &mut TestAppContext, stale_glide: bool) {
    use crate::sidebar::active_indicator::{
        GLIDE_MS, current_vertical_glide, glide_deadline, update_vertical,
    };
    use crate::sidebar::list_motion::{pass, row_rect};
    use std::time::Duration;

    let (browser, first, second) = two_pages(cx);
    let window = browser.window.as_str();
    let profile = browser
        .state()
        .tab(second.as_str())
        .unwrap()
        .profile_id
        .clone();
    elapse_without_frame(cx, SWITCH_HOLD_MAX);
    browser.redraw(cx);
    if stale_glide {
        start_an_unfinished_glide(window, "earlier-switch");
        elapse_without_frame(cx, Duration::from_millis(GLIDE_MS * 2));
        assert!(
            glide_deadline(window).is_some_and(|end| end <= crate::sidebar::motion_clock::now()),
            "an earlier switch left its expired glide recorded"
        );
    }
    browser.host.set_page_frame(second.clone(), drawn(26));
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.activate_tab(cx, &second);
    cx.update(|cx| cx.set_reduce_motion(false));
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER + Duration::from_millis(20));
    let outgoing_row = row_rect(window, &first).expect("the outgoing row is placed");
    update_vertical(
        window,
        profile.as_str(),
        &first,
        None,
        Some(outgoing_row),
        false,
        false,
    );
    browser.redraw(cx);
    let start = current_vertical_glide(window, profile.as_str())
        .expect("the late first sidebar draw starts the glide");
    assert!(start.moving);
    let passes_before_glide_end = pass(window);

    elapse_without_frame(cx, Duration::from_millis(GLIDE_MS));
    assert_eq!(pass(window), passes_before_glide_end);
    elapse_without_frame(cx, Duration::from_millis(GLIDE_MS));
    assert!(
        pass(window) > passes_before_glide_end,
        "a glide whose first draw lands after the activate deadline still gets its closing frame"
    );
    let end = current_vertical_glide(window, profile.as_str()).expect("last sidebar frame");
    assert!(!end.moving);
    assert_ne!(end.top, start.top);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_stalled_switch_finishes_a_glide_whose_first_draw_comes_late(cx: &mut TestAppContext) {
    switch_whose_sidebar_draws_late(cx, false);
}

#[gpui::test]
fn a_stalled_switch_finishes_a_late_glide_after_an_earlier_glide_expired(cx: &mut TestAppContext) {
    switch_whose_sidebar_draws_late(cx, true);
}

fn switch_without_a_glide_after_an_old_one_expired(cx: &mut TestAppContext) -> Browser {
    use crate::sidebar::active_indicator::GLIDE_MS;
    use std::time::Duration;

    let (browser, _, second) = two_pages(cx);
    elapse_without_frame(cx, SWITCH_HOLD_MAX);
    browser.redraw(cx);
    start_an_unfinished_glide(browser.window.as_str(), "earlier-switch");
    elapse_without_frame(cx, Duration::from_millis(GLIDE_MS * 2));
    browser.host.set_page_frame(second.clone(), drawn(27));
    cx.update(|cx| cx.set_reduce_motion(true));
    browser.activate_tab(cx, &second);
    cx.update(|cx| cx.set_reduce_motion(false));
    browser
}

#[gpui::test]
fn an_expired_glide_from_an_earlier_switch_does_not_redraw_at_the_activate_wake(
    cx: &mut TestAppContext,
) {
    use crate::sidebar::list_motion::pass;
    use std::time::Duration;

    let browser = switch_without_a_glide_after_an_old_one_expired(cx);
    let window = browser.window.as_str();
    let passes_after_switch = pass(window);
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER + Duration::from_millis(20));
    assert_eq!(
        pass(window),
        passes_after_switch,
        "a glide that ended before the switch began needs no redraw"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_glide_that_ends_before_its_deferred_check_still_gets_its_closing_frame(
    cx: &mut TestAppContext,
) {
    use crate::sidebar::active_indicator::GLIDE_MS;
    use crate::sidebar::list_motion::pass;
    use std::time::Duration;

    let browser = switch_without_a_glide_after_an_old_one_expired(cx);
    let window = browser.window.as_str();
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER + Duration::from_millis(20));
    let before_plain_redraw = pass(window);
    browser.redraw(cx);
    let plain_redraw = pass(window) - before_plain_redraw;

    start_an_unfinished_glide(window, "stalled-glide");
    crate::sidebar::motion_clock::advance(Duration::from_millis(GLIDE_MS * 2));
    let before_stalled_redraw = pass(window);
    browser.redraw(cx);
    assert!(
        pass(window) - before_stalled_redraw > plain_redraw,
        "a glide that ran out while the frame that started it was stalled still gets its closing frame"
    );

    let after_closing_frame = pass(window);
    elapse_without_frame(cx, Duration::from_millis(GLIDE_MS));
    assert_eq!(pass(window), after_closing_frame);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_stalled_switch_into_a_split_row_finishes_the_sidebar_glide(cx: &mut TestAppContext) {
    use crate::sidebar::active_indicator::{GLIDE_MS, current_vertical_glide};

    let (browser, first, second) = two_pages(cx);
    let third = browser.new_tab(cx, "https://third.example/c");
    browser.split_tabs(
        cx,
        vec![second.clone(), third],
        ardia_state::model::Orientation::Horizontal,
    );
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    elapse_without_frame(cx, SWITCH_HOLD_MAX);
    browser.redraw(cx);
    let profile = browser
        .state()
        .tab(second.as_str())
        .unwrap()
        .profile_id
        .clone();
    let glide = || current_vertical_glide(browser.window.as_str(), profile.as_str());
    browser.activate_tab(cx, &second);
    let start = glide().expect("first sidebar frame");
    assert!(start.moving);
    elapse_without_frame(cx, SWITCH_ACTIVATE_AFTER);
    elapse_without_frame(cx, std::time::Duration::from_millis(GLIDE_MS * 2));
    let end = glide().expect("last sidebar frame");
    assert!(!end.moving);
    assert_ne!(end.top, start.top);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_page_that_was_already_drawing_is_shown_at_once(cx: &mut TestAppContext) {
    let (browser, _, second) = two_pages(cx);
    let second_view = view_id(&browser, cx, &second);
    browser.host.set_page_frame(second.clone(), drawn(31));
    browser.activate_tab(cx, &second);
    assert_eq!(painted(&browser, cx), [(second_view, 1.0)]);
}

#[gpui::test]
fn a_link_status_bubble_leaves_with_its_tab(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    browser.host.set_page_overlay(
        first,
        crate::window::page_overlays::PageOverlay {
            status: Some("https://www.youtube.com/watch?v=aqz-KE-bpKQ".into()),
            ..Default::default()
        },
    );
    browser.redraw(cx);
    assert!(browser.bounds(cx, "status-bubble").is_some());
    browser.activate_tab(cx, &second);
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "status-bubble").is_none(),
        "the tab you left takes its link status with it"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn switching_to_a_cold_page_wakes_it_behind_the_outgoing_page_before_draw(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    let third = browser.new_tab(cx, "https://third.example/c");
    browser
        .host
        .set_native_views(third.clone(), Some(handle_of(0x4100_0300)), None);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let _ = cx.take_woken_native_views(browser.handle.into());

    browser.host.set_page_frame(second.clone(), cold(41));
    browser.activate_tab(cx, &second);
    assert_eq!(
        cx.take_woken_native_views(browser.handle.into()),
        vec![(second_view, first_view)],
        "a switch to a cold page wakes its native view behind the outgoing page before GPUI draws"
    );

    browser.host.set_page_frame(third.clone(), cold(42));
    browser.activate_tab(cx, &third);
    let third_view = view_id(&browser, cx, &third);
    assert_eq!(
        cx.take_woken_native_views(browser.handle.into()),
        vec![(third_view, first_view)],
        "a rapid second switch keeps waking behind the held outgoing page"
    );
    assert_eq!(
        painted(&browser, cx),
        [(third_view, 0.0), (first_view, 1.0)],
        "the skipped intermediate page is left out of the painted scene so it hides cleanly"
    );

    browser.host.set_page_frame(third.clone(), drawn(43));
    assert_eq!(painted(&browser, cx), [(third_view, 1.0)]);

    browser.host.set_page_frame(first.clone(), drawn(44));
    browser.activate_tab(cx, &first);
    assert_eq!(painted(&browser, cx), [(first_view, 1.0)]);
    assert!(
        cx.revealed_native_views(browser.handle.into()).is_empty(),
        "page switches must wait for the same frame as the selected sidebar row"
    );
    assert_eq!(
        cx.take_woken_native_views(browser.handle.into()),
        Vec::new(),
        "an already-drawing page needs no switch hold or background wake"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn sync_store_applies_external_tab_switch_before_the_window_draws(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    let _ = cx.take_woken_native_views(browser.handle.into());

    browser.host.set_page_frame(second.clone(), cold(51));
    browser
        .host
        .store()
        .dispatch(Action::ActivateTab {
            tab: second.clone(),
        })
        .expect("activated");
    browser.update(cx, |view, window, cx| view.sync_store(window, cx));
    assert_eq!(
        cx.take_woken_native_views(browser.handle.into()),
        vec![(second_view, first_view)],
        "sync_store wakes the switched-to page immediately without waiting for the async store task"
    );
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)],
        "the first frame after sync_store already paints the new tab instead of a stale frame"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn window_title_waits_for_switch_hold_to_settle(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    let before_title = visual.window_title();

    browser.host.set_page_frame(second.clone(), cold(61));
    browser.activate_tab(cx, &second);
    browser.redraw(cx);
    assert_eq!(
        visual.window_title(),
        before_title,
        "window title stays put while switch hold keeps the outgoing page on screen"
    );

    browser.host.set_page_frame(second, drawn(62));
    browser.redraw(cx);
    assert_ne!(
        visual.window_title(),
        before_title,
        "window title updates as soon as switch hold settles"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_refused_wake_releases_the_engine_switch_at_once_and_still_holds(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let _ = browser.host.take_finished_tab_switches();
    cx.set_refuses_native_view_wakes(browser.handle.into(), true);

    browser.host.set_page_frame(second.clone(), cold(71));
    browser.activate_tab(cx, &second);
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), second.clone())],
        "a page that couldn't be woken behind the outgoing one is shown by the engine at once, not after a timer"
    );
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)],
        "the outgoing page stays up until the new one draws"
    );

    browser.host.set_page_frame(second.clone(), drawn(72));
    assert_eq!(painted(&browser, cx), [(second_view, 1.0)]);
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        Vec::new(),
        "a hold releases the engine switch once"
    );
    cx.set_refuses_native_view_wakes(browser.handle.into(), false);
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_woken_page_that_has_not_drawn_releases_the_engine_switch_from_the_frame_at_its_deadline(
    cx: &mut TestAppContext,
) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let _ = browser.host.take_finished_tab_switches();

    browser.host.set_page_frame(second.clone(), cold(81));
    browser.activate_tab(cx, &second);
    assert_eq!(
        cx.take_woken_native_views(browser.handle.into()),
        vec![(second_view, first_view)]
    );
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)]
    );
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        Vec::new(),
        "a woken page gets its chance to draw before the engine switches"
    );

    crate::sidebar::motion_clock::advance(SWITCH_ACTIVATE_AFTER);
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (first_view, 1.0)]
    );
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), second.clone())],
        "the first frame past the deadline releases the engine switch without waiting on a timer"
    );

    browser.host.set_page_frame(second.clone(), drawn(82));
    assert_eq!(painted(&browser, cx), [(second_view, 1.0)]);
    assert_eq!(browser.host.take_finished_tab_switches(), Vec::new());
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn closing_the_outgoing_page_during_a_hold_shows_and_releases_the_incoming_page(
    cx: &mut TestAppContext,
) {
    let (browser, first, second) = two_pages(cx);
    let second_view = view_id(&browser, cx, &second);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let _ = browser.host.take_finished_tab_switches();

    browser.host.set_page_frame(second.clone(), cold(91));
    browser.activate_tab(cx, &second);
    assert_eq!(browser.host.take_finished_tab_switches(), Vec::new());

    browser.close_tabs(cx, vec![first]);
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 1.0)],
        "with the outgoing page gone the incoming page is shown at once"
    );
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), second.clone())],
        "and the engine is told to show it"
    );
    let second_title = browser
        .host
        .store()
        .snapshot()
        .tab(second.as_str())
        .map(|tab| tab.display_title());
    let mut visual = gpui::VisualTestContext::from_window(browser.handle.into(), cx);
    assert_eq!(
        visual.window_title(),
        second_title,
        "the title names the page on screen, not the closed one"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn sync_store_leaves_a_progress_tick_to_its_scoped_store_batch(cx: &mut TestAppContext) {
    let (browser, first, _second) = two_pages(cx);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let applied = |browser: &Browser, cx: &mut TestAppContext| {
        browser.update(cx, |view, _, _| std::sync::Arc::clone(&view.state))
    };
    let before = applied(&browser, cx);

    browser
        .host
        .store()
        .dispatch(Action::UpdatePage {
            tab: first,
            update: ardia_state::PageUpdate {
                loading: Some(true),
                ..Default::default()
            },
        })
        .expect("updated");
    browser.update(cx, |view, window, cx| view.sync_store(window, cx));
    assert!(
        std::sync::Arc::ptr_eq(&before, &applied(&browser, cx)),
        "a change that shows no other page waits for its own batch, keeping its topics and quiet flag"
    );

    cx.run_until_parked();
    assert!(!std::sync::Arc::ptr_eq(&before, &applied(&browser, cx)));
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn reselecting_a_woken_page_that_has_not_drawn_still_holds_the_outgoing_page(
    cx: &mut TestAppContext,
) {
    let (browser, first, second) = two_pages(cx);
    let first_view = view_id(&browser, cx, &first);
    let second_view = view_id(&browser, cx, &second);
    let third = browser.new_tab(cx, "https://third.example/c");
    browser
        .host
        .set_native_views(third.clone(), Some(handle_of(0x4100_0300)), None);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let _ = cx.take_woken_native_views(browser.handle.into());

    browser.host.set_page_frame(second.clone(), cold(101));
    browser.activate_tab(cx, &second);
    assert_eq!(
        cx.take_woken_native_views(browser.handle.into()),
        vec![(second_view, first_view)]
    );
    browser.host.set_page_frame(
        second.clone(),
        Some(PageFrame {
            mark: 101,
            widget_hidden: false,
        }),
    );

    browser.host.set_page_frame(third.clone(), drawn(102));
    browser.activate_tab(cx, &third);
    browser.redraw(cx);
    let third_view = view_id(&browser, cx, &third);

    browser.activate_tab(cx, &second);
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 0.0), (third_view, 1.0)],
        "a woken page whose container is up but hasn't drawn is held like a cold one"
    );

    browser.host.set_page_frame(second.clone(), drawn(103));
    assert_eq!(painted(&browser, cx), [(second_view, 1.0)]);
    crate::sidebar::motion_clock::run_freely();
}

fn switch_profile(browser: &Browser, cx: &mut TestAppContext, profile: &ardia_state::ProfileId) {
    browser.switch_profile(cx, profile);
}

#[gpui::test]
fn switching_from_an_empty_profile_onto_a_cold_page_never_shows_it_before_it_draws(
    cx: &mut TestAppContext,
) {
    switch_from_a_profile_with_no_page_onto_a_cold_page(cx, false);
}

#[gpui::test]
fn switching_from_a_new_tab_profile_onto_a_cold_page_never_shows_it_before_it_draws(
    cx: &mut TestAppContext,
) {
    switch_from_a_profile_with_no_page_onto_a_cold_page(cx, true);
}

fn switch_from_a_profile_with_no_page_onto_a_cold_page(
    cx: &mut TestAppContext,
    opens_a_new_tab: bool,
) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let browser = Browser::open(cx);
    let live = browser.new_tab(cx, "https://x.example/home");
    browser
        .host
        .set_native_views(live.clone(), Some(handle_of(0x4100_0400)), None);
    browser.redraw(cx);
    let home = browser.profile();
    browser.create_profile(cx, "Empty", Some(ardia_theme::ProfileColor::Green));
    let empty = browser
        .state()
        .profile_order
        .iter()
        .find(|profile| **profile != home)
        .cloned()
        .expect("the empty profile");
    switch_profile(&browser, cx, &empty);
    if opens_a_new_tab {
        browser.new_tab(cx, "");
    }
    browser.redraw(cx);
    assert_eq!(painted(&browser, cx), [], "the empty profile shows no page");
    let _ = browser.host.take_finished_tab_switches();

    crate::sidebar::motion_clock::step_by_hand();
    browser.host.set_page_frame(live.clone(), cold(41));
    switch_profile(&browser, cx, &home);
    let live_view = view_id(&browser, cx, &live);
    assert_eq!(
        painted(&browser, cx),
        [(live_view, 0.0)],
        "new tab {opens_a_new_tab}: a page that has not drawn yet stays out of sight instead of flashing its blank view"
    );
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), live.clone())],
        "with no page to keep up, the engine shows the incoming page at once"
    );
    let live_title = browser
        .host
        .store()
        .snapshot()
        .tab(live.as_str())
        .map(|tab| tab.display_title());
    assert_eq!(
        gpui::VisualTestContext::from_window(browser.handle.into(), cx).window_title(),
        live_title,
        "with no page left on screen the window title names the incoming page at once"
    );

    browser.host.set_page_frame(live.clone(), drawn(41));
    assert_eq!(painted(&browser, cx), [(live_view, 0.0)]);

    browser.host.set_page_frame(live.clone(), drawn(42));
    assert_eq!(
        painted(&browser, cx),
        [(live_view, 1.0)],
        "the page's first frame shows it in the same frame"
    );
    assert_eq!(browser.host.take_finished_tab_switches(), Vec::new());
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn a_cold_page_with_no_page_to_keep_up_is_shown_once_the_hold_runs_out(cx: &mut TestAppContext) {
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    let blank = browser.new_tab(cx, "");
    browser.redraw(cx);
    let live = browser.new_tab(cx, "https://x.example/late");
    browser
        .host
        .set_native_views(live.clone(), Some(handle_of(0x4100_0500)), None);
    browser.activate_tab(cx, &blank);
    browser.redraw(cx);
    let _ = browser.host.take_finished_tab_switches();
    browser.host.set_page_frame(live.clone(), cold(51));
    browser.activate_tab(cx, &live);
    let live_view = view_id(&browser, cx, &live);
    assert_eq!(painted(&browser, cx), [(live_view, 0.0)]);
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), live.clone())],
        "the engine shows the page at once while Ardia keeps it out of sight"
    );
    crate::sidebar::motion_clock::advance(SWITCH_HOLD_MAX);
    assert_eq!(painted(&browser, cx), [(live_view, 1.0)]);
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        Vec::new(),
        "the timed-out hold never tells the engine twice"
    );
    crate::sidebar::motion_clock::run_freely();
}

#[gpui::test]
fn closing_the_shown_page_onto_a_cold_neighbour_shows_it_at_once(cx: &mut TestAppContext) {
    let (browser, first, second) = two_pages(cx);
    let second_view = view_id(&browser, cx, &second);
    browser.activate_tab(cx, &first);
    browser.redraw(cx);
    let _ = browser.host.take_finished_tab_switches();

    browser.host.set_page_frame(second.clone(), cold(96));
    browser.close_tabs(cx, vec![first]);
    assert_eq!(browser.active(), second);
    assert_eq!(
        painted(&browser, cx),
        [(second_view, 1.0)],
        "a page left on screen by closing the shown one is not held out of sight"
    );
    assert_eq!(
        browser.host.take_finished_tab_switches(),
        vec![(browser.window.clone(), second.clone())]
    );
    crate::sidebar::motion_clock::run_freely();
}
