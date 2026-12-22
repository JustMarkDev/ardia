use super::{NewFolderError, Vault, missing};
use ardia_fs::beneath::{Folder, file_identity, is_staged_write};
use ardia_state::sync_engine::{
    TransportError,
    sync_core::{is_tag, vault},
};

pub(crate) fn held(found: &std::fs::Metadata) -> (u64, u64) {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x0000_1000;
    const RECALL_ON_OPEN: u32 = 0x0004_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
    let away = found.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS);
    (found.creation_time(), u64::from(away))
}

impl Vault {
    pub(super) fn open_chain(&self) -> std::io::Result<Folder> {
        Folder::open_read_only(&self.folder)?.folder_at(self.keys.chain_tag())
    }

    pub fn local_chain_state(&self) -> std::io::Result<bool> {
        let root = Folder::open_read_only(&self.folder)?;
        match root.folder_at(self.keys.chain_tag()) {
            Ok(_) => Ok(true),
            Err(problem) if missing(&problem) => Ok(false),
            Err(problem) => Err(problem),
        }
    }

    pub(super) fn create_local_chain(&self) -> std::io::Result<()> {
        Folder::open_read_only(&self.folder)?.create_folder(self.keys.chain_tag())
    }

    pub fn create_chain_in_new_folder(&self) -> Result<(), NewFolderError> {
        use std::io::ErrorKind;
        let failed = |e: std::io::Error| NewFolderError::Failed(e.to_string());
        let Some((parent, name)) = self
            .folder
            .parent()
            .zip(self.folder.file_name().and_then(|n| n.to_str()))
        else {
            return Err(NewFolderError::Failed("the sync folder has no name".into()));
        };
        std::fs::create_dir_all(parent).map_err(failed)?;
        let parent = Folder::open_read_only(parent).map_err(failed)?;
        let staging = format!(".ardia-vault-{}", uuid::Uuid::new_v4().simple());
        let temp = parent.create_folder_new(&staging).map_err(failed)?;
        let id = temp.identity().map_err(failed)?;
        let tag = self.keys.chain_tag();
        let made = temp.create_folder_new(tag).map(drop);
        drop(temp);
        let placed = made.and_then(|()| parent.move_entry(&staging, &parent, name, false));
        if placed.is_err() {
            if let Ok(temp) = parent.folder_at(&staging)
                && temp.identity().ok() == Some(id)
            {
                let _ = temp.remove_folder(tag);
            }
            let _ = parent.remove_folder_if(&staging, |file| file_identity(file).ok() == Some(id));
        }
        placed.map_err(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                NewFolderError::Exists
            } else {
                failed(e)
            }
        })
    }

    pub(super) fn delete_local_chain(&self) -> std::io::Result<()> {
        let root = Folder::open_read_only(&self.folder)?;
        let tag = self.keys.chain_tag();
        let chain = match root.folder_at(tag) {
            Ok(chain) => chain,
            Err(error) if missing(&error) => return Ok(()),
            Err(error) => return Err(error),
        };
        let identity = chain.identity()?;
        for scope in chain.limited_names(20_001)? {
            if !is_tag(&scope) {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            let folder = chain.folder_at(&scope)?;
            let id = folder.identity()?;
            for name in folder.limited_names(20_001)? {
                let suffix = format!(".{}", vault::FILE_EXTENSION);
                if is_staged_write(&name) {
                    folder.delete_regular(&name)?;
                    continue;
                }
                if !name.strip_suffix(&suffix).is_some_and(is_tag) {
                    return Err(std::io::ErrorKind::InvalidData.into());
                }
                folder.delete_regular(&name)?;
            }
            drop(folder);
            if !chain.remove_folder_if(&scope, |file| file_identity(file).ok() == Some(id))? {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
        }
        drop(chain);
        if !root.remove_folder_if(tag, |file| file_identity(file).ok() == Some(identity))? {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    pub(super) fn write_local(
        &self,
        scope_tag: &str,
        id: &str,
        sealed: &[u8],
    ) -> Result<(), TransportError> {
        #[cfg(test)]
        if super::FAIL_WRITES.with(std::cell::Cell::get) {
            return Err(TransportError::Failed("vault write refused".into()));
        }
        let chain = self.open_chain().map_err(|e| {
            if missing(&e) {
                TransportError::ChainMissing
            } else {
                TransportError::Failed(e.to_string())
            }
        })?;
        chain
            .create_folder(scope_tag)
            .and_then(|_| chain.folder_at(scope_tag))
            .and_then(|folder| folder.replace(&vault::file_name(id), sealed))
            .map_err(|e| TransportError::Failed(e.to_string()))
    }

    pub(super) fn remove_local_files(
        &self,
        scope_tag: &str,
        ids: &[String],
    ) -> Result<(), TransportError> {
        let folder = match self.open_scope(scope_tag) {
            Ok(folder) => folder,
            Err(e) if missing(&e) => return Ok(()),
            Err(e) => return Err(TransportError::Failed(e.to_string())),
        };
        for id in ids.iter().filter(|id| is_tag(id)) {
            folder
                .delete_regular(&vault::file_name(id))
                .map_err(|e| TransportError::Failed(e.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn desktop_folder_creates_and_uses_a_vault_without_replacing_an_existing_folder() {
    use super::{PlainFolders, SyncKeys};
    use std::collections::HashSet;
    use std::sync::Arc;

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("Vault");
    let vault = Vault::new(
        &path,
        Arc::new(SyncKeys::new(&[9; 32])),
        Arc::new(PlainFolders),
    );
    vault.create_chain_in_new_folder().unwrap();
    assert!(matches!(
        vault.create_chain_in_new_folder(),
        Err(NewFolderError::Exists)
    ));
    let id = ardia_state::sync_engine::sync_core::new_file_id().unwrap();
    vault
        .write_with_id("personal", br#"{"records":[]}"#, &id)
        .unwrap();
    assert!(
        vault
            .write_with_id("personal", b"{}", "../outside")
            .is_err()
    );
    let listing = vault.read_scope("personal", &HashSet::new()).unwrap();
    assert_eq!(listing.files.len(), 1);
    assert_eq!(listing.files[0].0, id);
    vault.delete_chain().unwrap();
    assert!(!vault.chain_exists());
}
