use super::Priority;
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

pub fn lower_current_thread() -> Priority {
    let status = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    if status != 0 {
        Priority::Utility
    } else {
        Priority::Unchanged
    }
}
