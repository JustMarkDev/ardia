use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

use super::manifest::hex;
use super::{
    MAX_PENDING, PENDING_FIELDS, PENDING_VERSION, create_new, now_ms, platform, read_regular,
};

pub(super) static STARTUP_DATA_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
static DELIVERING: std::sync::OnceLock<()> = std::sync::OnceLock::new();

pub fn data_dir_key(data_dir: &Path) -> String {
    let resolved = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let digest = hex(&Sha256::digest(resolved.as_os_str().as_encoded_bytes()));
    digest[..16].to_owned()
}

pub fn cache_root(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let named = |name: &str| {
        env(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    platform::cache_root(named)
}

pub fn pending_path(cache_root: &Path, data_dir: &Path) -> PathBuf {
    cache_root.join(format!("startup-failures-{}.json", data_dir_key(data_dir)))
}

fn startup_failures_path(data_dir: &Path) -> Option<PathBuf> {
    cache_root(&|name| std::env::var(name).ok()).map(|root| pending_path(&root, data_dir))
}

pub(super) fn record_startup_failure(field: &'static str) {
    if let Some(pending) = STARTUP_DATA_DIR
        .get()
        .and_then(|dir| PendingCounts::for_start(dir))
    {
        pending.note(field);
    }
}

fn sharing_lapsed(saved: &ardia_telemetry::choice::Saved, now: i64) -> bool {
    saved.number("sharingUntil").is_some_and(|until| {
        now >= until
            || matches!(
                saved.check_watch(now, None),
                ardia_telemetry::choice::WatchCheck::Ended(_)
            )
    })
}

pub fn sharing_epoch(data_dir: &Path) -> Option<String> {
    let bytes = read_regular(data_dir, ardia_telemetry::choice::STATE_DOC).ok()?;
    let serde_json::Value::Object(doc) = serde_json::from_slice(&bytes).ok()? else {
        return None;
    };
    let saved = ardia_telemetry::choice::Saved::from_doc(doc);
    (saved.sharing() && !sharing_lapsed(&saved, now_ms() as i64))
        .then(|| saved.epoch())
        .flatten()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingCounts {
    pub path: PathBuf,
    pub data_dir: PathBuf,
    pub epoch: String,
}

impl PendingCounts {
    pub fn for_start(data_dir: &Path) -> Option<PendingCounts> {
        PendingCounts::under(&cache_root(&|name| std::env::var(name).ok())?, data_dir)
    }

    pub fn under(cache_root: &Path, data_dir: &Path) -> Option<PendingCounts> {
        Some(PendingCounts {
            path: pending_path(cache_root, data_dir),
            data_dir: data_dir.to_path_buf(),
            epoch: sharing_epoch(data_dir)?,
        })
    }

    pub(super) fn note(&self, field: &'static str) {
        match self.record(field) {
            Ok(true) => {}
            Ok(false) => log::info!(
                "not keeping the {field} count: sharing isn't on in the same period any more"
            ),
            Err(failed) => log::warn!(
                "couldn't keep the {field} count for the next start in {}: {failed}",
                self.path.display()
            ),
        }
    }

    pub fn record(&self, field: &'static str) -> std::io::Result<bool> {
        use std::io::Write;
        if !PENDING_FIELDS.contains(&field) {
            return Err(std::io::Error::other(format!(
                "{field} isn't kept between starts"
            )));
        }
        if sharing_epoch(&self.data_dir).as_deref() != Some(self.epoch.as_str()) {
            return Ok(false);
        }
        let folder = self
            .path
            .parent()
            .ok_or_else(|| std::io::Error::other("the count file has no folder"))?;
        std::fs::create_dir_all(folder)?;
        let (epoch, mut counts) = read_pending(&self.path);
        if epoch.as_deref() != Some(self.epoch.as_str()) {
            counts.clear();
        }
        let count = counts
            .get(field)
            .and_then(|count| count.as_u64())
            .unwrap_or(0);
        counts.insert(
            field.to_owned(),
            serde_json::json!((count + 1).min(MAX_PENDING)),
        );
        let staging = folder.join(format!(
            ".{}.{}.tmp",
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("startup-failures"),
            std::process::id()
        ));
        let _ = std::fs::remove_file(&staging);
        {
            let mut file = create_new(&staging)?;
            file.write_all(&serde_json::to_vec(&serde_json::json!({
                "version": PENDING_VERSION,
                "epoch": self.epoch,
                "counts": counts,
            }))?)?;
        }
        std::fs::rename(&staging, &self.path)
            .inspect_err(|_| {
                let _ = std::fs::remove_file(&staging);
            })
            .map(|()| true)
    }
}

fn read_pending(pending: &Path) -> (Option<String>, serde_json::Map<String, serde_json::Value>) {
    let (Some(folder), Some(name)) = (
        pending.parent(),
        pending.file_name().and_then(|n| n.to_str()),
    ) else {
        return (None, serde_json::Map::new());
    };
    let Some(saved) = read_regular(folder, name)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    else {
        return (None, serde_json::Map::new());
    };
    if saved["version"].as_u64() != Some(PENDING_VERSION) {
        return (None, serde_json::Map::new());
    }
    let epoch = saved["epoch"]
        .as_str()
        .filter(|epoch| !epoch.is_empty())
        .map(str::to_owned);
    let counts = saved["counts"]
        .as_object()
        .map(|counts| {
            PENDING_FIELDS
                .iter()
                .filter_map(|field| {
                    let count = counts.get(*field)?.as_u64()?.min(MAX_PENDING);
                    (count > 0).then(|| ((*field).to_owned(), serde_json::json!(count)))
                })
                .collect()
        })
        .unwrap_or_default();
    (epoch, counts)
}

pub fn take_pending(
    pending: &Path,
    sharing_epoch: Option<&str>,
) -> serde_json::Map<String, serde_json::Value> {
    let Some(sharing_epoch) = sharing_epoch else {
        return serde_json::Map::new();
    };
    let (epoch, counts) = read_pending(pending);
    match std::fs::remove_file(pending) {
        Ok(()) if epoch.as_deref() == Some(sharing_epoch) => counts,
        Ok(()) => serde_json::Map::new(),
        Err(problem) => {
            if problem.kind() != std::io::ErrorKind::NotFound {
                log::warn!(
                    "couldn't clear the start counts in {}, so they aren't sent: {problem}",
                    pending.display()
                );
            }
            serde_json::Map::new()
        }
    }
}

pub fn deliver_startup_counts(data_dir: &Path) {
    let Some(pending) = startup_failures_path(data_dir) else {
        return;
    };
    if DELIVERING.set(()).is_err() {
        return;
    }
    ardia_telemetry::counts::register_source(move |consent| {
        let sharing =
            consent.filter(|consent| ardia_telemetry::consent::still_valid(Some(consent)));
        take_pending(&pending, sharing.map(|consent| consent.epoch()))
    });
}
