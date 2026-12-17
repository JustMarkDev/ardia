use crate::mock::FakePlatformCapabilities;
use crate::{
    HostCapabilities, HostCapability, NativePlatformCapabilities, OsKind,
    PlatformCapabilitiesProvider,
};

pub fn assert_capabilities_invariants(os: OsKind, capabilities: HostCapabilities) {
    assert!(capabilities.supports_folder_sync(), "{os:?}");
    assert_eq!(capabilities.app_owns_windows(), !os.is_mac(), "{os:?}");
    assert_eq!(
        capabilities.quits_with_last_window(),
        !os.is_mac(),
        "{os:?}"
    );
    assert_eq!(capabilities.needs_page_holes(), !os.is_mac(), "{os:?}");
    assert_eq!(capabilities.native_popup_menus(), os.is_mac(), "{os:?}");
    assert_eq!(
        capabilities.can_join_fullscreen_spaces(),
        os.is_mac(),
        "{os:?}"
    );
    assert_eq!(capabilities.can_handoff_caller_app(), os.is_mac(), "{os:?}");
    assert_eq!(capabilities.supports_icloud_sync(), os.is_mac(), "{os:?}");
    assert_eq!(
        capabilities.can_set_window_origin(),
        !os.is_linux(),
        "{os:?}"
    );
    assert!(capabilities.can_keep_on_top(), "{os:?}");
}

pub fn assert_capabilities_provider(provider: &dyn PlatformCapabilitiesProvider) {
    let os = provider.os();
    let capabilities = provider.capabilities();
    assert_eq!(capabilities, HostCapabilities::for_os(os), "{os:?}");
    assert_capabilities_invariants(os, capabilities);
}

pub fn assert_native_backend_conformance() {
    let provider = NativePlatformCapabilities;
    assert_eq!(provider.os(), OsKind::current());
    assert_eq!(provider.capabilities(), HostCapabilities::current());
    assert_capabilities_provider(&provider);
}

pub fn assert_mock_conformance() {
    for os in OsKind::ALL {
        let provider = FakePlatformCapabilities::for_os(os);
        assert_eq!(provider.os(), os);
        assert_capabilities_provider(&provider);
    }

    let default_fake = FakePlatformCapabilities::default();
    assert_eq!(default_fake.os(), OsKind::current());
    assert_capabilities_provider(&default_fake);

    let mut overridden = FakePlatformCapabilities::new(
        OsKind::Linux,
        HostCapabilities::for_os(OsKind::Linux)
            .with(HostCapability::CanSetWindowOrigin, true)
            .with(HostCapability::CanKeepOnTop, false),
    );
    assert_eq!(overridden.os(), OsKind::Linux);
    assert!(overridden.capabilities().can_set_window_origin());
    assert!(!overridden.capabilities().can_keep_on_top());

    let mac_caps = HostCapabilities::for_os(OsKind::Mac);
    overridden.set_os(OsKind::Mac);
    overridden.set_capabilities(mac_caps);
    assert_capabilities_provider(&overridden);

    let custom = FakePlatformCapabilities::for_os(OsKind::Windows).with_capabilities(mac_caps);
    assert_eq!(custom.os(), OsKind::Windows);
    assert_eq!(custom.capabilities(), mac_caps);
}

#[cfg(test)]
mod tests {
    use super::{assert_mock_conformance, assert_native_backend_conformance};

    #[test]
    fn mock_provider_satisfies_conformance() {
        assert_mock_conformance();
    }

    #[test]
    fn native_provider_satisfies_conformance() {
        assert_native_backend_conformance();
    }
}
