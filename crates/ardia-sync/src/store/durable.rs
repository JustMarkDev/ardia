use std::io;
use std::path::{Path, PathBuf};

#[cfg(unix)]
#[path = "durable/unix.rs"]
mod platform;
#[cfg(not(unix))]
#[path = "durable/non_unix.rs"]
mod platform;

#[cfg(windows)]
#[path = "durable/windows.rs"]
mod flush;
#[cfg(not(windows))]
#[path = "durable/flush_folder.rs"]
mod flush;

#[cfg(target_os = "macos")]
#[path = "durable/macos.rs"]
mod sync;
#[cfg(not(target_os = "macos"))]
#[path = "durable/sync_all.rs"]
mod sync;

use flush::{flush_dir, open_to_flush};
use sync::full_fsync;

pub trait Durable: Send + Sync {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;
    fn read_regular(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.read(path)
    }
    fn read_cap(&self) -> u64 {
        MAX_READ
    }
    fn read_up_to(&self, path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
        let bytes = self.read(path)?;
        match bytes {
            Some(bytes) if bytes.len() as u64 > cap => Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!(
                    "{} is {} bytes, over the {cap} a sync file may be",
                    path.display(),
                    bytes.len()
                ),
            )),
            other => Ok(other),
        }
    }
    fn present(&self, path: &Path) -> io::Result<bool> {
        match self.read_up_to(path, 0) {
            Ok(found) => Ok(found.is_some()),
            Err(problem) if too_large(&problem) => Ok(true),
            Err(problem) => Err(problem),
        }
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<String>>;
    fn exists(&self, path: &Path) -> bool;
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    fn fsync(&self, path: &Path) -> io::Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn fsync_dir(&self, dir: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    fn remove_dir_all(&self, path: &Path) -> io::Result<()>;
    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>>;
    fn ubiquitous(&self, dir: &Path) -> bool;
}

pub fn tmp_name(name: &str) -> String {
    format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Barrier {
    Strong,
    Weak,
}

pub fn flush_dir_barrier(fs: &dyn Durable, dir: &Path) -> io::Result<Barrier> {
    match fs.fsync_dir(dir) {
        Ok(()) => Ok(Barrier::Strong),
        Err(problem) if unsupported(&problem) => Ok(Barrier::Weak),
        Err(problem) => Err(problem),
    }
}

pub fn write_atomic(fs: &dyn Durable, dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs.create_dir(dir)?;
    let temp = dir.join(tmp_name(name));
    fs.write_tmp(&temp, bytes)?;
    fs.fsync(&temp)?;
    fs.rename(&temp, &dir.join(name))?;
    flush_dir_barrier(fs, dir).map(|_| ())
}

pub struct WriteFailure {
    pub visible: bool,
    pub problem: io::Error,
}

pub fn write_visible(
    fs: &dyn Durable,
    dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<Barrier, WriteFailure> {
    let hidden = |problem| WriteFailure {
        visible: false,
        problem,
    };
    fs.create_dir(dir).map_err(hidden)?;
    let temp = dir.join(tmp_name(name));
    fs.write_tmp(&temp, bytes).map_err(hidden)?;
    fs.fsync(&temp).map_err(hidden)?;
    fs.rename(&temp, &dir.join(name)).map_err(hidden)?;
    flush_dir_barrier(fs, dir).map_err(|problem| WriteFailure {
        visible: true,
        problem,
    })
}

pub struct RealFs;

pub const MAX_READ: u64 = 2_147_483_648;
pub const MAX_WRITE: u64 = 1_073_741_824;
pub const MAX_LOADED_STATE: u64 = 268_435_456;
const _: () = assert!(MAX_LOADED_STATE < MAX_WRITE);

pub fn too_large(problem: &io::Error) -> bool {
    problem.kind() == io::ErrorKind::FileTooLarge
}

fn not_a_file(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{} isn't a regular file", path.display()),
    )
}

fn open_any(path: &Path) -> io::Result<Option<(std::fs::File, u64)>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(problem) => return Err(problem),
    };
    let meta = file.metadata()?;
    let declared = if meta.is_file() { meta.len() } else { 0 };
    Ok(Some((file, declared)))
}

fn open_regular(path: &Path) -> io::Result<Option<(std::fs::File, u64)>> {
    let file = match platform::open_without_following(path) {
        Ok(file) => file,
        Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(problem) => return Err(problem),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(not_a_file(path));
    }
    Ok(Some((file, meta.len())))
}

fn read_open(file: std::fs::File, declared: u64, cap: u64, path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read;
    if declared > cap {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!(
                "{} is {declared} bytes, over the {cap} a sync file may be",
                path.display()
            ),
        ));
    }
    let mut bytes = Vec::with_capacity(declared as usize);
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!(
                "{} grew past the {cap} bytes a sync file may be while it was read",
                path.display()
            ),
        ));
    }
    Ok(bytes)
}

pub fn read_capped(path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
    match open_any(path)? {
        Some((file, declared)) => read_open(file, declared, cap, path).map(Some),
        None => Ok(None),
    }
}

pub fn read_regular_capped(path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
    match open_regular(path)? {
        Some((file, declared)) => read_open(file, declared, cap, path).map(Some),
        None => Ok(None),
    }
}

pub fn unsupported(problem: &io::Error) -> bool {
    problem.kind() == io::ErrorKind::Unsupported
}

pub fn full_flush_may_fall_back(errno: i32) -> bool {
    errno == libc::ENOTSUP || errno == libc::EINVAL || errno == libc::ENOTTY
}

fn not_supported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "this disk can't flush that")
}

struct FileLock {
    file: std::fs::File,
}

impl FileLock {
    fn acquire(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "another Ardia holds this sync store",
            )),
            Err(std::fs::TryLockError::Error(problem)) => Err(problem),
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

impl Durable for RealFs {
    fn read(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        read_capped(path, self.read_cap())
    }

    fn read_regular(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        read_regular_capped(path, self.read_cap())
    }

    fn read_up_to(&self, path: &Path, cap: u64) -> io::Result<Option<Vec<u8>>> {
        read_capped(path, cap.min(self.read_cap()))
    }

    fn present(&self, path: &Path) -> io::Result<bool> {
        match std::fs::symlink_metadata(path) {
            Ok(_) => Ok(true),
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(problem) => Err(problem),
        }
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(problem) => return Err(problem),
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        Ok(names)
    }

    fn exists(&self, path: &Path) -> bool {
        match std::fs::symlink_metadata(path) {
            Ok(_) => true,
            Err(problem) => problem.kind() != io::ErrorKind::NotFound,
        }
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }

    fn write_tmp(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        std::fs::write(path, bytes)
    }

    fn fsync(&self, path: &Path) -> io::Result<()> {
        full_fsync(&open_to_flush(path)?)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn fsync_dir(&self, dir: &Path) -> io::Result<()> {
        flush_dir(dir)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_file(path) {
            Err(problem) if problem.kind() != io::ErrorKind::NotFound => Err(problem),
            _ => Ok(()),
        }
    }

    fn remove_dir_all(&self, path: &Path) -> io::Result<()> {
        match std::fs::remove_dir_all(path) {
            Err(problem) if problem.kind() != io::ErrorKind::NotFound => Err(problem),
            _ => Ok(()),
        }
    }

    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
        Ok(Box::new(FileLock::acquire(path)?))
    }

    fn ubiquitous(&self, dir: &Path) -> bool {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        in_icloud(dir, home.as_deref())
    }
}

pub fn in_icloud(dir: &Path, home: Option<&Path>) -> bool {
    let text = dir.to_string_lossy();
    if text.contains("/Library/Mobile Documents/") || text.contains("com~apple~CloudDocs") {
        return true;
    }
    home.is_some_and(|home| dir.starts_with(home.join("Library/Mobile Documents")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_filesystem_writes_atomically_and_lists_sorted() {
        let dir = tempfile::tempdir().unwrap();
        let fs = RealFs;
        let at = dir.path().join("sync");
        write_atomic(&fs, &at, "b", b"two").unwrap();
        write_atomic(&fs, &at, "a", b"one").unwrap();
        assert_eq!(fs.read(&at.join("a")).unwrap().unwrap(), b"one");
        assert_eq!(fs.list(&at).unwrap(), vec!["a", "b"]);
        assert!(fs.read(&at.join("c")).unwrap().is_none());
        fs.remove(&at.join("c")).unwrap();
    }

    #[test]
    fn a_second_lock_on_the_same_store_is_refused_until_the_first_drops() {
        let dir = tempfile::tempdir().unwrap();
        let fs = RealFs;
        let path = dir.path().join("sync/LOCK");
        let first = fs.lock(&path).unwrap();
        assert_eq!(
            fs.lock(&path).err().map(|e| e.kind()),
            Some(io::ErrorKind::WouldBlock)
        );
        drop(first);
        assert!(fs.lock(&path).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn an_inherited_lock_descriptor_does_not_hold_the_store_after_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sync/LOCK");
        let first = FileLock::acquire(&path).unwrap();
        let inherited = first.file.try_clone().unwrap();
        assert_eq!(
            RealFs.lock(&path).err().map(|problem| problem.kind()),
            Some(io::ErrorKind::WouldBlock)
        );
        drop(first);
        let reopened = RealFs.lock(&path);
        drop(inherited);
        assert!(reopened.is_ok());
    }

    #[test]
    fn data_dirs_in_icloud_drive_are_recognised() {
        let home = Path::new("/Users/me");
        assert!(in_icloud(
            Path::new("/Users/me/Library/Mobile Documents/com~apple~CloudDocs/Ardia"),
            Some(home)
        ));
        assert!(!in_icloud(
            Path::new("/Users/me/Library/Application Support/Ardia"),
            Some(home)
        ));
    }

    #[test]
    fn a_read_refuses_a_file_over_its_cap_before_reading_it() {
        let at = tempfile::tempdir().unwrap();
        let huge = at.path().join("sync-state.nns");
        ardia_fs::sparse_files::grow(&std::fs::File::create(&huge).unwrap(), 1 << 40).unwrap();
        let started = std::time::Instant::now();
        let read = RealFs.read(&huge);
        assert!(read.as_ref().is_err_and(too_large), "{read:?}");
        let strict = RealFs.read_regular(&huge);
        assert!(strict.as_ref().is_err_and(too_large), "{strict:?}");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(std::fs::metadata(&huge).unwrap().len(), 1 << 40);
    }

    #[test]
    fn a_read_stops_at_its_cap_when_the_file_grows_after_it_was_measured() {
        use std::io::Write;
        let at = tempfile::tempdir().unwrap();
        let path = at.path().join("sync-state.nns");
        std::fs::write(&path, b"state").unwrap();
        let (file, declared) = open_regular(&path).unwrap().unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(&[b'x'; 100])
            .unwrap();
        let read = read_open(file, declared, 16, &path);
        assert!(read.as_ref().is_err_and(too_large), "{read:?}");
        assert_eq!(read_capped(&path, 1024).unwrap().unwrap().len(), 105);
    }

    #[cfg(unix)]
    #[test]
    fn a_regular_read_takes_only_regular_files_and_never_waits_on_a_fifo() {
        let at = tempfile::tempdir().unwrap();
        let fifo = at.path().join("sync-state.nns");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let (sender, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(RealFs.read_regular(&fifo).is_err());
        });
        assert!(
            answer
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("the read waited on a FIFO")
        );
        let target = at.path().join("elsewhere");
        std::fs::write(&target, b"not the profile's").unwrap();
        let link = at.path().join("sync.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(RealFs.read_regular(&link).is_err(), "a link isn't followed");
        assert!(
            RealFs.read_regular(at.path()).is_err(),
            "a folder isn't a file"
        );
        assert!(
            RealFs
                .read_regular(&at.path().join("missing"))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            RealFs.read(&link).unwrap().unwrap(),
            b"not the profile's",
            "the store's own reads follow links as before"
        );
    }
}
