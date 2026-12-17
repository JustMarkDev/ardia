use std::fs::{File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Links {
    Follow,
    Refuse,
}

pub enum Opened {
    Missing,
    Failed(std::io::Error),
    File(File, Metadata),
}

pub fn is_link_error(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ELOOP)
    }
    #[cfg(not(unix))]
    {
        error.kind() == std::io::ErrorKind::Other && error.raw_os_error().is_none()
    }
}

pub fn open(path: &Path, links: Links) -> Opened {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let refuse = if links == Links::Refuse {
            libc::O_NOFOLLOW
        } else {
            0
        };
        options.custom_flags(refuse | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(not(unix))]
    if links == Links::Refuse
        && std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Opened::Failed(std::io::Error::other("the path is a link"));
    }
    match options.open(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Opened::Missing,
        Err(error) => Opened::Failed(error),
        Ok(file) => match file.metadata() {
            Ok(meta) => Opened::File(file, meta),
            Err(error) => Opened::Failed(error),
        },
    }
}

pub fn read_limited(file: File, limit: u64) -> Option<Vec<u8>> {
    let expected = file.metadata().map_or(0, |meta| meta.len()).min(limit);
    let mut bytes = Vec::with_capacity(usize::try_from(expected).unwrap_or(0));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub fn read_regular(path: &Path, limit: u64, links: Links) -> Option<Vec<u8>> {
    match open(path, links) {
        Opened::File(file, meta) if meta.is_file() && meta.len() <= limit => {
            read_limited(file, limit)
        }
        _ => None,
    }
}

pub fn remove_if_unchanged(path: &Path, opened: &Metadata) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let unchanged = std::fs::symlink_metadata(path)
            .is_ok_and(|now| now.dev() == opened.dev() && now.ino() == opened.ino());
        if !unchanged {
            return;
        }
    }
    #[cfg(not(unix))]
    let _ = opened;
    let _ = std::fs::remove_file(path);
}

#[cfg(unix)]
pub fn opened_path(file: &File) -> Option<PathBuf> {
    crate::atomic::directory_path(file)
}

#[cfg(windows)]
pub fn opened_path(file: &File) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(
            file: *mut std::ffi::c_void,
            path: *mut u16,
            capacity: u32,
            flags: u32,
        ) -> u32;
    }
    let handle = file.as_raw_handle();
    let mut buffer = vec![0u16; 512];
    loop {
        let written = unsafe {
            GetFinalPathNameByHandleW(handle, buffer.as_mut_ptr(), buffer.len() as u32, 0)
        };
        if written == 0 {
            return None;
        }
        let written = written as usize;
        if written < buffer.len() {
            return Some(PathBuf::from(std::ffi::OsString::from_wide(
                &buffer[..written],
            )));
        }
        if written > 65_536 {
            return None;
        }
        buffer.resize(written + 1, 0);
    }
}

#[cfg(not(any(unix, windows)))]
pub fn opened_path(_: &File) -> Option<PathBuf> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_file_that_grows_after_it_was_checked_is_read_only_up_to_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"twelve bytes").unwrap();
        let Opened::File(opened, meta) = open(&file, Links::Refuse) else {
            panic!("opened");
        };
        assert_eq!(meta.len(), 12);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .unwrap()
            .write_all(b" and more")
            .unwrap();
        assert_eq!(
            read_limited(opened, 12),
            None,
            "the growth is seen and refused"
        );
    }

    #[test]
    fn a_name_replaced_after_the_open_does_not_change_what_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"first").unwrap();
        let Opened::File(opened, _) = open(&file, Links::Refuse) else {
            panic!("opened");
        };
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&file, b"second").unwrap();
        assert_eq!(read_limited(opened, 64).as_deref(), Some(&b"first"[..]));
    }

    #[test]
    fn an_entry_is_removed_only_while_it_is_the_one_opened() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"old").unwrap();
        let Opened::File(_, meta) = open(&file, Links::Refuse) else {
            panic!("opened");
        };
        let newer = dir.path().join("newer");
        std::fs::write(&newer, b"new").unwrap();
        std::fs::rename(&newer, &file).unwrap();
        remove_if_unchanged(&file, &meta);
        assert_eq!(std::fs::read(&file).unwrap(), b"new", "a newer entry stays");
        let Opened::File(_, meta) = open(&file, Links::Refuse) else {
            panic!("opened");
        };
        remove_if_unchanged(&file, &meta);
        assert!(!file.exists());
    }

    #[test]
    fn a_read_takes_the_file_it_checked_and_stops_at_its_limit() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"twelve bytes").unwrap();
        assert_eq!(
            read_regular(&file, 12, Links::Refuse).as_deref(),
            Some(&b"twelve bytes"[..])
        );
        assert_eq!(
            read_regular(&file, 11, Links::Refuse),
            None,
            "over the limit"
        );
        assert_eq!(
            read_regular(dir.path(), 1 << 20, Links::Refuse),
            None,
            "a folder"
        );
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert_eq!(
            read_regular(&link, 1 << 20, Links::Refuse),
            None,
            "a link is refused"
        );
        assert!(read_regular(&link, 1 << 20, Links::Follow).is_some());
        assert_eq!(
            read_regular(&dir.path().join("none"), 12, Links::Refuse),
            None
        );
    }

    #[test]
    fn the_opened_path_names_the_file_behind_the_descriptor() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data");
        std::fs::write(&file, b"x").unwrap();
        let Opened::File(opened, _) = open(&file, Links::Refuse) else {
            panic!("opened");
        };
        let named = opened_path(&opened).expect("a path");
        assert_eq!(named, file.canonicalize().unwrap());
        assert!(named.starts_with(dir.path().canonicalize().unwrap()));
    }
}
