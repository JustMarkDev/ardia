use std::path::{Path, PathBuf};

pub(crate) fn home(env: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME").map(PathBuf::from)
}

pub(crate) fn same_folder(a: &Path, b: &Path, compare: fn(PathBuf, PathBuf) -> bool) -> bool {
    if let (Ok(first), Ok(second)) = (std::fs::metadata(a), std::fs::metadata(b)) {
        use std::os::unix::fs::MetadataExt;
        return first.dev() == second.dev() && first.ino() == second.ino();
    }
    let resolved = |path: &Path| super::resolved_folder(path).components().collect();
    compare(resolved(a), resolved(b))
}
