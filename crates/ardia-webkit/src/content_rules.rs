pub use ardia_content_rules::*;

#[cfg(target_os = "macos")]
pub mod extras;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod scripts;

use std::path::{Path, PathBuf};

use serde_json::Value;

#[cfg(target_os = "macos")]
pub use mac::{
    attach, configure, forget_strict_passes, loads_waiting, pass_strict, state, strict_blocks,
    user_filters_text, when_ready,
};

#[cfg(target_os = "macos")]
pub fn start(data_dir: Option<&Path>, resources: Option<PathBuf>) {
    mac::start(data_dir, resources);
}

#[cfg(target_os = "macos")]
pub fn settings_changed(info: Value) {
    mac::settings_changed(info);
}

#[cfg(target_os = "macos")]
pub fn is_filtering() -> bool {
    mac::is_filtering()
}

#[cfg(target_os = "macos")]
pub fn blocking_enabled() -> bool {
    mac::blocking_enabled()
}

#[cfg(target_os = "macos")]
pub fn host_trusted(host: &str) -> bool {
    mac::host_trusted(host)
}

#[cfg(not(target_os = "macos"))]
pub fn start(data_dir: Option<&Path>, resources: Option<PathBuf>) {
    let _ = (data_dir, resources);
}

#[cfg(not(target_os = "macos"))]
pub fn settings_changed(info: Value) {
    let _ = info;
}

#[cfg(not(target_os = "macos"))]
pub fn is_filtering() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn blocking_enabled() -> bool {
    true
}

#[cfg(not(target_os = "macos"))]
pub fn host_trusted(host: &str) -> bool {
    let _ = host;
    false
}

#[cfg(not(target_os = "macos"))]
pub fn user_filters_text(text: String) {
    let _ = text;
}

#[cfg(not(target_os = "macos"))]
pub fn state() -> Value {
    Value::Null
}

#[cfg(not(target_os = "macos"))]
pub fn loads_waiting() -> usize {
    0
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[cfg(target_os = "macos")]
    #[test]
    fn native_classes_match_their_protocols() {
        use objc2::ClassType as _;
        crate::native_audit::assert_conforms(
            super::scripts::Lookup::class(),
            &[c"WKScriptMessageHandlerWithReply"],
        );
    }
}
