use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use ardia_state::actions::Action;
use ardia_state::shared_folders::{
    self as sf, BaseEntry, FolderOp, LocalEntry, RemoteEntry, RemoteLevel,
};
use ardia_state::windows::WindowKind;
use ardia_state::{BrowserState, BrowserStore, GroupId, ProfileId};
use ardia_ui::host_data::{SharedFolderState, SharedFolderStatus};
use parking_lot::{Condvar, Mutex};
use serde_json::{Map, Value, json};

use crate::coordinator::AppCoordinator;

mod actions;
mod bindings;
mod groups;
#[cfg_attr(unix, path = "shared_folders/unix.rs")]
#[cfg_attr(windows, path = "shared_folders/windows.rs")]
mod platform;
#[cfg_attr(target_os = "macos", path = "shared_folders/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "shared_folders/desktop.rs")]
mod sharing;
mod storage;

pub use actions::*;
pub use bindings::*;
pub use groups::*;
use platform::{
    Dir, delete_link, move_entry, open_root, parent_of, remove_empty_directory, write_link,
};
pub use platform::{create, discard, resolve};
use sharing::binary_plist_as_xml;
use storage::icloud_drive;
pub use storage::*;

pub const DOC: &str = "shared-folders.json";
pub const DOC_VERSION: u64 = 1;
const LOCAL_SETTLE: Duration = Duration::from_millis(300);
const REMOTE_SETTLE: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_secs(60);
const CONFLICT_RETRY: Duration = Duration::from_secs(3);
const SAVE_WAIT: Duration = Duration::from_secs(5);
const MAX_DEPTH: usize = 8;
const MAX_LINK_BYTES: usize = 64 * 1024;
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;
const MAX_SCAN_BYTES: usize = 32 * 1024 * 1024;
const PLACEHOLDER: &str = ".icloud";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub device: i64,
    pub inode: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub path: String,
    pub identity: Identity,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub path: String,
    pub base: Vec<BaseEntry>,
    pub added_at: i64,
    pub identity: Option<Identity>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderError {
    Refused(String),
    Failed(String),
}

impl FolderError {
    pub fn text(&self) -> String {
        match self {
            FolderError::Refused(t) | FolderError::Failed(t) => t.clone(),
        }
    }
}

fn last_component(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

fn errno_text(code: i32) -> String {
    std::io::Error::from_raw_os_error(code)
        .to_string()
        .split(" (os error")
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Directory,
    Other,
    Missing,
    Blocked,
}

#[derive(Default)]
struct Budget {
    entries: usize,
    bytes: usize,
}

impl Budget {
    fn exceeded(&self) -> bool {
        self.entries > MAX_ENTRIES || self.bytes > MAX_SCAN_BYTES
    }
}

pub fn folder_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c == '/' || c == ':' { '-' } else { c })
        .collect();
    let cleaned = cleaned.trim();
    let visible = cleaned.trim_start_matches('.');
    let mut capped = String::new();
    for ch in visible.chars() {
        if capped.len() + ch.len_utf8() > 200 {
            break;
        }
        capped.push(ch);
    }
    if capped.is_empty() {
        "Shared Folder".to_owned()
    } else {
        capped
    }
}

pub enum Listing {
    Missing,
    Failed(String),
    Found(RemoteLevel),
}

fn is_link_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.to_string_lossy().to_lowercase() == "webloc")
}

fn waiting_for(path: &Path, ubiquity: &dyn crate::sync_engine::vault::Ubiquity) -> bool {
    if ubiquity.downloading(path) {
        ubiquity.start_download(path);
        return true;
    }
    false
}

fn plist_text(data: &[u8]) -> Option<String> {
    if data.starts_with(b"bplist") {
        return binary_plist_as_xml(data);
    }
    String::from_utf8(data.to_vec()).ok()
}

fn exceeded_level() -> RemoteLevel {
    RemoteLevel {
        entries: Vec::new(),
        manifest: None,
        manifest_pending: true,
    }
}

fn level(
    dir: &Dir,
    depth: usize,
    budget: &mut Budget,
    ubiquity: &dyn crate::sync_engine::vault::Ubiquity,
) -> Result<RemoteLevel, String> {
    let dir_name = last_component(&dir.path.to_string_lossy());
    let mut names = dir.names(Some(budget), usize::MAX).map_err(|err| {
        let problem = err
            .raw_os_error()
            .map_or_else(|| err.to_string(), errno_text);
        format!("Can’t read “{dir_name}”: {problem}")
    })?;
    if budget.exceeded() {
        return Ok(exceeded_level());
    }
    names.sort();
    let present: HashSet<String> = names.iter().cloned().collect();
    let mut entries = Vec::new();
    let mut manifest: Option<String> = None;
    let mut manifest_pending = false;
    for name in names {
        let path = dir.path.join(&name);
        let kind = dir.kind(&name);
        if name.starts_with('.') {
            if name == sf::MANIFEST {
                let text = if kind == Kind::File && !waiting_for(&path, ubiquity) {
                    coordinated_read(&path, || dir.bounded_read(&name, MAX_MANIFEST_BYTES))
                        .and_then(|d| plist_text(&d))
                } else {
                    None
                };
                match text {
                    Some(text) => {
                        budget.bytes += text.len();
                        if budget.exceeded() {
                            return Ok(exceeded_level());
                        }
                        manifest = Some(text);
                    }
                    None => manifest_pending = true,
                }
                continue;
            }
            if !name.ends_with(PLACEHOLDER) || kind != Kind::File {
                continue;
            }
            let real = name[1..name.len() - PLACEHOLDER.len()].to_owned();
            ubiquity.start_download(&dir.path.join(&real));
            if real == sf::MANIFEST {
                manifest_pending = true;
            } else if is_link_name(&real) && !present.contains(&real) {
                entries.push(RemoteEntry::Held {
                    file: real,
                    waiting: true,
                });
            }
            continue;
        }
        match kind {
            Kind::Directory => {
                let package = std::fs::metadata(&path).is_ok() && is_package(&path);
                if package || depth >= MAX_DEPTH {
                    entries.push(RemoteEntry::Held {
                        file: name,
                        waiting: false,
                    });
                    continue;
                }
                match dir.open_child(&name) {
                    Ok(child) => {
                        let inner = level(&child, depth + 1, budget, ubiquity)?;
                        if budget.exceeded() {
                            return Ok(exceeded_level());
                        }
                        entries.push(RemoteEntry::Dir {
                            file: name,
                            level: inner,
                        });
                    }
                    Err(code) if code == libc::ENOENT => {}
                    Err(code) if code == libc::ELOOP || code == libc::ENOTDIR => {
                        entries.push(RemoteEntry::Held {
                            file: name,
                            waiting: false,
                        })
                    }
                    Err(code) => return Err(format!("Can’t read “{name}”: {}", errno_text(code))),
                }
            }
            Kind::File if is_link_name(&name) => {
                let size = dir.entry_size(&name);
                if size > MAX_LINK_BYTES {
                    entries.push(RemoteEntry::Held {
                        file: name,
                        waiting: false,
                    });
                } else if waiting_for(&path, ubiquity) {
                    entries.push(RemoteEntry::Held {
                        file: name,
                        waiting: true,
                    });
                } else if let Some(text) =
                    coordinated_read(&path, || dir.bounded_read(&name, MAX_LINK_BYTES))
                        .and_then(|d| plist_text(&d))
                {
                    budget.bytes += text.len();
                    if budget.exceeded() {
                        return Ok(exceeded_level());
                    }
                    match sf::parse_webloc(&text).filter(|u| sf::is_shareable_url(u)) {
                        Some(url) => entries.push(RemoteEntry::Link {
                            file: name,
                            url,
                            id: sf::webloc_link_id(&text),
                        }),
                        None => entries.push(RemoteEntry::Held {
                            file: name,
                            waiting: false,
                        }),
                    }
                } else {
                    entries.push(RemoteEntry::Held {
                        file: name,
                        waiting: false,
                    });
                }
            }
            Kind::Missing => {}
            Kind::Blocked => return Err(format!("Can’t read “{name}” in “{dir_name}”.")),
            _ => entries.push(RemoteEntry::Held {
                file: name,
                waiting: false,
            }),
        }
    }
    let manifest_newer = sf::manifest_is_newer(manifest.as_deref());
    Ok(RemoteLevel {
        entries,
        manifest: sf::parse_manifest(manifest.as_deref()),
        manifest_pending: manifest_pending || manifest_newer,
    })
}

fn is_package(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "app" | "bundle" | "framework" | "pkg" | "photoslibrary" | "rtfd"
        )
    })
}

pub fn read(
    root: &str,
    identity: Option<Identity>,
    ubiquity: &dyn crate::sync_engine::vault::Ubiquity,
) -> Listing {
    let dir = match open_root(root, identity) {
        Ok(dir) => dir,
        Err(listing) => return listing,
    };
    let mut budget = Budget::default();
    match level(&dir, 0, &mut budget, ubiquity) {
        Ok(_) if budget.exceeded() => Listing::Failed(format!(
            "“{}” holds more than {MAX_ENTRIES} items or {} MB of links; Ardia syncs smaller folders.",
            last_component(root),
            MAX_SCAN_BYTES / 1024 / 1024
        )),
        Ok(top) => Listing::Found(top),
        Err(problem) => Listing::Failed(problem),
    }
}

const OUTSIDE: &str = "A folder change pointed outside the shared folder.";

fn parts(path: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect();
    (!parts.is_empty() && !path.starts_with('/') && !parts.iter().any(|p| p == ".." || p == "."))
        .then_some(parts)
}

fn link_url(dir: &Dir, name: &str) -> Option<String> {
    let data = dir.bounded_read(name, MAX_LINK_BYTES)?;
    sf::parse_webloc(&plist_text(&data)?)
}

const TIMED_OUT: &str = "\u{1}timed out";

fn coordinated_read(path: &Path, body: impl FnOnce() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    crate::file_coordination::read(path, body).ok().flatten()
}

fn apply_op(
    op: &FolderOp,
    root: &Dir,
    ubiquity: &dyn crate::sync_engine::vault::Ubiquity,
) -> Result<Option<String>, String> {
    let path = match op {
        FolderOp::Write { path, .. }
        | FolderOp::Move { path, .. }
        | FolderOp::Delete { path, .. }
        | FolderOp::Mkdir { path }
        | FolderOp::Rmdir { path } => path,
    };
    let parts = parts(path).ok_or_else(|| OUTSIDE.to_owned())?;
    let name = parts.last().cloned().unwrap_or_default();
    let folder = parent_of(&parts, root)?;
    match op {
        FolderOp::Write {
            text,
            create,
            expect,
            ..
        } => {
            if !is_link_name(&name) && name != sf::MANIFEST {
                return Err("Only links and the folder’s order are written.".into());
            }
            let Some(folder) = folder else {
                return Ok(Some(path.clone()));
            };
            Ok(
                (!write_link(text.as_bytes(), &folder, &name, *create, expect.as_deref())?)
                    .then(|| path.clone()),
            )
        }
        FolderOp::Move { to, .. } => {
            let to_parts = self::parts(to)
                .ok_or_else(|| "A rename pointed outside the shared folder.".to_owned())?;
            let destination = parent_of(&to_parts, root)?;
            let from = folder.as_ref().map_or(Kind::Missing, |f| f.kind(&name));
            let target = to_parts.last().cloned().unwrap_or_default();
            let allowed = matches!(from, Kind::Missing | Kind::Directory)
                || (from == Kind::File && is_link_name(&name));
            if !allowed || !(is_link_name(&target) || from != Kind::File) {
                return Err("Only links and folders are renamed.".into());
            }
            let (Some(folder), true) = (folder, from != Kind::Missing) else {
                return Ok(None);
            };
            let Some(destination) = destination else {
                return Ok(Some(to.clone()));
            };
            Ok((!move_entry(&folder, &name, &destination, &target)?).then(|| to.clone()))
        }
        FolderOp::Delete { expect, .. } => {
            if !is_link_name(&name) {
                return Err("Only links are deleted.".into());
            }
            let Some(folder) = folder else {
                return Ok(None);
            };
            Ok((!delete_link(&folder, &name, expect, ubiquity)?).then(|| path.clone()))
        }
        FolderOp::Mkdir { .. } => {
            let Some(folder) = folder else {
                return Ok(Some(path.clone()));
            };
            match folder.kind(&name) {
                Kind::Directory => Ok(None),
                Kind::Missing => {
                    folder.create_child(&name)?;
                    Ok((folder.kind(&name) != Kind::Directory).then(|| path.clone()))
                }
                _ => Ok(Some(path.clone())),
            }
        }
        FolderOp::Rmdir { .. } => {
            if let Some(folder) = folder {
                remove_empty_directory(&folder, &name)?;
            }
            Ok(None)
        }
    }
}

pub fn apply(
    root: &str,
    identity: Option<Identity>,
    ops: &[FolderOp],
    ubiquity: &dyn crate::sync_engine::vault::Ubiquity,
) -> Result<Vec<String>, String> {
    let name = last_component(root);
    let dir = match open_root(root, identity) {
        Ok(dir) => dir,
        Err(Listing::Missing) => return Err(format!("The folder “{name}” is missing.")),
        Err(Listing::Failed(problem)) => return Err(problem),
        Err(Listing::Found(_)) => return Err(String::new()),
    };
    let mut conflicts = Vec::new();
    for op in ops {
        let applied = apply_op(op, &dir, ubiquity).map_err(|problem| {
            if problem == TIMED_OUT {
                format!("The folder “{name}” didn’t answer in time.")
            } else {
                problem
            }
        })?;
        if let Some(conflict) = applied {
            conflicts.push(conflict);
            break;
        }
    }
    Ok(conflicts)
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, unix))]
mod guard_tests;
