mod archive;
mod extract;
mod fetch;
mod metadata;
#[cfg(unix)]
#[path = "official/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "official/windows.rs"]
mod platform;
mod tree;

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use super::beneath::{Folder, file_stamp};
use super::folders::is_name;
use super::os_fs::{EntryKind, EntryStamp, FileLock, is_real_folder, is_reparse, pointer};
use super::v3::manifest::MANIFEST_FILE;
use crate::fs_modes::{NO_FOLLOW, NO_WAIT, OpenFlags, UnixMode, set_file_mode};

pub use archive::{Inflation, Limits, gunzip};
pub use extract::{
    CANCELLED, Pinned, PinnedFile, PinnedHasher, PinnedRead, Snapshot, Unpacked, sha256_file,
    snapshot, unpack, unpack_pinned,
};
use extract::{archive_payload, digest_lines};
pub(crate) use fetch::copy_local;
use fetch::failed;
pub use fetch::{
    DEADLINE, Download, FetchCause, FetchCode, FetchFailure, Fetched, HttpDownload, IDLE_TIMEOUT,
    fetch, verify_and_publish,
};
pub use metadata::{
    SOURCE_KEY, claimed_programs, folder_id, instance_source, instance_value, is_sha,
    read_manifest_text, refusal, sha_of_folder_id,
};
use platform::remove_sealed_file;
pub use tree::{TreeStamp, discard, is_sealed, seal, tree_pinned, tree_stamp};
#[cfg(test)]
pub use tree::{threads_that_hashed, tree_hashes_so_far};

pub const ACTIVE: &str = "active";
pub const ARCHIVE_SUFFIX: &str = ".tar.gz";
const CHUNK: usize = 1 << 20;
const MANIFEST_LIMIT: u64 = 256 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_suffix() -> String {
    format!("{}-{}", std::process::id(), uuid::Uuid::new_v4().simple())
}

fn real_folder(path: &Path) -> Option<PathBuf> {
    if !is_real_folder(path) {
        std::fs::DirBuilder::new()
            .recursive(true)
            .unix_mode(0o700)
            .create(path)
            .ok()?;
    }
    is_real_folder(path).then(|| path.to_path_buf())
}

#[derive(Clone, Debug)]
pub struct Store {
    pub root: PathBuf,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyProblem {
    Gone,
    Changed,
    Unreadable,
}

pub struct VerifiedCopy {
    pub path: PathBuf,
}

pub struct PinnedCopy {
    pub path: PathBuf,
    pub pinned: Arc<Pinned>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Stamp,
    Tree,
    Full,
}

type Stamp = Vec<(String, [u64; 9])>;

#[derive(Default)]
struct Known {
    stamp: Option<Stamp>,
    pinned: Option<Arc<Pinned>>,
    limits: Option<Limits>,
}

impl Known {
    fn under(&mut self, limits: Limits) -> &mut Self {
        if self.limits != Some(limits) {
            *self = Known {
                limits: Some(limits),
                ..Known::default()
            };
        }
        self
    }
}

static VERIFIED_STAMPS: parking_lot::Mutex<BTreeMap<PathBuf, Known>> =
    parking_lot::Mutex::new(BTreeMap::new());

const ARCHIVE_STAMP: &str = "\0archive";

#[derive(Default)]
struct WalkedCopy {
    stamp: Stamp,
    lines: Vec<(String, String)>,
}

fn folder_beneath(root: &Folder, relative: &str) -> Result<Folder, CopyProblem> {
    let mut parts = relative.split('/');
    let first = parts.next().ok_or(CopyProblem::Changed)?;
    let mut folder = root.folder_at(first).map_err(|_| CopyProblem::Changed)?;
    for part in parts {
        folder = folder.folder_at(part).map_err(|_| CopyProblem::Changed)?;
    }
    Ok(folder)
}

fn hash_at(
    folder: &Folder,
    name: &str,
    seen: &EntryStamp,
    limits: &Limits,
) -> Result<String, CopyProblem> {
    let mut file = folder
        .open_regular(name)
        .map_err(|_| CopyProblem::Unreadable)?;
    let before = file_stamp(&file).map_err(|_| CopyProblem::Unreadable)?;
    if !before.same_object(seen) {
        return Err(CopyProblem::Changed);
    }
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK];
    let mut read = 0u64;
    loop {
        let count = file
            .read(&mut buffer)
            .map_err(|_| CopyProblem::Unreadable)?;
        if count == 0 {
            break;
        }
        read += count as u64;
        if read > limits.expanded {
            return Err(CopyProblem::Changed);
        }
        hasher.update(&buffer[..count]);
    }
    if file_stamp(&file).map_err(|_| CopyProblem::Unreadable)? != before {
        return Err(CopyProblem::Changed);
    }
    Ok(hex(&hasher.finalize()))
}

fn walk_copy(
    root: &Folder,
    limits: &Limits,
    pinned: Option<&Pinned>,
) -> Result<WalkedCopy, CopyProblem> {
    let top = root.stamp().map_err(|_| CopyProblem::Unreadable)?;
    if top.writable || top.kind != EntryKind::Folder {
        return Err(CopyProblem::Changed);
    }
    let mut walked = WalkedCopy {
        stamp: vec![(String::new(), top.stamp)],
        lines: Vec::new(),
    };
    let mut pending = vec![(String::new(), top)];
    while let Some((relative, expected)) = pending.pop() {
        let inner;
        let folder = if relative.is_empty() {
            root
        } else {
            inner = folder_beneath(root, &relative)?;
            &inner
        };
        let opened = folder.stamp().map_err(|_| CopyProblem::Unreadable)?;
        if !opened.same_object(&expected) {
            return Err(CopyProblem::Changed);
        }
        for name in folder.all_names().map_err(|_| CopyProblem::Unreadable)? {
            let child = if relative.is_empty() {
                name.clone()
            } else {
                format!("{relative}/{name}")
            };
            if walked.stamp.len() > limits.entries || child.split('/').count() >= limits.depth {
                return Err(CopyProblem::Changed);
            }
            let entry = folder
                .entry_stamp(&name)
                .map_err(|_| CopyProblem::Unreadable)?
                .ok_or(CopyProblem::Changed)?;
            if entry.writable {
                return Err(CopyProblem::Changed);
            }
            match (entry.kind, pinned) {
                (EntryKind::Folder, _) => {
                    walked.lines.push((child.clone(), format!("d {child}\n")));
                    pending.push((child.clone(), entry));
                }
                (EntryKind::File, Some(pinned)) => {
                    let digest = hash_at(folder, &name, &entry, limits)?;
                    let executable = match entry.executable {
                        Some(executable) => executable,
                        None => pinned.file(&child).ok_or(CopyProblem::Changed)?.executable,
                    };
                    let mode = if executable { "755" } else { "644" };
                    walked
                        .lines
                        .push((child.clone(), format!("f {mode} {digest} {child}\n")));
                }
                (EntryKind::File, None) => {}
                (EntryKind::Other, _) => return Err(CopyProblem::Changed),
            }
            walked.stamp.push((child, entry.stamp));
        }
    }
    Ok(walked)
}

fn folder_absent(problem: &std::io::Error) -> bool {
    matches!(
        problem.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

fn archive_gone(problem: &std::io::Error) -> bool {
    if platform::is_archive_link_error(problem) {
        return true;
    }
    matches!(
        problem.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

fn archive_present(archive: &Path) -> Result<(), CopyProblem> {
    match std::fs::symlink_metadata(archive) {
        Ok(meta) if meta.is_file() && !is_reparse(&meta) => Ok(()),
        Ok(_) => Err(CopyProblem::Gone),
        Err(problem) if archive_gone(&problem) => Err(CopyProblem::Gone),
        Err(_) => Err(CopyProblem::Unreadable),
    }
}

fn archive_stamp(archive: &Path) -> Result<[u64; 9], CopyProblem> {
    let file = OpenOptions::new()
        .read(true)
        .open_flags(NO_FOLLOW | NO_WAIT)
        .open(archive)
        .map_err(|problem| {
            if archive_gone(&problem) {
                CopyProblem::Gone
            } else {
                CopyProblem::Unreadable
            }
        })?;
    let stamp = file_stamp(&file).map_err(|_| CopyProblem::Unreadable)?;
    if stamp.kind != EntryKind::File {
        return Err(CopyProblem::Gone);
    }
    Ok(stamp.stamp)
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Store {
            root,
            limits: Limits::default(),
        }
    }

    pub fn plugin_folder(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn copy_path(&self, name: &str, sha: &str) -> PathBuf {
        self.plugin_folder(name).join(sha)
    }

    pub fn archive_path(&self, name: &str, sha: &str) -> PathBuf {
        self.plugin_folder(name)
            .join(format!("{sha}{ARCHIVE_SUFFIX}"))
    }

    fn lock(&self, name: &str) -> Option<FileLock> {
        if !is_name(name) {
            return None;
        }
        real_folder(&self.root)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .unix_mode(0o600)
            .open_flags(NO_FOLLOW)
            .open(self.root.join(format!(".{name}.lock")))
            .ok()?;
        FileLock::acquire(file)
    }

    pub fn make_scratch(&self, name: &str, prefix: &str) -> Option<PathBuf> {
        if !is_name(name) {
            return None;
        }
        let folder = real_folder(&self.plugin_folder(name))?;
        let path = folder.join(format!("{prefix}{}", random_suffix()));
        std::fs::DirBuilder::new()
            .unix_mode(0o700)
            .create(&path)
            .ok()?;
        Some(path)
    }

    pub fn copy(&self, name: &str, sha: &str) -> Option<PathBuf> {
        self.checked_copy(name, sha).ok()
    }

    pub fn checked_copy(&self, name: &str, sha: &str) -> Result<PathBuf, CopyProblem> {
        self.verified_copy(name, sha, true).map(|copy| copy.path)
    }

    pub fn verified_copy(
        &self,
        name: &str,
        sha: &str,
        fresh: bool,
    ) -> Result<VerifiedCopy, CopyProblem> {
        self.verify(name, sha, if fresh { Check::Full } else { Check::Stamp })
    }

    pub fn launch_copy(&self, name: &str, sha: &str) -> Result<VerifiedCopy, CopyProblem> {
        self.verify(name, sha, Check::Tree)
    }

    fn verify(&self, name: &str, sha: &str, check: Check) -> Result<VerifiedCopy, CopyProblem> {
        if !is_name(name) || !is_sha(sha) {
            return Err(CopyProblem::Gone);
        }
        let path = self.copy_path(name, sha);
        let archive = self.archive_path(name, sha);
        archive_present(&archive)?;
        let archive_stamp = archive_stamp(&archive)?;
        let folder = Folder::open(&path).map_err(|_| CopyProblem::Gone)?;
        folder.id().map_err(|_| CopyProblem::Unreadable)?;
        let mut stamp = walk_copy(&folder, &self.limits, None)?.stamp;
        stamp.push((ARCHIVE_STAMP.to_owned(), archive_stamp));
        let known = VERIFIED_STAMPS
            .lock()
            .get(&path)
            .filter(|known| known.limits == Some(self.limits))
            .filter(|known| check == Check::Stamp && known.stamp.as_ref() == Some(&stamp))
            .and_then(|known| known.pinned.clone());
        let verified = match known {
            Some(pinned) => Ok(pinned),
            None => self.matches_archive(name, sha, &folder, check != Check::Tree),
        };
        let mut stamps = VERIFIED_STAMPS.lock();
        let kept = stamps.entry(path.clone()).or_default().under(self.limits);
        match verified {
            Ok(_) => {
                if check != Check::Tree {
                    kept.stamp = Some(stamp);
                }
                Ok(VerifiedCopy { path })
            }
            Err(problem) => {
                kept.stamp = None;
                Err(problem)
            }
        }
    }

    fn cached(&self, name: &str, sha: &str) -> Option<Arc<Pinned>> {
        VERIFIED_STAMPS
            .lock()
            .get(&self.copy_path(name, sha))
            .filter(|known| known.limits == Some(self.limits))
            .and_then(|known| known.pinned.clone())
    }

    fn pinned(&self, name: &str, sha: &str, recheck: bool) -> Result<Arc<Pinned>, CopyProblem> {
        let cached = self.cached(name, sha);
        if let Some(pinned) = cached.as_ref().filter(|_| !recheck) {
            return Ok(Arc::clone(pinned));
        }
        let scratch = self.plugin_folder(name);
        let archive = self.archive_path(name, sha);
        let held = snapshot(&archive, &scratch, &self.limits).ok_or(CopyProblem::Unreadable)?;
        if held.sha != sha {
            return Err(CopyProblem::Changed);
        }
        if let Some(pinned) = cached {
            return Ok(pinned);
        }
        let mut file = held.file;
        let pinned = Arc::new(
            archive_payload(&mut file, name, &scratch, &self.limits).ok_or(CopyProblem::Changed)?,
        );
        VERIFIED_STAMPS
            .lock()
            .entry(self.copy_path(name, sha))
            .or_default()
            .under(self.limits)
            .pinned = Some(Arc::clone(&pinned));
        Ok(pinned)
    }

    pub fn pinned_copy(&self, name: &str, sha: &str) -> Result<PinnedCopy, CopyProblem> {
        if !is_name(name) || !is_sha(sha) {
            return Err(CopyProblem::Gone);
        }
        archive_present(&self.archive_path(name, sha))?;
        let path = self.copy_path(name, sha);
        Folder::open(&path).map_err(|_| CopyProblem::Gone)?;
        let pinned = self.pinned(name, sha, false)?;
        Ok(PinnedCopy { path, pinned })
    }

    fn matches_archive(
        &self,
        name: &str,
        sha: &str,
        folder: &Folder,
        recheck: bool,
    ) -> Result<Arc<Pinned>, CopyProblem> {
        let pinned = self.pinned(name, sha, recheck)?;
        let found = digest_lines(walk_copy(folder, &self.limits, Some(&pinned))?.lines);
        if found == pinned.payload {
            Ok(pinned)
        } else {
            Err(CopyProblem::Changed)
        }
    }

    pub fn active_sha(&self, name: &str) -> Option<String> {
        if !is_name(name) {
            return None;
        }
        pointer::read(&self.plugin_folder(name), ACTIVE).filter(|sha| is_sha(sha))
    }

    pub fn publish(
        &self,
        name: &str,
        staged: &Path,
        archive: &mut File,
        sha: &str,
    ) -> Result<PathBuf, FetchFailure> {
        let refused = |cause: FetchCause, reason: String| failed(FetchCode::Failed, cause, reason);
        let Some(_held) = self.lock(name) else {
            discard(staged);
            return Err(refused(
                FetchCause::Folder,
                "its folder couldn't be locked".into(),
            ));
        };
        if let Some(existing) = self.copy(name, sha) {
            discard(staged);
            return Ok(existing);
        }
        let copy = self.copy_path(name, sha);
        let archive_path = self.archive_path(name, sha);
        if is_real_folder(&copy) {
            discard(&copy);
        }
        let _ = remove_sealed_file(&archive_path);
        let Some(folder) = real_folder(&self.plugin_folder(name)) else {
            discard(staged);
            return Err(refused(
                FetchCause::Folder,
                "its folder isn't one you own".into(),
            ));
        };
        let kept = folder.join(format!(".download-{}", random_suffix()));
        let written = (|| -> std::io::Result<()> {
            let mut out = OpenOptions::new()
                .write(true)
                .create_new(true)
                .unix_mode(0o600)
                .open_flags(NO_FOLLOW)
                .open(&kept)?;
            archive.seek(SeekFrom::Start(0))?;
            std::io::copy(archive, &mut out)?;
            set_file_mode(&out, 0o444)
        })();
        if let Err(e) = written.and_then(|_| std::fs::rename(&kept, &archive_path)) {
            let _ = std::fs::remove_file(&kept);
            discard(staged);
            return Err(refused(
                FetchCause::of_file(&e),
                format!("its download couldn't be kept ({e})"),
            ));
        }
        let placed = if copy.exists() {
            Err(FetchCause::Folder)
        } else {
            std::fs::rename(staged, &copy).map_err(|e| FetchCause::of_file(&e))
        };
        if let Err(cause) = placed {
            let _ = std::fs::remove_file(&archive_path);
            discard(staged);
            return Err(refused(cause, "its copy couldn't be put in place".into()));
        }
        if !seal(&copy) {
            discard(&copy);
            let _ = std::fs::remove_file(&archive_path);
            return Err(refused(
                FetchCause::Permission,
                "its copy couldn't be made read-only".into(),
            ));
        }
        if self.copy(name, sha).is_none() {
            discard(&copy);
            let _ = std::fs::remove_file(&archive_path);
            return Err(refused(
                FetchCause::Mismatch,
                "its copy doesn't match its download".into(),
            ));
        }
        Ok(copy)
    }

    pub fn remove(&self, name: &str) -> bool {
        let Some(_held) = self.lock(name) else {
            return false;
        };
        let folder = self.plugin_folder(name);
        match std::fs::symlink_metadata(&folder) {
            Err(problem) if folder_absent(&problem) => return true,
            Err(problem) => {
                log::warn!("[plugins] {name}'s downloaded copy couldn't be looked at: {problem}");
                return false;
            }
            Ok(_) => {}
        }
        if !is_real_folder(&folder) {
            return false;
        }
        discard(&folder);
        std::fs::symlink_metadata(&folder).is_err_and(|problem| folder_absent(&problem))
    }

    pub fn activate(&self, name: &str, sha: &str) -> bool {
        let Some(_held) = self.lock(name) else {
            return false;
        };
        self.copy(name, sha).is_some() && pointer::swap(&self.plugin_folder(name), ACTIVE, sha)
    }
}

#[cfg(all(test, unix))]
pub mod tests;

#[cfg(all(test, unix))]
#[path = "official/portable_tests.rs"]
mod portable_tests;
