use super::{
    Budget, FolderError, Identity, Kind, Listing, MAX_ENTRIES, OUTSIDE, Resolved, folder_name,
    last_component, link_url, sf,
};
use crate::plugins::beneath::Folder;
use crate::sync_engine::vault::Ubiquity;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(super) struct Dir {
    folder: Arc<Folder>,
    pub(super) path: PathBuf,
}

fn code(error: &io::Error) -> i32 {
    match error.kind() {
        ErrorKind::NotFound => libc::ENOENT,
        ErrorKind::InvalidInput | ErrorKind::InvalidData | ErrorKind::NotADirectory => {
            libc::ENOTDIR
        }
        _ => libc::EIO,
    }
}

fn identity(folder: &Folder) -> io::Result<Identity> {
    let (volume, file) = folder.identity()?;
    let inode = (file as u64) ^ ((file >> 64) as u64).rotate_left(23);
    Ok(Identity {
        device: volume as i64,
        inode: inode as i64,
    })
}

impl Dir {
    fn new(folder: Folder) -> io::Result<Self> {
        Ok(Self {
            path: folder.path()?,
            folder: Arc::new(folder),
        })
    }

    pub(super) fn open_child(&self, name: &str) -> Result<Self, i32> {
        self.folder
            .folder_at(name)
            .and_then(Self::new)
            .map_err(|e| code(&e))
    }

    pub(super) fn create_child(&self, name: &str) -> Result<(), String> {
        self.folder.create_folder(name).map_err(|e| e.to_string())
    }

    pub(super) fn kind(&self, name: &str) -> Kind {
        match self.folder.metadata_at(name) {
            Ok(None) => Kind::Missing,
            Ok(Some(meta)) if meta.is_dir() => Kind::Directory,
            Ok(Some(_)) => Kind::File,
            Err(e) if e.kind() == ErrorKind::InvalidData => Kind::Symlink,
            Err(_) => Kind::Blocked,
        }
    }

    pub(super) fn entry_size(&self, name: &str) -> usize {
        self.folder
            .regular_size(name)
            .ok()
            .flatten()
            .unwrap_or_default() as usize
    }

    pub(super) fn names(
        &self,
        budget: Option<&mut Budget>,
        stop: usize,
    ) -> io::Result<Vec<String>> {
        let limit = budget.as_ref().map_or(stop, |b| {
            stop.min((MAX_ENTRIES + 1).saturating_sub(b.entries))
        });
        let names = self.folder.limited_names(limit)?;
        if let Some(budget) = budget {
            budget.entries += names.len();
        }
        Ok(names)
    }

    pub(super) fn bounded_read(&self, name: &str, limit: usize) -> Option<Vec<u8>> {
        self.folder.read_bounded(name, limit).ok().flatten()
    }
}

fn resolved(folder: &Folder) -> io::Result<Resolved> {
    let path = folder
        .path()?
        .into_os_string()
        .into_string()
        .map_err(|_| ErrorKind::InvalidData)?;
    Ok(Resolved {
        path,
        identity: identity(folder)?,
    })
}

fn refused_folder(path: &Path) -> bool {
    if path.parent().is_none() {
        return true;
    }
    [
        "USERPROFILE",
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ]
    .into_iter()
    .filter_map(std::env::var_os)
    .filter_map(|value| std::fs::canonicalize(value).ok())
    .any(|blocked| {
        blocked.as_os_str().eq_ignore_ascii_case(path.as_os_str())
            || blocked.parent().is_some_and(|parent| {
                parent.parent().is_some()
                    && parent.as_os_str().eq_ignore_ascii_case(path.as_os_str())
            })
    })
}

pub fn resolve(path: &str) -> Result<Resolved, FolderError> {
    let folder =
        Folder::open_chosen(Path::new(path)).map_err(|e| FolderError::Failed(e.to_string()))?;
    let found = resolved(&folder).map_err(|e| FolderError::Failed(e.to_string()))?;
    if refused_folder(Path::new(&found.path)) {
        return Err(FolderError::Refused(
            "Pick a folder inside your documents or cloud drive.".into(),
        ));
    }
    Ok(found)
}

pub fn create(
    parent: &str,
    expected: Option<Identity>,
    name: &str,
) -> Result<Resolved, FolderError> {
    let path = Path::new(parent);
    let failed = |e: io::Error| FolderError::Failed(e.to_string());
    if expected.is_none() {
        std::fs::create_dir_all(path).map_err(failed)?;
    }
    let parent = Folder::open_read_only(path).map_err(failed)?;
    if expected.is_some_and(|expected| identity(&parent).ok() != Some(expected)) {
        return Err(FolderError::Refused(
            "The chosen parent folder has changed.".into(),
        ));
    }
    let stem = folder_name(name).replace(['\\', '<', '>', '"', '|', '?', '*'], "-");
    let stem = stem.trim_end_matches(['.', ' ']);
    for number in 1..=MAX_ENTRIES {
        let candidate = if number == 1 {
            stem.to_owned()
        } else {
            format!("{stem} {number}")
        };
        match parent.create_folder_new(&candidate) {
            Ok(child) => return resolved(&child).map_err(failed),
            Err(problem) if problem.kind() == ErrorKind::AlreadyExists => {}
            Err(problem) => return Err(failed(problem)),
        }
    }
    Err(FolderError::Failed(
        "Too many folders use that name.".into(),
    ))
}

pub fn discard(made: &Resolved) -> bool {
    let path = Path::new(&made.path);
    let Some((parent, name)) = path
        .parent()
        .zip(path.file_name().and_then(|name| name.to_str()))
    else {
        return false;
    };
    Folder::open_read_only(parent)
        .and_then(|parent| {
            parent.remove_folder_if(name, |file| {
                crate::plugins::beneath::file_identity(file)
                    .map(|(volume, id)| Identity {
                        device: volume as i64,
                        inode: ((id as u64) ^ ((id >> 64) as u64).rotate_left(23)) as i64,
                    })
                    .is_ok_and(|found| found == made.identity)
            })
        })
        .unwrap_or(false)
}

pub(super) fn open_root(root: &str, expected: Option<Identity>) -> Result<Dir, Listing> {
    let path = Path::new(root);
    let folder = Folder::open_read_only(path).map_err(|e| {
        if e.kind() == ErrorKind::NotFound {
            Listing::Missing
        } else {
            Listing::Failed(format!("Can’t open “{}”: {e}", last_component(root)))
        }
    })?;
    if expected.is_some_and(|expected| identity(&folder).ok() != Some(expected)) {
        return Err(Listing::Failed(format!(
            "“{}” isn’t the folder Ardia added any more.",
            last_component(root)
        )));
    }
    Dir::new(folder).map_err(|e| Listing::Failed(e.to_string()))
}

pub(super) fn parent_of(parts: &[String], root: &Dir) -> Result<Option<Dir>, String> {
    let mut folder = Dir {
        folder: root.folder.clone(),
        path: root.path.clone(),
    };
    for part in &parts[..parts.len() - 1] {
        match folder.open_child(part) {
            Ok(child) => folder = child,
            Err(libc::ENOENT) => return Ok(None),
            Err(_) => return Err(OUTSIDE.to_owned()),
        }
    }
    if matches!(
        folder.kind(parts.last().map_or("", String::as_str)),
        Kind::Blocked | Kind::Symlink
    ) {
        return Err(OUTSIDE.to_owned());
    }
    Ok(Some(folder))
}

pub(super) fn write_link(
    data: &[u8],
    dir: &Dir,
    name: &str,
    create: bool,
    expect: Option<&str>,
) -> Result<bool, String> {
    let replace = match dir.kind(name) {
        Kind::Missing if expect.is_none() => false,
        Kind::File
            if !create
                && expect.is_none_or(|want| link_url(dir, name).as_deref() == Some(want)) =>
        {
            true
        }
        _ => return Ok(false),
    };
    dir.folder
        .write_atomic(name, data, replace)
        .map(|()| true)
        .or_else(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                Ok(false)
            } else {
                Err(e.to_string())
            }
        })
}

pub(super) fn move_entry(from: &Dir, name: &str, to: &Dir, target: &str) -> Result<bool, String> {
    from.folder
        .move_entry(name, &to.folder, target, false)
        .map(|()| true)
        .or_else(|e| {
            if e.kind() == ErrorKind::AlreadyExists {
                Ok(false)
            } else {
                Err(e.to_string())
            }
        })
}

pub(super) fn delete_link(
    dir: &Dir,
    name: &str,
    expect: &str,
    _ubiquity: &dyn Ubiquity,
) -> Result<bool, String> {
    if link_url(dir, name).as_deref() == Some(expect) {
        dir.folder.delete_regular(name).map_err(|e| e.to_string())?;
    }
    Ok(true)
}

pub(super) fn remove_empty_directory(parent: &Dir, name: &str) -> Result<(), String> {
    let Ok(dir) = parent.folder.folder_at(name) else {
        return Ok(());
    };
    let id = dir.identity().map_err(|e| e.to_string())?;
    let list = dir.limited_names(2).map_err(|e| e.to_string())?;
    if list.iter().any(|entry| entry != sf::MANIFEST) {
        return Ok(());
    }
    let manifest = dir
        .read_bounded(sf::MANIFEST, super::MAX_MANIFEST_BYTES)
        .map_err(|e| e.to_string())?;
    if manifest.is_some() {
        dir.delete_regular(sf::MANIFEST)
            .map_err(|e| e.to_string())?;
    }
    drop(dir);
    if parent
        .folder
        .remove_folder_if(name, |file| {
            crate::plugins::beneath::file_identity(file).ok() == Some(id)
        })
        .unwrap_or(false)
    {
        return Ok(());
    }
    if let Some(manifest) = manifest
        && let Ok(dir) = parent.folder.folder_at(name)
        && dir.identity().ok() == Some(id)
    {
        let _ = dir.write_atomic(sf::MANIFEST, &manifest, false);
    }
    Ok(())
}

pub(super) fn binary_plist_as_xml(_data: &[u8]) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardia_state::shared_folders::FolderOp;

    #[test]
    fn desktop_folder_shared_operations_hold_identity_and_refuse_outside_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = resolve(tmp.path().to_str().unwrap()).unwrap();
        let folder = create(&parent.path, Some(parent.identity), "Links").unwrap();
        let ubiquity = crate::sync_engine::vault::PlainFolders;
        for path in [
            "../outside",
            "inside/../../../outside",
            r"inside\outside",
            "inside:stream",
        ] {
            assert!(
                super::super::apply(
                    &folder.path,
                    Some(folder.identity),
                    &[FolderOp::Mkdir {
                        path: path.to_owned()
                    }],
                    &ubiquity,
                )
                .is_err()
            );
        }
        let allowed = FolderOp::Mkdir {
            path: "inside".to_owned(),
        };
        assert!(
            super::super::apply(&folder.path, Some(folder.identity), &[allowed], &ubiquity)
                .unwrap()
                .is_empty()
        );
        let Listing::Found(view) =
            super::super::read(&folder.path, Some(folder.identity), &ubiquity)
        else {
            panic!("could not read the shared folder");
        };
        assert_eq!(view.entries.len(), 1);
        assert!(!discard(&folder));
        let replaced = Identity {
            device: folder.identity.device,
            inode: folder.identity.inode ^ 1,
        };
        assert!(matches!(
            super::super::read(&folder.path, Some(replaced), &ubiquity),
            Listing::Failed(_)
        ));
    }
}
