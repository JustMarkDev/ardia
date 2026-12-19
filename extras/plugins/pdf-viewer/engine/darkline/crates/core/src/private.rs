//! Files only this user can reach (security audit H-5, H-6): folders made 0700 and
//! checked to be this user's own, files created new (never over something already there, a
//! symlink planted at the name included) with 0600, under random names. On Windows the
//! per-user folders these go in (`%LOCALAPPDATA%`, `%TEMP%`) are already this user's, and a
//! file is created new there just the same.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// 16 random hex digits, for a file name no one can guess ahead.
pub fn token() -> io::Result<String> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(format!("no random numbers: {e}")))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Make `dir` (and any missing parents) this user's only: 0700, owned by this user and not a
/// symlink, or refused, so nothing another user made or planted there is used.
pub fn dir(dir: &Path) -> io::Result<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let m = std::fs::symlink_metadata(dir)?;
        // SAFETY: geteuid can't fail.
        #[allow(unsafe_code)]
        let me = unsafe { libc::geteuid() };
        if !m.is_dir() || m.uid() != me {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{} isn't a folder of this user's own", dir.display())));
        }
        if m.mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

/// Create `path` new, readable and writable by this user only. Fails if anything is there, a
/// symlink included, so nothing is ever written through one.
pub fn create(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

/// Create `path` new, readable and writable by this user only. A spill file is written, then
/// read back at offsets, so unlike `create` its descriptor must be opened for reading too (a
/// write-only one answers every read with `EBADF`). Fails if anything is there, as `create`.
pub fn create_rw(path: &Path) -> io::Result<File> {
    let mut o = OpenOptions::new();
    o.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    // Windows: temporary (kept in the cache, not written through) and deleted when the last
    // handle closes, a crash included.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, 0x0400_0100);
    o.open(path)
}

/// A new file named `{prefix}{random}{suffix}` in `dir`, made by `make`, retried when the random
/// name is already taken.
fn named_in(dir: &Path, prefix: &str, suffix: &str, make: fn(&Path) -> io::Result<File>) -> io::Result<(PathBuf, File)> {
    let mut last = None;
    for _ in 0..16 {
        let p = dir.join(format!("{prefix}{}{suffix}", token()?));
        match make(&p) {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists)))
}

/// A new file in `dir` named `{prefix}{random}{suffix}`, made by `create`.
pub fn create_in(dir: &Path, prefix: &str, suffix: &str) -> io::Result<(PathBuf, File)> {
    named_in(dir, prefix, suffix, create)
}

/// A new file in `dir` named `{prefix}{random}{suffix}`, made by `create_rw`.
pub fn create_rw_in(dir: &Path, prefix: &str, suffix: &str) -> io::Result<(PathBuf, File)> {
    named_in(dir, prefix, suffix, create_rw)
}

/// Write `bytes` to `dest` (in a folder of this user's own) through a new temporary file
/// beside it, renamed over it: readers see the old file or the new one.
pub fn write(dest: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (tmp, f) = create_in(dir, &format!(".{name}."), ".tmp")?;
    // Closed before the rename, as `durable::write` does, so no handle still names the temporary file.
    let r = {
        let mut f = f;
        f.write_all(bytes).and_then(|_| f.sync_all())
    }
    .and_then(|_| std::fs::rename(&tmp, dest));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}
