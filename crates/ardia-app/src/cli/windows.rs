use std::path::{Path, PathBuf};

pub(super) const KEEP_LINUX_WEBUI_PROFILE: bool = false;

pub fn main_bundle_id() -> Option<String> {
    None
}

pub(super) fn home(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .or_else(|| env("USERPROFILE"))
        .map(PathBuf::from)
}

pub(super) fn default_data_dir(home: &Path, env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    env("LOCALAPPDATA")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData/Local"))
        .join("Ardia")
}

pub fn same_folder(a: &Path, b: &Path) -> bool {
    let resolved = |path: &Path| {
        let path = super::resolved_folder(path);
        let text = path.to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
        path
    };
    let trimmed = |path: PathBuf| path.components().collect::<PathBuf>();
    let (first, second) = (trimmed(resolved(a)), trimmed(resolved(b)));
    first.to_string_lossy().to_lowercase() == second.to_string_lossy().to_lowercase()
}

pub(super) fn native_share_picker() -> bool {
    false
}
