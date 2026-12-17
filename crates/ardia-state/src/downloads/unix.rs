use std::os::unix::fs::OpenOptionsExt as _;

use super::FileIdentity;

impl FileIdentity {
    pub fn of(path: &str) -> Option<FileIdentity> {
        if path.is_empty() {
            return None;
        }
        std::fs::metadata(path)
            .ok()
            .map(|found| Self::from_metadata(&found))
    }

    pub fn without_following(path: &str) -> Option<FileIdentity> {
        if path.is_empty() {
            return None;
        }
        std::fs::symlink_metadata(path)
            .ok()
            .map(|found| Self::from_metadata(&found))
    }

    pub fn of_file(file: &std::fs::File) -> Option<FileIdentity> {
        file.metadata()
            .ok()
            .map(|found| Self::from_metadata(&found))
    }

    pub fn from_metadata(found: &std::fs::Metadata) -> FileIdentity {
        use std::os::unix::fs::MetadataExt as _;
        Self::with_id(found.dev(), found.ino(), found)
    }
}

pub(super) fn open_without_following(path: &str) -> std::io::Result<std::fs::File> {
    std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
}
