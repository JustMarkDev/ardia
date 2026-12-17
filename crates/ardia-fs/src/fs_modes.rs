#[cfg(unix)]
#[path = "fs_modes/unix.rs"]
mod platform;
#[cfg(not(unix))]
#[path = "fs_modes/non_unix.rs"]
mod platform;
#[cfg(windows)]
mod windows;

pub use platform::{KEEPS_EXECUTE_BITS, NO_FOLLOW, NO_WAIT, mode_of, set_file_mode, set_mode};

pub fn pinned_executable(raw_mode: u64, keeps_execute_bits: bool) -> bool {
    keeps_execute_bits && raw_mode & 0o111 != 0
}

pub trait UnixMode {
    fn unix_mode(&mut self, mode: u32) -> &mut Self;
}

pub trait OpenFlags {
    fn open_flags(&mut self, flags: i32) -> &mut Self;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    File,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryStamp {
    pub kind: EntryKind,
    pub writable: bool,
    pub executable: Option<bool>,
    pub stamp: [u64; 9],
}

impl EntryStamp {
    pub fn same_object(&self, other: &EntryStamp) -> bool {
        self.stamp[..3] == other.stamp[..3]
    }
}
