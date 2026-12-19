#[cfg_attr(target_os = "linux", path = "linux.rs")]
#[cfg_attr(windows, path = "windows.rs")]
pub(crate) mod host;

#[cfg_attr(windows, path = "../launch/windows.rs")]
#[cfg_attr(not(windows), path = "../launch/platform.rs")]
pub(crate) mod launch;
#[cfg_attr(windows, path = "../loader/windows.rs")]
#[cfg_attr(unix, path = "../loader/linux.rs")]
#[cfg_attr(not(any(unix, windows)), path = "../loader/stub.rs")]
pub(crate) mod loader;
#[cfg(test)]
#[path = "../types/retained.rs"]
mod retained;
#[cfg_attr(test, path = "../abi/direct.rs")]
#[cfg_attr(not(test), path = "../abi/platform.rs")]
pub(crate) mod services;

pub(crate) use host::XDG_ACTIVATION;
