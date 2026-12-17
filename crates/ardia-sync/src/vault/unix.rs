#[cfg(test)]
use super::{BEFORE_PLACE, FAIL_WRITES, IN_PLACE_STEP, RENAME_UNSUPPORTED};
use super::{ICLOUD_SUFFIX, NewFolderError, Vault, is_dir, missing};
use ardia_fs::{atomic, beneath::Folder, file_coordination, posix};
use ardia_state::sync_engine::{TransportError, sync_core::vault};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    device: i64,
    inode: u64,
}

impl Identity {
    fn of(path: &Path) -> Option<Identity> {
        use std::os::unix::fs::MetadataExt;
        let found = std::fs::symlink_metadata(path).ok()?;
        found.is_dir().then(|| Identity {
            device: found.dev() as i64,
            inode: found.ino(),
        })
    }

    fn directory(info: libc::stat) -> Option<Self> {
        atomic::is_dir(&info).then_some(Self {
            device: info.st_dev as i64,
            inode: info.st_ino,
        })
    }
}

fn is_empty(folder: &OwnedFd) -> bool {
    let copy = posix::listing_copy(folder.as_raw_fd());
    if copy < 0 {
        return false;
    }
    let listing = unsafe { libc::fdopendir(copy) };
    if listing.is_null() {
        unsafe { libc::close(copy) };
        return false;
    }
    let mut empty = true;
    loop {
        posix::clear_errno();
        let entry = unsafe { libc::readdir(listing) };
        if entry.is_null() {
            if std::io::Error::last_os_error().raw_os_error() != Some(0) {
                empty = false;
            }
            break;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            empty = false;
            break;
        }
    }
    unsafe { libc::closedir(listing) };
    empty
}

fn replacement_folder(_parent: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Some(found) = super::macos::replacement_folder(_parent.to_str()?) {
        return Some(found);
    }
    let staging = std::env::temp_dir().join(format!(".ardia-sync-new-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&staging).ok()?;
    Some(staging)
}

impl Vault {
    pub(super) fn open_chain(&self) -> std::io::Result<Folder> {
        Folder::open_chosen(&self.folder)?.folder_at(self.keys.chain_tag())
    }

    pub fn local_chain_state(&self) -> std::io::Result<bool> {
        if !is_dir(&self.folder) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        Ok(is_dir(&self.chain_path()))
    }

    pub(super) fn create_local_chain(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(self.chain_path())
    }

    pub fn create_chain_in_new_folder(&self) -> Result<(), NewFolderError> {
        let parent = self
            .folder
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let name = self
            .folder
            .file_name()
            .ok_or_else(|| NewFolderError::Failed("the sync folder has no name".to_owned()))?;
        std::fs::create_dir_all(&parent).map_err(|e| NewFolderError::Failed(e.to_string()))?;
        #[cfg(test)]
        if RENAME_UNSUPPORTED.with(std::cell::Cell::get) {
            return self.create_chain_in_place();
        }
        let Some(staging) = replacement_folder(&parent) else {
            return self.create_chain_in_place();
        };
        let staged = staging.join(name);
        let made = std::fs::create_dir(&staged)
            .and_then(|_| std::fs::create_dir(staged.join(self.keys.chain_tag())));
        if made.is_ok() {
            let moved =
                atomic::rename_excl_raw(libc::AT_FDCWD, &staged, libc::AT_FDCWD, &self.folder);
            let _ = std::fs::remove_dir_all(&staging);
            match moved {
                Ok(()) => return Ok(()),
                Err(problem) => match problem.raw_os_error() {
                    Some(libc::EEXIST) => return Err(NewFolderError::Exists),
                    Some(libc::ENOTSUP | libc::EINVAL | libc::EXDEV) => {}
                    _ => return Err(NewFolderError::Failed(problem.to_string())),
                },
            }
        } else {
            let _ = std::fs::remove_dir_all(&staging);
        }
        self.create_chain_in_place()
    }

    fn create_chain_in_place(&self) -> Result<(), NewFolderError> {
        match std::fs::create_dir(&self.folder) {
            Ok(()) => {}
            Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(NewFolderError::Exists);
            }
            Err(problem) => return Err(NewFolderError::Failed(problem.to_string())),
        }
        #[cfg(test)]
        IN_PLACE_STEP.with(|hook| hook.borrow().as_ref().map_or(Ok(()), |hook| hook("made")))?;
        let opened =
            atomic::open_dir_no_follow(&self.folder).map_err(|_| NewFolderError::Exists)?;
        let made = atomic::fstat(&opened)
            .ok()
            .and_then(Identity::directory)
            .ok_or(NewFolderError::Exists)?;
        if Identity::of(&self.folder) != Some(made) || !is_empty(&opened) {
            return Err(NewFolderError::Exists);
        }
        #[cfg(test)]
        IN_PLACE_STEP.with(|hook| hook.borrow().as_ref().map_or(Ok(()), |hook| hook("opened")))?;
        let tag = self.keys.chain_tag();
        if let Err(problem) = atomic::mkdir_at(&opened, tag, 0o777) {
            if problem.kind() == std::io::ErrorKind::AlreadyExists {
                return Err(NewFolderError::Exists);
            }
            if Identity::of(&self.folder) == Some(made) && is_empty(&opened) {
                let _ = std::fs::remove_dir(&self.folder);
            }
            return Err(NewFolderError::Failed(problem.to_string()));
        }
        let chain = atomic::fstat_at(&opened, tag)
            .ok()
            .and_then(Identity::directory)
            .ok_or(NewFolderError::Exists)?;
        if Identity::of(&self.folder) != Some(made)
            || Identity::of(&self.chain_path()) != Some(chain)
        {
            return Err(NewFolderError::Exists);
        }
        Ok(())
    }

    pub(super) fn delete_local_chain(&self) -> std::io::Result<()> {
        if !self.chain_exists() {
            return Ok(());
        }
        let chain = self.chain_path();
        file_coordination::write(&chain, file_coordination::Writing::Deleting, || {
            std::fs::remove_dir_all(&chain)
        })
        .map_err(|problem| std::io::Error::other(problem.to_string()))?
    }

    pub(super) fn write_local(
        &self,
        scope_tag: &str,
        id: &str,
        sealed: &[u8],
    ) -> Result<(), TransportError> {
        let directory = self.chain_path().join(scope_tag);
        if !self.chain_exists() {
            return Err(TransportError::ChainMissing);
        }
        match std::fs::create_dir(&directory) {
            Ok(()) => {}
            Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) if !self.chain_exists() => return Err(TransportError::ChainMissing),
            Err(problem) => return Err(TransportError::Failed(problem.to_string())),
        }
        let destination = directory.join(vault::file_name(id));
        let place = |root: &Path| -> std::io::Result<()> {
            #[cfg(test)]
            if FAIL_WRITES.with(std::cell::Cell::get) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "vault write refused",
                ));
            }
            #[cfg(test)]
            BEFORE_PLACE.with(|hook| {
                if let Some(hook) = hook.borrow().as_ref() {
                    hook(root);
                }
            });
            let staging = root.join(format!(".ardia-sync-staging-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&staging)?;
            let temporary = staging.join(id);
            let placed = std::fs::write(&temporary, sealed)
                .and_then(|_| std::fs::File::open(&temporary).and_then(|f| f.sync_all()))
                .and_then(|_| {
                    file_coordination::write(
                        &destination,
                        file_coordination::Writing::Replacing,
                        || std::fs::rename(&temporary, &destination),
                    )
                    .map_err(|problem| std::io::Error::other(problem.to_string()))?
                });
            let _ = std::fs::remove_dir_all(&staging);
            placed
        };
        let placed = place(&std::env::temp_dir()).or_else(|_| place(&self.folder));
        match placed {
            Ok(()) => Ok(()),
            Err(_) if !self.chain_exists() => Err(TransportError::ChainMissing),
            Err(problem) => Err(TransportError::Failed(problem.to_string())),
        }
    }

    pub(super) fn remove_local_files(
        &self,
        scope_tag: &str,
        ids: &[String],
    ) -> Result<(), TransportError> {
        let directory = self.chain_path().join(scope_tag);
        let mut first: Option<String> = None;
        for id in ids {
            let path = directory.join(vault::file_name(id));
            let removed =
                file_coordination::write(&path, file_coordination::Writing::Deleting, || {
                    std::fs::remove_file(&path)
                });
            match removed {
                Ok(Err(problem)) if !missing(&problem) => {
                    first.get_or_insert(problem.to_string());
                }
                Err(file_coordination::CoordinationError::Failed(problem)) if path.exists() => {
                    first.get_or_insert(problem);
                }
                Err(file_coordination::CoordinationError::TimedOut) => {
                    first.get_or_insert("the sync folder didn’t answer in time".to_owned());
                }
                _ => {}
            }
            let _ = std::fs::remove_file(
                directory.join(format!(".{id}.{}{ICLOUD_SUFFIX}", vault::FILE_EXTENSION)),
            );
        }
        first.map_or(Ok(()), |problem| Err(TransportError::Failed(problem)))
    }
}
