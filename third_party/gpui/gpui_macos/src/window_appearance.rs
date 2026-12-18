use gpui::WindowAppearance;
use objc2::{msg_send, rc::Retained};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSAppearanceNameVibrantDark,
    NSAppearanceNameVibrantLight,
};
use objc2_foundation::{NSArray, NSString};
use std::cell::OnceCell;

fn aqua_match_names() -> Retained<NSArray<NSString>> {
    thread_local! {
        static NAMES: OnceCell<Retained<NSArray<NSString>>> = const { OnceCell::new() };
    }
    NAMES.with(|cell| {
        cell.get_or_init(|| unsafe {
            NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua])
        })
        .clone()
    })
}

pub(crate) fn window_appearance_from_native(appearance: Option<&NSAppearance>) -> WindowAppearance {
    let Some(appearance) = appearance else {
        return WindowAppearance::Light;
    };
    let name: Option<Retained<NSString>> = unsafe { msg_send![appearance, name] };
    let (aqua, dark_aqua, vibrant_light, vibrant_dark) = unsafe {
        (
            NSAppearanceNameAqua,
            NSAppearanceNameDarkAqua,
            NSAppearanceNameVibrantLight,
            NSAppearanceNameVibrantDark,
        )
    };
    match name {
        Some(name) if name.isEqualToString(aqua) => WindowAppearance::Light,
        Some(name) if name.isEqualToString(dark_aqua) => WindowAppearance::Dark,
        Some(name) if name.isEqualToString(vibrant_light) => WindowAppearance::VibrantLight,
        Some(name) if name.isEqualToString(vibrant_dark) => WindowAppearance::VibrantDark,
        _ if is_dark_by_best_match(appearance, dark_aqua) => WindowAppearance::Dark,
        _ => WindowAppearance::Light,
    }
}

pub(crate) fn is_dark(appearance: &NSAppearance) -> bool {
    let name: Option<Retained<NSString>> = unsafe { msg_send![appearance, name] };
    let (aqua, dark_aqua, vibrant_light, vibrant_dark) = unsafe {
        (
            NSAppearanceNameAqua,
            NSAppearanceNameDarkAqua,
            NSAppearanceNameVibrantLight,
            NSAppearanceNameVibrantDark,
        )
    };
    match name {
        Some(name) if name.isEqualToString(dark_aqua) || name.isEqualToString(vibrant_dark) => true,
        Some(name) if name.isEqualToString(aqua) || name.isEqualToString(vibrant_light) => false,
        _ => is_dark_by_best_match(appearance, dark_aqua),
    }
}

pub(crate) fn same_appearance(
    current: Option<&NSAppearance>,
    wanted: Option<&NSAppearance>,
) -> bool {
    match (current, wanted) {
        (None, None) => true,
        (Some(current), Some(wanted)) => {
            let current: Option<Retained<NSString>> = unsafe { msg_send![current, name] };
            let wanted: Option<Retained<NSString>> = unsafe { msg_send![wanted, name] };
            matches!((current, wanted), (Some(current), Some(wanted)) if current.isEqualToString(&wanted))
        }
        _ => false,
    }
}

fn is_dark_by_best_match(appearance: &NSAppearance, dark_aqua: &NSString) -> bool {
    let names = aqua_match_names();
    appearance
        .bestMatchFromAppearancesWithNames(&names)
        .is_some_and(|name| name.isEqualToString(dark_aqua))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from_name(name: &NSString) -> WindowAppearance {
        let appearance = NSAppearance::appearanceNamed(name).expect("AppKit ships this appearance");
        window_appearance_from_native(Some(&appearance))
    }

    #[test]
    fn maps_every_named_appearance_and_nil() {
        unsafe {
            assert_eq!(from_name(NSAppearanceNameAqua), WindowAppearance::Light);
            assert_eq!(from_name(NSAppearanceNameDarkAqua), WindowAppearance::Dark);
            assert_eq!(
                from_name(NSAppearanceNameVibrantLight),
                WindowAppearance::VibrantLight
            );
            assert_eq!(
                from_name(NSAppearanceNameVibrantDark),
                WindowAppearance::VibrantDark
            );
        }
        assert_eq!(window_appearance_from_native(None), WindowAppearance::Light);
    }

    #[test]
    fn same_appearance_compares_names_and_nil() {
        let named = |name: &NSString| NSAppearance::appearanceNamed(name).unwrap();
        let (aqua, dark) =
            unsafe { (named(NSAppearanceNameAqua), named(NSAppearanceNameDarkAqua)) };
        let aqua_again = unsafe { named(NSAppearanceNameAqua) };
        assert!(same_appearance(None, None));
        assert!(same_appearance(Some(&aqua), Some(&aqua_again)));
        assert!(!same_appearance(Some(&aqua), Some(&dark)));
        assert!(!same_appearance(None, Some(&dark)));
        assert!(!same_appearance(Some(&aqua), None));
    }

    #[test]
    fn is_dark_agrees_with_the_window_appearance_side() {
        unsafe {
            for (name, dark) in [
                (NSAppearanceNameAqua, false),
                (NSAppearanceNameDarkAqua, true),
                (NSAppearanceNameVibrantLight, false),
                (NSAppearanceNameVibrantDark, true),
            ] {
                let appearance = NSAppearance::appearanceNamed(name).unwrap();
                assert_eq!(is_dark(&appearance), dark);
            }
        }
    }
}
