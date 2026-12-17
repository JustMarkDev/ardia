use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use crate::posix;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMode {
    DataOnly,
    PreserveMetadata,
}

fn c_os_str(text: &OsStr) -> io::Result<CString> {
    CString::new(text.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

fn owned_fd(fd: libc::c_int) -> io::Result<OwnedFd> {
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

fn check_zero(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn open_path(path: impl AsRef<OsStr>, flags: libc::c_int) -> io::Result<OwnedFd> {
    let path = c_os_str(path.as_ref())?;
    owned_fd(unsafe { libc::open(path.as_ptr(), flags | libc::O_CLOEXEC) })
}

pub fn open_dir(path: impl AsRef<OsStr>) -> io::Result<OwnedFd> {
    open_path(path, libc::O_RDONLY | libc::O_DIRECTORY)
}

pub fn open_dir_no_follow(path: impl AsRef<OsStr>) -> io::Result<OwnedFd> {
    open_path(path, libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW)
}

pub fn open_at(
    dir: impl AsFd,
    name: impl AsRef<OsStr>,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> io::Result<OwnedFd> {
    let name = c_os_str(name.as_ref())?;
    owned_fd(unsafe {
        libc::openat(
            dir.as_fd().as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC,
            libc::c_uint::from(mode),
        )
    })
}

pub fn open_dir_at(dir: impl AsFd, name: impl AsRef<OsStr>) -> io::Result<OwnedFd> {
    open_at(
        dir,
        name,
        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW,
        0,
    )
}

pub fn open_file_at(dir: impl AsFd, name: impl AsRef<OsStr>) -> io::Result<File> {
    open_at(dir, name, libc::O_RDONLY | libc::O_NOFOLLOW, 0).map(File::from)
}

pub fn create_file_excl_at(
    dir: impl AsFd,
    name: impl AsRef<OsStr>,
    mode: libc::mode_t,
) -> io::Result<OwnedFd> {
    open_at(
        dir,
        name,
        libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
        mode,
    )
}

pub fn fstat(fd: impl AsFd) -> io::Result<libc::stat> {
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    check_zero(unsafe { libc::fstat(fd.as_fd().as_raw_fd(), &mut info) }).map(|()| info)
}

pub fn fstat_at(dir: impl AsFd, name: impl AsRef<OsStr>) -> io::Result<libc::stat> {
    let name = c_os_str(name.as_ref())?;
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    check_zero(unsafe {
        libc::fstatat(
            dir.as_fd().as_raw_fd(),
            name.as_ptr(),
            &mut info,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })
    .map(|()| info)
}

pub fn mkdir_at(dir: impl AsFd, name: impl AsRef<OsStr>, mode: libc::mode_t) -> io::Result<()> {
    let name = c_os_str(name.as_ref())?;
    check_zero(unsafe { libc::mkdirat(dir.as_fd().as_raw_fd(), name.as_ptr(), mode) })
}

pub fn unlink_at(dir: impl AsFd, name: impl AsRef<OsStr>) -> io::Result<()> {
    let name = c_os_str(name.as_ref())?;
    check_zero(unsafe { libc::unlinkat(dir.as_fd().as_raw_fd(), name.as_ptr(), 0) })
}

pub fn remove_dir_at(dir: impl AsFd, name: impl AsRef<OsStr>) -> io::Result<()> {
    let name = c_os_str(name.as_ref())?;
    check_zero(unsafe {
        libc::unlinkat(dir.as_fd().as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR)
    })
}

pub fn is_regular(info: &libc::stat) -> bool {
    info.st_mode & libc::S_IFMT == libc::S_IFREG
}

pub fn is_dir(info: &libc::stat) -> bool {
    info.st_mode & libc::S_IFMT == libc::S_IFDIR
}

pub fn is_symlink(info: &libc::stat) -> bool {
    info.st_mode & libc::S_IFMT == libc::S_IFLNK
}

struct DirectoryStream(std::ptr::NonNull<libc::DIR>);

impl Drop for DirectoryStream {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0.as_ptr()) };
    }
}

pub fn read_dir_names_matching(
    dir: impl AsFd,
    limit: usize,
    mut keep: impl FnMut(&OsStr) -> bool,
) -> io::Result<Vec<OsString>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let copy = owned_fd(posix::listing_copy(dir.as_fd().as_raw_fd()))?;
    let stream = unsafe { libc::fdopendir(copy.as_raw_fd()) };
    let stream =
        DirectoryStream(std::ptr::NonNull::new(stream).ok_or_else(io::Error::last_os_error)?);
    let _ = copy.into_raw_fd();
    let mut names = Vec::new();
    while names.len() < limit {
        posix::clear_errno();
        let entry = unsafe { libc::readdir(stream.0.as_ptr()) };
        if entry.is_null() {
            let problem = io::Error::last_os_error();
            if problem.raw_os_error().is_some_and(|code| code != 0) {
                return Err(problem);
            }
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            let entry_name = OsStr::from_bytes(name.to_bytes());
            if keep(entry_name) {
                names.push(entry_name.to_owned());
            }
        }
    }
    Ok(names)
}

pub fn read_dir_names_limited(dir: impl AsFd, limit: usize) -> io::Result<Vec<OsString>> {
    read_dir_names_matching(dir, limit, |_| true)
}

pub fn read_dir_names(dir: impl AsFd) -> io::Result<Vec<OsString>> {
    read_dir_names_limited(dir, usize::MAX)
}

pub fn fchmod(fd: impl AsFd, mode: libc::mode_t) -> io::Result<()> {
    check_zero(unsafe { libc::fchmod(fd.as_fd().as_raw_fd(), mode) })
}

pub fn read_link_at(dir: impl AsFd, name: impl AsRef<OsStr>) -> io::Result<PathBuf> {
    let name = c_os_str(name.as_ref())?;
    let mut size = 256usize;
    loop {
        let mut buffer = vec![0u8; size];
        let read = unsafe {
            libc::readlinkat(
                dir.as_fd().as_raw_fd(),
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
            )
        };
        if read < 0 {
            return Err(io::Error::last_os_error());
        }
        let read = read as usize;
        if read < buffer.len() {
            buffer.truncate(read);
            return Ok(PathBuf::from(OsStr::from_bytes(&buffer)));
        }
        size = size
            .checked_mul(2)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::ENAMETOOLONG))?;
    }
}

pub fn rename_raw(
    from_dir: RawFd,
    from: impl AsRef<OsStr>,
    to_dir: RawFd,
    to: impl AsRef<OsStr>,
) -> io::Result<()> {
    let from = c_os_str(from.as_ref())?;
    let to = c_os_str(to.as_ref())?;
    check_zero(unsafe { libc::renameat(from_dir, from.as_ptr(), to_dir, to.as_ptr()) })
}

pub fn rename_at(
    from_dir: impl AsFd,
    from: impl AsRef<OsStr>,
    to_dir: impl AsFd,
    to: impl AsRef<OsStr>,
) -> io::Result<()> {
    rename_raw(
        from_dir.as_fd().as_raw_fd(),
        from,
        to_dir.as_fd().as_raw_fd(),
        to,
    )
}

#[cfg(target_os = "macos")]
fn rename_excl_cstr(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr) -> io::Result<()> {
    check_zero(unsafe {
        libc::renameatx_np(
            from_dir,
            from.as_ptr(),
            to_dir,
            to.as_ptr(),
            libc::RENAME_EXCL,
        )
    })
}

#[cfg(target_os = "linux")]
fn rename_excl_cstr(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr) -> io::Result<()> {
    check_zero(unsafe {
        libc::renameat2(
            from_dir,
            from.as_ptr(),
            to_dir,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    })
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn rename_excl_cstr(_from_dir: RawFd, _from: &CStr, _to_dir: RawFd, _to: &CStr) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}

pub fn rename_excl_raw(
    from_dir: RawFd,
    from: impl AsRef<OsStr>,
    to_dir: RawFd,
    to: impl AsRef<OsStr>,
) -> io::Result<()> {
    let from = c_os_str(from.as_ref())?;
    let to = c_os_str(to.as_ref())?;
    rename_excl_cstr(from_dir, &from, to_dir, &to)
}

pub fn rename_excl_at(
    from_dir: impl AsFd,
    from: impl AsRef<OsStr>,
    to_dir: impl AsFd,
    to: impl AsRef<OsStr>,
) -> io::Result<()> {
    rename_excl_raw(
        from_dir.as_fd().as_raw_fd(),
        from,
        to_dir.as_fd().as_raw_fd(),
        to,
    )
}

#[cfg(target_os = "macos")]
pub fn directory_path(fd: impl AsFd) -> Option<PathBuf> {
    let mut buffer = vec![0u8; libc::PATH_MAX as usize];
    if unsafe { libc::fcntl(fd.as_fd().as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } != 0 {
        return None;
    }
    let end = buffer.iter().position(|b| *b == 0)?;
    Some(PathBuf::from(OsStr::from_bytes(&buffer[..end])))
}

#[cfg(not(target_os = "macos"))]
pub fn directory_path(fd: impl AsFd) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_fd().as_raw_fd())).ok()
}

#[cfg(target_os = "macos")]
pub fn clone_file_at(
    from: impl AsFd,
    to_dir: impl AsFd,
    to_name: impl AsRef<OsStr>,
) -> io::Result<()> {
    let to_name = c_os_str(to_name.as_ref())?;
    check_zero(unsafe {
        libc::fclonefileat(
            from.as_fd().as_raw_fd(),
            to_dir.as_fd().as_raw_fd(),
            to_name.as_ptr(),
            0,
        )
    })
}

#[cfg(not(target_os = "macos"))]
pub fn clone_file_at(
    _from: impl AsFd,
    _to_dir: impl AsFd,
    _to_name: impl AsRef<OsStr>,
) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::ENOTSUP))
}

#[cfg(target_os = "macos")]
pub fn copy_fd(from: impl AsFd, to: impl AsFd, mode: CopyMode) -> io::Result<()> {
    let from_fd = from.as_fd().as_raw_fd();
    if unsafe { libc::lseek(from_fd, 0, libc::SEEK_SET) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let flags = match mode {
        CopyMode::DataOnly => libc::COPYFILE_DATA,
        CopyMode::PreserveMetadata => {
            libc::COPYFILE_DATA | libc::COPYFILE_STAT | libc::COPYFILE_XATTR
        }
    };
    check_zero(unsafe {
        libc::fcopyfile(from_fd, to.as_fd().as_raw_fd(), std::ptr::null_mut(), flags)
    })
}

#[cfg(not(target_os = "macos"))]
pub fn copy_fd(from: impl AsFd, to: impl AsFd, mode: CopyMode) -> io::Result<()> {
    let from_fd = from.as_fd().as_raw_fd();
    let to_fd = to.as_fd().as_raw_fd();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut offset: libc::off_t = 0;
    loop {
        let read =
            unsafe { libc::pread(from_fd, buffer.as_mut_ptr().cast(), buffer.len(), offset) };
        if read < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if read == 0 {
            break;
        }
        let count = read as usize;
        let mut written = 0;
        while written < count {
            let n = unsafe {
                libc::write(
                    to_fd,
                    buffer[written..count].as_ptr().cast(),
                    count - written,
                )
            };
            if n < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "short write"));
            }
            written += n as usize;
        }
        offset = offset
            .checked_add(read as libc::off_t)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
    }
    if mode == CopyMode::PreserveMetadata
        && let Ok(info) = fstat(from.as_fd())
    {
        let _ = unsafe { libc::fchmod(to_fd, info.st_mode & 0o777) };
    }
    Ok(())
}

pub fn copy_file_at(
    from: impl AsFd,
    to_dir: impl AsFd,
    to_name: impl AsRef<OsStr>,
    mode: CopyMode,
) -> io::Result<()> {
    let to_name = to_name.as_ref();
    let to = create_file_excl_at(to_dir.as_fd(), to_name, 0o600)?;
    if let Err(err) = copy_fd(from, &to, mode) {
        drop(to);
        let _ = unlink_at(to_dir.as_fd(), to_name);
        return Err(err);
    }
    Ok(())
}

pub fn clone_or_copy_at(
    from: impl AsFd,
    to_dir: impl AsFd,
    to_name: impl AsRef<OsStr>,
) -> io::Result<()> {
    let to_name = to_name.as_ref();
    match clone_file_at(from.as_fd(), to_dir.as_fd(), to_name) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Err(err),
        Err(_) => copy_file_at(from, to_dir, to_name, CopyMode::DataOnly),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_excl_at_moves_to_fresh_name_and_refuses_existing_without_clobbering() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("src.txt"), b"alpha").unwrap();
        std::fs::write(dir.path().join("existing.txt"), b"keep").unwrap();
        let folder = open_dir(dir.path()).unwrap();

        let err = rename_excl_at(&folder, "src.txt", &folder, "existing.txt").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(
            std::fs::read(dir.path().join("existing.txt")).unwrap(),
            b"keep"
        );
        assert_eq!(std::fs::read(dir.path().join("src.txt")).unwrap(), b"alpha");

        rename_excl_at(&folder, "src.txt", &folder, "fresh.txt").unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("fresh.txt")).unwrap(),
            b"alpha"
        );
        assert!(!dir.path().join("src.txt").exists());
    }

    #[test]
    fn directory_path_resolves_open_directory_and_tracks_renames() {
        let dir = tempfile::tempdir().unwrap();
        let before = dir.path().join("before");
        let after = dir.path().join("after");
        std::fs::create_dir(&before).unwrap();
        let fd = open_dir(&before).unwrap();
        assert_eq!(directory_path(&fd), Some(before.canonicalize().unwrap()));
        std::fs::rename(&before, &after).unwrap();
        assert_eq!(directory_path(&fd), Some(after.canonicalize().unwrap()));
    }

    #[test]
    fn clone_or_copy_and_copy_file_at_create_exclusively_without_clobbering() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("source.bin"), b"payload-123").unwrap();
        let folder = open_dir(dir.path()).unwrap();
        let src = open_file_at(&folder, "source.bin").unwrap();

        clone_or_copy_at(&src, &folder, "cloned.bin").unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("cloned.bin")).unwrap(),
            b"payload-123"
        );
        let err = clone_or_copy_at(&src, &folder, "cloned.bin").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);

        copy_file_at(&src, &folder, "copied.bin", CopyMode::PreserveMetadata).unwrap();
        assert_eq!(
            std::fs::read(dir.path().join("copied.bin")).unwrap(),
            b"payload-123"
        );
        let err = copy_file_at(&src, &folder, "copied.bin", CopyMode::DataOnly).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn fd_relative_dir_and_file_ops_handle_create_stat_list_and_remove() {
        let dir = tempfile::tempdir().unwrap();
        let root = open_dir(dir.path()).unwrap();
        mkdir_at(&root, "sub", 0o700).unwrap();
        let sub = open_dir_at(&root, "sub").unwrap();
        assert!(is_dir(&fstat(&sub).unwrap()));

        let created = create_file_excl_at(&sub, "item", 0o600).unwrap();
        drop(created);
        assert_eq!(
            create_file_excl_at(&sub, "item", 0o600).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(is_regular(&fstat_at(&sub, "item").unwrap()));
        assert_eq!(read_dir_names(&sub).unwrap(), vec![OsString::from("item")]);

        unlink_at(&sub, "item").unwrap();
        assert!(read_dir_names(&sub).unwrap().is_empty());
        drop(sub);
        remove_dir_at(&root, "sub").unwrap();
        assert_eq!(
            fstat_at(&root, "sub").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn limited_and_matching_dir_reads_rename_read_link_and_fchmod_work() {
        let dir = tempfile::tempdir().unwrap();
        let root = open_dir(dir.path()).unwrap();
        for name in ["a.json", "b.txt", "c.json", "d.json"] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        assert!(read_dir_names_limited(&root, 0).unwrap().is_empty());
        assert_eq!(read_dir_names_limited(&root, 2).unwrap().len(), 2);
        let mut jsons = read_dir_names_matching(&root, 2, |name| {
            name.to_str().is_some_and(|s| s.ends_with(".json"))
        })
        .unwrap();
        assert_eq!(jsons.len(), 2);
        jsons.sort();
        assert!(jsons.iter().all(|n| n.to_string_lossy().ends_with(".json")));

        rename_at(&root, "b.txt", &root, "a.json").unwrap();
        assert_eq!(
            fstat_at(&root, "b.txt").unwrap_err().kind(),
            io::ErrorKind::NotFound
        );

        let target = format!("private/{}", "segment/".repeat(40));
        std::os::unix::fs::symlink(&target, dir.path().join("alias")).unwrap();
        assert_eq!(
            read_link_at(&root, "alias").unwrap(),
            PathBuf::from(&target)
        );

        mkdir_at(&root, "priv", 0o755).unwrap();
        let priv_fd = open_dir_at(&root, "priv").unwrap();
        fchmod(&priv_fd, 0o700).unwrap();
        assert_eq!(fstat(&priv_fd).unwrap().st_mode & 0o777, 0o700);
    }
}
