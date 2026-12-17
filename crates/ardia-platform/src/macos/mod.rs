use crate::{HostCapabilities, OsKind};

pub(crate) const fn os_kind() -> OsKind {
    OsKind::Mac
}

pub(crate) const fn capabilities() -> HostCapabilities {
    HostCapabilities::for_os(OsKind::Mac)
}

#[cfg(test)]
mod tests {
    use crate::{HostCapabilities, NativePlatformCapabilities, OsKind, conformance};

    #[test]
    fn macos_backend_reports_mac_capabilities() {
        assert_eq!(super::os_kind(), OsKind::Mac);
        assert_eq!(super::capabilities(), HostCapabilities::for_os(OsKind::Mac));
        conformance::assert_capabilities_provider(&NativePlatformCapabilities);
    }
}
