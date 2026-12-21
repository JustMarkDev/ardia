pub type OnChange = Box<dyn Fn(Vec<String>) + Send + Sync>;

use std::path::{Path, PathBuf};

pub fn resolved(path: &str) -> String {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
        .unwrap_or_else(|| trimmed(path).to_owned())
}

fn separated(rest: &str) -> bool {
    rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\'))
}

pub(super) fn trimmed(path: &str) -> &str {
    if cfg!(windows) {
        let trimmed = path.trim_end_matches(['/', '\\']);
        let original = Path::new(path);
        if trimmed.len() < path.len() && original.has_root() && original.parent().is_none() {
            return &path[..trimmed.len() + 1];
        }
        trimmed
    } else {
        path.trim_end_matches('/')
    }
}

fn is_below(path: &str, ancestor: &str) -> bool {
    path.strip_prefix(ancestor).is_some_and(|rest| {
        !rest.is_empty()
            && (separated(rest)
                || ancestor.ends_with('/')
                || (cfg!(windows) && ancestor.ends_with('\\')))
    })
}

pub fn touches(changed: &str, root: &str) -> bool {
    changed == root || is_below(changed, root) || is_below(root, changed)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Root {
    pub(super) watched: PathBuf,
    pub(super) real: PathBuf,
    pub(super) stream: PathBuf,
}

impl Root {
    pub(super) fn new(watched: impl Into<PathBuf>) -> Root {
        let watched = watched.into();
        let (stream, real) = existing_ancestor(&watched);
        Root {
            stream,
            real,
            watched,
        }
    }

    #[cfg(any(test, windows))]
    pub(super) fn matches_missing_child_case_insensitive(&self, path: &Path) -> bool {
        if self.real == self.stream || path.parent() != Some(self.stream.as_path()) {
            return false;
        }
        let Ok(rest) = self.real.strip_prefix(&self.stream) else {
            return false;
        };
        let Some(std::path::Component::Normal(expected)) = rest.components().next() else {
            return true;
        };
        let Some(actual) = path.file_name() else {
            return false;
        };
        match (actual.to_str(), expected.to_str()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase(),
            _ => true,
        }
    }
}

fn existing_ancestor(path: &Path) -> (PathBuf, PathBuf) {
    let mut at = path;
    while std::fs::symlink_metadata(at).is_err() {
        match at.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => at = parent,
            _ => break,
        }
    }
    let stream = std::fs::canonicalize(at)
        .ok()
        .filter(|path| !ardia_platform::OsKind::current().is_mac() || path.to_str().is_some())
        .unwrap_or_else(|| at.to_path_buf());
    let rest = path.strip_prefix(at).unwrap_or(Path::new(""));
    let real = if rest.as_os_str().is_empty() {
        stream.clone()
    } else {
        stream.join(rest)
    };
    (stream, real)
}

pub(super) fn stream_paths(roots: &[Root]) -> Vec<PathBuf> {
    let mut paths: Vec<_> = roots.iter().map(|r| r.stream.clone()).collect();
    paths.sort();
    paths.dedup();
    paths
}

pub(super) fn path_is_below(path: &Path, ancestor: &Path) -> bool {
    path != ancestor && path.starts_with(ancestor)
}

pub(super) fn paths_touch(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

pub(super) fn reported_paths(paths: Vec<PathBuf>) -> Vec<String> {
    paths
        .into_iter()
        .map(|path| {
            path.into_os_string()
                .into_string()
                .unwrap_or_else(|path| path.to_string_lossy().into_owned())
        })
        .collect()
}

pub(super) const MUST_SCAN_SUB_DIRS: u32 = 0x0000_0001;
pub(super) const ROOT_CHANGED: u32 = 0x20;
const MOUNT: u32 = 0x40;
const UNMOUNT: u32 = 0x80;
pub(super) const REANCHOR_FLAGS: u32 = ROOT_CHANGED | MOUNT | UNMOUNT;
const PASS_THROUGH_FLAGS: u32 = MUST_SCAN_SUB_DIRS | REANCHOR_FLAGS;
pub(super) const ITEM_INODE_META_MOD: u32 = 0x0000_0400;
const ITEM_FINDER_INFO_MOD: u32 = 0x0000_2000;
const ITEM_CHANGE_OWNER: u32 = 0x0000_4000;
pub(super) const ITEM_XATTR_MOD: u32 = 0x0000_8000;
const METADATA_CHANGES: u32 =
    ITEM_INODE_META_MOD | ITEM_FINDER_INFO_MOD | ITEM_CHANGE_OWNER | ITEM_XATTR_MOD;
const ITEM_KINDS: u32 = 0x0001_0000 | 0x0002_0000 | 0x0004_0000 | 0x0010_0000 | 0x0020_0000;
const OWN_EVENT: u32 = 0x0008_0000;

pub(super) fn metadata_only(flags: u32) -> bool {
    flags & METADATA_CHANGES != 0 && flags & !(METADATA_CHANGES | ITEM_KINDS | OWN_EVENT) == 0
}

fn root_matches(root: &Root, path: &Path, flags: u32) -> bool {
    if !paths_touch(path, &root.real) {
        return false;
    }
    if root.stream != root.real && path_is_below(&root.real, path) {
        return (flags & PASS_THROUGH_FLAGS) != 0 || std::fs::symlink_metadata(&root.real).is_ok();
    }
    true
}

pub(super) fn hits(roots: &[Root], changed: &[(PathBuf, u32)]) -> Vec<PathBuf> {
    roots
        .iter()
        .filter(|root| {
            changed
                .iter()
                .any(|(path, flags)| root_matches(root, path, *flags))
        })
        .map(|root| root.watched.clone())
        .collect()
}

pub(super) fn hit_paths(roots: &[Root], changed: &[(PathBuf, u32)]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for (path, flags) in changed {
        if !metadata_only(*flags)
            && roots.iter().any(|root| root_matches(root, path, *flags))
            && !out.contains(path)
        {
            out.push(path.clone());
        }
    }
    out
}
