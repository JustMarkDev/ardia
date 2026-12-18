use std::path::Path;

use super::Trashed;

#[cfg_attr(target_os = "macos", path = "shell/macos.rs")]
mod platform;

#[cfg(not(target_os = "macos"))]
pub use platform::open_link;

pub fn move_to_trash(path: &str) -> Trashed {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Trashed::NotMoved;
    }
    platform::move_to_trash(path)
}

pub type Opening = futures::future::BoxFuture<'static, bool>;

pub fn open_file_path(path: &str) -> Opening {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Box::pin(std::future::ready(false));
    }
    platform::open_file(path)
}

pub fn reveal_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute() && platform::reveal(path)
}

#[cfg(test)]
mod tests;
