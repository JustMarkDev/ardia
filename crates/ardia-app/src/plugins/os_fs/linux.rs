use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::plugins::os_fs::Published;

const MEMBARRIER_CMD_GLOBAL: libc::c_int = 1;
const RETIRED_LINK_RELEASE: &str = "retired plugin link release";
const PATH_WALK_GRACE_WITHOUT_MEMBARRIER: Duration = Duration::from_millis(100);

static PATH_WALK_GRACES_STARTED: AtomicU64 = AtomicU64::new(0);
static PATH_WALK_GRACES_PASSED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn publish_staged(
    dir: std::os::fd::RawFd,
    staged: &std::ffi::CStr,
    name: &str,
) -> Published {
    let Ok(name) = std::ffi::CString::new(name) else {
        return Published::Failed;
    };
    let exchanged = unsafe {
        libc::renameat2(
            dir,
            staged.as_ptr(),
            dir,
            name.as_ptr(),
            libc::RENAME_EXCHANGE,
        ) == 0
    };
    if exchanged {
        Published::Exchanged
    } else {
        Published::Failed
    }
}

pub(crate) fn discard_staged(dir: BorrowedFd<'_>, staged: &str) {
    let displaced = ardia_fs::atomic::open_at(dir, staged, libc::O_PATH | libc::O_NOFOLLOW, 0);
    let _ = ardia_fs::atomic::unlink_at(dir, staged);
    if let Ok(displaced) = displaced {
        let needed = PATH_WALK_GRACES_STARTED.load(Ordering::SeqCst) + 1;
        crate::counted::schedule_under(RETIRED_LINK_RELEASE, Duration::ZERO, move || {
            release_after_path_walks(needed, displaced);
        });
    }
}

fn release_after_path_walks(needed: u64, link: OwnedFd) {
    if PATH_WALK_GRACES_PASSED.load(Ordering::SeqCst) < needed {
        let started = PATH_WALK_GRACES_STARTED.fetch_add(1, Ordering::SeqCst) + 1;
        if !wait_out_path_walks() {
            crate::counted::schedule_under(
                RETIRED_LINK_RELEASE,
                PATH_WALK_GRACE_WITHOUT_MEMBARRIER,
                move || drop(link),
            );
            return;
        }
        PATH_WALK_GRACES_PASSED.fetch_max(started, Ordering::SeqCst);
    }
    drop(link);
}

fn wait_out_path_walks() -> bool {
    unsafe { libc::syscall(libc::SYS_membarrier, MEMBARRIER_CMD_GLOBAL, 0, 0) == 0 }
}
