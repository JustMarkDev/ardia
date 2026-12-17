use crate::{HostCapabilities, OsKind, PlatformCapabilitiesProvider};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FakePlatformCapabilities {
    os: OsKind,
    capabilities: HostCapabilities,
}

impl FakePlatformCapabilities {
    pub const fn for_os(os: OsKind) -> Self {
        Self {
            os,
            capabilities: HostCapabilities::for_os(os),
        }
    }

    pub const fn new(os: OsKind, capabilities: HostCapabilities) -> Self {
        Self { os, capabilities }
    }

    pub fn with_capabilities(mut self, capabilities: HostCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    pub fn set_capabilities(&mut self, capabilities: HostCapabilities) {
        self.capabilities = capabilities;
    }

    pub fn set_os(&mut self, os: OsKind) {
        self.os = os;
    }
}

impl Default for FakePlatformCapabilities {
    fn default() -> Self {
        Self::for_os(OsKind::current())
    }
}

impl PlatformCapabilitiesProvider for FakePlatformCapabilities {
    fn os(&self) -> OsKind {
        self.os
    }

    fn capabilities(&self) -> HostCapabilities {
        self.capabilities
    }
}
