use std::fs::OpenOptions;
use std::path::Path;

#[cfg(target_vendor = "apple")]
mod macos;
#[cfg(target_vendor = "apple")]
pub use macos::lower_current_thread;

#[cfg(all(unix, not(target_vendor = "apple")))]
mod linux;
#[cfg(all(unix, not(target_vendor = "apple")))]
pub use linux::lower_current_thread;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::lower_current_thread;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Utility,
    Unchanged,
}

#[cfg(unix)]
pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::File::open(dir).and_then(|file| file.sync_all())
}

#[cfg(not(unix))]
pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::metadata(dir).map(|_| ())
}

pub fn sync_file(path: &Path) -> std::io::Result<()> {
    OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|file| file.sync_all())
}
