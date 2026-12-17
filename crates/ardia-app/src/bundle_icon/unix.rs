use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::{BundleIdentity, IconIdentity, custom_icon_path};

pub fn bundle_identity(path: &Path) -> Option<BundleIdentity> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.file_type().is_dir().then(|| BundleIdentity {
        device: meta.dev(),
        inode: meta.ino(),
    })
}

pub fn icon_identity(bundle: &Path) -> IconIdentity {
    let file = custom_icon_path(bundle);
    let meta = match std::fs::symlink_metadata(&file) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return IconIdentity::Absent,
        Err(_) => return IconIdentity::Unknown,
    };
    if !meta.file_type().is_file() {
        return IconIdentity::Unknown;
    }
    let mut fork = file.into_os_string();
    fork.push("/..namedfork/rsrc");
    let fork_len = match std::fs::metadata(fork) {
        Ok(fork) => fork.len(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(_) => return IconIdentity::Unknown,
    };
    IconIdentity::Known(format!(
        "{}:{}:{}.{}:{}.{}:{}",
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
        fork_len
    ))
}
