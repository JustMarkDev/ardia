use ardia_state::WindowId;

use crate::host::{ExtensionCommand, UiHost};

pub const HERO_PANEL_PRIORITY: usize = 0;
pub const OVERLAY_CATCHER_PRIORITY: usize = 1;
pub const POPOVER_PRIORITY: usize = 2;
pub const MODAL_PRIORITY: usize = 3;

pub const fn command_panel_priority(
    is_hero: bool,
    panel_open: bool,
    extension_popup_open: bool,
) -> usize {
    if is_hero || (!panel_open && extension_popup_open) {
        HERO_PANEL_PRIORITY
    } else {
        POPOVER_PRIORITY
    }
}

pub fn close_extension_popup(host: &dyn UiHost, window: &WindowId) -> bool {
    if host.extension_popup(window).is_none() {
        return false;
    }
    host.extension_command(ExtensionCommand::ClosePopup(window.clone()));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_priorities_keep_inline_search_below_catchers_and_popovers() {
        const {
            assert!(HERO_PANEL_PRIORITY < OVERLAY_CATCHER_PRIORITY);
            assert!(OVERLAY_CATCHER_PRIORITY < POPOVER_PRIORITY);
            assert!(POPOVER_PRIORITY < MODAL_PRIORITY);
        }
    }

    #[test]
    fn hero_search_stays_below_popovers_and_closing_ghosts_yield_to_extension_popups() {
        assert_eq!(
            command_panel_priority(true, true, false),
            HERO_PANEL_PRIORITY
        );
        assert_eq!(
            command_panel_priority(true, true, true),
            HERO_PANEL_PRIORITY
        );
        assert_eq!(
            command_panel_priority(true, false, false),
            HERO_PANEL_PRIORITY
        );
        assert_eq!(
            command_panel_priority(false, false, true),
            HERO_PANEL_PRIORITY
        );
        assert_eq!(command_panel_priority(false, true, false), POPOVER_PRIORITY);
        assert_eq!(
            command_panel_priority(false, false, false),
            POPOVER_PRIORITY
        );
    }
}
