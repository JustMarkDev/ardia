use std::path::Path;

use super::Platform;

pub(super) const CURRENT: Platform = Platform::Mac;

pub(super) unsafe fn open_library(path: &Path) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::unix::{Library, RTLD_LAZY, RTLD_LOCAL};
    const RTLD_FIRST: std::ffi::c_int = 0x100;
    unsafe { Library::open(Some(path), RTLD_LAZY | RTLD_LOCAL | RTLD_FIRST) }.map(Into::into)
}
