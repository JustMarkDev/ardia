use std::sync::Arc;

use crate::vault::Ubiquity;

#[path = "../vault/macos.rs"]
mod folders;
pub use folders::ICloudFolders;

pub(crate) fn replacement_folder(parent: &std::path::Path) -> Option<std::path::PathBuf> {
    folders::replacement_folder(parent.to_str()?).or_else(crate::vault_cloud::temporary_folder)
}

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    Arc::new(ICloudFolders)
}
