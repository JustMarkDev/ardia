use crate::cancel::CancelToken;
use crate::folder::{FolderError, SyncFolder};
use crate::keys::SyncKeys;
use ardia_sync_core::vault::{Name, classify, file_name};
use ardia_sync_merge::{Listing, Millis};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_file_bytes: u64,
    pub max_read_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_file_bytes: 64 * 1024 * 1024,
            max_read_bytes: 96 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VaultError {
    #[error("this device's data is gone from the sync folder")]
    ChainMissing,
    #[error("sync was cancelled")]
    Cancelled,
    #[error("the sync data couldn't be sealed")]
    Seal,
    #[error(transparent)]
    Folder(#[from] FolderError),
}

#[derive(Debug, Default)]
pub struct VaultListing {
    pub listing: Listing,
    pub timed_out: bool,
}

pub struct Vault<'a> {
    pub folder: &'a dyn SyncFolder,
    pub keys: &'a SyncKeys,
    pub cancel: &'a CancelToken,
    pub limits: Limits,
    pub now: Millis,
}

impl Vault<'_> {
    pub fn chain_path(&self) -> String {
        self.keys.chain_tag().to_owned()
    }

    pub fn scope_path(&self, scope: &str) -> String {
        format!("{}/{}", self.keys.chain_tag(), self.keys.scope_tag(scope))
    }

    pub fn chain_exists(&self) -> Result<bool, FolderError> {
        Ok(self
            .folder
            .list("")?
            .iter()
            .any(|e| e.directory && e.name == self.keys.chain_tag()))
    }

    pub fn create_chain(&self) -> Result<(), FolderError> {
        match self.folder.create_directory(&self.chain_path()) {
            Ok(()) | Err(FolderError::Exists) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn read(&self, scope: &str, known: &[String]) -> Result<VaultListing, FolderError> {
        let mut out = VaultListing::default();
        let directory = self.scope_path(scope);
        let scope_tag = self.keys.scope_tag(scope);
        let mut entries = match self.folder.list(&directory) {
            Ok(entries) => entries,
            Err(FolderError::Missing) => return Ok(out),
            Err(e) => return Err(e),
        };
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let known: HashSet<&str> = known.iter().map(String::as_str).collect();
        let mut present: HashSet<String> = HashSet::new();
        let mut budget = self.limits.max_read_bytes;
        let listing = &mut out.listing;
        for entry in entries.iter().filter(|e| !e.directory) {
            match classify(&entry.name) {
                Name::Pending(id) => {
                    if !present.insert(id.clone()) {
                        continue;
                    }
                    listing.present.push(id.clone());
                    if !known.contains(id.as_str()) {
                        self.folder
                            .start_download(&format!("{directory}/{}", file_name(&id)));
                        listing.pending.push(id);
                    }
                }
                Name::File(id) => {
                    if present.insert(id.clone()) {
                        listing.present.push(id.clone());
                    }
                    if known.contains(id.as_str()) {
                        continue;
                    }
                    let path = format!("{directory}/{}", entry.name);
                    if !entry.downloaded {
                        self.folder.start_download(&path);
                        listing.pending.push(id);
                        continue;
                    }
                    let age = || entry.modified_ms.map_or(0, |m| (self.now - m).max(0));
                    if entry.size > self.limits.max_file_bytes {
                        listing.damaged.push((id, age()));
                        continue;
                    }
                    if entry.size > budget {
                        listing.pending.push(id);
                        continue;
                    }
                    if self.cancel.is_cancelled() {
                        out.timed_out = true;
                        return Ok(out);
                    }
                    match self.folder.read(&path, self.limits.max_file_bytes) {
                        Ok(sealed) => {
                            budget = budget.saturating_sub(sealed.len() as u64);
                            match self.keys.open(&sealed, &scope_tag, &id) {
                                Ok(plain) => listing
                                    .files
                                    .push((id, String::from_utf8_lossy(&plain).into_owned())),
                                Err(_) => listing.damaged.push((id, age())),
                            }
                        }
                        Err(FolderError::TimedOut) => {
                            out.timed_out = true;
                            return Ok(out);
                        }
                        Err(FolderError::Missing) => {}
                        Err(_) => listing.damaged.push((id, age())),
                    }
                }
                Name::Other => {}
            }
        }
        Ok(out)
    }

    pub fn write(&self, scope: &str, payload: &[u8], id: &str) -> Result<(), VaultError> {
        self.write_unless(scope, payload, id, &|| false).map(|_| ())
    }

    pub fn write_unless(
        &self,
        scope: &str,
        payload: &[u8],
        id: &str,
        expired: &dyn Fn() -> bool,
    ) -> Result<bool, VaultError> {
        if self.cancel.is_cancelled() {
            return Err(VaultError::Cancelled);
        }
        let sealed = self
            .keys
            .seal(payload, &self.keys.scope_tag(scope), id)
            .map_err(|_| VaultError::Seal)?;
        if !self.chain_exists()? {
            return Err(VaultError::ChainMissing);
        }
        let directory = self.scope_path(scope);
        match self.folder.create_directory(&directory) {
            Ok(()) | Err(FolderError::Exists) => {}
            Err(e) => return Err(self.missing_or(e)),
        }
        if expired() {
            return Ok(false);
        }
        self.folder
            .write(&format!("{directory}/{}", file_name(id)), &sealed)
            .map(|()| true)
            .map_err(|e| self.missing_or(e))
    }

    fn missing_or(&self, error: FolderError) -> VaultError {
        if error != FolderError::TimedOut && !self.chain_exists().unwrap_or(true) {
            VaultError::ChainMissing
        } else {
            VaultError::Folder(error)
        }
    }

    pub fn remove(&self, scope: &str, ids: &[String]) -> Result<(), FolderError> {
        let directory = self.scope_path(scope);
        let mut first = None;
        for id in ids {
            match self
                .folder
                .remove(&format!("{directory}/{}", file_name(id)))
            {
                Ok(()) | Err(FolderError::Missing) => {}
                Err(e) => first = first.or(Some(e)),
            }
            self.folder
                .remove(&format!("{directory}/.{id}.nns.icloud"))
                .ok();
        }
        first.map_or(Ok(()), Err)
    }
}
