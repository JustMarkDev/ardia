use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use ardia_theme::ProfileColor;
use gpui::{Bounds, Pixels, TestAppContext, px, size};

use super::support::Browser;
use crate::UiHost;

const WIDTHS: [f32; 3] = [240.0, 320.0, 400.0];

fn open_two_profiles(cx: &mut TestAppContext) -> Browser {
    let browser = Browser::open_with(cx, |host| {
        host.dispatch(Action::UpdateSettings {
            patch: SettingsPatch::new()
                .set("sidebarWidth", f64::from(WIDTHS[0]))
                .set("addressBar", "toolbar")
                .set("tabLayout", "sidebar")
                .set("sidebarSide", "left"),
            from_sync: false,
        });
        host.dispatch(Action::CreateProfile {
            name: "Markets".into(),
            color: Some(ProfileColor::Blue),
            icon: None,
        });
    });
    let visual = browser.visual(cx);
    visual.simulate_resize(size(px(1200.0), px(780.0)));
    visual.run_until_parked();
    browser
}

fn resize_sidebar(browser: &Browser, cx: &mut TestAppContext, width: f32) {
    browser.patch(
        cx,
        SettingsPatch::new().set("sidebarWidth", f64::from(width)),
    );
    browser.redraw(cx);
}

fn measure(
    browser: &Browser,
    cx: &mut TestAppContext,
    width: f32,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let name = browser
        .bounds(cx, "profile-indicator")
        .unwrap_or_else(|| panic!("profile name missing at {width} pt"));
    let sidebar = browser
        .bounds(cx, "sidebar")
        .unwrap_or_else(|| panic!("sidebar missing at {width} pt"));
    assert!(
        (f32::from(sidebar.size.width) - width).abs() <= 1.0,
        "the sidebar drew {} pt wide for a {width} pt setting",
        f32::from(sidebar.size.width)
    );
    (name, sidebar)
}

fn centre_x(bounds: Bounds<Pixels>) -> f32 {
    f32::from(bounds.origin.x) + f32::from(bounds.size.width) / 2.0
}

#[gpui::test]
fn in_full_screen_the_profile_name_stays_centred_while_the_sidebar_resizes(
    cx: &mut TestAppContext,
) {
    let browser = open_two_profiles(cx);
    browser.update(cx, |_, window, _| window.toggle_fullscreen());
    cx.run_until_parked();
    browser.redraw(cx);
    assert!(
        browser
            .state()
            .windows
            .get(&browser.window)
            .is_some_and(|window| window.is_full_screen()),
        "the window didn't enter full screen"
    );
    for width in WIDTHS {
        resize_sidebar(&browser, cx, width);
        let (name, sidebar) = measure(&browser, cx, width);
        let off_centre = centre_x(name) - centre_x(sidebar);
        assert!(
            off_centre.abs() <= 1.0,
            "at {width} pt the name's centre is {} pt and the sidebar's {} pt",
            centre_x(name),
            centre_x(sidebar)
        );
    }
}

#[gpui::test]
fn outside_full_screen_the_profile_name_keeps_its_place_right_of_the_traffic_lights(
    cx: &mut TestAppContext,
) {
    let browser = open_two_profiles(cx);
    let mut lefts = Vec::new();
    for width in WIDTHS {
        resize_sidebar(&browser, cx, width);
        let (name, sidebar) = measure(&browser, cx, width);
        lefts.push(f32::from(name.origin.x) - f32::from(sidebar.origin.x));
    }
    assert!(
        lefts.iter().all(|left| (left - lefts[0]).abs() < 0.5),
        "the name moved as the sidebar resized: {lefts:?}"
    );
    assert!(
        lefts[0] >= crate::sidebar::strip_layout::TRAFFIC_LIGHTS_WIDTH,
        "the name starts at {} pt, over the traffic lights",
        lefts[0]
    );
}
