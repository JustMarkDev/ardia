use std::collections::HashMap;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::control_peer::{
    BROWSER_EXECUTABLES, ControlPeer, PeerToken, start_time_in_stat, started_of, token_for,
};
use crate::control_scope::PerScope;

const UNHASHED_PEERS: &str = "control_linux_peer_unhashed";
const READ_CHUNK: usize = 64 * 1024;
const EXECUTABLE_HASH_LIMIT: u64 = 512 * 1024 * 1024;

impl PeerToken {
    pub(crate) fn belongs_to_current_user(&self) -> bool {
        self.0[1] == unsafe { libc::geteuid() }
    }
}

static OWN_EXECUTABLE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

pub fn remember_own_executable() {
    own_executable();
}

pub(crate) fn own_executable() -> Option<String> {
    OWN_EXECUTABLE
        .get_or_init(|| {
            std::fs::read_link("/proc/self/exe")
                .ok()?
                .into_os_string()
                .into_string()
                .ok()
        })
        .clone()
}

pub fn launched_from_own_install(own_executable: &str, peer: &str) -> bool {
    let own = std::path::Path::new(
        own_executable
            .strip_suffix(" (deleted)")
            .unwrap_or(own_executable),
    );
    let peer = std::path::Path::new(peer);
    if !own.is_absolute() || !peer.is_absolute() {
        return false;
    }
    peer == own
        || (peer.parent() == own.parent()
            && peer
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| BROWSER_EXECUTABLES.contains(&name)))
}

fn appimage_browser(path: &str) -> bool {
    path.starts_with('/')
        && path
            .strip_suffix("/lib/ardia/ardia")
            .and_then(|mount| mount.rsplit('/').next())
            .is_some_and(|name| {
                name.starts_with(".mount_") || name.starts_with("appimage_extracted_")
            })
}

pub(crate) fn same_appimage_browser(own: &str, peer: &ControlPeer, token: &PeerToken) -> bool {
    matches_appimage(own, peer, "/proc/self/exe") && alive(token)
}

fn matches_appimage(
    own: &str,
    peer: &ControlPeer,
    executable: impl AsRef<std::path::Path>,
) -> bool {
    let (Some(path), Some(hash)) = (peer.path.as_deref(), peer.cdhash.as_deref()) else {
        return false;
    };
    if !appimage_browser(own) || !appimage_browser(path) {
        return false;
    }
    std::fs::File::open(executable)
        .ok()
        .and_then(|mut file| executable_digest(&mut file, EXECUTABLE_HASH_LIMIT))
        .as_deref()
        == Some(hash)
}

pub(super) fn start_time(pid: i32) -> Option<u64> {
    let stat = crate::posix::read_lossy(format!("/proc/{pid}/stat"))?;
    start_time_in_stat(&stat)
}

pub fn peer_token(fd: std::os::fd::RawFd) -> Option<PeerToken> {
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let got = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut credentials as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    if got != 0 || length as usize != std::mem::size_of::<libc::ucred>() {
        ardia_telemetry::counts::count("cli_socket_peer_lookup_failures");
        return None;
    }
    let started = start_time(credentials.pid)?;
    token_for(credentials.uid, credentials.gid, credentials.pid, started)
}

pub fn alive(token: &PeerToken) -> bool {
    start_time(token.pid()).is_some_and(|started| started == started_of(token))
}

fn named_path(link: &str) -> Option<String> {
    std::fs::read_link(link)
        .ok()
        .and_then(|path| path.to_str().map(str::to_owned))
        .filter(|path| path.starts_with('/') && !path.ends_with(" (deleted)"))
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct FileVersion {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl FileVersion {
    fn of(meta: &std::fs::Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
            size: meta.size(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

const DIGEST_CACHE_LIMIT: usize = 256;

static DIGEST_CACHE: PerScope<HashMap<FileVersion, String>> = PerScope::new();

pub(super) fn executable_digest(file: &mut std::fs::File, limit: u64) -> Option<String> {
    let before = file.metadata().ok()?;
    if !before.file_type().is_file() || before.nlink() == 0 || before.len() > limit {
        return None;
    }
    let version = FileVersion::of(&before);
    if let Some(cached) = DIGEST_CACHE.with(|cache| cache.get(&version).cloned()) {
        return Some(cached);
    }
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; READ_CHUNK];
    let mut read = 0u64;
    loop {
        let got = match file.read(&mut chunk) {
            Ok(0) => break,
            Ok(got) => got,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        read += got as u64;
        if read > before.len() {
            return None;
        }
        hasher.update(&chunk[..got]);
    }
    let after = file.metadata().ok()?;
    let digest = (read == before.len() && after.nlink() > 0 && FileVersion::of(&after) == version)
        .then(|| format!("{:x}", hasher.finalize()))?;
    DIGEST_CACHE.with(|cache| {
        if cache.len() >= DIGEST_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(version, digest.clone());
    });
    Some(digest)
}

fn same_file(running: &std::fs::File, path: &str) -> bool {
    match (running.metadata(), std::fs::metadata(path)) {
        (Ok(running), Ok(named)) => running.dev() == named.dev() && running.ino() == named.ino(),
        _ => false,
    }
}

fn keyed_by_its_file(path: &str) -> bool {
    !crate::control_peer::acts_for_others(path)
        && !own_executable().is_some_and(|own| launched_from_own_install(&own, path))
}

const RUNNER_FOLDERS: &[&str] = &[
    "/usr/local/sbin",
    "/usr/local/bin",
    "/usr/sbin",
    "/usr/bin",
    "/sbin",
    "/bin",
];

fn runner_folders() -> Vec<std::path::PathBuf> {
    let searched = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    let mut folders: Vec<std::path::PathBuf> = Vec::new();
    for folder in RUNNER_FOLDERS
        .iter()
        .map(std::path::PathBuf::from)
        .chain(searched)
        .filter(|folder| folder.is_absolute())
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
    {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

struct RunningFile {
    device: u64,
    inode: u64,
    size: u64,
}

impl RunningFile {
    fn of(meta: &std::fs::Metadata) -> Self {
        Self {
            device: meta.dev(),
            inode: meta.ino(),
            size: meta.len(),
        }
    }
}

pub(super) fn copies_a_runner(
    folders: &[std::path::PathBuf],
    running: &std::fs::Metadata,
    digest: &str,
) -> bool {
    let running = RunningFile::of(running);
    folders.iter().any(|folder| {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            let Some(candidate) = path
                .to_str()
                .filter(|candidate| crate::control_peer::acts_for_others(candidate))
            else {
                return false;
            };
            let Ok(runner) = std::fs::metadata(candidate) else {
                return false;
            };
            if !runner.is_file() || runner.len() != running.size {
                return false;
            }
            (runner.dev(), runner.ino()) == (running.device, running.inode)
                || std::fs::File::open(candidate)
                    .ok()
                    .and_then(|mut file| executable_digest(&mut file, EXECUTABLE_HASH_LIMIT))
                    .is_some_and(|runner| runner == digest)
        })
    })
}

static RUNNER_SCANS: AtomicUsize = AtomicUsize::new(0);
const RUNNER_SCAN_LIMIT: usize = 16;
const RUNNER_SCAN_DEADLINE: Duration = Duration::from_secs(2);

struct ScanSlot(&'static AtomicUsize);

impl Drop for ScanSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn within<T: Send + 'static>(
    running: &'static AtomicUsize,
    limit: usize,
    deadline: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let taken = running.fetch_add(1, Ordering::AcqRel);
    let slot = ScanSlot(running);
    if taken >= limit {
        return None;
    }
    let (sender, finished) = std::sync::mpsc::sync_channel(1);
    let carried = crate::counted::carried();
    std::thread::Builder::new()
        .name("ardia-runner-scan".into())
        .spawn(move || {
            let _counting = carried.enter();
            let found = work();
            drop(slot);
            let _ = sender.send(found);
        })
        .ok()?;
    finished.recv_timeout(deadline).ok()
}

fn copies_a_runner_in_time(running: &std::fs::Metadata, digest: &str) -> Option<bool> {
    let running = running.clone();
    let digest = digest.to_owned();
    within(
        &RUNNER_SCANS,
        RUNNER_SCAN_LIMIT,
        RUNNER_SCAN_DEADLINE,
        move || copies_a_runner(&runner_folders(), &running, &digest),
    )
}

pub(super) type RunnerCheck = dyn Fn(&std::fs::Metadata, &str) -> Option<bool>;

#[derive(Debug, PartialEq, Eq)]
enum Identity {
    Hashed(String),
    NeverRemembered,
    Unverified,
}

fn fingerprint(link: &str, path: &str, runner_check: &RunnerCheck) -> Identity {
    let Ok(mut running) = std::fs::File::open(link) else {
        return Identity::Unverified;
    };
    let Some(digest) = executable_digest(&mut running, EXECUTABLE_HASH_LIMIT) else {
        return Identity::Unverified;
    };
    if named_path(link).as_deref() != Some(path) || !same_file(&running, path) {
        return Identity::Unverified;
    }
    let Ok(meta) = running.metadata() else {
        return Identity::Unverified;
    };
    match runner_check(&meta, &digest) {
        Some(false) => Identity::Hashed(digest),
        Some(true) => Identity::NeverRemembered,
        None => Identity::Unverified,
    }
}

pub fn resolve(token: &PeerToken) -> ControlPeer {
    resolve_checking(token, &copies_a_runner_in_time)
}

pub(super) fn resolve_checking(token: &PeerToken, runner_check: &RunnerCheck) -> ControlPeer {
    let pid = token.pid();
    let link = format!("/proc/{pid}/exe");
    let path = named_path(&link);
    let identity = match path.as_deref() {
        None => Identity::Unverified,
        Some(path) if !keyed_by_its_file(path) => Identity::NeverRemembered,
        Some(path) => fingerprint(&link, path, runner_check),
    };
    if !alive(token) {
        return ControlPeer::unknown(pid);
    }
    let cdhash = match identity {
        Identity::Hashed(digest) => Some(digest),
        Identity::NeverRemembered => None,
        Identity::Unverified => {
            ardia_telemetry::counts::count(UNHASHED_PEERS);
            None
        }
    };
    ControlPeer {
        path,
        cdhash,
        ..ControlPeer::unknown(pid)
    }
}

pub fn resolve_self() -> ControlPeer {
    ControlPeer {
        path: named_path("/proc/self/exe"),
        ..ControlPeer::unknown(std::process::id() as i32)
    }
}

pub fn signed_for_distribution() -> bool {
    false
}

#[cfg(test)]
#[path = "tests/linux.rs"]
pub(crate) mod linux_tests;
