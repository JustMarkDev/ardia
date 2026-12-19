#[cfg(unix)]
#[path = "../atomic/platform/mod.rs"]
pub(crate) mod atomic;
#[cfg(unix)]
#[cfg_attr(target_os = "linux", path = "linux.rs")]
mod backend;
#[cfg(unix)]
pub(crate) use backend::{beneath, posix, rename};
#[path = "../file_coordination/platform.rs"]
pub(crate) mod file_coordination;
