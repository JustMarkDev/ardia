use std::fs::OpenOptions;

use super::{NO_FOLLOW, OpenFlags};

const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

impl OpenFlags for OpenOptions {
    fn open_flags(&mut self, flags: i32) -> &mut Self {
        use std::os::windows::fs::OpenOptionsExt;
        if flags & NO_FOLLOW != 0 {
            self.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        } else {
            self
        }
    }
}
