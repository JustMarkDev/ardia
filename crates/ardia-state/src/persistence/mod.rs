pub mod documents;
pub mod guard;
pub mod migrations;
pub mod pin_guard;
pub mod session;

#[cfg(unix)]
#[path = "unix.rs"]
mod platform;
#[cfg(not(unix))]
#[path = "non_unix.rs"]
mod platform;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "rename_exclusive.rs"]
mod rename;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[path = "rename_unsupported.rs"]
mod rename;

#[cfg(windows)]
#[path = "windows.rs"]
mod directory_sync;
#[cfg(not(windows))]
#[path = "sync_folder.rs"]
mod directory_sync;

use directory_sync::sync_dir;
use platform::private_new_file;
use rename::rename_no_replace;
use serde_json::Value;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const PRIVATE_FILE_MODE: u32 = 0o600;
pub const PRIVATE_FOLDER_MODE: u32 = 0o700;
pub const SHARED_PARENT_MODE: u32 = 0o755;

pub use guard::{JsonProblem, Limits};

pub const DATA_DIR_ENV: &str = "ARDIA_DATA_DIR";

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the document isn't usable: {}", .0.code())]
    Json(JsonProblem),
    #[error("{0} is not a plain document name")]
    BadName(String),
    #[error("the folder is closed to writes: the app no longer owns it")]
    Fenced,
}

#[derive(Debug, Default)]
pub struct WriteFence {
    closed: parking_lot::Mutex<bool>,
}

impl WriteFence {
    pub fn commit<T>(&self, write: impl FnOnce() -> io::Result<T>) -> Result<T, PersistError> {
        let closed = self.closed.lock();
        if *closed {
            return Err(PersistError::Fenced);
        }
        write().map_err(PersistError::from)
    }

    pub fn close(&self, wait: std::time::Duration) -> bool {
        match self.closed.try_lock_for(wait) {
            Some(mut closed) => {
                *closed = true;
                true
            }
            None => false,
        }
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.lock()
    }
}

#[cfg(any(test, feature = "test-hooks"))]
type RenamePause = (
    PathBuf,
    std::sync::mpsc::Sender<()>,
    std::sync::mpsc::Receiver<()>,
);

#[cfg(any(test, feature = "test-hooks"))]
static PAUSE_BEFORE_RENAME: parking_lot::Mutex<Vec<RenamePause>> =
    parking_lot::Mutex::new(Vec::new());

#[cfg(any(test, feature = "test-hooks"))]
static PAUSE_AFTER_ADMISSION: parking_lot::Mutex<Vec<RenamePause>> =
    parking_lot::Mutex::new(Vec::new());

#[cfg(any(test, feature = "test-hooks"))]
fn arm_pause(
    slot: &parking_lot::Mutex<Vec<RenamePause>>,
    root: &Path,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (reached_tx, reached_rx) = std::sync::mpsc::channel();
    let (resume_tx, resume_rx) = std::sync::mpsc::channel();
    let mut pauses = slot.lock();
    pauses.retain(|(paused, _, _)| paused != root);
    pauses.push((root.to_path_buf(), reached_tx, resume_rx));
    (reached_rx, resume_tx)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn pause_next_rename_in(
    root: &Path,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    arm_pause(&PAUSE_BEFORE_RENAME, root)
}

#[cfg(any(test, feature = "test-hooks"))]
pub fn pause_next_admitted_rename_in(
    root: &Path,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    arm_pause(&PAUSE_AFTER_ADMISSION, root)
}

#[cfg(any(test, feature = "test-hooks"))]
fn pause_here(slot: &parking_lot::Mutex<Vec<RenamePause>>, root: &Path) {
    let pause = {
        let mut pauses = slot.lock();
        pauses
            .iter()
            .position(|(paused, _, _)| paused == root)
            .map(|found| pauses.swap_remove(found))
    };
    if let Some((_, reached, resume)) = pause {
        let _ = reached.send(());
        let _ = resume.recv();
    }
}

#[derive(Clone, Debug)]
pub struct DataDir {
    root: PathBuf,
    fence: std::sync::Arc<WriteFence>,
}

impl PartialEq for DataDir {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
    }
}

impl Eq for DataDir {}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static ASIDE_COUNTER: AtomicU64 = AtomicU64::new(0);
const ASIDE_ATTEMPTS: usize = 16;

fn not_regular() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")
}

fn open_regular(path: &Path) -> io::Result<Option<File>> {
    match platform::read_options().open(path) {
        Ok(file) if file.metadata()?.is_file() => Ok(Some(file)),
        Ok(_) => Err(not_regular()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn aside_name(name: &str, now: i64, n: u64) -> String {
    format!(
        "{}-unreadable-{now}-{n}.json",
        name.strip_suffix(".json").unwrap_or(name)
    )
}

fn create_private_root(root: &Path) -> io::Result<()> {
    if root.is_dir() {
        return Ok(());
    }
    if let Some(parent) = root
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        platform::directory(SHARED_PARENT_MODE)
            .recursive(true)
            .create(parent)?;
    }
    match platform::directory(PRIVATE_FOLDER_MODE).create(root) {
        Err(problem) if problem.kind() != io::ErrorKind::AlreadyExists => Err(problem),
        _ => Ok(()),
    }
}

fn plain_name(name: &str) -> Result<&str, PersistError> {
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && !name.starts_with('.');
    if ok {
        Ok(name)
    } else {
        Err(PersistError::BadName(name.to_owned()))
    }
}

fn keep_aside_link(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)
}

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        DataDir {
            root: root.into(),
            fence: std::sync::Arc::default(),
        }
    }

    pub fn fence(&self) -> &std::sync::Arc<WriteFence> {
        &self.fence
    }

    pub fn from_env() -> Option<Self> {
        std::env::var_os(DATA_DIR_ENV)
            .filter(|v| !v.is_empty())
            .map(DataDir::new)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, name: &str) -> Result<PathBuf, PersistError> {
        Ok(self.root.join(plain_name(name)?))
    }

    pub fn config_dir(&self) -> PathBuf {
        self.root.join("config")
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn read(&self, name: &str, max_bytes: usize) -> Result<Option<Vec<u8>>, PersistError> {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
        let Some(file) = open_regular(&self.path(name)?)? else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        file.take(max_bytes as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > max_bytes {
            return Err(PersistError::Json(JsonProblem::TooLarge));
        }
        Ok(Some(bytes))
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn read_json(&self, name: &str, limits: Limits) -> Result<Option<Value>, PersistError> {
        match self.read(name, limits.max_bytes)? {
            Some(bytes) => guard::parse(&bytes, limits)
                .map(Some)
                .map_err(PersistError::Json),
            None => Ok(None),
        }
    }

    pub fn exists(&self, name: &str) -> bool {
        self.path(name).is_ok_and(|p| p.exists())
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn write_atomic(&self, name: &str, bytes: &[u8]) -> Result<(), PersistError> {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
        let target = self.path(name)?;
        create_private_root(&self.root)?;
        let temp = self.root.join(format!(
            ".{name}.{}.{}.tmp",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let staged = (|| {
            let mut file = private_new_file().open(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()
        })()
        .map_err(PersistError::from);
        #[cfg(any(test, feature = "test-hooks"))]
        pause_here(&PAUSE_BEFORE_RENAME, &self.root);
        let written = staged.and_then(|()| {
            self.fence.commit(|| {
                #[cfg(any(test, feature = "test-hooks"))]
                pause_here(&PAUSE_AFTER_ADMISSION, &self.root);
                fs::rename(&temp, &target)?;
                sync_dir(&self.root)?;
                Ok(())
            })
        });
        if written.is_err() {
            let _ = fs::remove_file(&temp);
        }
        written
    }

    fn publish_staged_new_with<L, R>(
        &self,
        temp: &Path,
        target: &Path,
        link: &L,
        rename_excl: &R,
    ) -> Result<bool, PersistError>
    where
        L: Fn(&Path, &Path) -> io::Result<()>,
        R: Fn(&Path, &Path) -> io::Result<()>,
    {
        self.fence.commit(|| match link(temp, target) {
            Ok(()) => {
                if let Err(e) = sync_dir(&self.root) {
                    let _ = fs::remove_file(target);
                    return Err(e);
                }
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(_) => match rename_excl(temp, target) {
                Ok(()) => {
                    if let Err(e) = sync_dir(&self.root) {
                        let _ = fs::remove_file(target);
                        return Err(e);
                    }
                    Ok(true)
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
                Err(rename_err) => Err(rename_err),
            },
        })
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn create_new(&self, name: &str, bytes: &[u8]) -> Result<bool, PersistError> {
        self.create_new_with(name, bytes, &keep_aside_link, &rename_no_replace)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn create_new_with<L, R>(
        &self,
        name: &str,
        bytes: &[u8],
        link: &L,
        rename_excl: &R,
    ) -> Result<bool, PersistError>
    where
        L: Fn(&Path, &Path) -> io::Result<()>,
        R: Fn(&Path, &Path) -> io::Result<()>,
    {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
        let target = self.path(name)?;
        create_private_root(&self.root)?;
        let temp = self.root.join(format!(
            ".{name}.new.{}.{}.tmp",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let staged = (|| {
            let mut file = private_new_file().open(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()
        })()
        .map_err(PersistError::from);
        if let Err(e) = staged {
            let _ = fs::remove_file(&temp);
            return Err(e);
        }
        let created = self.publish_staged_new_with(&temp, &target, link, rename_excl);
        let _ = fs::remove_file(&temp);
        match created {
            Err(PersistError::Io(ref e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
                ) =>
            {
                self.fence.commit(|| {
                    let mut file = match private_new_file().open(&target) {
                        Ok(file) => file,
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
                        Err(e) => return Err(e),
                    };
                    let write = (|| {
                        file.write_all(bytes)?;
                        file.sync_all()?;
                        drop(file);
                        sync_dir(&self.root)
                    })();
                    if let Err(e) = write {
                        let _ = fs::remove_file(&target);
                        return Err(e);
                    }
                    Ok(true)
                })
            }
            other => other,
        }
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn keep_aside(&self, name: &str, now: i64) -> Result<Option<String>, PersistError> {
        self.keep_aside_with(name, now, keep_aside_link, rename_no_replace)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn keep_aside_with<L, R>(
        &self,
        name: &str,
        now: i64,
        link: L,
        rename_excl: R,
    ) -> Result<Option<String>, PersistError>
    where
        L: Fn(&Path, &Path) -> io::Result<()>,
        R: Fn(&Path, &Path) -> io::Result<()>,
    {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
        let Some(mut source) = open_regular(&self.path(name)?)? else {
            return Ok(None);
        };
        let temp = self.root.join(format!(
            ".{name}.aside.{}.{}.tmp",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let staged = (|| {
            let mut copy = private_new_file().open(&temp)?;
            io::copy(&mut source, &mut copy)?;
            copy.sync_all()
        })()
        .map_err(PersistError::from);
        if let Err(e) = staged {
            let _ = fs::remove_file(&temp);
            return Err(e);
        }
        let placed = (|| {
            for _ in 0..ASIDE_ATTEMPTS {
                let aside =
                    aside_name(name, now, ASIDE_COUNTER.fetch_add(1, Ordering::Relaxed) + 1);
                let target = self.path(&aside)?;
                let created =
                    match self.publish_staged_new_with(&temp, &target, &link, &rename_excl) {
                        Err(PersistError::Io(ref e))
                            if matches!(
                                e.kind(),
                                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
                            ) =>
                        {
                            self.fence.commit(|| {
                                let mut copy = match private_new_file().open(&target) {
                                    Ok(file) => file,
                                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                                        return Ok(false);
                                    }
                                    Err(e) => return Err(e),
                                };
                                let write = (|| {
                                    let mut staged = fs::File::open(&temp)?;
                                    io::copy(&mut staged, &mut copy)?;
                                    copy.sync_all()?;
                                    drop(copy);
                                    sync_dir(&self.root)
                                })();
                                if let Err(e) = write {
                                    let _ = fs::remove_file(&target);
                                    return Err(e);
                                }
                                Ok(true)
                            })?
                        }
                        other => other?,
                    };
                if created {
                    return Ok(Some(aside));
                }
            }
            Err(PersistError::Io(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "no free name for a kept-aside copy",
            )))
        })();
        let _ = fs::remove_file(&temp);
        placed
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn remove(&self, name: &str) -> Result<bool, PersistError> {
        ardia_profile::strict::blocking(ardia_profile::strict::Blocking::File);
        let target = self.path(name)?;
        self.fence.commit(|| match fs::remove_file(&target) {
            Ok(()) => {
                sync_dir(&self.root)?;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        })
    }

    pub fn list(&self, prefix: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .filter(|n| n.starts_with(prefix))
            .collect();
        names.sort();
        names
    }
}

pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

pub fn version_field(value: Option<&Value>) -> Option<u64> {
    match value {
        None => Some(0),
        Some(v) => v
            .as_u64()
            .or_else(|| {
                v.as_f64()
                    .filter(|f| {
                        f.is_finite()
                            && *f >= 0.0
                            && f.fract() == 0.0
                            && *f <= MAX_SAFE_INTEGER as f64
                    })
                    .map(|f| f as u64)
            })
            .filter(|n| *n <= MAX_SAFE_INTEGER),
    }
}

pub fn versioned(mut value: Value, field: &str, version: u64) -> Value {
    if let Some(fields) = value.as_object_mut() {
        fields.shift_remove(field);
        fields.insert(field.to_owned(), version.into());
    }
    value
}

#[cfg(test)]
mod tests {

    #[cfg(unix)]
    #[test]
    fn state_files_and_their_folder_are_private_whatever_the_umask_allows() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o7777;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("ardia-gpui");
        let data = DataDir::new(&root);
        data.write_atomic("session.json", b"{}").unwrap();
        assert_eq!(mode(&root), PRIVATE_FOLDER_MODE);
        assert_eq!(mode(&root.join("session.json")), PRIVATE_FILE_MODE);
        fs::set_permissions(root.join("session.json"), fs::Permissions::from_mode(0o664)).unwrap();
        data.write_atomic("session.json", b"{\"v\":1}").unwrap();
        assert_eq!(mode(&root.join("session.json")), PRIVATE_FILE_MODE);
        assert!(data.create_new("onboarding.json", b"{}").unwrap());
        assert_eq!(mode(&root.join("onboarding.json")), PRIVATE_FILE_MODE);
        let aside = data.keep_aside("session.json", 1).unwrap().unwrap();
        assert_eq!(mode(&root.join(aside)), PRIVATE_FILE_MODE);
    }

    #[test]
    fn a_write_still_running_when_the_fence_closes_is_dropped_not_renamed_in() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        data.write_atomic("session.json", b"before").unwrap();
        let (reached_rx, resume_tx) = pause_next_rename_in(dir.path());
        let slow = data.clone();
        let writer =
            std::thread::spawn(move || slow.write_atomic("session.json", b"after the release"));
        reached_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the slow write reached its rename");
        assert!(
            data.fence().close(std::time::Duration::from_secs(1)),
            "closing waits only for a rename in progress"
        );
        resume_tx.send(()).unwrap();
        let outcome = writer.join().unwrap();
        assert!(matches!(outcome, Err(PersistError::Fenced)), "{outcome:?}");
        assert_eq!(
            std::fs::read(dir.path().join("session.json")).unwrap(),
            b"before"
        );
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(
            left.len(),
            1,
            "the slow write's temp file is gone too: {left:?}"
        );
        assert!(matches!(
            data.create_new("late.json", b"x"),
            Err(PersistError::Fenced)
        ));
    }

    use super::*;

    #[test]
    fn writes_are_atomic_and_names_stay_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        data.write_atomic("a.json", b"{}").unwrap();
        data.write_atomic("a.json", b"{\"x\":1}").unwrap();
        assert_eq!(data.read("a.json", 100).unwrap().unwrap(), b"{\"x\":1}");
        assert!(data.list(".").is_empty());
        for bad in [
            "../escape.json",
            "a/b.json",
            ".hidden",
            "",
            "..",
            "nul\0.json",
        ] {
            assert!(
                matches!(data.write_atomic(bad, b"x"), Err(PersistError::BadName(_))),
                "{bad}"
            );
        }
        assert!(matches!(
            data.read("a.json", 3),
            Err(PersistError::Json(JsonProblem::TooLarge))
        ));
        assert_eq!(data.read("missing.json", 10).unwrap(), None);
        assert!(data.create_new("b.json", b"1").unwrap());
        assert!(!data.create_new("b.json", b"2").unwrap());
        let aside = data.keep_aside("b.json", 7).unwrap().unwrap();
        assert!(aside.starts_with("b-unreadable-7-"));
        assert_eq!(data.read(&aside, 10).unwrap().unwrap(), b"1");
        let second = data.keep_aside("b.json", 7).unwrap().unwrap();
        assert_ne!(aside, second, "a second copy never lands on the first");
        assert_eq!(data.keep_aside("missing.json", 7).unwrap(), None);
        assert_eq!(data.list("b").len(), 3);
        assert!(data.remove(&aside).unwrap());
        assert!(!data.remove(&aside).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn special_files_are_refused_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        let fifo = dir.path().join("session.json");
        let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert!(matches!(
            data.read("session.json", 100),
            Err(PersistError::Io(_))
        ));
        assert!(data.keep_aside("session.json", 1).is_err());
        std::fs::create_dir(dir.path().join("folder.json")).unwrap();
        assert!(data.read("folder.json", 100).is_err());
    }

    #[test]
    fn keep_aside_publishes_atomically_and_cleans_up_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let data = DataDir::new(dir.path());
        data.write_atomic("session.json", b"original-payload")
            .unwrap();
        assert!(data.create_new("backup.json", b"first-backup").unwrap());
        assert!(!data.create_new("backup.json", b"second-backup").unwrap());
        assert_eq!(
            data.read("backup.json", 64).unwrap().unwrap(),
            b"first-backup"
        );

        let unsupported = |_: &Path, _: &Path| {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "hard links unsupported",
            ))
        };
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let aside = data
                .keep_aside_with("session.json", 42, unsupported, rename_no_replace)
                .unwrap()
                .unwrap();
            assert_eq!(data.read(&aside, 64).unwrap().unwrap(), b"original-payload");
            let temps: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
                .collect();
            assert!(temps.is_empty(), "temp file cleaned up: {temps:?}");

            let collision_attempts = std::sync::atomic::AtomicUsize::new(0);
            let collided = std::sync::Mutex::new(None::<PathBuf>);
            let collide_first = |src: &Path, dst: &Path| {
                if collision_attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    fs::write(dst, b"other-writer-copy")?;
                    *collided.lock().unwrap() = Some(dst.to_path_buf());
                }
                rename_no_replace(src, dst)
            };
            let second_aside = data
                .keep_aside_with("session.json", 42, unsupported, collide_first)
                .unwrap()
                .unwrap();
            assert_eq!(
                data.read(&second_aside, 64).unwrap().unwrap(),
                b"original-payload"
            );
            let collided_path = collided.lock().unwrap().clone().unwrap();
            assert_eq!(
                fs::read(&collided_path).unwrap(),
                b"other-writer-copy",
                "atomic no-replace rename must never overwrite an existing destination"
            );
        }

        let denied = |_: &Path, _: &Path| {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "hard link denied on non-posix volume",
            ))
        };
        let uncategorized = |_: &Path, _: &Path| Err(io::Error::other("hard link not supported"));
        assert!(
            data.create_new_with(
                "fallback-uncat.json",
                b"windows-fat-fallback",
                &uncategorized,
                &unsupported
            )
            .unwrap()
        );
        assert!(
            !data
                .create_new_with(
                    "fallback-uncat.json",
                    b"overwrite-attempt",
                    &denied,
                    &unsupported
                )
                .unwrap()
        );
        assert_eq!(
            data.read("fallback-uncat.json", 64).unwrap().unwrap(),
            b"windows-fat-fallback"
        );

        let fallback_aside = data
            .keep_aside_with("session.json", 42, denied, unsupported)
            .unwrap()
            .unwrap();
        assert_eq!(
            data.read(&fallback_aside, 64).unwrap().unwrap(),
            b"original-payload"
        );

        let before_failed_entries: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let err = data.keep_aside_with("session.json", 42, denied, denied);
        assert!(
            matches!(err, Err(PersistError::Io(ref e)) if e.kind() == io::ErrorKind::PermissionDenied),
            "genuine rename error must propagate: {err:?}"
        );
        let after_failed_entries: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            after_failed_entries.len(),
            before_failed_entries.len(),
            "failed publication leaves no partial aside or temp files: {after_failed_entries:?}"
        );
        assert!(
            after_failed_entries
                .iter()
                .all(|name| !name.contains(".tmp")),
            "failed publication cleans up temp files: {after_failed_entries:?}"
        );
    }

    #[test]
    fn version_fields_must_be_safe_integers() {
        assert_eq!(version_field(None), Some(0));
        assert_eq!(version_field(Some(&serde_json::json!(11))), Some(11));
        assert_eq!(version_field(Some(&serde_json::json!(-1))), None);
        assert_eq!(version_field(Some(&serde_json::json!(1.5))), None);
        assert_eq!(version_field(Some(&serde_json::json!(12.0))), Some(12));
        assert_eq!(version_field(Some(&serde_json::json!(1e300))), None);
        assert_eq!(version_field(Some(&serde_json::json!(-0.0))), Some(0));
        assert_eq!(version_field(Some(&serde_json::json!("11"))), None);
        assert_eq!(
            versioned(serde_json::json!({"version": 1, "a": 2}), "version", 3),
            serde_json::json!({"a": 2, "version": 3})
        );
    }
}
