use super::{FileKeyStore, KeyStore, Path};

pub fn store_for(data_dir: &Path, _scratch: bool) -> Box<dyn KeyStore> {
    Box::new(FileKeyStore::new(data_dir))
}
