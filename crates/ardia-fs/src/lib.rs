#[cfg(unix)]
pub mod atomic;
#[cfg(unix)]
pub mod beneath;
#[cfg(windows)]
pub mod beneath_windows;
#[cfg(windows)]
pub use beneath_windows as beneath;
#[cfg(not(any(unix, windows)))]
#[path = "beneath_unsupported.rs"]
pub mod beneath;
pub mod durable;
pub mod file_coordination;
pub mod fs_modes;
pub mod opened_file;
#[cfg_attr(target_os = "macos", path = "platform/macos.rs")]
mod platform;
#[cfg(unix)]
pub mod posix;
#[cfg(any(test, feature = "test-hooks"))]
pub mod sparse_files;
#[cfg(windows)]
pub mod windows_cloud;
#[cfg(windows)]
pub mod windows_identity;

#[cfg(windows)]
pub use windows_cloud::{hydrate_cloud_placeholder, is_cloud_placeholder};

pub fn is_cloud_placeholder_attributes(attrs: u32) -> bool {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    attrs != u32::MAX
        && attrs & DIRECTORY == 0
        && attrs & REPARSE_POINT != 0
        && attrs & (OFFLINE | RECALL_ON_DATA_ACCESS | RECALL_ON_OPEN) != 0
}

#[cfg(test)]
mod tests {
    use super::is_cloud_placeholder_attributes;

    #[test]
    fn only_offline_or_recalled_files_are_placeholders() {
        for flag in [0x1000, 0x0040_0000, 0x0004_0000] {
            assert!(is_cloud_placeholder_attributes(flag | 0x400));
            assert!(!is_cloud_placeholder_attributes(flag));
            assert!(!is_cloud_placeholder_attributes(flag | 0x400 | 0x10));
        }
        for attrs in [0, 0x80, 0x400, u32::MAX] {
            assert!(!is_cloud_placeholder_attributes(attrs));
        }
    }
}
