use crate::app_icon_choice::{platform_bundle_icon_name, platform_icon_theme};
use crate::app_icon_theme::{active_theme_bits, theme_override_for, unpack_theme};
use ardia_theme::winter_icon::WinterIconThemeKey;
pub(crate) fn active_theme_override() -> Option<WinterIconThemeKey> {
    theme_override_for(
        crate::app_icon_choice::current(),
        platform_icon_theme().as_deref(),
        platform_bundle_icon_name().as_deref(),
        unpack_theme(active_theme_bits()),
    )
}
