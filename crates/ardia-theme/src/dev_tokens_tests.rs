use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::*;
use crate::color::RgbaColor;
use crate::layout::{self, panel, tab_strip, toolbar};
use crate::motion::{self, live};
use crate::theme_file::{base_roles, revision};
use crate::theme_look::{home_sidebar_width, themed_metrics};
use crate::tokens::{self, TypeSize, radius, space};

const PATCH_OVER_PARSE: f64 = 6.0;

struct Clean;

impl Drop for Clean {
    fn drop(&mut self) {
        reset();
    }
}

fn clean() -> Clean {
    reset();
    Clean
}

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).expect("snapshot is JSON")
}

#[test]
fn toolbar_corners_respect_the_live_roles_and_the_available_space() {
    let _clean = clean();
    apply_json(r#"{"radius.toolbar":12,"radius.control":10}"#).expect("valid corners");
    for (compact, button, field, inner) in [(false, 12., 10., 7.), (true, 6., 5., 3.)] {
        let row = toolbar::live_row(compact);
        assert_eq!(
            (row.button_radius, row.field_radius, row.field_button_radius),
            (button, field, inner)
        );
    }
    apply_json(r#"{"radius.toolbar":0,"radius.control":0}"#).expect("square corners");
    for compact in [false, true] {
        let row = toolbar::live_row(compact);
        assert_eq!(
            (row.button_radius, row.field_radius, row.field_button_radius),
            (0., 0., 0.)
        );
    }
}

#[test]
fn group_header_tracks_the_card_without_crossing_the_border_or_row_midpoint() {
    use crate::layout::sidebar;
    let _clean = clean();
    for value in [0.0_f32, 0.25, 0.5, 1., 8., 12., 24., 256.] {
        apply_json(&json!({"radius.card":value}).to_string()).unwrap();
        let outer = value.min(sidebar::row_height() / 2.);
        assert_eq!(sidebar::group_radius(), outer);
        assert_eq!(
            sidebar::group_inner_radius(),
            (outer - sidebar::GROUP_BORDER).max(0.)
        );
    }
}

fn full_payload() -> Value {
    json!({
        "space": {"m": 11, "huge": 40},
        "radius.card": 14,
        "radius.chrome": 7.5,
        "radius.hero": 30,
        "type_size.body": 14,
        "type_size.display": 24,
        "glass.control_fill_share": 0.3,
        "glass.shadow_panel_scale": 2,
        "motion.base_ms": 180,
        "motion.peek_in_ms": 90,
        "spring.pill_response": 0.3,
        "spring.pill_damping": 0.75,
        "layout.card_inset": 6,
        "window_corner_radius": 20,
        "layout.toolbar_regular_height": 44,
        "layout.panel_row_height": 30,
        "layout.tab_strip_item_height": 36,
        "metrics": {"row_height": 30, "sidebar_width": 260},
        "colors": {"card": "#112233", "text_primary": "rgba(10, 20, 30, 0.5)"},
        "dark": {"tabSelectedBorder": ["#FF0000", "#00FF0080"], "grain": 0.25}
    })
}

#[test]
fn the_slot_table_matches_the_enum_and_every_name_is_unique() {
    assert_eq!(TokenSlot::all().count(), SLOT_COUNT);
    for (index, slot) in TokenSlot::all().enumerate() {
        assert_eq!(slot as usize, index, "{slot:?}");
        assert_eq!(TokenSlot::from_name(slot.name()), Some(slot));
        let (min, max) = slot.range();
        assert!(min < max, "{slot:?}");
    }
    let mut names: Vec<&str> = TokenSlot::all().map(TokenSlot::name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), SLOT_COUNT);
    assert_eq!(
        TokenSlot::from_name("window_corner_radius"),
        Some(TokenSlot::WindowCornerRadius)
    );
}

#[test]
fn nothing_changes_until_a_token_is_set() {
    let _clean = clean();
    assert_eq!(value(TokenSlot::SpaceM), None);
    assert_eq!(space::m(), space::M);
    assert_eq!(space::live(space::XL), space::XL);
    assert_eq!(space::live(7.0), 7.0);
    assert_eq!(radius::panel(), radius::PANEL);
    assert_eq!(layout::card_inset(), layout::CARD_INSET);
    assert_eq!(
        layout::window_corner_radius(),
        layout::DEFAULT_WINDOW_CORNER_RADIUS
    );
    assert_eq!(toolbar::live_row(false), toolbar::REGULAR);
    assert_eq!(toolbar::live_row(true), toolbar::COMPACT);
    assert_eq!(panel::inset(), panel::INSET);
    assert_eq!(panel::radius(), panel::RADIUS);
    assert_eq!(tab_strip::card_top(), tab_strip::CARD_TOP);
    assert_eq!(live::fast(), Duration::from_millis(motion::FAST_MS));
    assert_eq!(
        live::hover_out(),
        Duration::from_millis(motion::HOVER_OUT_MS)
    );
    assert_eq!(live::hover_in(), Duration::from_millis(motion::HOVER_IN_MS));
    assert_eq!(live::sidebar_show(), Spring::SIDEBAR_SHOW);
    assert_eq!(live::snappy(), Spring::SNAPPY);
    assert_eq!(tokens::display_points(), tokens::DISPLAY_POINTS);
    assert_eq!(tokens::hero_points(), tokens::HERO_POINTS);
    assert_eq!(f32_or(TokenSlot::GlassTintLift, 0.25), 0.25);
    assert_eq!(duration_ms_or(TokenSlot::PeekInMs, 150), 150);
    assert_eq!(snapshot_json(), "{}");
    assert_eq!(overlay_roles(tokens::DARK), tokens::DARK);
}

#[test]
fn a_full_patch_reaches_every_domain_and_reset_restores_the_defaults() {
    let _clean = clean();
    let stock_light = base_roles(false);
    let applied = apply_json(&full_payload().to_string()).expect("payload applies");
    assert_eq!(applied, 24);

    assert_eq!(space::m(), 11.0);
    assert_eq!(space::live(space::M), 11.0);
    assert_eq!(space::huge(), 40.0);
    assert_eq!(space::xs(), space::XS);
    assert_eq!(radius::card(), 14.0);
    assert_eq!(radius::chrome(), 7.5);
    assert_eq!(f32_or(TokenSlot::RadiusHero, 26.0), 30.0);
    assert_eq!(TypeSize::Body.points(), 14.0);
    assert_eq!(TypeSize::Body.line_height(), 17.0);
    assert_eq!(tokens::display_points(), 24.0);
    assert_eq!(f32_or(TokenSlot::GlassControlFillShare, 0.15), 0.3);
    assert_eq!(f32_or(TokenSlot::GlassShadowPanelScale, 1.25), 2.0);
    assert_eq!(live::base(), Duration::from_millis(180));
    assert_eq!(live::peek_in(), Duration::from_millis(90));
    assert_eq!(live::pill(), Spring::new(0.3_f32 as f64, 0.75));
    assert_eq!(live::smooth(), Spring::SMOOTH);
    assert_eq!(layout::card_inset(), 6.0);
    assert_eq!(layout::window_corner_radius(), 20.0);
    assert_eq!(layout::PageFrame::default_window(9.0).radius, 11.0);
    assert_eq!(toolbar::regular_height(), 44.0);
    assert_eq!(toolbar::live_row(false).field, toolbar::REGULAR.field);
    assert_eq!(toolbar::compact_height(), toolbar::COMPACT.height);
    assert_eq!(panel::row_height(), 30.0);
    assert_eq!(tab_strip::item_height(), 36.0);
    let metrics = themed_metrics().expect("dev metrics");
    assert_eq!(metrics.row_height, 30.0);
    assert_eq!(home_sidebar_width(), 260.0);

    let dark = base_roles(true);
    assert_eq!(dark.card, RgbaColor::rgba8(0x11, 0x22, 0x33, 1.0));
    assert_eq!(
        dark.text_primary,
        RgbaColor::rgba8(10, 20, 30, f32::from(0x80_u8) / 255.0)
    );
    assert_eq!(
        dark.tab_selected_border,
        [
            RgbaColor::rgba8(255, 0, 0, 1.0),
            RgbaColor::rgba8(0, 255, 0, f32::from(0x80_u8) / 255.0)
        ]
    );
    assert_eq!(dark.grain, 0.25);
    let light = base_roles(false);
    assert_eq!(light.card, RgbaColor::rgba8(0x11, 0x22, 0x33, 1.0));
    assert_eq!(light.tab_selected_border, stock_light.tab_selected_border);

    reset();
    assert_eq!(space::m(), space::M);
    assert_eq!(radius::panel(), radius::PANEL);
    assert_eq!(
        TypeSize::Body.line_height(),
        TypeSize::Body.base_line_height()
    );
    assert_eq!(live::pill(), Spring::PILL);
    assert_eq!(layout::card_inset(), layout::CARD_INSET);
    assert_eq!(toolbar::live_row(false), toolbar::REGULAR);
    assert_eq!(home_sidebar_width(), layout::DEFAULT_SIDEBAR_WIDTH);
    assert_eq!(base_roles(false), stock_light);
    assert_eq!(snapshot_json(), "{}");
}

#[test]
fn a_snapshot_replays_to_the_same_overrides() {
    let _clean = clean();
    apply_json(&full_payload().to_string()).expect("payload applies");
    let first = snapshot_json();
    let snapshot = parsed(&first);
    assert_eq!(snapshot["space.m"], json!(11));
    assert_eq!(snapshot["radius.chrome"], json!(7.5));
    assert_eq!(snapshot["glass.control_fill_share"], json!(0.3));
    assert_eq!(snapshot["spring.pill_response"], json!(0.3));
    assert_eq!(snapshot["layout.window_corner_radius"], json!(20));
    assert_eq!(snapshot["metrics.sidebar_width"], json!(260));
    assert_eq!(snapshot["dark"]["card"], json!("#112233"));
    assert_eq!(snapshot["dark"]["textPrimary"], json!("#0A141E80"));
    assert_eq!(
        snapshot["dark"]["tabSelectedBorder"],
        json!(["#FF0000", "#00FF0080"])
    );
    assert_eq!(snapshot["light"]["card"], json!("#112233"));
    let dark = base_roles(true);
    reset();
    assert_eq!(snapshot_json(), "{}");
    apply_json(&first).expect("snapshot applies");
    assert_eq!(snapshot_json(), first);
    assert_eq!(base_roles(true), dark);
}

#[test]
fn patches_merge_nulls_clear_and_reset_replaces() {
    let _clean = clean();
    apply_json(r##"{"space.m": 12, "radius.card": 3, "colors": {"accent": "#FF0000"}}"##)
        .expect("first patch");
    apply_json(r#"{"space.s": 9}"#).expect("second patch");
    assert_eq!((space::m(), space::s(), radius::card()), (12.0, 9.0, 3.0));
    assert_eq!(base_roles(true).accent, RgbaColor::rgba8(255, 0, 0, 1.0));

    apply_json(r#"{"space.m": null, "colors": {"accent": null}}"#).expect("clearing patch");
    assert_eq!((space::m(), space::s()), (space::M, 9.0));
    assert_ne!(base_roles(true).accent, RgbaColor::rgba8(255, 0, 0, 1.0));

    apply_json(r#"{"reset": true, "space.xl": 18}"#).expect("replacing patch");
    assert_eq!(parsed(&snapshot_json()), json!({"space.xl": 18}));

    apply_json(r#"{"reset": true}"#).expect("reset patch");
    assert_eq!(snapshot_json(), "{}");
    assert_eq!(value(TokenSlot::SpaceXl), None);
}

#[test]
fn a_bad_patch_changes_nothing_and_says_why() {
    let _clean = clean();
    apply_json(r#"{"space.m": 12}"#).expect("first patch");
    let before = snapshot_json();
    for (patch, problem) in [
        ("{", "isn't valid JSON"),
        ("[]", "must be a JSON object"),
        (
            r#"{"space.m": 1, "space.zz": 1}"#,
            "space.zz isn't a dev token",
        ),
        (
            r#"{"space.s": 4, "spring.pill_damping": 9}"#,
            "spring.pill_damping must be a number from 0.05 to 4",
        ),
        (
            r#"{"metrics.row_height": "tall"}"#,
            "metrics.row_height must be a number from 24 to 56",
        ),
        (
            r##"{"colors": {"nope": "#fff"}}"##,
            "colors.nope isn't a colour role",
        ),
        (
            r#"{"colors": {"card": "red"}}"#,
            "colors.card must be a colour",
        ),
        (
            r#"{"colors": {"nope": null}}"#,
            "colors.nope isn't a colour role",
        ),
        (
            r#"{"colors": 3}"#,
            "colors must be an object of colour roles",
        ),
        (r#"{"reset": "yes"}"#, "reset must be true or false"),
    ] {
        let error = apply_json(patch).expect_err(patch);
        assert!(error.contains(problem), "{patch}: {error}");
        assert_eq!(snapshot_json(), before, "{patch}");
    }
}

#[test]
fn every_change_moves_the_theme_revision() {
    let _clean = clean();
    let start = revision();
    apply_json(r#"{"radius.badge": 2}"#).expect("patch");
    let applied = revision();
    assert!(applied > start);
    apply_json(r##"{"light": {"card": "#000000"}}"##).expect("colour patch");
    let coloured = revision();
    assert!(coloured > applied);
    reset();
    assert!(revision() > coloured);
}

#[test]
fn overrides_stay_on_the_thread_that_set_them_under_test() {
    let _clean = clean();
    apply_json(r#"{"space.m": 30}"#).expect("patch");
    let elsewhere = std::thread::spawn(space::m).join().expect("thread");
    assert_eq!((space::m(), elsewhere), (30.0, space::M));
}

#[test]
fn a_fifty_token_patch_costs_a_small_multiple_of_parsing_it() {
    let _clean = clean();
    let mut doc = serde_json::Map::new();
    for (index, slot) in TokenSlot::all().take(45).enumerate() {
        let (min, max) = slot.range();
        let value = min + (max - min) * (index as f32 + 1.0) / 64.0;
        doc.insert(slot.name().to_owned(), json!(value));
    }
    doc.insert(
        "colors".to_owned(),
        json!({"card": "#112233", "accent": "#445566", "divider": "#778899AA"}),
    );
    doc.insert(
        "dark".to_owned(),
        json!({"panel": "rgba(1, 2, 3, 0.5)", "grain": 0.1}),
    );
    let text = Value::Object(doc).to_string();
    assert_eq!(apply_json(&text), Ok(50));
    let timed = |run: &dyn Fn()| {
        let started = Instant::now();
        run();
        started.elapsed().as_secs_f64()
    };
    let mut ratios: Vec<f64> = (0..41)
        .map(|_| {
            let parse = timed(&|| {
                std::hint::black_box(serde_json::from_str::<Value>(&text).expect("JSON"));
            });
            let patch = timed(&|| assert_eq!(apply_json(&text), Ok(50)));
            patch / parse.max(f64::MIN_POSITIVE)
        })
        .collect();
    ratios.sort_unstable_by(f64::total_cmp);
    let median = ratios[ratios.len() / 2];
    assert!(
        median < PATCH_OVER_PARSE,
        "a 50-token patch took {median:.1}x as long as parsing its JSON"
    );
}
