use std::io;
use std::path::Path;

use super::not_supported;

pub(super) fn flush_dir(dir: &Path) -> io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const ACCESS_DENIED: i32 = 5;
    const INVALID_FUNCTION: i32 = 1;
    const INVALID_PARAMETER: i32 = 87;
    let flushed = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .and_then(|folder| folder.sync_all());
    match flushed {
        Err(problem)
            if matches!(
                problem.raw_os_error(),
                Some(ACCESS_DENIED | INVALID_FUNCTION | INVALID_PARAMETER)
            ) =>
        {
            Err(not_supported())
        }
        other => other,
    }
}

pub(super) fn open_to_flush(path: &Path) -> io::Result<std::fs::File> {
    std::fs::OpenOptions::new().write(true).open(path)
}
