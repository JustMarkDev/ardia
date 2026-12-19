use std::io::Result;
use std::os::fd::{AsRawFd, OwnedFd};

use crate::beneath::checked;

pub(crate) fn open_relative(
    dir: &OwnedFd,
    name: &std::ffi::CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> Result<OwnedFd> {
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = flags as u64;
    how.mode = u64::from(mode);
    how.resolve = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_XDEV;
    checked(unsafe {
        libc::syscall(
            libc::SYS_openat2,
            dir.as_raw_fd(),
            name.as_ptr(),
            &how,
            std::mem::size_of_val(&how),
        ) as libc::c_int
    })
}

#[test]
fn desktop_folder_handles_refuse_linked_and_malformed_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("parent");
    let outside = tmp.path().join("outside");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("data"), b"private").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("linked")).unwrap();
    std::os::unix::fs::symlink(outside.join("data"), root.join("file")).unwrap();
    let folder = crate::beneath::Folder::open(&root).unwrap();
    for path in [
        "linked/data",
        "../outside/data",
        "file",
        "/file",
        "a\0/file",
    ] {
        assert!(folder.read_path_bounded(path, 20).is_err(), "{path:?}");
    }
    assert!(folder.append("file").is_err());
    assert_eq!(std::fs::read(outside.join("data")).unwrap(), b"private");
    folder.create_folder("kept").unwrap();
    folder
        .folder_at("kept")
        .unwrap()
        .replace("data", b"public")
        .unwrap();
    assert_eq!(
        folder.read_path_bounded("kept/data", 6).unwrap().as_deref(),
        Some(b"public".as_slice())
    );
}
