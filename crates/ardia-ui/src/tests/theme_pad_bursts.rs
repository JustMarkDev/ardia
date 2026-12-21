use std::sync::Arc;

use ardia_state::ProfileId;
use ardia_theme::ThemeLook;
use ardia_theme::profile_theme::stop_lightness;
use gpui::accesskit::{Action as A11yAction, NodeId, Role};
use gpui::{Modifiers, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px};

use super::support::{Browser, settings_window};
use crate::UiHost;
use crate::theme_editor::preset_starting_theme;

fn open_settings_pad(browser: &Browser, cx: &mut TestAppContext) -> VisualTestContext {
    let shared: Arc<dyn UiHost> = browser.host.clone();
    let handle = settings_window(cx, shared);
    cx.run_until_parked();
    let mut visual = VisualTestContext::from_window(handle.into(), cx);
    visual.update(|window, _| window.activate_window());
    let pane = visual
        .debug_bounds("settings-pane:Profiles")
        .expect("the Profiles pane is listed");
    visual.simulate_click(pane.center(), Modifiers::none());
    visual.run_until_parked();
    let content = visual
        .debug_bounds("settings-card")
        .expect("the settings card");
    visual.simulate_event(ScrollEvent {
        position: content.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-450.))),
        ..ScrollEvent::default()
    });
    visual.run_until_parked();
    visual
}

fn node(visual: &mut VisualTestContext, role: Role, label: &str) -> NodeId {
    visual.update(|window, cx| {
        window.activate_a11y_for_tests();
        window.refresh();
        cx.refresh_windows();
    });
    visual.run_until_parked();
    let tree = visual
        .update(|window, _| window.a11y_tree_for_tests())
        .expect("an accessibility tree once assistive technology is active");
    tree.nodes
        .iter()
        .find(|(_, data)| data.role() == role && data.label() == Some(label))
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("the {role:?} {label:?} is spoken"))
}

fn within_one_frame(visual: &mut VisualTestContext, actions: &[(NodeId, A11yAction)]) {
    visual.update(|window, cx| {
        for (target, action) in actions {
            window.perform_a11y_action_for_tests(*target, *action, cx);
        }
    });
    visual.run_until_parked();
}

fn live_look(browser: &Browser, profile: &ProfileId) -> ThemeLook {
    let state = browser.state();
    let profile = state.profile(profile.as_str()).expect("the profile");
    profile.theme.as_deref().map_or_else(
        || preset_starting_theme(profile.color.preset().spec().swatch).look,
        |theme| theme.look.clone(),
    )
}

fn hue(look: &ThemeLook, index: usize) -> f64 {
    let stop = look.stops[index];
    (stop.y - 0.5)
        .atan2(stop.x - 0.5)
        .to_degrees()
        .rem_euclid(360.)
}

#[gpui::test]
fn intensity_steps_delivered_inside_one_frame_all_land(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_pad(&browser, cx);
    let before = live_look(&browser, &profile).intensity;
    let intensity = node(&mut visual, Role::Slider, "Intensity");

    within_one_frame(
        &mut visual,
        &[
            (intensity, A11yAction::Increment),
            (intensity, A11yAction::Increment),
            (intensity, A11yAction::Increment),
        ],
    );

    let after = live_look(&browser, &profile).intensity;
    assert!(
        (after - (before + 0.15)).abs() < 1e-9,
        "three steps before the next frame move intensity three notches: {before} -> {after}"
    );
}

#[gpui::test]
fn a_hue_step_right_after_adding_a_color_keeps_the_new_color(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_pad(&browser, cx);
    let before = live_look(&browser, &profile);
    assert_eq!(before.stops.len(), 1);
    let add = node(&mut visual, Role::Button, "Add Color");
    let first = node(&mut visual, Role::Slider, "Color 1");

    within_one_frame(
        &mut visual,
        &[(add, A11yAction::Click), (first, A11yAction::Increment)],
    );

    let after = live_look(&browser, &profile);
    assert_eq!(
        after.stops.len(),
        2,
        "stepping the main color before the next frame keeps the color just added"
    );
    let turned = (hue(&after, 0) - hue(&before, 0)).rem_euclid(360.);
    assert!(
        (turned - 5.).abs() < 1e-6,
        "the step still turns the main color by one notch: {turned}"
    );
    assert!(
        (stop_lightness(&after.stops[0]) - stop_lightness(&before.stops[0])).abs() < 1e-6,
        "a hue step keeps the main color's lightness"
    );
}

#[gpui::test]
fn lightness_and_grain_steps_inside_one_frame_compose(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    let profile = browser.state().profile_order[0].clone();
    let mut visual = open_settings_pad(&browser, cx);
    let before = live_look(&browser, &profile);
    let first = node(&mut visual, Role::Slider, "Color 1");
    let grain = node(&mut visual, Role::Slider, "Grain");

    within_one_frame(
        &mut visual,
        &[
            (grain, A11yAction::Increment),
            (first, A11yAction::Increment),
            (grain, A11yAction::Increment),
        ],
    );

    let after = live_look(&browser, &profile);
    assert!(
        (after.grain - (before.grain + 0.1)).abs() < 1e-9,
        "both grain steps land around a color step: {} -> {}",
        before.grain,
        after.grain
    );
    let turned = (hue(&after, 0) - hue(&before, 0)).rem_euclid(360.);
    assert!(
        (turned - 5.).abs() < 1e-6,
        "the color step between them is kept: {turned}"
    );
}
