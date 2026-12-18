use std::ffi::CString;
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::fs_modes::{EntryKind, EntryStamp};
use crate::posix::clear_errno;

#[cfg_attr(target_os = "linux", path = "beneath/linux.rs")]
mod platform;

use platform::open_relative;

pub struct Folder {
    fd: OwnedFd,
}

fn c_name(name: &str) -> Result<CString> {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Err(Error::new(ErrorKind::InvalidInput, "not a plain file name"));
    }
    CString::new(name).map_err(|_| Error::new(ErrorKind::InvalidInput, "a name with a NUL"))
}

fn checked(fd: libc::c_int) -> Result<OwnedFd> {
    if fd < 0 {
        return Err(Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn kind_of(fd: &OwnedFd) -> Result<libc::stat> {
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut info) } != 0 {
        return Err(Error::last_os_error());
    }
    Ok(info)
}

fn is_regular(info: &libc::stat) -> bool {
    info.st_mode & libc::S_IFMT == libc::S_IFREG
}

struct Listing(std::ptr::NonNull<libc::DIR>);

impl Drop for Listing {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}

impl Listing {
    fn next_name(&mut self) -> Result<Option<std::ffi::CString>> {
        loop {
            clear_errno();
            let entry = unsafe { libc::readdir(self.0.as_ptr()) };
            if entry.is_null() {
                let error = Error::last_os_error();
                return match error.raw_os_error() {
                    Some(0) | None => Ok(None),
                    Some(_) => Err(error),
                };
            }
            let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
            if name.to_bytes() != b"." && name.to_bytes() != b".." {
                return Ok(Some(name.to_owned()));
            }
        }
    }
}

fn not_a_file() -> Error {
    Error::new(ErrorKind::InvalidData, "not a regular file")
}

impl std::os::fd::AsFd for Folder {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

impl Folder {
    pub fn open(path: &Path) -> Result<Folder> {
        let text = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "a path with a NUL"))?;
        let fd = checked(unsafe {
            libc::open(
                text.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        })?;
        let info = kind_of(&fd)?;
        if info.st_mode & libc::S_IFMT != libc::S_IFDIR || info.st_uid != unsafe { libc::geteuid() }
        {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "not a folder Ardia owns",
            ));
        }
        Ok(Folder { fd })
    }

    pub fn open_read_only(path: &Path) -> Result<Folder> {
        Folder::open_with(path, libc::O_NOFOLLOW)
    }

    pub fn open_chosen(path: &Path) -> Result<Folder> {
        Folder::open_with(path, 0)
    }

    fn open_with(path: &Path, extra: libc::c_int) -> Result<Folder> {
        let text = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "a path with a NUL"))?;
        let fd = checked(unsafe {
            libc::open(
                text.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | extra,
            )
        })?;
        if kind_of(&fd)?.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(Error::new(ErrorKind::InvalidData, "not a folder"));
        }
        Ok(Folder { fd })
    }

    pub fn pinned(&self) -> Result<File> {
        Ok(File::from(self.fd.try_clone()?))
    }

    pub fn info(&self) -> Result<libc::stat> {
        kind_of(&self.fd)
    }

    pub fn all_names(&self) -> Result<Vec<String>> {
        let mut listing = self.listing()?;
        let mut names = Vec::new();
        while let Some(name) = listing.next_name()? {
            names.push(
                name.into_string()
                    .map_err(|_| Error::new(ErrorKind::InvalidData, "a name that isn't UTF-8"))?,
            );
        }
        Ok(names)
    }

    pub fn open_regular(&self, name: &str) -> Result<File> {
        self.open_at(name, libc::O_RDONLY)
    }

    pub fn id(&self) -> Result<String> {
        let info = kind_of(&self.fd)?;
        Ok(format!("{}:{}", info.st_dev as u64, info.st_ino))
    }

    pub fn names(&self) -> Result<Vec<String>> {
        let mut listing = self.listing()?;
        let mut names = Vec::new();
        while let Some(name) = listing.next_name()? {
            if let Ok(name) = name.into_string() {
                names.push(name);
            }
        }
        Ok(names)
    }

    fn listing_copy(&self) -> Result<OwnedFd> {
        checked(unsafe {
            libc::openat(
                self.fd.as_raw_fd(),
                c".".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })
    }

    fn listing(&self) -> Result<Listing> {
        let copy = self.listing_copy()?;
        let opened = unsafe { libc::fdopendir(copy.as_raw_fd()) };
        let Some(opened) = std::ptr::NonNull::new(opened) else {
            return Err(Error::last_os_error());
        };
        let _ = copy.into_raw_fd();
        Ok(Listing(opened))
    }

    pub fn regular_modified(&self, name: &str) -> Result<Option<std::time::SystemTime>> {
        Ok(self.entry(name)?.filter(is_regular).map(|info| {
            std::time::UNIX_EPOCH
                + std::time::Duration::new(
                    info.st_mtime.max(0) as u64,
                    info.st_mtime_nsec.clamp(0, 999_999_999) as u32,
                )
        }))
    }

    pub fn folder_at(&self, name: &str) -> Result<Folder> {
        let name = c_name(name)?;
        let fd = open_relative(
            &self.fd,
            &name,
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0,
        )?;
        if kind_of(&fd)?.st_mode & libc::S_IFMT != libc::S_IFDIR {
            return Err(Error::new(ErrorKind::InvalidData, "not a folder"));
        }
        Ok(Folder { fd })
    }

    pub fn read_path_bounded(&self, relative: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let parts: Vec<&str> = relative.split('/').collect();
        let Some((file, folders)) = parts.split_last() else {
            return Err(Error::new(ErrorKind::InvalidInput, "an empty path"));
        };
        let mut inner: Option<Folder> = None;
        for name in folders {
            match inner.as_ref().unwrap_or(self).folder_at(name) {
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                next => inner = Some(next?),
            }
        }
        inner.as_ref().unwrap_or(self).read_bounded(file, limit)
    }

    pub fn entry(&self, name: &str) -> Result<Option<libc::stat>> {
        let name = c_name(name)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe {
            libc::fstatat(
                self.fd.as_raw_fd(),
                name.as_ptr(),
                &mut info,
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            let error = Error::last_os_error();
            return if error.kind() == ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(error)
            };
        }
        Ok(Some(info))
    }

    pub fn regular_size(&self, name: &str) -> Result<Option<u64>> {
        Ok(self
            .entry(name)?
            .filter(is_regular)
            .map(|info| info.st_size.max(0) as u64))
    }

    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (c_name(from)?, c_name(to)?);
        let fd = self.fd.as_raw_fd();
        if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
            return Err(Error::last_os_error());
        }
        Ok(())
    }

    pub fn move_into(&self, name: &str, into: &Folder) -> Result<()> {
        let name = c_name(name)?;
        let (from, to) = (self.fd.as_raw_fd(), into.fd.as_raw_fd());
        if unsafe { libc::renameat(from, name.as_ptr(), to, name.as_ptr()) } != 0 {
            return Err(Error::last_os_error());
        }
        Ok(())
    }

    pub fn create_folder(&self, name: &str) -> Result<()> {
        let name = c_name(name)?;
        if unsafe { libc::mkdirat(self.fd.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            let error = Error::last_os_error();
            if error.kind() != ErrorKind::AlreadyExists {
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn remove_folder(&self, name: &str) -> Result<()> {
        let name = c_name(name)?;
        if unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
            let error = Error::last_os_error();
            if error.kind() != ErrorKind::NotFound {
                return Err(error);
            }
        }
        Ok(())
    }

    pub fn remove(&self, name: &str) {
        if let Ok(name) = c_name(name) {
            unsafe { libc::unlinkat(self.fd.as_raw_fd(), name.as_ptr(), 0) };
        }
    }

    fn open_at(&self, name: &str, flags: libc::c_int) -> Result<File> {
        let name = c_name(name)?;
        let fd = open_relative(
            &self.fd,
            &name,
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            if flags & libc::O_CREAT != 0 { 0o600 } else { 0 },
        )?;
        if !is_regular(&kind_of(&fd)?) {
            return Err(not_a_file());
        }
        let raw = fd.as_raw_fd();
        unsafe {
            let flags = libc::fcntl(raw, libc::F_GETFL);
            if flags < 0 || libc::fcntl(raw, libc::F_SETFL, flags & !libc::O_NONBLOCK) < 0 {
                return Err(Error::last_os_error());
            }
        }
        Ok(File::from(fd))
    }

    pub fn append(&self, name: &str) -> Result<File> {
        self.open_at(name, libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND)
    }

    pub fn read_bounded(&self, name: &str, limit: usize) -> Result<Option<Vec<u8>>> {
        let mut file = match self.open_at(name, libc::O_RDONLY) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        if file.metadata()?.len() > limit as u64 {
            return Err(Error::new(ErrorKind::FileTooLarge, "over its size limit"));
        }
        let mut bytes = Vec::new();
        (&mut file).take(limit as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(Error::new(ErrorKind::FileTooLarge, "over its size limit"));
        }
        Ok(Some(bytes))
    }

    pub fn replace(&self, name: &str, bytes: &[u8]) -> Result<()> {
        if self.entry(name)?.is_some_and(|info| !is_regular(&info)) {
            return Err(not_a_file());
        }
        let staged = format!(".{name}.{}", uuid::Uuid::new_v4());
        let written = self
            .open_at(&staged, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
            .and_then(|mut file| {
                file.write_all(bytes)?;
                file.sync_all()
            })
            .and_then(|_| self.rename(&staged, name));
        if written.is_err() {
            self.remove(&staged);
        }
        written
    }

    pub fn path(&self) -> Result<std::path::PathBuf> {
        file_path(&self.pinned()?)
    }

    pub fn stamp(&self) -> Result<EntryStamp> {
        Ok(stamp_of(&kind_of(&self.fd)?))
    }

    pub fn entry_stamp(&self, name: &str) -> Result<Option<EntryStamp>> {
        Ok(self.entry(name)?.as_ref().map(stamp_of))
    }
}

pub fn file_path(file: &File) -> Result<std::path::PathBuf> {
    crate::opened_file::opened_path(file)
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "no path for this handle"))
}

pub fn file_stamp(file: &File) -> Result<EntryStamp> {
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(file.as_raw_fd(), &mut info) } != 0 {
        return Err(Error::last_os_error());
    }
    Ok(stamp_of(&info))
}

#[allow(clippy::unnecessary_cast)]
fn stamp_of(info: &libc::stat) -> EntryStamp {
    let kind = match info.st_mode & libc::S_IFMT {
        libc::S_IFDIR => EntryKind::Folder,
        libc::S_IFREG => EntryKind::File,
        _ => EntryKind::Other,
    };
    EntryStamp {
        kind,
        writable: info.st_mode & 0o222 != 0,
        executable: Some(info.st_mode & 0o111 != 0),
        stamp: [
            info.st_dev as u64,
            info.st_ino as u64,
            0,
            info.st_size as u64,
            info.st_mtime as u64,
            info.st_mtime_nsec as u64,
            info.st_ctime as u64,
            info.st_ctime_nsec as u64,
            u64::from(info.st_mode),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_copy_of_the_folder_is_closed_on_exec() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Folder::open(dir.path()).unwrap();
        let copy = folder.listing_copy().unwrap();
        let flags = unsafe { libc::fcntl(copy.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0);
        assert_ne!(
            flags & libc::FD_CLOEXEC,
            0,
            "the copy a listing reads is close-on-exec"
        );
    }

    fn crowded_folder() -> (tempfile::TempDir, Folder) {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..600 {
            std::fs::write(dir.path().join(format!("entry-{index}")), b"1").unwrap();
        }
        let folder = Folder::open(dir.path()).unwrap();
        (dir, folder)
    }

    #[test]
    fn a_folder_lists_all_its_names_every_time() {
        let (_dir, folder) = crowded_folder();
        let mut first = folder.names().unwrap();
        let mut second = folder.names().unwrap();
        first.sort();
        second.sort();
        assert_eq!(first.len(), 600);
        assert_eq!(
            first, second,
            "a second listing doesn't start where the first ended"
        );
    }

    #[test]
    fn a_failing_readdir_is_an_error_not_a_short_listing() {
        let (_dir, folder) = crowded_folder();
        let mut listing = folder.listing().unwrap();
        let null = std::fs::File::open("/dev/null").unwrap();
        let under = unsafe { libc::dirfd(listing.0.as_ptr()) };
        assert_eq!(unsafe { libc::dup2(null.as_raw_fd(), under) }, under);
        let mut read = 0;
        let ended = loop {
            match listing.next_name() {
                Ok(Some(_)) => read += 1,
                other => break other,
            }
        };
        assert!(read < 600);
        assert!(
            ended.is_err(),
            "readdir failing part way through surfaces its error, not a listing {read} names short"
        );
    }
}
