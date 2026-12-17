use std::path::{Path, PathBuf};

use super::{LARGEST_SHARED_IMAGE, STAGING_PREFIX};

pub fn staged_image(path: Option<&str>) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let path = PathBuf::from(path?);
    let parent = path.parent().filter(|_| path.is_absolute())?;
    let staging = format!("{STAGING_PREFIX}{}", std::process::id());
    if parent.file_name()?.to_str()? != staging {
        return None;
    }
    let dir = std::fs::symlink_metadata(parent).ok()?;
    let file = std::fs::symlink_metadata(&path).ok()?;
    let private = |meta: &std::fs::Metadata| meta.mode() & 0o077 == 0 && meta.uid() == dir.uid();
    (dir.is_dir()
        && private(&dir)
        && file.is_file()
        && private(&file)
        && file.len() > 0
        && file.len() <= LARGEST_SHARED_IMAGE as u64)
        .then_some(path)
}

pub(super) fn private_dir(path: &Path) -> bool {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    if std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .is_err()
    {
        return false;
    }
    std::fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_dir() && !meta.file_type().is_symlink() && meta.permissions().mode() & 0o077 == 0
    })
}

pub(super) fn copy_staged(staged: &Path, file: &Path, limit: u64) -> bool {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let crate::opened_file::Opened::File(from, meta) =
        crate::opened_file::open(staged, crate::opened_file::Links::Refuse)
    else {
        return false;
    };
    let mine = meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0;
    if !meta.is_file() || !mine || meta.len() == 0 || meta.len() > limit {
        return false;
    }
    if let Some(cloned) = super::platform::clone_checked(&from, file, limit) {
        return cloned;
    }
    let Ok(mut out) = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)
    else {
        return false;
    };
    std::io::copy(
        &mut std::io::Read::take(from, limit.saturating_add(1)),
        &mut out,
    )
    .is_ok_and(|copied| copied > 0 && copied <= limit)
}
