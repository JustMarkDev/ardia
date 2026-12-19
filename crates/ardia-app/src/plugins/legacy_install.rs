use std::path::{Path, PathBuf};

use serde_json::Value;

#[cfg(unix)]
use super::os_fs::process_live_since;
use super::os_fs::{FileLock, TryLock};

pub const KNOWN_ROOTS: [&str; 2] = [
    "Library/Application Support/Ardia/CLI",
    ".local/share/ardia/cli",
];
pub const LOCK: &str = ".lock";
pub const CLI_HOME_KEY: &str = "cliHome";
const MAX_COMPONENT: usize = 64;
const SHARED_LOCK_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacySpec {
    pub program: String,
    pub root: String,
    pub current: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegacyInstall {
    pub owner: String,
    pub program: String,
    pub base: PathBuf,
    pub relative: String,
    pub current: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Adoption {
    #[default]
    None,
    Adopted,
    Already,
    Failed,
    Busy,
}

pub fn is_component(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_COMPONENT
        && text != "."
        && text != ".."
        && !text.contains('/')
        && !text.contains('\\')
        && !text.contains('\0')
}

pub fn is_known_root(root: &str) -> bool {
    KNOWN_ROOTS.contains(&root) && root.split('/').all(is_component)
}

pub fn parse_spec(value: &Value, reserved: &[String]) -> Option<LegacySpec> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let spec = LegacySpec {
        program: text("program")?,
        root: text("root")?,
        current: text("current")?,
    };
    (reserved.contains(&spec.program) && is_known_root(&spec.root) && is_component(&spec.current))
        .then_some(spec)
}

pub fn is_legacy_version(name: &str) -> bool {
    if !is_component(name) {
        return false;
    }
    let name = name.strip_suffix(".partial").unwrap_or(name);
    let (core, pre) = match name.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (name, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let numbers: Vec<&str> = core.split('.').collect();
    let core_ok = numbers.len() == 3 && numbers.iter().all(|n| digits(n));
    let pre_ok = pre.is_none_or(|pre| {
        pre.split_once('.').is_some_and(|(word, n)| {
            !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase()) && digits(n)
        })
    });
    core_ok && pre_ok
}

impl LegacyInstall {
    pub fn folder(&self) -> PathBuf {
        if self.relative.is_empty() {
            self.base.clone()
        } else {
            self.base.join(&self.relative)
        }
    }

    pub fn launcher(&self) -> PathBuf {
        self.folder()
            .join(&self.current)
            .join("bin")
            .join(&self.program)
    }
}

pub fn resolve(
    owner: &str,
    spec: &LegacySpec,
    home: Option<&Path>,
    isolated: bool,
    cli_home: Option<&str>,
) -> Option<LegacyInstall> {
    let (base, relative) = if isolated {
        let base = PathBuf::from(cli_home?);
        (base.is_absolute().then_some(base)?, String::new())
    } else {
        let xdg_data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        legacy_root_for(std::env::consts::OS, home, xdg_data_home.as_deref())?
    };
    Some(LegacyInstall {
        owner: owner.to_owned(),
        program: spec.program.clone(),
        base,
        relative,
        current: spec.current.clone(),
    })
}

pub fn legacy_root_for(
    os: &str,
    home: Option<&Path>,
    xdg_data_home: Option<&Path>,
) -> Option<(PathBuf, String)> {
    match os {
        "macos" => Some((home?.to_path_buf(), KNOWN_ROOTS[0].to_owned())),
        "windows" => None,
        _ => match xdg_data_home.filter(|path| path.is_absolute()) {
            Some(data_home) => Some((data_home.to_path_buf(), "ardia/cli".to_owned())),
            None => Some((home?.to_path_buf(), KNOWN_ROOTS[1].to_owned())),
        },
    }
}

enum LockState {
    Acquired(FileLock),
    Busy,
    Failed,
}

pub struct Held {
    root: Option<os::Root>,
    lock: Option<FileLock>,
    pub outcome: Adoption,
}

impl Held {
    pub fn held(&self) -> bool {
        self.lock.is_some() && matches!(self.outcome, Adoption::Adopted | Adoption::Already)
    }
}

pub fn installed(entry: &LegacyInstall) -> bool {
    let Some(root) = os::open_root(entry) else {
        return false;
    };
    os::read_pointer(&root, &entry.current).is_some_and(|target| {
        is_legacy_version(&target) && os::has_owned_launcher(&root, &target, &entry.program)
    })
}

fn same_pointer(target: &str, managed: &Path) -> bool {
    Path::new(target) == managed
}

fn lock_exclusive(root: &os::Root) -> LockState {
    let Some(mut file) = os::open_lock(root) else {
        return LockState::Failed;
    };
    let waiting_until = std::time::Instant::now() + SHARED_LOCK_GRACE;
    loop {
        match FileLock::try_acquire(file) {
            TryLock::Held(lock) => return LockState::Acquired(lock),
            TryLock::Failed(_) => return LockState::Failed,
            TryLock::Busy(again) => {
                if std::time::Instant::now() >= waiting_until {
                    return LockState::Busy;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                file = again;
            }
        }
    }
}

pub fn lock(entry: &LegacyInstall, managed: &Path) -> Held {
    let Some(root) = os::open_root(entry) else {
        return Held {
            root: None,
            lock: None,
            outcome: Adoption::None,
        };
    };
    let lock = match lock_exclusive(&root) {
        LockState::Acquired(lock) => lock,
        LockState::Busy => {
            return Held {
                root: None,
                lock: None,
                outcome: Adoption::Busy,
            };
        }
        LockState::Failed => {
            return Held {
                root: None,
                lock: None,
                outcome: Adoption::Failed,
            };
        }
    };
    let outcome = match os::read_pointer(&root, &entry.current) {
        None => Adoption::None,
        Some(target) if same_pointer(&target, managed) => Adoption::Already,
        Some(target)
            if is_legacy_version(&target)
                && os::has_owned_launcher(&root, &target, &entry.program) =>
        {
            Adoption::Adopted
        }
        Some(_) => Adoption::None,
    };
    Held {
        root: Some(root),
        lock: Some(lock),
        outcome,
    }
}

pub fn adopt_locked(held: &Held, entry: &LegacyInstall, managed: &Path) -> Adoption {
    let Some(root) = held.root.as_ref().filter(|_| held.held()) else {
        return Adoption::Failed;
    };
    let Some(target) = os::read_pointer(root, &entry.current) else {
        return Adoption::Failed;
    };
    let mut outcome = Adoption::Already;
    if !same_pointer(&target, managed) {
        if !is_legacy_version(&target) || !os::has_owned_launcher(root, &target, &entry.program) {
            return Adoption::Failed;
        }
        if !os::swap_pointer(root, &entry.current, managed)
            || !os::read_pointer(root, &entry.current)
                .as_deref()
                .is_some_and(|after| same_pointer(after, managed))
        {
            return Adoption::Failed;
        }
        outcome = Adoption::Adopted;
    }
    for name in os::list_entries(root)
        .into_iter()
        .filter(|n| is_legacy_version(n))
    {
        if !os::has_owned_launcher(root, &name, &entry.program) || os::is_leased(root, &name) {
            continue;
        }
        os::trash_version(root, &name);
    }
    outcome
}

#[cfg(unix)]
mod os {
    use std::ffi::{CStr, CString};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::{LOCK, LegacyInstall, is_component, process_live_since};
    use crate::plugins::programs::LEASES;

    pub(super) type Root = OwnedFd;

    fn rand_tag() -> String {
        uuid::Uuid::new_v4().simple().to_string()[..8].to_owned()
    }

    fn c_name(name: &str) -> Option<CString> {
        CString::new(name).ok()
    }

    fn open_dir_at(parent: RawFd, name: &str, follow: bool) -> Option<OwnedFd> {
        let name = c_name(name)?;
        let mut flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
        if !follow {
            flags |= libc::O_NOFOLLOW;
        }
        let fd = unsafe { libc::openat(parent, name.as_ptr(), flags) };
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }

    fn stat_fd(fd: RawFd) -> Option<libc::stat> {
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstat(fd, &mut info) } == 0).then_some(info)
    }

    fn stat_at(dir: RawFd, name: &str) -> Option<libc::stat> {
        let name = c_name(name)?;
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        (unsafe { libc::fstatat(dir, name.as_ptr(), &mut info, libc::AT_SYMLINK_NOFOLLOW) } == 0)
            .then_some(info)
    }

    fn is_type(info: &libc::stat, kind: libc::mode_t) -> bool {
        info.st_mode & libc::S_IFMT == kind
    }

    fn owned_folder_at(parent: RawFd, name: &str) -> Option<OwnedFd> {
        let fd = open_dir_at(parent, name, false)?;
        let info = stat_fd(fd.as_raw_fd())?;
        (is_type(&info, libc::S_IFDIR) && info.st_uid == unsafe { libc::geteuid() }).then_some(fd)
    }

    fn open_path(path: &Path) -> Option<OwnedFd> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let fd = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }

    pub(super) fn open_root(entry: &LegacyInstall) -> Option<Root> {
        if !entry.base.is_absolute() {
            return None;
        }
        if entry.relative.is_empty() {
            let parent = open_path(entry.base.parent()?)?;
            let name = entry.base.file_name()?.to_str()?;
            return owned_folder_at(parent.as_raw_fd(), name);
        }
        let mut fd = open_path(&entry.base)?;
        for part in entry.relative.split('/') {
            if !is_component(part) {
                return None;
            }
            fd = owned_folder_at(fd.as_raw_fd(), part)?;
        }
        Some(fd)
    }

    pub(super) fn open_lock(root: &Root) -> Option<std::fs::File> {
        let name = c_name(LOCK)?;
        let fd = unsafe {
            libc::openat(
                root.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC | libc::O_NOFOLLOW,
                0o644 as libc::c_uint,
            )
        };
        if fd < 0 {
            return None;
        }
        let lock = unsafe { OwnedFd::from_raw_fd(fd) };
        stat_fd(fd)
            .is_some_and(|info| {
                is_type(&info, libc::S_IFREG) && info.st_uid == unsafe { libc::geteuid() }
            })
            .then(|| std::fs::File::from(lock))
    }

    pub(super) fn read_pointer(root: &Root, name: &str) -> Option<String> {
        let name = c_name(name)?;
        let mut buffer = vec![0u8; libc::PATH_MAX as usize + 1];
        let count = unsafe {
            libc::readlinkat(
                root.as_raw_fd(),
                name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                libc::PATH_MAX as usize,
            )
        };
        if count <= 0 {
            return None;
        }
        buffer.truncate(count as usize);
        String::from_utf8(buffer).ok()
    }

    pub(super) fn swap_pointer(root: &Root, name: &str, target: &Path) -> bool {
        use crate::plugins::os_fs::{Swapped, pointer};
        pointer::replace_at(root, name, target.as_os_str().as_bytes(), None, || {}) == Swapped::Done
    }

    pub(super) fn has_owned_launcher(root: &Root, version: &str, program: &str) -> bool {
        let Some(folder) = owned_folder_at(root.as_raw_fd(), version) else {
            return false;
        };
        let Some(bin) = owned_folder_at(folder.as_raw_fd(), "bin") else {
            return false;
        };
        stat_at(bin.as_raw_fd(), program).is_some_and(|info| is_type(&info, libc::S_IFREG))
    }

    fn entries_at(dir: RawFd) -> Vec<String> {
        let copy = crate::posix::listing_copy(dir);
        if copy < 0 {
            return Vec::new();
        }
        let stream = unsafe { libc::fdopendir(copy) };
        if stream.is_null() {
            unsafe { libc::close(copy) };
            return Vec::new();
        }
        let mut names = Vec::new();
        loop {
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if let Ok(name) = name.to_str()
                && name != "."
                && name != ".."
            {
                names.push(name.to_owned());
            }
        }
        unsafe { libc::closedir(stream) };
        names
    }

    pub(super) fn list_entries(root: &Root) -> Vec<String> {
        entries_at(root.as_raw_fd())
    }

    pub(super) fn is_leased(root: &Root, version: &str) -> bool {
        let Some(folder) = owned_folder_at(root.as_raw_fd(), version) else {
            return false;
        };
        let Some(leases) = owned_folder_at(folder.as_raw_fd(), LEASES) else {
            return false;
        };
        let mut live = false;
        for name in entries_at(leases.as_raw_fd()) {
            let Some(pid) = name.parse::<u32>().ok().filter(|p| *p > 0) else {
                continue;
            };
            let Some(info) =
                stat_at(leases.as_raw_fd(), &name).filter(|i| is_type(i, libc::S_IFREG))
            else {
                continue;
            };
            let written = u64::try_from(info.st_mtime).unwrap_or(0);
            if process_live_since(pid, written) {
                live = true;
            } else if let Some(name) = c_name(&name) {
                unsafe { libc::unlinkat(leases.as_raw_fd(), name.as_ptr(), 0) };
            }
        }
        live
    }

    fn remove_tree_at(parent: RawFd, name: &str) {
        if let Some(folder) = owned_folder_at(parent, name) {
            for entry in entries_at(folder.as_raw_fd()) {
                match stat_at(folder.as_raw_fd(), &entry) {
                    Some(info) if is_type(&info, libc::S_IFDIR) => {
                        remove_tree_at(folder.as_raw_fd(), &entry)
                    }
                    Some(_) => {
                        if let Some(entry) = c_name(&entry) {
                            unsafe { libc::unlinkat(folder.as_raw_fd(), entry.as_ptr(), 0) };
                        }
                    }
                    None => {}
                }
            }
        }
        if let Some(name) = c_name(name) {
            unsafe { libc::unlinkat(parent, name.as_ptr(), libc::AT_REMOVEDIR) };
        }
    }

    pub(super) fn trash_version(root: &Root, name: &str) {
        if owned_folder_at(root.as_raw_fd(), name).is_none() {
            return;
        }
        let trash = format!(".trash-{}-{}", std::process::id(), rand_tag());
        let (Some(from), Some(to)) = (c_name(name), c_name(&trash)) else {
            return;
        };
        if unsafe {
            libc::renameat(
                root.as_raw_fd(),
                from.as_ptr(),
                root.as_raw_fd(),
                to.as_ptr(),
            )
        } != 0
        {
            return;
        }
        remove_tree_at(root.as_raw_fd(), &trash);
    }
}

#[cfg(not(unix))]
#[allow(dead_code)]
mod os {
    use std::path::Path;

    use super::LegacyInstall;

    pub(super) struct Root;

    pub(super) fn open_root(_entry: &LegacyInstall) -> Option<Root> {
        None
    }
    pub(super) fn open_lock(_root: &Root) -> Option<std::fs::File> {
        None
    }
    pub(super) fn read_pointer(_root: &Root, _name: &str) -> Option<String> {
        None
    }
    pub(super) fn swap_pointer(_root: &Root, _name: &str, _target: &Path) -> bool {
        false
    }
    pub(super) fn has_owned_launcher(_root: &Root, _version: &str, _program: &str) -> bool {
        false
    }
    pub(super) fn list_entries(_root: &Root) -> Vec<String> {
        Vec::new()
    }
    pub(super) fn is_leased(_root: &Root, _version: &str) -> bool {
        false
    }
    pub(super) fn trash_version(_root: &Root, _name: &str) {}
}

#[cfg(all(test, unix))]
pub(crate) mod tests;
