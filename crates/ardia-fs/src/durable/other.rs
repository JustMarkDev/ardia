use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

pub fn new_file(path: &Path, _private: bool) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

pub fn replace(_staged: File, from: &Path, to: &Path) -> io::Result<super::Moved> {
    std::fs::rename(from, to).map(|()| super::Moved::settled())
}

pub fn sync_folder(_folder: &Path) -> io::Result<()> {
    Ok(())
}
