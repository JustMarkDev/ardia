use ardia_state::Action;
use ardia_theme::ProfileColor;
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, VisualTestContext, WindowHandle, point, px};

use super::little_ardia_counts::little_ardia;
use super::support::OpenWindow;
use crate::host::{UiHost as _, WindowCorner};
use crate::little_ardia::LittleArdiaWindowView;
use crate::mock::MockUiHost;

const TRAILING_CONTROLS: [&str; 3] = ["little-copy", "little-open", "little-profile"];
const MAC_RESIZE_CORNER: f32 = 16.0;

fn little_with_profiles(
    cx: &mut TestAppContext,
    corner: Option<WindowCorner>,
    profiles: usize,
) -> WindowHandle<LittleArdiaWindowView> {
    let host = MockUiHost::fresh();
    host.set_window_corner(corner);
    for index in 1..profiles {
        host.store()
            .dispatch(Action::CreateProfile {
                name: format!("Profile {index}"),
                color: Some(ProfileColor::Blue),
                icon: None,
            })
            .expect("another profile");
    }
    little_ardia(cx, &host, false).0
}

fn resize_corner(visual: &mut VisualTestContext, side: f32) -> Bounds<Pixels> {
    let width = visual.update(|window, _| window.viewport_size().width);
    Bounds::new(
        point(width - px(side), px(0.)),
        gpui::size(px(side), px(side)),
    )
}

#[gpui::test]
fn little_ardia_trailing_controls_stay_clear_of_the_window_resize_corner(cx: &mut TestAppContext) {
    for radius in [10.0, MAC_RESIZE_CORNER, 26.0] {
        for profiles in [1, 2] {
            let handle = little_with_profiles(cx, Some(WindowCorner::same(radius)), profiles);
            let mut visual = VisualTestContext::from_window(handle.into(), cx);
            visual.run_until_parked();
            let corner = resize_corner(&mut visual, radius);
            let mut seen = 0;
            for selector in TRAILING_CONTROLS {
                let Some(bounds) = visual.debug_bounds(selector) else {
                    continue;
                };
                seen += 1;
                assert!(
                    !bounds.intersects(&corner),
                    "{selector} at {bounds:?} reaches into the {radius} pt resize corner {corner:?} with {profiles} profile(s), so a press there resizes the window instead of clicking"
                );
            }
            assert_eq!(
                visual.debug_bounds("little-profile").is_some(),
                profiles > 1,
                "the profile button shows only with more than one profile"
            );
            assert_eq!(seen, 1 + profiles, "radius {radius}");
        }
    }
}

#[gpui::test]
fn a_square_little_ardia_window_keeps_its_card_inset_trailing_edge(cx: &mut TestAppContext) {
    let handle = little_with_profiles(cx, Some(WindowCorner::same(0.0)), 2);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let width = visual.update(|window, _| window.viewport_size().width);
    let profile = visual
        .debug_bounds("little-profile")
        .expect("profile button");
    assert_eq!(
        width - profile.right(),
        px(crate::little_ardia::small_chrome::SMALL_INSET)
    );
}

#[gpui::test]
fn every_hovered_corner_of_the_little_profile_button_opens_the_profile_menu(
    cx: &mut TestAppContext,
) {
    let handle = little_with_profiles(cx, Some(WindowCorner::same(MAC_RESIZE_CORNER)), 2);
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.run_until_parked();
    let corner = resize_corner(&mut visual, MAC_RESIZE_CORNER);
    let button = visual
        .debug_bounds("little-profile")
        .expect("profile button");
    let inner = px(1.);
    for at in [
        point(button.right() - inner, button.top() + inner),
        point(button.left() + inner, button.top() + inner),
        point(button.right() - inner, button.bottom() - inner),
        point(button.left() + inner, button.bottom() - inner),
    ] {
        assert!(
            !corner.contains(&at),
            "{at:?} lies in the window's resize corner {corner:?}"
        );
        visual.simulate_click(at, Modifiers::none());
        visual.run_until_parked();
        assert!(
            handle.read_view(cx, |view, _| view.menu_open()),
            "a click at {at:?} on the hovered profile button opens the profile menu"
        );
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        assert!(!handle.read_view(cx, |view, _| view.menu_open()));
    }
}
