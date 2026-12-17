use std::time::{Duration, Instant};

use ardia_state::settings::SelectedTopApp;
use ardia_theme::{IconTheme, RgbaColor};
use gpui::{Hsla, Rgba};

use super::*;
use crate::primitives::theme_bridge::hsla;
use crate::sidebar::pinned_grid::{TileLook, TileStyle};
use crate::sidebar::row_look;

const LOOK: LookKey = (true, false, false, SelectedTopApp::Ring);
const PITCH: [f32; 2] = [61.0, 47.0];
const STRIPE: u32 = 0x635BFF;
const GITHUB: u32 = 0x24292F;

fn colour(hex: u32) -> Hsla {
    hsla(RgbaColor::hex(hex))
}

fn swatch(hex: u32) -> TileSwatch {
    TileSwatch::flat(TileLook {
        fill: colour(hex),
        ring: Some((gpui::white().opacity(0.3), 3.0)),
        inner: None,
        white_glyph: true,
    })
}

fn cell(index: usize) -> [f32; 2] {
    [
        (index % 3) as f32 * PITCH[0] + 27.5,
        (index / 3) as f32 * PITCH[1] + 20.5,
    ]
}

fn seen(key: &str, index: usize, hex: u32) -> Seen {
    Seen {
        key: key.to_owned(),
        tab: key.to_owned(),
        center: cell(index),
        swatch: Some(swatch(hex)),
    }
}

fn spots(key: &str) -> Option<[f32; 2]> {
    let index = match key {
        "gmail" => 0,
        "x" => 1,
        "github" => 2,
        "stripe" => 3,
        "youtube" => 4,
        "photos" => 5,
        _ => return None,
    };
    Some(cell(index))
}

fn index_of(key: &str) -> usize {
    ["gmail", "x", "github", "stripe", "youtube", "photos"]
        .iter()
        .position(|k| *k == key)
        .unwrap_or_default()
}

fn brand(key: &str) -> u32 {
    match key {
        "gmail" => 0xD9503F,
        "x" => 0x0F1419,
        "github" => GITHUB,
        "youtube" => 0xFF0033,
        "photos" => 0x4F9A5E,
        _ => STRIPE,
    }
}

fn switch(track: &mut Track, key: &str, now: Instant) -> bool {
    track.step(
        LOOK,
        Some(seen(key, index_of(key), brand(key))),
        &spots,
        PITCH,
        false,
        now,
    )
}

const TILE: Outline = Outline {
    width: 55.0,
    height: 41.0,
    radius: 10.0,
};

fn coverage(fx: &TileEffect, s: f32) -> f32 {
    fx.ring_lit(&TILE, s)
}

fn perimeter() -> Vec<f32> {
    (0..96).map(|i| i as f32 / 96.0).collect()
}

fn param_at(outline: &Outline, at: [f32; 2]) -> f32 {
    (0..4096)
        .map(|i| i as f32 / 4096.0)
        .min_by(|a, b| {
            let gap = |s: f32| {
                let [x, y] = outline.point(s);
                (x - at[0]).hypot(y - at[1])
            };
            gap(*a).total_cmp(&gap(*b))
        })
        .unwrap_or(0.0)
}

fn unit(v: [f32; 2]) -> [f32; 2] {
    let length = v[0].hypot(v[1]);
    [v[0] / length, v[1] / length]
}

fn fill_toward(u: [f32; 2], progress: f32, phase: Phase) -> TileEffect {
    TileEffect {
        phase,
        u: unit(u),
        progress,
        from: swatch(STRIPE),
        to: swatch(GITHUB),
        blend: None,
    }
}

#[test]
fn the_outline_walks_its_perimeter_by_arc_length_and_finds_the_facing_point() {
    for outline in [
        TILE,
        Outline::new(120.0, 41.0, 10.0),
        Outline::new(55.0, 34.0, 9.0),
        Outline::new(30.0, 30.0, 6.0),
    ] {
        let length = outline.length();
        let step = 1.0 / 512.0;
        for i in 0..512 {
            let s = i as f32 * step;
            let [ax, ay] = outline.point(s);
            let [bx, by] = outline.point(s + step);
            let chord = (bx - ax).hypot(by - ay);
            assert!(
                (chord - step * length).abs() < 0.05,
                "{outline:?} at {s}: {chord}"
            );
        }
        let (hw, hh) = (outline.width * 0.5, outline.height * 0.5);
        let [x, y] = outline.point(outline.facing([0.0, -1.0]));
        assert!(x.abs() < 1.0 && (y + hh).abs() < 1e-3, "top {x},{y}");
        let [x, y] = outline.point(outline.facing([1.0, 0.0]));
        assert!((x - hw).abs() < 1e-3 && y.abs() < 1.0, "right {x},{y}");
        let [x, y] = outline.point(outline.facing(unit([122.0, -47.0])));
        assert!(x > hw - outline.radius - 1.0 && y < 0.0, "diagonal {x},{y}");
    }
}

#[test]
fn top_to_bottom_fill_hugs_the_sides_before_the_far_edge() {
    let (hw, hh) = (TILE.width * 0.5, TILE.height * 0.5);
    let top = param_at(&TILE, [0.0, -hh]);
    let bottom = param_at(&TILE, [0.0, hh]);
    let left = param_at(&TILE, [-hw, -hh * 0.4]);
    let right = param_at(&TILE, [hw, -hh * 0.4]);
    let half = fill_toward([0.0, 1.0], 0.5, Phase::Fill);
    assert_eq!(coverage(&half, top), 1.0);
    assert_eq!(coverage(&half, left), 1.0);
    assert_eq!(coverage(&half, right), 1.0);
    assert_eq!(coverage(&half, bottom), 0.0);
    for s in perimeter() {
        let mirror = param_at(&TILE, {
            let [x, y] = TILE.point(s);
            [-x, y]
        });
        assert!((coverage(&half, s) - coverage(&half, mirror)).abs() < 0.05);
    }
    assert_eq!(
        coverage(&fill_toward([0.0, 1.0], 0.9, Phase::Fill), bottom),
        0.0
    );
    assert_eq!(
        coverage(&fill_toward([0.0, 1.0], 1.0, Phase::Fill), bottom),
        1.0
    );
    let drain = fill_toward([0.0, 1.0], 0.5, Phase::Drain);
    assert_eq!(coverage(&drain, bottom), 1.0);
    assert_eq!(coverage(&drain, top), 0.0);
    assert!(half.core() < 0.05 && fill_toward([0.0, 1.0], 1.0, Phase::Fill).core() == 1.0);
}

#[test]
fn drains_and_fills_start_and_settle_without_a_pop() {
    for phase in [Phase::Drain, Phase::Fill] {
        for progress in [0.0, 1.0] {
            let fx = fill_toward([122.0, -47.0], progress, phase);
            for s in perimeter() {
                assert!(
                    (coverage(&fx, s) - fx.presence()).abs() < 1e-4,
                    "{phase:?} {progress}"
                );
            }
            assert_eq!(fx.core(), fx.presence());
        }
    }
    let settled = fill_toward([122.0, -47.0], 1.0, Phase::Fill);
    let (got, want) = (
        Rgba::from(settled.tint(colour(STRIPE), colour(GITHUB))),
        Rgba::from(colour(GITHUB)),
    );
    assert!((got.r - want.r).abs() < 1e-3 && (got.b - want.b).abs() < 1e-3);
}

#[test]
fn stripe_to_github_drains_into_the_top_right_and_fills_from_the_bottom_left() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    assert!(!switch(&mut track, "stripe", t0));
    assert!(switch(&mut track, "github", t0));
    let total = total_ms((2.0f32).hypot(1.0));
    let at = |share: f32| t0 + Duration::from_secs_f32(total * share / 1000.0);
    let drain = track.effect("stripe", at(0.45)).expect("stripe drains");
    let fill = track.effect("github", at(0.45)).expect("github fills");
    assert_eq!((drain.phase, fill.phase), (Phase::Drain, Phase::Fill));
    assert!(drain.u[0] > 0.0 && drain.u[1] < 0.0);
    assert_eq!(drain.u, fill.u);
    assert!(drain.progress > 0.0 && drain.progress < 1.0);
    assert!(fill.progress > 0.0 && fill.progress < 1.0);
    let early = track.effect("github", at(0.1)).expect("github waits");
    assert_eq!(early.progress, 0.0);
    let mid = track.effect("stripe", at(0.45)).expect("stripe mid drain");
    let corner = |x: f32, y: f32| param_at(&TILE, [x * TILE.width * 0.5, y * TILE.height * 0.5]);
    assert!(coverage(&mid, corner(0.9, -1.0)) > coverage(&mid, corner(-0.9, 1.0)));
    assert!(track.moving(at(0.99)));
    assert!(!track.moving(at(1.01)));
    assert!(track.effect("github", at(1.01)).is_none());
    assert!(track.effect("youtube", at(0.45)).is_none());
}

#[test]
fn the_handoff_never_leaves_both_tiles_empty() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    switch(&mut track, "github", t0);
    let total = total_ms((2.0f32).hypot(1.0)) as u64;
    for ms in 0..total {
        let now = t0 + Duration::from_millis(ms);
        let lit = |key: &str| track.effect(key, now).map_or(0.0, |fx| fx.presence());
        let shown = lit("stripe") + lit("github");
        assert!(shown >= 0.35, "{ms} ms: only {shown} of a tile is lit");
    }
}

#[test]
fn a_mid_flight_retarget_drains_the_half_filled_tile_from_where_it_stands() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    switch(&mut track, "github", t0);
    let t1 = t0 + Duration::from_millis(60);
    let before = track.effect("github", t1).expect("github fills");
    assert!(before.progress > 0.1 && before.progress < 0.9);
    switch(&mut track, "youtube", t1);
    let after = track.effect("github", t1).expect("github drains");
    assert_eq!(after.phase, Phase::Drain);
    assert!((after.presence() - before.presence()).abs() < 1e-4);
    let stripe = track.effect("stripe", t1).expect("stripe keeps draining");
    assert_eq!(stripe.phase, Phase::Drain);
    assert!(track.effect("youtube", t1).is_some());
    let later = t1 + Duration::from_millis(400);
    assert!(!track.moving(later));
}

#[test]
fn a_reversal_refills_the_draining_tile_from_its_remaining_pool() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "youtube", t0);
    switch(&mut track, "x", t0);
    let t1 = t0 + Duration::from_millis(20);
    let draining = track.effect("youtube", t1).expect("youtube drains");
    assert!(draining.progress > 0.02 && draining.progress < 0.9);
    switch(&mut track, "youtube", t1);
    let filling = track.effect("youtube", t1).expect("youtube refills");
    assert_eq!(filling.phase, Phase::Fill);
    assert!(filling.u[1] > 0.0 && draining.u[1] < 0.0);
    for s in perimeter() {
        let (was, now) = (coverage(&draining, s), coverage(&filling, s));
        assert!((was - now).abs() < 2e-3, "{s}: {was} then {now}");
    }
    let next = track
        .effect("youtube", t1 + Duration::from_millis(8))
        .expect("youtube keeps filling");
    assert!(next.progress > filling.progress);
    assert!(track.effect("x", t1).is_none());
}

#[test]
fn rapid_switching_keeps_at_most_three_tiles_draining() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "gmail", t0);
    for (step, key) in ["x", "github", "stripe", "youtube", "photos", "gmail"]
        .iter()
        .enumerate()
    {
        switch(
            &mut track,
            key,
            t0 + Duration::from_millis(80 * step as u64 + 80),
        );
    }
    let now = t0 + Duration::from_millis(80 * 6);
    let drains = track
        .runs
        .iter()
        .filter(|run| run.phase == Phase::Drain)
        .count();
    assert!(drains <= 3);
    assert_eq!(
        track.runs.iter().filter(|r| r.phase == Phase::Fill).count(),
        1
    );
    assert!(track.moving(now));
}

#[test]
fn leaving_or_entering_the_grid_fades_in_place_and_the_first_frame_never_animates() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    assert!(!switch(&mut track, "stripe", t0));
    assert!(track.step(LOOK, None, &spots, PITCH, false, t0));
    let out = track
        .effect("stripe", t0 + Duration::from_millis(55))
        .expect("fades out");
    assert!(!out.directional());
    assert!(out.presence() > 0.0 && out.presence() < 1.0);
    let back = t0 + Duration::from_millis(500);
    assert!(switch(&mut track, "github", back));
    let into = track.effect("github", back).expect("fades in");
    assert!(!into.directional());
    assert_eq!(into.tint(into.from.wash, into.to.wash).a, 0.0);
    let mut changed = track.clone();
    let mut dark_glass = LOOK;
    dark_glass.1 = true;
    assert!(!changed.step(
        dark_glass,
        Some(seen("x", 1, GITHUB)),
        &spots,
        PITCH,
        false,
        back
    ));
    assert!(!changed.moving(back));
}

#[test]
fn a_folder_swapping_its_shown_member_crossfades_in_place() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    let member = |tab: &str, hex: u32| Seen {
        key: "folder:work".into(),
        tab: tab.into(),
        center: cell(0),
        swatch: Some(swatch(hex)),
    };
    track.step(LOOK, Some(member("mail", STRIPE)), &spots, PITCH, false, t0);
    assert!(track.step(LOOK, Some(member("docs", GITHUB)), &spots, PITCH, false, t0));
    let fx = track.effect("folder:work", t0).expect("crossfades");
    assert_eq!(fx.phase, Phase::Fill);
    assert!(!fx.directional());
    assert_eq!(fx.from.wash, colour(STRIPE));
}

#[test]
fn a_joined_split_tile_takes_the_drain_without_painting_a_fill() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    let joined = Seen {
        swatch: None,
        ..seen("youtube", 4, GITHUB)
    };
    assert!(track.step(LOOK, Some(joined), &spots, PITCH, false, t0));
    assert!(track.effect("stripe", t0).is_some());
    assert!(track.effect("youtube", t0).is_none());
}

#[test]
fn reduced_motion_swaps_instantly_and_closing_the_window_forgets_every_track() {
    let win = "tile-fx-window";
    let owner = track_key(win, Surface::Sidebar, "profile");
    crate::sidebar::motion_clock::step_by_hand();
    step(
        &owner,
        LOOK,
        Some(seen("stripe", 3, STRIPE)),
        &spots,
        PITCH,
        true,
    );
    assert!(step(
        &owner,
        LOOK,
        Some(seen("github", 2, GITHUB)),
        &spots,
        PITCH,
        true
    ));
    assert!(in_motion(win));
    assert!(effect(win, Surface::Sidebar, "profile", "github").is_some());
    assert!(effect(win, Surface::Sidebar, "other", "github").is_none());
    assert!(effect(win, Surface::Strip, "profile", "github").is_none());
    crate::sidebar::motion_clock::note_still(true);
    assert!(!step(
        &owner,
        LOOK,
        Some(seen("x", 1, GITHUB)),
        &spots,
        PITCH,
        true
    ));
    assert!(!in_motion(win));
    crate::sidebar::motion_clock::note_still(false);
    assert_eq!(
        crate::window::forget::kept_named(win, "tile_transition::TRACKS"),
        1
    );
    crate::window::forget::forget_registered(win);
    assert_eq!(
        crate::window::forget::kept_named(win, "tile_transition::TRACKS"),
        0
    );
    crate::sidebar::motion_clock::run_freely();
}

#[test]
fn the_oklab_bridge_from_stripe_blue_to_github_charcoal_stays_cool_and_never_greys_through_black() {
    let bridge = Rgba::from(mix(colour(STRIPE), colour(GITHUB), 0.5));
    assert!(bridge.b > bridge.r && bridge.b > bridge.g);
    assert!(bridge.b > 0.3);
    let fading = Rgba::from(mix(colour(STRIPE), Hsla::transparent_black(), 0.5));
    let stripe = Rgba::from(colour(STRIPE));
    assert!((fading.r - stripe.r).abs() < 1e-3 && (fading.b - stripe.b).abs() < 1e-3);
    assert!((fading.a - 0.5).abs() < 1e-4);
}

#[test]
fn swatches_follow_every_selected_top_app_mode() {
    let state = ardia_state::BrowserState::from_session(
        ardia_state::persistence::session::SessionData::fresh(
            ardia_state::persistence::session::LoadOptions::default(),
        ),
        0,
    );
    let template = IconTheme::Template {
        mean: RgbaColor::hex(STRIPE),
        spread: 0.0,
    };
    let blur = IconTheme::Blur {
        mean: RgbaColor::hex(0xEA4335),
        spread: 0.4,
    };
    for appearance in [gpui::WindowAppearance::Dark, gpui::WindowAppearance::Light] {
        let mut look = crate::look::Look::new(&state, "missing", appearance);
        let style = |quiet: bool, mode: SelectedTopApp| TileStyle {
            quiet,
            tokens: row_look::sidebar_tokens(look.dark, false),
            mode,
        };
        look.glass = false;
        let classic = TileSwatch::of(template, &look, style(false, SelectedTopApp::Ring));
        assert_eq!(classic.wash, colour(STRIPE));
        assert!(classic.look.white_glyph && classic.settle == Settle::Flat);
        let blurred = TileSwatch::of(blur, &look, style(false, SelectedTopApp::Ring));
        assert_eq!(blurred.settle, Settle::Backdrop);
        let outline = TileSwatch::of(template, &look, style(false, SelectedTopApp::Outline));
        assert_eq!(outline.wash.a, 0.0);
        assert!(outline.look.ring.is_some());
        let quiet = TileSwatch::of(template, &look, style(true, SelectedTopApp::Ring));
        assert_eq!(
            quiet.wash,
            row_look::sidebar_tokens(look.dark, false).quiet_tile_live
        );
        look.glass = true;
        let glass = TileSwatch::of(template, &look, style(false, SelectedTopApp::Ring));
        assert_eq!(glass.settle, Settle::Glass(template));
        assert_eq!(glass.look.fill.a, 0.0);
        assert!(glass.wash.a > 0.0 && !glass.look.white_glyph);
        let clear = TileSwatch::of(
            IconTheme::Default,
            &look,
            style(false, SelectedTopApp::Ring),
        );
        assert!(clear.wash.a > 0.0);
        let glass_outline = TileSwatch::of(template, &look, style(false, SelectedTopApp::Outline));
        assert_eq!(glass_outline.settle, Settle::Flat);
    }
}

fn leave(track: &mut Track, now: Instant) -> bool {
    track.step(LOOK, None, &spots, PITCH, false, now)
}

#[test]
fn an_exit_before_the_fill_shows_never_flashes_and_a_partial_fill_fades_from_what_shows() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    switch(&mut track, "github", t0);
    leave(&mut track, t0 + Duration::from_millis(5));
    assert!(
        track
            .effect("github", t0 + Duration::from_millis(5))
            .is_none()
    );
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    switch(&mut track, "github", t0);
    let t1 = t0 + Duration::from_millis(45);
    let shown = track.effect("github", t1).expect("github fills").presence();
    assert!(shown > 0.05 && shown < 0.95);
    leave(&mut track, t1);
    let fading = track.effect("github", t1).expect("github fades");
    assert_eq!(fading.phase, Phase::Drain);
    assert!((fading.on_screen().wash.a - shown * colour(GITHUB).a).abs() < 0.02);
}

#[test]
fn fade_outs_share_the_three_drain_cap() {
    let t0 = crate::sidebar::motion_clock::now();
    let at = |ms: u64| t0 + Duration::from_millis(ms);
    let mut track = Track::default();
    switch(&mut track, "gmail", t0);
    leave(&mut track, at(1));
    for (n, key) in ["x", "github", "stripe", "youtube"].iter().enumerate() {
        let picked = 5 + 25 * n as u64;
        switch(&mut track, key, at(picked));
        leave(&mut track, at(picked + 20));
    }
    let drains = track
        .runs
        .iter()
        .filter(|run| run.phase == Phase::Drain)
        .count();
    assert_eq!(drains, 3);
    assert!(track.effect("gmail", at(100)).is_none());
}

#[test]
fn reselecting_a_fading_pin_resumes_from_what_shows() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    leave(&mut track, t0);
    let t1 = t0 + Duration::from_millis(30);
    let before = track
        .effect("stripe", t1)
        .expect("stripe fades")
        .on_screen()
        .wash
        .a;
    assert!(before > 0.1 && before < 0.9);
    switch(&mut track, "stripe", t1);
    let after = track
        .effect("stripe", t1)
        .expect("stripe returns")
        .on_screen()
        .wash
        .a;
    assert!((after - before).abs() < 0.02, "{before} then {after}");
}

#[test]
fn an_interrupted_folder_crossfade_resumes_from_the_colour_on_screen() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    let member = |tab: &str, hex: u32| Seen {
        key: "folder:work".into(),
        tab: tab.into(),
        center: cell(0),
        swatch: Some(swatch(hex)),
    };
    track.step(LOOK, Some(member("mail", STRIPE)), &spots, PITCH, false, t0);
    track.step(LOOK, Some(member("docs", GITHUB)), &spots, PITCH, false, t0);
    let t1 = t0 + Duration::from_millis(40);
    let before = track
        .effect("folder:work", t1)
        .expect("crossfades")
        .on_screen()
        .wash;
    track.step(LOOK, Some(member("mail", STRIPE)), &spots, PITCH, false, t1);
    let after = track
        .effect("folder:work", t1)
        .expect("crossfades back")
        .on_screen()
        .wash;
    let (b, a) = (Rgba::from(before), Rgba::from(after));
    assert!(
        (b.r - a.r).abs() < 0.01 && (b.b - a.b).abs() < 0.01,
        "{b:?} then {a:?}"
    );
}

#[test]
fn a_half_filled_tile_retargeted_onward_keeps_its_lit_edge() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "gmail", t0);
    switch(&mut track, "x", t0);
    let t1 = t0 + Duration::from_millis(50);
    let before = track.effect("x", t1).expect("x fills");
    assert!(before.presence() > 0.1 && before.presence() < 0.9);
    switch(&mut track, "github", t1);
    let after = track.effect("x", t1).expect("x drains");
    assert_eq!(after.phase, Phase::Drain);
    for s in perimeter() {
        let (was, now) = (coverage(&before, s), coverage(&after, s));
        assert!((was - now).abs() < 2e-3, "{s}: {was} then {now}");
    }
}

#[test]
fn forgetting_an_emptied_grid_stops_a_phantom_drain_when_the_pin_returns() {
    let win = "tile-fx-empty";
    let owner = track_key(win, Surface::Sidebar, "profile");
    crate::sidebar::motion_clock::step_by_hand();
    step(
        &owner,
        LOOK,
        Some(seen("stripe", 3, STRIPE)),
        &spots,
        PITCH,
        true,
    );
    forget_track(win, Surface::Sidebar, "profile");
    assert!(!step(&owner, LOOK, None, &spots, PITCH, true));
    assert!(effect(win, Surface::Sidebar, "profile", "stripe").is_none());
    crate::window::forget::forget_registered(win);
    crate::sidebar::motion_clock::run_freely();
}

#[test]
fn resuming_a_draining_tile_from_a_third_tile_keeps_its_lit_arc() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "gmail", t0);
    switch(&mut track, "x", t0);
    let t1 = t0 + Duration::from_millis(40);
    switch(&mut track, "youtube", t1);
    let t2 = t1 + Duration::from_millis(30);
    let draining = track.effect("gmail", t2).expect("gmail still drains");
    assert_eq!(draining.phase, Phase::Drain);
    assert!(draining.presence() > 0.05 && draining.presence() < 0.95);
    switch(&mut track, "gmail", t2);
    let filling = track.effect("gmail", t2).expect("gmail refills");
    assert_eq!(filling.phase, Phase::Fill);
    for s in perimeter() {
        let (was, now) = (coverage(&draining, s), coverage(&filling, s));
        assert!((was - now).abs() < 2e-3, "{s}: {was} then {now}");
    }
}

#[test]
fn nested_arc_layers_stack_to_the_feathered_coverage() {
    for targets in [
        vec![1.0, 0.92, 0.75, 0.5, 0.25, 0.08],
        vec![0.3, 0.27, 0.2, 0.1, 0.02],
        vec![0.6, 0.4, 0.2],
    ] {
        let alphas = perimeter::ramp(&targets);
        for (at, target) in targets.iter().enumerate() {
            let shown = 1.0
                - alphas[at..]
                    .iter()
                    .map(|alpha| 1.0 - alpha)
                    .product::<f32>();
            assert!(
                (shown - target).abs() < 1e-4,
                "{targets:?} at {at}: {shown}"
            );
        }
    }
}

#[test]
fn an_adjacent_switch_takes_200_ms_and_the_farthest_220() {
    assert_eq!(total_ms(1.0), 200.0);
    assert_eq!(total_ms(1.5), 205.0);
    assert_eq!(total_ms(9.0), 220.0);
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    switch(&mut track, "youtube", t0);
    assert!(track.moving(t0 + Duration::from_millis(199)));
    assert!(!track.moving(t0 + Duration::from_millis(201)));
}

fn shown_tint(fx: &TileEffect) -> Rgba {
    Rgba::from(fx.tint(fx.from.wash, fx.to.wash))
}

fn same_tint(was: Rgba, now: Rgba) -> bool {
    (was.r - now.r).abs() < 2e-3 && (was.g - now.g).abs() < 2e-3 && (was.b - now.b).abs() < 2e-3
}

#[test]
fn a_sweep_that_changes_phase_keeps_the_tint_on_screen() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    switch(&mut track, "stripe", t0);
    switch(&mut track, "github", t0);
    let t1 = t0 + Duration::from_millis(60);
    let filling = track.effect("github", t1).expect("github fills");
    switch(&mut track, "youtube", t1);
    let draining = track.effect("github", t1).expect("github drains");
    assert_eq!(draining.phase, Phase::Drain);
    assert!(same_tint(shown_tint(&filling), shown_tint(&draining)));
    let later = track
        .effect("github", t1 + Duration::from_millis(30))
        .expect("github keeps draining");
    assert!(!same_tint(shown_tint(&draining), shown_tint(&later)));
    let mut track = Track::default();
    switch(&mut track, "gmail", t0);
    switch(&mut track, "x", t0);
    switch(&mut track, "youtube", t0 + Duration::from_millis(40));
    let t2 = t0 + Duration::from_millis(70);
    let leaving = track.effect("gmail", t2).expect("gmail drains");
    switch(&mut track, "gmail", t2);
    let returning = track.effect("gmail", t2).expect("gmail refills");
    assert_eq!(returning.phase, Phase::Fill);
    assert!(same_tint(shown_tint(&leaving), shown_tint(&returning)));
}

#[test]
fn every_painted_trace_starts_from_its_own_facing_point() {
    let half = fill_toward([0.0, 1.0], 0.5, Phase::Fill);
    let plan = perimeter::plan(&half, TILE, 1.0, 1.0);
    assert!(!plan.strokes.is_empty() && !plan.bands.is_empty());
    for stroke in &plan.strokes {
        let [x, _] = stroke
            .outline
            .point((stroke.span[0] + stroke.span[1]) * 0.5);
        assert!(x.abs() < 0.5, "ring centred at {x} on {:?}", stroke.outline);
    }
    for band in &plan.bands {
        let [x, _] = TILE.point((band.span[0] + band.span[1]) * 0.5);
        assert!(x.abs() < 0.5, "band centred at {x}");
    }
}

#[test]
fn the_widest_band_stays_inside_the_rounded_tile() {
    for (outline, presence) in [
        (Outline::new(55.0, 34.0, 8.0), 0.95),
        (Outline::new(55.0, 41.0, 10.0), 0.9),
        (Outline::new(30.0, 28.0, 7.0), 0.95),
    ] {
        let fx = fill_toward([122.0, -47.0], presence, Phase::Fill);
        let plan = perimeter::plan(&fx, outline, 1.0, 1.0);
        let deepest = plan.bands.iter().map(|band| band.depth).fold(0.0, f32::max);
        assert!(
            deepest > outline.radius,
            "{deepest} must exceed the corner radius"
        );
        for band in &plan.bands {
            let (outer, inner) = perimeter::band_polygon(&outline, band);
            for point in outer.iter().chain(&inner) {
                assert!(
                    outline.contains(*point, 0.01),
                    "{point:?} leaves {outline:?}"
                );
            }
            let floor = outline.inset(band.depth.min(outline.width.min(outline.height) * 0.5));
            for point in &inner {
                assert!(
                    floor.contains(*point, 0.01),
                    "{point:?} overshoots {floor:?}"
                );
            }
        }
    }
}

#[test]
fn hiding_a_surface_forgets_its_tracks_so_returning_shows_no_stale_selection() {
    let win = "tile-fx-layout";
    crate::sidebar::motion_clock::step_by_hand();
    let sidebar = track_key(win, Surface::Sidebar, "profile");
    step(
        &sidebar,
        LOOK,
        Some(seen("stripe", 3, STRIPE)),
        &spots,
        PITCH,
        true,
    );
    forget_surface(win, Surface::Strip);
    assert_eq!(
        crate::window::forget::kept_named(win, "tile_transition::TRACKS"),
        1
    );
    forget_surface(win, Surface::Sidebar);
    assert!(!step(&sidebar, LOOK, None, &spots, PITCH, true));
    assert!(effect(win, Surface::Sidebar, "profile", "stripe").is_none());
    crate::window::forget::forget_registered(win);
    crate::sidebar::motion_clock::run_freely();
}

fn ringless(hex: u32) -> TileSwatch {
    TileSwatch::flat(TileLook {
        fill: colour(hex),
        ring: None,
        inner: None,
        white_glyph: false,
    })
}

#[test]
fn a_retargeted_fill_keeps_the_white_glyph_it_was_showing() {
    let t0 = crate::sidebar::motion_clock::now();
    let mut track = Track::default();
    let plain = Seen {
        swatch: Some(ringless(0x8A8F98)),
        ..seen("stripe", 3, STRIPE)
    };
    track.step(LOOK, Some(plain), &spots, PITCH, false, t0);
    switch(&mut track, "github", t0);
    let t1 = t0 + Duration::from_millis(50);
    let filling = track.effect("github", t1).expect("github fills");
    assert!(filling.white_mix() > 0.0 && filling.white_mix() < 1.0);
    assert!(filling.tinted().look.white_glyph);
    switch(&mut track, "youtube", t1);
    let draining = track.effect("github", t1).expect("github drains");
    assert!((draining.white_mix() - filling.white_mix()).abs() < 1e-4);
    assert!(draining.on_screen().look.white_glyph);
}

#[test]
fn a_sampled_swatch_carries_the_painted_ring() {
    let fx = TileEffect {
        phase: Phase::Fill,
        u: [0.0, 1.0],
        progress: 0.5,
        from: ringless(STRIPE),
        to: swatch(GITHUB),
        blend: None,
    };
    let (painted_from, painted_to, width) = fx.edge(|look| look.ring).expect("a ring is painted");
    let (ring, sampled_width) = fx.tinted().look.ring.expect("the sample keeps the ring");
    assert_eq!(sampled_width, width);
    assert_eq!(width, 3.0);
    assert_eq!(ring, fx.tint(painted_from, painted_to));
    assert!(ring.a > 0.0 && ring.a < 0.3);
    let even = TileEffect {
        from: swatch(STRIPE),
        ..fx
    };
    assert_eq!(even.tinted().look.ring.map(|(_, width)| width), Some(3.0));
}
