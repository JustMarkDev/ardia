use std::os::windows::fs::OpenOptionsExt as _;

use super::FileIdentity;

const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

impl FileIdentity {
    pub fn of(path: &str) -> Option<FileIdentity> {
        Self::opened(path, 0)
    }

    pub fn without_following(path: &str) -> Option<FileIdentity> {
        Self::opened(path, FILE_FLAG_OPEN_REPARSE_POINT)
    }

    fn opened(path: &str, flags: u32) -> Option<FileIdentity> {
        if path.is_empty() {
            return None;
        }
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | flags)
            .open(path)
            .ok()?;
        Self::of_file(&file)
    }

    pub fn of_file(file: &std::fs::File) -> Option<FileIdentity> {
        let found = file.metadata().ok()?;
        let info = winapi_util::file::information(winapi_util::HandleRef::from_file(file)).ok()?;
        Some(Self::with_id(
            info.volume_serial_number(),
            info.file_index(),
            &found,
        ))
    }
}

pub(super) fn open_without_following(path: &str) -> std::io::Result<std::fs::File> {
    std::fs::File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}
