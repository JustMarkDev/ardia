pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub(super) mod pointer {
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
