use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use ardia_fs::atomic;

use crate::file_coordination::Writing;

use super::{
    Budget, FolderError, Identity, Kind, Listing, MAX_ENTRIES, MAX_MANIFEST_BYTES, OUTSIDE,
    PLACEHOLDER, Resolved, TIMED_OUT, errno_text, folder_name, last_component, link_url, sf,
};

const SYSTEM_FOLDERS: [&str; 20] = [
    "/",
    "/System",
    "/Library",
    "/Applications",
    "/Users",
    "/Volumes",
    "/bin",
    "/sbin",
    "/usr",
    "/etc",
    "/var",
    "/tmp",
    "/dev",
    "/opt",
    "/cores",
    "/private",
    "/private/etc",
    "/private/var",
    "/private/tmp",
    "/Network",
];

fn err_code(error: &io::Error) -> i32 {
    error.raw_os_error().unwrap_or(0)
}

pub(super) struct Dir {
    fd: OwnedFd,
    pub(super) path: PathBuf,
}

impl Dir {
    fn identity(&self) -> Option<Identity> {
        let info = atomic::fstat(&self.fd).ok()?;
        Some(Identity {
            device: info.st_dev as i64,
            inode: info.st_ino as i64,
        })
    }

    pub(super) fn open_child(&self, name: &str) -> Result<Dir, i32> {
        atomic::open_dir_at(&self.fd, name)
            .map(|fd| Dir {
                fd,
                path: self.path.join(name),
            })
            .map_err(|err| err.raw_os_error().unwrap_or(libc::EINVAL))
    }

    fn info(&self, name: &str) -> Result<libc::stat, i32> {
        atomic::fstat_at(&self.fd, name).map_err(|err| err.raw_os_error().unwrap_or(libc::EINVAL))
    }

    pub(super) fn entry_size(&self, name: &str) -> usize {
        self.info(name).map_or(0, |i| i.st_size as usize)
    }

    pub(super) fn create_child(&self, name: &str) -> Result<(), String> {
        if name.contains('\0') {
            return Err(OUTSIDE.to_owned());
        }
        match atomic::mkdir_at(&self.fd, name, 0o755) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(err) => Err(errno_text(err_code(&err))),
        }
    }

    pub(super) fn kind(&self, name: &str) -> Kind {
        match self.info(name) {
            Ok(info) if atomic::is_regular(&info) => Kind::File,
            Ok(info) if atomic::is_dir(&info) => Kind::Directory,
            Ok(info) if atomic::is_symlink(&info) => Kind::Symlink,
            Ok(_) => Kind::Other,
            Err(code) if code == libc::ENOENT => Kind::Missing,
            Err(_) => Kind::Blocked,
        }
    }

    pub(super) fn names(
        &self,
        budget: Option<&mut Budget>,
        stop_after: usize,
    ) -> io::Result<Vec<String>> {
        let limit = budget.as_ref().map_or(stop_after, |b| {
            stop_after.min((MAX_ENTRIES + 1).saturating_sub(b.entries))
        });
        let entries = atomic::read_dir_names_limited(&self.fd, limit)?;
        let names: Vec<String> = entries
            .into_iter()
            .map(|entry| entry.to_string_lossy().into_owned())
            .collect();
        if let Some(budget) = budget {
            budget.entries += names.len();
        }
        Ok(names)
    }

    pub(super) fn bounded_read(&self, name: &str, limit: usize) -> Option<Vec<u8>> {
        let fd = atomic::open_at(
            &self.fd,
            name,
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK,
            0,
        )
        .ok()?;
        let file = File::from(fd);
        let meta = file.metadata().ok()?;
        if !meta.is_file() {
            return None;
        }
        let mut data = Vec::new();
        file.take(limit as u64 + 1).read_to_end(&mut data).ok()?;
        (data.len() <= limit).then_some(data)
    }
}

fn real_path(path: &str) -> io::Result<String> {
    std::fs::canonicalize(path).map(|p| p.to_string_lossy().into_owned())
}

fn identity_of(path: &str) -> Option<Identity> {
    let meta = std::fs::metadata(path).ok()?;
    meta.is_dir().then(|| Identity {
        device: meta.dev() as i64,
        inode: meta.ino() as i64,
    })
}

fn refused_folder(real: &str) -> bool {
    let parts: Vec<&str> = real.split('/').filter(|p| !p.is_empty()).collect();
    let home = std::env::var("HOME").ok().and_then(|h| real_path(&h).ok());
    SYSTEM_FOLDERS.contains(&real)
        || (parts.len() == 2 && parts[0] == "Users")
        || home.as_deref() == Some(real)
}

pub fn resolve(path: &str) -> Result<Resolved, FolderError> {
    let name = last_component(path);
    let real = match real_path(path) {
        Ok(real) => real,
        Err(err) => {
            let code = err_code(&err);
            return Err(FolderError::Failed(if code == libc::ENOENT {
                format!("There’s no folder at {path}.")
            } else {
                format!("Can’t open “{name}”: {}", errno_text(code))
            }));
        }
    };
    if refused_folder(&real) {
        return Err(FolderError::Refused(format!(
            "{real} is a system or home folder; pick a folder inside it."
        )));
    }
    let Some(identity) = identity_of(&real) else {
        return Err(FolderError::Failed(format!(
            "“{name}” isn’t a folder Ardia can sync."
        )));
    };
    let Ok(real_c) = CString::new(real.as_str()) else {
        return Err(FolderError::Failed(format!(
            "“{name}” isn’t a folder Ardia can sync."
        )));
    };
    if unsafe { libc::access(real_c.as_ptr(), libc::R_OK | libc::X_OK) } != 0 {
        return Err(FolderError::Failed(format!(
            "Can’t read “{name}”: {}",
            errno_text(err_code(&io::Error::last_os_error()))
        )));
    }
    Ok(Resolved {
        path: real,
        identity,
    })
}

fn open_dir(path: &str, nofollow: bool) -> Result<Dir, i32> {
    let opened = if nofollow {
        atomic::open_dir_no_follow(path)
    } else {
        atomic::open_dir(path)
    };
    opened
        .map(|fd| Dir {
            fd,
            path: PathBuf::from(path),
        })
        .map_err(|err| err.raw_os_error().unwrap_or(libc::EINVAL))
}

pub fn create(
    parent: &str,
    parent_identity: Option<Identity>,
    name: &str,
) -> Result<Resolved, FolderError> {
    let parent_name = last_component(parent);
    if parent_identity.is_none() {
        std::fs::create_dir_all(parent).map_err(|e| FolderError::Failed(e.to_string()))?;
    }
    let mut dir = open_dir(parent, parent_identity.is_some()).map_err(|code| {
        FolderError::Failed(format!("Can’t open “{parent_name}”: {}", errno_text(code)))
    })?;
    dir.path = PathBuf::from(real_path(parent).unwrap_or_else(|_| parent.to_owned()));
    if parent_identity.is_some_and(|expected| dir.identity() != Some(expected)) {
        return Err(FolderError::Failed(format!(
            "“{parent_name}” isn’t the folder that was checked any more; nothing was made."
        )));
    }
    let stem = folder_name(name);
    let mut number = 1;
    loop {
        let candidate = if number == 1 {
            stem.clone()
        } else {
            format!("{stem} {number}")
        };
        if candidate.contains('\0') {
            return Err(FolderError::Failed("bad name".into()));
        }
        match atomic::mkdir_at(&dir.fd, &candidate, 0o755) {
            Ok(()) => {
                let made = dir.open_child(&candidate).map_err(|_| {
                    FolderError::Failed(format!("The new folder “{candidate}” couldn’t be opened."))
                })?;
                let identity = made.identity().ok_or_else(|| {
                    FolderError::Failed(format!("The new folder “{candidate}” couldn’t be opened."))
                })?;
                return Ok(Resolved {
                    path: made.path.to_string_lossy().into_owned(),
                    identity,
                });
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(err) => return Err(FolderError::Failed(errno_text(err_code(&err)))),
        }
    }
}

pub fn discard(made: &Resolved) -> bool {
    let parent = Path::new(&made.path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(dir) = open_dir(&parent, false) else {
        return false;
    };
    let name = last_component(&made.path);
    let Ok(info) = dir.info(&name) else {
        return false;
    };
    if !atomic::is_dir(&info)
        || (Identity {
            device: info.st_dev as i64,
            inode: info.st_ino as i64,
        }) != made.identity
    {
        return false;
    }
    atomic::remove_dir_at(&dir.fd, &name).is_ok()
}

pub(super) fn open_root(root: &str, identity: Option<Identity>) -> Result<Dir, Listing> {
    let name = last_component(root);
    match open_dir(root, identity.is_some()) {
        Ok(dir) => {
            if identity.is_some_and(|expected| dir.identity() != Some(expected)) {
                return Err(Listing::Failed(format!(
                    "“{name}” isn’t the folder Ardia added any more."
                )));
            }
            Ok(dir)
        }
        Err(code) => {
            let link = std::fs::symlink_metadata(root).is_ok_and(|m| m.file_type().is_symlink());
            if identity.is_some() && (code == libc::ELOOP || code == libc::ENOTDIR) && link {
                Err(Listing::Failed(format!(
                    "“{name}” isn’t the folder Ardia added any more."
                )))
            } else if code == libc::ENOENT || code == libc::ENOTDIR {
                Err(Listing::Missing)
            } else {
                Err(Listing::Failed(format!(
                    "Can’t open “{name}”: {}",
                    errno_text(code)
                )))
            }
        }
    }
}

pub(super) fn parent_of(parts: &[String], root: &Dir) -> Result<Option<Dir>, String> {
    let mut current = Dir {
        fd: root
            .fd
            .try_clone()
            .map_err(|err| errno_text(err_code(&err)))?,
        path: root.path.clone(),
    };
    for part in &parts[..parts.len() - 1] {
        match current.open_child(part) {
            Ok(next) => current = next,
            Err(code) if code == libc::ENOENT => return Ok(None),
            Err(code) if code == libc::ELOOP || code == libc::ENOTDIR => {
                return Err(OUTSIDE.to_owned());
            }
            Err(code) => return Err(errno_text(code)),
        }
    }
    if current.kind(parts.last().map_or("", String::as_str)) == Kind::Symlink {
        return Err(OUTSIDE.to_owned());
    }
    Ok(Some(current))
}

fn staged(data: &[u8], near: &Path, name: &str) -> Result<(PathBuf, PathBuf), String> {
    let make = |root: &Path| -> io::Result<(PathBuf, PathBuf)> {
        let staging = root.join(format!(".ardia-staging-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&staging)?;
        let temporary = staging.join(name);
        if let Err(problem) = std::fs::write(&temporary, data) {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(problem);
        }
        Ok((staging, temporary))
    };
    make(&std::env::temp_dir())
        .or_else(|_| make(near))
        .map_err(|e| e.to_string())
}

fn rename_into(from: &Path, dir: &Dir, name: &str, exclusive: bool) -> Result<bool, i32> {
    let result = if exclusive {
        atomic::rename_excl_raw(libc::AT_FDCWD, from.as_os_str(), dir.fd.as_raw_fd(), name)
    } else {
        atomic::rename_raw(libc::AT_FDCWD, from.as_os_str(), dir.fd.as_raw_fd(), name)
    };
    match result {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(err.raw_os_error().unwrap_or(libc::EINVAL)),
    }
}

fn coordinated_write<T>(
    path: &Path,
    writing: Writing,
    body: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    match crate::file_coordination::write(path, writing, body) {
        Ok(result) => result,
        Err(crate::file_coordination::CoordinationError::TimedOut) => Err(TIMED_OUT.to_owned()),
        Err(crate::file_coordination::CoordinationError::Failed(problem)) => Err(problem),
    }
}

pub(super) fn write_link(
    data: &[u8],
    dir: &Dir,
    name: &str,
    create: bool,
    expect: Option<&str>,
) -> Result<bool, String> {
    let (staging, temporary) = staged(data, &dir.path, name)?;
    let result = coordinated_write(&dir.path.join(name), Writing::Replacing, || {
        match dir.kind(name) {
            Kind::Missing => {
                if !create && expect.is_some() {
                    return Ok(false);
                }
                rename_into(&temporary, dir, name, true).map_err(errno_text)
            }
            Kind::File => {
                if create {
                    return Ok(false);
                }
                if let Some(expect) = expect
                    && link_url(dir, name).as_deref() != Some(expect)
                {
                    return Ok(false);
                }
                rename_into(&temporary, dir, name, false).map_err(errno_text)
            }
            _ => Ok(false),
        }
    });
    let _ = std::fs::remove_dir_all(staging);
    result
}

pub(super) fn move_entry(
    source: &Dir,
    name: &str,
    destination: &Dir,
    target: &str,
) -> Result<bool, String> {
    if destination.kind(target) != Kind::Missing {
        return Ok(false);
    }
    match crate::file_coordination::moving(
        &source.path.join(name),
        &destination.path.join(target),
        || move_now(source, name, destination, target),
    ) {
        Ok(result) => result,
        Err(crate::file_coordination::CoordinationError::TimedOut) => Err(TIMED_OUT.to_owned()),
        Err(crate::file_coordination::CoordinationError::Failed(problem)) => Err(problem),
    }
}

fn move_now(source: &Dir, name: &str, destination: &Dir, target: &str) -> Result<bool, String> {
    if destination.kind(target) != Kind::Missing {
        return Ok(false);
    }
    if name.contains('\0') || target.contains('\0') {
        return Err(OUTSIDE.to_owned());
    }
    match atomic::rename_excl_at(&source.fd, name, &destination.fd, target) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(err) => Err(errno_text(err_code(&err))),
    }
}

pub(super) fn delete_link(
    dir: &Dir,
    name: &str,
    expect: &str,
    ubiquity: &dyn crate::sync_engine::vault::Ubiquity,
) -> Result<bool, String> {
    let kind = dir.kind(name);
    if kind == Kind::Missing && dir.kind(&format!(".{name}{PLACEHOLDER}")) == Kind::File {
        ubiquity.start_download(&dir.path.join(name));
        return Ok(false);
    }
    match kind {
        Kind::File => {}
        Kind::Blocked => return Ok(false),
        _ => return Ok(true),
    }
    coordinated_write(&dir.path.join(name), Writing::Deleting, || {
        if link_url(dir, name).as_deref() != Some(expect) {
            return Ok(true);
        }
        if name.contains('\0') {
            return Ok(true);
        }
        match atomic::unlink_at(&dir.fd, name) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(err) => Err(errno_text(err_code(&err))),
        }
    })
}

pub(super) fn remove_empty_directory(parent: &Dir, name: &str) -> Result<(), String> {
    if parent.kind(name) != Kind::Directory {
        return Ok(());
    }
    let dir = match parent.open_child(name) {
        Ok(dir) => dir,
        Err(code) if code == libc::ENOENT || code == libc::ENOTDIR || code == libc::ELOOP => {
            return Ok(());
        }
        Err(code) => return Err(errno_text(code)),
    };
    let housekeeping = [
        sf::MANIFEST.to_owned(),
        format!(".{}{PLACEHOLDER}", sf::MANIFEST),
        ".DS_Store".to_owned(),
    ];
    let names = dir
        .names(None, housekeeping.len() + 1)
        .map_err(|err| errno_text(err_code(&err)))?;
    if !names.iter().all(|n| housekeeping.contains(n)) {
        return Ok(());
    }
    let order = (dir.kind(sf::MANIFEST) == Kind::File)
        .then(|| dir.bounded_read(sf::MANIFEST, MAX_MANIFEST_BYTES))
        .flatten();
    for item in &housekeeping {
        if dir.kind(item) == Kind::File {
            let _ = atomic::unlink_at(&dir.fd, item);
        }
    }
    if name.contains('\0') {
        return Ok(());
    }
    let Err(err) = atomic::remove_dir_at(&parent.fd, name) else {
        return Ok(());
    };
    let code = err_code(&err);
    if let Some(order) = order
        && let Ok((staging, temporary)) = staged(&order, &dir.path, sf::MANIFEST)
    {
        let _ = rename_into(&temporary, &dir, sf::MANIFEST, true);
        let _ = std::fs::remove_dir_all(staging);
    }
    if code != libc::ENOTEMPTY && code != libc::ENOENT && code != libc::EEXIST {
        return Err(errno_text(code));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn binary_plist_as_xml(data: &[u8]) -> Option<String> {
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_foundation::NSData;
    let class = AnyClass::get(c"NSPropertyListSerialization")?;
    let ns_data = NSData::with_bytes(data);
    unsafe {
        let mut problem: *mut AnyObject = std::ptr::null_mut();
        let plist: Option<Retained<AnyObject>> = msg_send![class, propertyListWithData: &*ns_data, options: 0usize, format: std::ptr::null_mut::<usize>(), error: &mut problem];
        let plist = plist?;
        let xml: Option<Retained<NSData>> = msg_send![class, dataWithPropertyList: &*plist, format: 100usize, options: 0usize, error: &mut problem];
        String::from_utf8(xml?.to_vec()).ok()
    }
}

#[cfg(not(target_os = "macos"))]
pub(super) fn binary_plist_as_xml(_data: &[u8]) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclusive_rename_and_move_never_clobber_existing_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let root = open_dir(&tmp.path().to_string_lossy(), false).unwrap();
        std::fs::write(tmp.path().join("existing.webloc"), b"keep").unwrap();
        std::fs::write(tmp.path().join("src.webloc"), b"moved").unwrap();

        let (staging, temp) = staged(b"replacement", tmp.path(), "existing.webloc").unwrap();
        assert_eq!(
            rename_into(&temp, &root, "existing.webloc", true),
            Ok(false)
        );
        assert_eq!(
            std::fs::read(tmp.path().join("existing.webloc")).unwrap(),
            b"keep"
        );
        let _ = std::fs::remove_dir_all(staging);

        assert_eq!(
            move_now(&root, "src.webloc", &root, "existing.webloc"),
            Ok(false)
        );
        assert_eq!(
            std::fs::read(tmp.path().join("existing.webloc")).unwrap(),
            b"keep"
        );
        assert_eq!(
            std::fs::read(tmp.path().join("src.webloc")).unwrap(),
            b"moved"
        );

        assert_eq!(
            move_now(&root, "src.webloc", &root, "dest.webloc"),
            Ok(true)
        );
        assert_eq!(
            std::fs::read(tmp.path().join("dest.webloc")).unwrap(),
            b"moved"
        );
        assert!(!tmp.path().join("src.webloc").exists());
    }
}
