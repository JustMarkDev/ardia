use std::sync::Arc;

use crate::vault::Ubiquity;

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    Arc::new(crate::vault::PlainFolders)
}

#[cfg(unix)]
pub(crate) fn replacement_folder(_: &std::path::Path) -> Option<std::path::PathBuf> {
    crate::vault_cloud::temporary_folder()
}
