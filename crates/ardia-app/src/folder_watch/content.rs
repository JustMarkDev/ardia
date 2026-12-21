use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_REMEMBERED: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ContentIdentity {
    directory: bool,
    len: u64,
    modified: Option<SystemTime>,
    created: Option<SystemTime>,
}

impl ContentIdentity {
    pub(super) fn of(path: &Path) -> Option<Self> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        Some(Self {
            directory: meta.is_dir(),
            len: meta.len(),
            modified: meta.modified().ok(),
            created: meta.created().ok(),
        })
    }
}

#[derive(Default)]
pub(super) struct SeenContent {
    seen: HashMap<PathBuf, ContentIdentity>,
}

impl SeenContent {
    pub(super) fn unchanged(&mut self, path: &Path, now: Option<ContentIdentity>) -> bool {
        let Some(now) = now else {
            self.seen.remove(path);
            return false;
        };
        if self.seen.len() >= MAX_REMEMBERED && !self.seen.contains_key(path) {
            self.seen.clear();
        }
        self.seen.insert(path.to_path_buf(), now) == Some(now)
    }

    pub(super) fn forget(&mut self, path: &Path) {
        self.seen.retain(|seen, _| !seen.starts_with(path));
    }
}
