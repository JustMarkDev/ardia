use std::fs::{DirBuilder, File, Metadata, OpenOptions};
use std::path::Path;

use super::{OpenFlags, UnixMode};

pub const KEEPS_EXECUTE_BITS: bool = true;
pub const NO_FOLLOW: i32 = libc::O_NOFOLLOW;
pub const NO_WAIT: i32 = libc::O_NONBLOCK;

impl UnixMode for OpenOptions {
    fn unix_mode(&mut self, mode: u32) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.mode(mode)
    }
}

impl UnixMode for DirBuilder {
    fn unix_mode(&mut self, mode: u32) -> &mut Self {
        use std::os::unix::fs::DirBuilderExt;
        self.mode(mode)
    }
}

impl OpenFlags for OpenOptions {
    fn open_flags(&mut self, flags: i32) -> &mut Self {
        use std::os::unix::fs::OpenOptionsExt;
        self.custom_flags(flags)
    }
}

pub fn mode_of(meta: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode()
}

pub fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

pub fn set_file_mode(file: &File, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(mode))
}
