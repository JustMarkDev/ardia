use super::paths::{Root, paths_touch};
use std::path::Path;

impl Root {
    pub(super) fn needs_refresh(&self, path: &Path) -> bool {
        paths_touch(path, &self.real)
            || (self.real != self.stream && path.parent() == Some(self.stream.as_path()))
    }
}
