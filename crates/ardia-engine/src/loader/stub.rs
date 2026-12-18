use std::path::Path;

use super::Platform;

pub(super) const CURRENT: Platform = Platform::Linux;

pub(super) unsafe fn open_library(_: &Path) -> Result<libloading::Library, &'static str> {
    Err("dynamic loading is unsupported on this platform")
}
