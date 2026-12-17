use std::os::unix::fs::OpenOptionsExt;
#[cfg(feature = "test-hooks")]
pub(super) use std::os::unix::fs::symlink as symlink_dir;
#[cfg(test)]
pub(super) use std::os::unix::fs::symlink as symlink_file;

pub(super) fn open(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    options.open(path)
}

#[cfg(any(test, feature = "test-hooks"))]
pub(super) fn missing_link_privilege(_problem: &std::io::Error) -> bool {
    false
}
