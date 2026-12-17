use ardia_state::downloads::FileIdentity;

pub(super) fn open_without_following(path: &str) -> Option<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    options.open(path).ok()
}

pub(super) fn identity_without_following(_: &std::path::Path) -> Option<FileIdentity> {
    None
}

pub(super) fn regular_file_identity(_: &std::path::Path) -> Option<FileIdentity> {
    None
}

pub(crate) fn exclusive_rename_path(
    _: impl AsRef<std::path::Path>,
    _: impl AsRef<std::path::Path>,
) -> bool {
    false
}
