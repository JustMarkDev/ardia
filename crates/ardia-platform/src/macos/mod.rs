use crate::{HostCapabilities, OsKind};

pub(crate) const fn os_kind() -> OsKind {
    OsKind::Mac
}

pub(crate) const fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Mac)
}

pub(crate) fn set_thread_role(role: crate::scheduling::ThreadRole) -> std::io::Result<()> {
    use crate::scheduling::ThreadRole;
    let qos = match role {
        ThreadRole::Interactive => libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE,
        ThreadRole::Utility => libc::qos_class_t::QOS_CLASS_UTILITY,
    };
    match unsafe { libc::pthread_set_qos_class_self_np(qos, 0) } {
        0 => Ok(()),
        code => Err(std::io::Error::from_raw_os_error(code)),
    }
}

#[cfg(test)]
mod tests {
    use crate::{HostCapabilities, NativePlatformCapabilities, OsKind, conformance};

    #[test]
    fn the_sampler_elevates_only_while_it_collects_the_stack() {
        use crate::scheduling::{background, sample_interactively};
        use libc::qos_class_t::{QOS_CLASS_USER_INTERACTIVE, QOS_CLASS_UTILITY};
        fn current() -> libc::qos_class_t {
            let mut qos = QOS_CLASS_UTILITY;
            let mut priority = 0;
            let rc = unsafe {
                libc::pthread_get_qos_class_np(libc::pthread_self(), &mut qos, &mut priority)
            };
            assert_eq!(rc, 0);
            qos
        }
        std::thread::spawn(background(|| {
            assert!(matches!(current(), QOS_CLASS_UTILITY));
            assert!(matches!(
                sample_interactively(current),
                Some(QOS_CLASS_USER_INTERACTIVE)
            ));
            assert!(matches!(current(), QOS_CLASS_UTILITY));
        }))
        .join()
        .unwrap();
    }

    #[test]
    fn macos_backend_reports_mac_capabilities() {
        assert_eq!(super::os_kind(), OsKind::Mac);
        assert_eq!(super::capabilities(), HostCapabilities::for_os(OsKind::Mac));
        conformance::assert_capabilities_provider(&NativePlatformCapabilities);
    }
}
