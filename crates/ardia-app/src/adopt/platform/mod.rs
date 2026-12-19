#[cfg_attr(target_os = "macos", path = "macos.rs")]
mod desktop;

#[cfg(unix)]
#[path = "unix.rs"]
mod system;
#[cfg(not(unix))]
#[path = "non_unix.rs"]
mod system;

pub(super) use desktop::*;
pub(crate) use system::create_new;
pub(super) use system::{engine_lock_holder, open_read, this_host};

pub const QUIT_BUTTON: &str = if ardia_platform::OsKind::current().is_windows() {
    "Exit"
} else {
    "Quit"
};
