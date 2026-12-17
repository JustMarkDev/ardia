use std::fs::File;
use std::io;
use std::path::Path;

use super::not_a_file;

pub(super) fn open_without_following(path: &Path) -> io::Result<File> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => return Err(not_a_file(path)),
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Err(problem),
        _ => {}
    }
    File::open(path)
}
