use crate::{HostCapabilities, OsKind};

pub(crate) const fn os_kind() -> OsKind {
    OsKind::Windows
}

pub(crate) const fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Windows)
}

#[cfg(test)]
mod tests {
    use crate::{HostCapabilities, NativePlatformCapabilities, OsKind, conformance};

    #[test]
    fn windows_backend_reports_windows_capabilities() {
        assert_eq!(super::os_kind(), OsKind::Windows);
        assert_eq!(
            super::capabilities(),
            HostCapabilities::for_os(OsKind::Windows)
        );
        conformance::assert_capabilities_provider(&NativePlatformCapabilities);
    }
}
