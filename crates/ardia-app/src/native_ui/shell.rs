use std::path::Path;

use super::Trashed;

#[cfg(target_os = "macos")]
#[path = "shell/macos.rs"]
mod os;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "shell/unix.rs"]
mod os;
#[cfg(windows)]
#[path = "shell/windows.rs"]
mod os;

#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub(crate) mod freedesktop;
#[cfg(not(target_os = "macos"))]
mod helpers;
#[cfg(any(test, not(target_os = "macos")))]
mod links;
#[cfg(windows)]
pub(crate) mod recycle;
#[cfg(not(target_os = "macos"))]
pub use links::open_link;

pub fn move_to_trash(path: &str) -> Trashed {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Trashed::NotMoved;
    }
    os::move_to_trash(path)
}

pub type Opening = futures::future::BoxFuture<'static, bool>;

pub fn open_file_path(path: &str) -> Opening {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Box::pin(std::future::ready(false));
    }
    os::open_file(path)
}

pub fn reveal_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() && os::reveal(path)
}

#[cfg(test)]
mod tests;
