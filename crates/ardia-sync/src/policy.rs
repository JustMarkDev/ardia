#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncPlatformPolicy {
    pub platform: ardia_state::platform_copy::Platform,
    pub icloud_supported: bool,
    pub folder_sync_supported: bool,
}

impl SyncPlatformPolicy {
    pub const fn current() -> Self {
        Self::for_platform(ardia_state::platform_copy::PLATFORM)
    }

    pub const fn for_platform(platform: ardia_state::platform_copy::Platform) -> Self {
        match platform {
            ardia_state::platform_copy::Platform::Mac => Self::mac(),
            ardia_state::platform_copy::Platform::Linux => Self::linux(),
            ardia_state::platform_copy::Platform::Windows => Self::windows(),
        }
    }

    pub const fn mac() -> Self {
        Self {
            platform: ardia_state::platform_copy::Platform::Mac,
            icloud_supported: true,
            folder_sync_supported: true,
        }
    }

    pub const fn linux() -> Self {
        Self {
            platform: ardia_state::platform_copy::Platform::Linux,
            icloud_supported: false,
            folder_sync_supported: true,
        }
    }

    pub const fn windows() -> Self {
        Self {
            platform: ardia_state::platform_copy::Platform::Windows,
            icloud_supported: false,
            folder_sync_supported: true,
        }
    }
}

#[test]
fn folder_sync_is_portable_and_icloud_requires_mac() {
    use ardia_state::platform_copy::Platform;
    for platform in [Platform::Mac, Platform::Linux, Platform::Windows] {
        let policy = SyncPlatformPolicy::for_platform(platform);
        assert_eq!(policy.platform, platform);
        assert!(policy.folder_sync_supported);
        assert_eq!(policy.icloud_supported, platform == Platform::Mac);
    }
}
