use ardia_state::shortcuts::{Key, Modifiers, Platform, Shortcut};
use ardia_ui::content::toolbar::{
    band_corners, items_fitting, items_width, page_host_label, sidebar_field_row, split_url,
    trailing_items,
};
use ardia_ui::keybindings::{default_shift_layer, keystroke_on, typed_keystroke_on};
use ardia_ui::sidebar::dock_drag::{dock_drop_index, drag_range, shift_of};
use ardia_ui::sidebar::header::{
    INDICATOR_ICON_MIN_WIDTH, IndicatorShape, indicator_shape, toggle_x,
};
use ardia_ui::sidebar::update_button::{Fit, appear_level, fit_for};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn sidebar_header_indicator_shape_never_overflows_room_and_respects_wanted(
        room in -50.0f32..500.0,
        text_width in 0.0f32..300.0,
        wanted in any::<bool>(),
    ) {
        let shape = indicator_shape(room, text_width, wanted);
        if !wanted || room < INDICATOR_ICON_MIN_WIDTH {
            prop_assert_eq!(shape, IndicatorShape::Hidden);
        } else {
            match shape {
                IndicatorShape::Hidden => prop_assert!(false, "unexpected Hidden for room={}", room),
                IndicatorShape::Icon => prop_assert!(room >= INDICATOR_ICON_MIN_WIDTH),
                IndicatorShape::Name(w) => {
                    prop_assert!(w.is_finite() && w > 0.0);
                    prop_assert!(w <= room + 1e-4, "Name width {} exceeded room {}", w, room);
                }
            }
        }
        prop_assert!(toggle_x(true) < toggle_x(false));
    }

    #[test]
    fn update_button_fit_is_monotonic_in_room_and_appear_level_bounded(
        room_a in 0.0f32..400.0,
        extra in 0.0f32..200.0,
        label_slot in 10.0f32..120.0,
        keep in 0.0f32..200.0,
        delta in -2.0f32..3.0,
    ) {
        let room_b = room_a + extra;
        let fit_a = fit_for(room_a, label_slot, keep);
        let fit_b = fit_for(room_b, label_slot, keep);
        if fit_a == Fit::Label {
            prop_assert_eq!(fit_b, Fit::Label, "wider room regressed from Label to Icon");
        }
        let level = appear_level(delta);
        prop_assert!(level.is_finite() && (0.0..=1.0).contains(&level));
    }

    #[test]
    fn dock_drag_bounds_never_invert_and_drop_index_always_in_range(
        count in 1usize..16,
        from_raw in 0usize..16,
        dx in -2000.0f32..2000.0,
    ) {
        let from = from_raw % count;
        let (min_x, max_x) = drag_range(from, count);
        prop_assert!(min_x <= max_x, "inverted drag_range ({}, {})", min_x, max_x);
        let to = dock_drop_index(from, count, dx);
        prop_assert!(to < count, "drop index {} out of bounds for count {}", to, count);
        for index in 0..count {
            let offset = shift_of(index, from, to);
            prop_assert!(offset.is_finite());
        }
    }

    #[test]
    fn toolbar_items_fitting_and_trailing_items_are_monotonic_and_bounded(
        room_a in 0.0f32..600.0,
        extra in 0.0f32..300.0,
        casting in any::<bool>(),
        actions in 0usize..12,
        slots in 0usize..12,
        radius in 0.0f32..32.0,
    ) {
        let row = sidebar_field_row();
        let fit_a = items_fitting(&row, room_a);
        let fit_b = items_fitting(&row, room_a + extra);
        prop_assert!(fit_b >= fit_a, "items_fitting decreased as room grew: {} -> {}", fit_a, fit_b);
        if fit_a > 0 {
            let used = items_width(&row, fit_a);
            prop_assert!(used <= room_a + 1e-3, "items_width {} exceeded room {}", used, room_a);
        }
        let trailing = trailing_items(casting, actions, slots);
        prop_assert_eq!(trailing.cast, casting);
        prop_assert!(trailing.count() <= slots.max(usize::from(casting)));
        let (outer, inner) = band_corners(radius);
        prop_assert!(outer.is_finite() && inner.is_finite() && outer >= 0.0 && inner >= 0.0);
    }

    #[test]
    fn toolbar_url_splitting_and_host_label_never_panic_on_arbitrary_unicode(
        url in "(https?://)?[a-zA-Z0-9é中😀._:/?#%&=-]{0,80}",
    ) {
        let (head, tail) = split_url(&url);
        let expected = ardia_state::omnibox::url::display_url(&url);
        prop_assert_eq!(format!("{}{}", head, tail), expected);
        let _ = page_host_label(&url);
    }

    #[test]
    fn zoom_and_primary_shortcuts_map_cleanly_across_mac_linux_and_windows(
        platform_idx in 0usize..3,
        with_shift in any::<bool>(),
    ) {
        let platform = [Platform::Mac, Platform::Linux, Platform::Windows][platform_idx];
        let layer = default_shift_layer(platform);
        let zoom_in = Shortcut::new(
            Key::Char('='),
            Modifiers {
                command: true,
                shift: with_shift,
                ..Modifiers::NONE
            },
        );
        let stroke = keystroke_on(platform, &zoom_in);
        prop_assert!(stroke.is_some());
        let expected_mod = if platform == Platform::Mac { "cmd-" } else { "ctrl-" };
        prop_assert!(stroke.unwrap().contains(expected_mod));

        let new_tab = Shortcut::new(
            Key::Char('t'),
            Modifiers {
                command: true,
                ..Modifiers::NONE
            },
        );
        let tab_stroke = keystroke_on(platform, &new_tab).expect("new tab stroke");
        prop_assert!(tab_stroke.contains(expected_mod));
        let _ = typed_keystroke_on(platform, &zoom_in, &layer);
    }
}
