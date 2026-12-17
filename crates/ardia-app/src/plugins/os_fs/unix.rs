#[cfg(test)]
impl std::os::fd::AsFd for super::FileLock {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}

pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub(super) mod pointer {
    use std::path::Path;

    pub fn read(folder: &Path, name: &str) -> Option<String> {
        let path = folder.join(name);
        if !std::fs::symlink_metadata(&path)
            .ok()?
            .file_type()
            .is_symlink()
        {
            return None;
        }
        std::fs::read_link(path)
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    }

    pub fn swap(folder: &Path, name: &str, target: &str) -> bool {
        let path = folder.join(name);
        if std::fs::symlink_metadata(&path).is_ok_and(|meta| !meta.file_type().is_symlink()) {
            return false;
        }
        let temporary = folder.join(format!(".{name}.{}", super::super::unique_tag()));
        if std::os::unix::fs::symlink(target, &temporary).is_err() {
            return false;
        }
        if std::fs::rename(&temporary, &path).is_err() {
            let _ = std::fs::remove_file(&temporary);
            return false;
        }
        true
    }

    pub fn remove(folder: &Path, name: &str) -> bool {
        read(folder, name).is_some() && std::fs::remove_file(folder.join(name)).is_ok()
    }
}
