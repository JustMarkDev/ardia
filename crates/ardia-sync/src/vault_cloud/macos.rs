use std::sync::Arc;

use crate::vault::Ubiquity;

pub fn ubiquity() -> Arc<dyn Ubiquity> {
    Arc::new(crate::vault::ICloudFolders)
}
