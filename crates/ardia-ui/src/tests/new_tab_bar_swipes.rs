use std::time::Duration;

use ardia_state::ProfileId;
use ardia_state::settings::SettingsPatch;
use gpui::{Modifiers, TestAppContext, point, px};

use super::support::{Browser, apply_settings_and_redraw as settings};

const STEP: f32 = 30.0;
const FRAME: Duration = Duration::from_millis(16);

fn open_new_tab_bar(browser: &Browser, cx: &mut TestAppContext) {
    settings(
        browser,
        cx,
        SettingsPatch::new().set("newTabOpens", "commandBar"),
    );
    browser.keys(cx, "cmd-t");
    browser.redraw(cx);
    assert!(
        browser.view(cx, |view| view.panel().is_open()),
        "⌘T opens the New Tab command bar"
    );
}

fn swipe_over(
    browser: &Browser,
    cx: &mut TestAppContext,
    selector: &'static str,
    dx: f32,
    steps: usize,
) {
    let at = browser
        .bounds(cx, selector)
        .unwrap_or_else(|| panic!("{selector} is on screen"))
        .center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    let event = |delta: f32, phase: gpui::ScrollPhase, frame: u32| gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Pixels(point(px(delta), px(0.0))),
        gesture_phase: phase,
        touch_phase: match phase {
            gpui::ScrollPhase::Began => gpui::TouchPhase::Started,
            gpui::ScrollPhase::Ended => gpui::TouchPhase::Ended,
            _ => gpui::TouchPhase::Moved,
        },
        timestamp: Some(FRAME * frame),
        ..gpui::ScrollEvent::default()
    };
    visual.simulate_event(event(0.0, gpui::ScrollPhase::Began, 0));
    for step in 0..steps {
        visual.simulate_event(event(dx, gpui::ScrollPhase::Changed, step as u32 + 1));
    }
    visual.simulate_event(event(0.0, gpui::ScrollPhase::Ended, steps as u32 + 1));
    visual.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn a_tab_swipe_on_the_address_field_goes_through_the_new_tab_bar(cx: &mut TestAppContext) {
    for (placement, selector) in [("toolbar", "toolbar"), ("sidebar", "arc-address")] {
        let browser = Browser::open(cx);
        browser.new_tab(cx, "https://first.test/");
        let previous = browser.new_tab(cx, "https://previous.test/");
        let current = browser.new_tab(cx, "https://current.test/");
        settings(
            &browser,
            cx,
            SettingsPatch::new().set("addressBar", placement),
        );
        open_new_tab_bar(&browser, cx);
        assert_ne!(browser.active(), previous);

        swipe_over(&browser, cx, selector, STEP, 2);

        assert_eq!(
            browser.active(),
            previous,
            "{placement}: the swipe switched tabs"
        );
        assert_ne!(browser.active(), current);
        assert!(
            !browser.view(cx, |view| view.panel().is_open()),
            "{placement}: the swipe dismissed the bar"
        );
    }
}

#[gpui::test]
fn a_profile_swipe_on_the_sidebar_goes_through_the_new_tab_bar(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://home.test/");
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work: ProfileId = browser
        .state()
        .profile_order
        .iter()
        .find(|p| **p != home)
        .cloned()
        .expect("the work profile");
    browser.redraw(cx);
    browser.settle_rows(cx);
    open_new_tab_bar(&browser, cx);

    swipe_over(&browser, cx, "sidebar", -STEP, 16);
    browser.settle_rows(cx);

    let shown = browser.profile();
    assert_eq!(shown, work, "the swipe switched profiles");
    assert!(
        !browser.view(cx, |view| view.panel().is_open()),
        "the swipe dismissed the bar"
    );
}
