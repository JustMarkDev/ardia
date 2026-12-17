use std::ffi::CString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{Held, refused_input};

pub struct Dir(OwnedFd);

fn c_name(name: &str) -> io::Result<CString> {
    if !super::plain_name(name) {
        return Err(refused_input("not a plain name"));
    }
    CString::new(name).map_err(|_| refused_input("not a plain name"))
}

fn owned(fd: libc::c_int) -> io::Result<OwnedFd> {
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

fn names_a_link(problem: &io::Error) -> bool {
    matches!(problem.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR))
}

pub fn stamp_of(meta: &std::fs::Metadata) -> String {
    format!(
        "{}:{}:{:o}:{}:{}.{}:{}.{}",
        meta.dev(),
        meta.ino(),
        meta.mode(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec()
    )
}

impl Dir {
    pub fn open(path: &Path) -> io::Result<Dir> {
        let name = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| refused_input("not a folder path"))?;
        owned(unsafe {
            libc::open(
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        })
        .map(Dir)
    }

    pub fn sub(&self, name: &str) -> io::Result<Option<Dir>> {
        let c = c_name(name)?;
        match owned(unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                c.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        }) {
            Ok(fd) => Ok(Some(Dir(fd))),
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(problem) if names_a_link(&problem) => Err(refused_input("not a plain folder")),
            Err(problem) => Err(problem),
        }
    }

    pub fn make_sub(&self, name: &str) -> io::Result<()> {
        let c = c_name(name)?;
        if unsafe { libc::mkdirat(self.0.as_raw_fd(), c.as_ptr(), 0o755) } == 0 {
            return Ok(());
        }
        let problem = io::Error::last_os_error();
        if problem.kind() == io::ErrorKind::AlreadyExists {
            Ok(())
        } else {
            Err(problem)
        }
    }

    pub fn file(&self, name: &str) -> io::Result<Option<File>> {
        let c = c_name(name)?;
        let fd = match owned(unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                c.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        }) {
            Ok(fd) => fd,
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(problem) if names_a_link(&problem) => {
                return Err(refused_input("not a plain file"));
            }
            Err(problem) => return Err(problem),
        };
        let file = File::from(fd);
        if !file.metadata()?.is_file() {
            return Err(refused_input("not a plain file"));
        }
        Ok(Some(file))
    }

    pub fn stamp(&self) -> io::Result<String> {
        File::from(self.0.try_clone()?)
            .metadata()
            .map(|meta| stamp_of(&meta))
    }

    pub fn identity(&self) -> io::Result<(u64, u64)> {
        File::from(self.0.try_clone()?)
            .metadata()
            .map(|meta| (meta.dev(), meta.ino()))
    }

    pub fn lock_shared(&self, name: &str) -> io::Result<Option<Held>> {
        let c = c_name(name)?;
        let fd = owned(unsafe {
            libc::openat(
                self.0.as_raw_fd(),
                c.as_ptr(),
                libc::O_RDWR
                    | libc::O_CREAT
                    | libc::O_NOFOLLOW
                    | libc::O_CLOEXEC
                    | libc::O_NONBLOCK,
                0o644 as libc::c_uint,
            )
        })
        .map_err(|problem| {
            if names_a_link(&problem) {
                refused_input("not a plain file")
            } else {
                problem
            }
        })?;
        let file = File::from(fd);
        if !file.metadata()?.is_file() {
            return Err(refused_input("not a plain file"));
        }
        super::try_shared(file)
    }

    pub fn write_atomic(&self, name: &str, temp: &str, bytes: &[u8]) -> io::Result<()> {
        let target = c_name(name)?;
        let staged = c_name(temp)?;
        let dir = self.0.as_raw_fd();
        let fd = owned(unsafe {
            libc::openat(
                dir,
                staged.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o644 as libc::c_uint,
            )
        })?;
        let mut file = File::from(fd);
        let wrote = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let placed = wrote.and_then(|()| {
            if unsafe { libc::renameat(dir, staged.as_ptr(), dir, target.as_ptr()) } == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
        if placed.is_err() {
            unsafe { libc::unlinkat(dir, staged.as_ptr(), 0) };
        }
        placed
    }
}
