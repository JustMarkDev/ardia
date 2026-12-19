use std::ffi::{CString, c_void};
use std::os::fd::AsRawFd;
use std::os::raw::{c_char, c_int};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::Path;

use crate::ipc::socket::Access;

const ACL_TYPE_EXTENDED: c_int = 0x0000_0100;
const ACL_FIRST_ENTRY: c_int = 0;
const ACL_NEXT_ENTRY: c_int = -1;
const ACL_EXTENDED_ALLOW: c_int = 1;
const ACL_EXTENDED_DENY: c_int = 2;
const MODIFYING: [c_int; 6] = [1 << 2, 1 << 5, 1 << 4, 1 << 6, 1 << 12, 1 << 13];

unsafe extern "C" {
    fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
    fn acl_get_link_np(path: *const c_char, kind: c_int) -> *mut c_void;
    fn acl_get_entry(acl: *mut c_void, entry_id: c_int, entry: *mut *mut c_void) -> c_int;
    fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
    fn acl_get_permset(entry: *mut c_void, permset: *mut *mut c_void) -> c_int;
    fn acl_get_perm_np(permset: *mut c_void, perm: c_int) -> c_int;
    fn acl_get_qualifier(entry: *mut c_void) -> *mut c_void;
    fn acl_free(object: *mut c_void) -> c_int;
    fn acl_init(count: c_int) -> *mut c_void;
    fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
    fn mbr_uid_to_uuid(uid: libc::uid_t, uuid: *mut u8) -> c_int;
}

fn missing(error: Option<i32>) -> Access {
    match error {
        Some(libc::ENOENT | libc::ENOTSUP) => Access::None,
        _ => Access::Unknown,
    }
}

fn classify(acl: *mut c_void, modifying_only: bool) -> Access {
    let mut owner = [0u8; 16];
    let owner_known = unsafe { mbr_uid_to_uuid(libc::geteuid(), owner.as_mut_ptr()) } == 0;
    let mut entry: *mut c_void = std::ptr::null_mut();
    let mut id = ACL_FIRST_ENTRY;
    let mut entries = 0;
    while unsafe { acl_get_entry(acl, id, &mut entry) } == 0 && !entry.is_null() {
        id = ACL_NEXT_ENTRY;
        entries += 1;
        let mut tag = 0;
        if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 {
            return Access::AllowsOthers;
        }
        if tag == ACL_EXTENDED_DENY {
            continue;
        }
        if tag != ACL_EXTENDED_ALLOW {
            return Access::AllowsOthers;
        }
        if modifying_only {
            let mut permissions: *mut c_void = std::ptr::null_mut();
            if unsafe { acl_get_permset(entry, &mut permissions) } != 0 || permissions.is_null() {
                return Access::AllowsOthers;
            }
            if !MODIFYING
                .iter()
                .any(|perm| unsafe { acl_get_perm_np(permissions, *perm) } != 0)
            {
                continue;
            }
        }
        if !owner_known {
            return Access::AllowsOthers;
        }
        let qualifier = unsafe { acl_get_qualifier(entry) };
        if qualifier.is_null() {
            return Access::AllowsOthers;
        }
        let names_owner =
            unsafe { std::slice::from_raw_parts(qualifier.cast::<u8>(), 16) } == owner;
        unsafe { acl_free(qualifier) };
        if !names_owner {
            return Access::AllowsOthers;
        }
    }
    if entries == 0 {
        Access::None
    } else {
        Access::DenyOnly
    }
}

fn classified(acl: *mut c_void, modifying_only: bool) -> Access {
    if acl.is_null() {
        return missing(std::io::Error::last_os_error().raw_os_error());
    }
    let access = classify(acl, modifying_only);
    unsafe { acl_free(acl) };
    access
}

pub fn extended_access(fd: c_int) -> Access {
    classified(unsafe { acl_get_fd_np(fd, ACL_TYPE_EXTENDED) }, false)
}

pub fn others_can_modify(path: &std::path::Path) -> Access {
    use std::os::unix::ffi::OsStrExt;
    let Ok(name) = CString::new(path.as_os_str().as_bytes()) else {
        return Access::Unknown;
    };
    classified(
        unsafe { acl_get_link_np(name.as_ptr(), ACL_TYPE_EXTENDED) },
        true,
    )
}

pub fn clear(fd: c_int) -> bool {
    let empty = unsafe { acl_init(0) };
    if empty.is_null() {
        return false;
    }
    let cleared = unsafe { acl_set_fd_np(fd, empty, ACL_TYPE_EXTENDED) } == 0;
    unsafe { acl_free(empty) };
    cleared
}

pub(crate) fn ignores_ownership(fd: std::os::raw::c_int) -> Option<bool> {
    let mut volume: libc::statfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::fstatfs(fd, &mut volume) } == 0)
        .then_some(volume.f_flags & libc::MNT_IGNORE_OWNERSHIP as u32 != 0)
}

pub(crate) fn repair_owned_lock_mode(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.file_type().is_file() || meta.uid() != unsafe { libc::geteuid() } {
        return false;
    }
    let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    unsafe {
        libc::fchmodat(
            libc::AT_FDCWD,
            name.as_ptr(),
            0o600,
            libc::AT_SYMLINK_NOFOLLOW,
        ) == 0
    }
}

pub(crate) fn peer_uid(stream: &UnixStream) -> Option<libc::uid_t> {
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    (unsafe { libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) } == 0).then_some(uid)
}
