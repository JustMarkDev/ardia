use super::small_chrome::{
    SMALL_BAR_BUTTON, SMALL_BAR_GAP, SMALL_FIELD_GAP, SMALL_FIELD_HEIGHT, buttons_width,
};
use super::{
    BAR_BUTTONS, KeepOnTopButton, LittleArdiaWindowView, bar_buttons_right, field_left,
    profile_button_shown,
};
use crate::content::toolbar::{FIELD_MIN_WIDTH, LittleExtensions};
use crate::window::chrome::Chrome;
use ardia_theme::layout::LITTLE_ARDIA_BAR_HEIGHT;
use std::sync::Arc;

impl LittleArdiaWindowView {
    pub(super) fn close_extension_popup(&self) -> bool {
        if self.host.extension_popup(&self.window_id).is_none() {
            return false;
        }
        self.host
            .extension_command(crate::host::ExtensionCommand::ClosePopup(
                self.window_id.clone(),
            ));
        true
    }
}

pub(super) fn bar_profile(c: &Chrome) -> Option<Arc<ardia_state::profiles::Profile>> {
    profile_button_shown(c.state, c.window)
        .then(|| c.state.profile(c.window.profile_id.as_str()).cloned())
        .flatten()
}

pub(super) fn field_trailing(c: &Chrome) -> (f32, Option<LittleExtensions>) {
    let count = BAR_BUTTONS
        + usize::from(c.ui.keep_on_top != KeepOnTopButton::Hidden)
        + usize::from(bar_profile(c).is_some());
    let right = bar_buttons_right(c.layout.window_frame) + buttons_width(count) + SMALL_FIELD_GAP;
    let available = c.layout.width - field_left(c.layout.window_frame) - right - SMALL_BAR_GAP;
    let room = (available - FIELD_MIN_WIDTH).max(available.min(SMALL_BAR_BUTTON));
    let extensions = LittleExtensions::new(c, room);
    let extra = extensions
        .as_ref()
        .map_or(0., |row| row.width() + SMALL_BAR_GAP);
    (right + extra, extensions)
}

pub fn field_anchor(c: &Chrome) -> crate::omnibox::frame::UrlAnchor {
    crate::omnibox::frame::UrlAnchor {
        left: field_left(c.layout.window_frame),
        top: (LITTLE_ARDIA_BAR_HEIGHT - SMALL_FIELD_HEIGHT) / 2.0,
        width: (c.layout.width - field_left(c.layout.window_frame) - field_trailing(c).0).max(0.0),
    }
}
