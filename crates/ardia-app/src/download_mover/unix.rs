use std::collections::HashSet;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ardia_engine::DownloadItem;
use ardia_fs::atomic;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{
    DownloadMover, Identity, Inner, MoveResult, folder_components, is_sha256, name_with_suffix,
    safe_file_name,
};

pub(super) const STAGING_PREFIX: &str = ".ardia-moving-";
const MAX_COLLISIONS: u32 = 999;
const MAX_STAGING_TRIES: u32 = 16;
const HASH_CHUNK: usize = 1 << 20;

type StepHook = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub(super) struct State {
    home: PathBuf,
    step_hook: Mutex<Option<StepHook>>,
}

impl State {
    pub(super) fn new(home: PathBuf) -> Self {
        Self {
            home,
            step_hook: Mutex::new(None),
        }
    }
}

fn join_component(directory: &str, name: &str) -> String {
    if name.is_empty() {
        directory.to_owned()
    } else if directory.ends_with('/') {
        format!("{directory}{name}")
    } else {
        format!("{directory}/{name}")
    }
}

fn has_prefix(components: &[String], prefix: &[String]) -> bool {
    prefix.len() <= components.len() && components.iter().zip(prefix).all(|(a, b)| a == b)
}

fn directory_path(fd: &OwnedFd) -> Option<String> {
    atomic::directory_path(fd).map(|path| path.to_string_lossy().into_owned())
}

fn reason_for_missing_directory(dir: &OwnedFd, child: &str) -> &'static str {
    match atomic::fstat_at(dir, child) {
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => "folderMissing",
        Err(_) => "folderUnreadable",
        Ok(info) if atomic::is_symlink(&info) => "symlink",
        Ok(info) if !atomic::is_dir(&info) => "notAFolder",
        Ok(_) => "folderUnreadable",
    }
}

fn make_staging(source: &OwnedFd) -> Option<String> {
    for _ in 0..MAX_STAGING_TRIES {
        let child = format!(
            "{STAGING_PREFIX}{:016x}",
            uuid::Uuid::new_v4().as_u64_pair().0
        );
        match atomic::mkdir_at(source, &child, 0o700) {
            Ok(()) => return Some(child),
            Err(e) if e.raw_os_error() == Some(libc::EEXIST) => continue,
            Err(_) => return None,
        }
    }
    None
}

fn open_own_staging(source: &OwnedFd, child: &str) -> Option<OwnedFd> {
    let fd = atomic::open_dir_at(source, child).ok()?;
    let info = atomic::fstat(&fd).ok()?;
    let own = atomic::is_dir(&info)
        && info.st_uid == unsafe { libc::getuid() }
        && info.st_mode & 0o077 == 0;
    own.then_some(fd)
}

fn verified_at(dir: &OwnedFd, name: &str, identity: &Identity) -> bool {
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return false;
    }
    let Ok(entry) = atomic::fstat_at(dir, name) else {
        return false;
    };
    if !atomic::is_regular(&entry) || entry.st_nlink != 1 {
        return false;
    }
    let Ok(mut file) = atomic::open_file_at(dir, name) else {
        return false;
    };
    let Ok(opened) = atomic::fstat(&file) else {
        return false;
    };
    opened.st_dev == entry.st_dev
        && opened.st_ino == entry.st_ino
        && u64::try_from(opened.st_size).ok() == Some(identity.size)
        && sha256_of(&mut file).as_deref() == Some(identity.sha256.as_str())
}

fn sha256_of(file: &mut std::fs::File) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::{Read, Seek, SeekFrom};
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; HASH_CHUNK];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => hasher.update(&buffer[..count]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

impl State {
    pub(super) fn recover_entry(
        &self,
        inner: &Mutex<Inner>,
        id: &str,
        entry: &Value,
    ) -> Result<Option<String>, ()> {
        let text = |key: &str| entry.get(key).and_then(Value::as_str);
        let (Some(source), Some(staging), Some(name)) =
            (text("source"), text("staging"), text("name"))
        else {
            return Err(());
        };
        let Some(sha256) = text("sha256").filter(|v| is_sha256(Some(v))) else {
            return Err(());
        };
        let Some(size) = entry.get("size").and_then(Value::as_u64) else {
            return Err(());
        };
        let identity = Identity {
            sha256: sha256.to_owned(),
            size,
        };
        let given = Path::new(source);
        let named = given.file_name().and_then(|n| n.to_str());
        let staging_name = Path::new(staging).file_name().and_then(|n| n.to_str());
        let (Some(parent), Some(staging_name)) =
            (given.parent().and_then(Path::to_str), staging_name)
        else {
            return Err(());
        };
        if !given.is_absolute()
            || named != Some(name)
            || !staging_name.starts_with(STAGING_PREFIX)
            || staging_name.contains('/')
        {
            return Err(());
        }
        let Ok(source_dir) = atomic::open_dir(parent) else {
            return Err(());
        };
        let staged = open_own_staging(&source_dir, staging_name)
            .filter(|dir| directory_path(dir).as_deref() == Some(staging));
        let swapped = staged.is_none() && atomic::fstat_at(&source_dir, staging_name).is_ok();
        let folder = text("folder");
        let placed = text("placed").and_then(|placed| {
            let placed_name = Path::new(placed).file_name()?.to_str()?;
            let destination = self.open_folder_no_follow(folder?)?;
            verified_at(&destination, placed_name, &identity).then(|| {
                let directory = directory_path(&destination)?;
                Some(join_component(&directory, placed_name))
            })?
        });
        let staged_file = staged
            .as_ref()
            .is_some_and(|dir| atomic::fstat_at(dir, name).is_ok());
        let placed = placed.or_else(|| {
            let source_gone = atomic::fstat_at(&source_dir, name)
                .is_err_and(|e| e.raw_os_error() == Some(libc::ENOENT));
            if swapped || staged_file || !source_gone {
                return None;
            }
            let destination = self.open_folder_no_follow(folder?)?;
            let found = Self::placed_before_a_crash(inner, &destination, name, &identity)?;
            ardia_telemetry::counts::count("cli_download_moves_found_after_crash");
            Some(found)
        });
        let recovered = match (placed, &staged) {
            (Some(placed), _) => {
                inner.lock().remember(id, source, &placed);
                Ok(Some(placed))
            }
            (None, Some(staging_dir)) if verified_at(staging_dir, name, &identity) => {
                let source_free = atomic::fstat_at(&source_dir, name)
                    .is_err_and(|e| e.raw_os_error() == Some(libc::ENOENT));
                if source_free
                    && atomic::rename_excl_at(staging_dir, name, &source_dir, name).is_ok()
                {
                    Ok(None)
                } else {
                    let kept = directory_path(staging_dir)
                        .map(|directory| join_component(&directory, name));
                    if let Some(kept) = &kept {
                        inner.lock().remember(id, source, kept);
                    }
                    Ok(kept)
                }
            }
            _ => Err(()),
        };
        if staged.is_some() {
            let _ = atomic::remove_dir_at(&source_dir, staging_name);
        }
        recovered
    }

    fn placed_before_a_crash(
        inner: &Mutex<Inner>,
        destination: &OwnedFd,
        name: &str,
        identity: &Identity,
    ) -> Option<String> {
        let directory = directory_path(destination)?;
        let claimed: HashSet<String> = inner.lock().moved.iter().map(|m| m.to.clone()).collect();
        let safe = safe_file_name(name);
        (0..=MAX_COLLISIONS)
            .map(|n| {
                if n == 0 {
                    safe.clone()
                } else {
                    name_with_suffix(&safe, &format!(" ({n})"))
                }
            })
            .filter(|candidate| atomic::fstat_at(destination, candidate).is_ok())
            .map(|candidate| (join_component(&directory, &candidate), candidate))
            .filter(|(path, candidate)| {
                !claimed.contains(path) && verified_at(destination, candidate, identity)
            })
            .map(|(path, _)| path)
            .next_back()
    }

    fn open_folder_no_follow(&self, folder: &str) -> Option<OwnedFd> {
        let components = folder_components(folder)?;
        let mut directory = atomic::open_dir(self.home.to_str()?).ok()?;
        for name in &components {
            directory = atomic::open_dir_at(&directory, name).ok()?;
        }
        Some(directory)
    }
}

impl DownloadMover {
    #[cfg(test)]
    pub(super) fn set_step_hook(&self, hook: Option<StepHook>) {
        *self.platform.step_hook.lock() = hook;
    }

    fn journal(&self, id: &str, entry: Option<Value>) {
        {
            let mut inner = self.inner.lock();
            match entry {
                Some(entry) => inner.journal.insert(id.to_owned(), entry),
                None => inner.journal.remove(id),
            };
        }
        self.save(true);
    }

    fn step(&self, name: &str, staging: &OwnedFd) {
        let hook = self.platform.step_hook.lock().clone();
        if let Some(hook) = hook {
            hook(name, &directory_path(staging).unwrap_or_default());
        }
    }

    pub(super) fn relocate(
        &self,
        id: &str,
        record: &DownloadItem,
        identity: &Identity,
        approved: &[Vec<String>],
        path: &str,
        folder: &str,
    ) -> MoveResult {
        let Some(components) = folder_components(folder) else {
            return MoveResult::failure("folderNotAllowed");
        };
        let downloads = vec!["Downloads".to_owned()];
        let root_length = approved
            .iter()
            .chain(std::iter::once(&downloads))
            .filter(|root| has_prefix(&components, root))
            .map(Vec::len)
            .max()
            .unwrap_or(0);
        if root_length == 0 {
            return MoveResult::failure("folderNotAllowed");
        }

        let Some(home) = self.platform.home.to_str() else {
            return MoveResult::failure("folderUnreadable");
        };
        let Ok(mut destination) = atomic::open_dir(home) else {
            return MoveResult::failure("folderUnreadable");
        };
        for (i, name) in components.iter().enumerate() {
            let mut next = atomic::open_dir_at(&destination, name);
            if next
                .as_ref()
                .is_err_and(|e| e.raw_os_error() == Some(libc::ENOENT))
                && i + 1 >= root_length
            {
                if let Err(problem) = atomic::mkdir_at(&destination, name, 0o755)
                    && problem.raw_os_error() != Some(libc::EEXIST)
                {
                    return MoveResult::failure("folderNotCreated");
                }
                next = atomic::open_dir_at(&destination, name);
            }
            match next {
                Ok(fd) => destination = fd,
                Err(_) => {
                    return MoveResult::failure(reason_for_missing_directory(&destination, name));
                }
            }
        }

        let given = Path::new(path);
        let (Some(source_name), Some(parent)) = (
            given.file_name().and_then(|n| n.to_str()),
            given.parent().and_then(Path::to_str),
        ) else {
            return MoveResult::failure("missing");
        };
        let Ok(source) = atomic::open_dir(parent) else {
            return MoveResult::failure("missing");
        };
        let Ok(entry) = atomic::fstat_at(&source, source_name) else {
            return MoveResult::failure("missing");
        };
        if !atomic::is_regular(&entry) {
            return MoveResult::failure("notAFile");
        }
        if entry.st_nlink != 1 {
            return MoveResult::failure("linked");
        }
        let (Ok(source_dir), Ok(destination_dir)) =
            (atomic::fstat(&source), atomic::fstat(&destination))
        else {
            return MoveResult::failure("failed");
        };
        if source_dir.st_dev == destination_dir.st_dev
            && source_dir.st_ino == destination_dir.st_ino
        {
            return MoveResult::Moved {
                path: path.to_owned(),
                event: None,
            };
        }
        if source_dir.st_dev != destination_dir.st_dev {
            return MoveResult::failure("crossesVolumes");
        }

        let Some(staging_name) = make_staging(&source) else {
            return MoveResult::failure("failed");
        };
        let Some(staging) = open_own_staging(&source, &staging_name) else {
            return MoveResult::failure("failed");
        };
        let mut journal = json!({
            "source": path,
            "staging": directory_path(&staging).unwrap_or_default(),
            "name": source_name,
            "sha256": identity.sha256,
            "size": identity.size,
            "folder": folder,
        });
        self.journal(id, Some(journal.clone()));
        let finish = || {
            let _ = atomic::remove_dir_at(&source, &staging_name);
            self.journal(id, None);
        };
        let keep_staged = |reason: &'static str, name: &str| -> MoveResult {
            let staged_path = directory_path(&staging).map(|d| join_component(&d, name));
            if let Some(staged) = &staged_path
                && name == source_name
            {
                {
                    let mut inner = self.inner.lock();
                    inner.remember(id, path, staged);
                    inner.relocate_record(id, staged);
                }
                self.save(false);
            }
            self.journal(id, None);
            MoveResult::staged(reason, staged_path)
        };
        let give_back = |reason: &'static str| -> MoveResult {
            if atomic::rename_excl_at(&staging, source_name, &source, source_name).is_err() {
                return keep_staged(reason, source_name);
            }
            finish();
            MoveResult::failure(reason)
        };

        if let Err(problem) = atomic::rename_excl_at(&source, source_name, &staging, source_name) {
            finish();
            return MoveResult::failure(if problem.raw_os_error() == Some(libc::ENOENT) {
                "missing"
            } else {
                "failed"
            });
        }
        self.step("claimed", &staging);

        let Ok(mut claimed) = atomic::open_file_at(&staging, source_name) else {
            return give_back("changed");
        };
        let verified = match atomic::fstat(&claimed) {
            Ok(info) if atomic::is_regular(&info) => info,
            _ => return give_back("changed"),
        };
        if verified.st_nlink != 1 {
            return give_back("linked");
        }
        if u64::try_from(verified.st_size).ok() != Some(identity.size)
            || sha256_of(&mut claimed).as_deref() != Some(identity.sha256.as_str())
        {
            return give_back("changed");
        }
        drop(claimed);
        self.step("verified", &staging);

        let safe = safe_file_name(source_name);
        let mut placed = None;
        for n in 0..=MAX_COLLISIONS {
            let candidate = if n == 0 {
                safe.clone()
            } else {
                name_with_suffix(&safe, &format!(" ({n})"))
            };
            match atomic::rename_excl_at(&staging, source_name, &destination, &candidate) {
                Ok(()) => {
                    placed = Some(candidate);
                    break;
                }
                Err(problem) => match problem.raw_os_error() {
                    Some(libc::EEXIST) => continue,
                    Some(libc::ENOENT) => return keep_staged("changed", ""),
                    Some(libc::EXDEV) => return give_back("crossesVolumes"),
                    _ => return give_back("failed"),
                },
            }
        }
        let Some(placed) = placed else {
            return give_back("tooManyCollisions");
        };
        self.step("renamed", &staging);
        let directory = directory_path(&destination).unwrap_or_else(|| {
            join_component(&self.platform.home.to_string_lossy(), &components.join("/"))
        });
        let final_path = join_component(&directory, &placed);
        journal["placed"] = json!(final_path);
        self.journal(id, Some(journal));
        self.step("placed", &staging);

        let landed = atomic::fstat_at(&destination, &placed).ok();
        let same_file = landed
            .as_ref()
            .is_some_and(|l| l.st_dev == verified.st_dev && l.st_ino == verified.st_ino);
        if !same_file {
            let stray = format!("not-{source_name}");
            let staged = keep_staged("changed", "");
            if landed.is_none()
                || atomic::rename_excl_at(&destination, &placed, &staging, &stray).is_ok()
            {
                return staged;
            }
            return match staged {
                MoveResult::Failed {
                    reason,
                    staged_path,
                    ..
                } => MoveResult::Failed {
                    reason,
                    staged_path,
                    stray_path: Some(final_path),
                },
                moved @ MoveResult::Moved { .. } => moved,
            };
        }
        if landed.is_some_and(|l| l.st_nlink != 1) {
            if atomic::rename_excl_at(&destination, &placed, &staging, source_name).is_ok() {
                return give_back("linked");
            }
            self.journal(id, None);
            return MoveResult::staged("linked", Some(final_path));
        }

        let event = {
            let mut inner = self.inner.lock();
            inner.remember(id, path, &final_path);
            let mut event = record.clone();
            event.path = final_path.clone();
            event.filename = placed;
            inner.records.insert(id.to_owned(), event.clone());
            event
        };
        self.save(false);
        finish();
        MoveResult::Moved {
            path: final_path,
            event: Some(event),
        }
    }
}
