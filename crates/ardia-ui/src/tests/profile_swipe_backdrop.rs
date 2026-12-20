use std::sync::Arc;
use std::time::Duration;

use ardia_state::model::TabLayout;
use ardia_state::settings::SettingsPatch;
use ardia_state::{Action, ProfileId};
use gpui::{
    BackdropGradient, BackdropGradients, BackdropLayerSpec, Modifiers, Rgba, TestAppContext,
};

use super::support::{Browser, MacGlass, swipe_event};
use crate::sidebar::{motion_clock, pager};

const HELD_AT: [f32; 3] = [0.25, 0.5, 0.75];

#[derive(Clone, Copy, Debug)]
enum Material {
    LiquidGlass,
    Vibrancy,
    Raster,
}

#[derive(Clone, Copy, Debug)]
enum Strip {
    Sidebar,
    Top,
}

#[derive(Clone, Copy, Debug)]
enum Themes {
    BothGradients,
    ColourToGradient,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    material: Material,
    strip: Strip,
    appearance: &'static str,
    themes: Themes,
}

struct HandClock;

impl Drop for HandClock {
    fn drop(&mut self) {
        motion_clock::run_freely();
    }
}

type Shown = (BackdropLayerSpec, BackdropGradients);

struct Held {
    position: f32,
    fraction: f32,
    shown: Shown,
}

fn gradient_theme(first: [f32; 3], second: [f32; 3], mode: &str) -> Arc<ardia_theme::ProfileTheme> {
    let colour = |[r, g, b]: [f32; 3]| serde_json::json!({"a": 1, "r": r, "g": g, "b": b});
    Arc::new(
        serde_json::from_value(serde_json::json!({
            "angle": 30, "grain": 0, "intensity": 0.8, "mode": mode, "texture": "grain", "translucency": 1,
            "stops": [
                {"color": colour(first), "x": 0.2, "y": 0.3},
                {"color": colour(second), "x": 0.8, "y": 0.7}
            ]
        }))
        .expect("a profile theme"),
    )
}

fn theme_profile(
    browser: &Browser,
    cx: &mut TestAppContext,
    profile: &ProfileId,
    theme: Arc<ardia_theme::ProfileTheme>,
) {
    browser.act(
        cx,
        Action::UpdateProfile {
            profile: profile.clone(),
            patch: ardia_state::actions::ProfilePatch {
                theme: Some(Some(theme)),
                ..Default::default()
            },
        },
    );
}

fn open(case: Case, cx: &mut TestAppContext) -> (Browser, ProfileId, ProfileId) {
    let browser = Browser::open(cx);
    browser.act(
        cx,
        Action::UpdateSettings {
            patch: SettingsPatch::new().set("appearance", case.appearance),
            from_sync: false,
        },
    );
    let home = browser.profile();
    browser.create_profile(cx, "Work", Some(ardia_theme::ProfileColor::Green));
    let work = browser
        .state()
        .profile_order
        .iter()
        .find(|profile| **profile != home)
        .cloned()
        .expect("the work profile");
    let mode = case.appearance;
    if matches!(case.themes, Themes::BothGradients) {
        theme_profile(
            &browser,
            cx,
            &home,
            gradient_theme([0.15, 0.35, 0.95], [0.30, 0.80, 0.95], mode),
        );
    }
    theme_profile(
        &browser,
        cx,
        &work,
        gradient_theme([0.95, 0.45, 0.10], [0.90, 0.15, 0.40], mode),
    );
    if matches!(case.strip, Strip::Top) {
        browser.set_tab_layout(cx, TabLayout::Top);
    }
    let mut visual = browser.visual(cx);
    match case.material {
        Material::LiquidGlass => visual.composite_mac_glass(true),
        Material::Vibrancy => visual.composite_mac_glass(false),
        Material::Raster => {
            visual.set_composites_liquid_glass(false);
            visual.set_composites_visual_effects(false);
        }
    }
    settle(&browser, cx);
    (browser, home, work)
}

fn settle(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..120 {
        motion_clock::advance(Duration::from_millis(16));
        browser.redraw(cx);
    }
}

fn shown(browser: &Browser, cx: &mut TestAppContext) -> Shown {
    browser.view(cx, |view| {
        (
            *view.backdrop.shown().expect("a backdrop on screen"),
            view.backdrop
                .gradients_shown()
                .expect("gradients on screen"),
        )
    })
}

fn position(browser: &Browser) -> f32 {
    pager::pager_position(browser.window.as_str(), motion_clock::now()).unwrap_or(0.0)
}

fn swipe_through(case: Case, browser: &Browser, cx: &mut TestAppContext) -> Vec<Held> {
    let surface = match case.strip {
        Strip::Sidebar => "sidebar",
        Strip::Top => "tab-strip",
    };
    let at = browser.drawn(cx, surface).center();
    let order = browser.state().profile_order.to_vec();
    let mut visual = browser.visual(cx);
    visual.simulate_mouse_move(at, None, Modifiers::none());
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Began));
    let mut held = Vec::new();
    for target in HELD_AT {
        for _ in 0..400 {
            if position(browser) >= target {
                break;
            }
            visual.simulate_event(swipe_event(at, -2.0, gpui::ScrollPhase::Changed));
            visual.run_until_parked();
            browser.redraw(cx);
        }
        browser.redraw(cx);
        let position = position(browser);
        assert!(
            pager::with_pager(browser.window.as_str(), |pager| pager.tracking()),
            "{case:?}: the swipe is still held at {target}"
        );
        let (_, _, fraction) =
            pager::tint_between(&order, position).expect("two pages either side");
        held.push(Held {
            position,
            fraction,
            shown: shown(browser, cx),
        });
    }
    visual.simulate_event(swipe_event(at, 0.0, gpui::ScrollPhase::Ended));
    visual.run_until_parked();
    browser.redraw(cx);
    settle(browser, cx);
    held
}

fn rgba(colour: Rgba) -> [f32; 4] {
    [colour.r, colour.g, colour.b, colour.a]
}

fn sample(gradient: &BackdropGradient, at: f32) -> Rgba {
    let colours = gradient.colors();
    let locations = gradient.locations();
    let Some(first) = colours.first() else {
        return Rgba::default();
    };
    if at <= locations[0] {
        return *first;
    }
    for index in 1..colours.len() {
        if at <= locations[index] {
            let span = (locations[index] - locations[index - 1]).max(f32::EPSILON);
            let t = (at - locations[index - 1]) / span;
            let (a, b) = (colours[index - 1], colours[index]);
            return Rgba {
                r: a.r + (b.r - a.r) * t,
                g: a.g + (b.g - a.g) * t,
                b: a.b + (b.b - a.b) * t,
                a: a.a + (b.a - a.a) * t,
            };
        }
    }
    *colours.last().unwrap_or(first)
}

fn fingerprint((spec, gradients): &Shown) -> Vec<f32> {
    let mut out: Vec<f32> = [spec.base_tint, spec.top, spec.mid, spec.bottom]
        .into_iter()
        .flat_map(rgba)
        .collect();
    for gradient in [gradients.base, gradients.overlay] {
        for at in [0.0, 0.5, 1.0] {
            let colour = gradient.map_or(Rgba::default(), |gradient| sample(&gradient, at));
            let weight = colour.a * gradients.opacity;
            out.extend([
                colour.r * weight,
                colour.g * weight,
                colour.b * weight,
                weight,
            ]);
        }
    }
    out
}

fn distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        .sqrt()
}

fn progress(from: &[f32], to: &[f32], seen: &[f32]) -> f32 {
    let span: f32 = from.iter().zip(to).map(|(a, b)| (b - a) * (b - a)).sum();
    from.iter()
        .zip(to)
        .zip(seen)
        .map(|((a, b), s)| (s - a) * (b - a))
        .sum::<f32>()
        / span
}

fn assert_blends_through_the_swipe(case: Case, cx: &mut TestAppContext) {
    motion_clock::step_by_hand();
    let _clock = HandClock;
    let (browser, home, work) = open(case, cx);
    let from = shown(&browser, cx);
    let held = swipe_through(case, &browser, cx);
    assert_eq!(browser.profile(), work, "{case:?}: the swipe lands on Work");
    assert_ne!(home, work);
    let to = shown(&browser, cx);
    let (viewport, color_managed) = browser.update(cx, |_, window, _| {
        let size = window.viewport_size();
        (
            [f32::from(size.width), f32::from(size.height)],
            window.composites_visual_effects(),
        )
    });
    let (start, end) = (fingerprint(&from), fingerprint(&to));
    let span = distance(&start, &end);
    assert!(
        span > 0.2,
        "{case:?}: the two profiles look different ({span})"
    );
    let mut last = 0.0;
    for (index, step) in held.iter().enumerate() {
        let seen = fingerprint(&step.shown);
        let moved = progress(&start, &end, &seen);
        let expected = fingerprint(&crate::window::backdrop::blend_looks(
            (&from.0, &from.1),
            (&to.0, &to.1),
            step.fraction,
            viewport,
            color_managed,
        ));
        let target = HELD_AT[index];
        assert!(
            (step.fraction - target).abs() < 0.1,
            "{case:?}: the pager held near {target} (at {}, fraction {})",
            step.position,
            step.fraction
        );
        assert!(
            moved > 0.05 && moved < 0.95,
            "{case:?}: at {target} the backdrop is between the two profiles, not stuck on one \
             (progress {moved:.3})"
        );
        assert!(
            distance(&seen, &expected) < span * 0.1,
            "{case:?}: at {target} the window shows the blend of both profiles' looks \
             (off by {:.3} of {span:.3})",
            distance(&seen, &expected)
        );
        assert!(
            moved > last + 0.05,
            "{case:?}: the blend keeps moving toward Work as the swipe does \
             ({last:.3} then {moved:.3})"
        );
        last = moved;
    }
}

macro_rules! blend_case {
    ($name:ident, $material:ident, $strip:ident, $appearance:literal, $themes:ident) => {
        #[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            assert_blends_through_the_swipe(
                Case {
                    material: Material::$material,
                    strip: Strip::$strip,
                    appearance: $appearance,
                    themes: Themes::$themes,
                },
                cx,
            );
        }
    };
}

blend_case!(
    glass_sidebar_light_gradients,
    LiquidGlass,
    Sidebar,
    "light",
    BothGradients
);
blend_case!(
    glass_sidebar_dark_colour,
    LiquidGlass,
    Sidebar,
    "dark",
    ColourToGradient
);
blend_case!(
    glass_top_strip_light_colour,
    LiquidGlass,
    Top,
    "light",
    ColourToGradient
);
blend_case!(
    glass_top_strip_dark_gradients,
    LiquidGlass,
    Top,
    "dark",
    BothGradients
);
blend_case!(
    vibrancy_sidebar_dark_gradients,
    Vibrancy,
    Sidebar,
    "dark",
    BothGradients
);
blend_case!(
    vibrancy_sidebar_light_colour,
    Vibrancy,
    Sidebar,
    "light",
    ColourToGradient
);
blend_case!(
    vibrancy_top_strip_light_gradients,
    Vibrancy,
    Top,
    "light",
    BothGradients
);
blend_case!(
    vibrancy_top_strip_dark_colour,
    Vibrancy,
    Top,
    "dark",
    ColourToGradient
);
blend_case!(
    raster_sidebar_light_gradients,
    Raster,
    Sidebar,
    "light",
    BothGradients
);
blend_case!(
    raster_sidebar_dark_colour,
    Raster,
    Sidebar,
    "dark",
    ColourToGradient
);
blend_case!(
    raster_top_strip_dark_gradients,
    Raster,
    Top,
    "dark",
    BothGradients
);
blend_case!(
    raster_top_strip_light_colour,
    Raster,
    Top,
    "light",
    ColourToGradient
);
