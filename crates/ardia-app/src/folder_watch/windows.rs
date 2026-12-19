use crate::folder_watch::paths::{Root, paths_touch};
use std::path::Path;

impl Root {
    pub(super) fn needs_refresh(&self, path: &Path) -> bool {
        paths_touch(path, &self.real) || self.matches_missing_child_case_insensitive(path)
    }
}
