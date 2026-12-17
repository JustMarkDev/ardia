use std::fs::File;
use std::io;
use std::path::Path;

use super::not_a_file;

pub(super) fn open_without_following(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path);
    match opened {
        Err(problem) if problem.raw_os_error() == Some(libc::ELOOP) => Err(not_a_file(path)),
        other => other,
    }
}
