use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

pub fn new_file(path: &Path, _private: bool) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

const VERBATIM: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
const DEVICE: &[u16] = &[b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16];
const SHARE: &[u16] = &[b'\\' as u16, b'\\' as u16];
const VERBATIM_SHARE: &[u16] = &[
    b'\\' as u16,
    b'\\' as u16,
    b'?' as u16,
    b'\\' as u16,
    b'U' as u16,
    b'N' as u16,
    b'C' as u16,
    b'\\' as u16,
];

pub(super) fn verbatim(absolute: &[u16]) -> Vec<u16> {
    let mut wide = if absolute.starts_with(VERBATIM) || absolute.starts_with(DEVICE) {
        absolute.to_vec()
    } else if let Some(share) = absolute.strip_prefix(SHARE) {
        [VERBATIM_SHARE, share].concat()
    } else {
        [VERBATIM, absolute].concat()
    };
    wide.push(0);
    wide
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let absolute = std::path::absolute(path)?;
    Ok(verbatim(
        &absolute.as_os_str().encode_wide().collect::<Vec<u16>>(),
    ))
}

pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from)?, wide(to)?);
    let moved = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn sync_folder(_folder: &Path) -> io::Result<()> {
    Ok(())
}
