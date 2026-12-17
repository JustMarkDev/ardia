use crate::{HostCapabilities, OsKind};

pub(crate) const fn os_kind() -> OsKind {
    OsKind::Linux
}

pub(crate) const fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Linux)
}

#[cfg(test)]
mod tests {
    use crate::{HostCapabilities, NativePlatformCapabilities, OsKind, conformance};

    #[test]
    fn linux_backend_reports_linux_capabilities() {
        assert_eq!(super::os_kind(), OsKind::Linux);
        assert_eq!(
            super::capabilities(),
            HostCapabilities::for_os(OsKind::Linux)
        );
        conformance::assert_capabilities_provider(&NativePlatformCapabilities);
    }
}
