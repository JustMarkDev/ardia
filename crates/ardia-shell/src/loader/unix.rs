use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::PathBuf;

pub(super) type Root = Option<OwnedFd>;

pub(super) fn open_root_dir(root: PathBuf) -> Root {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let root_name = CString::new(root.as_os_str().as_bytes()).ok()?;
    let descriptor = unsafe {
        libc::open(
            root_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor) })
}

pub(super) fn open_beneath(root: &Root, parts: &[&str]) -> Option<File> {
    use std::ffi::{CStr, CString};

    fn open_at(directory: RawFd, name: &CStr, flags: libc::c_int) -> Option<OwnedFd> {
        let descriptor = unsafe { libc::openat(directory, name.as_ptr(), flags) };
        (descriptor >= 0).then(|| unsafe { OwnedFd::from_raw_fd(descriptor) })
    }

    let root_fd = root.as_ref()?.as_raw_fd();
    let (last, walk) = parts.split_last()?;
    let mut owned: Option<OwnedFd> = None;
    for part in walk {
        let name = CString::new(*part).ok()?;
        let parent = owned.as_ref().map_or(root_fd, AsRawFd::as_raw_fd);
        owned = Some(open_at(
            parent,
            &name,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )?);
    }
    let name = CString::new(*last).ok()?;
    let parent = owned.as_ref().map_or(root_fd, AsRawFd::as_raw_fd);
    let file = File::from(open_at(
        parent,
        &name,
        libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC,
    )?);
    file.metadata().ok()?.is_file().then_some(file)
}
