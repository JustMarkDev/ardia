use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::settings::PageScrollBars;

use crate::coordinator::AppCoordinator;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

pub use platform::set;

pub const LEGACY_STYLE: isize = 0;
pub const OVERLAY_STYLE: isize = 1;

static THIN: AtomicBool = AtomicBool::new(false);

pub fn thin() -> bool {
    THIN.load(Ordering::Acquire)
}

pub fn style(thin: bool, show_scroll_bars: Option<&str>, system: isize) -> isize {
    if thin && show_scroll_bars != Some("Always") {
        OVERLAY_STYLE
    } else {
        system
    }
}

impl AppCoordinator {
    pub(crate) fn apply_page_scroll_bars(&self, bars: PageScrollBars) {
        if !platform::can_apply() {
            return;
        }
        let on = bars == PageScrollBars::Thin;
        if set(on) {
            log::info!(
                "page scroll bars are {}",
                if on { "thin" } else { "the system's" }
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LEGACY_STYLE, OVERLAY_STYLE, style};

    #[test]
    fn thin_bars_are_overlay_unless_the_system_always_shows_scroll_bars() {
        assert_eq!(style(true, None, LEGACY_STYLE), OVERLAY_STYLE);
        assert_eq!(
            style(true, Some("WhenScrolling"), LEGACY_STYLE),
            OVERLAY_STYLE
        );
        assert_eq!(style(true, Some("Always"), LEGACY_STYLE), LEGACY_STYLE);
        assert_eq!(style(false, None, LEGACY_STYLE), LEGACY_STYLE);
        assert_eq!(
            style(false, Some("Automatic"), OVERLAY_STYLE),
            OVERLAY_STYLE
        );
    }
}
