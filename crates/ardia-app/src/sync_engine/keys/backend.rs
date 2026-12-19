use crate::sync_engine::keys::{FileKeyStore, KeyStore};
use std::path::Path;

pub fn store_for(data_dir: &Path, _scratch: bool) -> Box<dyn KeyStore> {
    Box::new(FileKeyStore::new(data_dir))
}
