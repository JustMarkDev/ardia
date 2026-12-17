use std::path::Path;

use super::{BundleIdentity, IconIdentity};

pub fn bundle_identity(_path: &Path) -> Option<BundleIdentity> {
    None
}

pub fn icon_identity(_bundle: &Path) -> IconIdentity {
    IconIdentity::Unknown
}
