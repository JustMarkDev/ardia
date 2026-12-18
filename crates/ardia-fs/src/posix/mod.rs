#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod platform;

pub use platform::{clear_errno, random_u32};

pub fn listing_copy(dir: std::os::fd::RawFd) -> std::os::fd::RawFd {
    unsafe {
        libc::openat(
            dir,
            c".".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    }
}

pub fn close_on_exec_copy(fd: std::os::fd::RawFd) -> std::os::fd::RawFd {
    unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) }
}

#[cfg(any(target_os = "linux", test))]
pub fn read_lossy(path: impl AsRef<std::path::Path>) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    fn is_close_on_exec(fd: std::os::fd::RawFd) -> bool {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        assert!(flags >= 0);
        flags & libc::FD_CLOEXEC != 0
    }

    fn first_entry(dir: std::os::fd::RawFd) -> Option<Vec<u8>> {
        let copy = listing_copy(dir);
        assert!(copy >= 0);
        let stream = unsafe { libc::fdopendir(copy) };
        assert!(!stream.is_null());
        let mut found = None;
        loop {
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            if name.to_bytes() != b"." && name.to_bytes() != b".." {
                found = Some(name.to_bytes().to_vec());
                break;
            }
        }
        unsafe { libc::closedir(stream) };
        found
    }

    #[test]
    fn a_listing_copy_is_close_on_exec_and_reads_from_the_start() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("only"), b"1").unwrap();
        let folder = std::fs::File::open(dir.path()).unwrap();
        let copy = listing_copy(folder.as_raw_fd());
        assert!(copy >= 0);
        let copy = unsafe { OwnedFd::from_raw_fd(copy) };
        assert!(is_close_on_exec(copy.as_raw_fd()));
        assert_eq!(
            first_entry(folder.as_raw_fd()).as_deref(),
            Some(&b"only"[..])
        );
        assert_eq!(
            first_entry(folder.as_raw_fd()).as_deref(),
            Some(&b"only"[..]),
            "a second listing doesn't resume where the first stopped"
        );
    }

    #[test]
    fn a_close_on_exec_copy_is_close_on_exec() {
        let dir = tempfile::tempdir().unwrap();
        let folder = std::fs::File::open(dir.path()).unwrap();
        let copy = close_on_exec_copy(folder.as_raw_fd());
        assert!(copy >= 0);
        let copy = unsafe { OwnedFd::from_raw_fd(copy) };
        assert!(is_close_on_exec(copy.as_raw_fd()));
    }

    #[test]
    fn a_process_name_that_isnt_utf8_still_reads_its_stat_fields() {
        let dir = tempfile::tempdir().unwrap();
        let stat = dir.path().join("stat");
        std::fs::write(
            &stat,
            b"42 (bad\xff\xfe name) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 99 20",
        )
        .unwrap();
        assert!(std::fs::read_to_string(&stat).is_err());
        let text = read_lossy(&stat).expect("a stat that isn't UTF-8 still reads");
        let after_name = &text[text.rfind(')').unwrap() + 1..];
        assert_eq!(after_name.split_whitespace().nth(19), Some("99"));
    }
}
