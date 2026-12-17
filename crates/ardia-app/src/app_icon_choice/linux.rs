use std::path::PathBuf;
use std::sync::Arc;

use ardia_state::persistence::DataDir;

use super::desktop::PreparedIcon;

pub(super) fn prepare(
    image: Arc<image::RgbaImage>,
    _dir: Option<&DataDir>,
    _id: &str,
) -> PreparedIcon {
    PreparedIcon {
        image,
        taskbar: None,
        taskbar_failed: false,
    }
}

pub(super) fn show_on_taskbar(_file: Option<PathBuf>) {}
