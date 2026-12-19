use std::collections::VecDeque;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ardia_engine::DownloadItem;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};

#[cfg(unix)]
#[path = "download_mover/unix.rs"]
mod platform;
#[cfg(not(unix))]
#[path = "download_mover/non_unix.rs"]
mod platform;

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
    platform: platform::State,
    store: Option<PathBuf>,
    inner: Mutex<Inner>,
    saving: Mutex<()>,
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
        let mover = Self {
            platform: platform::State::new(home),
            store,
            inner: Mutex::new(Inner {
                moved,
                journal: journal.clone(),
                ..Inner::default()
            }),
            saving: Mutex::new(()),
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
            match self.platform.recover_entry(&self.inner, id, entry) {
                Err(()) => ardia_telemetry::counts::count("cli_download_journal_entries_refused"),
                Ok(Some(landed)) => relocated.push((id.clone(), landed)),
                Ok(None) => {}
            }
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

#[cfg(all(test, unix))]
pub(crate) mod tests;
