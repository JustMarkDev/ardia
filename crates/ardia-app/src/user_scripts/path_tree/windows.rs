use std::fs::{Metadata, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

pub(super) fn is_reparse(meta: &Metadata) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub(super) fn open_flags(options: &mut OpenOptions) {
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
}

pub(super) fn lock_flags(options: &mut OpenOptions) {
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
}

pub(in crate::user_scripts) fn stamp_of(meta: &Metadata) -> String {
    format!(
        "{:x}:{}:{}:{}",
        meta.file_attributes(),
        meta.file_size(),
        meta.last_write_time(),
        meta.creation_time()
    )
}
