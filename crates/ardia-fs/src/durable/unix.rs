use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

pub fn new_file(path: &Path, private: bool) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(if private { 0o600 } else { 0o666 })
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
}

pub fn replace(_staged: File, from: &Path, to: &Path) -> io::Result<super::Moved> {
    std::fs::rename(from, to).map(|()| super::Moved::settled())
}

pub fn sync_folder(folder: &Path) -> io::Result<()> {
    File::open(folder)?.sync_all()
}
