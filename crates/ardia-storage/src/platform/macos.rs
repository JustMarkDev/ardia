use super::Priority;

pub fn lower_current_thread() -> Priority {
    let status =
        unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
    if status == 0 {
        Priority::Utility
    } else {
        Priority::Unchanged
    }
}
