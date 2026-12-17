use super::{
    MAX_FALLBACK_ALPHA, MIN_SELECTION_LIGHTNESS, RgbaColor, SIDEBAR_TEXT_CONTRAST, backdrop_over,
    ink_at_contrast, overlay_at, selection_lightness_delta, tokens, visible_selection,
};

pub(super) fn tab_selected(dark: bool, adaptive_ink: bool, backdrops: &[RgbaColor]) -> RgbaColor {
    if !dark {
        return visible_selection(tokens::ARC_SELECTED_FILL_LIGHT, RgbaColor::BLACK, backdrops);
    }
    let fill = tokens::ARC_SELECTED_FILL_DARK;
    if !adaptive_ink {
        return fill;
    }
    let ink = ink_at_contrast(backdrops, dark, SIDEBAR_TEXT_CONTRAST);
    selection_under_ink(fill, ink, backdrops)
}

fn selection_under_ink(fill: RgbaColor, ink: RgbaColor, backdrops: &[RgbaColor]) -> RgbaColor {
    let reads = |c: RgbaColor| {
        backdrops
            .iter()
            .all(|b| ink.contrast_ratio(backdrop_over(c, *b)) >= SIDEBAR_TEXT_CONTRAST)
    };
    if reads(fill) {
        return fill;
    }
    let visible = |c| selection_lightness_delta(c, backdrops) >= MIN_SELECTION_LIGHTNESS;
    let steps = |alpha| (f64::from(alpha) * 100.0).round() as u32;
    let toned = (0..steps(fill.a))
        .rev()
        .map(|step| overlay_at(fill, step))
        .find(|c| reads(*c));
    if let Some(toned) = toned.filter(|c| visible(*c)) {
        return toned;
    }
    let under = if ink.is_light() {
        RgbaColor::BLACK
    } else {
        RgbaColor::WHITE
    };
    if let Some(fallback) = (1..=steps(MAX_FALLBACK_ALPHA))
        .map(|step| overlay_at(under, step))
        .find(|c| reads(*c) && visible(*c))
    {
        return fallback;
    }
    let fallback = visible_selection(fill, under, backdrops);
    if visible(fallback) { fallback } else { fill }
}

#[cfg(test)]
mod tests {
    use crate::profile_theme::*;

    fn adaptive_dark_window(tints: &[RgbaColor]) -> Theme {
        let custom = Arc::new(ProfileTheme {
            look: ThemeLook {
                stops: tints
                    .iter()
                    .map(|tint| ThemeStop {
                        color: ThemeColor::from_rgba(*tint),
                        x: 0.5,
                        y: 0.5,
                    })
                    .collect(),
                intensity: 1.0,
                grain: 0.0,
                texture: ThemeTexture::Grain,
                translucency: 0.0,
                angle: Some(315.0),
            },
            mode: ThemeMode::Dark,
            dark: None,
        });
        Theme::custom(&custom, ProfileColor::Neutral, true, LookSource::Own, true)
    }

    #[test]
    fn adaptive_dark_sidebar_keeps_white_selected_row_ink_over_mid_gray_tints() {
        for rgb in [
            0x3a3a3a, 0x4c4c4c, 0x525252, 0x5a5959, 0x6a6a6a, 0x767676, 0x5a4a6e, 0x2f5a4a,
        ] {
            let tint = RgbaColor::hex(rgb);
            let window = adaptive_dark_window(&[tint]);
            assert_eq!(window.window_tint, [tint; 2]);
            for window in [window.clone(), window.high_contrast()] {
                let sidebar = window.sidebar_ink();
                assert!(sidebar.dark(), "{rgb:x}");
                assert_eq!(sidebar.roles.text_primary, RgbaColor::WHITE, "{rgb:x}");
                assert_eq!(sidebar.row_selected_text, RgbaColor::WHITE, "{rgb:x}");
                let fill = sidebar.roles.tab_selected;
                let shown = backdrop_over(fill, tint);
                assert!(
                    sidebar.row_selected_text.contrast_ratio(shown) >= SIDEBAR_TEXT_CONTRAST,
                    "{rgb:x} {fill:?}"
                );
                assert!(
                    selection_lightness_delta(fill, &[tint]) >= MIN_SELECTION_LIGHTNESS,
                    "{rgb:x} {fill:?}"
                );
            }
        }
    }

    #[test]
    fn adaptive_dark_sidebar_checks_contrast_and_visibility_across_gradient_stops() {
        for (stops, ink) in [
            ([0x4b4b4b, 0x9c9c9c], RgbaColor::WHITE),
            ([0x484848, 0xacacac], RgbaColor::BLACK),
        ] {
            let tints = stops.map(RgbaColor::hex);
            let sidebar = adaptive_dark_window(&tints).sidebar_ink();
            assert_eq!(sidebar.window_tint, [tints[1], tints[0]]);
            assert_eq!(sidebar.roles.text_primary, ink);
            assert_eq!(sidebar.row_selected_text, ink);
            let fill = sidebar.roles.tab_selected;
            for tint in tints {
                let ratio = ink.contrast_ratio(backdrop_over(fill, tint));
                assert!(ratio >= SIDEBAR_TEXT_CONTRAST, "{tint:?} {fill:?} {ratio}");
            }
            assert!(selection_lightness_delta(fill, &tints) >= MIN_SELECTION_LIGHTNESS);
        }
    }

    #[test]
    fn adaptive_dark_sidebar_keeps_a_visible_fill_when_black_would_disappear() {
        for end in [0x767676, 0xb0b0b0] {
            let tints = [RgbaColor::BLACK, RgbaColor::hex(end)];
            let sidebar = adaptive_dark_window(&tints).sidebar_ink();
            assert_eq!(sidebar.roles.tab_selected, tokens::ARC_SELECTED_FILL_DARK);
        }
    }

    #[test]
    fn adaptive_dark_sidebar_keeps_the_stock_selected_fill_when_white_ink_reads() {
        for rgb in [0x000000, 0x1b1b1f, 0x2a191f] {
            let tint = RgbaColor::hex(rgb);
            let window = adaptive_dark_window(&[tint]);
            assert_eq!(
                window.roles.tab_selected,
                tokens::ARC_SELECTED_FILL_DARK,
                "{rgb:x}"
            );
            assert_eq!(window.row_selected_text, RgbaColor::WHITE, "{rgb:x}");
        }
    }
}
