use super::Links;
use std::fs::{File, Metadata};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub fn is_link_error(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(libc::ELOOP)
}

pub(super) fn open(path: &Path, links: Links) -> std::io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    let refuse = if links == Links::Refuse {
        libc::O_NOFOLLOW
    } else {
        0
    };
    options.custom_flags(refuse | libc::O_NONBLOCK | libc::O_CLOEXEC);
    options.open(path)
}

pub fn remove_if_unchanged(path: &Path, opened: &Metadata) {
    let unchanged = std::fs::symlink_metadata(path)
        .is_ok_and(|now| now.dev() == opened.dev() && now.ino() == opened.ino());
    if !unchanged {
        return;
    }
    let _ = std::fs::remove_file(path);
}

pub fn opened_path(file: &File) -> Option<PathBuf> {
    crate::atomic::directory_path(file)
}
