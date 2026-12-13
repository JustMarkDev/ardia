use super::drive::{Credentials, Drive, MEDIA_LIMIT};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use ardia_fs::{beneath::Folder, file_coordination};
use ardia_state::sync_engine::sync_core::{SyncKeys, is_tag, vault};
use ardia_state::sync_engine::{Listing, Transport, TransportError};
use serde_json::{Map, Value};

#[cfg(unix)]
use ardia_fs::posix::clear_errno;

pub const ICLOUD_SUFFIX: &str = ".icloud";
pub const LEGACY_FOLDER_NAME: &str = "Netnyahoo Sync";
pub const FOLDER_NAME: &str = "Ardia Sync";
pub const MAX_SEALED_FILE_BYTES: usize = (1 << 30) + 4096;

pub fn icloud_drive(home: &Path) -> PathBuf {
    home.join("Library/Mobile Documents/com~apple~CloudDocs")
}

pub fn icloud_default_folder(home: &Path) -> Option<PathBuf> {
    if !cfg!(target_os = "macos") || home.as_os_str().is_empty() {
        return None;
    }
    let drive = icloud_drive(home);
    let folder = drive.join(FOLDER_NAME);
    let legacy = drive.join(LEGACY_FOLDER_NAME);
    if !folder.exists() && has_sync_data(&legacy) {
        return Some(legacy);
    }
    Some(folder)
}

pub fn has_sync_data(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| is_tag(&entry.file_name().to_string_lossy()))
    })
}

pub fn is_dir(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_dir())
}

fn now_ms() -> i64 {
    ardia_state::store::now_ms()
}

fn missing(problem: &std::io::Error) -> bool {
    problem.kind() == std::io::ErrorKind::NotFound
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainStatus {
    Ok,
    Missing,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewFolderError {
    Exists,
    Failed(String),
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
}

#[cfg(unix)]
impl Identity {
    fn of(path: &Path) -> Option<Identity> {
        use std::os::unix::fs::MetadataExt;
        let found = std::fs::symlink_metadata(path).ok()?;
        found.is_dir().then(|| Identity {
            device: found.dev(),
            inode: found.ino(),
        })
    }
}

#[cfg(unix)]
struct OpenFolder(libc::c_int);

#[cfg(unix)]
impl OpenFolder {
    fn open(path: &std::ffi::CStr) -> Option<OpenFolder> {
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
            )
        };
        (fd >= 0).then_some(OpenFolder(fd))
    }

    fn identity(&self) -> Option<Identity> {
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstat(self.0, &mut info) } == 0).then_some(Identity {
            device: info.st_dev as u64,
            inode: info.st_ino,
        })
    }

    fn identity_of(&self, name: &std::ffi::CStr) -> Option<Identity> {
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        let found =
            unsafe { libc::fstatat(self.0, name.as_ptr(), &mut info, libc::AT_SYMLINK_NOFOLLOW) }
                == 0;
        (found && (info.st_mode & libc::S_IFMT) == libc::S_IFDIR).then_some(Identity {
            device: info.st_dev as u64,
            inode: info.st_ino,
        })
    }

    fn is_empty(&self) -> bool {
        let copy = ardia_fs::posix::listing_copy(self.0);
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
            clear_errno();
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
}

#[cfg(unix)]
impl Drop for OpenFolder {
    fn drop(&mut self) {
        unsafe { libc::close(self.0) };
    }
}

#[cfg(unix)]
fn replacement_folder(parent: &Path) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::rc::Retained;
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        const ITEM_REPLACEMENT_DIRECTORY: usize = 99;
        const USER_DOMAIN_MASK: usize = 1;
        let text = parent.to_str()?;
        let found = objc2::rc::autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(text));
            let manager = NSFileManager::defaultManager();
            let mut problem: *mut objc2_foundation::NSError = std::ptr::null_mut();
            let found: Option<Retained<NSURL>> = unsafe {
                msg_send![&*manager, URLForDirectory: ITEM_REPLACEMENT_DIRECTORY, inDomain: USER_DOMAIN_MASK, appropriateForURL: &*url, create: true, error: &mut problem]
            };
            found
                .and_then(|url| url.path())
                .map(|path| PathBuf::from(path.to_string()))
        });
        if found.is_some() {
            return found;
        }
    }
    let _ = parent;
    let staging = std::env::temp_dir().join(format!(".ardia-sync-new-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&staging).ok()?;
    Some(staging)
}

#[cfg(unix)]
fn rename_exclusive(from: &Path, to: &Path) -> Result<(), i32> {
    use std::os::unix::ffi::OsStrExt;
    let (Ok(from), Ok(to)) = (
        std::ffi::CString::new(from.as_os_str().as_bytes()),
        std::ffi::CString::new(to.as_os_str().as_bytes()),
    ) else {
        return Err(libc::EINVAL);
    };
    #[cfg(target_os = "macos")]
    let moved = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let moved = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if moved == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::EIO))
    }
}

#[cfg(test)]
pub type BeforePlace = Box<dyn Fn(&Path)>;

#[cfg(test)]
pub type InPlaceStep = Box<dyn Fn(&str) -> Result<(), NewFolderError>>;

#[cfg(test)]
thread_local! {
    pub static IN_PLACE_STEP: std::cell::RefCell<Option<InPlaceStep>> =
        const { std::cell::RefCell::new(None) };
    pub static RENAME_UNSUPPORTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub static BEFORE_PLACE: std::cell::RefCell<Option<BeforePlace>> =
        const { std::cell::RefCell::new(None) };
    pub static FAIL_WRITES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(all(test, not(windows)))]
fn in_place_step(step: &str) -> Result<(), NewFolderError> {
    IN_PLACE_STEP.with(|hook| hook.borrow().as_ref().map_or(Ok(()), |hook| hook(step)))
}

pub trait Ubiquity: Send + Sync {
    fn downloading(&self, path: &Path) -> bool;
    fn start_download(&self, path: &Path);
}

pub struct PlainFolders;

impl Ubiquity for PlainFolders {
    fn downloading(&self, _path: &Path) -> bool {
        false
    }

    fn start_download(&self, _path: &Path) {}
}

enum DriveRead {
    Opened(String),
    Deferred,
    Damaged,
}

pub struct Vault {
    folder: PathBuf,
    keys: Arc<SyncKeys>,
    ubiquity: Arc<dyn Ubiquity>,
    sealed_limit: usize,
    drive: Option<Drive>,
}

impl Vault {
    pub fn new(folder: &Path, keys: Arc<SyncKeys>, ubiquity: Arc<dyn Ubiquity>) -> Self {
        Vault {
            folder: folder.to_path_buf(),
            keys,
            ubiquity,
            sealed_limit: MAX_SEALED_FILE_BYTES,
            drive: None,
        }
    }

    pub(super) fn google_drive(keys: Arc<SyncKeys>, credentials: Arc<Credentials>) -> Self {
        Self {
            folder: PathBuf::new(),
            keys,
            ubiquity: Arc::new(PlainFolders),
            sealed_limit: MEDIA_LIMIT,
            drive: Some(Drive::new(credentials)),
        }
    }

    pub(super) fn drive_chain_exists(&self) -> Option<Result<bool, super::drive::Problem>> {
        self.drive
            .as_ref()
            .map(|drive| drive.state(self.keys.chain_tag()))
    }

    #[cfg(test)]
    pub fn with_sealed_limit(mut self, limit: usize) -> Self {
        self.sealed_limit = limit;
        self
    }

    pub fn chain_path(&self) -> PathBuf {
        self.folder.join(self.keys.chain_tag())
    }

    fn scope_path(&self, scope: &str) -> PathBuf {
        self.chain_path().join(self.keys.scope_tag(scope))
    }

    pub fn chain_exists(&self) -> bool {
        if let Some(exists) = self.drive_chain_exists() {
            return exists.unwrap_or(false);
        }
        match self.local_chain_state() {
            Ok(exists) => exists,
            Err(problem) => !missing(&problem),
        }
    }

    pub fn local_chain_state(&self) -> std::io::Result<bool> {
        #[cfg(unix)]
        {
            if !is_dir(&self.folder) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            Ok(is_dir(&self.chain_path()))
        }
        #[cfg(windows)]
        {
            let root = Folder::open_read_only(&self.folder)?;
            match root.folder_at(self.keys.chain_tag()) {
                Ok(_) => Ok(true),
                Err(problem) if missing(&problem) => Ok(false),
                Err(problem) => Err(problem),
            }
        }
    }

    #[cfg(windows)]
    fn open_chain(&self) -> std::io::Result<Folder> {
        Folder::open_read_only(&self.folder)?.folder_at(self.keys.chain_tag())
    }

    pub fn create_chain(&self) -> std::io::Result<()> {
        if let Some(drive) = &self.drive {
            return drive
                .create_chain(self.keys.chain_tag())
                .map_err(Into::into);
        }
        #[cfg(unix)]
        return std::fs::create_dir_all(self.chain_path());
        #[cfg(windows)]
        return Folder::open_read_only(&self.folder)?.create_folder(self.keys.chain_tag());
    }

    pub fn status(&self) -> ChainStatus {
        if let Some(exists) = self.drive_chain_exists() {
            return match exists {
                Ok(true) => ChainStatus::Ok,
                Ok(false) => ChainStatus::Missing,
                Err(_) => ChainStatus::Unavailable,
            };
        }
        if !is_dir(&self.folder) {
            return ChainStatus::Unavailable;
        }
        match self.local_chain_state() {
            Ok(true) => ChainStatus::Ok,
            Ok(false) => ChainStatus::Missing,
            Err(_) => ChainStatus::Unavailable,
        }
    }

    #[cfg(unix)]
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
            let moved = rename_exclusive(&staged, &self.folder);
            let _ = std::fs::remove_dir_all(&staging);
            match moved {
                Ok(()) => return Ok(()),
                Err(code) if code == libc::EEXIST => return Err(NewFolderError::Exists),
                Err(code)
                    if code == libc::ENOTSUP || code == libc::EINVAL || code == libc::EXDEV => {}
                Err(code) => {
                    return Err(NewFolderError::Failed(
                        std::io::Error::from_raw_os_error(code).to_string(),
                    ));
                }
            }
        } else {
            let _ = std::fs::remove_dir_all(&staging);
        }
        self.create_chain_in_place()
    }

    #[cfg(windows)]
    pub fn create_chain_in_new_folder(&self) -> Result<(), NewFolderError> {
        use std::io::ErrorKind;
        let failed = |e: std::io::Error| NewFolderError::Failed(e.to_string());
        let Some((parent, name)) = self
            .folder
            .parent()
            .zip(self.folder.file_name().and_then(|n| n.to_str()))
        else {
            return Err(NewFolderError::Failed("the sync folder has no name".into()));
        };
        std::fs::create_dir_all(parent).map_err(failed)?;
        let parent = Folder::open_read_only(parent).map_err(failed)?;
        let staging = format!(".ardia-vault-{}", uuid::Uuid::new_v4().simple());
        let temp = parent.create_folder_new(&staging).map_err(failed)?;
        let id = temp.identity().map_err(failed)?;
        let tag = self.keys.chain_tag();
        let made = temp.create_folder_new(tag).map(drop);
        drop(temp);
        let placed = made.and_then(|()| parent.move_entry(&staging, &parent, name, false));
        if placed.is_err() {
            if let Ok(temp) = parent.folder_at(&staging)
                && temp.identity().ok() == Some(id)
            {
                let _ = temp.remove_folder(tag);
            }
            let _ = parent.remove_folder_if(&staging, |file| {
                ardia_fs::beneath::file_identity(file).ok() == Some(id)
            });
        }
        placed.map_err(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                NewFolderError::Exists
            } else {
                failed(e)
            }
        })
    }

    #[cfg(unix)]
    fn create_chain_in_place(&self) -> Result<(), NewFolderError> {
        use std::os::unix::ffi::OsStrExt;
        match std::fs::create_dir(&self.folder) {
            Ok(()) => {}
            Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => {
                return Err(NewFolderError::Exists);
            }
            Err(problem) => return Err(NewFolderError::Failed(problem.to_string())),
        }
        #[cfg(test)]
        in_place_step("made")?;
        let path = std::ffi::CString::new(self.folder.as_os_str().as_bytes())
            .map_err(|_| NewFolderError::Exists)?;
        let tag =
            std::ffi::CString::new(self.keys.chain_tag()).map_err(|_| NewFolderError::Exists)?;
        let opened = OpenFolder::open(&path).ok_or(NewFolderError::Exists)?;
        let made = opened.identity().ok_or(NewFolderError::Exists)?;
        if Identity::of(&self.folder) != Some(made) || !opened.is_empty() {
            return Err(NewFolderError::Exists);
        }
        #[cfg(test)]
        in_place_step("opened")?;
        if unsafe { libc::mkdirat(opened.0, tag.as_ptr(), 0o777) } != 0 {
            let code = std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO);
            if code == libc::EEXIST {
                return Err(NewFolderError::Exists);
            }
            if Identity::of(&self.folder) == Some(made) && opened.is_empty() {
                let _ = std::fs::remove_dir(&self.folder);
            }
            return Err(NewFolderError::Failed(
                std::io::Error::from_raw_os_error(code).to_string(),
            ));
        }
        let chain = opened.identity_of(&tag).ok_or(NewFolderError::Exists)?;
        if Identity::of(&self.folder) != Some(made)
            || Identity::of(&self.chain_path()) != Some(chain)
        {
            return Err(NewFolderError::Exists);
        }
        Ok(())
    }

    #[cfg(unix)]
    pub fn delete_chain(&self) -> std::io::Result<()> {
        if let Some(drive) = &self.drive {
            return drive
                .delete_chain(self.keys.chain_tag())
                .map_err(Into::into);
        }
        if !self.chain_exists() {
            return Ok(());
        }
        let chain = self.chain_path();
        file_coordination::write(&chain, file_coordination::Writing::Deleting, || {
            std::fs::remove_dir_all(&chain)
        })
        .map_err(|problem| std::io::Error::other(problem.to_string()))?
    }

    #[cfg(windows)]
    pub fn delete_chain(&self) -> std::io::Result<()> {
        use ardia_fs::beneath::{file_identity, is_staged_write};
        if let Some(drive) = &self.drive {
            return drive
                .delete_chain(self.keys.chain_tag())
                .map_err(Into::into);
        }
        let root = Folder::open_read_only(&self.folder)?;
        let tag = self.keys.chain_tag();
        let chain = match root.folder_at(tag) {
            Ok(chain) => chain,
            Err(error) if missing(&error) => return Ok(()),
            Err(error) => return Err(error),
        };
        let identity = chain.identity()?;
        for scope in chain.limited_names(20_001)? {
            if !is_tag(&scope) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let folder = chain.folder_at(&scope)?;
            let id = folder.identity()?;
            for name in folder.limited_names(20_001)? {
                let suffix = format!(".{}", vault::FILE_EXTENSION);
                if is_staged_write(&name) {
                    folder.delete_regular(&name)?;
                    continue;
                }
                if !name.strip_suffix(&suffix).is_some_and(is_tag) {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                folder.delete_regular(&name)?;
            }
            drop(folder);
            if !chain.remove_folder_if(&scope, |file| file_identity(file).ok() == Some(id))? {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        drop(chain);
        if !root.remove_folder_if(tag, |file| file_identity(file).ok() == Some(identity))? {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    #[cfg(unix)]
    pub fn write_with_id(
        &self,
        scope: &str,
        payload: &[u8],
        id: &str,
    ) -> Result<(), TransportError> {
        let failed = |problem: String| TransportError::Failed(problem);
        let scope_tag = self.keys.scope_tag(scope);
        let sealed = self
            .keys
            .seal(payload, &scope_tag, id)
            .map_err(|e| failed(e.code().to_owned()))?;
        if let Some(drive) = &self.drive {
            return self.write_to_drive(drive, &scope_tag, id, &sealed);
        }
        let directory = self.scope_path(scope);
        if !self.chain_exists() {
            return Err(TransportError::ChainMissing);
        }
        match std::fs::create_dir(&directory) {
            Ok(()) => {}
            Err(problem) if problem.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) if !self.chain_exists() => return Err(TransportError::ChainMissing),
            Err(problem) => return Err(failed(problem.to_string())),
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
            let placed = std::fs::write(&temporary, &sealed)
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
            Err(problem) => Err(failed(problem.to_string())),
        }
    }

    #[cfg(windows)]
    pub fn write_with_id(
        &self,
        scope: &str,
        payload: &[u8],
        id: &str,
    ) -> Result<(), TransportError> {
        if !is_tag(id) {
            return Err(TransportError::Failed("invalid vault record id".into()));
        }
        let tag = self.keys.scope_tag(scope);
        let sealed = self
            .keys
            .seal(payload, &tag, id)
            .map_err(|e| TransportError::Failed(e.code().into()))?;
        if let Some(drive) = &self.drive {
            return self.write_to_drive(drive, &tag, id, &sealed);
        }
        let chain = self.open_chain().map_err(|e| {
            if missing(&e) {
                TransportError::ChainMissing
            } else {
                TransportError::Failed(e.to_string())
            }
        })?;
        chain
            .create_folder(&tag)
            .and_then(|_| chain.folder_at(&tag))
            .and_then(|folder| folder.replace(&vault::file_name(id), &sealed))
            .map_err(|e| TransportError::Failed(e.to_string()))
    }

    pub fn read_scope(
        &self,
        scope: &str,
        known: &HashSet<String>,
    ) -> Result<Listing, TransportError> {
        if let Some(drive) = &self.drive {
            return self.read_drive(drive, scope, known);
        }
        let mut listing = Listing::default();
        let directory = self.scope_path(scope);
        let opened = self.open_scope(scope).and_then(|folder| {
            let names = folder.names()?;
            Ok((folder, names))
        });
        let (folder, mut names) = match opened {
            Ok(found) => found,
            Err(problem) if missing(&problem) => return self.chain_checked(listing),
            Err(_) if !self.chain_exists() => return Err(TransportError::ChainMissing),
            Err(problem) => return Err(TransportError::Unreadable(problem.to_string())),
        };
        names.sort();
        let suffix = format!(".{}", vault::FILE_EXTENSION);
        let scope_tag = self.keys.scope_tag(scope);
        let mut present = HashSet::new();
        for name in names {
            if let Some(stub) = name
                .strip_prefix('.')
                .and_then(|n| n.strip_suffix(ICLOUD_SUFFIX))
                .and_then(|n| n.strip_suffix(suffix.as_str()))
            {
                if !is_tag(stub) || present.contains(stub) {
                    continue;
                }
                present.insert(stub.to_owned());
                listing.present.push(stub.to_owned());
                if !known.contains(stub) {
                    listing.pending.push(stub.to_owned());
                    self.ubiquity
                        .start_download(&directory.join(format!("{stub}{suffix}")));
                }
                continue;
            }
            let Some(id) = name.strip_suffix(suffix.as_str()) else {
                continue;
            };
            if !is_tag(id) {
                continue;
            }
            if present.insert(id.to_owned()) {
                listing.present.push(id.to_owned());
            }
            if known.contains(id) {
                continue;
            }
            let path = directory.join(&name);
            if self.ubiquity.downloading(&path) {
                listing.pending.push(id.to_owned());
                self.ubiquity.start_download(&path);
                continue;
            }
            let modified = folder.regular_modified(&name).ok().flatten();
            let data = if modified.is_none() {
                None
            } else {
                match file_coordination::read(&path, || {
                    folder.read_bounded(&name, self.sealed_limit)
                }) {
                    Err(file_coordination::CoordinationError::TimedOut) => {
                        return self.chain_checked(listing);
                    }
                    Err(_) => None,
                    Ok(read) => read.ok().flatten(),
                }
            };
            let opened = data.and_then(|data| self.keys.open(&data, &scope_tag, id).ok());
            match opened.and_then(|plain| hide_legacy_passwords(plain.as_slice(), &self.keys)) {
                Some(payload) => listing.files.push((id.to_owned(), payload)),
                None => {
                    let modified = folder
                        .regular_modified(&name)
                        .ok()
                        .flatten()
                        .or(modified)
                        .unwrap_or_else(SystemTime::now);
                    let age = SystemTime::now()
                        .duration_since(modified)
                        .map_or(0, |d| d.as_millis() as i64);
                    listing.damaged.push((id.to_owned(), age.max(0)));
                }
            }
        }
        self.chain_checked(listing)
    }

    fn read_drive(
        &self,
        drive: &Drive,
        scope: &str,
        known: &HashSet<String>,
    ) -> Result<Listing, TransportError> {
        let chain = self.keys.chain_tag();
        if !drive.state(chain)? {
            return Err(TransportError::ChainMissing);
        }
        let scope = self.keys.scope_tag(scope);
        let mut listing = Listing::default();
        let scope_key = format!("{chain}.{scope}");
        drive.begin_read();
        for (id, candidates) in drive.prioritize(&scope_key, drive.scope(chain, &scope)?) {
            listing.present.push(id.clone());
            if known.contains(&id) {
                continue;
            }
            let age = candidates.iter().map(|row| row.age()).min().unwrap_or(0);
            let result = if candidates.iter().all(|row| drive.rejected(row)) {
                DriveRead::Damaged
            } else {
                match self.open_drive_copies(drive, &scope_key, candidates, &scope, &id)? {
                    DriveRead::Damaged if drive.has_read_time() => self.open_drive_copies(
                        drive,
                        &scope_key,
                        drive.candidates(chain, &scope, &id)?,
                        &scope,
                        &id,
                    )?,
                    result => result,
                }
            };
            match result {
                DriveRead::Opened(payload) => listing.files.push((id, payload)),
                DriveRead::Deferred => listing.pending.push(id),
                DriveRead::Damaged => listing.damaged.push((id, age)),
            }
        }
        drive.finish_read(&scope_key);
        Ok(listing)
    }

    fn open_drive_copies(
        &self,
        drive: &Drive,
        scope_key: &str,
        candidates: Vec<super::drive::Entry>,
        scope: &str,
        id: &str,
    ) -> Result<DriveRead, TransportError> {
        for row in candidates {
            if drive.rejected(&row) {
                continue;
            }
            if !drive.admit_read(scope_key, id, row.size) {
                return Ok(DriveRead::Deferred);
            }
            if let Some(sealed) = drive.download(&row)?
                && let Ok(payload) = self.keys.open(&sealed, scope, id)
                && let Some(payload) = hide_legacy_passwords(&payload, &self.keys)
            {
                return Ok(DriveRead::Opened(payload));
            }
            drive.reject_copy(row);
        }
        Ok(DriveRead::Damaged)
    }

    fn open_scope(&self, scope: &str) -> std::io::Result<Folder> {
        #[cfg(unix)]
        let chain = Folder::open_chosen(&self.folder)?.folder_at(self.keys.chain_tag())?;
        #[cfg(windows)]
        let chain = self.open_chain()?;
        chain.folder_at(&self.keys.scope_tag(scope))
    }

    fn chain_checked(&self, listing: Listing) -> Result<Listing, TransportError> {
        if self.chain_exists() {
            Ok(listing)
        } else {
            Err(TransportError::ChainMissing)
        }
    }

    fn write_to_drive(
        &self,
        drive: &Drive,
        scope_tag: &str,
        id: &str,
        sealed: &[u8],
    ) -> Result<(), TransportError> {
        let chain = self.keys.chain_tag();
        if !drive.state(chain)? {
            return Err(TransportError::ChainMissing);
        }
        drive
            .write(chain, scope_tag, id, sealed)
            .map_err(Into::into)
    }

    fn remove_from_drive(
        &self,
        drive: &Drive,
        scope: &str,
        ids: &[String],
    ) -> Result<(), TransportError> {
        let chain = self.keys.chain_tag();
        let scope = self.keys.scope_tag(scope);
        let covered: HashSet<_> = ids.iter().map(String::as_str).collect();
        for (id, copies) in drive.scope(chain, &scope)? {
            if covered.contains(id.as_str()) {
                for row in copies {
                    drive.delete(&row)?;
                }
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    pub fn remove_files(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        if let Some(drive) = &self.drive {
            return self.remove_from_drive(drive, scope, ids);
        }
        let directory = self.scope_path(scope);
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
    #[cfg(windows)]
    pub fn remove_files(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        if let Some(drive) = &self.drive {
            return self.remove_from_drive(drive, scope, ids);
        }
        let folder = match self.open_scope(scope) {
            Ok(folder) => folder,
            Err(e) if missing(&e) => return Ok(()),
            Err(e) => return Err(TransportError::Failed(e.to_string())),
        };
        for id in ids.iter().filter(|id| is_tag(id)) {
            folder
                .delete_regular(&vault::file_name(id))
                .map_err(|e| TransportError::Failed(e.to_string()))?;
        }
        Ok(())
    }
}

impl Transport for Vault {
    fn max_payload_bytes(&self) -> Option<usize> {
        self.drive.as_ref().map(|_| MEDIA_LIMIT - 4096)
    }

    fn count_oversized(&self, count: u64) {
        ardia_telemetry::counts::add("sync_drive_oversized_records", count);
    }

    fn write(&self, scope: &str, payload: &str) -> Result<String, TransportError> {
        let id = ardia_state::sync_engine::sync_core::new_file_id()
            .map_err(|e| TransportError::Failed(e.code().to_owned()))?;
        let restored = restore_legacy_passwords(payload.as_bytes(), &self.keys)
            .map_err(TransportError::Failed)?;
        self.write_with_id(scope, &restored, &id)?;
        Ok(id)
    }

    fn read(&self, scope: &str, known: &[String]) -> Result<Listing, TransportError> {
        self.read_scope(scope, &known.iter().cloned().collect())
    }

    fn remove(&self, scope: &str, ids: &[String]) -> Result<(), TransportError> {
        self.remove_files(scope, ids)
    }
}

const LEGACY_PREFIX: &str = "pw:";
const LEGACY_MARKER: &[u8] = b"\"pw:";

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn hide_legacy_passwords(json: &[u8], keys: &SyncKeys) -> Option<String> {
    if !contains(json, LEGACY_MARKER) {
        return Some(String::from_utf8_lossy(json).into_owned());
    }
    rewrite(json, keys, true).ok()
}

pub fn restore_legacy_passwords(json: &[u8], keys: &SyncKeys) -> Result<Vec<u8>, String> {
    if !contains(json, LEGACY_MARKER) {
        return Ok(json.to_vec());
    }
    rewrite(json, keys, false).map(String::into_bytes)
}

fn without_lone_surrogates(json: &[u8]) -> Vec<u8> {
    let unit = |i: usize| -> Option<u32> {
        if i + 5 < json.len() && json[i] == b'\\' && json[i + 1] == b'u' {
            u32::from_str_radix(std::str::from_utf8(&json[i + 2..i + 6]).ok()?, 16).ok()
        } else {
            None
        }
    };
    let mut out = Vec::with_capacity(json.len());
    let mut i = 0;
    while i < json.len() {
        if json[i] != b'\\' || i + 1 >= json.len() {
            out.push(json[i]);
            i += 1;
            continue;
        }
        match unit(i) {
            Some(value) if (0xD800..=0xDFFF).contains(&value) => {
                if value <= 0xDBFF
                    && unit(i + 6).is_some_and(|next| (0xDC00..=0xDFFF).contains(&next))
                {
                    out.extend_from_slice(&json[i..i + 12]);
                    i += 12;
                } else {
                    out.extend_from_slice(b"\\ufffd");
                    i += 6;
                }
            }
            _ => {
                out.extend_from_slice(&json[i..i + 2]);
                i += 2;
            }
        }
    }
    out
}

fn rewrite(json: &[u8], keys: &SyncKeys, hiding: bool) -> Result<String, String> {
    let tree: Value = serde_json::from_slice(json)
        .or_else(|_| serde_json::from_slice(&without_lone_surrogates(json)))
        .map_err(|e| e.to_string())?;
    let walked = walk(tree, keys, hiding)?;
    serde_json::to_string(&walked).map_err(|e| e.to_string())
}

fn walk(node: Value, keys: &SyncKeys, hiding: bool) -> Result<Value, String> {
    match node {
        Value::Array(list) => list
            .into_iter()
            .map(|v| walk(v, keys, hiding))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(mut object) => {
            let legacy_op = object
                .get("k")
                .and_then(Value::as_str)
                .is_some_and(|k| k.starts_with(LEGACY_PREFIX))
                && object.contains_key("v");
            if legacy_op {
                let value = object.remove("v").unwrap_or(Value::Null);
                object.insert("v".into(), password(value, keys, hiding)?);
                return Ok(Value::Object(object));
            }
            let mut out = Map::new();
            for (key, value) in object {
                if !key.starts_with(LEGACY_PREFIX) {
                    out.insert(key, walk(value, keys, hiding)?);
                } else if value.is_string() {
                    continue;
                } else if let Value::Object(mut record) = value {
                    if let Some(inner) = record.remove("v") {
                        record.insert("v".into(), password(inner, keys, hiding)?);
                    }
                    out.insert(key, Value::Object(record));
                } else {
                    out.insert(key, value);
                }
            }
            Ok(Value::Object(out))
        }
        other => Ok(other),
    }
}

fn password(value: Value, keys: &SyncKeys, hiding: bool) -> Result<Value, String> {
    let Value::Object(mut login) = value else {
        return Ok(value);
    };
    let (Some(origin), Some(username)) = (
        login.get("o").and_then(Value::as_str).map(str::to_owned),
        login.get("u").and_then(Value::as_str).map(str::to_owned),
    ) else {
        return Ok(Value::Object(login));
    };
    if hiding {
        if let Some(plain) = login
            .get("p")
            .and_then(Value::as_str)
            .map(|p| zeroize::Zeroizing::new(p.to_owned()))
        {
            login.remove("p");
            let sealed = keys
                .seal_password(&plain, &origin, &username)
                .map_err(|e| e.code().to_owned())?;
            login.insert("s".into(), Value::String(sealed));
        }
    } else if let Some(sealed) = login.get("s").and_then(Value::as_str).map(str::to_owned) {
        login.remove("s");
        let plain = keys
            .open_password(&sealed, &origin, &username)
            .map_err(|e| e.code().to_owned())?;
        login.insert("p".into(), Value::String(plain.to_string()));
    }
    Ok(Value::Object(login))
}

#[cfg(target_os = "macos")]
pub struct ICloudFolders;

#[cfg(target_os = "macos")]
impl Ubiquity for ICloudFolders {
    fn downloading(&self, path: &Path) -> bool {
        use objc2_foundation::{NSString, NSURL};
        let Some(text) = path.to_str() else {
            return false;
        };
        let url = NSURL::fileURLWithPath(&NSString::from_str(text));
        let ubiquitous = resource(&url, "NSURLIsUbiquitousItemKey")
            .and_then(|v| v.downcast::<objc2_foundation::NSNumber>().ok())
            .is_some_and(|n| n.boolValue());
        if !ubiquitous {
            return false;
        }
        let status = resource(&url, "NSURLUbiquitousItemDownloadingStatusKey")
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string());
        status.is_some_and(|s| s != "NSURLUbiquitousItemDownloadingStatusCurrent")
    }

    fn start_download(&self, path: &Path) {
        use objc2::msg_send;
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let Some(text) = path.to_str() else { return };
        let url = NSURL::fileURLWithPath(&NSString::from_str(text));
        let manager = NSFileManager::defaultManager();
        let mut problem: *mut objc2_foundation::NSError = std::ptr::null_mut();
        let _: bool = unsafe {
            msg_send![&*manager, startDownloadingUbiquitousItemAtURL: &*url, error: &mut problem]
        };
    }
}

#[cfg(target_os = "macos")]
fn resource(
    url: &objc2_foundation::NSURL,
    key: &str,
) -> Option<objc2::rc::Retained<objc2::runtime::AnyObject>> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_foundation::NSString;
    let key = NSString::from_str(key);
    let mut value: *mut AnyObject = std::ptr::null_mut();
    let mut problem: *mut objc2_foundation::NSError = std::ptr::null_mut();
    let ok: bool =
        unsafe { msg_send![url, getResourceValue: &mut value, forKey: &*key, error: &mut problem] };
    if !ok || value.is_null() {
        return None;
    }
    unsafe { Retained::retain(value) }
}

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(ICloudFolders)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Arc::new(PlainFolders)
    }
}

pub fn clock_now() -> i64 {
    now_ms()
}

#[cfg(all(test, windows))]
#[test]
fn desktop_folder_creates_and_uses_a_vault_without_replacing_an_existing_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("Vault");
    let vault = Vault::new(
        &path,
        Arc::new(SyncKeys::new(&[9; 32])),
        Arc::new(PlainFolders),
    );
    vault.create_chain_in_new_folder().unwrap();
    assert!(matches!(
        vault.create_chain_in_new_folder(),
        Err(NewFolderError::Exists)
    ));
    let id = ardia_state::sync_engine::sync_core::new_file_id().unwrap();
    vault
        .write_with_id("personal", br#"{"records":[]}"#, &id)
        .unwrap();
    assert!(
        vault
            .write_with_id("personal", b"{}", "../outside")
            .is_err()
    );
    let listing = vault.read_scope("personal", &HashSet::new()).unwrap();
    assert_eq!(listing.files.len(), 1);
    assert_eq!(listing.files[0].0, id);
    vault.delete_chain().unwrap();
    assert!(!vault.chain_exists());
}
