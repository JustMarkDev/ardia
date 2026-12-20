use crate::features::Platform;

use super::CONTRACT_API_VERSION;
use super::scopes::{ManifestCapabilities, PluginCapability, PluginCapabilitySet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CapabilitySupport {
    Supported,
    Adapted { note: &'static str },
    Unsupported { reason: &'static str },
}

impl CapabilitySupport {
    #[must_use]
    pub const fn is_available(self) -> bool {
        matches!(self, Self::Supported | Self::Adapted { .. })
    }

    #[must_use]
    pub const fn is_unsupported(self) -> bool {
        matches!(self, Self::Unsupported { .. })
    }
}

#[must_use]
pub const fn support_for(capability: PluginCapability, platform: Platform) -> CapabilitySupport {
    match platform {
        Platform::Desktop => CapabilitySupport::Supported,
        Platform::Ios | Platform::Android => match capability {
            PluginCapability::Storage
            | PluginCapability::Theme
            | PluginCapability::Tabs
            | PluginCapability::Browser
            | PluginCapability::State
            | PluginCapability::Net
            | PluginCapability::Secrets
            | PluginCapability::Clipboard
            | PluginCapability::PrivateWindows => CapabilitySupport::Supported,
            PluginCapability::Chrome => CapabilitySupport::Adapted {
                note: "Mobile chrome slots map to bottom bar, sheet, and action surfaces",
            },
            PluginCapability::Webview => CapabilitySupport::Adapted {
                note: "Mobile webview origins run inside platform WebView containers",
            },
            PluginCapability::Scripts => CapabilitySupport::Adapted {
                note: "Mobile page scripts inject through platform WebView user-script hooks",
            },
            PluginCapability::Shortcuts => CapabilitySupport::Unsupported {
                reason: "Mobile platforms do not expose desktop global keyboard chord maps",
            },
            PluginCapability::UiOverrides => CapabilitySupport::Unsupported {
                reason: "Desktop chrome wrap and replace overrides are unavailable on mobile",
            },
            PluginCapability::WindowRoot => CapabilitySupport::Unsupported {
                reason: "Mobile apps run in a single primary viewport without desktop window roots",
            },
            PluginCapability::TabViewport => CapabilitySupport::Unsupported {
                reason: "Mobile webviews do not expose embedded live tab viewports",
            },
            PluginCapability::Process => CapabilitySupport::Unsupported {
                reason: "Mobile sandboxes prohibit spawning arbitrary subprocesses",
            },
            PluginCapability::Fs => CapabilitySupport::Unsupported {
                reason: "Mobile sandboxes restrict arbitrary host filesystem access",
            },
            PluginCapability::ArdiaData => CapabilitySupport::Unsupported {
                reason: "Desktop Ardia data directory layout is desktop-only",
            },
            PluginCapability::Engine => CapabilitySupport::Unsupported {
                reason: "Desktop engine services are unavailable on mobile",
            },
            PluginCapability::Cdp => CapabilitySupport::Unsupported {
                reason: "Chrome DevTools Protocol attachment is desktop-only",
            },
            PluginCapability::Worker => CapabilitySupport::Unsupported {
                reason: "Dedicated QuickJS plugin worker threads are desktop-only",
            },
            PluginCapability::Extensions => CapabilitySupport::Unsupported {
                reason: "Mobile webviews do not host Chromium MV3 extensions",
            },
            PluginCapability::Programs => CapabilitySupport::Unsupported {
                reason: "Local control-socket program orchestration is desktop-only",
            },
            PluginCapability::FullAccess => CapabilitySupport::Unsupported {
                reason: "Unrestricted desktop host access is unavailable on mobile",
            },
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityReport {
    pub platform: Platform,
    pub api_version_supported: bool,
    pub supported: Vec<PluginCapability>,
    pub adapted: Vec<(PluginCapability, &'static str)>,
    pub unsupported: Vec<(PluginCapability, &'static str)>,
}

impl CompatibilityReport {
    #[must_use]
    pub fn is_compatible(&self) -> bool {
        self.api_version_supported && self.unsupported.is_empty()
    }
}

#[must_use]
pub fn effective_grants_for_platform(
    granted: PluginCapabilitySet,
    platform: Platform,
) -> PluginCapabilitySet {
    let available_grants: PluginCapabilitySet = granted
        .iter()
        .filter(|&capability| support_for(capability, platform).is_available())
        .collect();
    available_grants
        .expand_implied()
        .iter()
        .filter(|&capability| support_for(capability, platform).is_available())
        .collect()
}

#[must_use]
pub fn check_manifest_for_platform(
    manifest: &ManifestCapabilities,
    platform: Platform,
) -> CompatibilityReport {
    let api_version_supported = manifest.api_version == CONTRACT_API_VERSION;
    let mut supported = Vec::new();
    let mut adapted = Vec::new();
    let mut unsupported = Vec::new();

    let requested = manifest
        .declared
        .union(PluginCapabilitySet::always_available());
    for capability in requested.iter() {
        match support_for(capability, platform) {
            CapabilitySupport::Supported => supported.push(capability),
            CapabilitySupport::Adapted { note } => adapted.push((capability, note)),
            CapabilitySupport::Unsupported { reason } => unsupported.push((capability, reason)),
        }
    }

    CompatibilityReport {
        platform,
        api_version_supported,
        supported,
        adapted,
        unsupported,
    }
}
