#[cfg(test)]
impl std::os::fd::AsFd for super::FileLock {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}

pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub(crate) mod pointer {
    use std::ffi::CString;
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::super::platform::{discard_staged, publish_staged};
    use super::super::{Published, Swapped, unique_tag};
    use ardia_fs::atomic;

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
        atomic::open_dir_no_follow(folder).is_ok_and(|dir| {
            replace_at(&dir, name, target.as_bytes(), None, || {}) == Swapped::Done
        })
    }

    pub fn replace_at(
        dir: &impl AsFd,
        name: &str,
        target: &[u8],
        expected: Option<&[u8]>,
        before_publish: impl FnOnce(),
    ) -> Swapped {
        if name.contains('/') {
            return Swapped::Failed;
        }
        let previous;
        let expected = match expected {
            Some(bytes) => Some(bytes),
            None => match atomic::read_link_at(dir, name) {
                Ok(link) => {
                    previous = link;
                    Some(previous.as_os_str().as_bytes())
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Swapped::Failed,
            },
        };
        let staged = format!(".{name}.{}", unique_tag());
        let (Ok(temp), Ok(target)) = (CString::new(staged.as_str()), CString::new(target)) else {
            return Swapped::Failed;
        };
        let fd = dir.as_fd().as_raw_fd();
        if unsafe { libc::symlinkat(target.as_ptr(), fd, temp.as_ptr()) } != 0 {
            return Swapped::Failed;
        }
        let identity = |path: &str| {
            atomic::fstat_at(dir, path)
                .ok()
                .filter(atomic::is_symlink)
                .map(|stat| (stat.st_dev, stat.st_ino))
        };
        let ours = identity(&staged);
        before_publish();
        let outcome = if let Some(expected) = expected {
            let matches = |path: &str, bytes: &[u8]| {
                atomic::read_link_at(dir, path)
                    .is_ok_and(|link| link.as_os_str().as_bytes() == bytes)
            };
            if !matches(name, expected) {
                Swapped::Changed
            } else {
                match publish_staged(fd, &temp, name) {
                    Published::Failed => Swapped::Failed,
                    Published::Replaced => return Swapped::Done,
                    Published::Exchanged if matches(&staged, expected) => Swapped::Done,
                    Published::Exchanged
                        if ours.is_some()
                            && identity(name) == ours
                            && publish_staged(fd, &temp, name) == Published::Exchanged
                            && identity(&staged) == ours =>
                    {
                        Swapped::Changed
                    }
                    Published::Exchanged => {
                        log::warn!(
                            "a launcher that changed during publication was kept as {staged}"
                        );
                        return Swapped::Changed;
                    }
                }
            }
        } else {
            if atomic::rename_excl_at(dir, &staged, dir, name).is_ok() {
                return Swapped::Done;
            }
            Swapped::Failed
        };
        discard_staged(dir.as_fd(), &staged);
        outcome
    }

    pub fn remove(folder: &Path, name: &str) -> bool {
        read(folder, name).is_some() && std::fs::remove_file(folder.join(name)).is_ok()
    }
}
