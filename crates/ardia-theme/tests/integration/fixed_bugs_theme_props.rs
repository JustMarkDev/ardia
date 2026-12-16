use ardia_theme::{
    LookSource, ProfileColor, ProfileTheme, RgbaColor, Theme, ThemeColor, ThemeFamily, ThemeLook,
    ThemeMode, ThemeStop, ThemeTexture, ink_on, visible_line, visible_selection,
};
use proptest::prelude::*;
use std::sync::Arc;

fn any_texture() -> impl Strategy<Value = ThemeTexture> {
    prop_oneof![Just(ThemeTexture::Grain), Just(ThemeTexture::Sand),]
}

fn any_mode() -> impl Strategy<Value = ThemeMode> {
    prop_oneof![
        Just(ThemeMode::Auto),
        Just(ThemeMode::Light),
        Just(ThemeMode::Dark),
    ]
}

fn any_stop() -> impl Strategy<Value = ThemeStop> {
    (
        0.0f64..=1.0,
        0.0f64..=1.0,
        0.0f64..=1.0,
        0.2f64..=1.0,
        0.0f64..=1.0,
        0.0f64..=1.0,
    )
        .prop_map(|(r, g, b, a, x, y)| ThemeStop {
            color: ThemeColor::new(r, g, b, a),
            x,
            y,
        })
}

fn any_look() -> impl Strategy<Value = ThemeLook> {
    (
        proptest::collection::vec(any_stop(), 1..=3),
        0.0f64..=1.0,
        0.0f64..=1.0,
        any_texture(),
        0.0f64..=1.0,
        proptest::option::of(-720.0f64..=720.0),
    )
        .prop_map(
            |(stops, intensity, grain, texture, translucency, angle)| ThemeLook {
                stops,
                intensity,
                grain,
                texture,
                translucency,
                angle,
            },
        )
}

fn shown_contrast(fg: RgbaColor, bg: [RgbaColor; 2]) -> f32 {
    bg.iter()
        .map(|surface| {
            let over = fg.over(*surface);
            over.contrast_ratio(*surface)
        })
        .fold(f32::INFINITY, f32::min)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn dark_mode_profile_theme_keeps_window_dark_while_single_stop_sidebar_ink_hits_wcag(
        r in 0.0f64..=1.0,
        g in 0.0f64..=1.0,
        b in 0.0f64..=1.0,
        intensity in 0.0f64..=1.0,
        translucency in 0.0f64..=1.0,
        color_idx in 0usize..12,
    ) {
        let profile_color = ProfileColor::ALL[color_idx % ProfileColor::ALL.len()];
        let look = ThemeLook {
            stops: vec![ThemeStop {
                color: ThemeColor::new(r, g, b, 1.0),
                x: 0.5,
                y: 0.5,
            }],
            intensity,
            grain: 0.0,
            texture: ThemeTexture::Grain,
            translucency,
            angle: None,
        };
        let custom = Arc::new(ProfileTheme {
            look: look.clone(),
            mode: ThemeMode::Dark,
            dark: None,
        });
        let utility = Theme::custom(&custom, profile_color, true, LookSource::Utility, true);
        prop_assert!(utility.dark(), "Dark-mode profile theme turned the utility window light");
        let window_theme = Theme::custom(&custom, profile_color, true, LookSource::Own, true);
        let sidebar = window_theme.sidebar_ink();
        let tint = look.opaque_tint(window_theme.dark());
        for label in [sidebar.roles.text_tab, sidebar.roles.text_secondary] {
            prop_assert!(label.is_finite());
            prop_assert!(
                shown_contrast(label, tint) >= 4.5,
                "sidebar text unreadable: contrast={} on {:?}",
                shown_contrast(label, tint),
                tint
            );
        }
    }

    #[test]
    fn custom_theme_outputs_stay_finite_and_bounded_across_all_modes(
        look in any_look(),
        mode in any_mode(),
        color_idx in 0usize..12,
        app_dark in any::<bool>(),
        tinted_ink in any::<bool>(),
    ) {
        let profile_color = ProfileColor::ALL[color_idx % ProfileColor::ALL.len()];
        let custom = Arc::new(ProfileTheme {
            look: look.clone(),
            mode,
            dark: None,
        });
        let theme = Theme::custom(&custom, profile_color, app_dark, LookSource::Own, tinted_ink);
        prop_assert!(theme.roles.go_button.is_finite());
        prop_assert!(theme.roles.text_tab.is_finite());
        prop_assert!(theme.roles.tab_selected.is_finite());
        prop_assert!(theme.roles.divider.is_finite());
        prop_assert!((0.0..=1.0).contains(&look.layer_alpha()));
        prop_assert!((0.0..=1.0).contains(&look.underlay_alpha(true)));
        prop_assert!((0.0..=1.0).contains(&look.underlay_alpha(false)));
        prop_assert!((0.0..=1.0).contains(&look.grain_alpha()));

        let strong = theme.high_contrast();
        prop_assert_eq!(strong.high_contrast(), strong, "high_contrast must be idempotent");
    }

    #[test]
    fn theme_look_json_roundtrip_is_idempotent(look in any_look()) {
        let serialized = look.to_value();
        let parsed = ThemeLook::sanitize(&serialized).expect("valid serialized ThemeLook");
        let second = parsed.to_value();
        let reparsed = ThemeLook::sanitize(&second).expect("second parse");
        prop_assert_eq!(parsed.stops, reparsed.stops);
        prop_assert_eq!(parsed.intensity, reparsed.intensity);
        prop_assert_eq!(parsed.grain, reparsed.grain);
        prop_assert_eq!(parsed.texture, reparsed.texture);
        prop_assert_eq!(parsed.translucency, reparsed.translucency);
        match (parsed.angle, reparsed.angle) {
            (Some(a), Some(b)) => {
                prop_assert!((0.0..360.0).contains(&a));
                prop_assert!((0.0..360.0).contains(&b));
                prop_assert!((a - b).abs() <= 1e-11);
            }
            (None, None) => {}
            other => prop_assert!(false, "angle presence changed: {:?}", other),
        }
    }

    #[test]
    fn vivid_custom_theme_tints_go_button_away_from_stock_pink_when_hue_differs(
        r in 0.0f64..=0.2,
        g in 0.6f64..=1.0,
        b in 0.0f64..=0.3,
        app_dark in any::<bool>(),
    ) {
        let stock = Theme::preset(ThemeFamily::Preset(ProfileColor::Neutral), app_dark);
        let custom = Arc::new(ProfileTheme {
            look: ThemeLook {
                stops: vec![ThemeStop {
                    color: ThemeColor::new(r, g, b, 1.0),
                    x: 0.5,
                    y: 0.5,
                }],
                intensity: 0.85,
                grain: 0.0,
                texture: ThemeTexture::Grain,
                translucency: 0.2,
                angle: None,
            },
            mode: if app_dark { ThemeMode::Dark } else { ThemeMode::Light },
            dark: None,
        });
        let themed = Theme::custom(&custom, ProfileColor::Green, app_dark, LookSource::Own, true);
        prop_assert_ne!(themed.roles.go_button, stock.roles.go_button);
    }

    #[test]
    fn ink_on_and_visible_helpers_always_return_finite_readable_colors(
        r in 0.0f32..=1.0,
        g in 0.0f32..=1.0,
        b in 0.0f32..=1.0,
        alpha in 0.0f32..=1.0,
        dark in any::<bool>(),
    ) {
        let bg = [RgbaColor::new(r, g, b, 1.0)];
        let ink = ink_on(&bg, dark);
        prop_assert!(ink == RgbaColor::WHITE || ink == RgbaColor::BLACK);
        prop_assert!(ink.contrast_ratio(bg[0]) >= 3.0);

        let sel = visible_selection(RgbaColor::new(r, g, b, alpha), ink, &bg);
        prop_assert!(sel.is_finite());
        let line = visible_line(RgbaColor::new(r, g, b, alpha), ink, &bg);
        prop_assert!(line.is_finite());
        prop_assert!(line.a > 0.0);
    }
}
