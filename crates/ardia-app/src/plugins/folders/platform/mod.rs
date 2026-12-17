#[cfg(unix)]
#[path = "unix.rs"]
mod native;
#[cfg(windows)]
#[path = "windows.rs"]
mod native;
#[cfg(not(any(unix, windows)))]
#[path = "other.rs"]
mod native;

pub use native::*;
