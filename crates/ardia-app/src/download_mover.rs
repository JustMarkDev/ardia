use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ardia_engine::DownloadItem;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

pub const STORE_FILE: &str = "download-moves.json";
const MAX_MOVED: usize = 200;
const MAX_RECORDS: usize = 1000;
const MAX_NAME_BYTES: usize = 255;
const MAX_KEPT_EXTENSION: usize = 24;

#[derive(Clone, Debug, PartialEq)]
pub enum MoveResult {
    Moved {
        path: String,
        event: Option<DownloadItem>,
    },
    Failed {
        reason: &'static str,
        staged_path: Option<String>,
        stray_path: Option<String>,
    },
}

impl MoveResult {
    fn failure(reason: &'static str) -> Self {
        Self::staged(reason, None)
    }

    fn staged(reason: &'static str, staged_path: Option<String>) -> Self {
        Self::Failed {
            reason,
            staged_path,
            stray_path: None,
        }
    }

    pub fn reason(&self) -> &'static str {
        match self {
            Self::Moved { .. } => "ok",
            Self::Failed { reason, .. } => reason,
        }
    }

    pub fn landed(&self) -> Option<&str> {
        match self {
            Self::Moved { path, .. } => Some(path),
            Self::Failed { staged_path, .. } => staged_path.as_deref(),
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            Self::Moved { path, .. } => json!({ "ok": true, "path": path }),
            Self::Failed {
                reason,
                staged_path,
                stray_path,
            } => {
                let mut out = json!({ "ok": false, "reason": reason });
                if let Some(staged) = staged_path {
                    out["stagedPath"] = json!(staged);
                }
                if let Some(stray) = stray_path {
                    out["strayPath"] = json!(stray);
                }
                out
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Moved {
    id: String,
    from: String,
    to: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    sha256: String,
    size: u64,
}

#[derive(Default)]
struct Inner {
    approved: Vec<Vec<String>>,
    records: HashMap<String, DownloadItem>,
    record_order: VecDeque<String>,
    identities: HashMap<String, Identity>,
    moved: Vec<Moved>,
    journal: Map<String, Value>,
    in_flight: HashSet<String>,
}

impl Inner {
    fn moved_entry_for(&self, id: &str) -> Option<&Moved> {
        self.moved.iter().rev().find(|m| m.id == id)
    }

    fn remember(&mut self, id: &str, from: &str, to: &str) {
        let from = self
            .moved_entry_for(id)
            .map_or_else(|| from.to_owned(), |m| m.from.clone());
        self.moved.push(Moved {
            id: id.to_owned(),
            from,
            to: to.to_owned(),
        });
        if self.moved.len() > MAX_MOVED {
            let extra = self.moved.len() - MAX_MOVED;
            self.moved.drain(..extra);
        }
    }

    fn relocate_record(&mut self, id: &str, to: &str) {
        if let Some(record) = self.records.get_mut(id) {
            record.path = to.to_owned();
            record.filename = last_component(to);
        }
    }
}

pub struct DownloadMover {
    #[cfg(unix)]
    home: PathBuf,
    store: Option<PathBuf>,
    inner: Mutex<Inner>,
    saving: Mutex<()>,
    #[cfg(unix)]
    step_hook: Mutex<Option<unix_ops::StepHook>>,
}

fn last_component(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return path.to_owned();
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed).to_owned()
}

fn read_store(path: &Path) -> (Vec<Moved>, Map<String, Value>) {
    let Some(doc) = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return Default::default();
    };
    let moved = doc
        .get("moved")
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    Some(Moved {
                        id: entry.get("id")?.as_str()?.to_owned(),
                        from: entry.get("from")?.as_str()?.to_owned(),
                        to: entry.get("to")?.as_str()?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let journal = doc
        .get("journal")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    (moved, journal)
}

pub fn folder_components(folder: &str) -> Option<Vec<String>> {
    let rest = folder.strip_prefix("~/")?.trim_end_matches('/');
    if rest.is_empty() {
        return None;
    }
    let parts: Vec<String> = rest.split('/').map(str::to_owned).collect();
    parts
        .iter()
        .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains('\0'))
        .then_some(parts)
}

fn is_sha256(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v.len() == 64
            && v.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn truncated(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut kept = String::new();
    for c in text.chars() {
        if kept.len() + c.len_utf8() > max_bytes {
            break;
        }
        kept.push(c);
    }
    kept
}

fn path_extension(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at + 1..]),
        _ => (name, ""),
    }
}

fn split_name(name: &str) -> (String, String) {
    let (base, ext) = path_extension(name);
    let (mut base, mut ext) = (base.to_owned(), ext.to_owned());
    if !ext.is_empty() {
        let (inner_base, inner_ext) = path_extension(&base);
        if inner_ext.eq_ignore_ascii_case("tar") {
            ext = format!("tar.{ext}");
            base = inner_base.to_owned();
        }
    }
    if base.is_empty() || ext.encode_utf16().count() > MAX_KEPT_EXTENSION {
        return (name.to_owned(), String::new());
    }
    (base, ext)
}

fn name_with_suffix(name: &str, suffix: &str) -> String {
    let (stem, ext) = split_name(name);
    let tail = if ext.is_empty() {
        suffix.to_owned()
    } else {
        format!("{suffix}.{ext}")
    };
    let room = MAX_NAME_BYTES - tail.len().min(MAX_NAME_BYTES - 1);
    truncated(&stem, room) + &tail
}

pub fn safe_file_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| {
            let u = *c as u32;
            !(u < 0x20
                || u == 0x7F
                || (0x202A..=0x202E).contains(&u)
                || (0x2066..=0x2069).contains(&u)
                || u == 0x200E
                || u == 0x200F
                || u == 0xFEFF)
        })
        .map(|c| if c == '/' || c == ':' { '_' } else { c })
        .collect();
    let mut trimmed = clean.trim();
    while let Some(rest) = trimmed.strip_prefix('.') {
        trimmed = rest.trim();
    }
    if trimmed.is_empty() {
        return "download".to_owned();
    }
    if trimmed.len() <= MAX_NAME_BYTES {
        return trimmed.to_owned();
    }
    name_with_suffix(trimmed, "")
}

impl DownloadMover {
    pub fn new(home: PathBuf, store: Option<PathBuf>) -> Self {
        let (mover, journal) = Self::open(home, store);
        let _ = mover.recover(journal);
        mover
    }

    pub fn open(home: PathBuf, store: Option<PathBuf>) -> (Self, Map<String, Value>) {
        let (moved, journal) = store.as_deref().map(read_store).unwrap_or_default();
        #[cfg(not(unix))]
        let _ = home;
        let mover = Self {
            #[cfg(unix)]
            home,
            store,
            inner: Mutex::new(Inner {
                moved,
                journal: journal.clone(),
                ..Inner::default()
            }),
            saving: Mutex::new(()),
            #[cfg(unix)]
            step_hook: Mutex::new(None),
        };
        (mover, journal)
    }

    pub fn recover(&self, journal: Map<String, Value>) -> Vec<(String, String)> {
        self.reconcile_journal(journal)
    }

    fn save(&self, sync: bool) {
        let Some(store) = self.store.as_deref() else {
            return;
        };
        let _saving = self.saving.lock();
        let doc = {
            let inner = self.inner.lock();
            json!({
                "moved": inner.moved.iter().map(|m| json!({ "id": m.id, "from": m.from, "to": m.to })).collect::<Vec<_>>(),
                "journal": inner.journal,
            })
        };
        let written = (|| -> std::io::Result<()> {
            let tmp = store.with_extension("json.tmp");
            let bytes = serde_json::to_vec(&doc).map_err(std::io::Error::other)?;
            {
                use std::io::Write;
                let mut file = std::fs::File::create(&tmp)?;
                file.write_all(&bytes)?;
                if sync {
                    file.sync_all()?;
                }
            }
            std::fs::rename(&tmp, store)
        })();
        if let Err(problem) = written {
            log::warn!("[automation] couldn't save the moved downloads: {problem}");
        }
    }

    fn reconcile_journal(&self, journal: Map<String, Value>) -> Vec<(String, String)> {
        let mut relocated = Vec::new();
        if journal.is_empty() {
            return relocated;
        }
        for (id, entry) in &journal {
            #[cfg(unix)]
            match self.recover_entry(id, entry) {
                Err(()) => ardia_telemetry::counts::count("cli_download_journal_entries_refused"),
                Ok(Some(landed)) => relocated.push((id.clone(), landed)),
                Ok(None) => {}
            }
            #[cfg(not(unix))]
            let _ = (entry, &mut relocated);
            self.inner.lock().journal.remove(id);
        }
        self.save(true);
        relocated
    }

    pub fn remember_move(&self, id: &str, from: &str, to: &str) {
        if id.is_empty() || from.is_empty() || to.is_empty() {
            return;
        }
        {
            let mut inner = self.inner.lock();
            inner.remember(id, from, to);
            inner.relocate_record(id, to);
        }
        self.save(false);
    }

    pub fn note_download_event(&self, download: DownloadItem) -> DownloadItem {
        if download.id.is_empty() {
            return download;
        }
        let mut inner = self.inner.lock();
        let mut event = download;
        if let Some(moved) = inner.moved_entry_for(&event.id)
            && event.path == moved.from
        {
            event.path = moved.to.clone();
            event.filename = last_component(&moved.to);
        }
        if !inner.records.contains_key(&event.id) {
            inner.record_order.push_back(event.id.clone());
            if inner.record_order.len() > MAX_RECORDS
                && let Some(oldest) = inner.record_order.pop_front()
            {
                inner.records.remove(&oldest);
                inner.identities.remove(&oldest);
            }
        }
        inner.records.insert(event.id.clone(), event.clone());
        if !inner.identities.contains_key(&event.id)
            && event.state == "finished"
            && !event.dangerous
            && !event.off_the_record
            && is_sha256(event.sha256.as_deref())
            && event.received.is_finite()
            && event.received >= 0.0
        {
            inner.identities.insert(
                event.id.clone(),
                Identity {
                    sha256: event.sha256.clone().unwrap_or_default(),
                    size: event.received as u64,
                },
            );
        }
        event
    }

    pub fn set_approved_folders(&self, folders: &[String]) {
        let approved: Vec<Vec<String>> = folders
            .iter()
            .filter_map(|f| folder_components(f))
            .collect();
        self.inner.lock().approved = approved;
    }

    pub fn move_download(&self, path: &str, folder: &str) -> MoveResult {
        if path.is_empty() {
            return MoveResult::failure("notADownload");
        }
        let (id, record, identity, approved) = {
            let mut inner = self.inner.lock();
            let id = inner
                .record_order
                .iter()
                .rev()
                .find(|c| inner.records.get(*c).is_some_and(|r| r.path == path))
                .cloned();
            let record = id.as_ref().and_then(|id| inner.records.get(id).cloned());
            let identity = id.as_ref().and_then(|id| inner.identities.get(id).cloned());
            let refusal = match (&id, &record) {
                (Some(id), Some(record)) => {
                    if record.off_the_record {
                        Some("private")
                    } else if record.dangerous {
                        Some("dangerous")
                    } else if record.state != "finished" {
                        Some("notFinished")
                    } else if identity.is_none() {
                        Some("noIdentity")
                    } else if inner.in_flight.contains(id) {
                        Some("busy")
                    } else {
                        None
                    }
                }
                _ => Some("notADownload"),
            };
            if let Some(refusal) = refusal {
                return MoveResult::failure(refusal);
            }
            let (Some(id), Some(record), Some(identity)) = (id, record, identity) else {
                return MoveResult::failure("notADownload");
            };
            inner.in_flight.insert(id.clone());
            (id, record, identity, inner.approved.clone())
        };
        let result = self.relocate(&id, &record, &identity, &approved, path, folder);
        self.inner.lock().in_flight.remove(&id);
        result
    }
}

#[cfg(not(unix))]
impl DownloadMover {
    fn relocate(
        &self,
        _id: &str,
        _record: &DownloadItem,
        _identity: &Identity,
        _approved: &[Vec<String>],
        _path: &str,
        _folder: &str,
    ) -> MoveResult {
        MoveResult::failure("failed")
    }
}

#[cfg(unix)]
mod unix_ops {
    use std::collections::HashSet;
    use std::os::fd::OwnedFd;
    use std::path::Path;
    use std::sync::Arc;

    use ardia_engine::DownloadItem;
    use ardia_fs::atomic;
    use serde_json::{Value, json};

    use super::{
        DownloadMover, Identity, MoveResult, folder_components, is_sha256, name_with_suffix,
        safe_file_name,
    };

    pub(super) const STAGING_PREFIX: &str = ".ardia-moving-";
    const MAX_COLLISIONS: u32 = 999;
    const MAX_STAGING_TRIES: u32 = 16;
    const HASH_CHUNK: usize = 1 << 20;

    pub(super) type StepHook = Arc<dyn Fn(&str, &str) + Send + Sync>;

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

    impl DownloadMover {
        #[cfg(test)]
        pub(super) fn set_step_hook(&self, hook: Option<StepHook>) {
            *self.step_hook.lock() = hook;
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

        pub(super) fn recover_entry(&self, id: &str, entry: &Value) -> Result<Option<String>, ()> {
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
                let found = self.placed_before_a_crash(&destination, name, &identity)?;
                ardia_telemetry::counts::count("cli_download_moves_found_after_crash");
                Some(found)
            });
            let recovered = match (placed, &staged) {
                (Some(placed), _) => {
                    self.inner.lock().remember(id, source, &placed);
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
                            self.inner.lock().remember(id, source, kept);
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
            &self,
            destination: &OwnedFd,
            name: &str,
            identity: &Identity,
        ) -> Option<String> {
            let directory = directory_path(destination)?;
            let claimed: HashSet<String> = self
                .inner
                .lock()
                .moved
                .iter()
                .map(|m| m.to.clone())
                .collect();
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

        fn step(&self, name: &str, staging: &OwnedFd) {
            let hook = self.step_hook.lock().clone();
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

            let Some(home) = self.home.to_str() else {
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
                        return MoveResult::failure(reason_for_missing_directory(
                            &destination,
                            name,
                        ));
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

            if let Err(problem) =
                atomic::rename_excl_at(&source, source_name, &staging, source_name)
            {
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
                join_component(&self.home.to_string_lossy(), &components.join("/"))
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
}

#[cfg(all(test, unix))]
mod tests {
    use super::unix_ops::STAGING_PREFIX;
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::{Arc, mpsc};
    use std::time::{Duration, Instant};

    const WAIT: Duration = Duration::from_secs(30);

    struct Fixture {
        _dir: tempfile::TempDir,
        home: PathBuf,
        source: PathBuf,
        store: PathBuf,
        next_id: std::cell::Cell<u32>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let home = fs::canonicalize(dir.path()).unwrap();
            fs::create_dir_all(home.join("Downloads")).unwrap();
            let (source, store) = (home.join("src"), home.join("prefs.json"));
            let next_id = std::cell::Cell::new(0);
            Self {
                _dir: dir,
                home,
                source,
                store,
                next_id,
            }
        }

        fn start() -> (Self, DownloadMover) {
            let f = Self::new();
            let m = f.mover();
            (f, m)
        }

        fn start_arc() -> (Self, Arc<DownloadMover>) {
            let (f, m) = Self::start();
            (f, Arc::new(m))
        }

        fn mover(&self) -> DownloadMover {
            DownloadMover::new(self.home.clone(), Some(self.store.clone()))
        }

        fn at(&self, rel: &str) -> String {
            self.home.join(rel).to_string_lossy().into_owned()
        }

        fn make(&self, rel: &str, body: &str) -> String {
            let path = self.home.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, body).unwrap();
            path.to_string_lossy().into_owned()
        }

        fn event(&self, path: &str, body: &str) -> DownloadItem {
            self.next_id.set(self.next_id.get() + 1);
            DownloadItem {
                id: self.last_id(),
                path: path.to_owned(),
                state: "finished".into(),
                filename: last_component(path),
                sha256: Some(hex_sha(body.as_bytes())),
                received: body.len() as f64,
                ..DownloadItem::default()
            }
        }

        fn last_id(&self) -> String {
            format!("d{}", self.next_id.get())
        }

        fn finished(&self, m: &DownloadMover, name: &str, body: &str) -> String {
            self.finished_with(m, name, body, |_| {})
        }

        fn finished_with(
            &self,
            m: &DownloadMover,
            name: &str,
            body: &str,
            extra: impl FnOnce(&mut DownloadItem),
        ) -> String {
            let path = self.make(&format!("src/{name}"), body);
            let mut ev = self.event(&path, body);
            extra(&mut ev);
            m.note_download_event(ev);
            path
        }

        fn note(&self, m: &DownloadMover, id: &str, path: &str, state: &str) -> DownloadItem {
            m.note_download_event(DownloadItem {
                id: id.into(),
                path: path.into(),
                state: state.into(),
                ..DownloadItem::default()
            })
        }

        fn replay(&self, m: &DownloadMover, id: &str, path: &str) -> String {
            self.note(m, id, path, "").path
        }

        fn write_journal(
            &self,
            (id, src, name, body): (&str, &str, &str, &str),
            st: &Path,
            extra: &[(&str, &str)],
        ) {
            let mut e = json!({
                "source": self.at(src),
                "staging": st.to_string_lossy(),
                "name": name,
                "sha256": hex_sha(body.as_bytes()),
                "size": body.len(),
            });
            for &(k, v) in extra {
                e[k] = json!(v);
            }
            let payload = json!({ "moved": [], "journal": { id: e } }).to_string();
            fs::write(&self.store, payload).unwrap();
        }

        fn crash(&self, m: &Arc<DownloadMover>, f: &str, b: &str, at: &'static str) -> String {
            let path = self.finished(m, f, b);
            let (go, _) = pause_at(m, &path, "~/Downloads/Crash", at);
            std::mem::forget(go);
            path
        }

        fn open_recover(&self) -> (DownloadMover, Vec<(String, String)>) {
            let (m, j) = DownloadMover::open(self.home.clone(), Some(self.store.clone()));
            let moved = m.recover(j);
            (m, moved)
        }

        fn staging_dirs(&self) -> usize {
            let Ok(rd) = fs::read_dir(&self.source) else {
                return 0;
            };
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(STAGING_PREFIX))
                .count()
        }

        fn journal_empty(&self) -> bool {
            read_store(&self.store).1.is_empty()
        }
    }

    fn hex_sha(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn exists(path: &str) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn text(path: &str) -> String {
        fs::read_to_string(path).unwrap_or_default()
    }

    fn mv(m: &DownloadMover, path: &str, dir: &str) -> &'static str {
        m.move_download(path, dir).reason()
    }

    fn staged_of(r: &MoveResult) -> String {
        let MoveResult::Failed {
            staged_path: Some(p),
            ..
        } = r
        else {
            return String::new();
        };
        p.clone()
    }

    fn step_move(
        m: &DownloadMover,
        path: &str,
        dir: &str,
        at: &'static str,
        run: impl Fn(&str) + Send + Sync + 'static,
    ) -> MoveResult {
        m.set_step_hook(Some(Arc::new(move |step, st| {
            if step == at {
                run(st);
            }
        })));
        let res = m.move_download(path, dir);
        m.set_step_hook(None);
        res
    }

    fn make_staging(parent: &Path, suffix: &str, name: &str, body: &str) -> PathBuf {
        let dir = parent.join(format!("{STAGING_PREFIX}{suffix}"));
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(dir.join(name), body).unwrap();
        dir
    }

    fn tamper_and_block(st: &str, src: &Path, name: &str, extra: &[u8], blocker: &str) {
        let p = format!("{st}/{name}");
        let mut bytes = fs::read(&p).unwrap();
        bytes.extend_from_slice(extra);
        fs::write(&p, bytes).unwrap();
        fs::write(src.join(name), blocker).unwrap();
    }

    fn link_dir(from: &Path, to: &Path) {
        fs::create_dir_all(from).unwrap();
        symlink(from, to).unwrap();
    }

    #[cfg(target_os = "macos")]
    fn quarantine(path: &str, set: bool) -> bool {
        let c = std::ffi::CString::new(path).unwrap();
        let (k, v) = (c"com.apple.quarantine".as_ptr(), b"0083;00000000;Ardia;");
        unsafe {
            if set {
                libc::setxattr(c.as_ptr(), k, v.as_ptr().cast(), v.len(), 0, 0) == 0
            } else {
                libc::getxattr(c.as_ptr(), k, std::ptr::null_mut(), 0, 0, 0) > 0
            }
        }
    }

    fn pause_at(
        m: &Arc<DownloadMover>,
        path: &str,
        dir: &'static str,
        at: &'static str,
    ) -> (mpsc::Sender<()>, std::thread::JoinHandle<MoveResult>) {
        let ((hit, wait_hit), (go, wait_go)) = (mpsc::channel(), mpsc::channel());
        let (hit, wait_go) = (Mutex::new(hit), Mutex::new(wait_go));
        m.set_step_hook(Some(Arc::new(move |step, _| {
            if step == at {
                let _ = hit.lock().send(());
                let _ = wait_go.lock().recv();
            }
        })));
        let (worker, moving) = (Arc::clone(m), path.to_owned());
        let handle = std::thread::spawn(move || worker.move_download(&moving, dir));
        wait_hit.recv_timeout(WAIT).expect("reached step");
        (go, handle)
    }

    #[test]
    fn refuses_unsafe_downloads_disallowed_folders_and_symlinks() {
        let (f, m) = Fixture::start();
        let stranger = f.make("src/stranger.txt", "not ours");
        let partial = f.make("src/partial.bin", "partial");
        f.note(&m, "partial", &partial, "downloading");
        let risky = f.finished_with(&m, "risky.dmg", "x", |e| e.dangerous = true);
        let hidden = f.finished_with(&m, "private.txt", "x", |e| e.off_the_record = true);
        let no_hash = f.finished_with(&m, "no-hash.txt", "webkit", |e| e.sha256 = None);
        for (p, dir, reason) in [
            (&stranger, "~/Downloads", "notADownload"),
            (&partial, "~/Downloads/Sorted", "notFinished"),
            (&risky, "~/Downloads/Sorted", "dangerous"),
            (&hidden, "~/Downloads/Sorted", "private"),
            (&no_hash, "~/Downloads", "noIdentity"),
        ] {
            assert!(mv(&m, p, dir) == reason && exists(p));
        }

        let rules = f.finished(&m, "rules.txt", "rules");
        let bad = "/tmp Downloads ~/ ~ ~/../Downloads ~/Downloads/../Documents \
                   ~/Downloads/./x ~/Downloads//x ~/Documents ~root/Downloads";
        for dir in bad.split(' ') {
            assert_eq!(mv(&m, &rules, dir), "folderNotAllowed", "{dir}");
        }
        assert!(exists(&rules));

        let out = f.home.join("outside");
        link_dir(&out, &f.home.join("Downloads/link"));
        let linked = f.finished(&m, "linked.txt", "linked");
        for dir in ["~/Downloads/link/sub", "~/Downloads/link"] {
            assert_eq!(mv(&m, &linked, dir), "symlink");
        }
        assert!(exists(&linked) && !out.join("sub").exists() && !out.join("linked.txt").exists());
        f.make("Downloads/plain", "a file");
        assert_eq!(mv(&m, &linked, "~/Downloads/plain/sub"), "notAFolder");
    }

    #[test]
    fn moves_collisions_approved_folders_relaunch_and_safe_names() {
        let (f, m) = Fixture::start();
        let path = f.finished(&m, "report.pdf", "first");
        #[cfg(target_os = "macos")]
        quarantine(&path, true);
        let res = m.move_download(&path, "~/Downloads/Sorted/2026");
        let moved = f.at("Downloads/Sorted/2026/report.pdf");
        assert!(res.reason() == "ok" && res.landed() == Some(moved.as_str()));
        assert!(text(&moved) == "first" && !exists(&path));
        #[cfg(target_os = "macos")]
        assert!(quarantine(&moved, false));
        let MoveResult::Moved { event: Some(e), .. } = &res else {
            panic!("expected moved event");
        };
        assert!(e.path == moved && e.filename == "report.pdf");

        let second = f.finished(&m, "report.pdf", "second");
        let mid = f.last_id();
        let again = m.move_download(&second, "~/Downloads/Sorted/2026/");
        let col = f.at("Downloads/Sorted/2026/report (1).pdf");
        let ok = again.landed() == Some(col.as_str());
        assert!(ok && text(&moved) == "first" && text(&col) == "second");

        let t1 = f.finished(&m, "site.tar.gz", "one");
        m.move_download(&t1, "~/Downloads/Sorted");
        let t2 = f.finished(&m, "site.tar.gz", "two");
        let landed = m.move_download(&t2, "~/Downloads/Sorted");
        assert_eq!(last_component(landed.landed().unwrap()), "site (1).tar.gz");

        assert_eq!(f.replay(&m, "unknown", "/nowhere"), "/nowhere");
        assert_eq!(f.note(&m, &mid, &second, "finished").path, col);
        assert_eq!(f.note(&f.mover(), &mid, &second, "finished").path, col);
        assert_eq!(again.to_value(), json!({ "ok": true, "path": col }));

        let fin = f.finished(&m, "finance.csv", "numbers");
        assert_eq!(mv(&m, &fin, "~/Docs/Finance"), "folderNotAllowed");
        let approved = ["~/Docs/Finance", "/etc", "~/../escape", "Docs"].map(String::from);
        m.set_approved_folders(&approved);
        assert!(mv(&m, &fin, "~/Docs/Finance") == "folderMissing" && !f.home.join("Docs").exists());
        fs::create_dir_all(f.home.join("Docs")).unwrap();
        assert_eq!(mv(&m, &fin, "~/Docs/Finance/2026"), "ok");
        assert_eq!(text(&f.at("Docs/Finance/2026/finance.csv")), "numbers");
        let other = f.finished(&m, "other.csv", "x");
        for dir in ["~/Docs", "~/etc"] {
            assert_eq!(mv(&m, &other, dir), "folderNotAllowed");
        }
        m.set_approved_folders(&[]);
        assert_eq!(mv(&m, &other, "~/Docs/Finance"), "folderNotAllowed");

        for (raw, expected) in [
            (".hidden", "hidden"),
            ("a/b:c.txt", "a_b_c.txt"),
            ("in\u{202E}gnp.exe", "ingnp.exe"),
            ("tab\there\n.txt", "tabhere.txt"),
            (" .. ", "download"),
        ] {
            assert_eq!(safe_file_name(raw), expected);
        }
        let cut = safe_file_name(&format!("{}.pdf", "é".repeat(400)));
        assert!(cut.len() <= 255 && cut.ends_with(".pdf"));
        assert_eq!(name_with_suffix("site.tar.gz", " (1)"), "site (1).tar.gz");

        let from = f.finished_with(&m, "armed.bin", "armed bytes", |e| e.id = "armed".into());
        let placed = f.at("elsewhere/armed.bin");
        fs::create_dir_all(f.home.join("elsewhere")).unwrap();
        fs::rename(&from, &placed).unwrap();
        m.remember_move("armed", &from, &placed);
        let moved = m.move_download(&placed, "~/Downloads/Sorted");
        assert_eq!(moved.reason(), "ok");
        let replayed = f.note(&m, "armed", &from, "finished");
        assert!(Some(replayed.path.as_str()) == moved.landed() && replayed.filename == "armed.bin");
    }

    #[test]
    fn swaps_missing_files_hard_links_strays_and_renamed_staging() {
        let (f, m) = Fixture::start();
        let bills = "~/Downloads/Bills";

        for (name, orig, swap, dir) in [
            ("swapped.txt", "original", "impostor", "~/Downloads"),
            ("before-claim.txt", "genuine", "swapped before", bills),
        ] {
            let p = f.finished(&m, name, orig);
            fs::remove_file(&p).unwrap();
            f.make(&format!("src/{name}"), swap);
            assert!(mv(&m, &p, dir) == "changed" && text(&p) == swap && f.staging_dirs() == 0);
        }

        let gone = f.finished(&m, "gone.txt", "x");
        fs::remove_file(&gone).unwrap();
        assert_eq!(mv(&m, &gone, "~/Downloads"), "missing");

        let inv = f.make("src/invoice.pdf", "impostor bytes");
        m.note_download_event(f.event(&inv, "downloaded bytes"));
        assert!(mv(&m, &inv, bills) == "changed" && text(&inv) == "impostor bytes");
        assert!(!exists(&f.at("Downloads/Bills/invoice.pdf")) && f.staging_dirs() == 0);

        fn swap(st: &str, name: &str, keep: &str, imp: &str) {
            let p = format!("{st}/{name}");
            fs::rename(&p, format!("{st}/{keep}")).unwrap();
            fs::write(&p, imp).unwrap();
        }

        let after = f.finished(&m, "after-check.txt", "genuine bytes");
        let res = step_move(&m, &after, bills, "verified", |st| {
            swap(st, "after-check.txt", "hidden-away", "swapped after");
        });
        let st = staged_of(&res);
        assert!(res.reason() == "changed" && !exists(&f.at("Downloads/Bills/after-check.txt")));
        assert!(!st.is_empty() && exists(&st));
        assert_eq!(text(&format!("{st}/hidden-away")), "genuine bytes");
        assert_eq!(text(&format!("{st}/not-after-check.txt")), "swapped after");
        fs::remove_dir_all(&st).unwrap();

        let blocked = f.finished(&m, "blocked.txt", "genuine");
        let src = f.source.clone();
        let res = step_move(&m, &blocked, bills, "claimed", move |st| {
            tamper_and_block(st, &src, "blocked.txt", b" and tampered", "new at old name");
        });
        let st = staged_of(&res);
        assert!(res.reason() == "changed" && text(&blocked) == "new at old name");
        assert!(last_component(&st) == "blocked.txt" && text(&st) == "genuine and tampered");
        assert!(!exists(&f.at("Downloads/Bills/blocked.txt")));
        let st_dir = Path::new(&st).parent().unwrap();
        let mode = fs::metadata(st_dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        fs::remove_dir_all(st_dir).unwrap();

        let clean = f.finished(&m, "clean.txt", "clean");
        assert!(mv(&m, &clean, bills) == "ok" && f.staging_dirs() == 0);

        let before = f.finished(&m, "linked-before.txt", "two names");
        let other = f.at("elsewhere-link.txt");
        fs::hard_link(&before, &other).unwrap();
        assert!(mv(&m, &before, "~/Downloads/Linked") == "linked" && text(&before) == "two names");
        assert_eq!(f.staging_dirs(), 0);
        fs::remove_file(&other).unwrap();

        let after = f.finished(&m, "linked-after.txt", "linked later");
        let target = f.at("later-link.txt");
        let res = step_move(&m, &after, "~/Downloads/Linked", "verified", move |st| {
            fs::hard_link(format!("{st}/linked-after.txt"), &target).unwrap();
        });
        assert!(res.reason() == "linked" && text(&after) == "linked later");
        assert!(!exists(&f.at("Downloads/Linked/linked-after.txt")) && f.staging_dirs() == 0);

        let path = f.finished(&m, "stray.txt", "genuine stray");
        let res = step_move(&m, &path, "~/Downloads/Strays", "verified", |st| {
            swap(st, "stray.txt", "kept", "impostor");
            fs::write(format!("{st}/not-stray.txt"), "blocker").unwrap();
        });
        let (stray, st) = (f.at("Downloads/Strays/stray.txt"), staged_of(&res));
        assert!(res.reason() == "changed" && text(&stray) == "impostor");
        assert!(matches!(&res, MoveResult::Failed { stray_path: Some(p), .. } if p == &stray));
        assert_eq!(text(&format!("{st}/kept")), "genuine stray");
        let v = res.to_value();
        let (ok, sp, tp) = (&v["ok"], &v["strayPath"], &v["stagedPath"]);
        assert!(*ok == json!(false) && *sp == json!(stray) && *tp == json!(st));

        let path = f.finished(&m, "renamed.txt", "genuine");
        let renamed = f.source.join("renamed-staging");
        let (src, target) = (f.source.clone(), renamed.clone());
        let res = step_move(&m, &path, bills, "claimed", move |st| {
            tamper_and_block(st, &src, "renamed.txt", b"!", "blocker");
            fs::rename(st, &target).unwrap();
        });
        let expected = renamed.join("renamed.txt").to_string_lossy().into_owned();
        assert!(staged_of(&res) == expected && text(&expected) == "genuine!");
        assert_eq!(f.replay(&m, &f.last_id(), &path), expected);
    }

    #[test]
    fn journal_recovery_rejects_tampered_linked_and_odd_entries() {
        let cf = &[("folder", "~/Downloads/Crash")];
        let f = Fixture::new();
        let st = make_staging(&f.source, "0000000000000001", "a.txt", "tampered");
        f.write_journal(("j1", "src/a.txt", "a.txt", "original"), &st, cf);
        let (m, src) = (f.mover(), f.at("src/a.txt"));
        assert!(!exists(&src) && f.replay(&m, "j1", &src) == src && f.journal_empty());

        let f = Fixture::new();
        let out = f.home.join("outside");
        link_dir(&out, &f.home.join("Downloads/Link"));
        fs::write(out.join("p.txt"), "landed").unwrap();
        fs::create_dir_all(&f.source).unwrap();
        let st2 = f.source.join(format!("{STAGING_PREFIX}0000000000000002"));
        let pdst = f.at("Downloads/Link/p.txt");
        let extra = [("folder", "~/Downloads/Link"), ("placed", &pdst)];
        f.write_journal(("j2", "src/p.txt", "p.txt", "landed"), &st2, &extra);
        let psrc = f.at("src/p.txt");
        assert_eq!(f.replay(&f.mover(), "j2", &psrc), psrc);

        let odd = f.home.join(format!("elsewhere/{STAGING_PREFIX}3"));
        fs::create_dir_all(&odd).unwrap();
        f.write_journal(("j3", "src/q.txt", "other.txt", "x"), &odd, &[]);
        let _m = f.mover();
        let (q, o) = (f.at("src/q.txt"), f.at("src/other.txt"));
        assert!(!exists(&q) && !exists(&o) && f.journal_empty());

        let f = Fixture::new();
        let real = f.home.join("real");
        let st = make_staging(&real, "00000000000000aa", "s.txt", "original");
        symlink(&real, &f.source).unwrap();
        let jst = f.source.join(format!("{STAGING_PREFIX}00000000000000aa"));
        f.write_journal(("j9", "src/s.txt", "s.txt", "original"), &jst, cf);
        let _m = f.mover();
        assert!(!exists(&real.join("s.txt").to_string_lossy()));
        assert!(text(&st.join("s.txt").to_string_lossy()) == "original" && f.journal_empty());
    }

    #[test]
    fn crash_recovery_and_nonblocking_event_noting() {
        let (f, m) = Fixture::start_arc();
        let freed = f.crash(&m, "crash-free.txt", "put back", "claimed");
        let restarted = Arc::new(f.mover());
        assert!(text(&freed) == "put back" && f.staging_dirs() == 0 && f.journal_empty());

        let taken = f.crash(&restarted, "crash-taken.txt", "still mine", "claimed");
        let tid = f.last_id();
        f.make("src/crash-taken.txt", "someone else");
        let again = Arc::new(f.mover());
        let rep = f.replay(&again, &tid, &taken);
        let pfx = f.source.join(STAGING_PREFIX).to_string_lossy().into_owned();
        assert!(rep.starts_with(&pfx) && text(&rep) == "still mine");
        assert_eq!(text(&taken), "someone else");
        fs::remove_dir_all(Path::new(&rep).parent().unwrap()).unwrap();

        let placed = f.crash(&again, "crash-placed.txt", "landed", "placed");
        let landed = f.at("Downloads/Crash/crash-placed.txt");
        assert!(f.replay(&f.mover(), &f.last_id(), &placed) == landed && text(&landed) == "landed");
        assert_eq!(f.staging_dirs(), 0);

        let (f, m) = Fixture::start_arc();
        let earlier = f.make("Downloads/Crash/renamed.txt", "landed twice");
        let moving = f.crash(&m, "renamed.txt", "landed twice", "renamed");
        let (id, landed) = (f.last_id(), f.at("Downloads/Crash/renamed (1).txt"));
        assert!(text(&landed) == "landed twice" && !exists(&moving));
        m.remember_move("older", "/elsewhere/renamed.txt", &earlier);
        let (r, rel) = f.open_recover();
        assert_eq!(rel, vec![(id.clone(), landed.clone())]);
        assert!(f.replay(&r, &id, &moving) == landed && f.staging_dirs() == 0 && f.journal_empty());

        let (f, m) = Fixture::start_arc();
        let freed = f.crash(&m, "back.txt", "put back", "claimed");
        let placed = f.crash(&m, "kept.txt", "landed", "placed");
        let (_, rel) = f.open_recover();
        assert_eq!(rel, vec![(f.last_id(), f.at("Downloads/Crash/kept.txt"))]);
        assert!(text(&freed) == "put back" && !exists(&placed));

        let (f, m) = Fixture::start_arc();
        let body = "\x07".repeat(8 << 20);
        let path = f.finished_with(&m, "large.bin", &body, |e| e.id = "large".into());
        let (go, handle) = pause_at(&m, &path, "~/Downloads/Large", "claimed");
        let t0 = Instant::now();
        f.note(&m, "meanwhile", "/elsewhere", "downloading");
        let waited = t0.elapsed();
        go.send(()).unwrap();
        let res = handle.join().unwrap();
        m.set_step_hook(None);
        let limit = Duration::from_millis(50);
        assert!(waited < limit && res.reason() == "ok", "{waited:?}");
    }
}
