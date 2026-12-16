use std::time::Duration;

use gpui::{Modifiers, TestAppContext, point};

use super::support::Browser;

fn notch(at: gpui::Point<gpui::Pixels>, dx: f32, dy: f32) -> gpui::ScrollEvent {
    gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(point(dx, dy)),
        touch_phase: gpui::TouchPhase::Moved,
        ..gpui::ScrollEvent::default()
    }
}

fn shown_profile(browser: &Browser) -> usize {
    let state = browser.state();
    let window = state.window(browser.window.as_str()).expect("window");
    state
        .profile_order
        .iter()
        .position(|p| *p == window.profile_id)
        .expect("a profile")
}

#[gpui::test]
fn each_notch_of_a_horizontal_mouse_wheel_turns_one_profile_page(cx: &mut TestAppContext) {
    let sharing = super::page_chrome_counts::sharing_on("profile-wheel");
    crate::sidebar::motion_clock::step_by_hand();
    let browser = Browser::open(cx);
    for name in ["Work", "Home"] {
        browser.act(
            cx,
            ardia_state::Action::CreateProfile {
                name: name.into(),
                color: Some(ardia_theme::ProfileColor::Green),
                icon: None,
            },
        );
    }
    browser.redraw(cx);
    let over = browser.drawn(cx, "sidebar").center();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(over, None, Modifiers::none());
    let mut turn = |dx: f32, dy: f32, wait: Duration| {
        crate::sidebar::motion_clock::advance(wait);
        visual.simulate_event(notch(over, dx, dy));
        visual.run_until_parked();
    };

    turn(-1.0, 0.0, Duration::ZERO);
    assert_eq!(shown_profile(&browser), 1, "one slow notch pages forward");
    turn(-1.0, 0.0, Duration::from_millis(700));
    assert_eq!(
        shown_profile(&browser),
        2,
        "the next slow notch pages again"
    );
    turn(1.0, 0.0, Duration::from_millis(700));
    assert_eq!(
        shown_profile(&browser),
        1,
        "a notch the other way pages back"
    );

    turn(1.0, 0.25, Duration::from_millis(700));
    assert_eq!(
        shown_profile(&browser),
        0,
        "a notch with a little vertical in it still pages"
    );
    turn(0.0, 1.0, Duration::from_millis(700));
    assert_eq!(shown_profile(&browser), 0, "a vertical notch never pages");

    turn(-1.0, 0.0, Duration::from_millis(700));
    for _ in 0..4 {
        turn(-1.0, 0.0, Duration::from_millis(16));
    }
    assert_eq!(
        shown_profile(&browser),
        1,
        "a fast spin turns one page, then cools down"
    );
    crate::sidebar::motion_clock::run_freely();
    let taken = super::page_chrome_counts::taken(&sharing);
    assert_eq!(taken("profile_wheel_line_pages"), 5);
}
