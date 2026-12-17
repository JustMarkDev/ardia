use std::collections::HashSet;

use ardia_state::Action;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, TestAppContext};

use super::support::MacGlass;
use super::support::{Browser, InWindow, near};

#[derive(Debug)]
struct Material {
    glass: Vec<(f32, Vec<f32>)>,
    opacity: f32,
    paths: usize,
    fill: bool,
    composited: Vec<f32>,
}

fn same_frame(scaled: Bounds<gpui::ScaledPixels>, scale: f32, panel: Bounds<Pixels>) -> bool {
    near(scaled.origin.x.0 / scale, f32::from(panel.origin.x))
        && near(scaled.origin.y.0 / scale, f32::from(panel.origin.y))
        && near(scaled.size.width.0 / scale, f32::from(panel.size.width))
        && near(scaled.size.height.0 / scale, f32::from(panel.size.height))
}

fn peek_at(browser: &Browser, cx: &mut TestAppContext, shown: f32) -> Material {
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(shown);
    });
    browser.redraw(cx);
    let panel = browser.drawn(cx, "peek-sidebar");
    let fill = browser.bounds(cx, "peek-sidebar-fill").is_some();
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let attached: HashSet<_> = scene.attached_native_views().map(|view| view.id).collect();
        let composited = scene.composited_groups();
        let glass = scene
            .visual_effect_regions
            .iter()
            .filter(|region| same_frame(region.bounds, scale, panel))
            .map(|region| {
                let grouped = composited
                    .iter()
                    .find(|group| group.effects.contains(&region.id));
                let cutouts = match grouped {
                    Some(group) => scene.groups[group.index]
                        .content
                        .borrow()
                        .native_views
                        .iter()
                        .filter(|view| !attached.contains(&view.id))
                        .map(|view| view.opacity * group.alpha)
                        .collect(),
                    None => scene
                        .native_views
                        .iter()
                        .filter(|view| !attached.contains(&view.id) && view.order == region.order)
                        .map(|view| view.opacity)
                        .collect(),
                };
                (region.alpha, cutouts)
            })
            .collect();
        let border = |quads: &[gpui::Quad], alpha: f32| {
            quads
                .iter()
                .filter(|quad| {
                    same_frame(quad.bounds, scale, panel) && quad.border_widths.left.0 > 0.0
                })
                .map(|quad| quad.border_color.a * alpha)
                .fold(0.0, f32::max)
        };
        let opacity = scene
            .groups
            .iter()
            .map(|group| border(&group.content.borrow().quads, group.alpha))
            .fold(border(&scene.quads, 1.0), f32::max);
        let paths = scene.paths.len()
            + scene
                .groups
                .iter()
                .map(|group| group.content.borrow().paths.len())
                .sum::<usize>();
        Material {
            glass,
            opacity,
            paths,
            fill,
            composited: composited.iter().map(|group| group.alpha).collect(),
        }
    })
}

#[gpui::test]
fn the_hover_sidebar_fades_as_native_glass_and_rests_on_it(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.visual(cx).set_composites_visual_effects(true);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(cx, SettingsPatch::new().set("glassTintAmount", 0.5));
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);

    let rest = peek_at(&browser, cx, 1.0);
    let [(own, rest_cutouts)] = rest.glass.as_slice() else {
        panic!("the panel at rest shows one native glass region: {rest:?}");
    };
    assert!(!rest.fill, "{rest:?}");
    assert!(
        rest.composited.is_empty(),
        "a panel at rest needs no layer of its own: {rest:?}"
    );
    assert!(rest.opacity > 0.0, "{rest:?}");
    assert!(
        !rest_cutouts.is_empty() && rest_cutouts.iter().all(|cut| (cut - own).abs() < 1e-4),
        "{rest:?}"
    );

    for shown in [0.05, 0.2, 0.6, 0.95, 0.998] {
        let frame = peek_at(&browser, cx, shown);
        assert!(
            !frame.fill,
            "a fading panel at {shown} paints no fill: {frame:?}"
        );
        let [(alpha, cutouts)] = frame.glass.as_slice() else {
            panic!("a fading panel at {shown} stays one native glass region: {frame:?}");
        };
        let opacity = frame.opacity / rest.opacity;
        assert!(
            opacity > 0.0 && opacity < 1.0 - 1e-4,
            "the panel at {shown} is fading: {frame:?}"
        );
        assert!(
            matches!(frame.composited.as_slice(), [group] if (group - opacity).abs() < 1e-3),
            "the fading panel at {shown} composites its glass and rows as one layer: {frame:?}"
        );
        assert!(
            (alpha - own * opacity).abs() < 1e-3,
            "the glass at {shown} fades with its panel: alpha {alpha}, own {own}, opacity {opacity}"
        );
        assert!(
            !cutouts.is_empty() && cutouts.iter().all(|cut| (cut - alpha).abs() < 1e-4),
            "its cutouts erase only the glass's share at {shown}: {frame:?}"
        );
        assert!(
            frame.paths <= rest.paths,
            "no frost is painted over the panel at {shown}: {frame:?}"
        );
    }
}

fn pinned_glass_at(browser: &Browser, cx: &mut TestAppContext, shown: f32) -> Vec<f32> {
    browser.update(cx, |view, window, cx| {
        view.handle(crate::msg::Msg::EdgeHover(true), window, cx);
        view.peek.snap(shown);
    });
    browser.redraw(cx);
    let panel = browser.drawn(cx, "peek-sidebar");
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let panel = panel.scale(scale);
        let mut alphas = scene
            .liquid_glass_regions
            .iter()
            .filter(|region| {
                region.bounds.left() >= panel.left()
                    && region.bounds.right() <= panel.right()
                    && region.bounds.top() >= panel.top()
                    && region.bounds.bottom() <= panel.bottom()
            })
            .map(|region| region.alpha)
            .collect::<Vec<_>>();
        alphas.sort_by(f32::total_cmp);
        alphas
    })
}

#[gpui::test]
fn the_hover_sidebars_pinned_tiles_stay_native_glass_while_it_fades(cx: &mut TestAppContext) {
    let browser = Browser::open(cx);
    browser.visual(cx).composite_mac_glass(true);
    crate::look::note_liquid_glass_available(true);
    browser.patch(cx, SettingsPatch::new().set("glassTintAmount", 0.5));
    for url in ["https://example.org/", "https://example.net/"] {
        let tab = browser.new_tab(cx, url);
        browser.act(
            cx,
            Action::SetPin {
                tab,
                pin: Some(ardia_state::model::TabPin::Tile { folder: None }),
            },
        );
    }
    browser.settle_rows(cx);
    browser.keys(cx, "cmd-s");
    browser.update(cx, |view, _, _| view.snap_dock(0.0));
    browser.redraw(cx);

    let rest = pinned_glass_at(&browser, cx, 1.0);
    assert!(
        rest.len() >= 2,
        "each pinned tile on the resting panel is native glass: {rest:?}"
    );
    for shown in [0.95, 0.998] {
        let frame = pinned_glass_at(&browser, cx, shown);
        assert_eq!(
            frame.len(),
            rest.len(),
            "every pinned tile stays native glass while the panel fades at {shown}: {frame:?}"
        );
        assert!(
            frame
                .iter()
                .zip(&rest)
                .all(|(fading, resting)| *fading > 0.0 && fading < resting),
            "the pinned tiles fade with the panel at {shown}: {frame:?} from {rest:?}"
        );
    }
}
