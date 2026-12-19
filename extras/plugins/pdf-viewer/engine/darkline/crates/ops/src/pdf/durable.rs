//! Replacing a file so that a crash or a kill at any moment leaves the old file or the new one,
//! never a mix: the new bytes go to a temporary file in
//! the same folder, are synced, checked by the caller, then renamed over the old file, and the
//! folder is synced so the rename itself survives a power cut.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// A temporary file's name beside `dest`: hidden, this process's, and random, so no one can
/// plant anything at it ahead. Write to it only through `create_beside` (or a save, which
/// renames over it): a name alone isn't a file made new.
pub fn temp_beside(dest: &Path, what: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "out".into());
    let token = reader_core::private::token().unwrap_or_else(|_| format!("n{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    dir.join(format!(".{name}.{what}-{}-{token}.tmp", std::process::id()))
}

/// A new temporary file beside `dest` (named as `temp_beside`), this user's only (0600) until
/// `replace` gives it `dest`'s permissions: created new, so a symlink or file planted at the
/// name is never written through.
pub fn create_beside(dest: &Path, what: &str) -> io::Result<(PathBuf, File)> {
    let mut last = None;
    for _ in 0..16 {
        let tmp = temp_beside(dest, what);
        match reader_core::private::create(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists)))
}

/// Remove what saves of `dest` killed partway left beside it: `temp_beside` files whose process
/// is gone (older than ten minutes where that can't be asked).
pub fn sweep(dest: &Path) {
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Some(name) = dest.file_name().map(|n| format!(".{}.", n.to_string_lossy())) else { return };
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let f = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = f.strip_prefix(&name).and_then(|r| r.strip_suffix(".tmp")) else { continue };
        let pid = rest.rsplit('-').nth(1).and_then(|p| p.parse::<u32>().ok());
        let stale = match pid {
            Some(p) if p == std::process::id() => false,
            #[cfg(unix)]
            Some(p) => {
                // SAFETY: signal 0 only asks whether the process exists.
                #[allow(unsafe_code)]
                let r = unsafe { libc::kill(p as libc::pid_t, 0) };
                r != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            }
            _ => e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 600),
        };
        if stale {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Make `tmp` (written and synced, in `dest`'s folder) the file at `dest`. It takes `dest`'s
/// permissions and extended attributes (Finder tags and labels on macOS), replaces it in one
/// rename, and the folder is synced. On failure `dest` is as it was and `tmp` is left for the
/// caller to remove.
///
/// Nothing follows a symlink: both files are opened with `O_NOFOLLOW` and changed through
/// those handles (`fchmod`, `fsetxattr`), so a symlink swapped in at `tmp` fails rather than
/// redirect the change. A `dest` that is a symlink is replaced by the file (as `rename` does),
/// which keeps its own 0600 rather than take the link target's permissions; a new `dest` gets
/// what a file created there would (0666 less the umask).
///
/// On Windows a file `dest` is replaced with `ReplaceFileW`, which keeps its ACL, attributes and
/// alternate streams (its Zone identifier, the Mark of the Web), as Office's saves do; if that
/// refuses, the steps below.
pub fn replace(tmp: &Path, dest: &Path) -> io::Result<()> {
    #[cfg(windows)]
    if std::fs::symlink_metadata(dest).is_ok_and(|m| m.is_file()) && open_nofollow(tmp).is_ok() && windows::replace_file(tmp, dest).is_ok() {
        // Flushed as a rename with write-through is (best effort: a read-only file can't be).
        let _ = std::fs::OpenOptions::new().write(true).open(dest).and_then(|f| f.sync_all());
        return Ok(());
    }
    let f = open_nofollow(tmp)?;
    match std::fs::symlink_metadata(dest) {
        Ok(m) if m.is_file() => {
            f.set_permissions(m.permissions())?;
            if let Ok(from) = open_nofollow(dest) {
                copy_xattrs(&from, &f);
            }
        }
        // A symlink (or anything not a file): what it points at isn't ours to copy.
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => set_default_mode(&f)?,
        Err(e) => return Err(e),
    }
    drop(f);
    rename(tmp, dest)?;
    sync_dir(dest)
}

/// Atomically publish `tmp` (written and synced in `dest`'s folder) at `dest` ONLY if `dest`
/// does not already exist (T11-002: prevents concurrent copy saves from overwriting a file created
/// after an existence check). On `AlreadyExists`, `dest` is untouched and `tmp` is left for the
/// caller to remove.
pub fn publish_new(tmp: &Path, dest: &Path) -> io::Result<()> {
    let f = open_nofollow(tmp)?;
    set_default_mode(&f)?;
    drop(f);
    #[cfg(windows)]
    {
        windows::move_file_new(tmp, dest)?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        // POSIX hard_link is atomic and fails with EEXIST if any file or symlink exists at dest.
        match std::fs::hard_link(tmp, dest) {
            Ok(()) => {
                let _ = std::fs::remove_file(tmp);
                sync_dir(dest)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(e) => {
                // Filesystems without hard links (e.g. FAT/exFAT): fall back to O_CREAT|O_EXCL.
                let Ok(mut src) = open_nofollow(tmp) else { return Err(e) };
                let mut dst = std::fs::File::create_new(dest)?;
                if let Err(copy_err) = io::copy(&mut src, &mut dst).and_then(|_| dst.sync_all()) {
                    drop(dst);
                    let _ = std::fs::remove_file(dest);
                    return Err(copy_err);
                }
                drop(dst);
                let _ = std::fs::remove_file(tmp);
                sync_dir(dest)
            }
        }
    }
}

/// Open `path` to read, refusing a symlink (and, on Unix, not waiting on a FIFO).
fn open_nofollow(path: &Path) -> io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut o, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let f = o.open(path)?;
    if !f.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{} isn't a file", path.display())));
    }
    Ok(f)
}

/// The permissions a file created by this process gets: 0666 less the umask.
#[cfg(unix)]
fn set_default_mode(f: &File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let mask = *MASK.get_or_init(|| {
        // umask can only be read by setting it: set the strictest while asking, so a file made
        // by another thread meanwhile is only ever more private, never less.
        // SAFETY: umask can't fail.
        #[allow(unsafe_code)]
        unsafe {
            let old = libc::umask(0o077);
            libc::umask(old);
            old as u32
        }
    });
    f.set_permissions(std::fs::Permissions::from_mode(0o666 & !mask))
}

#[cfg(not(unix))]
fn set_default_mode(_: &File) -> io::Result<()> {
    Ok(())
}

/// `std::fs::rename`; on Windows with write-through, so the rename is on disk when it returns
/// (Windows' counterpart of syncing the folder).
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return windows::move_file(from, to);
    #[cfg(not(windows))]
    std::fs::rename(from, to)
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW, REPLACEFILE_IGNORE_ACL_ERRORS, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW,
    };

    /// `path` as a NUL-terminated wide string for the raw Win32 calls below. `std`'s file calls
    /// prefix a path over MAX_PATH (260) with `\\?\` themselves; these must, or a file that
    /// `create_beside` made just fine is "not found" to the rename that has to move it.
    fn wide(path: &Path) -> Vec<u16> {
        let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let mut u: Vec<u16> = abs.as_os_str().encode_wide().collect();
        // A verbatim path skips the translation every other Win32 call does, so a `/` (which no
        // file name may hold anyway) has to become a `\` here.
        for c in &mut u {
            if *c == u16::from(b'/') {
                *c = u16::from(b'\\');
            }
        }
        let head = &u[..u.len().min(4)];
        let two = [u16::from(b'\\'); 2];
        let mut out = Vec::with_capacity(u.len() + 8);
        if head.starts_with(&two) && matches!(head.get(2), Some(&c) if c == u16::from(b'?') || c == u16::from(b'.')) {
            out = u;
        } else if head.starts_with(&two) {
            out.extend("\\\\?\\UNC\\".encode_utf16());
            out.extend_from_slice(&u[2..]);
        } else {
            out.extend("\\\\?\\".encode_utf16());
            out.extend_from_slice(&u);
        }
        out.push(0);
        out
    }

    pub fn replace_file(tmp: &Path, dest: &Path) -> io::Result<()> {
        let (t, d) = (wide(tmp), wide(dest));
        // SAFETY: NUL-terminated wide paths that outlive the call; no backup file, no reserved arguments.
        let ok = unsafe {
            ReplaceFileW(d.as_ptr(), t.as_ptr(), std::ptr::null(), REPLACEFILE_IGNORE_MERGE_ERRORS | REPLACEFILE_IGNORE_ACL_ERRORS, std::ptr::null(), std::ptr::null())
        };
        if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    pub fn move_file(from: &Path, to: &Path) -> io::Result<()> {
        let (f, t) = (wide(from), wide(to));
        // SAFETY: NUL-terminated wide paths that outlive the call.
        let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
        if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    /// Atomic no-replace move (omits `MOVEFILE_REPLACE_EXISTING`): fails with `AlreadyExists`
    /// if `to` already exists (T11-002).
    pub fn move_file_new(from: &Path, to: &Path) -> io::Result<()> {
        let (f, t) = (wide(from), wide(to));
        // SAFETY: NUL-terminated wide paths that outlive the call.
        let ok = unsafe { MoveFileExW(f.as_ptr(), t.as_ptr(), MOVEFILE_WRITE_THROUGH) };
        if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }
}

/// Sync the folder `path` is in, so a file made or renamed there stays after a power cut.
/// (`File::sync_all` is `F_FULLFSYNC` on macOS, so the drive's cache is flushed too.)
pub fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        match File::open(dir).and_then(|d| d.sync_all()) {
            // Some file systems can't sync a folder (and macOS can't F_FULLFSYNC one): the
            // rename is as durable as they make it.
            Err(e) if matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput | io::ErrorKind::PermissionDenied) => Ok(()),
            r => r,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Write `bytes` to `dest` atomically (temporary file, synced, renamed, folder synced),
/// readable by this user only.
pub fn write(dest: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let (tmp, mut f) = create_beside(dest, "w")?;
    let r = (|| {
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        rename(&tmp, dest)?;
        sync_dir(dest)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Extended attributes, best effort, from one open file to another (no path is looked up
/// again): an attribute the target can't take (a security label) is skipped.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
fn copy_xattrs(from: &File, to: &File) {
    use std::ffi::CString;
    use std::os::fd::AsRawFd;
    let (f, t) = (from.as_raw_fd(), to.as_raw_fd());
    // SAFETY: every buffer passed is valid for the length given; the descriptors are open.
    unsafe {
        #[cfg(target_os = "macos")]
        let list = |buf: *mut libc::c_char, n: usize| libc::flistxattr(f, buf, n, 0);
        #[cfg(target_os = "linux")]
        let list = |buf: *mut libc::c_char, n: usize| libc::flistxattr(f, buf, n);
        let n = list(std::ptr::null_mut(), 0);
        if n <= 0 {
            return;
        }
        let mut names = vec![0u8; n as usize];
        let n = list(names.as_mut_ptr().cast(), names.len());
        if n <= 0 {
            return;
        }
        names.truncate(n as usize);
        for name in names.split(|b| *b == 0).filter(|n| !n.is_empty()) {
            let Ok(name) = CString::new(name) else { continue };
            #[cfg(target_os = "macos")]
            let get = |buf: *mut libc::c_void, n: usize| libc::fgetxattr(f, name.as_ptr(), buf, n, 0, 0);
            #[cfg(target_os = "linux")]
            let get = |buf: *mut libc::c_void, n: usize| libc::fgetxattr(f, name.as_ptr(), buf, n);
            let size = get(std::ptr::null_mut(), 0);
            if size < 0 {
                continue;
            }
            let mut value = vec![0u8; size as usize];
            let size = get(value.as_mut_ptr().cast(), value.len());
            if size < 0 {
                continue;
            }
            #[cfg(target_os = "macos")]
            libc::fsetxattr(t, name.as_ptr(), value.as_ptr().cast(), size as usize, 0, 0);
            #[cfg(target_os = "linux")]
            libc::fsetxattr(t, name.as_ptr(), value.as_ptr().cast(), size as usize, 0);
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn copy_xattrs(_: &File, _: &File) {}
