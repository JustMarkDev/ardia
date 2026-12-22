use std::time::{Duration, Instant};

use ardia_state::windows::Popover;
use gpui::{Quad, TestAppContext};

use super::support::{Browser, FRAME, InWindow, SteppedClock, send_msg as send};
use crate::msg::Msg;
use crate::primitives::appear::SHRUNK;
use crate::primitives::tokens::{Curve, duration};
use crate::site::parts::{SITE_PANEL_WIDTH, ZOOM_WIDTH};

const OPACITY_SLACK: f32 = 0.12;
const SCALE_SLACK: f32 = 0.008;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub alpha: f32,
    pub scale: f32,
    pub left: f32,
    pub right: f32,
    pub top: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub at: Duration,
    pub sample: Option<Sample>,
}

pub struct GlassCase {
    pub name: &'static str,
    pub width: f32,
    pub open: fn(&Browser, &mut TestAppContext),
    pub close: fn(&Browser, &mut TestAppContext),
    pub open_span: Duration,
    pub close_span: Duration,
}

pub struct GlassFilm {
    pub name: &'static str,
    pub open: Vec<Shot>,
    pub close: Vec<Shot>,
}

fn toggle_site_controls(browser: &Browser, cx: &mut TestAppContext) {
    send(browser, cx, Msg::TogglePopover(Popover::SiteControls));
}

fn toggle_zoom(browser: &Browser, cx: &mut TestAppContext) {
    send(browser, cx, Msg::TogglePopover(Popover::Zoom));
}

fn close_overlays(browser: &Browser, cx: &mut TestAppContext) {
    send(browser, cx, Msg::CloseOverlays);
}

pub const GLASS_CASES: &[GlassCase] = &[
    GlassCase {
        name: "site panel opens from its button and closes with Escape",
        width: SITE_PANEL_WIDTH,
        open: toggle_site_controls,
        close: close_overlays,
        open_span: duration::BASE,
        close_span: duration::FAST,
    },
    GlassCase {
        name: "site panel closes from its button",
        width: SITE_PANEL_WIDTH,
        open: toggle_site_controls,
        close: toggle_site_controls,
        open_span: duration::BASE,
        close_span: duration::FAST,
    },
    GlassCase {
        name: "zoom popover opens and closes with Escape",
        width: ZOOM_WIDTH,
        open: toggle_zoom,
        close: close_overlays,
        open_span: duration::BASE,
        close_span: duration::FAST,
    },
];

fn sample(quads: &[Quad], width: f32, scale: f32) -> Option<Sample> {
    quads
        .iter()
        .filter_map(|quad| {
            let w = quad.bounds.size.width.0 / scale;
            let h = quad.bounds.size.height.0 / scale;
            let fits = w >= width * (SHRUNK - 0.01) && w <= width + 0.5 && h > 24.0;
            let alpha = quad
                .background
                .as_solid()
                .map(|fill| fill.a)
                .filter(|a| *a > 0.0)?;
            fits.then(|| Sample {
                alpha,
                scale: w / width,
                left: quad.bounds.origin.x.0 / scale,
                right: (quad.bounds.origin.x.0 + quad.bounds.size.width.0) / scale,
                top: quad.bounds.origin.y.0 / scale,
            })
        })
        .max_by(|a, b| a.alpha.total_cmp(&b.alpha))
}

fn capture(browser: &Browser, cx: &mut TestAppContext, width: f32, start: Instant) -> Shot {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        let at = cx
            .background_executor()
            .now()
            .saturating_duration_since(start);
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        Shot {
            at,
            sample: sample(&window.painted_quads(), width, scale),
        }
    })
}

fn step(cx: &mut TestAppContext) {
    std::thread::sleep(FRAME);
    cx.executor().advance_clock(FRAME);
    cx.run_until_parked();
}

fn frames_for(span: Duration) -> usize {
    (span.as_secs_f32() / FRAME.as_secs_f32()).ceil() as usize
}

fn roll(
    browser: &Browser,
    cx: &mut TestAppContext,
    width: f32,
    span: Duration,
    act: fn(&Browser, &mut TestAppContext),
) -> Vec<Shot> {
    act(browser, cx);
    let start = cx.executor().now();
    let mut shots = Vec::new();
    while shots.len() < frames_for(span) + 4
        || cx.executor().now().saturating_duration_since(start) < span + FRAME * 3
    {
        shots.push(capture(browser, cx, width, start));
        step(cx);
    }
    shots
}

pub fn shoot(cx: &mut TestAppContext, case: &GlassCase) -> GlassFilm {
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    browser.redraw(cx);
    let open = roll(&browser, cx, case.width, case.open_span, case.open);
    let close = roll(&browser, cx, case.width, case.close_span, case.close);
    GlassFilm {
        name: case.name,
        open,
        close,
    }
}

fn opening(at: Duration, since: Duration, span: Duration) -> f32 {
    let t = at.saturating_sub(since).as_secs_f32() / span.as_secs_f32();
    Curve::Enter.ease(t)
}

fn closing(at: Duration, since: Duration, span: Duration) -> f32 {
    let t = at.saturating_sub(since).as_secs_f32() / span.as_secs_f32();
    1.0 - Curve::Enter.ease(t)
}

type Phase<'a> = (&'a str, &'a Vec<Shot>, Duration, Easing);

type Easing = fn(Duration, Duration, Duration) -> f32;

fn scale_at(shown: f32) -> f32 {
    SHRUNK + (1.0 - SHRUNK) * shown
}

pub fn violations(case: &GlassCase, film: &GlassFilm) -> Vec<String> {
    let mut out = Vec::new();
    let name = film.name;
    let Some(rest) = film.open.iter().rev().find_map(|s| s.sample) else {
        return vec![format!("[{name}] the surface never appeared")];
    };
    let shown = |s: &Shot| s.sample.map_or(0.0, |s| s.alpha / rest.alpha);
    let anchored =
        |s: &Sample| (s.left - rest.left).abs() <= 1.0 || (s.right - rest.right).abs() <= 1.0;
    let ms = |d: Duration| d.as_secs_f32() * 1000.0;

    let phases: [Phase; 2] = [
        ("open", &film.open, case.open_span, opening),
        ("close", &film.close, case.close_span, closing),
    ];
    for (phase, shots, span, curve) in phases {
        let Some(first) = shots.first() else {
            out.push(format!("[{name}] {phase}: no frames"));
            continue;
        };
        let since = first.at;
        let mut gone_after_shown = false;
        let mut was_shown = false;
        for pair in shots.windows(2) {
            let (a, b) = (&pair[0], &pair[1]);
            let rising = phase == "open";
            if rising && shown(b) + 0.01 < shown(a) {
                out.push(format!(
                    "[{name}] {phase} at {:.0}ms: opacity fell {:.3} → {:.3}",
                    ms(b.at - since),
                    shown(a),
                    shown(b)
                ));
            }
            if !rising && shown(b) > shown(a) + 0.01 {
                out.push(format!(
                    "[{name}] {phase} at {:.0}ms: opacity rose {:.3} → {:.3}, it reappears",
                    ms(b.at - since),
                    shown(a),
                    shown(b)
                ));
            }
        }
        for shot in shots {
            let elapsed = shot.at.saturating_sub(since);
            let expected = curve(shot.at, since, span);
            let got = shown(shot);
            if got > 0.0 {
                if gone_after_shown {
                    out.push(format!(
                        "[{name}] {phase} at {:.0}ms: back after it had gone",
                        ms(elapsed)
                    ));
                }
                was_shown = true;
            } else if was_shown {
                gone_after_shown = true;
            }
            if (got - expected).abs() > OPACITY_SLACK {
                out.push(format!(
                    "[{name}] {phase} at {:.0}ms: opacity {got:.3}, expected {expected:.3}",
                    ms(elapsed)
                ));
            }
            if let Some(sample) = shot.sample {
                let want = scale_at(expected);
                if (sample.scale - want).abs() > SCALE_SLACK + (1.0 - SHRUNK) * OPACITY_SLACK {
                    out.push(format!(
                        "[{name}] {phase} at {:.0}ms: scale {:.3}, expected {want:.3}",
                        ms(elapsed),
                        sample.scale
                    ));
                }
                if !anchored(&sample) {
                    out.push(format!(
                        "[{name}] {phase} at {:.0}ms: neither top corner stays put ({:.1}, {:.1})",
                        ms(elapsed),
                        sample.left - rest.left,
                        sample.right - rest.right
                    ));
                }
            }
        }
        let after = shots
            .iter()
            .filter(|s| s.at.saturating_sub(since) >= span + FRAME);
        for shot in after {
            let rested = if phase == "open" {
                shot.sample.is_some_and(|s| {
                    (s.alpha - rest.alpha).abs() < 0.005 && (s.scale - 1.0).abs() < 0.002
                })
            } else {
                shot.sample.is_none()
            };
            if !rested {
                out.push(format!(
                    "[{name}] {phase} at {:.0}ms: still moving, expected to finish at {:.0}ms",
                    ms(shot.at - since),
                    ms(span)
                ));
            }
        }
    }
    out
}

fn dump(film: &GlassFilm) {
    if std::env::var_os("ARDIA_MOTION_DUMP").is_none() {
        return;
    }
    for (phase, shots) in [("open", &film.open), ("close", &film.close)] {
        let since = shots.first().map_or(Duration::ZERO, |s| s.at);
        for shot in shots {
            eprintln!(
                "{} {phase} {:>5.1}ms {:?}",
                film.name,
                (shot.at - since).as_secs_f32() * 1000.0,
                shot.sample
            );
        }
    }
}

pub fn check(cx: &mut TestAppContext, name: &str) {
    let case = GLASS_CASES
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no glass case named {name:?}"));
    let film = shoot(cx, case);
    dump(&film);
    let found = violations(case, &film);
    assert!(
        found.is_empty(),
        "{} glass motion violation(s):\n{}",
        found.len(),
        found.join("\n")
    );
}

macro_rules! glass_cases {
    ($($test:ident => $name:literal),* $(,)?) => {
        $(
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                check(cx, $name);
            }
        )*

        #[test]
        fn every_glass_case_has_a_test() {
            let tested: &[&str] = &[$($name),*];
            for case in GLASS_CASES {
                assert!(tested.contains(&case.name), "{:?} has no test", case.name);
            }
        }
    };
}

glass_cases! {
    the_site_panel_opens_and_closes_with_escape_cleanly => "site panel opens from its button and closes with Escape",
    the_site_panel_closes_from_its_button_cleanly => "site panel closes from its button",
    the_zoom_popover_opens_and_closes_cleanly => "zoom popover opens and closes with Escape",
}

#[gpui::test]
fn keyboard_zoom_is_fully_visible_on_the_first_frame(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = Browser::open(cx);
    browser.new_tab(cx, "https://news.example/story");
    browser.redraw(cx);
    browser.keys(cx, "cmd-=");
    let start = cx.executor().now();
    let first = capture(&browser, cx, ZOOM_WIDTH, start)
        .sample
        .expect("keyboard zoom is visible before time advances");

    crate::sidebar::motion_clock::advance(duration::BASE);
    let settled = capture(&browser, cx, ZOOM_WIDTH, start)
        .sample
        .expect("keyboard zoom remains visible");
    assert_eq!(first, settled);
}

#[test]
fn the_checker_catches_a_blank_close_that_comes_back_and_cuts_short() {
    let at = |ms: u64, alpha: Option<f32>| Shot {
        at: Duration::from_millis(ms),
        sample: alpha.map(|alpha| Sample {
            alpha,
            scale: 1.0,
            left: 100.0,
            right: 100.0 + SITE_PANEL_WIDTH,
            top: 10.0,
        }),
    };
    let film = GlassFilm {
        name: "fixture",
        open: vec![at(0, None), at(200, Some(0.9))],
        close: vec![
            at(0, Some(0.9)),
            at(17, None),
            at(33, Some(0.85)),
            at(50, Some(0.6)),
            at(67, None),
        ],
    };
    let found = violations(&GLASS_CASES[0], &film);
    for want in ["back after it had gone", "it reappears", "expected"] {
        assert!(found.iter().any(|v| v.contains(want)), "{want}: {found:?}");
    }
}

#[test]
fn a_close_that_follows_the_ease_out_curve_passes() {
    let rest = 0.9;
    let shot = |ms: u64, shown: f32| Shot {
        at: Duration::from_millis(ms),
        sample: (shown > 0.0).then(|| Sample {
            alpha: rest * shown,
            scale: scale_at(shown),
            left: 100.0,
            right: 100.0 + SITE_PANEL_WIDTH * scale_at(shown),
            top: 10.0,
        }),
    };
    let open: Vec<Shot> = (0..=12)
        .map(|n| {
            let ms = n * 17;
            shot(ms, Curve::Enter.ease(ms as f32 / 150.0))
        })
        .collect();
    let close: Vec<Shot> = (0..=9)
        .map(|n| {
            let ms = n * 17;
            let shown = if ms >= 100 {
                0.0
            } else {
                1.0 - Curve::Enter.ease(ms as f32 / 100.0)
            };
            shot(ms, shown)
        })
        .collect();
    let film = GlassFilm {
        name: "fixture",
        open,
        close,
    };
    assert_eq!(violations(&GLASS_CASES[0], &film), Vec::<String>::new());
}
