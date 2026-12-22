use std::path::Path;
use std::time::Duration;

use super::Trashed;

use crate::platform::native_shell as platform;

pub fn move_to_trash(path: &str) -> Trashed {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Trashed::NotMoved;
    }
    platform::move_to_trash(path)
}

pub const FILE_MANAGER_TIMEOUT: Duration = Duration::from_secs(5);
pub const PORTAL_TIMEOUT: Duration = Duration::from_secs(2);
pub const BUS_TIMEOUT: Duration = FILE_MANAGER_TIMEOUT
    .saturating_add(PORTAL_TIMEOUT)
    .saturating_add(Duration::from_secs(1));
pub const GIO_TIMEOUT: Duration = Duration::from_secs(2);
pub const REVEAL_TIMEOUT: Duration = BUS_TIMEOUT
    .saturating_add(GIO_TIMEOUT)
    .saturating_add(Duration::from_secs(4));

pub type Opening = futures::future::BoxFuture<'static, bool>;

pub fn open_file_path(path: &str) -> Opening {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Box::pin(std::future::ready(false));
    }
    platform::open_file(path)
}

pub fn reveal_path(path: &str) {
    drop(reveal_path_result(path));
}

pub fn reveal_path_result(path: &str) -> Opening {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Box::pin(std::future::ready(false));
    }
    platform::reveal(path)
}

#[cfg(test)]
#[path = "shell/tests.rs"]
mod tests;
