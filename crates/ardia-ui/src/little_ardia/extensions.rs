use super::small_chrome::{
    SMALL_BAR_BUTTON, SMALL_BAR_GAP, SMALL_FIELD_GAP, SMALL_INSET, buttons_width,
};
use super::{BAR_BUTTONS, LittleArdiaWindowView, bar_profile, field_left};
use crate::content::toolbar::{FIELD_MIN_WIDTH, LittleExtensions};
use crate::window::chrome::Chrome;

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

pub(super) fn field_trailing(c: &Chrome) -> (f32, Option<LittleExtensions>) {
    let count = BAR_BUTTONS + usize::from(bar_profile(c).is_some());
    let right = SMALL_INSET + buttons_width(count) + SMALL_FIELD_GAP;
    let available = c.layout.width - field_left(c.layout.window_frame) - right - SMALL_BAR_GAP;
    let room = (available - FIELD_MIN_WIDTH).max(available.min(SMALL_BAR_BUTTON));
    let extensions = LittleExtensions::new(c, room);
    let extra = extensions
        .as_ref()
        .map_or(0., |row| row.width() + SMALL_BAR_GAP);
    (right + extra, extensions)
}
