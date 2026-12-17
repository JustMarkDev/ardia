use std::fs::File;
use std::path::{Path, PathBuf};

pub(super) type Root = Option<File>;

pub(super) fn open_root_dir(root: PathBuf) -> Root {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(root)
        .ok()?;
    file.metadata().ok()?.is_dir().then_some(file)
}

pub(super) fn open_beneath(root_handle: &Root, parts: &[&str]) -> Option<File> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };

    fn final_path(file: &File) -> Option<PathBuf> {
        let mut buffer = vec![0u16; 512];
        loop {
            let capacity = u32::try_from(buffer.len()).ok()?;
            let written = unsafe {
                GetFinalPathNameByHandleW(
                    file.as_raw_handle(),
                    buffer.as_mut_ptr(),
                    capacity,
                    FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
                )
            } as usize;
            if written == 0 {
                return None;
            }
            if written < buffer.len() {
                buffer.truncate(written);
                return Some(PathBuf::from(std::ffi::OsString::from_wide(&buffer)));
            }
            buffer.resize(written + 1, 0);
        }
    }

    let opens_cleanly = |path: &Path, directory: bool| -> Option<File> {
        let flags = FILE_FLAG_OPEN_REPARSE_POINT
            | if directory {
                FILE_FLAG_BACKUP_SEMANTICS
            } else {
                0
            };
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(path)
            .ok()?;
        let metadata = file.metadata().ok()?;
        let kind_matches = if directory {
            metadata.is_dir()
        } else {
            metadata.is_file()
        };
        (kind_matches && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
            .then_some(file)
    };

    let root = final_path(root_handle.as_ref()?)?;
    let (last, walk) = parts.split_last()?;
    let mut located = root.clone();
    for part in walk {
        located.push(part);
        opens_cleanly(&located, true)?;
    }
    located.push(last);
    let file = opens_cleanly(&located, false)?;
    let resolved = final_path(&file)?;
    (resolved != root && resolved.starts_with(&root)).then_some(file)
}
