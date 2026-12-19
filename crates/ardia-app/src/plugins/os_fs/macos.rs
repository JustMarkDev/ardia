pub(crate) mod process {
    pub use super::{live_since as process_live_since, start_token as process_start_token};
}

pub use crate::plugins::os_fs::unix::is_reparse;
pub(crate) use crate::plugins::os_fs::unix::pointer;

fn running(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = i32::try_from(pid).ok().filter(|pid| *pid > 0)?;
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let read =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (read == size && info.pbi_status != libc::SZOMB).then_some(info)
}

pub fn live_since(pid: u32, written_secs: u64) -> bool {
    running(pid).is_some_and(|info| {
        info.pbi_start_tvsec <= written_secs.saturating_add(crate::plugins::os_fs::START_SLACK_SECS)
    })
}

pub fn start_token(pid: u32) -> Option<String> {
    running(pid).map(|info| format!("{}.{:06}", info.pbi_start_tvsec, info.pbi_start_tvusec))
}

pub(crate) fn exchange(dir: std::os::fd::RawFd, staged: &std::ffi::CStr, name: &str) -> bool {
    let Ok(name) = std::ffi::CString::new(name) else {
        return false;
    };
    unsafe { libc::renameatx_np(dir, staged.as_ptr(), dir, name.as_ptr(), libc::RENAME_SWAP) == 0 }
}
