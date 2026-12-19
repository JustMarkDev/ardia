use crate::native_messaging::{Probe, probe};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(crate) struct TargetDirectory {
    pub(crate) path: PathBuf,
}

impl TargetDirectory {
    pub(crate) fn open(
        target_dir: &Path,
        hosts: &BTreeMap<String, Vec<u8>>,
        unusable: usize,
    ) -> Result<Self, Probe> {
        if !private_folder(target_dir) {
            return Err(probe(target_dir, hosts, unusable));
        }
        Ok(Self {
            path: target_dir.to_path_buf(),
        })
    }
}

fn private_folder(dir: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir);
    let Ok(folder) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir)
    else {
        return false;
    };
    folder.metadata().is_ok_and(|meta| {
        meta.uid() == unsafe { libc::geteuid() }
            && (meta.mode() & 0o022 == 0
                || folder
                    .set_permissions(std::fs::Permissions::from_mode(meta.mode() & !0o022))
                    .is_ok())
    })
}
