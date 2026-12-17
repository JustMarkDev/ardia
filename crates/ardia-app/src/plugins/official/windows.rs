use std::path::Path;

use super::{FetchCause, Folder};

impl FetchCause {
    pub fn of_errno(code: i32) -> Self {
        const ACCESS_DENIED: i32 = 5;
        const NOT_SAME_DEVICE: i32 = 17;
        const HANDLE_DISK_FULL: i32 = 39;
        const FILE_EXISTS: i32 = 80;
        const DISK_FULL: i32 = 112;
        const WRITE_PROTECT: i32 = 19;
        const DIR_NOT_EMPTY: i32 = 145;
        const ALREADY_EXISTS: i32 = 183;
        const DIRECTORY: i32 = 267;
        match code {
            ACCESS_DENIED => FetchCause::Permission,
            HANDLE_DISK_FULL | DISK_FULL | WRITE_PROTECT => FetchCause::Disk,
            NOT_SAME_DEVICE | FILE_EXISTS | DIR_NOT_EMPTY | ALREADY_EXISTS | DIRECTORY => {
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
        windows: (u64, u64, u32),
    },
}

pub(super) fn file_stamp_kind(meta: &std::fs::Metadata, executable: bool) -> TreeEntryKind {
    use std::os::windows::fs::MetadataExt;
    TreeEntryKind::File {
        len: meta.len(),
        modified: meta.modified().ok(),
        executable,
        windows: (
            meta.creation_time(),
            meta.last_write_time(),
            meta.file_attributes(),
        ),
    }
}

pub(super) fn unseal_file(path: &Path) {
    let _ = crate::fs_modes::set_mode(path, 0o600);
}

pub(super) fn remove_sealed_file(path: &Path) -> std::io::Result<()> {
    let Some((parent, name)) = path
        .parent()
        .zip(path.file_name().and_then(|name| name.to_str()))
    else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    Folder::open_read_only(parent)?.delete_sealed(name)
}

pub(super) fn is_archive_link_error(_problem: &std::io::Error) -> bool {
    false
}

pub(super) fn is_missing_local_error(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotADirectory
        || error.raw_os_error() == Some(267)
        || crate::opened_file::is_link_error(error)
}
