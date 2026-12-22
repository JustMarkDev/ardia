use std::sync::atomic::{AtomicBool, Ordering};

use ardia_state::settings::PageScrollBars;

use crate::coordinator::AppCoordinator;

use crate::platform::scroll_bars as platform;

pub use platform::set;

pub const LEGACY_STYLE: isize = 0;
pub const OVERLAY_STYLE: isize = 1;

pub(crate) static THIN: AtomicBool = AtomicBool::new(false);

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
    fn a_mac_set_to_always_show_scroll_bars_keeps_the_classic_ones() {
        assert_eq!(style(true, Some("Always"), LEGACY_STYLE), LEGACY_STYLE);
    }

    #[test]
    fn thin_bars_are_overlay_and_the_systems_bars_follow_it() {
        assert_eq!(style(true, None, LEGACY_STYLE), OVERLAY_STYLE);
        assert_eq!(
            style(true, Some("WhenScrolling"), LEGACY_STYLE),
            OVERLAY_STYLE
        );
        assert_eq!(style(false, None, LEGACY_STYLE), LEGACY_STYLE);
        assert_eq!(
            style(false, Some("Automatic"), OVERLAY_STYLE),
            OVERLAY_STYLE
        );
    }
}
