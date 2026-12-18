use std::path::PathBuf;
use std::sync::Arc;

use ardia_state::persistence::DataDir;

use super::PreparedIcon;

pub(super) fn prepare(
    image: Arc<image::RgbaImage>,
    dir: Option<&DataDir>,
    id: &str,
) -> PreparedIcon {
    let taskbar = dir.and_then(|dir| crate::app_icon_choice::taskbar::write(dir, id));
    PreparedIcon {
        image,
        taskbar_failed: dir.is_some() && taskbar.is_none(),
        taskbar,
    }
}

pub(super) fn show_on_taskbar(file: Option<PathBuf>) {
    gpui_platform::windows_use_taskbar_icon_file(file);
}
