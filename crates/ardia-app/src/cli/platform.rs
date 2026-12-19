use std::path::{Path, PathBuf};

pub(crate) use crate::cli::unix::home;

pub fn main_bundle_id() -> Option<String> {
    None
}

pub(crate) fn default_data_dir(home: &Path, env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    env("XDG_DATA_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"))
        .join("ardia-gpui")
}

pub fn same_folder(a: &Path, b: &Path) -> bool {
    crate::cli::unix::same_folder(a, b, |first, second| first == second)
}

pub(crate) fn native_share_picker() -> bool {
    false
}
