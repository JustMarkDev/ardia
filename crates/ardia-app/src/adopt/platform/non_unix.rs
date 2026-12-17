use std::path::Path;

pub(in crate::adopt) fn open_read(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

pub(crate) fn create_new(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

pub(in crate::adopt) fn engine_lock_holder(_: &Path) -> Option<u32> {
    None
}

pub(in crate::adopt) fn this_host() -> Option<String> {
    None
}
