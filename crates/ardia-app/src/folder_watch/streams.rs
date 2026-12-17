use std::path::{Path, PathBuf};

use notify::RecursiveMode;

use super::paths::{Root, stream_paths};

pub(super) fn stream_mode(roots: &[Root], stream: &Path) -> RecursiveMode {
    if roots
        .iter()
        .any(|root| root.real == root.stream && stream.starts_with(&root.real))
    {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    }
}

fn ancestor_paths(streams: &[(PathBuf, RecursiveMode)]) -> std::collections::BTreeSet<PathBuf> {
    streams
        .iter()
        .flat_map(|(stream, _)| stream.ancestors().skip(1))
        .filter(|parent| {
            !parent.as_os_str().is_empty()
                && !streams.iter().any(|(stream, mode)| {
                    *parent == stream.as_path()
                        || (*mode == RecursiveMode::Recursive && parent.starts_with(stream))
                })
        })
        .map(Path::to_path_buf)
        .collect()
}

pub(super) fn watches(roots: &[Root]) -> Vec<(PathBuf, RecursiveMode, bool)> {
    let streams: Vec<_> = stream_paths(roots)
        .into_iter()
        .map(|stream| {
            let mode = stream_mode(roots, &stream);
            (stream, mode)
        })
        .collect();
    let ancestors = ancestor_paths(&streams)
        .into_iter()
        .map(|path| (path, RecursiveMode::NonRecursive, false));
    streams
        .into_iter()
        .map(|(path, mode)| (path, mode, true))
        .chain(ancestors)
        .collect()
}
