use super::*;

#[test]
fn opacity_scale_is_ordered_and_names_the_measured_washes() {
    assert!(opacity::SCALE.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(opacity::TINT_WASH, 0.16);
    assert_eq!(opacity::TINT_BLEND, 0.22);
    assert_eq!(opacity::TINT_HOVER, 0.3);
    assert_eq!(opacity::RING, 0.45);
    assert_eq!(opacity::MARKER, 0.25);
    assert_eq!(opacity::DIMMED, 0.4);
}

#[test]
fn agent_ring_and_cursor_scale_the_accent_alpha() {
    let accent = RgbaColor::hex(0x4A77D4);
    assert_eq!(agent::ring(accent), accent.with_alpha(0.45));
    assert_eq!(agent::cursor_fill(accent), accent.with_alpha(0.25));
    let faded = accent.with_alpha(0.5);
    assert!((agent::ring(faded).a - 0.225).abs() < 1e-6);
    assert_eq!(agent::ring(accent).r, accent.r);
}

#[test]
fn group_palette_answers_every_group_key() {
    for key in [
        "grey", "blue", "red", "yellow", "green", "pink", "purple", "cyan", "orange",
    ] {
        assert!(group_palette::for_key(key).is_some(), "{key}");
    }
    assert_eq!(group_palette::for_key("none"), None);
    assert_eq!(
        group_palette::for_key("blue"),
        Some(RgbaColor::hex(0x4C8DF6))
    );
    assert_eq!(
        group_palette::for_key("orange"),
        Some(RgbaColor::hex(0xEE8434))
    );
    assert!(
        group_palette::ALL
            .iter()
            .all(|(_, color)| color.is_opaque())
    );
}

#[test]
fn card_brand_fills_match_each_network() {
    assert_eq!(card_brand::fill("visa"), RgbaColor::hex(0x1A1F71));
    assert_eq!(card_brand::fill("mastercard"), RgbaColor::hex(0x1C1C1E));
    assert_eq!(card_brand::fill("amex"), RgbaColor::hex(0x2E77BC));
    assert_eq!(card_brand::fill("discover"), RgbaColor::hex(0xFF6000));
    assert_eq!(card_brand::fill("diners"), RgbaColor::hex(0x0079BE));
    assert_eq!(card_brand::fill("jcb"), RgbaColor::hex(0x0B7A3E));
    assert_eq!(card_brand::fill("unionpay"), RgbaColor::hex(0xD7282F));
    assert_eq!(card_brand::fill("other"), card_brand::GENERIC);
    assert_eq!(card_brand::MASTERCARD_RED, system::MASTERCARD_RED);
    assert!(card_brand::INK.contrast_ratio(card_brand::VISA) >= 4.5);
}

#[test]
fn sidebar_roles_keep_the_measured_washes() {
    let dark = sidebar_roles(true, false);
    assert_eq!(dark.multi_selected, RgbaColor::white(0.1));
    assert_eq!(dark.quiet_wash, RgbaColor::white(0.073));
    assert_eq!(dark.drag_silhouette, DRAG_SILHOUETTE_DARK);
    assert!((dark.new_tab_label.a - 0x8C as f32 / 255.0).abs() < 1e-6);
    assert!((dark.new_tab_icon.a - 0x40 as f32 / 255.0).abs() < 1e-6);
    let light = sidebar_roles(false, false);
    assert_eq!(light.drop_mark, RgbaColor::black(0.8));
    assert_eq!(light.quiet_tile_live, RgbaColor::black(0.1));
    assert!((light.new_tab_label.a - 0x80 as f32 / 255.0).abs() < 1e-6);
    let dark_hc = sidebar_roles(true, true);
    assert_eq!(dark_hc.badge, RgbaColor::white(1.0));
    assert!((dark_hc.new_tab_label.a - 0xD1 as f32 / 255.0).abs() < 1e-6);
    assert_eq!(dark_hc.quiet_wash, dark.quiet_wash);
    let light_hc = sidebar_roles(false, true);
    assert_eq!(light_hc.badge, RgbaColor::black(1.0));
    assert!((light_hc.new_tab_icon.a - 0xB3 as f32 / 255.0).abs() < 1e-6);
    assert_eq!(light_hc.drag_border, light.drag_border);
}

#[test]
fn switcher_roles_follow_the_appearance() {
    let dark = switcher_roles(true);
    let light = switcher_roles(false);
    assert_eq!(dark.veil, SHADE.with_alpha(0.2));
    assert_eq!(light.veil, PREVIEW_HAZE_LIGHT.with_alpha(0.14));
    assert!(dark.active_shadow_alpha > light.active_shadow_alpha);
}

#[test]
fn deck_follows_panel_accent_and_contrast_roles() {
    for dark in [false, true] {
        let mut colors = *roles(dark);
        let original = switcher::DeckColors::from_roles(&colors);
        colors.accent = colors.text_primary;
        colors.panel_border = colors.text_primary.with_alpha(0.4);
        colors.popover_border = colors.text_primary.with_alpha(0.5);
        let deck = switcher::DeckColors::from_roles(&colors);
        assert_ne!(deck.card_active, original.card_active);
        assert_eq!(deck.card_receded, original.card_receded);
        assert_eq!(deck.card_edge(true), colors.popover_border);
        assert_eq!(deck.card_edge(false), colors.panel_border);
        assert_eq!(deck.shoulder_badge_edge, colors.panel_border);
    }
}
