use std::sync::Arc;

use gpui::{
    AppContext, Context, HeadlessAppContext, Hsla, IntoElement, ParentElement, Render, Styled,
    Window, WindowHandle, div, px, size,
};
use image::RgbaImage;

use ardia_ui::popovers::toast::{COPIED_ICON, NEW_TAB_ICON, SHORTCUT_HINT_ICON, toast_icon_frame};
use ardia_ui::popovers::toast_motion::{self, IconMotion};
use ardia_ui::primitives::icons::Icon;
use ardia_ui::primitives::theme_bridge::hsla;

const SIDE: f32 = 41.0;
const INTERFACE_SCALES: [f32; 5] = [0.8, 1.0, 1.05, 1.25, 1.5];

struct Probe {
    symbol: &'static str,
    fallback: Icon,
    ink: Hsla,
    fill: Hsla,
    motion: Option<(IconMotion, f32)>,
}

impl Render for Probe {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(self.fill)
            .child(toast_icon_frame(
                self.symbol.into(),
                self.fallback,
                self.ink,
                self.motion,
            ))
    }
}

struct Stage {
    cx: HeadlessAppContext,
    handle: WindowHandle<Probe>,
}

impl Drop for Stage {
    fn drop(&mut self) {
        ardia_ui::scale::set(1.0);
    }
}

impl Stage {
    fn open(symbol: &'static str, fallback: Icon, dark: bool, scale: f32, interface: f32) -> Stage {
        ardia_ui::scale::set(interface);
        ardia_app::symbols::register_icon_symbols();
        assert!(ardia_ui::primitives::symbol_glyphs::has_symbol_renderer());
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(gpui::NoopTextSystem::new()),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        let roles = ardia_theme::tokens::roles(dark);
        let handle = cx
            .open_window(size(px(SIDE), px(SIDE)), |_, cx| {
                cx.new(|_| Probe {
                    symbol,
                    fallback,
                    ink: hsla(roles.icon),
                    fill: Hsla {
                        a: 1.0,
                        ..hsla(roles.toast_fill)
                    },
                    motion: None,
                })
            })
            .expect("a probe window");
        cx.simulate_window_scale_factor_change(handle.into(), scale);
        Stage { cx, handle }
    }

    fn at(&mut self, motion: Option<(IconMotion, f32)>) -> RgbaImage {
        self.cx
            .update_window(self.handle.into(), |view, window, cx| {
                let probe = view.downcast::<Probe>().expect("the probe");
                probe.update(cx, |probe, _| probe.motion = motion);
                window.refresh();
            })
            .expect("the probe is open");
        self.cx.run_until_parked();
        self.cx
            .capture_screenshot(self.handle.into())
            .expect("an offscreen render")
    }
}

fn differs(a: &RgbaImage, b: &RgbaImage) -> (u8, usize) {
    assert_eq!(a.dimensions(), b.dimensions());
    a.pixels()
        .zip(b.pixels())
        .fold((0, 0), |(worst, count), (pa, pb)| {
            let gap =
                pa.0.iter()
                    .zip(pb.0.iter())
                    .map(|(x, y)| x.abs_diff(*y))
                    .max()
                    .unwrap_or(0);
            (worst.max(gap), count + usize::from(gap > 2))
        })
}

fn keep(name: &str, image: &RgbaImage) {
    let Some(dir) = std::env::var_os("ARDIA_TOAST_ICON_SHOTS") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("the shots folder");
    image
        .save(dir.join(format!("{name}.png")))
        .expect("the png is written");
}

fn last_moving_age(motion: IconMotion, from: f32, handed: impl Fn(f32) -> bool) -> f32 {
    let mut age = from;
    let mut last = None;
    while age < motion.settled_ms() {
        if !handed(age) {
            last = Some(age);
        }
        age += 0.25;
    }
    last.expect("a moving frame")
}

fn ink_pixels(a: &RgbaImage, b: &RgbaImage) -> usize {
    a.pixels()
        .zip(b.pixels())
        .filter(|(pa, pb)| {
            pa.0.iter()
                .zip(pb.0.iter())
                .any(|(x, y)| x.abs_diff(*y) > 2)
        })
        .count()
}

fn handoff(symbol: &'static str, fallback: Icon, motion: IconMotion, handed: impl Fn(f32) -> bool) {
    let from = match motion {
        IconMotion::Copied => toast_motion::COPIED_CHECK_AT,
        IconMotion::NewTab => toast_motion::NEW_TAB_BADGE_AT,
        IconMotion::Idea => toast_motion::IDEA_LIGHT_AT,
    };
    let before = last_moving_age(motion, from, &handed);
    for (dark, scale, interface) in configurations() {
        let tag = format!(
            "{}-{}-{}x-ui{interface}",
            match motion {
                IconMotion::Copied => "copied",
                IconMotion::NewTab => "new-tab",
                IconMotion::Idea => "idea",
            },
            if dark { "dark" } else { "light" },
            scale as u32
        );
        {
            let mut stage = Stage::open(symbol, fallback, dark, scale, interface);
            let resting = stage.at(None);
            let empty = stage.at(Some((motion, 0.0)));
            assert!(
                ink_pixels(&resting, &empty) > 20,
                "{tag}: the glyph rendered"
            );
            let last = stage.at(Some((motion, before)));
            let settled = stage.at(Some((motion, motion.settled_ms())));
            keep(&format!("{tag}-static"), &resting);
            keep(&format!("{tag}-last-moving"), &last);
            let (worst, count) = differs(&last, &resting);
            assert!(
                worst <= 3 && count == 0,
                "{tag}: the last moving frame at {before} ms is the resting glyph (worst {worst}, {count} px)"
            );
            assert_eq!(
                differs(&settled, &resting),
                (0, 0),
                "{tag}: settled is the resting glyph"
            );
            let mut age = 0.0;
            let mut frame = 0;
            let filming = interface == 1.0 && std::env::var_os("ARDIA_TOAST_ICON_SHOTS").is_some();
            while filming && age <= motion.settled_ms() + 20.0 {
                keep(
                    &format!("{tag}-film-{frame:03}"),
                    &stage.at(Some((motion, age))),
                );
                age += 1000.0 / 60.0;
                frame += 1;
            }
        }
    }
}

#[test]
fn the_copied_icon_hands_off_to_its_resting_glyph_without_a_jump() {
    handoff(
        COPIED_ICON,
        Icon::CheckCircleFill,
        IconMotion::Copied,
        |age| toast_motion::copied_frame(age).check >= 1.0,
    );
}

#[test]
fn the_new_tab_icon_hands_off_to_its_resting_glyph_without_a_jump() {
    handoff(
        NEW_TAB_ICON,
        Icon::PlusSquareOnSquare,
        IconMotion::NewTab,
        |age| toast_motion::new_tab_frame(age).badge >= 1.0,
    );
}

#[test]
fn the_idea_icon_hands_off_to_its_resting_glyph_without_a_jump() {
    handoff(
        SHORTCUT_HINT_ICON,
        Icon::LightbulbFill,
        IconMotion::Idea,
        |age| {
            let frame = toast_motion::idea_frame(age);
            frame.lit >= 1.0 && frame.rays_out >= 1.0
        },
    );
}

fn configurations() -> Vec<(bool, f32, f32)> {
    let mut all = Vec::new();
    for dark in [false, true] {
        for scale in [1.0, 2.0] {
            for interface in INTERFACE_SCALES {
                all.push((dark, scale, interface));
            }
        }
    }
    all
}

fn inked(a: image::Rgba<u8>, b: image::Rgba<u8>) -> bool {
    a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 8)
}

fn close(a: image::Rgba<u8>, b: image::Rgba<u8>) -> bool {
    a.0.iter().zip(b.0.iter()).all(|(x, y)| x.abs_diff(*y) <= 2)
}

fn front_square(resting: &RgbaImage, empty: &RgbaImage) -> (u32, u32, u32, u32) {
    let ink: Vec<(u32, u32)> = resting
        .enumerate_pixels()
        .filter(|(x, y, pixel)| !close(**pixel, *empty.get_pixel(*x, *y)))
        .map(|(x, y, _)| (x, y))
        .collect();
    let left = ink.iter().map(|p| p.0).min().expect("ink");
    let right = ink.iter().map(|p| p.0).max().expect("ink");
    let bottom = ink.iter().map(|p| p.1).max().expect("ink");
    let far = left + (right - left) * 17 / 20;
    let front_top = ink
        .iter()
        .filter(|p| p.0 >= far)
        .map(|p| p.1)
        .min()
        .expect("ink");
    let below_plus = front_top + (bottom + 1 - front_top) * 17 / 20;
    let front_left = ink
        .iter()
        .filter(|p| p.1 == below_plus)
        .map(|p| p.0)
        .min()
        .expect("ink");
    (front_left, front_top, right, bottom)
}

#[test]
fn the_new_tab_outline_is_the_whole_front_square_and_nothing_else() {
    for (dark, scale, interface) in configurations() {
        let tag = format!("{scale}x ui{interface} dark={dark}");
        let mut stage = Stage::open(
            NEW_TAB_ICON,
            Icon::PlusSquareOnSquare,
            dark,
            scale,
            interface,
        );
        let resting = stage.at(None);
        let empty = stage.at(Some((IconMotion::NewTab, 0.0)));
        let drawn = stage.at(Some((
            IconMotion::NewTab,
            toast_motion::NEW_TAB_OUTLINE_AT + toast_motion::NEW_TAB_OUTLINE_MS,
        )));
        let (left, top, right, bottom) = front_square(&resting, &empty);
        let band = ((right - left + 1) as f32 * 0.11).round() as u32;
        let mut missing = Vec::new();
        let mut strays = Vec::new();
        for (x, y, d) in drawn.enumerate_pixels() {
            let d = *d;
            let r = *resting.get_pixel(x, y);
            let e = *empty.get_pixel(x, y);
            let in_front = (left..=right).contains(&x) && (top..=bottom).contains(&y);
            let in_ring = in_front
                && (x < left + band || x + band > right || y < top + band || y + band > bottom);
            if in_ring && inked(r, e) && !close(d, r) {
                missing.push((x, y));
            }
            if !close(d, e) && (!in_front || !close(d, r)) {
                strays.push((x, y));
            }
        }
        assert!(
            missing.is_empty(),
            "{tag}: the front square's ring {:?} is whole once drawn, missing {missing:?}",
            (left, top, right, bottom)
        );
        assert!(
            strays.is_empty(),
            "{tag}: nothing but the front square shows while it draws, extra {strays:?}"
        );
        assert!(
            ink_pixels(&drawn, &empty) * 3 < ink_pixels(&resting, &empty) * 2,
            "{tag}: the plus and the back square are still to come"
        );
    }
}

#[test]
fn the_copied_check_reveal_blends_between_the_disc_and_the_check_without_a_seam() {
    let start = toast_motion::COPIED_CHECK_AT;
    let disc_age = toast_motion::COPIED_CIRCLE_AT + toast_motion::COPIED_CIRCLE_MS;
    for (dark, scale, interface) in configurations() {
        let tag = format!("{scale}x ui{interface} dark={dark}");
        let mut stage = Stage::open(COPIED_ICON, Icon::CheckCircleFill, dark, scale, interface);
        let checked = stage.at(None);
        let disc = stage.at(Some((IconMotion::Copied, disc_age)));
        let empty = stage.at(Some((IconMotion::Copied, 0.0)));
        let mut age = start + 2.5;
        let mut softest = 0u8;
        while age < start + toast_motion::COPIED_CHECK_MS {
            let shown = stage.at(Some((IconMotion::Copied, age)));
            let mut off = Vec::new();
            for (x, y, pixel) in shown.enumerate_pixels() {
                let (a, b) = (disc.get_pixel(x, y), checked.get_pixel(x, y));
                if !inked(*a, *empty.get_pixel(x, y)) && !inked(*b, *empty.get_pixel(x, y)) {
                    continue;
                }
                let between = pixel
                    .0
                    .iter()
                    .zip(a.0.iter().zip(b.0.iter()))
                    .all(|(v, (p, q))| {
                        *v >= (*p).min(*q).saturating_sub(3) && *v <= (*p).max(*q).saturating_add(3)
                    });
                if !between {
                    off.push((x, y));
                }
                let inside = pixel
                    .0
                    .iter()
                    .zip(a.0.iter().zip(b.0.iter()))
                    .map(|(v, (p, q))| v.abs_diff(*p).min(v.abs_diff(*q)))
                    .max()
                    .unwrap_or(0);
                if a.0
                    .iter()
                    .zip(b.0.iter())
                    .any(|(p, q)| p.abs_diff(*q) >= 60)
                {
                    softest = softest.max(inside);
                }
            }
            assert!(
                off.is_empty(),
                "{tag} at {age} ms: every pixel lies between the disc and the check, off at {off:?}"
            );
            age += 1.0;
        }
        assert!(
            softest >= 20,
            "{tag}: the wipe's edge is soft, a cut-out pixel shows partway between disc and check (best {softest})"
        );
    }
}
