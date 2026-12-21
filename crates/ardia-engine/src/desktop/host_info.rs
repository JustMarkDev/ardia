use std::sync::atomic::{AtomicU8, Ordering};

use super::{DesktopEngine, DesktopTransport, EngineError, EngineResult, Value, json};

const EXTENSION_WINDOWS_CAPABILITY: &str = "ArdiaShell.extensionWindows";
const UNKNOWN: u8 = 0;
const SUPPORTED: u8 = 1;
const UNSUPPORTED: u8 = 2;

pub(super) struct CapabilityCache(AtomicU8);

impl CapabilityCache {
    pub(super) const fn new() -> Self {
        Self(AtomicU8::new(UNKNOWN))
    }

    pub(super) fn get(&self) -> Option<bool> {
        match self.0.load(Ordering::Acquire) {
            SUPPORTED => Some(true),
            UNSUPPORTED => Some(false),
            _ => None,
        }
    }

    pub(super) fn set(&self, value: Option<bool>) {
        let encoded = match value {
            Some(true) => SUPPORTED,
            Some(false) => UNSUPPORTED,
            None => UNKNOWN,
        };
        self.0.store(encoded, Ordering::Release);
    }
}

impl<T: DesktopTransport> DesktopEngine<T> {
    pub(super) fn host_info(&self) -> EngineResult<Value> {
        let info = self.sync("host.info", json!({}), 0)?;
        self.tab_containers
            .set(info.get("tabContainers").and_then(Value::as_bool));
        self.extension_windows
            .set(Some(lists_capability(&info, EXTENSION_WINDOWS_CAPABILITY)));
        Ok(info)
    }

    pub(super) fn host_presents_extension_windows(&self) -> bool {
        if let Some(known) = self.extension_windows.get() {
            return known;
        }
        if !self.transport.has_host_calls() || self.on_owner().is_err() {
            return false;
        }
        self.host_info().is_ok() && self.extension_windows.get() == Some(true)
    }

    pub(super) fn require_tab_containers(&self, container: Option<&str>) -> EngineResult<()> {
        let Some(container) = container else {
            return Ok(());
        };
        if !crate::types::valid_container_id(container) {
            return Err(EngineError::bad_argument("that is not a container id"));
        }
        self.on_owner()?;
        if self.tab_containers.get().is_none() {
            self.host_info()?;
        }
        if self.tab_containers.get() == Some(true) {
            Ok(())
        } else {
            self.shared.note_unsupported_op();
            Err(EngineError::Unsupported(
                "tab containers with this engine host",
            ))
        }
    }
}

fn lists_capability(info: &Value, capability: &str) -> bool {
    info.get("capabilities")
        .and_then(Value::as_array)
        .is_some_and(|listed| listed.iter().any(|item| item.as_str() == Some(capability)))
}
