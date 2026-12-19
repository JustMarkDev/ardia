pub(crate) mod process {
    pub use super::{live_since as process_live_since, start_token as process_start_token};
}

pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub(crate) mod pointer {
    use std::path::Path;

    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let _ = (folder, name);
        None
    }

    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        let _ = (folder, name, target);
        false
    }

    pub fn remove(folder: &Path, name: &str) -> bool {
        let _ = (folder, name);
        false
    }
}

pub fn live_since(pid: u32, written_secs: u64) -> bool {
    let _ = (pid, written_secs);
    false
}

pub fn start_token(pid: u32) -> Option<String> {
    let _ = pid;
    None
}
