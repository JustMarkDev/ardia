use std::path::{Path, PathBuf};

pub fn staged_image(path: Option<&str>) -> Option<PathBuf> {
    let _ = path;
    None
}

pub(super) fn private_dir(path: &Path) -> bool {
    let _ = path;
    false
}

pub(super) fn copy_staged(staged: &Path, file: &Path, limit: u64) -> bool {
    let _ = (staged, file, limit);
    false
}
