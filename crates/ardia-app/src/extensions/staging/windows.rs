use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ardia_fs::beneath::{Folder, file_identity};
use ardia_fs::opened_file::{Links, Opened, open};

use super::{
    STAGED_CRX_NAME, STAGED_THIS_RUN, STAGING_MARKER, STAGING_PREFIX, is_staging_name, refused,
};

pub struct StagedCrx {
    pub folder: PathBuf,
    pub file: PathBuf,
    root: Folder,
    holding: Option<Folder>,
    identity: (u64, u128),
    name: String,
}

impl Drop for StagedCrx {
    fn drop(&mut self) {
        drop(self.holding.take());
        if let Err(problem) = reclaim_one(&self.root, &self.name, Some(self.identity)) {
            log::warn!("a staged extension wasn't removed: {problem}");
        }
        STAGED_THIS_RUN.lock().remove(&self.name);
    }
}

fn reclaim_one(root: &Folder, name: &str, expected: Option<(u64, u128)>) -> io::Result<bool> {
    if !is_staging_name(name.as_bytes()) {
        return Ok(false);
    }
    let dir = root.folder_at(name)?;
    let id = dir.identity()?;
    let contents = dir.limited_names(3)?;
    if expected.is_some_and(|expected| expected != id)
        || !contents.iter().any(|entry| entry == STAGING_MARKER)
        || contents
            .iter()
            .any(|entry| entry != STAGING_MARKER && entry != STAGED_CRX_NAME)
        || contents
            .iter()
            .any(|name| !dir.regular_size(name).is_ok_and(|size| size.is_some()))
    {
        return Ok(false);
    }
    dir.delete_regular(STAGED_CRX_NAME)?;
    dir.delete_regular(STAGING_MARKER)?;
    drop(dir);
    root.remove_folder_if(name, |file| file_identity(file).ok() == Some(id))
}

pub fn stage_dropped_crx(path: &Path, root: &Path, limit: u64) -> io::Result<StagedCrx> {
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("crx"))
    {
        return Err(refused("not an absolute path to a .crx file"));
    }
    let (source, meta) = match open(path, Links::Refuse) {
        Opened::File(file, meta) => (file, meta),
        Opened::Failed(error) => return Err(error),
        Opened::Missing => return Err(refused("not a regular file")),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err(refused("not a regular file within the size limit"));
    }

    std::fs::create_dir_all(root)?;
    let root = Folder::open(root)?;
    let name = format!("{STAGING_PREFIX}{}", uuid::Uuid::new_v4().simple());
    let mut active = STAGED_THIS_RUN.lock();
    let held = root.create_folder_new(&name)?;
    let identity = held.identity()?;
    let folder = held.path()?;
    drop(held.create_regular(STAGING_MARKER)?);
    active.insert(name.clone());
    drop(active);
    let staged = StagedCrx {
        file: folder.join(STAGED_CRX_NAME),
        folder,
        root,
        holding: Some(held),
        identity,
        name,
    };
    let mut out = staged
        .holding
        .as_ref()
        .ok_or_else(|| refused("the staging folder is missing"))?
        .create_regular(STAGED_CRX_NAME)?;
    let copied = io::copy(&mut source.take(limit.saturating_add(1)), &mut out)?;
    if copied > limit {
        return Err(refused("over the size limit"));
    }
    out.sync_all()?;
    Ok(staged)
}

pub fn reclaim_dropped_crx_staging(root: &Path) -> io::Result<usize> {
    let dir = match Folder::open(root) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let active = STAGED_THIS_RUN.lock();
    let mut reclaimed = 0;
    for name in dir.limited_names(4096)? {
        if !active.contains(&name) {
            match reclaim_one(&dir, &name, None) {
                Ok(true) => reclaimed += 1,
                Ok(false) => {}
                Err(problem) => {
                    log::warn!("an abandoned staged extension wasn't removed: {problem}")
                }
            }
        }
    }
    Ok(reclaimed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_folder_stages_only_a_bounded_regular_crx_and_reclaims_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("staging");
        let source = tmp.path().join("input.crx");
        std::fs::write(&source, b"extension").unwrap();
        assert!(stage_dropped_crx(&source, &root, 2).is_err());
        assert!(stage_dropped_crx(Path::new("input.crx"), &root, 32).is_err());
        let staged = stage_dropped_crx(&source, &root, 32).unwrap();
        assert_eq!(std::fs::read(&staged.file).unwrap(), b"extension");
        assert_eq!(reclaim_dropped_crx_staging(&root).unwrap(), 0);
        let folder = staged.folder.clone();
        drop(staged);
        assert!(!folder.exists());
    }
}
