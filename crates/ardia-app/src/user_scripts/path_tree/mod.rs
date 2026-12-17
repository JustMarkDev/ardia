use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::{Held, refused_input};

#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(not(windows))]
#[path = "portable.rs"]
mod platform;

use platform::is_reparse;
pub(super) use platform::stamp_of;

pub struct Dir(PathBuf);

fn child(dir: &Path, name: &str) -> io::Result<PathBuf> {
    if !super::plain_name(name) {
        return Err(refused_input("not a plain name"));
    }
    let path = dir.join(name);
    let only_normal = path
        .strip_prefix(dir)
        .ok()
        .map(|rest| rest.components().collect::<Vec<_>>())
        .is_some_and(|parts| {
            parts.len() == 1 && matches!(parts[0], std::path::Component::Normal(_))
        });
    if !only_normal {
        return Err(refused_input("not a plain name"));
    }
    Ok(path)
}

fn open_without_following(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    platform::open_flags(&mut options);
    options.open(path)
}

impl Dir {
    pub fn open(path: &Path) -> io::Result<Dir> {
        if std::fs::metadata(path)?.is_dir() {
            Ok(Dir(path.to_path_buf()))
        } else {
            Err(refused_input("not a folder"))
        }
    }

    pub fn sub(&self, name: &str) -> io::Result<Option<Dir>> {
        let path = child(&self.0, name)?;
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(problem) => return Err(problem),
        };
        if is_reparse(&meta) || !meta.is_dir() {
            return Err(refused_input("not a plain folder"));
        }
        let opened = open_without_following(&path)?.metadata()?;
        if is_reparse(&opened) || !opened.is_dir() {
            return Err(refused_input("not a plain folder"));
        }
        Ok(Some(Dir(path)))
    }

    pub fn make_sub(&self, name: &str) -> io::Result<()> {
        match std::fs::create_dir(child(&self.0, name)?) {
            Ok(()) => Ok(()),
            Err(problem) if problem.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(problem) => Err(problem),
        }
    }

    pub fn file(&self, name: &str) -> io::Result<Option<File>> {
        let path = child(&self.0, name)?;
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if is_reparse(&meta) || !meta.is_file() => {
                return Err(refused_input("not a plain file"));
            }
            Ok(_) => {}
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(problem) => return Err(problem),
        }
        let file = match open_without_following(&path) {
            Ok(file) => file,
            Err(problem) if problem.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(problem) => return Err(problem),
        };
        let meta = file.metadata()?;
        if is_reparse(&meta) || !meta.is_file() {
            return Err(refused_input("not a plain file"));
        }
        Ok(Some(file))
    }

    pub fn stamp(&self) -> io::Result<String> {
        open_without_following(&self.0)?
            .metadata()
            .map(|meta| stamp_of(&meta))
    }

    pub fn identity(&self) -> io::Result<PathBuf> {
        open_without_following(&self.0)?;
        Ok(self.0.clone())
    }

    pub fn lock_shared(&self, name: &str) -> io::Result<Option<Held>> {
        let path = child(&self.0, name)?;
        if let Ok(meta) = std::fs::symlink_metadata(&path)
            && (is_reparse(&meta) || !meta.is_file())
        {
            return Err(refused_input("not a plain file"));
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        platform::lock_flags(&mut options);
        let file = options.open(&path)?;
        let meta = file.metadata()?;
        if is_reparse(&meta) || !meta.is_file() {
            return Err(refused_input("not a plain file"));
        }
        super::try_shared(file)
    }

    pub fn write_atomic(&self, name: &str, temp: &str, bytes: &[u8]) -> io::Result<()> {
        let target = child(&self.0, name)?;
        let staged = child(&self.0, temp)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)?;
        let wrote = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let placed = wrote.and_then(|()| std::fs::rename(&staged, &target));
        if placed.is_err() {
            let _ = std::fs::remove_file(&staged);
        }
        placed
    }
}
