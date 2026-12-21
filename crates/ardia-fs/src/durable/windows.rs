use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Foundation as win;
use windows_sys::Win32::Storage::FileSystem as fs;
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

const RENAME_REPLACE_IF_EXISTS: u32 = 0x1;
const RENAME_POSIX_SEMANTICS: u32 = 0x2;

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

pub fn replace(from: &Path, to: &Path) -> io::Result<super::Moved> {
    let staged = OpenOptions::new()
        .access_mode(fs::DELETE | fs::FILE_GENERIC_WRITE)
        .share_mode(fs::FILE_SHARE_READ | fs::FILE_SHARE_WRITE | fs::FILE_SHARE_DELETE)
        .open(from)?;
    match rename_over_readers(&staged, &wide(to)?) {
        Ok(()) => Ok(super::Moved {
            settled: staged.sync_all(),
        }),
        Err(error) if posix_rename_unsupported(&error) => {
            drop(staged);
            move_over(from, to).map(|()| super::Moved::settled())
        }
        Err(error) => Err(error),
    }
}

fn posix_rename_unsupported(error: &io::Error) -> bool {
    error.raw_os_error().is_some_and(|code| {
        [
            win::ERROR_INVALID_PARAMETER,
            win::ERROR_NOT_SUPPORTED,
            win::ERROR_INVALID_FUNCTION,
        ]
        .into_iter()
        .any(|unsupported| code == unsupported as i32)
    })
}

fn rename_over_readers(staged: &File, target: &[u16]) -> io::Result<()> {
    let name = target.strip_suffix(&[0]).unwrap_or(target);
    let header = std::mem::offset_of!(fs::FILE_RENAME_INFO, FileName);
    let length = name.len() * 2;
    let bytes = (header + length + 2).max(size_of::<fs::FILE_RENAME_INFO>());
    let mut buffer = vec![0u64; bytes.div_ceil(8)];
    let base = buffer.as_mut_ptr().cast::<u8>();
    let info = base.cast::<fs::FILE_RENAME_INFO>();
    unsafe {
        std::ptr::addr_of_mut!((*info).Anonymous)
            .cast::<u32>()
            .write(RENAME_REPLACE_IF_EXISTS | RENAME_POSIX_SEMANTICS);
        std::ptr::addr_of_mut!((*info).RootDirectory).write(std::ptr::null_mut());
        std::ptr::addr_of_mut!((*info).FileNameLength).write(length as u32);
        std::ptr::copy_nonoverlapping(name.as_ptr().cast::<u8>(), base.add(header), length);
    }
    let renamed = unsafe {
        fs::SetFileInformationByHandle(
            staged.as_raw_handle(),
            fs::FileRenameInfoEx,
            buffer.as_ptr().cast(),
            bytes as u32,
        )
    };
    if renamed == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn move_over(from: &Path, to: &Path) -> io::Result<()> {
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
