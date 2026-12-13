use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use super::{SETTLED_SHARES, STAGING_PREFIX};
use crate::error::{StoreError, StoreResult};

pub(super) enum Entry {
    Missing,
    File,
    Other,
}

pub(super) fn entry(path: &Path) -> StoreResult<Entry> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => Ok(Entry::File),
        Ok(_) => Ok(Entry::Other),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Entry::Missing),
        Err(error) => Err(error.into()),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

pub(super) enum Copied {
    Copy(PathBuf),
    NotAFile,
}

pub(super) fn copy_family(source: &Path, into: &Path) -> StoreResult<Copied> {
    for suffix in ["", "-wal", "-journal"] {
        if let Entry::Other = entry(&sibling(source, suffix))? {
            return Ok(Copied::NotAFile);
        }
    }
    fs::create_dir_all(into)?;
    let target = into.join("browser.db");
    for suffix in ["", "-wal", "-journal"] {
        let from = sibling(source, suffix);
        if let Entry::File = entry(&from)? {
            fs::copy(&from, sibling(&target, suffix))?;
        }
    }
    Ok(Copied::Copy(target))
}

pub(super) fn clear_staging(scratch: &Path) {
    let Ok(entries) = fs::read_dir(scratch) else {
        return;
    };
    for found in entries.flatten() {
        if found
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(STAGING_PREFIX))
        {
            let _ = fs::remove_dir_all(found.path());
        }
    }
}

fn write_durably(file: &Path, contents: &[u8]) -> StoreResult<()> {
    let temporary = sibling(file, ".tmp");
    let written = (|| -> std::io::Result<()> {
        let mut out = fs::File::create(&temporary)?;
        out.write_all(contents)?;
        out.sync_all()?;
        fs::rename(&temporary, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    Ok(written?)
}

pub(super) fn write_receipt(receipt: &Path, marker: &str) {
    let _ = write_durably(receipt, marker.as_bytes());
}

pub(super) fn read_receipt(receipt: &Path) -> String {
    fs::read_to_string(receipt)
        .ok()
        .filter(|marker| !marker.is_empty() && marker.len() <= 4096)
        .unwrap_or_else(|| "carried".to_owned())
}

pub(super) fn write_settled_shares(scratch: &Path, ids: &[String]) -> StoreResult<()> {
    let json = serde_json::to_vec(ids).map_err(|_| StoreError::Invalid("settled shares"))?;
    write_durably(&scratch.join(SETTLED_SHARES), &json)
}
