use std::path::Path;

use crate::context_menu_share::Shared;
use crate::coordinator::AppCoordinator;

pub(crate) fn clone_checked(from: &std::fs::File, file: &Path, limit: u64) -> Option<bool> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::io::AsRawFd;
    let folder = std::fs::File::open(file.parent()?).ok()?;
    let name = std::ffi::CString::new(file.file_name()?.as_bytes()).ok()?;
    let cloned =
        unsafe { libc::fclonefileat(from.as_raw_fd(), folder.as_raw_fd(), name.as_ptr(), 0) };
    if cloned != 0 {
        return None;
    }
    let fits = std::fs::symlink_metadata(file)
        .is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= limit);
    if !fits {
        let _ = std::fs::remove_file(file);
    }
    Some(fits)
}

impl AppCoordinator {
    pub(crate) fn show_share_picker(
        &self,
        tab: &ardia_state::TabId,
        item: Shared,
        point: Option<(f64, f64)>,
        file: Option<&Path>,
    ) -> bool {
        use ardia_engine::macos::dialogs::{ShareItem, share_from_page};
        let anchor = self
            .window_of(tab)
            .and_then(|window| self.engine_window(&window))
            .and_then(|window| self.engine()?.window_host_view(window).ok());
        let Some(anchor) = anchor else {
            return false;
        };
        let items = [match item {
            Shared::Text(text) => ShareItem::Text(text),
            Shared::Url { url, title } => ShareItem::Titled { url, title },
            Shared::Image { .. } => return false,
        }];
        let shown = match point {
            Some((x, y)) => share_from_page(
                &items,
                &anchor,
                ardia_engine::Rect::new(x - 1.0, y - 1.0, 2.0, 2.0),
                true,
                file,
            ),
            None => share_from_page(
                &items,
                &anchor,
                ardia_engine::Rect::new(0.0, 0.0, 1.0, 1.0),
                false,
                file,
            ),
        };
        match shown {
            Ok(()) => true,
            Err(problem) => {
                log::warn!("the share sheet didn't open: {problem}");
                false
            }
        }
    }
}
