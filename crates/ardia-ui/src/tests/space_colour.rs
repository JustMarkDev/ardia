use std::time::Duration;

use ardia_state::{Action, ProfileId};
use gpui::{Modifiers, TestAppContext};

use super::support::Browser;
use crate::sidebar::motion_clock;

struct Trace {
    from: gpui::Rgba,
    to: gpui::Rgba,
    seen: Vec<gpui::Rgba>,
}

fn top(browser: &Browser, cx: &mut TestAppContext) -> gpui::Rgba {
    browser.view(cx, |view| {
        view.backdrop
            .shown()
            .map(|spec| spec.top)
            .expect("a backdrop")
    })
}

fn three_profiles(cx: &mut TestAppContext) -> (Browser, Vec<ProfileId>) {
    let browser = Browser::open(cx);
    for (name, color) in [
        ("Work", ardia_theme::ProfileColor::Green),
        ("School", ardia_theme::ProfileColor::Orange),
    ] {
        browser.create_profile(cx, name, Some(color));
    }
    let order = browser.state().profile_order.to_vec();
    motion_clock::step_by_hand();
    browser.redraw(cx);
    settle(&browser, cx);
    (browser, order)
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..90 {
        motion_clock::advance(Duration::from_millis(16));
        browser.redraw(cx);
    }
}

fn film(
    browser: &Browser,
    cx: &mut TestAppContext,
    switch: impl FnOnce(&Browser, &mut TestAppContext),
) -> Trace {
    let from = top(browser, cx);
    switch(browser, cx);
    let mut seen = Vec::new();
    for _ in 0..40 {
        browser.redraw(cx);
        seen.push(top(browser, cx));
        motion_clock::advance(Duration::from_millis(16));
    }
    settle(browser, cx);
    Trace {
        from,
        to: top(browser, cx),
        seen,
    }
}

fn distance(a: gpui::Rgba, b: gpui::Rgba) -> f32 {
    (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() + (a.a - b.a).abs()
}

fn assert_cross_fades(trace: &Trace, how: &str) {
    let span = distance(trace.from, trace.to);
    assert!(
        span > 0.02,
        "{how}: the two profiles have different colours"
    );
    let extent = trace
        .seen
        .iter()
        .map(|c| distance(trace.from, *c))
        .fold(span, f32::max);
    let biggest_step = trace
        .seen
        .windows(2)
        .map(|pair| distance(pair[0], pair[1]))
        .chain(trace.seen.first().map(|first| distance(trace.from, *first)))
        .fold(0.0, f32::max);
    let between = trace
        .seen
        .iter()
        .filter(|c| distance(**c, trace.from) > span * 0.1 && distance(**c, trace.to) > span * 0.1)
        .count();
    assert!(
        between >= 4 && biggest_step < extent * 0.75,
        "{how}: the window colour cross-fades over several frames instead of jumping \
         (frames in between {between}, biggest step {biggest_step:.3} of {extent:.3})"
    );
}

#[gpui::test]
fn a_profile_shortcut_cross_fades_the_window_colour(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let next = order[1].clone();
    let trace = film(&browser, cx, |browser, cx| {
        browser.switch_profile(cx, &next);
    });
    motion_clock::run_freely();
    assert_cross_fades(&trace, "shortcut");
}

#[gpui::test]
fn clicking_a_far_profile_dot_fades_through_each_profile_it_passes(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let (first, middle, far) = (order[0].clone(), order[1].clone(), order[2].clone());
    let switch_to = |profile: &ProfileId, cx: &mut TestAppContext| {
        browser.switch_profile(cx, profile);
        settle(&browser, cx);
    };
    switch_to(&middle, cx);
    let middle_colour = top(&browser, cx);
    switch_to(&first, cx);
    let selector: &'static str = Box::leak(format!("profile-dot:{far}").into_boxed_str());
    let dot = browser.drawn(cx, selector);
    let trace = film(&browser, cx, |browser, cx| {
        let mut visual = browser.visual(cx);
        visual.simulate_click(dot.center(), Modifiers::none());
    });
    motion_clock::run_freely();
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .map(|w| w.profile_id.clone()),
        Some(far)
    );
    assert_cross_fades(&trace, "dot click");
    let closest = trace
        .seen
        .iter()
        .map(|c| distance(*c, middle_colour))
        .fold(f32::MAX, f32::min);
    assert!(
        closest < distance(trace.from, middle_colour) * 0.25,
        "on the way to the far profile the window shows the middle profile's colour, as the old \
         ProfileTint stack did (closest {closest:.3})"
    );
    assert!(
        distance(trace.seen[0], trace.from) < distance(trace.from, middle_colour) * 0.5,
        "the fade starts from the profile it left, not from the middle profile"
    );
}

fn pages_seen(
    browser: &Browser,
    cx: &mut TestAppContext,
    switch: impl FnOnce(&Browser, &mut TestAppContext),
) -> Vec<f32> {
    switch(browser, cx);
    let mut seen = Vec::new();
    for _ in 0..40 {
        browser.redraw(cx);
        seen.extend(crate::sidebar::pager::pager_position(
            browser.window.as_str(),
            motion_clock::now(),
        ));
        motion_clock::advance(Duration::from_millis(16));
    }
    settle(browser, cx);
    seen
}

fn profile_switch_keys(browser: &Browser, profile: &ProfileId) -> String {
    let command = format!("switchProfile:{profile}");
    let shortcut = browser
        .state()
        .shortcut_map(ardia_state::shortcuts::Platform::current())
        .primary(&command)
        .copied()
        .expect("a profile shortcut");
    crate::keybindings::keystroke(&shortcut).expect("a gpui keystroke")
}

#[gpui::test]
fn a_profile_shortcut_slides_the_sidebar_to_the_profiles_page(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let keys = profile_switch_keys(&browser, &order[1]);
    let seen = pages_seen(&browser, cx, |browser, cx| browser.keys(cx, &keys));
    motion_clock::run_freely();
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .map(|w| w.profile_id.clone()),
        Some(order[1].clone())
    );
    let between = seen.iter().filter(|p| **p > 0.1 && **p < 0.9).count();
    assert!(
        between >= 4,
        "the sidebar slides from the first page to the second over several frames (seen {seen:?})"
    );
}

#[gpui::test]
fn with_reduced_motion_a_profile_shortcut_shows_the_page_at_once(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let keys = profile_switch_keys(&browser, &order[1]);
    let seen = pages_seen(&browser, cx, |browser, cx| browser.keys(cx, &keys));
    motion_clock::run_freely();
    assert_eq!(
        browser
            .state()
            .window(browser.window.as_str())
            .map(|w| w.profile_id.clone()),
        Some(order[1].clone())
    );
    assert!(seen.is_empty(), "the sidebar doesn't slide (seen {seen:?})");
}

#[gpui::test]
fn the_window_losing_key_mid_switch_keeps_the_profile_cross_fade_running(cx: &mut TestAppContext) {
    let (browser, order) = three_profiles(cx);
    let theme: std::sync::Arc<ardia_theme::ProfileTheme> = std::sync::Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 135, "grain": 0.6, "intensity": 1, "mode": "dark", "texture": "grain",
            "translucency": 0,
            "stops": [
                {"color": {"a": 1, "r": 0.47, "g": 0.22, "b": 0.45}, "x": 0.1, "y": 0.5},
                {"color": {"a": 1, "r": 0.1, "g": 0.45, "b": 0.42}, "x": 0.9, "y": 0.5}
            ]
        }))
        .expect("a profile theme"),
    );
    browser.act(
        cx,
        Action::UpdateProfile {
            profile: order[1].clone(),
            patch: ardia_state::actions::ProfilePatch {
                theme: Some(Some(theme)),
                ..Default::default()
            },
        },
    );
    browser.toggle_sidebar(cx);
    settle(&browser, cx);
    browser.switch_profile(cx, &order[1]);
    for _ in 0..3 {
        browser.redraw(cx);
        motion_clock::advance(Duration::from_millis(16));
    }
    let (key_shown, key_target) = browser.view(cx, |view| {
        (
            view.backdrop.shown().copied(),
            view.backdrop.target().copied(),
        )
    });
    assert_ne!(key_shown, key_target, "the switch is still cross-fading");
    browser.visual(cx).deactivate_window();
    browser.redraw(cx);
    let (shown, target) = browser.view(cx, |view| {
        (
            view.backdrop.shown().copied(),
            view.backdrop.target().copied(),
        )
    });
    assert_ne!(
        target, key_target,
        "leaving key restyles the custom theme's backdrop"
    );
    assert_ne!(
        shown, target,
        "the profile cross-fade keeps running toward the restyled look instead of snapping to it"
    );
    settle(&browser, cx);
    let (shown, target) = browser.view(cx, |view| {
        (
            view.backdrop.shown().copied(),
            view.backdrop.target().copied(),
        )
    });
    assert_eq!(shown, target, "the fade still settles on the restyled look");
    motion_clock::run_freely();
}
