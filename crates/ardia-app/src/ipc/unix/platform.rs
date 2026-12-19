use crate::ipc::socket::Access;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::Path;

pub fn extended_access(_: std::os::raw::c_int) -> Access {
    Access::None
}

pub fn others_can_modify(_: &std::path::Path) -> Access {
    Access::None
}

pub fn clear(_: std::os::raw::c_int) -> bool {
    false
}

pub(crate) fn ignores_ownership(_: std::os::raw::c_int) -> Option<bool> {
    Some(false)
}

pub(crate) fn repair_owned_lock_mode(_path: &Path) -> bool {
    false
}

pub(crate) fn peer_uid(stream: &UnixStream) -> Option<libc::uid_t> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let got = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    (got == 0).then_some(cred.uid)
}
