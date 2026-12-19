use std::path::{Path, PathBuf};

use super::mac_data_folder;
pub(super) use super::unix::home;

pub(super) const KEEP_LINUX_WEBUI_PROFILE: bool = false;

pub fn prewarm_env_at_launch() -> crate::update_prewarm::PrewarmEnv {
    prewarm_env(&|name| std::env::var(name).ok(), std::env::vars_os())
}

pub fn prewarm_env(
    env: &dyn Fn(&str) -> Option<String>,
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> crate::update_prewarm::PrewarmEnv {
    crate::update_prewarm::PrewarmEnv {
        disabled: env(crate::update_prewarm::DISABLE_ENV).is_some_and(|value| value == "1"),
        caches: env("HOME")
            .filter(|home| !home.is_empty())
            .map(|home| PathBuf::from(home).join("Library").join("Caches")),
        child_env: crate::update_prewarm::sanitized_env(vars),
    }
}

pub fn main_bundle_id() -> Option<String> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    let bundle: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let id: Option<Retained<NSString>> = unsafe { msg_send![&*bundle?, bundleIdentifier] };
    id.map(|id| id.to_string())
}

pub(super) fn default_data_dir(home: &Path, _env: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    home.join("Library/Application Support")
        .join(mac_data_folder(main_bundle_id().as_deref()))
}

pub fn same_folder(a: &Path, b: &Path) -> bool {
    super::unix::same_folder(a, b, |first, second| {
        first.to_string_lossy().to_lowercase() == second.to_string_lossy().to_lowercase()
    })
}

pub(super) fn native_share_picker() -> bool {
    ardia_engine::launch::native_share_picker_on(crate::telemetry::os_version().as_deref())
}

#[test]
fn prewarm_env_is_read_once_from_the_launch_environment() {
    let captured = prewarm_env(
        &|name| match name {
            "HOME" => Some("/Users/x".to_owned()),
            crate::update_prewarm::DISABLE_ENV => Some("1".to_owned()),
            _ => None,
        },
        [
            ("PATH".into(), "/usr/bin".into()),
            ("DYLD_INSERT_LIBRARIES".into(), "/tmp/x.dylib".into()),
        ],
    );
    assert!(captured.disabled);
    assert_eq!(
        captured.caches.as_deref(),
        Some(Path::new("/Users/x/Library/Caches"))
    );
    assert!(captured.child_env.iter().any(|(key, _)| key == "PATH"));
    assert!(
        captured
            .child_env
            .iter()
            .all(|(key, _)| !key.to_string_lossy().starts_with("DYLD_"))
    );
    let enabled = prewarm_env(&|_| None, std::iter::empty());
    assert!(!enabled.disabled);
    assert_eq!(enabled.caches, None);
}
