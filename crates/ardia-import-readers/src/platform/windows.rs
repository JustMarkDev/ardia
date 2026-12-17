use std::os::windows::fs::OpenOptionsExt;
#[cfg(feature = "test-hooks")]
pub(super) use std::os::windows::fs::symlink_dir;
#[cfg(test)]
pub(super) use std::os::windows::fs::symlink_file;

pub(super) fn open(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    options.open(path)
}

#[cfg(any(test, feature = "test-hooks"))]
pub(super) fn missing_link_privilege(problem: &std::io::Error) -> bool {
    problem.raw_os_error() == Some(1314)
}
