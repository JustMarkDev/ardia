use std::time::{Duration, Instant};

use ardia_state::windows::{Popover, Toast, ToastKind};
use ardia_state::{Action, ProfileId, TabId};
use gpui::{
    AppContext as _, Bounds, Modifiers, Pixels, ScaledPixels, TestAppContext, VisualTestContext,
    point, px,
};

use super::support::{Browser, swipe_event};
use crate::msg::Msg;
use crate::popovers::closing::SitePanelMotion;
use crate::popovers::toast::{ToastHold, ToastStack, toast_pose_now};
use crate::popovers::toast_motion;
use crate::sidebar::group_list::motion::GroupUi;
use crate::sidebar::scroll_edge::EdgeFade;
use crate::sidebar::selected_pill::{PillTransition, Side};
use crate::sidebar::{hover_card, scroll_hold, strip_hover};
use crate::window::profile_pager::ProfilePager;

fn encloses(scaled: Bounds<ScaledPixels>, scale: f32, target: Bounds<Pixels>) -> bool {
    scaled.left().0 / scale <= f32::from(target.left()) + 2.0
        && scaled.top().0 / scale <= f32::from(target.top()) + 2.0
        && scaled.right().0 / scale >= f32::from(target.right()) - 2.0
        && scaled.bottom().0 / scale >= f32::from(target.bottom()) - 2.0
}

fn group_alpha_for(
    browser: &Browser,
    cx: &mut TestAppContext,
    target: Bounds<Pixels>,
) -> Option<f32> {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        window
            .rendered_scene()
            .groups
            .iter()
            .find(|group| encloses(group.bounds, scale, target))
            .map(|group| group.alpha)
    })
    .expect("the window is open")
}

fn any_faded_group(browser: &Browser, cx: &mut TestAppContext) -> Option<f32> {
    cx.update_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        window
            .rendered_scene()
            .groups
            .iter()
            .find(|group| group.alpha > 0.0 && group.alpha < 1.0)
            .map(|group| group.alpha)
    })
    .expect("the window is open")
}

fn step_ms(cx: &mut TestAppContext, browser: &Browser, millis: u64) {
    cx.executor().advance_clock(Duration::from_millis(millis));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn two_profile_browser(cx: &mut TestAppContext) -> (Browser, TabId, ProfileId, ProfileId) {
    let browser = Browser::open(cx);
    let home = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    let tab = browser.new_tab(cx, "https://emilkowal.ski/ui/interrupt");
    browser.new_tab(cx, "https://ardia.dev/notes");
    browser.act(
        cx,
        Action::CreateProfile {
            name: "Work".into(),
            color: Some(ardia_theme::ProfileColor::Green),
            icon: None,
        },
    );
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("work profile");
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: work.clone(),
        },
    );
    browser.new_tab(cx, "https://linear.app/ardia");
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: home.clone(),
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    (browser, tab, home, work)
}

fn hover_row_until_card(
    browser: &Browser,
    cx: &mut TestAppContext,
    tab: &TabId,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let selector: &'static str = Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str());
    let row = browser.bounds(cx, selector).expect("the tab row");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        row.center() + point(px(2.), px(0.)),
        None,
        Modifiers::none(),
    );
    let mut waited = 0;
    let card = loop {
        visual.executor().advance_clock(Duration::from_millis(10));
        visual.run_until_parked();
        waited += 10;
        if let Some(card) = visual.debug_bounds("tab-hover-card") {
            break card;
        }
        assert!(waited < 2000, "the hover card opens on rest");
    };
    (row, card)
}

#[gpui::test]
fn hover_card_fade_in_interrupted_by_dismiss_never_jumps_to_full_opacity(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.org/");
    browser.new_tab(cx, "https://example.net/");
    browser.settle_rows(cx);
    let (_, card) = hover_row_until_card(&browser, cx, &tab);
    step_ms(cx, &browser, 45);
    let before = group_alpha_for(&browser, cx, card).expect("mid-fade-in opacity group");
    assert!(
        before > 0.1 && before < 0.85,
        "expected mid-fade-in alpha, got {before}"
    );
    let key = browser.window.as_str().to_owned();
    browser
        .handle
        .update(cx, |_, window, cx| hover_card::dismiss(&key, window, cx))
        .expect("window open");
    let after = group_alpha_for(&browser, cx, card).expect("mid-fade-out opacity group");
    assert!(
        (after - before).abs() < 0.05,
        "dismissing mid-fade-in must continue from {before}, not jump to {after}"
    );
    step_ms(cx, &browser, 15);
    let next = group_alpha_for(&browser, cx, card).unwrap_or(0.0);
    assert!(
        next < after,
        "interrupted fade-out must decrease smoothly: {after} -> {next}"
    );
    step_ms(cx, &browser, 250);
    assert!(browser.bounds(cx, "tab-hover-card").is_none());
}

#[gpui::test]
fn hover_card_fade_out_interrupted_by_rehover_never_jumps_to_zero(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let tab = browser.new_tab(cx, "https://example.org/");
    browser.new_tab(cx, "https://example.net/");
    browser.settle_rows(cx);
    let (row, card) = hover_row_until_card(&browser, cx, &tab);
    step_ms(cx, &browser, 250);
    assert_eq!(group_alpha_for(&browser, cx, card), None);
    let key = browser.window.as_str().to_owned();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(
        point(row.left() - px(4.), row.center().y),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    browser
        .handle
        .update(cx, |_, window, cx| hover_card::dismiss(&key, window, cx))
        .expect("window open");
    step_ms(cx, &browser, 60);
    let before = group_alpha_for(&browser, cx, card).expect("mid-fade-out opacity group");
    assert!(
        before > 0.1 && before < 0.9,
        "expected mid-fade-out alpha, got {before}"
    );
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(row.center(), None, Modifiers::none());
    visual.run_until_parked();
    let after = group_alpha_for(&browser, cx, card).expect("resumed fade-in opacity group");
    assert!(
        (after - before).abs() < 0.05,
        "re-hovering mid-fade-out must continue from {before}, not jump to {after}"
    );
    step_ms(cx, &browser, 20);
    let next = group_alpha_for(&browser, cx, card).unwrap_or(1.0);
    assert!(
        next > after,
        "resumed fade-in must climb toward 1.0: {after} -> {next}"
    );
    step_ms(cx, &browser, 250);
    assert!(browser.bounds(cx, "tab-hover-card").is_some());
    assert_eq!(group_alpha_for(&browser, cx, card), None);
}

#[gpui::test]
fn strip_hover_fade_in_interrupted_by_press_never_jumps_to_full_opacity(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let first = browser.active();
    browser.new_tab(cx, "https://a.test/");
    let other = browser.new_tab(cx, "https://b.test/");
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.keys(cx, "shift-cmd-s");
    let chip_selector: &'static str =
        Box::leak(format!("strip-tab:{}", other.as_str()).into_boxed_str());
    let chip = browser.bounds(cx, chip_selector).expect("the chip");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(chip.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        chip.center() + point(px(1.), px(0.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let mut waited = 0;
    let card = loop {
        step_ms(cx, &browser, 10);
        waited += 10;
        if let Some(card) = browser.bounds(cx, "strip-hover-card") {
            break card;
        }
        assert!(waited < 2000, "strip hover card opens");
    };
    step_ms(cx, &browser, 45);
    let before = group_alpha_for(&browser, cx, card).expect("mid-fade-in strip card");
    assert!(
        before > 0.1 && before < 0.85,
        "expected mid-fade-in strip alpha, got {before}"
    );
    let key = browser.window.as_str().to_owned();
    browser
        .handle
        .update(cx, |_, window, cx| {
            strip_hover::chip_pressed(&key, &other, window, cx)
        })
        .expect("window open");
    let after = group_alpha_for(&browser, cx, card).expect("mid-fade-out strip card");
    assert!(
        (after - before).abs() < 0.05,
        "pressing mid-fade-in must continue from {before}, not jump to {after}"
    );
    step_ms(cx, &browser, 20);
    let next = group_alpha_for(&browser, cx, card).unwrap_or(0.0);
    assert!(
        next < after,
        "interrupted strip fade-out must decrease: {after} -> {next}"
    );
}

#[gpui::test]
fn site_controls_popover_open_interrupted_by_close_and_reopen_never_jumps(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let toggle = |cx: &mut TestAppContext| {
        browser
            .handle
            .update(cx, |view, window, cx| {
                view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
            })
            .expect("window open");
        cx.run_until_parked();
    };
    toggle(cx);
    step_ms(cx, &browser, 25);
    let open_alpha = any_faded_group(&browser, cx).expect("site controls mid-open");
    assert!(
        open_alpha > 0.1 && open_alpha < 0.85,
        "expected mid-open alpha, got {open_alpha}"
    );
    toggle(cx);
    let close_start = any_faded_group(&browser, cx).expect("site controls starts closing");
    assert!(
        (close_start - open_alpha).abs() < 0.08,
        "closing mid-open must continue from {open_alpha}, not jump to {close_start}"
    );
    step_ms(cx, &browser, 25);
    let mid_close = any_faded_group(&browser, cx).expect("site controls mid-close");
    assert!(
        mid_close < close_start,
        "closing alpha must decrease: {close_start} -> {mid_close}"
    );
    toggle(cx);
    let reopen_start = any_faded_group(&browser, cx).expect("site controls starts reopening");
    assert!(
        (reopen_start - mid_close).abs() < 0.08,
        "reopening mid-close must continue from {mid_close}, not jump to {reopen_start}"
    );
    step_ms(cx, &browser, 20);
    let rising = any_faded_group(&browser, cx).unwrap_or(1.0);
    assert!(
        rising > reopen_start,
        "reopened popover must rise toward 1.0: {reopen_start} -> {rising}"
    );
    step_ms(cx, &browser, 300);
    assert!(browser.bounds(cx, "site-controls").is_some());
    assert_eq!(any_faded_group(&browser, cx), None);
}

#[gpui::test]
fn hover_card_is_interrupted_immediately_on_profile_swipe(cx: &mut TestAppContext) {
    let (browser, tab, _home, work) = two_profile_browser(cx);
    let (row, _card) = hover_row_until_card(&browser, cx, &tab);
    step_ms(cx, &browser, 200);
    assert!(browser.bounds(cx, "tab-hover-card").is_some());

    let at = row.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::MayBegin));
    visual.simulate_event(swipe_event(at, -20.0, gpui::ScrollPhase::Began));
    visual.simulate_event(swipe_event(at, -28.0, gpui::ScrollPhase::Changed));
    visual.run_until_parked();

    assert!(
        !hover_card::has_overlay(browser.window.as_str()),
        "hover card must be interrupted on the very first swipe frame"
    );
    assert!(
        visual.debug_bounds("tab-hover-card").is_none(),
        "hover card must not linger over the sidebar mid-swipe"
    );

    for _ in 0..10 {
        visual.simulate_event(swipe_event(at, -28.0, gpui::ScrollPhase::Changed));
    }
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Ended));
    visual.run_until_parked();
    step_ms(cx, &browser, 50);

    let current = browser
        .state()
        .window(browser.window.as_str())
        .expect("window")
        .profile_id
        .clone();
    assert_eq!(current, work, "swipe switched to the Work profile");
    assert!(
        !hover_card::has_overlay(browser.window.as_str()),
        "old hover card must stay gone after landing on the new profile"
    );
    assert!(browser.bounds(cx, "tab-hover-card").is_none());
}

#[gpui::test]
fn pending_hover_card_timer_is_cancelled_by_profile_swipe(cx: &mut TestAppContext) {
    let (browser, tab, _home, _work) = two_profile_browser(cx);
    let selector: &'static str = Box::leak(format!("tab-row:{}", tab.as_str()).into_boxed_str());
    let row = browser.bounds(cx, selector).expect("the tab row");
    let at = row.center();
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(at + point(px(2.), px(0.)), None, Modifiers::none());
    visual.executor().advance_clock(Duration::from_millis(120));
    visual.run_until_parked();
    assert!(visual.debug_bounds("tab-hover-card").is_none());

    visual.simulate_event(swipe_event(at, -24.0, gpui::ScrollPhase::Began));
    for _ in 0..10 {
        visual.simulate_event(swipe_event(at, -28.0, gpui::ScrollPhase::Changed));
    }
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Ended));
    visual.run_until_parked();

    step_ms(cx, &browser, ardia_theme::motion::HOVER_CARD_DELAY_MS + 200);
    assert!(
        browser.bounds(cx, "tab-hover-card").is_none(),
        "a pending hover timer from the previous profile must never fire after swiping away"
    );
}

#[gpui::test]
fn sibling_context_transitions_interrupt_hover_cards_immediately(cx: &mut TestAppContext) {
    let (browser, tab, home, work) = two_profile_browser(cx);

    let (_, _) = hover_row_until_card(&browser, cx, &tab);
    assert!(browser.bounds(cx, "tab-hover-card").is_some());
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: work,
        },
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-hover-card").is_none(),
        "programmatic profile switch interrupts hover card immediately"
    );

    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: home,
        },
    );
    browser.redraw(cx);
    browser.settle_rows(cx);
    let (_, _) = hover_row_until_card(&browser, cx, &tab);
    assert!(browser.bounds(cx, "tab-hover-card").is_some());
    browser.keys(cx, "cmd-l");
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-hover-card").is_none(),
        "opening command bar interrupts hover card immediately"
    );
    browser.keys(cx, "escape");
    browser.redraw(cx);

    let (_, _) = hover_row_until_card(&browser, cx, &tab);
    assert!(browser.bounds(cx, "tab-hover-card").is_some());
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
        })
        .expect("window open");
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-hover-card").is_none(),
        "opening a popover interrupts hover card immediately"
    );
    browser
        .handle
        .update(cx, |view, window, cx| {
            view.handle(Msg::TogglePopover(Popover::SiteControls), window, cx)
        })
        .expect("window open");
    cx.run_until_parked();
    step_ms(cx, &browser, 250);

    let (_, _) = hover_row_until_card(&browser, cx, &tab);
    assert!(browser.bounds(cx, "tab-hover-card").is_some());
    scroll_hold::note_scrolled(browser.window.as_str(), Instant::now());
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "tab-hover-card").is_none(),
        "vertical sidebar scroll interrupts hover card immediately"
    );
}

#[gpui::test]
fn sidebar_scroll_interrupt_still_runs_the_hover_card_leave_hook(cx: &mut TestAppContext) {
    let (browser, tab, _home, _work) = two_profile_browser(cx);
    let left = std::rc::Rc::new(std::cell::Cell::new(0));

    let (_, _) = hover_row_until_card(&browser, cx, &tab);
    let seen = left.clone();
    hover_card::set_leave_hook(
        browser.window.as_str(),
        tab.clone(),
        std::rc::Rc::new(move |_, _| seen.set(seen.get() + 1)),
    );
    scroll_hold::note_scrolled(browser.window.as_str(), Instant::now());
    browser.redraw(cx);
    assert!(browser.bounds(cx, "tab-hover-card").is_none());
    assert_eq!(
        left.get(),
        1,
        "a scroll that drops the card must still return focus through its leave hook"
    );
    browser.redraw(cx);
    assert_eq!(left.get(), 1, "the leave hook runs exactly once");
    assert_eq!(
        crate::window::forget::kept_named(browser.window.as_str(), "hover_card::PENDING_LEAVES"),
        0
    );
}

#[gpui::test]
fn strip_hover_is_interrupted_immediately_by_profile_switch_and_popover(cx: &mut TestAppContext) {
    let (browser, _tab, _home, work) = two_profile_browser(cx);
    let first = browser.active();
    let other = browser.new_tab(cx, "https://other.test/");
    browser.act(cx, Action::ActivateTab { tab: first });
    browser.keys(cx, "shift-cmd-s");
    let chip_selector: &'static str =
        Box::leak(format!("strip-tab:{}", other.as_str()).into_boxed_str());
    let chip = browser.bounds(cx, chip_selector).expect("strip chip");
    let mut visual = VisualTestContext::from_window(browser.handle.into(), cx);
    visual.simulate_mouse_move(chip.center(), None, Modifiers::none());
    visual.run_until_parked();
    visual.simulate_mouse_move(
        chip.center() + point(px(1.), px(0.)),
        None,
        Modifiers::none(),
    );
    visual.run_until_parked();
    let mut waited = 0;
    loop {
        step_ms(cx, &browser, 10);
        waited += 10;
        if browser.bounds(cx, "strip-hover-card").is_some() {
            break;
        }
        assert!(waited < 2000, "strip card opens");
    }
    browser.act(
        cx,
        Action::SwitchProfile {
            window: browser.window.clone(),
            profile: work,
        },
    );
    browser.redraw(cx);
    assert!(
        browser.bounds(cx, "strip-hover-card").is_none(),
        "profile switch interrupts strip hover card immediately"
    );
}

#[test]
fn unit_interruptibility_of_group_box_selected_pill_scroll_edge_profile_pager_player_and_toast() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);

    let mut ui = GroupUi::default();
    let group = ardia_state::GroupId::from("group-1");
    crate::sidebar::motion_clock::step_by_hand();
    let _ = ui.box_opacity(&group, false);
    let _ = ui.box_opacity(&group, true);
    crate::sidebar::motion_clock::advance(Duration::from_millis(60));
    let box_before = ui.box_opacity(&group, true).0;
    assert!(box_before > 0.1 && box_before < 0.9, "{box_before}");
    let box_after = ui.box_opacity(&group, false).0;
    assert!(
        (box_after - box_before).abs() < 1e-3,
        "GroupUi::box_opacity reversal jumped: {box_before} -> {box_after}"
    );
    crate::sidebar::motion_clock::advance(Duration::from_millis(20));
    let box_next = ui.box_opacity(&group, false).0;
    assert!(box_next < box_after);
    crate::sidebar::motion_clock::run_freely();

    let mut player = crate::media::sidebar_player::Motion::default();
    player.set_trailing_hovered(true);
    player.step(false, t0);
    player.set_trailing_hovered(false);
    player.step(false, ms(10));
    let pin_mid = player.pin(ms(60));
    assert!(pin_mid > 0.1 && pin_mid < 0.9, "{pin_mid}");
    player.set_trailing_hovered(true);
    player.step(false, ms(60));
    let pin_after = player.pin(ms(60));
    assert!(
        (pin_after - pin_mid).abs() < 1e-3,
        "sidebar_player pin reversal jumped: {pin_mid} -> {pin_after}"
    );
    assert!(player.pin(ms(90)) > pin_after);

    let tab = TabId::from("tab-1");
    let tr = PillTransition::enter_fresh(Side::Below, tab, t0, false);
    let mid = tr.pose(ms(60), false);
    assert!(mid.opacity > 0.2 && mid.opacity < 0.95);
    let exiting = tr.retarget(false, ms(60), false);
    let exit_start = exiting.pose(ms(60), false);
    assert!((exit_start.opacity - mid.opacity).abs() < 1e-4);
    assert!((exit_start.travel - mid.travel).abs() < 1e-4);
    assert!((exit_start.scale - mid.scale).abs() < 1e-4);
    let exit_mid = exiting.pose(ms(80), false);
    assert!(exit_mid.opacity < exit_start.opacity);
    let reenter = exiting.retarget(true, ms(80), false);
    let reenter_start = reenter.pose(ms(80), false);
    assert!((reenter_start.opacity - exit_mid.opacity).abs() < 1e-4);
    assert!((reenter_start.travel - exit_mid.travel).abs() < 1e-4);
    assert!((reenter_start.scale - exit_mid.scale).abs() < 1e-4);

    let mut edge = EdgeFade::new(true, t0, false);
    let e_mid = edge.alpha(ms(45), false);
    assert!(e_mid > 0.1 && e_mid < 0.9);
    edge.set_shown(false, ms(45), false);
    assert!((edge.alpha(ms(45), false) - e_mid).abs() < 1e-4);
    assert!(edge.alpha(ms(65), false) < e_mid);

    let mut panel = SitePanelMotion::default();
    let f0 = panel.update(Some(&Popover::SiteControls), t0, false);
    assert_eq!(f0.active, Some((Popover::SiteControls, 0.0)));
    let f1 = panel.update(Some(&Popover::SiteControls), ms(25), false);
    let p_open = f1.active.as_ref().expect("opening").1;
    assert!(p_open > 0.1 && p_open < 0.9, "{p_open}");
    let f2 = panel.update(None, ms(25), false);
    let p_close_start = f2.active.as_ref().expect("closing").1;
    assert!((p_close_start - p_open).abs() < 1e-4);
    let f3 = panel.update(None, ms(50), false);
    let p_closing = f3.active.as_ref().expect("mid-close").1;
    assert!(p_closing < p_close_start);
    let f4 = panel.update(Some(&Popover::SiteControls), ms(50), false);
    let p_reopen = f4.active.as_ref().expect("reopening").1;
    assert!((p_reopen - p_closing).abs() < 1e-4);
    let _ = panel.update(Some(&Popover::SiteControls), ms(300), false);
    let sw1 = panel.update(Some(&Popover::Zoom), ms(300), false);
    assert_eq!(sw1.active, Some((Popover::Zoom, 0.0)));
    assert_eq!(sw1.leaving, Some((Popover::SiteControls, 1.0)));
    let sw2 = panel.update(Some(&Popover::Zoom), ms(350), false);
    let site_leaving_at = sw2.leaving.as_ref().expect("site controls still closing").1;
    assert!(
        site_leaving_at > 0.1 && site_leaving_at < 0.9,
        "{site_leaving_at}"
    );
    let sw3 = panel.update(Some(&Popover::SiteControls), ms(350), false);
    let site_returned = sw3.active.as_ref().expect("site controls recovered").1;
    assert!(
        (site_returned - site_leaving_at).abs() < 1e-4,
        "returning to a still-closing panel must continue from {site_leaving_at}, got {site_returned}"
    );
    assert!(
        sw3.leaving
            .as_ref()
            .is_some_and(|(p, v)| *p == Popover::Zoom && *v > 0.0)
    );

    let mut state = crate::mock::fresh_state();
    let ids = ardia_state::ids::IdGen::with_launch("pager-int");
    let home = state.profile_order[0].clone();
    state
        .apply(
            Action::CreateProfile {
                name: "Work".into(),
                color: None,
                icon: None,
            },
            1,
            &ids,
        )
        .expect("profile");
    let mut pager = ProfilePager::default();
    pager.begin(&state, &home, 200.0, t0);
    let _ = pager.precise(gpui::TouchPhase::Moved, -80.0, 0.0, 200.0, ms(10));
    let _ = pager.precise(gpui::TouchPhase::Ended, 0.0, 0.0, 200.0, ms(20));
    let before = pager.offset(ms(50));
    assert!(before.abs() > 0.05, "still settling at 50ms: {before}");
    pager.begin(&state, &home, 200.0, ms(50));
    let after = pager.offset(ms(50));
    assert!(
        (after - before).abs() < 1e-3,
        "catching mid-settle must preserve offset {before}, got {after}"
    );

    let mut pager = ProfilePager::default();
    pager.begin(&state, &home, 200.0, t0);
    let _ = pager.precise(gpui::TouchPhase::Moved, -80.0, 0.0, 200.0, ms(10));
    let _ = pager.precise(gpui::TouchPhase::Ended, 0.0, 0.0, 200.0, ms(20));
    let caught = pager.offset(ms(50));
    assert!(caught.abs() > 0.05, "still settling at 50ms: {caught}");
    pager.begin(&state, &home, 200.0, ms(50));
    let _ = pager.precise(gpui::TouchPhase::Moved, 0.0, -30.0, 200.0, ms(60));
    let _ = pager.precise(gpui::TouchPhase::Ended, 0.0, 0.0, 200.0, ms(70));
    let after = ms(70) + crate::window::profile_pager::PAGER_SETTLE;
    pager.settled(after);
    assert!(
        pager.offset(after).abs() < 1e-4,
        "a caught settle that turns into a vertical scroll must still settle home, got {}",
        pager.offset(after)
    );
    assert!(!pager.running(after));

    let mut pager = ProfilePager::default();
    pager.begin(&state, &home, 200.0, t0);
    let _ = pager.precise(gpui::TouchPhase::Moved, -80.0, 0.0, 200.0, ms(10));
    let _ = pager.precise(gpui::TouchPhase::Ended, 0.0, 0.0, 200.0, ms(20));
    pager.begin(&state, &home, 200.0, ms(50));
    let _ = pager.precise(gpui::TouchPhase::Ended, 0.0, 0.0, 200.0, ms(55));
    let after = ms(55) + crate::window::profile_pager::PAGER_SETTLE;
    pager.settled(after);
    assert!(
        pager.offset(after).abs() < 1e-4,
        "a caught settle released without moving must settle home"
    );

    let mut stack = ToastStack::default();
    let toast = Toast {
        id: 42,
        kind: ToastKind::Info,
        message: "Saved".into(),
        action: None,
        icon: None,
        created_at: 0,
        expires_at: Some(2_600),
    };
    let hold = ToastHold::default();
    stack.note_painted(&[&toast], 1_000, false);
    stack.start_leaving(&toast, 2_600, 2_600);
    stack.note_painted(&[&toast], 2_690, false);
    let leaving_pose = toast_pose_now(&toast, &hold, 2_690, false, Some(2_600));
    assert!(leaving_pose.opacity < 0.85 && leaving_pose.dy < -1.0);
    stack.stop_leaving(toast.id);
    let recovery_start = stack.recovery_pose(&toast, 2_690, false);
    assert!(
        (recovery_start.opacity - leaving_pose.opacity).abs() < 1e-4,
        "toast recovery must start at leaving opacity {}, got {}",
        leaving_pose.opacity,
        recovery_start.opacity
    );
    assert!(
        (recovery_start.dy - leaving_pose.dy).abs() < 1e-4,
        "toast recovery must start at leaving dy {}, got {}",
        leaving_pose.dy,
        recovery_start.dy
    );
    let recovery_mid = stack.recovery_pose(&toast, 2_690 + toast_motion::LEAVE_MS / 2, false);
    assert!(recovery_mid.opacity > recovery_start.opacity);
    assert!(recovery_mid.dy > recovery_start.dy);
    let recovery_end = stack.recovery_pose(&toast, 2_690 + toast_motion::LEAVE_MS, false);
    assert!((recovery_end.opacity - 1.0).abs() < 1e-4 && recovery_end.dy.abs() < 1e-4);
}

fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) == Some("tests") {
                continue;
            }
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn has_split_in_out_animation(source: &str) -> bool {
    let body = crate::sidebar::motion_clock::production_code(source);
    if !body.contains(".with_animation(") {
        return false;
    }
    let has_dash_pair = body.contains("-in\"") && body.contains("-out\"");
    let has_colon_pair = body.contains(":in\"") && body.contains(":out\"");
    has_dash_pair || has_colon_pair
}

#[test]
fn no_split_in_out_with_animation_pairs_in_ui_source() {
    let synthetic = "fn a() {}\n#[cfg(test)]\nfn kept_for() {}\nfn render() {\n    el.with_animation(if x { \"card-in\" } else { \"card-out\" }, a, f);\n}\n";
    assert!(
        has_split_in_out_animation(synthetic),
        "guard must still inspect production code that appears after a #[cfg(test)] helper"
    );
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rs_files(&root, &mut files);
    let mut offenders = Vec::new();
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if has_split_in_out_animation(&text) {
            offenders.push(path.display().to_string());
        }
    }
    assert!(
        offenders.is_empty(),
        "split -in/-out with_animation IDs jump when interrupted mid-flight: {offenders:?}"
    );
}
