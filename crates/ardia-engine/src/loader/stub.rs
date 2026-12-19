use std::path::Path;

use crate::loader::Platform;

pub(crate) const CURRENT: Platform = Platform::Linux;

pub(crate) unsafe fn open_library(_: &Path) -> Result<libloading::Library, &'static str> {
    Err("dynamic loading is unsupported on this platform")
}
