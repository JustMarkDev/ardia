use std::fs::{DirBuilder, File, Metadata, OpenOptions};
use std::path::Path;

use super::UnixMode;

pub const KEEPS_EXECUTE_BITS: bool = false;
pub const NO_FOLLOW: i32 = 1;
pub const NO_WAIT: i32 = 2;

impl UnixMode for OpenOptions {
    fn unix_mode(&mut self, mode: u32) -> &mut Self {
        let _ = mode;
        self
    }
}

impl UnixMode for DirBuilder {
    fn unix_mode(&mut self, mode: u32) -> &mut Self {
        let _ = mode;
        self
    }
}

pub fn mode_of(meta: &Metadata) -> u32 {
    match (meta.is_dir(), meta.permissions().readonly()) {
        (true, false) => 0o755,
        (true, true) => 0o555,
        (false, false) => 0o644,
        (false, true) => 0o444,
    }
}

pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    let mut permissions = std::fs::metadata(path)?.permissions();
    permissions.set_readonly(mode & 0o222 == 0);
    std::fs::set_permissions(path, permissions)
}

pub fn set_file_mode(file: &File, mode: u32) -> std::io::Result<()> {
    let mut permissions = file.metadata()?.permissions();
    permissions.set_readonly(mode & 0o222 == 0);
    file.set_permissions(permissions)
}
