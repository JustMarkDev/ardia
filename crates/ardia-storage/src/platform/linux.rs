use super::Priority;

pub fn lower_current_thread() -> Priority {
    let status = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
    if status == 0 {
        Priority::Utility
    } else {
        Priority::Unchanged
    }
}
