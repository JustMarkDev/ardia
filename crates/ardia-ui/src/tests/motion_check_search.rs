use ardia_state::TabId;
use ardia_state::settings::SettingsPatch;
use gpui::{Bounds, Pixels, Quad, TestAppContext, px, size};

use super::motion_check::{scroll_at, visual, with_win};
use super::support::{Browser, FRAME, InWindow, MacGlass, SteppedClock, apply_settings, setting};
use crate::UiHost as _;
use crate::mock::HostCall;
use crate::omnibox::Variant;
use crate::omnibox::motion::{self, CURRENT, Drive, MORPH, Spec};
use crate::primitives::tokens::Curve;
use crate::sidebar::motion_clock;

const SETTLE: usize = 6;
const PT: f32 = 0.5;
const ALPHA: f32 = 0.02;

#[derive(Clone, Copy, Debug, Default)]
pub struct Painted {
    pub alpha: f32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    visible_width: f32,
    visible_height: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub open: bool,
    pub variant: Variant,
    pub rows: usize,
    pub layout: Option<Bounds<Pixels>>,
    pub painted: Option<Painted>,
    pub field: Option<Bounds<Pixels>>,
    pub viewport: Option<f32>,
}

pub struct Film {
    pub phase: &'static str,
    pub shots: Vec<Shot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    CentredBar,
    ToolbarField,
    SidebarField,
    NewTabHero,
}

impl Opener {
    fn keys(self) -> &'static str {
        match self {
            Opener::NewTabHero => "cmd-t",
            Opener::CentredBar | Opener::ToolbarField | Opener::SidebarField => "cmd-l",
        }
    }

    fn variant(self) -> Variant {
        match self {
            Opener::CentredBar => Variant::Floating,
            Opener::ToolbarField => Variant::Panel,
            Opener::SidebarField => Variant::Dropdown,
            Opener::NewTabHero => Variant::Hero,
        }
    }
}

pub struct SearchCase {
    pub name: &'static str,
    pub opener: Opener,
    pub spec: Spec,
}

pub const SEARCH_CASES: &[SearchCase] = &[
    SearchCase {
        name: "instant centered command bar",
        opener: Opener::CentredBar,
        spec: CURRENT,
    },
    SearchCase {
        name: "toolbar field B morph",
        opener: Opener::ToolbarField,
        spec: MORPH,
    },
    SearchCase {
        name: "new tab bar B morph",
        opener: Opener::NewTabHero,
        spec: MORPH,
    },
    SearchCase {
        name: "sidebar field B morph",
        opener: Opener::SidebarField,
        spec: MORPH,
    },
];

fn painted_panel(quads: &[Quad], layout: Bounds<Pixels>, scale: f32) -> Option<Painted> {
    let cx = f32::from(layout.center().x);
    let cy = f32::from(layout.center().y);
    let lw = f32::from(layout.size.width);
    quads
        .iter()
        .filter_map(|quad| {
            let left = quad.bounds.origin.x.0 / scale;
            let top = quad.bounds.origin.y.0 / scale;
            let width = quad.bounds.size.width.0 / scale;
            let height = quad.bounds.size.height.0 / scale;
            let alpha = quad.background.as_solid().map(|f| f.a)?;
            let centred =
                (left + width / 2.0 - cx).abs() < 2.0 && (top + height / 2.0 - cy).abs() < 2.0;
            let sized = width >= lw * 0.9 && width <= lw + 1.0;
            if !centred || !sized {
                return None;
            }
            let visible = quads
                .iter()
                .filter(|p| p.order == quad.order && p.bounds == quad.bounds)
                .filter(|p| p.background == quad.background && p.corner_radii == quad.corner_radii)
                .map(|p| p.bounds.intersect(&p.content_mask.bounds))
                .reduce(|a, b| a.join(&b))?;
            (alpha > 0.0 && quad.corner_radii.top_left.0 > 0.0 && !visible.is_empty()).then_some(
                Painted {
                    alpha,
                    left,
                    top,
                    width,
                    height,
                    visible_width: visible.size.width.0 / scale,
                    visible_height: visible.size.height.0 / scale,
                },
            )
        })
        .max_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
}

fn capture(browser: &Browser, cx: &mut TestAppContext) -> Shot {
    let (quads, scale) = cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        (window.painted_quads(), window.scale_factor())
    });
    let mut visual = browser.visual(cx);
    let layout = visual.debug_bounds("command-panel");
    let field = visual.debug_bounds("command-field");
    let viewport = visual
        .debug_bounds("command-suggestions-viewport")
        .map(|b| f32::from(b.size.height));
    let (open, variant, rows) = browser.view(cx, |v| {
        (
            v.panel.is_open(),
            v.panel.variant,
            v.panel.result.items.len(),
        )
    });
    Shot {
        open,
        variant,
        rows,
        layout,
        painted: layout.and_then(|l| painted_panel(&quads, l, scale)),
        field,
        viewport,
    }
}

fn step(cx: &mut TestAppContext) {
    motion_clock::advance(FRAME);
    cx.executor().advance_clock(FRAME);
    cx.run_until_parked();
}

fn roll(browser: &Browser, cx: &mut TestAppContext, frames: usize) -> Vec<Shot> {
    let mut shots = vec![capture(browser, cx)];
    for _ in 0..frames {
        step(cx);
        shots.push(capture(browser, cx));
    }
    shots
}

pub struct Script {
    pub open: Film,
    pub grow: Film,
    pub shrink: Film,
    pub close: Film,
    pub reopen: Film,
    pub closed_at_once: bool,
}

pub const GROW_TEXT: &str = "s";
pub const SHRINK_TEXT: &str = "ite3";

pub fn stage(cx: &mut TestAppContext, opener: Opener) -> Browser {
    let browser = Browser::open(cx);
    let setting = match opener {
        Opener::CentredBar => Some(("commandBarPlacement", "centred")),
        Opener::SidebarField => Some(("addressBar", "sidebar")),
        Opener::ToolbarField | Opener::NewTabHero => None,
    };
    if let Some((key, value)) = setting {
        browser.act(
            cx,
            ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set(key, value),
                from_sync: false,
            },
        );
    }
    let tabs: Vec<TabId> = (0..9)
        .map(|i| browser.new_tab(cx, &format!("https://site{i}.test/page")))
        .collect();
    browser.act(
        cx,
        ardia_state::Action::ActivateTab {
            tab: tabs[3].clone(),
        },
    );
    browser.redraw(cx);
    browser
}

pub fn shoot(cx: &mut TestAppContext, case: &SearchCase) -> Script {
    let opener = case.opener;
    let browser = stage(cx, opener);
    motion_clock::step_by_hand();
    let frames = 16;
    roll(&browser, cx, SETTLE);
    browser.keys(cx, opener.keys());
    let open = Film {
        phase: "open",
        shots: roll(&browser, cx, frames),
    };
    browser.typed(cx, GROW_TEXT);
    let grow = Film {
        phase: "grow",
        shots: roll(&browser, cx, frames),
    };
    browser.typed(cx, SHRINK_TEXT);
    let shrink = Film {
        phase: "shrink",
        shots: roll(&browser, cx, frames),
    };
    if opener == Opener::NewTabHero {
        motion_clock::run_freely();
        return Script {
            open,
            grow,
            shrink,
            close: Film {
                phase: "close",
                shots: Vec::new(),
            },
            reopen: Film {
                phase: "reopen",
                shots: Vec::new(),
            },
            closed_at_once: true,
        };
    }
    browser.keys(cx, "escape");
    let closed_at_once = !browser.view(cx, |v| v.panel.is_open());
    let close = Film {
        phase: "close",
        shots: roll(&browser, cx, frames),
    };
    browser.keys(cx, opener.keys());
    let mut reopen = roll(&browser, cx, 3);
    browser.keys(cx, "escape");
    reopen.extend(roll(&browser, cx, 2).into_iter().skip(1));
    browser.keys(cx, opener.keys());
    reopen.extend(roll(&browser, cx, frames).into_iter().skip(1));
    motion_clock::run_freely();
    Script {
        open,
        grow,
        shrink,
        close,
        reopen: Film {
            phase: "reopen",
            shots: reopen,
        },
        closed_at_once,
    }
}

fn frames_for(ms: f32) -> usize {
    (ms / (FRAME.as_secs_f32() * 1000.0)).ceil() as usize
}

pub fn budget(drive: Drive) -> usize {
    match drive.spring {
        Some(response) => {
            let w = std::f32::consts::TAU / response;
            let mut t = 0.0f32;
            while (1.0 + w * t) * (-w * t).exp() > motion::REST_SLOP && t < 2.0 {
                t += 0.001;
            }
            frames_for(t * 1000.0) + 1
        }
        None => frames_for(drive.ms as f32) + 1,
    }
}

pub fn max_step(drive: Drive) -> f32 {
    let dt = FRAME.as_secs_f32();
    let curve = |t: f32| -> f32 {
        match drive.spring {
            Some(response) => {
                let w = std::f32::consts::TAU / response;
                1.0 - (1.0 + w * t) * (-w * t).exp()
            }
            None if drive.ms == 0 => 1.0,
            None => Curve::Enter.ease(t / (drive.ms as f32 / 1000.0)),
        }
    };
    (0..=400)
        .map(|i| {
            let t = i as f32 / 1000.0;
            curve(t + dt) - curve(t)
        })
        .fold(0.0, f32::max)
}

#[derive(Debug)]
pub struct Violation {
    pub case: &'static str,
    pub phase: &'static str,
    pub frame: usize,
    pub what: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "[{} / {}] frame {}: {}",
            self.case, self.phase, self.frame, self.what
        )
    }
}

struct Series {
    case: &'static str,
    phase: &'static str,
    what: &'static str,
    values: Vec<f32>,
    slop: f32,
    drive: Drive,
}

impl Series {
    fn check(self, settle_by: usize) -> Vec<Violation> {
        let mut out = Vec::new();
        let Some(&end) = self.values.last() else {
            return out;
        };
        let start = self.values[0];
        let travel = (end - start).abs();
        if travel <= self.slop {
            return out;
        }
        let toward = (end - start).signum();
        let limit = if self.drive.instant() {
            f32::INFINITY
        } else {
            travel * max_step(self.drive) * 1.25 + self.slop
        };
        let mut started = false;
        let mut stalled: Option<usize> = None;
        let mut last_move = 0;
        for n in 1..self.values.len() {
            let (a, b) = (self.values[n - 1], self.values[n]);
            if (b - a) * toward < -self.slop {
                out.push(Violation {
                    case: self.case,
                    phase: self.phase,
                    frame: n,
                    what: format!(
                        "{} goes back from {a:.3} to {b:.3}, away from {end:.3}",
                        self.what
                    ),
                });
            }
            if (b - end) * toward > self.slop {
                out.push(Violation {
                    case: self.case,
                    phase: self.phase,
                    frame: n,
                    what: format!("{} overshoots to {b:.3} past {end:.3}", self.what),
                });
            }
            let step = (b - a).abs();
            if step > limit {
                out.push(Violation {
                    case: self.case,
                    phase: self.phase,
                    frame: n,
                    what: format!(
                        "{} jumps {step:.3} in one frame ({a:.3} to {b:.3}), the curve allows {limit:.3}",
                        self.what
                    ),
                });
            }
            if step > self.slop * 0.1 {
                if let Some(at) = stalled.filter(|_| step > self.slop) {
                    out.push(Violation {
                        case: self.case,
                        phase: self.phase,
                        frame: at,
                        what: format!(
                            "{} holds a frame at {a:.3}, then jumps {step:.3}: a dropped frame",
                            self.what
                        ),
                    });
                    stalled = None;
                }
                started = true;
                last_move = n;
            } else if started && stalled.is_none() && (b - end).abs() > self.slop {
                stalled = Some(n);
            }
        }
        if last_move > settle_by {
            out.push(Violation {
                case: self.case,
                phase: self.phase,
                frame: last_move,
                what: format!(
                    "{} still moves at frame {last_move}, its curve is done by frame {settle_by}",
                    self.what
                ),
            });
        }
        out
    }
}

fn alpha_of(shot: &Shot, rest: f32) -> f32 {
    shot.painted.map_or(0.0, |p| p.alpha / rest)
}

pub fn violations(case: &SearchCase, script: &Script) -> Vec<String> {
    let mut out = Vec::new();
    let spec = case.spec;
    let name = case.name;
    let rest = script
        .open
        .shots
        .last()
        .and_then(|s| s.painted)
        .map(|p| p.alpha);
    let Some(rest) = rest else {
        return vec![format!("[{name}] the panel never painted")];
    };
    let want_variant = case.opener.variant();
    let hero = case.opener == Opener::NewTabHero;
    if script.open.shots.last().map(|s| s.variant) != Some(want_variant) {
        out.push(format!(
            "[{name}] opened as {:?}, not {want_variant:?}",
            script.open.shots.last().map(|s| s.variant)
        ));
    }
    if case.opener == Opener::CentredBar {
        let first = script.open.shots.iter().find_map(|shot| shot.painted);
        let settled = script.open.shots.last().and_then(|shot| shot.painted);
        if !first.zip(settled).is_some_and(|(first, settled)| {
            (first.visible_width - settled.visible_width).abs() <= PT
                && (first.visible_height - settled.visible_height).abs() <= PT
        }) {
            out.push(format!(
                "[{name}] first visible panel {first:?} differed from the settled panel {settled:?}"
            ));
        }
    }
    let open_budget = budget(spec.open);
    let close_budget = budget(spec.close);
    let presence: &[&Film] = if hero {
        &[]
    } else {
        &[&script.open, &script.close]
    };
    for film in presence.iter().copied() {
        let opening = film.phase == "open";
        let drive = if opening { spec.open } else { spec.close };
        let opacity_drive = if opening && spec.from_field {
            Drive::INSTANT
        } else {
            drive
        };
        let settle = if opening { open_budget } else { close_budget };
        let series = |what, values, slop| Series {
            case: name,
            phase: film.phase,
            what,
            values,
            slop,
            drive,
        };
        let mut found = Vec::new();
        found.extend(
            Series {
                drive: opacity_drive,
                ..series(
                    "opacity",
                    film.shots.iter().map(|s| alpha_of(s, rest)).collect(),
                    ALPHA,
                )
            }
            .check(settle),
        );
        if spec.shrunk < 1.0 {
            let full = script
                .open
                .shots
                .last()
                .and_then(|s| s.painted)
                .map_or(1.0, |p| p.width);
            found.extend(
                series(
                    "scale",
                    film.shots
                        .iter()
                        .filter(|s| s.painted.is_some())
                        .map(|s| s.painted.map_or(1.0, |p| p.width / full))
                        .collect(),
                    0.002,
                )
                .check(settle),
            );
        }
        if spec.from_field || spec.from_edge {
            found.extend(
                series(
                    "box height",
                    film.shots
                        .iter()
                        .filter_map(|s| s.layout.map(|l| f32::from(l.size.height)))
                        .collect(),
                    PT,
                )
                .check(settle),
            );
            found.extend(
                series(
                    "box width",
                    film.shots
                        .iter()
                        .filter_map(|s| s.layout.map(|l| f32::from(l.size.width)))
                        .collect(),
                    PT,
                )
                .check(settle),
            );
        }
        out.extend(found.into_iter().map(|v| v.to_string()));
        if !opening && film.shots.last().is_some_and(|s| s.painted.is_some()) {
            out.push(format!(
                "[{name}] close: the panel is still painted after {} frames",
                film.shots.len()
            ));
        }
    }
    if !script.closed_at_once {
        out.push(format!(
            "[{name}] Escape left the panel open while it animated"
        ));
    }
    let close_frames = script
        .close
        .shots
        .iter()
        .rposition(|s| s.painted.is_some())
        .unwrap_or(0);
    let open_frames = {
        let shots = &script.open.shots;
        let last = shots.last().and_then(|s| s.painted);
        shots
            .iter()
            .rposition(|s| match (s.painted, last) {
                (Some(p), Some(l)) => {
                    (p.alpha - l.alpha).abs() > 0.002
                        || (p.width - l.width).abs() > 0.05
                        || (p.height - l.height).abs() > 0.05
                }
                _ => true,
            })
            .map_or(0, |n| n + 1)
    };
    if !hero && !spec.open.instant() && close_frames >= open_frames {
        out.push(format!("[{name}] close takes {close_frames} frames, open takes {open_frames}: close must be faster"));
    }
    for (before, film) in [(&script.open, &script.grow), (&script.grow, &script.shrink)] {
        let rows: Vec<usize> = film.shots.iter().map(|s| s.rows).collect();
        let field_tops: Vec<f32> = film
            .shots
            .iter()
            .filter_map(|s| s.field.map(|f| f32::from(f.top())))
            .collect();
        if field_tops.len() != film.shots.len() {
            out.push(format!("[{name}] {}: the field went missing", film.phase));
        }
        if let (Some(min), Some(max)) = (
            field_tops.iter().copied().reduce(f32::min),
            field_tops.iter().copied().reduce(f32::max),
        ) && max - min > 0.01
        {
            out.push(format!(
                "[{name}] {}: the field moved {:.2}pt while the box resized",
                film.phase,
                max - min
            ));
        }
        let panel_tops: Vec<f32> = film
            .shots
            .iter()
            .filter_map(|s| s.painted.map(|p| p.top))
            .collect();
        if let (Some(min), Some(max)) = (
            panel_tops.iter().copied().reduce(f32::min),
            panel_tops.iter().copied().reduce(f32::max),
        ) && max - min > 0.01
        {
            out.push(format!(
                "[{name}] {}: the box's top edge moved {:.2}pt",
                film.phase,
                max - min
            ));
        }
        let heights: Vec<f32> = film
            .shots
            .iter()
            .map(|s| s.painted.map_or(0.0, |p| p.height))
            .collect();
        let found = Series {
            case: name,
            phase: film.phase,
            what: "box height",
            values: heights.clone(),
            slop: PT,
            drive: spec.resize,
        }
        .check(budget(spec.resize));
        out.extend(found.into_iter().map(|v| v.to_string()));
        let moved = before
            .shots
            .last()
            .and_then(|s| s.painted)
            .map(|p| p.height)
            .zip(heights.last())
            .is_some_and(|(a, b)| (a - b).abs() > 1.0);
        let counted = before.shots.last().map(|s| s.rows) != rows.last().copied();
        if !moved || !counted {
            out.push(format!("[{name}] {}: rows {rows:?} and heights {:?}..{:?} did not change, nothing was checked", film.phase, heights.first(), heights.last()));
        }
        if !spec.resize.instant()
            && heights
                .windows(2)
                .filter(|w| (w[1] - w[0]).abs() > 0.05)
                .count()
                < 3
        {
            out.push(format!(
                "[{name}] {}: the box jumped instead of resizing ({heights:?})",
                film.phase
            ));
        }
    }
    let shots = &script.reopen.shots;
    let alphas: Vec<f32> = shots.iter().map(|s| alpha_of(s, rest)).collect();
    let reversal = 5;
    if !hero && alphas.len() > reversal + 2 && !spec.close.instant() {
        let at_close = alphas[reversal - 1];
        let after = alphas[reversal];
        if spec.fades && at_close > 0.99 {
            out.push(format!(
                "[{name}] reopen: the close never started ({alphas:?})"
            ));
        }
        let limit = max_step(spec.open).max(max_step(spec.close)) * 1.25 + ALPHA;
        if spec.fades && (after - at_close).abs() > limit && !spec.open.instant() {
            out.push(format!("[{name}] reopen: opacity jumps {at_close:.3} → {after:.3}, it must reverse from where it is"));
        }
        if !spec.open.instant() {
            for n in reversal + 1..alphas.len() {
                if alphas[n] + ALPHA < alphas[n - 1] {
                    out.push(format!(
                        "[{name}] reopen: opacity falls at frame {n} after the reopen ({alphas:?})"
                    ));
                }
            }
        }
        if alphas.last().is_none_or(|a| (a - 1.0).abs() > ALPHA) {
            out.push(format!(
                "[{name}] reopen: ends at opacity {:?}",
                alphas.last()
            ));
        }
    }
    out
}

fn dump(name: &str, script: &Script) {
    if std::env::var_os("ARDIA_MOTION_DUMP").is_none() {
        return;
    }
    for film in [
        &script.open,
        &script.grow,
        &script.shrink,
        &script.close,
        &script.reopen,
    ] {
        eprintln!("== {name} / {}", film.phase);
        for (n, s) in film.shots.iter().enumerate() {
            eprintln!(
                "  {n:2} open {} {:?} rows {} painted {:?} layout {:?} field {:?} viewport {:?}",
                s.open,
                s.variant,
                s.rows,
                s.painted.map(|p| (
                    format!("a{:.3}", p.alpha),
                    format!("x{:.1}", p.left),
                    format!("y{:.1}", p.top),
                    format!("w{:.1}", p.width),
                    format!("h{:.1}", p.height)
                )),
                s.layout
                    .map(|l| (f32::from(l.size.width), f32::from(l.size.height))),
                s.field.map(|f| f32::from(f.top())),
                s.viewport
            );
        }
    }
}

pub fn check(cx: &mut TestAppContext, name: &str) {
    let case = SEARCH_CASES
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no search motion case named {name:?}"));
    let script = shoot(cx, case);
    dump(name, &script);
    let found = violations(case, &script);
    assert!(
        found.is_empty(),
        "{} search motion violation(s):\n{}",
        found.len(),
        found.join("\n")
    );
}

macro_rules! search_cases {
    ($($test:ident => $name:literal),* $(,)?) => {
        $(
            #[gpui::test]
            fn $test(cx: &mut TestAppContext) {
                check(cx, $name);
            }
        )*

        #[test]
        fn every_search_case_in_the_table_has_a_test() {
            let tested: &[&str] = &[$($name),*];
            for case in SEARCH_CASES {
                assert!(tested.contains(&case.name), "{:?} has no test", case.name);
            }
        }
    };
}

search_cases! {
    the_centered_command_bar_opens_and_closes_in_one_frame => "instant centered command bar",
    the_toolbar_field_b_morph_moves_cleanly => "toolbar field B morph",
    the_new_tab_bar_b_morph_moves_cleanly => "new tab bar B morph",
    the_sidebar_field_b_morph_moves_cleanly => "sidebar field B morph",
}

#[gpui::test]
fn short_command_bars_keep_the_field_selection_and_actions_in_view(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for case in SEARCH_CASES {
        let browser = stage(cx, case.opener);
        resize(&browser, cx, 800., 400.);
        browser.keys(cx, case.opener.keys());
        browser.typed(cx, "site");
        browser.keys(cx, "pagedown");
        let shot = roll(&browser, cx, 12).pop().unwrap();
        assert_eq!(shot.variant, case.opener.variant());
        assert_eq!(shot.rows, 8);
        let surface = shot.painted.unwrap();
        assert!(surface.top >= 0. && surface.top + surface.height <= 400.);
        assert!((surface.visible_height - surface.height).abs() <= PT);
        let viewport = browser.bounds(cx, "command-suggestions-viewport").unwrap();
        let field = shot.field.unwrap();
        assert!(field.top() >= px(0.) && field.bottom() <= viewport.top());
        let tab = last_tab(&browser, cx);
        assert_eq!(browser.view(cx, |v| v.panel.selected_index()), 7);
        visible_row(&browser, cx, "suggestion-7");
        if shot.variant == Variant::Dropdown {
            browser.keys(cx, "enter");
        } else {
            let go = browser.bounds(cx, "command-go").unwrap();
            assert!(go.top() >= viewport.bottom() && go.bottom() <= px(400.));
            browser.click_at(cx, go.center());
        }
        assert_eq!(browser.active(), tab);
    }
}

fn settle_panel(browser: &Browser, cx: &mut TestAppContext) {
    for _ in 0..budget(MORPH.resize).max(budget(MORPH.open)) {
        step(cx);
    }
    browser.redraw(cx);
}

fn resize(browser: &Browser, cx: &mut TestAppContext, width: f32, height: f32) {
    cx.simulate_window_resize(browser.handle.into(), size(px(width), px(height)));
    cx.run_until_parked();
    browser.redraw(cx);
}

fn last_tab(browser: &Browser, cx: &mut TestAppContext) -> TabId {
    browser.view(cx, |v| match v.panel.result.items.last() {
        Some(ardia_state::omnibox::suggest::Suggestion::Page {
            tab_id: Some(tab), ..
        }) => tab.clone(),
        other => panic!("expected a matching tab, got {other:?}"),
    })
}

fn visible_row(browser: &Browser, cx: &mut TestAppContext, name: &'static str) -> Bounds<Pixels> {
    let viewport = browser.bounds(cx, "command-suggestions-viewport").unwrap();
    let row = browser.bounds(cx, name).unwrap();
    assert!(row.size.width > px(0.));
    assert_eq!(row.size.height, crate::scale::px(36.));
    assert_eq!(row.intersect(&viewport), row, "{name} in {viewport:?}");
    row
}

fn wheel(browser: &Browser, cx: &mut TestAppContext, target: &'static str, delta: f32) {
    let at = browser.bounds(cx, target).unwrap().center();
    scroll_at(browser, cx, at, 1, 0., delta);
    cx.run_until_parked();
    browser.redraw(cx);
}

#[gpui::test]
fn short_command_bar_respects_wheel_scrolling_until_keys_or_resize(cx: &mut TestAppContext) {
    let browser = stage(cx, Opener::CentredBar);
    resize(&browser, cx, 800., 400.);
    browser.keys(cx, "cmd-l");
    browser.typed(cx, "site");
    let tab = last_tab(&browser, cx);
    let first = visible_row(&browser, cx, "suggestion-0");
    browser.keys(cx, "up");
    visible_row(&browser, cx, "suggestion-7");
    wheel(&browser, cx, "command-suggestions-viewport", 400.);
    super::omnibox_hooks::answer_engine(&browser, cx, r#"["site",["site"]]"#);
    browser.redraw(cx);
    assert_eq!(browser.view(cx, |v| v.panel.selected_index()), 7);
    assert_eq!(visible_row(&browser, cx, "suggestion-0"), first);
    browser.keys(cx, "pagedown");
    visible_row(&browser, cx, "suggestion-7");
    resize(&browser, cx, 800., 760.);
    let top = visible_row(&browser, cx, "suggestion-0");
    let bottom = visible_row(&browser, cx, "suggestion-7");
    assert_eq!(bottom.top() - top.top(), px(280.));
    resize(&browser, cx, 800., 400.);
    visible_row(&browser, cx, "suggestion-7");
    browser.keys(cx, "cmd-a");
    browser.typed(cx, "site");
    assert_eq!(browser.view(cx, |v| v.panel.selected_index()), 0);
    assert_eq!(visible_row(&browser, cx, "suggestion-0"), first);
    browser.keys(cx, "pagedown");
    browser.keys(cx, "pageup");
    assert_eq!(visible_row(&browser, cx, "suggestion-0"), first);
    wheel(&browser, cx, "command-suggestions-viewport", -400.);
    visible_row(&browser, cx, "suggestion-7");
    browser.keys(cx, "cmd-a");
    browser.typed(cx, "sit");
    assert_eq!(visible_row(&browser, cx, "suggestion-0"), first);
    browser.typed(cx, "e");
    assert_eq!(last_tab(&browser, cx), tab);
    wheel(&browser, cx, "command-suggestions-viewport", -400.);
    let last = visible_row(&browser, cx, "suggestion-7");
    assert_eq!(browser.view(cx, |v| v.panel.selected_index()), 0);
    super::omnibox_hooks::answer_engine(&browser, cx, r#"["site",["site"]]"#);
    browser.redraw(cx);
    assert_eq!(visible_row(&browser, cx, "suggestion-7"), last);
    browser.click_at(cx, last.center());
    assert_eq!(browser.active(), tab);
}

#[gpui::test]
fn short_command_bar_keeps_incognito_text_readable_and_scrollable(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    for (bookmarks, compact) in [("never", false), ("always", true), ("always", false)] {
        let browser = Browser::open_kind(cx, ardia_state::windows::WindowKind::Incognito, |_| {});
        let profile = super::support::profile_of(&browser).incognito_original();
        crate::pages::bookmarks::edits::add_folder_to_bar(browser.host.store(), &profile, "Work")
            .unwrap();
        visual(&browser, cx).simulate_scale_factor_change(2.);
        let settings = SettingsPatch::new()
            .set("tabLayout", "top")
            .set("compactToolbar", compact)
            .set("bookmarksBar", bookmarks)
            .set("interfaceScale", 1.5);
        apply_settings(&browser, cx, settings);
        resize(&browser, cx, 800., 400.);
        browser.keys(cx, "cmd-t");
        browser.settle_strip(cx);
        let bookmarks_shown = browser.bounds(cx, "bookmarks-bar").is_some();
        assert_eq!(bookmarks_shown, bookmarks == "always");
        assert_eq!(browser.state().settings.compact_toolbar, compact);
        let bounds = |cx: &mut TestAppContext, name| browser.bounds(cx, name).unwrap();
        let bar = bounds(cx, "command-panel");
        assert!(bar.bottom() <= px(400.));
        let page_top = bounds(cx, "new-tab-page").top();
        let heading = bounds(cx, "ntp-incognito-heading");
        assert!(heading.top() >= page_top);
        assert!(heading.bottom() <= bar.top());
        let title = bounds(cx, "ntp-incognito-title");
        let blurb = bounds(cx, "ntp-incognito-blurb");
        assert!(title.top() >= heading.top() && title.bottom() <= heading.bottom());
        assert!(title.size.height >= crate::scale::px(22.));
        assert!(blurb.size.height >= crate::scale::px(36.) && blurb.bottom() > heading.bottom());
        let read_to_end = |cx: &mut TestAppContext| {
            wheel(&browser, cx, "ntp-incognito-heading", -400.);
            let end = bounds(cx, "ntp-incognito-blurb");
            assert!(end.bottom() <= heading.bottom());
            assert!(end.intersect(&heading).size.height >= crate::scale::px(18.));
        };
        read_to_end(cx);
        assert_eq!(bounds(cx, "command-panel"), bar);
        browser.typed(cx, "site");
        settle_panel(&browser, cx);
        if bookmarks_shown {
            assert!(browser.bounds(cx, "ntp-incognito-heading").is_none());
            assert_eq!(bounds(cx, "command-panel").top(), page_top);
        } else {
            assert_eq!(bounds(cx, "ntp-incognito-heading"), heading);
        }
        assert!(browser.view(cx, |v| v.panel.selected == Some(0) && v.panel.go_enabled()));
        visible_row(&browser, cx, "suggestion-0");
        footer_targets(&browser, cx);
        browser.keys(cx, "cmd-a backspace");
        settle_panel(&browser, cx);
        assert_eq!(bounds(cx, "command-panel"), bar);
        assert_eq!(bounds(cx, "ntp-incognito-heading"), heading);
        wheel(&browser, cx, "ntp-incognito-heading", 400.);
        assert_eq!(bounds(cx, "ntp-incognito-title"), title);
        read_to_end(cx);
        setting(&browser, cx, "interfaceScale", 1.0);
    }
}

#[gpui::test]
fn short_command_bar_on_a_scaled_new_tab_has_room_for_a_result(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let browser = stage(cx, Opener::NewTabHero);
    setting(&browser, cx, "interfaceScale", 1.5);
    resize(&browser, cx, 500., 400.);
    assert_eq!(crate::scale::current(), 1.5);
    browser.keys(cx, "cmd-t");
    let empty = browser.bounds(cx, "command-panel").unwrap();
    assert_eq!(empty.top(), browser.bounds(cx, "ntp-bar").unwrap().top());
    assert!(empty.bottom() <= px(400.));
    assert!(!browser.view(cx, |v| v.panel.go_enabled()));
    browser.typed(cx, "site");
    settle_panel(&browser, cx);
    browser.keys(cx, "pagedown");
    visible_row(&browser, cx, "suggestion-7");
    assert!(browser.view(cx, |v| v.panel.go_enabled()));
    let panel = browser.bounds(cx, "command-panel").unwrap();
    assert_eq!(panel.top(), empty.top());
    let tab = last_tab(&browser, cx);
    let [_, _, go] = footer_targets(&browser, cx);
    assert!(go.bottom() <= px(400.));
    assert!(browser.bounds(cx, "command-go-label").is_some());
    browser.click_at(cx, go.center());
    assert_eq!(browser.active(), tab);
    setting(&browser, cx, "interfaceScale", 1.0);
}

fn footer_targets(browser: &Browser, cx: &mut TestAppContext) -> [Bounds<Pixels>; 3] {
    let viewport = with_win(browser, cx, |w, _| w.viewport_size());
    let window = Bounds::new(Default::default(), viewport);
    let panel = browser.bounds(cx, "command-panel").unwrap();
    let go = browser.bounds(cx, "command-go").unwrap();
    assert_eq!(go.intersect(&panel).intersect(&window), go);
    let body = browser.bounds(cx, "command-body").unwrap();
    let body = body.intersect(&panel).intersect(&window);
    let field = browser.bounds(cx, "command-field").unwrap();
    assert!(field.size.width > px(0.) && field.size.height > px(0.));
    assert_eq!(field.intersect(&body), field);
    let add = browser.bounds(cx, "command-add").unwrap();
    let mic = browser.bounds(cx, "command-mic").unwrap();
    for target in [add, mic, go] {
        assert_eq!(target.intersect(&body), target);
        let minimum = crate::scale::px(30.) - px(0.5);
        assert!(target.size.width >= minimum && target.size.height >= minimum);
    }
    assert!(add.right() < mic.left() && mic.right() < go.left());
    [add, mic, go]
}

#[gpui::test]
fn short_command_bar_footer_clicks_reach_each_action_after_resize(cx: &mut TestAppContext) {
    use Opener::*;

    let _clock = SteppedClock::start();
    for (opener, scale, layout, address, minimal, hide) in [
        (CentredBar, 1.25, "sidebar", "toolbar", true, false),
        (ToolbarField, 1.5, "sidebar", "toolbar", false, true),
        (ToolbarField, 1.5, "top", "toolbar", false, false),
        (ToolbarField, 1.5, "sidebar", "toolbar", false, false),
        (NewTabHero, 1.5, "sidebar", "toolbar", false, false),
        (NewTabHero, 1.5, "sidebar", "sidebar", false, false),
    ] {
        let browser = stage(cx, opener);
        let settings = SettingsPatch::new()
            .set("interfaceScale", scale)
            .set("tabLayout", layout)
            .set("addressBar", address)
            .set("minimalismMode", minimal);
        apply_settings(&browser, cx, settings);
        if hide {
            browser.keys(cx, "cmd-s");
            motion_clock::advance(std::time::Duration::from_secs(1));
            browser.redraw(cx);
        }
        resize(&browser, cx, 500., 460.);
        let open = |cx: &mut TestAppContext| {
            if opener == CentredBar {
                let tab = browser.new_tab(cx, "");
                browser.act(cx, ardia_state::Action::ActivateTab { tab });
            }
            if opener == ToolbarField && layout == "top" {
                browser.click(cx, "url-field");
            } else {
                browser.keys(cx, opener.keys());
            }
            browser.typed(cx, "qv7");
            let shot = roll(&browser, cx, 12).pop().unwrap();
            assert_eq!(shot.variant, opener.variant());
        };
        open(cx);
        footer_targets(&browser, cx);
        resize(&browser, cx, 1280., 820.);
        footer_targets(&browser, cx);
        let [_, wide, _] = [
            "command-add-label",
            "command-go-label",
            "command-go-trailing",
        ]
        .map(|id| browser.bounds(cx, id).unwrap());
        resize(&browser, cx, 500., 400.);
        let [add, mic, go] = footer_targets(&browser, cx);
        if let Some(label) = browser.bounds(cx, "command-go-label") {
            assert_eq!(go.intersect(&label), label);
        } else {
            let key = browser.bounds(cx, "command-go-trailing").unwrap();
            assert_eq!(go.intersect(&key), key);
            let gap = go.left() - mic.right();
            let room = mic.left() - add.right() + go.size.width;
            let label_only = crate::primitives::controls::bar_pill_width(
                crate::scale::points(wide.size.width),
                false,
                false,
            );
            assert!(room < crate::scale::px(label_only) + gap * 3. + crate::scale::px(2.));
        }
        let url = browser.view(cx, |v| v.panel.chosen().unwrap().url().unwrap().to_owned());
        assert!(url.contains("qv7"));
        let tab = browser.active();
        browser.host.take_calls();
        browser.click_at(cx, mic.center());
        assert!(browser.host.take_calls().contains(&HostCall::Dictate));
        browser.click_at(cx, go.center());
        assert!(browser.host.calls().into_iter().any(|call| matches!(
            call, HostCall::Navigate { tab: t, input, .. } if t == tab && input == url
        )));
        roll(&browser, cx, 12);
        open(cx);
        let [add, _, _] = footer_targets(&browser, cx);
        browser.click_at(cx, add.center());
        assert!(browser.view(cx, |v| v.panel.add_menu.is_some()));
        setting(&browser, cx, "interfaceScale", 1.0);
    }
}

#[gpui::test]
fn short_command_bar_clears_the_caption_buttons(cx: &mut TestAppContext) {
    use super::corner_plate_overlays::{Drawn, desktops};
    use ardia_state::shortcuts::Platform;
    for (_, platform, buttons) in desktops().into_iter().filter(|d| d.1 == Platform::Linux) {
        let _drawn = Drawn::on(platform, buttons);
        let _clock = SteppedClock::start();
        let browser = stage(cx, Opener::ToolbarField);
        let settings = SettingsPatch::new()
            .set("interfaceScale", 1.5)
            .set("interfaceStyle", "classic")
            .set("sidebarSide", "right")
            .set("sidebarWidth", 190.)
            .set("windowButtons", "native")
            .set("pageFrame", 9);
        apply_settings(&browser, cx, settings);
        let decorations = gpui::Decorations::Client {
            tiling: gpui::Tiling::default(),
        };
        cx.simulate_window_decorations_change(browser.handle.into(), decorations);
        let open = |cx: &mut TestAppContext| {
            browser.keys(cx, "cmd-l");
            browser.typed(cx, "site");
            browser.keys(cx, "pagedown");
        };
        let beside = buttons.unwrap().right == [None; 3];
        let check = |cx: &mut TestAppContext, w, h, beside: bool| {
            let shots = roll(&browser, cx, 12);
            let corner = browser
                .bounds(cx, "caption-corner-plate")
                .or_else(|| browser.bounds(cx, "caption-corner"))
                .unwrap();
            for panel in shots.iter().filter_map(|shot| shot.layout) {
                assert!(panel.right() <= corner.left() || panel.top() >= corner.bottom());
            }
            let shot = shots.last().unwrap();
            assert_eq!(shot.variant, Variant::Panel);
            let panel = shot.layout.unwrap();
            assert!(panel.left() >= px(0.) && panel.right() <= px(w) && panel.bottom() <= px(h));
            assert_eq!(panel.right() <= corner.left(), beside);
            let row = visible_row(&browser, cx, "suggestion-7");
            assert!(row.top() >= shot.field.unwrap().bottom() && row.intersect(&panel) == row);
            assert_eq!(browser.view(cx, |v| v.panel.selected_index()), 7);
            let [add, mic, go] = footer_targets(&browser, cx);
            assert!(row.bottom() <= go.top());
            (row, [add, mic, go])
        };
        resize(&browser, cx, 500., 460.);
        assert!(browser.view(cx, |v| !v.look.glass && v.chrome_layout().unwrap().trailing));
        open(cx);
        let tab = last_tab(&browser, cx);
        check(cx, 500., 460., beside);
        resize(&browser, cx, 1280., 820.);
        check(cx, 1280., 820., true);
        resize(&browser, cx, 500., 400.);
        check(cx, 500., 400., beside);
        setting(&browser, cx, "interfaceScale", 1.0);
        check(cx, 500., 400., true);
        setting(&browser, cx, "interfaceScale", 1.5);
        let (_, [_, mic, go]) = check(cx, 500., 400., beside);
        browser.click_at(cx, mic.center());
        assert!(browser.host.take_calls().contains(&HostCall::Dictate));
        browser.click_at(cx, go.center());
        assert_eq!(browser.active(), tab);
        roll(&browser, cx, 12);
        setting(&browser, cx, "compactToolbar", true);
        open(cx);
        let (row, _) = check(cx, 500., 400., beside);
        let selected = last_tab(&browser, cx);
        browser.click_at(cx, row.center());
        assert_eq!(browser.active(), selected);
        roll(&browser, cx, 12);
        open(cx);
        let (_, [add, _, _]) = check(cx, 500., 400., beside);
        browser.click_at(cx, add.center());
        assert!(browser.view(cx, |v| v.panel.add_menu.is_some()));
        setting(&browser, cx, "interfaceScale", 1.0);
    }
}

#[gpui::test]
fn dismissing_the_centered_bar_clears_the_previous_dropdown(cx: &mut TestAppContext) {
    let browser = stage(cx, Opener::SidebarField);
    browser.act(
        cx,
        ardia_state::Action::UpdateSettings {
            patch: ardia_state::settings::SettingsPatch::new().set("newTabOpens", "commandBar"),
            from_sync: false,
        },
    );
    motion_clock::step_by_hand();
    browser.keys(cx, "cmd-l");
    let dropdown = roll(&browser, cx, SETTLE).pop().unwrap();
    assert_eq!(dropdown.variant, Variant::Dropdown);
    assert!(dropdown.painted.is_some());
    browser.keys(cx, "cmd-t");
    let floating = capture(&browser, cx);
    assert_eq!(floating.variant, Variant::Floating);
    assert!(floating.painted.is_some());
    browser.keys(cx, "escape");
    assert!(
        roll(&browser, cx, 8)
            .iter()
            .all(|frame| frame.painted.is_none())
    );

    browser.keys(cx, "cmd-l");
    assert!(roll(&browser, cx, SETTLE).last().unwrap().painted.is_some());
    browser.update(cx, |view, window, cx| {
        view.run_command("newTab", window, cx);
        assert_eq!(view.panel.variant, Variant::Floating);
        view.run_command("closeTab", window, cx);
        assert!(!view.panel.is_open());
    });
    let closed = roll(&browser, cx, 8);
    motion_clock::run_freely();
    assert!(closed.iter().all(|frame| frame.painted.is_none()));
}

#[test]
fn the_checker_catches_an_overshoot_a_jump_and_a_dropped_frame() {
    let out = Series {
        case: "synthetic",
        phase: "open",
        what: "height",
        values: vec![0.0, 40.0, 90.0, 104.0, 100.0],
        slop: PT,
        drive: Drive::timed(140),
    }
    .check(10);
    assert!(out.iter().any(|v| v.what.contains("overshoots")), "{out:?}");
    let out = Series {
        case: "synthetic",
        phase: "open",
        what: "height",
        values: vec![0.0, 100.0, 100.0],
        slop: PT,
        drive: Drive::timed(140),
    }
    .check(10);
    assert!(out.iter().any(|v| v.what.contains("jumps")), "{out:?}");
    let out = Series {
        case: "synthetic",
        phase: "open",
        what: "height",
        values: vec![0.0, 30.0, 30.0, 60.0, 80.0, 90.0, 100.0],
        slop: PT,
        drive: Drive::timed(140),
    }
    .check(10);
    assert!(
        out.iter().any(|v| v.what.contains("dropped frame")),
        "{out:?}"
    );
}

const ROW_TEXTS: [&str; 4] = ["", "zqxj", "site3", "site"];

#[derive(Debug)]
struct ListFrame {
    panel: f32,
    viewport: Option<f32>,
    drawn_rows: usize,
    glass: Option<Bounds<Pixels>>,
    outline: Option<Bounds<Pixels>>,
}

fn list_frame(browser: &Browser, cx: &mut TestAppContext) -> ListFrame {
    cx.in_window(browser.handle.into(), |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
        let scale = window.scale_factor();
        let outline = window.debug_bounds("command-panel");
        let viewport = window
            .debug_bounds("command-suggestions-viewport")
            .map(|b| f32::from(b.size.height));
        let drawn_rows = (0..32)
            .filter(|i| window.debug_bounds(&format!("suggestion-{i}")).is_some())
            .count();
        let glass = outline.and_then(|outline| {
            window
                .rendered_scene()
                .flatten_groups()
                .liquid_glass_regions
                .iter()
                .map(|region| {
                    let b = region.bounds;
                    Bounds::new(
                        gpui::point(px(b.origin.x.0 / scale), px(b.origin.y.0 / scale)),
                        size(px(b.size.width.0 / scale), px(b.size.height.0 / scale)),
                    )
                })
                .filter(|region| region.contains(&outline.center()))
                .max_by(|a, b| {
                    let area =
                        |r: &Bounds<Pixels>| f32::from(r.size.height) * f32::from(r.size.width);
                    area(a).total_cmp(&area(b))
                })
        });
        ListFrame {
            panel: outline.map_or(0.0, |b| f32::from(b.size.height)),
            viewport,
            drawn_rows,
            glass,
            outline,
        }
    })
}

fn enter_text(browser: &Browser, cx: &mut TestAppContext, text: &str) {
    if text.is_empty() {
        browser.keys(cx, "cmd-a backspace");
    } else {
        browser.keys(cx, "cmd-a");
        browser.typed(cx, text);
    }
}

fn list_violations(label: &str, variant: Variant, rest: f32, frames: &[ListFrame]) -> Vec<String> {
    let pitch = crate::omnibox::view::ROW_HEIGHT + 2.0 * crate::omnibox::view::ROW_GAP_Y;
    let below = crate::omnibox::view::list_below(variant);
    let mut out = Vec::new();
    for (n, frame) in frames.iter().enumerate() {
        match frame.viewport {
            Some(height) => {
                let painted = frame.drawn_rows as f32 * pitch + below;
                if height > painted + PT {
                    out.push(format!(
                        "{label} frame {n}: the list shows {height:.2}pt but only {} rows ({painted:.2}pt) are painted in it",
                        frame.drawn_rows
                    ));
                }
                if height <= 0.0 {
                    out.push(format!("{label} frame {n}: an empty list is laid out"));
                }
            }
            None if (frame.panel - rest).abs() > 0.01 => out.push(format!(
                "{label} frame {n}: with no list the bar is {:.2}pt, at rest it is {rest:.2}pt",
                frame.panel
            )),
            None => {}
        }
        if let (Some(glass), Some(outline)) = (frame.glass, frame.outline) {
            let gap = [
                f32::from(glass.top() - outline.top()),
                f32::from(glass.bottom() - outline.bottom()),
                f32::from(glass.left() - outline.left()),
                f32::from(glass.right() - outline.right()),
            ];
            if gap.iter().any(|g| g.abs() > PT) {
                out.push(format!(
                    "{label} frame {n}: the glass {glass:?} does not cover the bar {outline:?}"
                ));
            }
        }
    }
    out
}

#[gpui::test]
fn every_row_count_change_keeps_the_bar_on_its_painted_rows(cx: &mut TestAppContext) {
    let _clock = SteppedClock::start();
    let mut found = Vec::new();
    for opener in [
        Opener::ToolbarField,
        Opener::NewTabHero,
        Opener::SidebarField,
    ] {
        let browser = stage(cx, opener);
        browser.visual(cx).composite_mac_glass(true);
        crate::look::note_liquid_glass_available(true);
        browser.patch(cx, SettingsPatch::new().set("interfaceStyle", "glass"));
        browser.keys(cx, opener.keys());
        roll(&browser, cx, 20);
        let rest = list_frame(&browser, cx);
        assert!(
            rest.viewport.is_none() && rest.panel > 0.0,
            "{opener:?} {rest:?}"
        );
        assert!(rest.glass.is_some(), "{opener:?}: the bar has native glass");
        let mut counts = std::collections::BTreeSet::new();
        for from in ROW_TEXTS {
            for to in ROW_TEXTS {
                enter_text(&browser, cx, from);
                roll(&browser, cx, 12);
                let before = list_frame(&browser, cx).drawn_rows;
                enter_text(&browser, cx, to);
                let mut frames = vec![list_frame(&browser, cx)];
                for _ in 0..12 {
                    step(cx);
                    frames.push(list_frame(&browser, cx));
                }
                let after = browser.view(cx, |v| v.panel.result.items.len());
                counts.insert(after);
                let label =
                    format!("[{opener:?} {from:?} ({before} rows) -> {to:?} ({after} rows)]");
                found.extend(list_violations(
                    &label,
                    opener.variant(),
                    rest.panel,
                    &frames,
                ));
                if before == 0
                    && let Some(height) = frames[0].viewport
                {
                    found.push(format!(
                        "{label} frame 0: a list opening from no rows is already {height:.2}pt tall"
                    ));
                }
                if frames.last().is_some_and(|f| f.drawn_rows != after) {
                    found.push(format!(
                        "{label}: settled with {} rows drawn",
                        frames[12].drawn_rows
                    ));
                }
            }
        }
        assert!(
            counts.len() >= 3,
            "{opener:?}: the texts reach only {counts:?} row counts"
        );
        browser.update(cx, |_, window, _| window.remove_window());
    }
    assert!(
        found.is_empty(),
        "{} violation(s):\n{}",
        found.len(),
        found.join("\n")
    );
}

#[test]
fn the_list_checker_catches_unpainted_glass_a_padded_empty_list_and_a_lagging_plate() {
    let bar = |top: f32, height: f32| {
        Some(Bounds::new(
            gpui::point(px(0.), px(top)),
            size(px(600.), px(height)),
        ))
    };
    let frames = [
        ListFrame {
            panel: 400.0,
            viewport: Some(287.0),
            drawn_rows: 0,
            glass: bar(0.0, 400.0),
            outline: bar(0.0, 400.0),
        },
        ListFrame {
            panel: 115.0,
            viewport: None,
            drawn_rows: 0,
            glass: bar(0.0, 115.0),
            outline: bar(0.0, 115.0),
        },
        ListFrame {
            panel: 200.0,
            viewport: Some(80.0),
            drawn_rows: 2,
            glass: bar(0.0, 160.0),
            outline: bar(0.0, 200.0),
        },
    ];
    let out = list_violations("synthetic", Variant::Hero, 113.0, &frames);
    assert!(
        out.iter()
            .any(|v| v.contains("frame 0") && v.contains("only 0 rows")),
        "{out:?}"
    );
    assert!(
        out.iter()
            .any(|v| v.contains("frame 1") && v.contains("at rest")),
        "{out:?}"
    );
    assert!(
        out.iter()
            .any(|v| v.contains("frame 2") && v.contains("glass")),
        "{out:?}"
    );
}
