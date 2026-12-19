use std::collections::HashMap;
use std::sync::Arc;

use ardia_ui::media::share::DisplaySource;

use crate::screen_capture::Notify;

#[cfg(test)]
#[path = "previews.rs"]
mod previews;

pub fn screen_recording_allowed() -> bool {
    false
}

pub fn request_screen_recording() -> bool {
    false
}

pub fn sources_with(_notify: Notify) -> Vec<DisplaySource> {
    Vec::new()
}

pub fn clear_thumbs() {}

pub fn thumbnails(
    _ids: &[String],
    _width: f64,
    _picker: &str,
    _notify: Notify,
) -> HashMap<String, Arc<gpui::Image>> {
    HashMap::new()
}
