use std::path::Path;

use super::FetchCause;

impl FetchCause {
    pub fn of_errno(code: i32) -> Self {
        match code {
            libc::EACCES | libc::EPERM => FetchCause::Permission,
            libc::ENOSPC | libc::EDQUOT | libc::EROFS => FetchCause::Disk,
            libc::EXDEV | libc::ENOTDIR | libc::ELOOP | libc::EEXIST | libc::ENOTEMPTY => {
                FetchCause::Folder
            }
            _ => FetchCause::Io,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TreeEntryKind {
    Dir,
    File {
        len: u64,
        modified: Option<std::time::SystemTime>,
        executable: bool,
        unix: (u64, u64, i64, i64, i64, i64),
    },
}

pub(super) fn file_stamp_kind(meta: &std::fs::Metadata, executable: bool) -> TreeEntryKind {
    use std::os::unix::fs::MetadataExt;
    TreeEntryKind::File {
        len: meta.len(),
        modified: meta.modified().ok(),
        executable,
        unix: (
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.mtime(),
            meta.mtime_nsec(),
        ),
    }
}

pub(super) fn unseal_file(_path: &Path) {}

pub(super) fn remove_sealed_file(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path)
}

pub(super) fn is_archive_link_error(problem: &std::io::Error) -> bool {
    problem.raw_os_error() == Some(libc::ELOOP)
}

pub(super) fn is_missing_local_error(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
}
