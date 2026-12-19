//! Small results kept on disk across sessions (the OCR cache's recognised pages, the text
//! editor's font index): one file per entry, named by its key. A key is a BLAKE3 hash of
//! everything the entry depends on (the file's bytes first, see `file_key`), so a changed file
//! or version gives a new key and a stale entry is never read; it ages out. Each entry carries
//! its format, its key and a checksum of its content: one that doesn't match, doesn't parse or
//! can't be read is deleted and the work done again. Writes go to a new private file renamed into
//! place; after each, entries unused for longer than the store's age limit go, then the least
//! recently used until the folder is under its size bound. Call it from a worker thread.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    format: &'static str,
    max_bytes: u64,
    max_age: Option<Duration>,
}

/// The hash of a file's bytes that keys its entries (the one the OCR cache has always used).
pub fn file_key(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

/// A cheap stand-in for [`file_key`]: the file's size and modification time, and its first and
/// last MiB hashed. Two files can share it, so what's kept under it is a hint to check, never to
/// trust.
pub fn quick_file_key(bytes: &[u8], modified: Option<SystemTime>) -> [u8; 32] {
    const MIB: usize = 1 << 20;
    let mut h = blake3::Hasher::new();
    h.update(&(bytes.len() as u64).to_le_bytes());
    let t = modified.and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    h.update(&t.to_le_bytes());
    h.update(&bytes[..bytes.len().min(MIB)]);
    h.update(&bytes[bytes.len().saturating_sub(MIB)..]);
    *h.finalize().as_bytes()
}

/// The cache folder an app with this id uses, as `rune::dirs::AppDirs::cache` places it (so a
/// CLI without Rune finds the app's cache): `~/Library/Caches/<id>` on macOS,
/// `%LOCALAPPDATA%\<id>\Cache` on Windows, `$XDG_CACHE_HOME/<id>` (`~/.cache`) elsewhere,
/// `<RUNE_DIRS_ROOT>/cache/<id>` when that is set.
pub fn app_cache_dir(app_id: &str) -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(root) = var("RUNE_DIRS_ROOT") {
        return Some(root.join("cache").join(app_id));
    }
    let home = var("HOME").or_else(|| var("USERPROFILE"));
    Some(if cfg!(target_os = "macos") || cfg!(target_os = "ios") {
        home?.join("Library/Caches").join(app_id)
    } else if cfg!(windows) {
        var("LOCALAPPDATA").or_else(|| home.map(|h| h.join("AppData").join("Local")))?.join(app_id).join("Cache")
    } else {
        var("XDG_CACHE_HOME").filter(|p| p.is_absolute()).or_else(|| home.map(|h| h.join(".cache")))?.join(app_id)
    })
}

impl Store {
    /// Entries of `format` in `dir`, at most `max_bytes` of them, each dropped once unused for
    /// `max_age` (none: kept until the size bound needs the room).
    pub fn new(dir: impl Into<PathBuf>, format: &'static str, max_bytes: u64, max_age: Option<Duration>) -> Self {
        Self { dir: dir.into(), format, max_bytes, max_age }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// A key from what an entry depends on, in this store's format.
    pub fn key(&self, parts: &[&[u8]]) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.format.as_bytes());
        for p in parts {
            h.update(&(p.len() as u64).to_le_bytes());
            h.update(p);
        }
        h.finalize().to_hex().to_string()
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// The stored content for `key`, if there is a sound entry (and it counts as used now).
    pub fn get(&self, key: &str) -> Option<String> {
        let path = self.path(key);
        let bytes = std::fs::read(&path).ok()?;
        match self.decode(key, &bytes) {
            Some(s) => {
                if let Ok(f) = std::fs::File::options().append(true).open(&path) {
                    let _ = f.set_modified(SystemTime::now());
                }
                Some(s)
            }
            None => {
                self.remove(key);
                None
            }
        }
    }

    /// The content (the `page` field, as the OCR cache it began as named it).
    fn decode(&self, key: &str, bytes: &[u8]) -> Option<String> {
        let v: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        if v["format"] != self.format || v["key"] != key {
            return None;
        }
        let s = v["page"].as_str()?;
        (v["sum"] == blake3::hash(s.as_bytes()).to_hex().as_str()).then(|| s.to_string())
    }

    /// Store `content` under `key`. Failures are ignored: the store only ever saves work.
    pub fn put(&self, key: &str, content: &str) {
        let entry = serde_json::json!({ "format": self.format, "key": key, "sum": blake3::hash(content.as_bytes()).to_hex().as_str(), "page": content });
        // A folder of this user's own, and each entry a new 0600 file under a random name, renamed
        // into place: what's kept (recognised text, a document's fonts) is nobody else's to read.
        if crate::private::dir(&self.dir).is_err() || crate::private::write(&self.path(key), entry.to_string().as_bytes()).is_err() {
            return;
        }
        self.evict();
    }

    /// Drop the entry for `key` (one whose content turned out unusable).
    pub fn remove(&self, key: &str) {
        let _ = std::fs::remove_file(self.path(key));
    }

    /// Remove entries unused for longer than the age limit; then, once over the bound, the least
    /// recently used until the folder is under 80% of it.
    fn evict(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        let now = SystemTime::now();
        let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for e in rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")) {
            let Ok(m) = e.metadata() else { continue };
            let used = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            if self.max_age.is_some_and(|age| now.duration_since(used).is_ok_and(|d| d > age)) {
                let _ = std::fs::remove_file(e.path());
                continue;
            }
            files.push((used, m.len(), e.path()));
        }
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        if total <= self.max_bytes {
            return;
        }
        files.sort();
        for (_, len, p) in files {
            if total <= self.max_bytes / 5 * 4 {
                break;
            }
            if std::fs::remove_file(&p).is_ok() {
                total -= len;
            }
        }
    }
}
