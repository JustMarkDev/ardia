use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_engine::{BrowserEngine, EngineProfileId, Services};
use ardia_state::{BrowserState, ProfileId};
use parking_lot::{Condvar, Mutex};
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;
use crate::folder_watch::FolderWatcher;

pub const SCRIPTS_DIR: &str = "Scripts";
const EXTENSION_DIR: &str = "extension";
const GENERATION_FILE: &str = "generation";
const STATUS_FILE: &str = "status.json";
const LOCK_FILE: &str = ".lock";
const MANIFEST_FILE: &str = "manifest.json";
const STATUS_VERSION: i64 = 1;
const MANIFEST_LIMIT: u64 = 1 << 20;
const GENERATION_LIMIT: u64 = 64;
const STATUS_LIMIT: u64 = 1 << 20;
const FIRST_RETRY: Duration = Duration::from_millis(150);
const MAX_RETRY: Duration = Duration::from_secs(2);
const RETRIES: u32 = 8;
const BLOCKED_MESSAGE: &str =
    "Ardia Scripts can only hold content scripts, and the engine blocked this copy.";
const PROFILE_UNREADY_MESSAGE: &str = "This profile isn't loaded yet.";
const PROFILE_MOVED_MESSAGE: &str =
    "This profile moved before the new copy could be kept disabled.";
const UNFINISHED_MESSAGE: &str = "The Scripts install didn't finish: Scripts/extension/generation is missing or older than Scripts/generation.";

const TOP_KEYS: &[&str] = &[
    "manifest_version",
    "name",
    "version",
    "description",
    "content_scripts",
];
const ENTRY_KEYS: &[&str] = &[
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "css",
    "run_at",
    "all_frames",
    "world",
    "match_about_blank",
    "match_origin_as_fallback",
];
const STRING_LIST_KEYS: &[&str] = &[
    "matches",
    "exclude_matches",
    "include_globs",
    "exclude_globs",
    "js",
    "css",
];
const FLAG_KEYS: &[&str] = &[
    "all_frames",
    "match_about_blank",
    "match_origin_as_fallback",
];
const RUN_ATS: &[&str] = &["document_start", "document_end", "document_idle"];
const WORLDS: &[&str] = &["ISOLATED", "MAIN"];

pub fn plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

fn refused_input(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_owned())
}

pub(crate) struct Held {
    file: std::fs::File,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

fn try_shared(file: std::fs::File) -> io::Result<Option<Held>> {
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(Held { file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(problem)) => Err(problem),
    }
}

pub fn chromium_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    (1..=4).contains(&parts.len())
        && parts.iter().enumerate().all(|(index, part)| {
            !part.is_empty()
                && part.bytes().all(|b| b.is_ascii_digit())
                && part
                    .parse::<u32>()
                    .is_ok_and(|value| index > 0 || value.to_string() == *part)
        })
}

#[cfg(unix)]
mod fd_tree {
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
                    libc::O_WRONLY
                        | libc::O_CREAT
                        | libc::O_EXCL
                        | libc::O_NOFOLLOW
                        | libc::O_CLOEXEC,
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
}

#[cfg(any(not(unix), test))]
#[cfg_attr(all(unix, test), allow(dead_code))]
mod path_tree {
    use std::fs::{File, Metadata};
    use std::io::{self, Write};
    use std::path::{Path, PathBuf};

    use super::refused_input;

    use super::Held;

    pub struct Dir(PathBuf);

    #[cfg(windows)]
    fn is_reparse(meta: &Metadata) -> bool {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    #[cfg(not(windows))]
    fn is_reparse(meta: &Metadata) -> bool {
        meta.file_type().is_symlink()
    }

    fn child(dir: &Path, name: &str) -> io::Result<PathBuf> {
        if !super::plain_name(name) {
            return Err(refused_input("not a plain name"));
        }
        let path = dir.join(name);
        let only_normal = path
            .strip_prefix(dir)
            .ok()
            .map(|rest| rest.components().collect::<Vec<_>>())
            .is_some_and(|parts| {
                parts.len() == 1 && matches!(parts[0], std::path::Component::Normal(_))
            });
        if !only_normal {
            return Err(refused_input("not a plain name"));
        }
        Ok(path)
    }

    fn open_without_following(path: &Path) -> io::Result<File> {
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
        }
        options.open(path)
    }

    pub fn stamp_of(meta: &Metadata) -> String {
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            format!(
                "{:x}:{}:{}:{}",
                meta.file_attributes(),
                meta.file_size(),
                meta.last_write_time(),
                meta.creation_time()
            )
        }
        #[cfg(not(windows))]
        {
            let modified = meta
                .modified()
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| since.as_nanos());
            format!("{}:{modified}", meta.len())
        }
    }

    impl Dir {
        pub fn open(path: &Path) -> io::Result<Dir> {
            if std::fs::metadata(path)?.is_dir() {
                Ok(Dir(path.to_path_buf()))
            } else {
                Err(refused_input("not a folder"))
            }
        }

        pub fn sub(&self, name: &str) -> io::Result<Option<Dir>> {
            let path = child(&self.0, name)?;
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(problem) => return Err(problem),
            };
            if is_reparse(&meta) || !meta.is_dir() {
                return Err(refused_input("not a plain folder"));
            }
            let opened = open_without_following(&path)?.metadata()?;
            if is_reparse(&opened) || !opened.is_dir() {
                return Err(refused_input("not a plain folder"));
            }
            Ok(Some(Dir(path)))
        }

        pub fn make_sub(&self, name: &str) -> io::Result<()> {
            match std::fs::create_dir(child(&self.0, name)?) {
                Ok(()) => Ok(()),
                Err(problem) if problem.kind() == io::ErrorKind::AlreadyExists => Ok(()),
                Err(problem) => Err(problem),
            }
        }

        pub fn file(&self, name: &str) -> io::Result<Option<File>> {
            let path = child(&self.0, name)?;
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if is_reparse(&meta) || !meta.is_file() => {
                    return Err(refused_input("not a plain file"));
                }
                Ok(_) => {}
                Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(problem) => return Err(problem),
            }
            let file = match open_without_following(&path) {
                Ok(file) => file,
                Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(problem) => return Err(problem),
            };
            let meta = file.metadata()?;
            if is_reparse(&meta) || !meta.is_file() {
                return Err(refused_input("not a plain file"));
            }
            Ok(Some(file))
        }

        pub fn stamp(&self) -> io::Result<String> {
            open_without_following(&self.0)?
                .metadata()
                .map(|meta| stamp_of(&meta))
        }

        pub fn identity(&self) -> io::Result<PathBuf> {
            open_without_following(&self.0)?;
            Ok(self.0.clone())
        }

        pub fn lock_shared(&self, name: &str) -> io::Result<Option<Held>> {
            let path = child(&self.0, name)?;
            if let Ok(meta) = std::fs::symlink_metadata(&path)
                && (is_reparse(&meta) || !meta.is_file())
            {
                return Err(refused_input("not a plain file"));
            }
            let mut options = std::fs::OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            let file = options.open(&path)?;
            let meta = file.metadata()?;
            if is_reparse(&meta) || !meta.is_file() {
                return Err(refused_input("not a plain file"));
            }
            super::try_shared(file)
        }

        pub fn write_atomic(&self, name: &str, temp: &str, bytes: &[u8]) -> io::Result<()> {
            let target = child(&self.0, name)?;
            let staged = child(&self.0, temp)?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&staged)?;
            let wrote = file.write_all(bytes).and_then(|()| file.sync_all());
            drop(file);
            let placed = wrote.and_then(|()| std::fs::rename(&staged, &target));
            if placed.is_err() {
                let _ = std::fs::remove_file(&staged);
            }
            placed
        }
    }
}

#[cfg(unix)]
use fd_tree as tree;
#[cfg(not(unix))]
use path_tree as tree;

use tree::Dir;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderState {
    Empty,
    Pending {
        generation: Option<i64>,
    },
    Absent {
        generation: i64,
        path: String,
    },
    Invalid {
        generation: i64,
        path: String,
        error: String,
    },
    Ready {
        generation: i64,
        path: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserScriptsFolder {
    pub state: FolderState,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptsOutcome {
    Ok,
    Disabled,
    Removed,
    Error(String),
}

impl ScriptsOutcome {
    fn to_json(&self) -> Value {
        match self {
            Self::Ok => json!({ "ok": true }),
            Self::Disabled => json!({ "disabled": true }),
            Self::Removed => json!({ "removed": true }),
            Self::Error(error) => json!({ "error": error }),
        }
    }

    fn from_json(value: &Value) -> Option<Self> {
        let obj = value.as_object()?;
        if obj.get("ok") == Some(&Value::Bool(true)) {
            return Some(Self::Ok);
        }
        if obj.get("disabled") == Some(&Value::Bool(true)) {
            return Some(Self::Disabled);
        }
        if obj.get("removed") == Some(&Value::Bool(true)) {
            return Some(Self::Removed);
        }
        obj.get("error")
            .and_then(Value::as_str)
            .map(|error| Self::Error(error.to_owned()))
    }

    fn is_error(&self) -> bool {
        matches!(self, Self::Error(_))
    }

    fn wanted(&self) -> Wanted {
        match self {
            Self::Removed => Wanted::Absent,
            Self::Ok | Self::Disabled | Self::Error(_) => Wanted::Present,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wanted {
    Present,
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Applied {
    generation: i64,
    wanted: Wanted,
    token: Option<String>,
    engine: Option<EngineProfileId>,
    outcome: ScriptsOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Target {
    names: Vec<String>,
    engine: EngineProfileId,
    profile: ProfileId,
}

pub fn scripts_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(SCRIPTS_DIR)
}

fn extension_path_string(data_dir: &Path) -> String {
    let base = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    base.join(SCRIPTS_DIR)
        .join(EXTENSION_DIR)
        .to_string_lossy()
        .into_owned()
}

fn watch_roots(data_dir: &Path) -> Vec<String> {
    let dir = scripts_dir(data_dir);
    [dir.join(GENERATION_FILE), dir.join(EXTENSION_DIR)]
        .into_iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}

pub fn parse_generation(text: &str) -> Option<i64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    trimmed.parse::<i64>().ok()
}

fn read_limited(file: std::fs::File, limit: u64) -> io::Result<String> {
    if file.metadata()?.len() > limit {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "too large"));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::Error::new(io::ErrorKind::FileTooLarge, "too large"));
    }
    String::from_utf8(bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid utf8"))
}

fn read_text(dir: &Dir, name: &str, limit: u64) -> io::Result<Option<(String, String)>> {
    let Some(file) = dir.file(name)? else {
        return Ok(None);
    };
    let stamp = tree::stamp_of(&file.metadata()?);
    read_limited(file, limit).map(|text| Some((text, stamp)))
}

enum Generation {
    Missing,
    Bad(String),
    Value(i64),
}

fn read_generation(dir: &Dir, shown: &str, token: &mut String) -> Generation {
    match read_text(dir, GENERATION_FILE, GENERATION_LIMIT) {
        Ok(None) => {
            token.push_str("|-");
            Generation::Missing
        }
        Ok(Some((text, stamp))) => {
            token.push('|');
            token.push_str(text.trim());
            token.push('@');
            token.push_str(&stamp);
            if text.trim().is_empty() {
                return Generation::Missing;
            }
            match parse_generation(&text) {
                Some(value) => Generation::Value(value),
                None => Generation::Bad(format!("{shown} isn't a whole number")),
            }
        }
        Err(problem) => {
            token.push_str("|!");
            Generation::Bad(match problem.kind() {
                io::ErrorKind::FileTooLarge => format!("{shown} is too large"),
                io::ErrorKind::InvalidData => format!("{shown} isn't text"),
                _ => format!("{shown} isn't a plain file"),
            })
        }
    }
}

fn check_file(ext: &Dir, relative: &str, at: &str, token: &mut String) -> Result<(), String> {
    let quoted = format!("{at}: \"{relative}\"");
    let parts: Vec<&str> = relative.split('/').collect();
    let malformed = relative.is_empty() || parts.iter().any(|part| !plain_name(part));
    if malformed {
        return Err(format!(
            "{quoted} must be a plain relative path inside the extension"
        ));
    }
    let link = || format!("{quoted} must be a plain file, not a link");
    let missing = || format!("{quoted} is missing");
    let (last, folders) = parts.split_last().ok_or_else(missing)?;
    let mut owned: Option<Dir> = None;
    for part in folders {
        let current = owned.as_ref().unwrap_or(ext);
        owned = match current.sub(part) {
            Ok(Some(next)) => Some(next),
            Ok(None) => return Err(missing()),
            Err(_) => return Err(link()),
        };
    }
    let current = owned.as_ref().unwrap_or(ext);
    match current.file(last) {
        Ok(Some(file)) => {
            let stamp = file.metadata().map_err(|_| missing())?;
            token.push('|');
            token.push_str(relative);
            token.push('=');
            token.push_str(&tree::stamp_of(&stamp));
            Ok(())
        }
        Ok(None) => Err(missing()),
        Err(problem) if problem.kind() == io::ErrorKind::InvalidInput => Err(link()),
        Err(_) => Err(missing()),
    }
}

fn validate_in(ext: &Dir, token: &mut String) -> Result<(), String> {
    let text = match read_text(ext, MANIFEST_FILE, MANIFEST_LIMIT) {
        Ok(Some((text, stamp))) => {
            token.push_str("|manifest=");
            token.push_str(&stamp);
            text
        }
        Ok(None) => return Err("manifest.json is missing or isn't a plain file".into()),
        Err(problem) if problem.kind() == io::ErrorKind::FileTooLarge => {
            return Err("manifest.json is too large".into());
        }
        Err(_) => return Err("manifest.json is missing or isn't a plain file".into()),
    };
    let Value::Object(manifest) = serde_json::from_str::<Value>(&text)
        .map_err(|_| "manifest.json isn't a JSON object".to_owned())?
    else {
        return Err("manifest.json isn't a JSON object".into());
    };
    let mut extras: Vec<&str> = manifest
        .keys()
        .map(String::as_str)
        .filter(|key| !TOP_KEYS.contains(key))
        .collect();
    extras.sort_unstable();
    if let Some(extra) = extras.first() {
        return Err(format!("manifest.json may not contain \"{extra}\""));
    }
    let version_ok = manifest.get("manifest_version").and_then(Value::as_i64) == Some(3);
    if !version_ok {
        return Err("manifest_version must be 3".into());
    }
    if !manifest.get("name").is_some_and(Value::is_string) {
        return Err("name must be a string".into());
    }
    let Some(version) = manifest.get("version").and_then(Value::as_str) else {
        return Err("version must be a string".into());
    };
    if !chromium_version(version) {
        return Err(
            "version must be one to four dot-separated whole numbers, the first without leading zeros".into(),
        );
    }
    if let Some(description) = manifest.get("description")
        && !description.is_string()
    {
        return Err("description must be a string".into());
    }
    let Some(entries) = manifest.get("content_scripts").and_then(Value::as_array) else {
        return Err("content_scripts must be a list".into());
    };
    for (index, item) in entries.iter().enumerate() {
        let at = format!("content_scripts[{index}]");
        let Some(entry) = item.as_object() else {
            return Err(format!("{at} must be an object"));
        };
        let mut entry_extras: Vec<&str> = entry
            .keys()
            .map(String::as_str)
            .filter(|key| !ENTRY_KEYS.contains(key))
            .collect();
        entry_extras.sort_unstable();
        if let Some(extra) = entry_extras.first() {
            return Err(format!("{at} may not contain \"{extra}\""));
        }
        for key in STRING_LIST_KEYS {
            if let Some(value) = entry.get(*key) {
                let ok = value
                    .as_array()
                    .is_some_and(|list| list.iter().all(Value::is_string));
                if !ok {
                    return Err(format!("{at}.{key} must be a list of strings"));
                }
            }
        }
        for key in FLAG_KEYS {
            if let Some(value) = entry.get(*key)
                && !value.is_boolean()
            {
                return Err(format!("{at}.{key} must be true or false"));
            }
        }
        if let Some(run_at) = entry.get("run_at") {
            let ok = run_at
                .as_str()
                .is_some_and(|value| RUN_ATS.contains(&value));
            if !ok {
                return Err(format!(
                    "{at}.run_at must be document_start, document_end or document_idle"
                ));
            }
        }
        if let Some(world) = entry.get("world") {
            let ok = world.as_str().is_some_and(|value| WORLDS.contains(&value));
            if !ok {
                return Err(format!("{at}.world must be ISOLATED or MAIN"));
            }
        }
        for key in ["js", "css"] {
            if let Some(files) = entry.get(key).and_then(Value::as_array) {
                for file in files.iter().filter_map(Value::as_str) {
                    check_file(ext, file, &format!("{at}.{key}"), token)?;
                }
            }
        }
    }
    Ok(())
}

fn read_snapshot(scripts: &Dir, path: String) -> UserScriptsFolder {
    let mut token = String::new();
    let outer = read_generation(scripts, "Scripts/generation", &mut token);
    let ext = match scripts.sub(EXTENSION_DIR) {
        Ok(Some(ext)) => ext,
        Ok(None) => {
            token.push_str("|ext=-");
            let state = match outer {
                Generation::Value(generation) => FolderState::Absent { generation, path },
                Generation::Missing => FolderState::Empty,
                Generation::Bad(error) => FolderState::Invalid {
                    generation: 0,
                    path,
                    error,
                },
            };
            return UserScriptsFolder { state, token };
        }
        Err(_) => {
            token.push_str("|ext=!");
            return UserScriptsFolder {
                state: FolderState::Invalid {
                    generation: match outer {
                        Generation::Value(generation) => generation,
                        _ => 0,
                    },
                    path,
                    error: "Scripts/extension isn't a plain folder".into(),
                },
                token,
            };
        }
    };
    token.push_str("|ext=");
    token.push_str(&ext.stamp().unwrap_or_else(|_| "?".into()));
    let written = match outer {
        Generation::Value(generation) => Some(generation),
        Generation::Missing => None,
        Generation::Bad(error) => {
            return UserScriptsFolder {
                state: FolderState::Invalid {
                    generation: 0,
                    path,
                    error,
                },
                token,
            };
        }
    };
    let inner = match read_generation(&ext, "Scripts/extension/generation", &mut token) {
        Generation::Value(inner) => inner,
        Generation::Missing => {
            return UserScriptsFolder {
                state: FolderState::Pending {
                    generation: written,
                },
                token,
            };
        }
        Generation::Bad(error) => {
            return UserScriptsFolder {
                state: FolderState::Invalid {
                    generation: written.unwrap_or(0),
                    path,
                    error,
                },
                token,
            };
        }
    };
    if let Some(written) = written
        && inner < written
    {
        return UserScriptsFolder {
            state: FolderState::Pending {
                generation: Some(written),
            },
            token,
        };
    }
    let state = match validate_in(&ext, &mut token) {
        Ok(()) => FolderState::Ready {
            generation: inner,
            path,
        },
        Err(error) => FolderState::Invalid {
            generation: inner,
            path,
            error,
        },
    };
    UserScriptsFolder { state, token }
}

enum Opened {
    Scripts(Dir),
    Refused(UserScriptsFolder),
    Trouble(String),
}

fn open_scripts(data_dir: &Path) -> Opened {
    let root = match Dir::open(data_dir) {
        Ok(root) => root,
        Err(problem) => {
            return Opened::Trouble(format!("Couldn't open the data folder: {problem}"));
        }
    };
    match root.sub(SCRIPTS_DIR) {
        Ok(Some(dir)) => Opened::Scripts(dir),
        Ok(None) => match root
            .make_sub(SCRIPTS_DIR)
            .and_then(|()| root.sub(SCRIPTS_DIR))
        {
            Ok(Some(dir)) => Opened::Scripts(dir),
            Ok(None) => Opened::Trouble("Couldn't create Scripts".into()),
            Err(problem) => Opened::Trouble(format!("Couldn't create Scripts: {problem}")),
        },
        Err(_) => Opened::Refused(UserScriptsFolder {
            state: FolderState::Invalid {
                generation: 0,
                path: extension_path_string(data_dir),
                error: "Scripts isn't a plain folder".into(),
            },
            token: "|scripts=!".into(),
        }),
    }
}

fn status_temp_name() -> String {
    format!(
        ".status.json.{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    )
}

fn without_private(path: &str) -> &str {
    path.strip_prefix("/private")
        .filter(|rest| {
            rest.starts_with("/tmp/") || rest.starts_with("/var/") || rest.starts_with("/etc/")
        })
        .unwrap_or(path)
}

fn loaded_from(ext: &Value, path: &str) -> bool {
    ext.get("path")
        .and_then(Value::as_str)
        .is_some_and(|loaded| {
            !loaded.is_empty() && without_private(loaded) == without_private(path)
        })
}

fn display_names(bases: &[String]) -> Vec<String> {
    let reserved: HashSet<&str> = bases.iter().map(String::as_str).collect();
    let mut used: HashSet<String> = HashSet::new();
    let mut names = Vec::with_capacity(bases.len());
    for base in bases {
        if used.insert(base.clone()) {
            names.push(base.clone());
            continue;
        }
        let mut suffix = 2usize;
        loop {
            let candidate = format!("{base} ({suffix})");
            if !reserved.contains(candidate.as_str()) && used.insert(candidate.clone()) {
                names.push(candidate);
                break;
            }
            suffix += 1;
        }
    }
    names
}

fn scripts_targets(coordinator: &AppCoordinator, state: &BrowserState) -> BTreeMap<String, Target> {
    let profiles: Vec<_> = state
        .profile_order
        .iter()
        .filter(|id| !id.is_incognito())
        .filter_map(|id| state.profiles.get(id).map(|profile| (id, profile)))
        .collect();
    let bases: Vec<String> = profiles
        .iter()
        .map(|(id, profile)| {
            if profile.name.trim().is_empty() {
                id.as_str().to_owned()
            } else {
                profile.name.trim().to_owned()
            }
        })
        .collect();
    let mut targets: BTreeMap<String, Target> = BTreeMap::new();
    for ((id, _), name) in profiles.iter().zip(display_names(&bases)) {
        let Some(engine) = coordinator.engine_profile(id) else {
            continue;
        };
        let folder = crate::reconcile::canonical_profile_folder(state, id);
        targets
            .entry(folder)
            .or_insert_with(|| Target {
                names: Vec::new(),
                engine,
                profile: (*id).clone(),
            })
            .names
            .push(name);
    }
    targets
}

async fn list_extensions(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
) -> Result<Vec<Value>, String> {
    let reply = Services::new(engine.as_ref(), profile)
        .extensions()
        .list()
        .await
        .map_err(|e| e.to_string())?;
    Ok(reply
        .get("extensions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

#[derive(Clone, Debug)]
struct Finished {
    outcome: ScriptsOutcome,
    retry: bool,
    owes_disable: bool,
}

impl Finished {
    fn settled(outcome: ScriptsOutcome) -> Self {
        Self {
            outcome,
            retry: false,
            owes_disable: false,
        }
    }

    fn engine_failed(error: impl Into<String>) -> Self {
        Self {
            outcome: ScriptsOutcome::Error(error.into()),
            retry: true,
            owes_disable: false,
        }
    }

    fn owing_disable(mut self, owes: bool) -> Self {
        self.owes_disable = owes;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Live {
    Enabled,
    Disabled,
    Blocked,
    Absent,
}

fn live_state(list: &[Value], path: &str) -> Live {
    match list.iter().find(|ext| loaded_from(ext, path)) {
        None => Live::Absent,
        Some(ext) if ext.get("blockedByPolicy") == Some(&Value::Bool(true)) => Live::Blocked,
        Some(ext) if ext.get("enabled") == Some(&Value::Bool(true)) => Live::Enabled,
        Some(_) => Live::Disabled,
    }
}

async fn load_in_profile(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
    path: &str,
    halted: &dyn Fn() -> bool,
    moved: &dyn Fn() -> bool,
    owed: bool,
) -> Option<Finished> {
    let list = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error).owing_disable(owed)),
    };
    if halted() {
        return None;
    }
    let disable = owed || live_state(&list, path) == Live::Disabled;
    let installed = match Services::new(engine.as_ref(), profile)
        .extensions()
        .install(path)
        .await
    {
        Ok(reply) => reply,
        Err(error) => {
            return Some(
                Finished::settled(ScriptsOutcome::Error(error.to_string())).owing_disable(disable),
            );
        }
    };
    let Some(id) = installed.get("id").and_then(Value::as_str) else {
        return Some(
            Finished::settled(ScriptsOutcome::Error("The extension didn't load.".into()))
                .owing_disable(disable),
        );
    };
    if disable {
        return disable_new_copy(engine, profile, id, moved, owed).await;
    }
    if halted() {
        return None;
    }
    let after = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error)),
    };
    let Some(loaded) = after
        .iter()
        .find(|ext| ext.get("id").and_then(Value::as_str) == Some(id))
    else {
        return Some(Finished::settled(ScriptsOutcome::Error(
            "The extension didn't load.".into(),
        )));
    };
    if loaded.get("blockedByPolicy") == Some(&Value::Bool(true)) {
        let message = loaded
            .get("errors")
            .and_then(Value::as_array)
            .and_then(|errors| errors.first())
            .and_then(Value::as_str)
            .unwrap_or(BLOCKED_MESSAGE);
        return Some(Finished::settled(ScriptsOutcome::Error(message.to_owned())));
    }
    if loaded.get("enabled") == Some(&Value::Bool(true)) {
        return Some(Finished::settled(ScriptsOutcome::Ok));
    }
    let state = loaded
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN");
    Some(Finished::settled(if state == "DISABLED" {
        ScriptsOutcome::Disabled
    } else {
        ScriptsOutcome::Error(format!("The extension is {}.", state.to_lowercase()))
    }))
}

async fn disable_new_copy(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
    id: &str,
    moved: &dyn Fn() -> bool,
    owed: bool,
) -> Option<Finished> {
    let moved_away = || Some(Finished::engine_failed(PROFILE_MOVED_MESSAGE).owing_disable(true));
    if moved() {
        return moved_away();
    }
    if let Err(error) = Services::new(engine.as_ref(), profile)
        .extensions()
        .set_enabled(id, false)
        .await
    {
        return Some(
            Finished::engine_failed(format!(
                "The new copy loaded but couldn't be kept disabled: {error}"
            ))
            .owing_disable(true),
        );
    }
    if moved() {
        return moved_away();
    }
    let after = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error).owing_disable(true)),
    };
    let finished = match after
        .iter()
        .find(|ext| ext.get("id").and_then(Value::as_str) == Some(id))
    {
        Some(loaded) if loaded.get("blockedByPolicy") == Some(&Value::Bool(true)) => {
            Finished::settled(ScriptsOutcome::Error(BLOCKED_MESSAGE.to_owned())).owing_disable(owed)
        }
        Some(loaded) if loaded.get("enabled") != Some(&Value::Bool(true)) => {
            Finished::settled(ScriptsOutcome::Disabled)
        }
        Some(_) => {
            Finished::engine_failed("The new copy couldn't be kept disabled.").owing_disable(true)
        }
        None => Finished::engine_failed("The new copy didn't show up after it was disabled.")
            .owing_disable(true),
    };
    Some(finished)
}

async fn unload_in_profile(
    engine: &Arc<dyn BrowserEngine>,
    profile: &str,
    path: &str,
    halted: &dyn Fn() -> bool,
) -> Option<Finished> {
    let list = match list_extensions(engine, profile).await {
        Ok(list) => list,
        Err(error) => return Some(Finished::engine_failed(error)),
    };
    for ext in list.iter().filter(|ext| loaded_from(ext, path)) {
        if halted() {
            return None;
        }
        if let Some(id) = ext.get("id").and_then(Value::as_str)
            && let Err(error) = Services::new(engine.as_ref(), profile)
                .extensions()
                .uninstall(id)
                .await
        {
            return Some(Finished::engine_failed(error.to_string()));
        }
    }
    Some(Finished::settled(ScriptsOutcome::Removed))
}

fn verified(list: &[Value], path: &str, verify: &Verify, work: &Work) -> Option<ScriptsOutcome> {
    let live = live_state(list, path);
    match (verify, work, live) {
        (Verify::Saved(ScriptsOutcome::Ok), _, Live::Enabled) => Some(ScriptsOutcome::Ok),
        (Verify::Saved(ScriptsOutcome::Disabled), _, Live::Disabled) => {
            Some(ScriptsOutcome::Disabled)
        }
        (Verify::Saved(ScriptsOutcome::Removed), _, Live::Absent) => Some(ScriptsOutcome::Removed),
        (Verify::Live, Work::Load(_), Live::Enabled) => Some(ScriptsOutcome::Ok),
        (Verify::Live, Work::Load(_), Live::Disabled) => Some(ScriptsOutcome::Disabled),
        (Verify::Live, Work::Unload(_), Live::Absent) => Some(ScriptsOutcome::Removed),
        _ => None,
    }
}

fn with_unload_error(unloaded: Finished, refused: &str) -> Finished {
    let outcome = match unloaded.outcome {
        ScriptsOutcome::Error(error) => ScriptsOutcome::Error(format!(
            "{refused} (and the loaded copy couldn't be removed: {error})"
        )),
        _ => ScriptsOutcome::Error(refused.to_owned()),
    };
    Finished {
        outcome,
        ..unloaded
    }
}

fn format_status(generation: i64, profiles: &BTreeMap<String, ScriptsOutcome>) -> String {
    let mut map = Map::new();
    for (name, outcome) in profiles {
        map.insert(name.clone(), outcome.to_json());
    }
    serde_json::to_string_pretty(&json!({
        "version": STATUS_VERSION,
        "generation": generation,
        "profiles": map,
    }))
    .unwrap_or_default()
}

#[derive(Clone, Debug)]
enum Work {
    Load(String),
    Unload(String),
    Refuse { path: String, error: String },
}

impl Work {
    fn path(&self) -> &str {
        match self {
            Self::Load(path) | Self::Unload(path) | Self::Refuse { path, .. } => path,
        }
    }

    fn wanted(&self) -> Wanted {
        match self {
            Self::Load(_) => Wanted::Present,
            Self::Unload(_) | Self::Refuse { .. } => Wanted::Absent,
        }
    }
}

#[derive(Clone, Debug)]
enum Verify {
    Saved(ScriptsOutcome),
    Live,
}

#[derive(Clone, Debug)]
struct Job {
    folder: String,
    profile: ProfileId,
    engine: EngineProfileId,
    work: Work,
    verify: Option<Verify>,
    owed: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub first_retry: Duration,
    pub max_retry: Duration,
    pub watch_folder: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            first_retry: FIRST_RETRY,
            max_retry: MAX_RETRY,
            watch_folder: true,
        }
    }
}

type EngineReply = Option<Vec<(String, Finished)>>;

#[derive(Default)]
struct Inner {
    stopped: bool,
    watching: bool,
    armed: bool,
    stream_live: bool,
    rearm: bool,
    dirty: bool,
    verify_live: bool,
    attempts: u32,
    retry_at: Option<Instant>,
    seeded: bool,
    last_targets: BTreeMap<String, Target>,
    applied: HashMap<String, Applied>,
    owed: HashSet<String>,
    request: u64,
    reply: Option<(u64, EngineReply)>,
    passes: u64,
    in_pass: bool,
}

#[cfg(test)]
type Hook = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    data_dir: PathBuf,
    options: Options,
    inner: Mutex<Inner>,
    changed: Condvar,
    #[cfg(test)]
    scripted_starts: Mutex<std::collections::VecDeque<bool>>,
    #[cfg(test)]
    manual_now: Mutex<Option<Instant>>,
    #[cfg(test)]
    refused_publishes: std::sync::atomic::AtomicU32,
    #[cfg(test)]
    before_publish: Mutex<Option<Hook>>,
    #[cfg(test)]
    after_publish_lock: Mutex<Option<Hook>>,
    #[cfg(test)]
    after_publish: Mutex<Option<Hook>>,
}

struct ReplySlot {
    shared: Weak<Shared>,
    id: u64,
    sent: bool,
}

impl ReplySlot {
    fn send(mut self, reply: EngineReply) {
        self.sent = true;
        if let Some(shared) = self.shared.upgrade() {
            shared.inner.lock().reply = Some((self.id, reply));
            shared.changed.notify_all();
        }
    }
}

impl Drop for ReplySlot {
    fn drop(&mut self) {
        if self.sent {
            return;
        }
        if let Some(shared) = self.shared.upgrade() {
            shared.inner.lock().reply = Some((self.id, None));
            shared.changed.notify_all();
        }
    }
}

enum Step {
    Exit,
    Watch(bool),
    Rearm,
    Pass,
}

enum Published {
    Done,
    Stale,
    Retry,
}

impl Shared {
    fn new(data_dir: PathBuf, options: Options) -> Self {
        Self {
            data_dir,
            options,
            inner: Mutex::new(Inner::default()),
            changed: Condvar::new(),
            #[cfg(test)]
            scripted_starts: Mutex::new(std::collections::VecDeque::new()),
            #[cfg(test)]
            manual_now: Mutex::new(None),
            #[cfg(test)]
            refused_publishes: std::sync::atomic::AtomicU32::new(0),
            #[cfg(test)]
            before_publish: Mutex::new(None),
            #[cfg(test)]
            after_publish_lock: Mutex::new(None),
            #[cfg(test)]
            after_publish: Mutex::new(None),
        }
    }

    fn halted(&self) -> bool {
        let inner = self.inner.lock();
        inner.stopped || !inner.watching
    }

    fn notice(&self) {
        {
            let mut inner = self.inner.lock();
            if inner.stopped || !inner.watching {
                return;
            }
            inner.dirty = true;
            inner.attempts = 0;
            inner.retry_at = None;
        }
        self.changed.notify_all();
    }

    fn next_step(&self) -> Step {
        let mut inner = self.inner.lock();
        loop {
            if inner.stopped {
                return Step::Exit;
            }
            if !inner.watching {
                if inner.armed {
                    return Step::Watch(false);
                }
                self.changed.wait(&mut inner);
                continue;
            }
            let due = inner.retry_at;
            let ready = due.is_some_and(|at| self.now() >= at);
            if !inner.armed && (due.is_none() || ready) {
                inner.retry_at = None;
                return Step::Watch(true);
            }
            if inner.rearm {
                inner.rearm = false;
                return Step::Rearm;
            }
            if inner.armed && (inner.dirty || ready) {
                inner.dirty = false;
                inner.retry_at = None;
                inner.in_pass = true;
                return Step::Pass;
            }
            match due {
                Some(at) => self.wait_for_retry(&mut inner, at),
                None => self.changed.wait(&mut inner),
            }
        }
    }

    fn arm_retry(&self) -> bool {
        let armed = {
            let mut inner = self.inner.lock();
            if inner.stopped || !inner.watching {
                return false;
            }
            inner.attempts += 1;
            if inner.attempts > RETRIES {
                log::warn!(
                    "[scripts] stopped retrying after {RETRIES} tries until the folder changes"
                );
                inner.retry_at = None;
                false
            } else {
                let wait = self
                    .options
                    .first_retry
                    .saturating_mul(1u32 << (inner.attempts - 1).min(16))
                    .min(self.options.max_retry);
                inner.retry_at = Some(self.now() + wait);
                true
            }
        };
        self.changed.notify_all();
        armed
    }

    fn now(&self) -> Instant {
        #[cfg(test)]
        if let Some(now) = *self.manual_now.lock() {
            return now;
        }
        Instant::now()
    }

    fn wait_for_retry(&self, inner: &mut parking_lot::MutexGuard<'_, Inner>, at: Instant) {
        #[cfg(test)]
        if self.manual_now.lock().is_some() {
            self.changed.wait(inner);
            return;
        }
        let _ = self.changed.wait_until(inner, at);
    }

    #[cfg(test)]
    fn advance_clock(&self, by: Duration) {
        {
            let _inner = self.inner.lock();
            let mut now = self.manual_now.lock();
            *now = Some(now.unwrap_or_else(Instant::now) + by);
        }
        self.changed.notify_all();
    }

    fn clear_retry(&self) {
        let mut inner = self.inner.lock();
        inner.attempts = 0;
        inner.retry_at = None;
    }

    fn seed_if_needed(&self, scripts: &Dir, targets: &BTreeMap<String, Target>) {
        if std::mem::replace(&mut self.inner.lock().seeded, true) {
            return;
        }
        let parsed = read_text(scripts, STATUS_FILE, STATUS_LIMIT)
            .ok()
            .flatten()
            .and_then(|(text, _)| serde_json::from_str::<Value>(&text).ok());
        let Some(doc) = parsed.as_ref().and_then(Value::as_object) else {
            return;
        };
        if doc.get("version").and_then(Value::as_i64) != Some(STATUS_VERSION) {
            return;
        }
        let Some(generation) = doc.get("generation").and_then(Value::as_i64) else {
            return;
        };
        let Some(profiles) = doc.get("profiles").and_then(Value::as_object) else {
            return;
        };
        let mut inner = self.inner.lock();
        for (folder, target) in targets {
            let outcomes: Vec<Option<ScriptsOutcome>> = target
                .names
                .iter()
                .map(|name| profiles.get(name).and_then(ScriptsOutcome::from_json))
                .collect();
            let Some(first) = outcomes.first().and_then(Option::as_ref) else {
                continue;
            };
            if first.is_error() || outcomes.iter().any(|item| item.as_ref() != Some(first)) {
                continue;
            }
            inner.applied.insert(
                folder.clone(),
                Applied {
                    generation,
                    wanted: first.wanted(),
                    token: None,
                    engine: None,
                    outcome: first.clone(),
                },
            );
        }
    }

    fn run_engine(
        self: &Arc<Self>,
        coordinator: &Weak<AppCoordinator>,
        jobs: Vec<Job>,
    ) -> EngineReply {
        let id = {
            let mut inner = self.inner.lock();
            inner.request += 1;
            inner.request
        };
        let slot = ReplySlot {
            shared: Arc::downgrade(self),
            id,
            sent: false,
        };
        {
            let coordinator = coordinator.upgrade()?;
            let shared = Arc::downgrade(self);
            coordinator.post(move |coordinator| {
                let weak = coordinator.weak();
                let engine = coordinator.engine();
                coordinator.spawn(async move {
                    let reply = match engine {
                        Some(engine) => Some(run_jobs(&engine, &weak, &shared, jobs).await),
                        None => None,
                    };
                    slot.send(reply);
                });
            });
        }
        let mut inner = self.inner.lock();
        loop {
            if inner.stopped {
                return None;
            }
            if inner.reply.as_ref().is_some_and(|(got, _)| *got == id) {
                return inner.reply.take().and_then(|(_, reply)| reply);
            }
            self.changed.wait(&mut inner);
        }
    }

    fn publish(&self, used: &Dir, path: &str, token: &str, encoded: &str) -> Published {
        #[cfg(test)]
        let hook = self.before_publish.lock().clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        #[cfg(test)]
        if self
            .refused_publishes
            .try_update(
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
                |left| left.checked_sub(1),
            )
            .is_ok()
        {
            return Published::Retry;
        }
        let scripts = match open_scripts(&self.data_dir) {
            Opened::Scripts(current) => current,
            Opened::Refused(_) | Opened::Trouble(_) => return Published::Stale,
        };
        if !matches!((scripts.identity(), used.identity()), (Ok(now), Ok(then)) if now == then) {
            return Published::Stale;
        }
        let scripts = &scripts;
        let held = match scripts.lock_shared(LOCK_FILE) {
            Ok(Some(held)) => held,
            Ok(None) => return Published::Retry,
            Err(problem) => {
                log::warn!("[scripts] couldn't lock Scripts to write status.json: {problem}");
                return Published::Retry;
            }
        };
        #[cfg(test)]
        let hook = self.after_publish_lock.lock().clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        if !self.still_in_place(scripts) {
            return Published::Stale;
        }
        if read_snapshot(scripts, path.to_owned()).token != token {
            return Published::Stale;
        }
        if self.halted() {
            return Published::Retry;
        }
        let written = read_text(scripts, STATUS_FILE, STATUS_LIMIT)
            .ok()
            .flatten()
            .map(|(text, _)| text);
        if written.as_deref() == Some(encoded) {
            return Published::Done;
        }
        if encoded.len() as u64 > STATUS_LIMIT {
            log::warn!("[scripts] status.json would be too large");
            return Published::Retry;
        }
        if let Err(problem) =
            scripts.write_atomic(STATUS_FILE, &status_temp_name(), encoded.as_bytes())
        {
            log::warn!("[scripts] couldn't write status.json: {problem}");
            return Published::Retry;
        }
        drop(held);
        #[cfg(test)]
        let hook = self.after_publish.lock().clone();
        #[cfg(test)]
        hook.into_iter().for_each(|hook| hook());
        Published::Done
    }

    fn still_in_place(&self, scripts: &Dir) -> bool {
        let Opened::Scripts(at_path) = open_scripts(&self.data_dir) else {
            return false;
        };
        matches!(
            (at_path.identity(), scripts.identity()),
            (Ok(now), Ok(locked)) if now == locked
        )
    }

    fn snapshot(
        &self,
        targets: &BTreeMap<String, Target>,
        path: &str,
    ) -> Option<(Option<Dir>, UserScriptsFolder)> {
        let scripts = match open_scripts(&self.data_dir) {
            Opened::Scripts(scripts) => scripts,
            Opened::Refused(folder) => return Some((None, folder)),
            Opened::Trouble(error) => {
                log::warn!("[scripts] {error}");
                self.arm_retry();
                return None;
            }
        };
        self.seed_if_needed(&scripts, targets);
        let held = match scripts.lock_shared(LOCK_FILE) {
            Ok(Some(held)) => held,
            Ok(None) => {
                self.arm_retry();
                return None;
            }
            Err(problem) => {
                log::warn!("[scripts] couldn't open Scripts/.lock: {problem}");
                self.arm_retry();
                return None;
            }
        };
        let folder = read_snapshot(&scripts, path.to_owned());
        drop(held);
        Some((Some(scripts), folder))
    }

    fn plan(
        &self,
        targets: &BTreeMap<String, Target>,
        generation: i64,
        work: &Work,
        token: &str,
        outcomes: &mut BTreeMap<String, ScriptsOutcome>,
    ) -> Vec<Job> {
        let mut inner = self.inner.lock();
        let verify_live = std::mem::take(&mut inner.verify_live);
        let mut jobs = Vec::new();
        for (folder, target) in targets {
            let owed = inner.owed.contains(folder);
            let done = inner.applied.get(folder).filter(|done| {
                !owed
                    && !matches!(work, Work::Refuse { .. })
                    && done.generation == generation
                    && done.wanted == work.wanted()
            });
            let verify = match done {
                Some(done)
                    if done.token.as_deref() == Some(token)
                        && done.engine == Some(target.engine) =>
                {
                    if !verify_live {
                        outcomes.insert(folder.clone(), done.outcome.clone());
                        continue;
                    }
                    Some(Verify::Live)
                }
                Some(done) if done.token.is_none() => Some(Verify::Saved(done.outcome.clone())),
                _ => None,
            };
            jobs.push(Job {
                folder: folder.clone(),
                profile: target.profile.clone(),
                engine: target.engine,
                work: work.clone(),
                verify,
                owed,
            });
        }
        jobs
    }

    fn still_bound_results(
        &self,
        coordinator: &Weak<AppCoordinator>,
        targets: &BTreeMap<String, Target>,
        results: Vec<(String, Finished)>,
    ) -> Vec<(String, Finished)> {
        let Some(coordinator) = coordinator.upgrade() else {
            return Vec::new();
        };
        let state = coordinator.store().snapshot();
        let (kept, moved): (Vec<_>, Vec<_>) = results.into_iter().partition(|(folder, _)| {
            targets.get(folder).is_some_and(|target| {
                still_bound(
                    &state,
                    coordinator.engine_profile(&target.profile),
                    &target.profile,
                    folder,
                    target.engine,
                )
            })
        });
        if !moved.is_empty() {
            let mut inner = self.inner.lock();
            inner.dirty = true;
            for (folder, finished) in moved {
                if finished.owes_disable {
                    inner.owed.insert(folder);
                }
            }
        }
        kept
    }

    fn record(
        &self,
        results: Vec<(String, Finished)>,
        targets: &BTreeMap<String, Target>,
        generation: i64,
        wanted: Wanted,
        token: &str,
        outcomes: &mut BTreeMap<String, ScriptsOutcome>,
    ) -> bool {
        let mut inner = self.inner.lock();
        let mut transient = false;
        for (folder, finished) in results {
            transient |= finished.retry;
            if finished.owes_disable {
                inner.owed.insert(folder.clone());
            } else {
                inner.owed.remove(&folder);
            }
            if !finished.outcome.is_error() {
                inner.applied.insert(
                    folder.clone(),
                    Applied {
                        generation,
                        wanted,
                        token: Some(token.to_owned()),
                        engine: targets.get(&folder).map(|target| target.engine),
                        outcome: finished.outcome.clone(),
                    },
                );
            } else if !finished.retry {
                inner.applied.remove(&folder);
            }
            outcomes.insert(folder, finished.outcome);
        }
        inner.verify_live |= transient;
        transient
    }

    fn pass(self: &Arc<Self>, coordinator: &Weak<AppCoordinator>) {
        self.inner.lock().passes += 1;
        let Some(targets) = coordinator
            .upgrade()
            .filter(|coordinator| coordinator.program_control_on())
            .map(|coordinator| scripts_targets(&coordinator, &coordinator.store().snapshot()))
        else {
            return;
        };
        if self.halted() {
            return;
        }
        let path = extension_path_string(&self.data_dir);
        let Some((scripts, folder)) = self.snapshot(&targets, &path) else {
            return;
        };
        let (generation, work) = match &folder.state {
            FolderState::Empty => {
                self.clear_retry();
                return;
            }
            FolderState::Pending { generation } => (generation.unwrap_or(0), None),
            FolderState::Absent { generation, path } => {
                (*generation, Some(Work::Unload(path.clone())))
            }
            FolderState::Invalid {
                generation,
                path,
                error,
            } => (
                *generation,
                Some(Work::Refuse {
                    path: path.clone(),
                    error: error.clone(),
                }),
            ),
            FolderState::Ready { generation, path } => {
                (*generation, Some(Work::Load(path.clone())))
            }
        };
        let mut outcomes: BTreeMap<String, ScriptsOutcome> = BTreeMap::new();
        let mut transient = false;
        match work {
            None => {
                for folder in targets.keys() {
                    outcomes.insert(
                        folder.clone(),
                        ScriptsOutcome::Error(UNFINISHED_MESSAGE.into()),
                    );
                }
            }
            Some(work) => {
                let jobs = self.plan(&targets, generation, &work, &folder.token, &mut outcomes);
                if !jobs.is_empty() {
                    let asked = jobs.len();
                    let Some(results) = self.run_engine(coordinator, jobs) else {
                        return;
                    };
                    let results = self.still_bound_results(coordinator, &targets, results);
                    let cut_short = results.len() < asked;
                    transient = self.record(
                        results,
                        &targets,
                        generation,
                        work.wanted(),
                        &folder.token,
                        &mut outcomes,
                    );
                    if cut_short {
                        return;
                    }
                }
            }
        }
        if self.halted() {
            return;
        }
        let Some(scripts) = scripts else {
            self.clear_retry();
            return;
        };
        let statuses: BTreeMap<String, ScriptsOutcome> = targets
            .iter()
            .filter_map(|(folder, target)| outcomes.get(folder).map(|outcome| (target, outcome)))
            .flat_map(|(target, outcome)| {
                target
                    .names
                    .iter()
                    .map(move |name| (name.clone(), outcome.clone()))
            })
            .collect();
        let encoded = format_status(generation, &statuses);
        match self.publish(&scripts, &path, &folder.token, &encoded) {
            Published::Done if !transient => self.clear_retry(),
            Published::Stale => {
                self.inner.lock().dirty = true;
                self.changed.notify_all();
            }
            Published::Done | Published::Retry => {
                self.arm_retry();
            }
        }
    }
}

async fn run_jobs(
    engine: &Arc<dyn BrowserEngine>,
    coordinator: &Weak<AppCoordinator>,
    shared: &Weak<Shared>,
    jobs: Vec<Job>,
) -> Vec<(String, Finished)> {
    let halted = || {
        shared.upgrade().is_none_or(|shared| shared.halted())
            || !coordinator
                .upgrade()
                .is_some_and(|coordinator| coordinator.program_control_on())
    };
    let mut results = Vec::with_capacity(jobs.len());
    for job in jobs {
        if halted() {
            break;
        }
        let moved = || {
            let moved = !job_still_bound(coordinator, &job);
            if moved {
                replan(shared);
            }
            moved
        };
        if moved() {
            continue;
        }
        let Some(dir) = coordinator
            .upgrade()
            .and_then(|coordinator| coordinator.service_profile_dir(&job.profile))
        else {
            let unready = Finished::engine_failed(PROFILE_UNREADY_MESSAGE).owing_disable(job.owed);
            results.push((job.folder, unready));
            continue;
        };
        let stop = || halted() || moved();
        let Some(finished) = run_job(engine, &job, &dir, &stop, &moved).await else {
            break;
        };
        results.push((job.folder, finished));
    }
    results
}

fn job_still_bound(coordinator: &Weak<AppCoordinator>, job: &Job) -> bool {
    coordinator.upgrade().is_some_and(|coordinator| {
        still_bound(
            &coordinator.store().snapshot(),
            coordinator.engine_profile(&job.profile),
            &job.profile,
            &job.folder,
            job.engine,
        )
    })
}

fn still_bound(
    state: &BrowserState,
    bound: Option<EngineProfileId>,
    profile: &ProfileId,
    folder: &str,
    engine: EngineProfileId,
) -> bool {
    bound == Some(engine) && crate::reconcile::canonical_profile_folder(state, profile) == folder
}

fn replan(shared: &Weak<Shared>) {
    if let Some(shared) = shared.upgrade() {
        shared.inner.lock().dirty = true;
        shared.changed.notify_all();
    }
}

async fn run_job(
    engine: &Arc<dyn BrowserEngine>,
    job: &Job,
    dir: &str,
    halted: &dyn Fn() -> bool,
    moved: &dyn Fn() -> bool,
) -> Option<Finished> {
    if let Some(verify) = job.verify.as_ref() {
        match list_extensions(engine, dir).await {
            Ok(list) => {
                if let Some(outcome) = verified(&list, job.work.path(), verify, &job.work) {
                    return Some(Finished::settled(outcome));
                }
            }
            Err(error) => return Some(Finished::engine_failed(error)),
        }
        if halted() {
            return None;
        }
    }
    match &job.work {
        Work::Load(path) => load_in_profile(engine, dir, path, halted, moved, job.owed).await,
        Work::Unload(path) | Work::Refuse { path, .. } => {
            let unloaded = unload_in_profile(engine, dir, path, halted).await?;
            let owes = job.owed && unloaded.outcome != ScriptsOutcome::Removed;
            let finished = match &job.work {
                Work::Refuse { error, .. } => with_unload_error(unloaded, error),
                _ => unloaded,
            };
            Some(finished.owing_disable(owes))
        }
    }
}

fn start_stream(shared: &Shared, watcher: &FolderWatcher) -> bool {
    #[cfg(test)]
    {
        let scripted = shared.scripted_starts.lock().pop_front();
        if let Some(live) = scripted {
            return live;
        }
    }
    let _ = open_scripts(&shared.data_dir);
    watcher.watch(watch_roots(&shared.data_dir));
    watcher.flush();
    let live = watcher.watching();
    if !live {
        log::warn!("[scripts] the Scripts folder watcher didn't start");
    }
    live
}

fn worker(shared: Arc<Shared>, watcher: Arc<FolderWatcher>, coordinator: Weak<AppCoordinator>) {
    let watch_folder = shared.options.watch_folder;
    loop {
        match shared.next_step() {
            Step::Exit => {
                watcher.stop();
                return;
            }
            Step::Watch(false) => {
                watcher.stop();
                let mut inner = shared.inner.lock();
                inner.stream_live = false;
                inner.armed = false;
            }
            Step::Watch(true) => {
                let live = watch_folder && start_stream(&shared, &watcher);
                shared.inner.lock().stream_live = live;
                if live || !watch_folder || !shared.arm_retry() {
                    if watch_folder && !live {
                        log::warn!(
                            "[scripts] reconciling without a folder watcher until the next wake"
                        );
                    }
                    let mut inner = shared.inner.lock();
                    inner.armed = true;
                    inner.dirty = true;
                    inner.attempts = 0;
                    inner.retry_at = None;
                }
            }
            Step::Rearm if watch_folder => {
                watcher.rearm();
                let live = start_stream(&shared, &watcher);
                let mut inner = shared.inner.lock();
                inner.stream_live = live;
                inner.dirty = true;
                if !live {
                    inner.armed = false;
                    inner.attempts = 0;
                    inner.retry_at = None;
                }
            }
            Step::Rearm => {}
            Step::Pass => {
                shared.pass(&coordinator);
                shared.inner.lock().in_pass = false;
            }
        }
    }
}

pub struct UserScripts {
    shared: Arc<Shared>,
    #[cfg(test)]
    watcher: Weak<FolderWatcher>,
    coordinator: Weak<AppCoordinator>,
}

impl UserScripts {
    pub fn start(coordinator: &Arc<AppCoordinator>, data_dir: PathBuf) -> Arc<Self> {
        Self::start_with_options(coordinator, data_dir, Options::default())
    }

    pub fn start_with_options(
        coordinator: &Arc<AppCoordinator>,
        data_dir: PathBuf,
        options: Options,
    ) -> Arc<Self> {
        let shared = Arc::new(Shared::new(data_dir, options));
        let noticed = Arc::downgrade(&shared);
        let watcher = Arc::new(FolderWatcher::new(Box::new(move |_| {
            if let Some(shared) = noticed.upgrade() {
                shared.notice();
            }
        })));
        let controller = Arc::new(Self {
            shared: Arc::clone(&shared),
            #[cfg(test)]
            watcher: Arc::downgrade(&watcher),
            coordinator: Arc::downgrade(coordinator),
        });
        let weak = Arc::downgrade(coordinator);
        let started = crate::counted::thread_under(
            "ardia-user-scripts",
            crate::counted::token(),
            move || worker(shared, watcher, weak),
        );
        if let Err(problem) = started {
            log::warn!("[scripts] the Scripts watcher couldn't start: {problem}");
        }
        controller.sync();
        controller
    }

    pub fn stop(&self) {
        {
            let mut inner = self.shared.inner.lock();
            inner.stopped = true;
            inner.watching = false;
            inner.retry_at = None;
        }
        self.shared.changed.notify_all();
    }

    pub fn sync(&self) {
        let Some(coordinator) = self.coordinator.upgrade() else {
            return;
        };
        let on = coordinator.program_control_on();
        let targets = if on {
            scripts_targets(&coordinator, &coordinator.store().snapshot())
        } else {
            BTreeMap::new()
        };
        drop(coordinator);
        {
            let mut inner = self.shared.inner.lock();
            if inner.stopped {
                return;
            }
            if inner.watching == on && inner.last_targets == targets {
                return;
            }
            let turning_on = on && !inner.watching;
            inner.watching = on;
            inner.last_targets = targets;
            inner.verify_live |= turning_on;
            if on {
                inner.dirty = true;
            } else {
                inner.attempts = 0;
                inner.retry_at = None;
            }
        }
        self.shared.changed.notify_all();
    }

    pub fn wake(&self) {
        {
            let mut inner = self.shared.inner.lock();
            if inner.stopped || !inner.watching {
                return;
            }
            inner.dirty = true;
            inner.verify_live = true;
            if self.shared.options.watch_folder && !inner.stream_live {
                inner.armed = false;
                inner.attempts = 0;
                inner.retry_at = None;
            } else {
                inner.rearm = true;
            }
        }
        self.shared.changed.notify_all();
    }

    pub fn notice(&self) {
        self.shared.notice();
    }
}

impl Drop for UserScripts {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_engine::{BrowserEngine, EngineProfileId, MockBrowserEngine};
    use ardia_state::BrowserState;
    use ardia_state::persistence::session::{LoadOptions, SessionData};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const FAST: Options = Options {
        first_retry: Duration::from_millis(10),
        max_retry: Duration::from_millis(20),
        watch_folder: false,
    };

    fn read_folder(data_dir: &Path) -> UserScriptsFolder {
        match open_scripts(data_dir) {
            Opened::Scripts(scripts) => read_snapshot(&scripts, extension_path_string(data_dir)),
            Opened::Refused(folder) => folder,
            Opened::Trouble(error) => panic!("{error}"),
        }
    }

    fn read_status(data_dir: &Path) -> Option<String> {
        std::fs::read_to_string(scripts_dir(data_dir).join(STATUS_FILE)).ok()
    }

    fn write_generation(data_dir: &Path, generation: i64, script_body: &str) {
        let dir = scripts_dir(data_dir);
        let ext = dir.join(EXTENSION_DIR);
        std::fs::create_dir_all(&ext).unwrap();
        let writer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(LOCK_FILE))
            .unwrap();
        writer.lock().unwrap();
        std::fs::write(ext.join("script.js"), script_body).unwrap();
        let manifest = json!({
            "manifest_version": 3,
            "name": "Ardia Scripts",
            "version": format!("0.0.{generation}"),
            "content_scripts": [
                {
                    "matches": ["https://example.com/*"],
                    "js": ["script.js"],
                    "run_at": "document_idle",
                    "world": "ISOLATED"
                }
            ]
        });
        std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
        std::fs::write(ext.join(GENERATION_FILE), format!("{generation}\n")).unwrap();
        std::fs::write(dir.join(GENERATION_FILE), format!("{generation}\n")).unwrap();
        writer.unlock().unwrap();
    }

    fn copy(path: &str, enabled: bool) -> Value {
        json!({
            "id": "scripts-ext-id",
            "name": "Ardia Scripts",
            "path": path,
            "enabled": enabled,
            "state": if enabled { "ENABLED" } else { "DISABLED" },
            "blockedByPolicy": false,
            "errors": []
        })
    }

    fn profile_loaded(
        mock: &Weak<MockBrowserEngine>,
        profile_dir: &str,
    ) -> Result<(), ardia_engine::EngineError> {
        if Path::new(profile_dir).is_absolute()
            && mock
                .upgrade()
                .is_some_and(|mock| mock.profile_loaded_at(profile_dir))
        {
            Ok(())
        } else {
            Err(ardia_engine::EngineError::failed("profile not loaded"))
        }
    }

    fn busy() -> ardia_engine::EngineError {
        ardia_engine::EngineError::failed("the profile is busy")
    }

    fn take_one(left: &AtomicUsize) -> bool {
        left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
    }

    struct Rig {
        app: Arc<AppCoordinator>,
        engine: Arc<MockBrowserEngine>,
        installs: Arc<AtomicUsize>,
        uninstalls: Arc<AtomicUsize>,
        loaded: Arc<Mutex<Option<String>>>,
    }

    fn rig(data_dir: &Path, control: bool) -> Rig {
        let mut session = SessionData::fresh(LoadOptions::default());
        session.settings.cli_control = control;
        let store = Arc::new(ardia_state::BrowserStore::in_memory(
            BrowserState::from_session(session, 1_795_000_000_000),
            ardia_state::ids::IdGen::with_launch("user-scripts-test"),
        ));
        let engine = Arc::new(MockBrowserEngine::started());
        engine.set_profile_root(data_dir.join("Chromium").display().to_string());
        let loaded: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let installs = Arc::new(AtomicUsize::new(0));
        let uninstalls = Arc::new(AtomicUsize::new(0));
        {
            let loaded = Arc::clone(&loaded);
            let mock = Arc::downgrade(&engine);
            engine.set_service_handler("ac_extensions_list", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                let list: Vec<Value> = loaded.lock().iter().map(|path| copy(path, true)).collect();
                Ok(json!({ "extensions": list }))
            });
        }
        {
            let loaded = Arc::clone(&loaded);
            let installs = Arc::clone(&installs);
            let mock = Arc::downgrade(&engine);
            engine.set_service_handler("ac_extensions_install", move |profile_dir, args| {
                profile_loaded(&mock, profile_dir)?;
                *loaded.lock() = Some(args["path"].as_str().unwrap_or_default().to_owned());
                installs.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "id": "scripts-ext-id" }))
            });
        }
        {
            let loaded = Arc::clone(&loaded);
            let uninstalls = Arc::clone(&uninstalls);
            let mock = Arc::downgrade(&engine);
            engine.set_service_handler("ac_extensions_uninstall", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                *loaded.lock() = None;
                uninstalls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "ok": true }))
            });
        }
        let shared_engine: Arc<dyn BrowserEngine> = engine.clone();
        let app = AppCoordinator::new(
            store.clone(),
            shared_engine,
            crate::CoordinatorConfig {
                data_dir: Some(data_dir.to_path_buf()),
                ..crate::CoordinatorConfig::default()
            },
        );
        let default_profile = store.snapshot().profile_order[0].clone();
        app.bridge
            .lock()
            .profiles
            .insert(default_profile, EngineProfileId::from_raw(1).unwrap());
        Rig {
            app,
            engine,
            installs,
            uninstalls,
            loaded,
        }
    }

    fn serve_list(rig: &Rig, failures: usize, user_disabled: bool) -> Arc<AtomicUsize> {
        let left = Arc::new(AtomicUsize::new(failures));
        let remaining = Arc::clone(&left);
        let loaded = Arc::clone(&rig.loaded);
        let mock = Arc::downgrade(&rig.engine);
        rig.engine
            .set_service_handler("ac_extensions_list", move |profile_dir, _| {
                profile_loaded(&mock, profile_dir)?;
                if take_one(&remaining) {
                    return Err(busy());
                }
                let list: Vec<Value> = loaded
                    .lock()
                    .iter()
                    .map(|path| copy(path, !user_disabled))
                    .collect();
                Ok(json!({ "extensions": list }))
            });
        left
    }

    fn set_control(rig: &Rig, on: bool) {
        rig.app
            .dispatch_action(ardia_state::Action::UpdateSettings {
                patch: ardia_state::settings::SettingsPatch::new().set("cliControl", on),
                from_sync: false,
            })
            .unwrap();
    }

    fn pump_until(app: &Arc<AppCoordinator>, what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            app.pump();
            if condition() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for {what}");
    }

    fn pump_for(app: &Arc<AppCoordinator>, span: Duration) {
        let deadline = Instant::now() + span;
        while Instant::now() < deadline {
            app.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn status_generation(data_dir: &Path) -> Option<i64> {
        read_status(data_dir)
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["generation"].as_i64())
    }

    fn status(data_dir: &Path) -> Value {
        serde_json::from_str(&read_status(data_dir).unwrap_or_default()).unwrap_or(Value::Null)
    }

    fn profile_status(rig: &Rig, data_dir: &Path) -> Value {
        status(data_dir)["profiles"][&profile_name(&rig.app)].clone()
    }

    fn profile_name(app: &Arc<AppCoordinator>) -> String {
        let state = app.store().snapshot();
        state.profiles[&state.profile_order[0]].name.clone()
    }

    fn passes(scripts: &UserScripts) -> u64 {
        scripts.shared.inner.lock().passes
    }

    fn settled(scripts: &UserScripts) -> bool {
        let inner = scripts.shared.inner.lock();
        !inner.dirty && !inner.in_pass && inner.retry_at.is_none()
    }

    #[cfg(unix)]
    fn hold_writer_lock(data_dir: &Path) -> std::fs::File {
        use std::os::fd::AsRawFd;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(scripts_dir(data_dir).join(LOCK_FILE))
            .unwrap();
        assert_eq!(
            unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        lock
    }

    #[test]
    fn manifest_validation_rejects_extra_keys_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        write_generation(dir.path(), 1, "console.log(1);");
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Ready { generation: 1, .. }
        ));
        let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
        let bad = json!({
            "manifest_version": 3,
            "name": "Ardia Scripts",
            "version": "1",
            "permissions": ["tabs"],
            "content_scripts": []
        });
        std::fs::write(ext.join(MANIFEST_FILE), bad.to_string()).unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.contains("permissions")
        ));
        #[cfg(unix)]
        {
            write_generation(dir.path(), 2, "console.log(2);");
            let secret = dir.path().join("outside.js");
            std::fs::write(&secret, "secret").unwrap();
            std::fs::remove_file(ext.join("script.js")).unwrap();
            std::os::unix::fs::symlink(&secret, ext.join("script.js")).unwrap();
            assert!(matches!(
                read_folder(dir.path()).state,
                FolderState::Invalid { ref error, .. } if error.contains("plain file, not a link")
            ));
        }
    }

    #[test]
    fn names_with_drive_prefixes_streams_or_separators_are_refused() {
        for odd in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "C:",
            "C:evil.js",
            "file.js:stream",
            "nul\0",
        ] {
            assert!(!plain_name(odd), "{odd:?}");
        }
        assert!(plain_name("script.js"));
        let dir = tempfile::tempdir().unwrap();
        write_generation(dir.path(), 1, "x");
        let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
        for odd in [
            "C:/Windows/win.ini",
            "C:script.js",
            "lib\\script.js",
            "a//b.js",
        ] {
            let manifest = json!({
                "manifest_version": 3,
                "name": "n",
                "version": "1",
                "content_scripts": [{ "matches": ["<all_urls>"], "js": [odd] }]
            });
            std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
            assert!(
                matches!(
                    read_folder(dir.path()).state,
                    FolderState::Invalid { ref error, .. } if error.contains("plain relative path")
                ),
                "{odd:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn linked_scripts_extension_manifest_and_script_parents_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write_generation(outside.path(), 1, "outside");
        let outside_scripts = scripts_dir(outside.path());

        std::os::unix::fs::symlink(&outside_scripts, scripts_dir(dir.path())).unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.contains("Scripts isn't a plain folder")
        ));
        assert_eq!(read_status(dir.path()), None);
        std::fs::remove_file(scripts_dir(dir.path())).unwrap();

        std::fs::create_dir_all(scripts_dir(dir.path())).unwrap();
        std::fs::write(scripts_dir(dir.path()).join(GENERATION_FILE), "1\n").unwrap();
        std::os::unix::fs::symlink(
            outside_scripts.join(EXTENSION_DIR),
            scripts_dir(dir.path()).join(EXTENSION_DIR),
        )
        .unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.contains("extension isn't a plain folder")
        ));
        std::fs::remove_file(scripts_dir(dir.path()).join(EXTENSION_DIR)).unwrap();

        write_generation(dir.path(), 1, "inside");
        let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
        std::fs::remove_file(ext.join(MANIFEST_FILE)).unwrap();
        std::os::unix::fs::symlink(
            outside_scripts.join(EXTENSION_DIR).join(MANIFEST_FILE),
            ext.join(MANIFEST_FILE),
        )
        .unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.contains("manifest.json is missing or isn't a plain file")
        ));

        std::fs::remove_file(ext.join(MANIFEST_FILE)).unwrap();
        write_generation(dir.path(), 2, "inside");
        let lib = outside.path().join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("a.js"), "secret").unwrap();
        std::os::unix::fs::symlink(&lib, ext.join("lib")).unwrap();
        let manifest = json!({
            "manifest_version": 3,
            "name": "n",
            "version": "1",
            "content_scripts": [{ "matches": ["<all_urls>"], "js": ["lib/a.js"] }]
        });
        std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.contains("plain file, not a link")
        ));

        let tree = path_tree::Dir::open(&ext).unwrap();
        assert!(tree.sub("lib").is_err());
        assert!(tree.file(MANIFEST_FILE).is_ok());
        assert!(tree.file("C:x").is_err());
    }

    #[test]
    fn duplicate_profile_names_get_distinct_suffixes_that_skip_taken_names() {
        let names = |list: &[&str]| {
            display_names(&list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())
        };
        assert_eq!(
            names(&["Work", "Work (2)", "Work"]),
            ["Work", "Work (2)", "Work (3)"]
        );
        assert_eq!(
            names(&["Work", "Work", "Work (2)"]),
            ["Work", "Work (3)", "Work (2)"]
        );
        assert_eq!(names(&["A", "A", "A"]), ["A", "A (2)", "A (3)"]);
        let all = names(&["W", "W (2)", "W", "W (3)", "W"]);
        let unique: HashSet<_> = all.iter().collect();
        assert_eq!(unique.len(), all.len());
    }

    #[test]
    fn watched_roots_skip_status_and_lock_writes_but_cover_extension_edits() {
        let dir = tempfile::tempdir().unwrap();
        let roots = watch_roots(dir.path());
        let scripts = scripts_dir(dir.path());
        let hit = |changed: &Path| {
            let changed = changed.to_string_lossy();
            roots
                .iter()
                .any(|root| crate::folder_watch::touches(&changed, root))
        };
        assert!(!hit(&scripts.join(STATUS_FILE)));
        assert!(!hit(&scripts.join(".status.json.1.2")));
        assert!(!hit(&scripts.join(LOCK_FILE)));
        assert!(hit(&scripts.join(GENERATION_FILE)));
        assert!(hit(&scripts.join(EXTENSION_DIR).join("script.js")));
        assert!(hit(&scripts.join(EXTENSION_DIR).join(MANIFEST_FILE)));
        assert!(hit(&scripts));
    }

    #[test]
    fn generations_apply_and_the_worker_idles_with_no_timer() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        write_generation(dir.path(), 1, "console.log('gen1');");
        scripts.notice();
        pump_until(&rig.app, "generation 1", || {
            status_generation(dir.path()) == Some(1)
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
        pump_until(&rig.app, "settled", || settled(&scripts));
        pump_for(&rig.app, Duration::from_millis(100));
        let before = passes(&scripts);
        pump_for(&rig.app, Duration::from_millis(400));
        assert_eq!(
            passes(&scripts),
            before,
            "an untouched folder is never re-read"
        );
        assert_eq!(scripts.shared.inner.lock().attempts, 0);

        std::fs::remove_dir_all(scripts_dir(dir.path()).join(EXTENSION_DIR)).unwrap();
        std::fs::write(scripts_dir(dir.path()).join(GENERATION_FILE), "2\n").unwrap();
        scripts.notice();
        pump_until(&rig.app, "removal", || {
            status_generation(dir.path()) == Some(2)
        });
        assert_eq!(rig.uninstalls.load(Ordering::SeqCst), 1);
        assert_eq!(
            status(dir.path())["profiles"][&profile_name(&rig.app)]["removed"],
            json!(true)
        );
        scripts.stop();
    }
    #[test]
    fn a_malformed_generation_is_a_persistent_error_without_retries() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        std::fs::write(
            scripts_dir(dir.path())
                .join(EXTENSION_DIR)
                .join(GENERATION_FILE),
            "one\n",
        )
        .unwrap();
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "error status", || {
            status(dir.path())["profiles"][&profile_name(&rig.app)]["error"]
                .as_str()
                .is_some_and(|e| e.contains("whole number"))
        });
        pump_until(&rig.app, "settled", || settled(&scripts));
        assert_eq!(scripts.shared.inner.lock().attempts, 0);
        let spent = passes(&scripts);
        assert!(spent <= 2, "{spent}");
        pump_for(&rig.app, Duration::from_millis(150));
        assert_eq!(passes(&scripts), spent);
        scripts.stop();
    }
    #[test]
    fn a_generation_committed_before_the_status_write_is_published_instead_of_the_stale_one() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let data = dir.path().to_path_buf();
        let fired = Arc::new(AtomicUsize::new(0));
        {
            let fired = Arc::clone(&fired);
            *scripts.shared.before_publish.lock() = Some(Arc::new(move || {
                if fired.fetch_add(1, Ordering::SeqCst) == 0 {
                    write_generation(&data, 2, "two");
                }
            }));
        }
        pump_until(&rig.app, "generation 2", || {
            status_generation(dir.path()) == Some(2)
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 2);
        scripts.stop();
    }

    #[test]
    fn a_generation_committed_right_after_the_status_write_is_still_applied() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let data = dir.path().to_path_buf();
        let weak = Arc::downgrade(&scripts.shared);
        let fired = Arc::new(AtomicUsize::new(0));
        {
            let fired = Arc::clone(&fired);
            *scripts.shared.after_publish.lock() = Some(Arc::new(move || {
                if fired.fetch_add(1, Ordering::SeqCst) == 0 {
                    write_generation(&data, 2, "two");
                    if let Some(shared) = weak.upgrade() {
                        shared.notice();
                    }
                }
            }));
        }
        pump_until(&rig.app, "generation 2", || {
            status_generation(dir.path()) == Some(2)
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 2);
        scripts.stop();
    }

    #[test]
    fn in_place_script_and_manifest_edits_and_repairs_reload_the_extension() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "generation 1", || {
            rig.installs.load(Ordering::SeqCst) == 1
                && status_generation(dir.path()) == Some(1)
                && settled(&scripts)
        });
        let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
        std::fs::write(ext.join("script.js"), "edited in place, longer body").unwrap();
        scripts.notice();
        pump_until(&rig.app, "reload after a script edit", || {
            rig.installs.load(Ordering::SeqCst) == 2 && settled(&scripts)
        });
        std::fs::remove_file(ext.join("script.js")).unwrap();
        scripts.notice();
        pump_until(&rig.app, "missing script reported", || {
            status(dir.path())["profiles"][&profile_name(&rig.app)]["error"]
                .as_str()
                .is_some_and(|e| e.contains("missing"))
                && settled(&scripts)
        });
        assert_eq!(rig.uninstalls.load(Ordering::SeqCst), 1);
        std::fs::write(ext.join("script.js"), "restored").unwrap();
        scripts.notice();
        pump_until(&rig.app, "reload after a repair", || {
            rig.installs.load(Ordering::SeqCst) == 3
                && status(dir.path())["profiles"][&profile_name(&rig.app)]["ok"] == json!(true)
                && settled(&scripts)
        });
        scripts.stop();
    }

    #[test]
    fn saved_status_is_checked_against_the_live_engine_and_its_profile_identity() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let name = profile_name(&rig.app);
        std::fs::write(
            scripts_dir(dir.path()).join(STATUS_FILE),
            serde_json::to_string(&json!({
                "version": 1,
                "generation": 1,
                "profiles": { name: { "ok": true } }
            }))
            .unwrap(),
        )
        .unwrap();
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "install despite a saved ok", || {
            rig.installs.load(Ordering::SeqCst) == 1
        });
        pump_until(&rig.app, "settled", || {
            settled(&scripts) && status_generation(dir.path()) == Some(1)
        });

        let default_profile = rig.app.store().snapshot().profile_order[0].clone();
        let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
        let replaced = {
            let mut bridge = rig.app.bridge.lock();
            let replaced = bridge.profiles.engine_of(&default_profile).unwrap();
            bridge.forget_native_profile(&default_profile);
            bridge.profiles.insert(default_profile, rebuilt);
            replaced
        };
        rig.engine
            .profile_command(replaced, ardia_engine::ProfileCommand::Release)
            .unwrap();
        *rig.loaded.lock() = None;
        scripts.sync();
        pump_until(&rig.app, "install into the rebuilt engine profile", || {
            rig.installs.load(Ordering::SeqCst) == 2
        });
        scripts.stop();
    }

    #[test]
    fn a_saved_status_that_matches_the_live_engine_is_adopted_without_reinstalling() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        *rig.loaded.lock() = Some(extension_path_string(dir.path()));
        let name = profile_name(&rig.app);
        std::fs::write(
            scripts_dir(dir.path()).join(STATUS_FILE),
            serde_json::to_string(&json!({
                "version": 1,
                "generation": 1,
                "profiles": { name: { "ok": true } }
            }))
            .unwrap(),
        )
        .unwrap();
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "verified", || {
            settled(&scripts)
                && scripts
                    .shared
                    .inner
                    .lock()
                    .applied
                    .values()
                    .any(|a| a.token.is_some())
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 0);
        scripts.stop();
    }

    #[test]
    fn the_folder_watcher_notices_in_place_edits_without_polling() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(
            &rig.app,
            dir.path().to_path_buf(),
            Options {
                watch_folder: true,
                ..FAST
            },
        );
        pump_until(&rig.app, "generation 1", || {
            rig.installs.load(Ordering::SeqCst) == 1 && status_generation(dir.path()) == Some(1)
        });
        assert!(scripts.shared.inner.lock().stream_live);
        let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
        crate::folder_watch::write_until_seen(
            |round| {
                std::fs::write(ext.join("script.js"), format!("edited {round}")).unwrap();
            },
            || {
                rig.app.pump();
                rig.installs.load(Ordering::SeqCst) >= 2
            },
            "the watcher to reload an in-place edit",
        );
        scripts.stop();
    }

    #[test]
    fn manifest_versions_follow_chromium_rules() {
        for good in [
            "1",
            "0.1",
            "1.2.3.4",
            "65535.0.0.1",
            "10.0",
            "0",
            "0.0.0",
            "1.002.3",
            "65536",
            "4294967295.1",
            "1.00",
        ] {
            assert!(chromium_version(good), "{good}");
        }
        for bad in [
            "",
            "invalid",
            "1.2.3.4.5",
            "01",
            "00.1",
            "4294967296",
            "1..2",
            "-1",
            "+1",
            "1.+2",
            "1.2a",
            " 1",
            "1.",
        ] {
            assert!(!chromium_version(bad), "{bad}");
        }
        let float_dir = tempfile::tempdir().unwrap();
        write_generation(float_dir.path(), 1, "x");
        let float_manifest = json!({
            "manifest_version": 3.0,
            "name": "n",
            "version": "1",
            "content_scripts": []
        });
        std::fs::write(
            scripts_dir(float_dir.path())
                .join(EXTENSION_DIR)
                .join(MANIFEST_FILE),
            float_manifest.to_string(),
        )
        .unwrap();
        assert!(matches!(
            read_folder(float_dir.path()).state,
            FolderState::Invalid { ref error, .. } if error == "manifest_version must be 3"
        ));
        let dir = tempfile::tempdir().unwrap();
        write_generation(dir.path(), 1, "x");
        let ext = scripts_dir(dir.path()).join(EXTENSION_DIR);
        let manifest = json!({
            "manifest_version": 3,
            "name": "n",
            "version": "invalid",
            "content_scripts": []
        });
        std::fs::write(ext.join(MANIFEST_FILE), manifest.to_string()).unwrap();
        assert!(matches!(
            read_folder(dir.path()).state,
            FolderState::Invalid { ref error, .. } if error.starts_with("version must be")
        ));
    }

    #[test]
    fn an_older_status_file_with_the_same_generation_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "generation 1", || {
            status(dir.path())["profiles"][&profile_name(&rig.app)]["ok"] == json!(true)
        });
        pump_until(&rig.app, "settled", || settled(&scripts));
        let current = read_status(dir.path()).unwrap();
        let stale = r#"{"version":1,"generation":1,"profiles":{}}"#;
        std::fs::write(scripts_dir(dir.path()).join(STATUS_FILE), stale).unwrap();
        scripts.notice();
        pump_until(&rig.app, "the status rewritten", || {
            read_status(dir.path()).as_deref() == Some(current.as_str())
        });
        scripts.stop();
    }

    #[test]
    fn stopping_leaves_watcher_teardown_to_the_worker() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        let scripts = UserScripts::start_with_options(
            &rig.app,
            dir.path().to_path_buf(),
            Options {
                watch_folder: true,
                ..FAST
            },
        );
        pump_until(&rig.app, "the first live stream", || {
            scripts.shared.inner.lock().stream_live
        });
        let watcher = scripts.watcher.clone();
        scripts.stop();
        pump_until(&rig.app, "the worker to drop the watcher", || {
            watcher.upgrade().is_none()
        });
    }

    #[cfg(unix)]
    #[test]
    fn the_path_tree_takes_a_real_shared_lock_that_a_writer_blocks() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(scripts_dir(dir.path())).unwrap();
        let tree = path_tree::Dir::open(&scripts_dir(dir.path())).unwrap();
        let reader = tree.lock_shared(LOCK_FILE).unwrap().expect("free");
        let second = tree.lock_shared(LOCK_FILE).unwrap().expect("shared");
        drop((reader, second));
        let writer = hold_writer_lock(dir.path());
        assert!(tree.lock_shared(LOCK_FILE).unwrap().is_none());
        drop(writer);
        assert!(tree.lock_shared(LOCK_FILE).unwrap().is_some());
        std::os::unix::fs::symlink(
            dir.path().join("elsewhere"),
            scripts_dir(dir.path()).join("linked.lock"),
        )
        .unwrap();
        assert!(tree.lock_shared("linked.lock").is_err());
    }

    #[test]
    fn dropping_the_controller_without_stop_ends_the_worker_even_while_control_is_off() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), false);
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let shared = Arc::downgrade(&scripts.shared);
        drop(scripts);
        pump_until(&rig.app, "worker exit", || shared.upgrade().is_none());
    }

    #[test]
    fn queued_engine_work_is_skipped_after_the_controller_stops() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let baseline = rig.app.queued_jobs();
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let deadline = Instant::now() + Duration::from_secs(10);
        while scripts.shared.inner.lock().request == 0 || rig.app.queued_jobs() <= baseline {
            assert!(Instant::now() < deadline, "the engine job was never queued");
            std::thread::sleep(Duration::from_millis(2));
        }
        let shared = Arc::downgrade(&scripts.shared);
        drop(scripts);
        pump_until(&rig.app, "worker exit", || shared.upgrade().is_none());
        pump_for(&rig.app, Duration::from_millis(50));
        assert_eq!(rig.installs.load(Ordering::SeqCst), 0);
        assert_eq!(read_status(dir.path()), None);
    }

    #[test]
    fn a_job_whose_profile_moved_to_another_folder_is_not_bound() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        let state = rig.app.store().snapshot();
        let profile = state.profile_order[0].clone();
        let engine = rig.app.engine_profile(&profile).unwrap();
        let planned = crate::reconcile::canonical_profile_folder(&state, &profile);
        let bound = |now: Option<EngineProfileId>, folder: &str| {
            still_bound(&state, now, &profile, folder, engine)
        };
        assert!(bound(Some(engine), &planned));
        assert!(!bound(Some(engine), "Profile Elsewhere"));
        let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
        assert!(!bound(Some(rebuilt), &planned));
        assert!(!bound(None, &planned));
    }

    #[test]
    fn a_profile_rebound_between_plan_and_dispatch_is_replanned_not_credited() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let baseline = rig.app.queued_jobs();
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let deadline = Instant::now() + Duration::from_secs(10);
        while scripts.shared.inner.lock().request == 0 || rig.app.queued_jobs() <= baseline {
            assert!(Instant::now() < deadline, "the engine job was never queued");
            std::thread::sleep(Duration::from_millis(2));
        }
        let default_profile = rig.app.store().snapshot().profile_order[0].clone();
        let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
        let replaced = {
            let mut bridge = rig.app.bridge.lock();
            let replaced = bridge.profiles.engine_of(&default_profile).unwrap();
            bridge.forget_native_profile(&default_profile);
            bridge.profiles.insert(default_profile, rebuilt);
            replaced
        };
        rig.engine
            .profile_command(replaced, ardia_engine::ProfileCommand::Release)
            .unwrap();
        pump_until(&rig.app, "install into the rebound profile", || {
            settled(&scripts) && profile_status(&rig, dir.path())["ok"] == json!(true)
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
        let credited: Vec<Option<EngineProfileId>> = scripts
            .shared
            .inner
            .lock()
            .applied
            .values()
            .map(|applied| applied.engine)
            .collect();
        assert_eq!(credited, [Some(rebuilt)]);
        scripts.stop();
    }

    #[test]
    fn a_profile_rebound_between_list_and_install_is_replanned_not_credited() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        let default_profile = rig.app.store().snapshot().profile_order[0].clone();
        let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
        let rebind_once = Arc::new(AtomicUsize::new(1));
        {
            let mock = Arc::downgrade(&rig.engine);
            let app = Arc::downgrade(&rig.app);
            let loaded = Arc::clone(&rig.loaded);
            let rebind_once = Arc::clone(&rebind_once);
            let profile = default_profile;
            rig.engine
                .set_service_handler("ac_extensions_list", move |profile_dir, _| {
                    profile_loaded(&mock, profile_dir)?;
                    if take_one(&rebind_once)
                        && let (Some(app), Some(mock)) = (app.upgrade(), mock.upgrade())
                    {
                        let replaced = {
                            let mut bridge = app.bridge.lock();
                            let replaced = bridge.profiles.engine_of(&profile).unwrap();
                            bridge.forget_native_profile(&profile);
                            bridge.profiles.insert(profile.clone(), rebuilt);
                            replaced
                        };
                        mock.profile_command(replaced, ardia_engine::ProfileCommand::Release)
                            .unwrap();
                    }
                    let list: Vec<Value> =
                        loaded.lock().iter().map(|path| copy(path, true)).collect();
                    Ok(json!({ "extensions": list }))
                });
        }
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "install into the rebound profile", || {
            settled(&scripts) && profile_status(&rig, dir.path())["ok"] == json!(true)
        });
        assert_eq!(rebind_once.load(Ordering::SeqCst), 0);
        assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
        let install_requests: Vec<String> = rig
            .engine
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                ardia_engine::mock::MockCall::Service {
                    name, profile_dir, ..
                } if name == "ac_extensions_install" => Some(profile_dir),
                _ => None,
            })
            .collect();
        assert_eq!(
            install_requests,
            [rig.engine.profile_info(rebuilt).unwrap().path]
        );
        let credited: Vec<Option<EngineProfileId>> = scripts
            .shared
            .inner
            .lock()
            .applied
            .values()
            .map(|applied| applied.engine)
            .collect();
        assert_eq!(credited, [Some(rebuilt)]);
        scripts.stop();
    }

    #[test]
    fn a_moved_result_keeps_its_owed_disable_for_the_old_folder() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        let targets = scripts_targets(&rig.app, &rig.app.store().snapshot());
        let folder = targets.keys().next().unwrap().clone();
        let default_profile = rig.app.store().snapshot().profile_order[0].clone();
        let rebuilt = futures::executor::block_on(rig.engine.load_profile("Rebuilt")).unwrap();
        {
            let mut bridge = rig.app.bridge.lock();
            bridge.forget_native_profile(&default_profile);
            bridge.profiles.insert(default_profile, rebuilt);
        }
        let app = Arc::downgrade(&rig.app);
        let settled_only = vec![(folder.clone(), Finished::settled(ScriptsOutcome::Disabled))];
        assert!(
            scripts
                .shared
                .still_bound_results(&app, &targets, settled_only)
                .is_empty()
        );
        assert!(!scripts.shared.inner.lock().owed.contains(&folder));
        let owing = vec![(
            folder.clone(),
            Finished::engine_failed(PROFILE_MOVED_MESSAGE).owing_disable(true),
        )];
        assert!(
            scripts
                .shared
                .still_bound_results(&app, &targets, owing)
                .is_empty()
        );
        assert!(scripts.shared.inner.lock().owed.contains(&folder));
        scripts.stop();
    }

    #[test]
    fn an_unfinished_install_is_reported_without_loading_and_finishing_it_applies() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        std::fs::write(scripts_dir(dir.path()).join(GENERATION_FILE), "2\n").unwrap();
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "unfinished install reported", || {
            status_generation(dir.path()) == Some(2)
                && profile_status(&rig, dir.path())["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("didn't finish"))
        });
        pump_until(&rig.app, "settled", || settled(&scripts));
        assert_eq!(rig.installs.load(Ordering::SeqCst), 0);
        write_generation(dir.path(), 2, "two");
        scripts.notice();
        pump_until(&rig.app, "the finished install applied", || {
            profile_status(&rig, dir.path())["ok"] == json!(true)
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
        scripts.stop();
    }

    #[cfg(unix)]
    #[test]
    fn failures_retry_on_one_bound_then_wait_for_the_next_change() {
        use std::os::unix::fs::PermissionsExt;
        #[derive(Clone, Copy, Debug)]
        enum Fault {
            WriterLock,
            StatusWrite,
            ReadOnlyDataFolder,
            EngineDown,
        }
        for fault in [
            Fault::WriterLock,
            Fault::StatusWrite,
            Fault::ReadOnlyDataFolder,
            Fault::EngineDown,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            std::fs::create_dir_all(&data).unwrap();
            let rig = rig(&data, true);
            let engine_failures = serve_list(&rig, 0, false);
            let mut lock = None;
            match fault {
                Fault::ReadOnlyDataFolder => {
                    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o555))
                        .unwrap();
                }
                _ => write_generation(&data, 1, "one"),
            }
            match fault {
                Fault::WriterLock => lock = Some(hold_writer_lock(&data)),
                Fault::StatusWrite => {
                    std::fs::create_dir_all(scripts_dir(&data).join(STATUS_FILE)).unwrap();
                }
                Fault::EngineDown => engine_failures.store(usize::MAX, Ordering::SeqCst),
                Fault::ReadOnlyDataFolder => {}
            }
            let scripts = UserScripts::start_with_options(&rig.app, data.clone(), FAST);
            pump_until(&rig.app, "retries to run out", || {
                let inner = scripts.shared.inner.lock();
                !inner.in_pass && inner.retry_at.is_none() && inner.attempts > RETRIES
            });
            let spent = passes(&scripts);
            assert!(spent <= u64::from(RETRIES) + 2, "{fault:?}: {spent}");
            pump_for(&rig.app, Duration::from_millis(100));
            assert_eq!(passes(&scripts), spent, "{fault:?} waits for a change");
            let installed = usize::from(matches!(fault, Fault::StatusWrite));
            assert_eq!(rig.installs.load(Ordering::SeqCst), installed, "{fault:?}");
            match fault {
                Fault::WriterLock => drop(lock.take()),
                Fault::StatusWrite => {
                    std::fs::remove_dir(scripts_dir(&data).join(STATUS_FILE)).unwrap();
                }
                Fault::ReadOnlyDataFolder => {
                    std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755))
                        .unwrap();
                    write_generation(&data, 1, "one");
                }
                Fault::EngineDown => engine_failures.store(0, Ordering::SeqCst),
            }
            scripts.notice();
            pump_until(&rig.app, "the change after the fault clears", || {
                profile_status(&rig, &data)["ok"] == json!(true)
            });
            scripts.stop();
        }
    }

    #[test]
    fn a_transient_engine_failure_is_retried_without_another_folder_change() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        serve_list(&rig, 1, false);
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "the retried install", || {
            profile_status(&rig, dir.path())["ok"] == json!(true)
        });
        assert_eq!(rig.installs.load(Ordering::SeqCst), 1);
        pump_until(&rig.app, "settled", || settled(&scripts));
        assert_eq!(scripts.shared.inner.lock().attempts, 0);
        scripts.stop();
    }

    #[derive(Clone, Copy)]
    struct Faults {
        loads: bool,
        refused_disables: usize,
        failing_lists_after_install: usize,
    }

    struct DisabledEngine {
        installs: Arc<AtomicUsize>,
        disables: Arc<AtomicUsize>,
        enabled: Arc<Mutex<bool>>,
    }

    fn disabled_engine(rig: &Rig, path: String, faults: Faults) -> DisabledEngine {
        let engine = DisabledEngine {
            installs: Arc::new(AtomicUsize::new(0)),
            disables: Arc::new(AtomicUsize::new(0)),
            enabled: Arc::new(Mutex::new(false)),
        };
        {
            let enabled = Arc::clone(&engine.enabled);
            let installs = Arc::clone(&engine.installs);
            let failures = AtomicUsize::new(faults.failing_lists_after_install);
            let mock = Arc::downgrade(&rig.engine);
            rig.engine
                .set_service_handler("ac_extensions_list", move |profile_dir, _| {
                    profile_loaded(&mock, profile_dir)?;
                    if installs.load(Ordering::SeqCst) > 0 && take_one(&failures) {
                        return Err(busy());
                    }
                    Ok(json!({ "extensions": [copy(&path, *enabled.lock())] }))
                });
        }
        {
            let enabled = Arc::clone(&engine.enabled);
            let installs = Arc::clone(&engine.installs);
            let mock = Arc::downgrade(&rig.engine);
            rig.engine
                .set_service_handler("ac_extensions_install", move |profile_dir, _| {
                    profile_loaded(&mock, profile_dir)?;
                    installs.fetch_add(1, Ordering::SeqCst);
                    if !faults.loads {
                        return Err(ardia_engine::EngineError::failed(
                            "Invalid value for 'content_scripts[0].matches[0]'.",
                        ));
                    }
                    *enabled.lock() = true;
                    Ok(json!({ "id": "scripts-ext-id" }))
                });
        }
        {
            let enabled = Arc::clone(&engine.enabled);
            let disables = Arc::clone(&engine.disables);
            let refusals = AtomicUsize::new(faults.refused_disables);
            let mock = Arc::downgrade(&rig.engine);
            rig.engine.set_service_handler(
                "ac_extensions_set_enabled",
                move |profile_dir, args| {
                    profile_loaded(&mock, profile_dir)?;
                    if args["enabled"] != json!(false) {
                        return Ok(json!({}));
                    }
                    if take_one(&refusals) {
                        return Err(busy());
                    }
                    disables.fetch_add(1, Ordering::SeqCst);
                    *enabled.lock() = false;
                    Ok(json!({}))
                },
            );
        }
        engine
    }

    #[test]
    fn a_copy_the_user_disabled_stays_disabled_when_the_engine_fails_around_the_disable() {
        let clean = Faults {
            loads: true,
            refused_disables: 0,
            failing_lists_after_install: 0,
        };
        for (case, faults, installs, disables, expected) in [
            ("clean", clean, 1, 1, "disabled"),
            (
                "disable refused once",
                Faults {
                    refused_disables: 1,
                    ..clean
                },
                2,
                1,
                "disabled",
            ),
            (
                "list after the disable fails once",
                Faults {
                    failing_lists_after_install: 1,
                    ..clean
                },
                2,
                2,
                "disabled",
            ),
            (
                "the new copy fails to load",
                Faults {
                    loads: false,
                    ..clean
                },
                1,
                0,
                "error",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let rig = rig(dir.path(), true);
            write_generation(dir.path(), 1, "one");
            let engine = disabled_engine(&rig, extension_path_string(dir.path()), faults);
            let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
            pump_until(&rig.app, case, || {
                !profile_status(&rig, dir.path())[expected].is_null() && settled(&scripts)
            });
            if expected == "error" {
                assert!(
                    profile_status(&rig, dir.path())["error"]
                        .as_str()
                        .is_some_and(|e| e.contains("matches")),
                    "{case}"
                );
            }
            assert_eq!(engine.installs.load(Ordering::SeqCst), installs, "{case}");
            assert_eq!(engine.disables.load(Ordering::SeqCst), disables, "{case}");
            assert!(!*engine.enabled.lock(), "{case}: the copy ends disabled");
            scripts.stop();
        }
    }

    #[test]
    fn a_disable_owed_when_control_turns_off_mid_install_is_finished_when_it_returns() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), false);
        write_generation(dir.path(), 1, "one");
        let engine = disabled_engine(
            &rig,
            extension_path_string(dir.path()),
            Faults {
                loads: true,
                refused_disables: 1,
                failing_lists_after_install: 0,
            },
        );
        let halt: Arc<Mutex<Option<Weak<Shared>>>> = Arc::new(Mutex::new(None));
        {
            let halt = Arc::clone(&halt);
            let installs = Arc::clone(&engine.installs);
            let enabled = Arc::clone(&engine.enabled);
            let mock = Arc::downgrade(&rig.engine);
            rig.engine
                .set_service_handler("ac_extensions_install", move |profile_dir, _| {
                    profile_loaded(&mock, profile_dir)?;
                    if installs.fetch_add(1, Ordering::SeqCst) == 0
                        && let Some(shared) = halt.lock().as_ref().and_then(Weak::upgrade)
                    {
                        shared.inner.lock().watching = false;
                    }
                    *enabled.lock() = true;
                    Ok(json!({ "id": "scripts-ext-id" }))
                });
        }
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        *halt.lock() = Some(Arc::downgrade(&scripts.shared));
        set_control(&rig, true);
        scripts.sync();
        pump_until(&rig.app, "the install that halts the pass", || {
            let inner = scripts.shared.inner.lock();
            engine.installs.load(Ordering::SeqCst) == 1 && !inner.in_pass && !inner.armed
        });
        assert!(
            *engine.enabled.lock(),
            "the refused disable left the copy on"
        );
        assert_eq!(read_status(dir.path()), None);
        scripts.sync();
        pump_until(&rig.app, "the owed disable finished", || {
            profile_status(&rig, dir.path())["disabled"] == json!(true)
        });
        assert!(!*engine.enabled.lock());
        assert!(scripts.shared.inner.lock().owed.is_empty());
        scripts.stop();
    }

    #[test]
    fn a_copy_the_user_disabled_is_reported_without_reinstalling_after_a_wake_or_control_toggle() {
        for (trigger, list_failures) in [("wake", 0), ("wake", 1), ("control", 0)] {
            let dir = tempfile::tempdir().unwrap();
            let rig = rig(dir.path(), true);
            write_generation(dir.path(), 1, "one");
            let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
            pump_until(&rig.app, "generation 1", || {
                profile_status(&rig, dir.path())["ok"] == json!(true) && settled(&scripts)
            });
            serve_list(&rig, list_failures, true);
            if trigger == "wake" {
                scripts.wake();
            } else {
                set_control(&rig, false);
                scripts.sync();
                set_control(&rig, true);
                scripts.sync();
            }
            pump_until(&rig.app, "the disabled copy reported", || {
                profile_status(&rig, dir.path())["disabled"] == json!(true)
            });
            assert_eq!(
                rig.installs.load(Ordering::SeqCst),
                1,
                "{trigger} with {list_failures} failed lists"
            );
            scripts.stop();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_scripts_folder_replaced_while_status_is_written_is_left_alone() {
        for after_lock in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let rig = rig(dir.path(), true);
            write_generation(dir.path(), 1, "one");
            let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
            let data = dir.path().to_path_buf();
            let fired = Arc::new(AtomicUsize::new(0));
            let hook = if after_lock {
                &scripts.shared.after_publish_lock
            } else {
                &scripts.shared.before_publish
            };
            {
                let fired = Arc::clone(&fired);
                *hook.lock() = Some(Arc::new(move || {
                    if fired.fetch_add(1, Ordering::SeqCst) == 0 {
                        std::fs::rename(scripts_dir(&data), data.join("Scripts-old")).unwrap();
                        write_generation(&data, 2, "two");
                    }
                }));
            }
            pump_until(&rig.app, "generation 2 in the new folder", || {
                status_generation(dir.path()) == Some(2)
            });
            assert!(
                std::fs::symlink_metadata(dir.path().join("Scripts-old").join(STATUS_FILE))
                    .is_err(),
                "after_lock {after_lock}"
            );
            scripts.stop();
        }
    }

    fn worker_state(scripts: &UserScripts) -> String {
        let shared = &scripts.shared;
        let inner = shared.inner.lock();
        let now = shared.now();
        let retry_in = inner.retry_at.map(|at| at.saturating_duration_since(now));
        format!(
            "watching {} armed {} stream_live {} rearm {} dirty {} in_pass {} verify_live {} \
             attempts {} retry_in {retry_in:?} passes {} request {} reply {:?} scripted_starts {}",
            inner.watching,
            inner.armed,
            inner.stream_live,
            inner.rearm,
            inner.dirty,
            inner.in_pass,
            inner.verify_live,
            inner.attempts,
            inner.passes,
            inner.request,
            inner.reply.as_ref().map(|(id, _)| *id),
            shared.scripted_starts.lock().len(),
        )
    }

    fn pump_scripts_until(
        rig: &Rig,
        scripts: &UserScripts,
        what: &str,
        follow_retries: bool,
        condition: impl Fn() -> bool,
    ) {
        let shared = &scripts.shared;
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            rig.app.pump();
            if condition() {
                return;
            }
            if follow_retries {
                let wait = {
                    let inner = shared.inner.lock();
                    inner
                        .retry_at
                        .map(|at| at.saturating_duration_since(shared.now()))
                };
                if let Some(wait) = wait {
                    shared.advance_clock(wait);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("timed out waiting for {what}: {}", worker_state(scripts));
    }

    fn step_scripted_starts(rig: &Rig, scripts: &UserScripts) {
        let shared = &scripts.shared;
        loop {
            let parked_ahead_of_the_clock = std::cell::Cell::new(None);
            pump_scripts_until(
                rig,
                scripts,
                "a refused start to wait on its retry",
                false,
                || {
                    let inner = shared.inner.lock();
                    if shared.scripted_starts.lock().is_empty() {
                        return true;
                    }
                    let parked = !inner.armed && inner.retry_at.is_some();
                    if parked {
                        parked_ahead_of_the_clock.set(Some(
                            !inner.stream_live && inner.retry_at > Some(shared.now()),
                        ));
                    }
                    parked
                },
            );
            let left = shared.scripted_starts.lock().len();
            if left == 0 {
                return;
            }
            assert_eq!(parked_ahead_of_the_clock.get(), Some(true));
            shared.advance_clock(shared.options.max_retry);
            pump_scripts_until(
                rig,
                scripts,
                "the retry to start the stream again",
                false,
                || shared.scripted_starts.lock().len() < left,
            );
        }
    }

    #[test]
    fn a_watcher_that_fails_to_start_is_retried_then_reconciles_without_it() {
        let refused_for_good: Vec<bool> =
            std::iter::repeat_n(false, RETRIES as usize + 1).collect();
        for (starts, live, spent) in [
            (vec![false, false, true], true, false),
            (refused_for_good, false, false),
            (vec![false, false, true], true, true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let rig = rig(dir.path(), false);
            write_generation(dir.path(), 1, "one");
            let scripts = UserScripts::start_with_options(
                &rig.app,
                dir.path().to_path_buf(),
                Options {
                    watch_folder: true,
                    ..FAST
                },
            );
            scripts.shared.advance_clock(Duration::ZERO);
            scripts.shared.scripted_starts.lock().push_back(true);
            set_control(&rig, true);
            scripts.sync();
            pump_scripts_until(&rig, &scripts, "the first live pass", true, || {
                scripts.shared.inner.lock().stream_live && status_generation(dir.path()) == Some(1)
            });
            pump_scripts_until(&rig, &scripts, "settled", true, || settled(&scripts));
            assert!(scripts.shared.scripted_starts.lock().is_empty());
            {
                let mut inner = scripts.shared.inner.lock();
                if spent {
                    inner.attempts = RETRIES;
                } else {
                    inner.stream_live = false;
                }
            }
            *scripts.shared.scripted_starts.lock() = starts.into();
            scripts
                .shared
                .refused_publishes
                .store(1, std::sync::atomic::Ordering::Release);
            scripts.wake();
            step_scripted_starts(&rig, &scripts);
            pump_scripts_until(&rig, &scripts, "armed again", true, || {
                let armed = {
                    let inner = scripts.shared.inner.lock();
                    inner.armed && inner.stream_live == live
                };
                armed && settled(&scripts)
            });
            assert_eq!(
                scripts
                    .shared
                    .refused_publishes
                    .load(std::sync::atomic::Ordering::Acquire),
                0
            );
            assert_eq!(scripts.shared.inner.lock().attempts, 0);
            write_generation(dir.path(), 2, "two");
            scripts.notice();
            pump_scripts_until(&rig, &scripts, "generation 2", true, || {
                status_generation(dir.path()) == Some(2)
            });
            scripts.stop();
        }
    }

    #[test]
    fn retries_back_off_on_the_injected_clock_up_to_one_bound() {
        let shared = Shared::new(PathBuf::new(), FAST);
        shared.inner.lock().watching = true;
        shared.advance_clock(Duration::ZERO);
        let start = shared.now();
        let mut waits = Vec::new();
        for _ in 0..RETRIES {
            assert!(shared.arm_retry());
            waits.push(shared.inner.lock().retry_at.unwrap() - start);
        }
        let mut expected = vec![FAST.max_retry; RETRIES as usize];
        expected[0] = FAST.first_retry;
        assert_eq!(waits, expected);
        assert!(!shared.arm_retry());
        assert_eq!(shared.inner.lock().retry_at, None);

        shared.clear_retry();
        assert!(shared.arm_retry());
        shared.advance_clock(FAST.first_retry);
        assert!(matches!(shared.next_step(), Step::Watch(true)));
        assert_eq!(shared.inner.lock().retry_at, None);
    }

    #[test]
    fn turning_control_off_mid_install_publishes_no_partial_status() {
        let dir = tempfile::tempdir().unwrap();
        let rig = rig(dir.path(), true);
        write_generation(dir.path(), 1, "one");
        {
            let app = Arc::downgrade(&rig.app);
            let installs = Arc::clone(&rig.installs);
            let mock = Arc::downgrade(&rig.engine);
            rig.engine
                .set_service_handler("ac_extensions_install", move |profile_dir, _| {
                    profile_loaded(&mock, profile_dir)?;
                    installs.fetch_add(1, Ordering::SeqCst);
                    if let Some(app) = app.upgrade() {
                        app.dispatch_action(ardia_state::Action::UpdateSettings {
                            patch: ardia_state::settings::SettingsPatch::new()
                                .set("cliControl", false),
                            from_sync: false,
                        })
                        .unwrap();
                    }
                    Ok(json!({ "id": "scripts-ext-id" }))
                });
        }
        let scripts = UserScripts::start_with_options(&rig.app, dir.path().to_path_buf(), FAST);
        pump_until(&rig.app, "the install that turns control off", || {
            rig.installs.load(Ordering::SeqCst) == 1 && settled(&scripts)
        });
        pump_for(&rig.app, Duration::from_millis(100));
        assert_eq!(read_status(dir.path()), None);
        scripts.stop();
    }
}
