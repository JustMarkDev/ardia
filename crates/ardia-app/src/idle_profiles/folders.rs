use ardia_state::{BrowserState, ProfileId};

fn single_folder_component(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

#[cfg(unix)]
pub(super) fn dir_identity_match(a: &std::path::Path, b: &std::path::Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(meta_a), Ok(meta_b)) => {
            Some(meta_a.dev() == meta_b.dev() && meta_a.ino() == meta_b.ino())
        }
        (Ok(_), Err(err)) | (Err(err), Ok(_)) if err.kind() == std::io::ErrorKind::NotFound => {
            Some(false)
        }
        _ => None,
    }
}

#[cfg(not(unix))]
pub(super) fn dir_identity_match(a: &std::path::Path, b: &std::path::Path) -> Option<bool> {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => Some(ca == cb),
        (Ok(_), Err(err)) | (Err(err), Ok(_)) if err.kind() == std::io::ErrorKind::NotFound => {
            Some(false)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ContainerWork {
    Clear,
    Delete,
}

pub(crate) fn folder_known_missing(engine: &dyn ardia_engine::BrowserEngine, folder: &str) -> bool {
    engine
        .default_profile()
        .ok()
        .and_then(|id| engine.profile_info(id).ok())
        .and_then(|info| {
            std::path::Path::new(&info.path)
                .parent()
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(folder))
        })
        .is_some_and(|path| matches!(path.try_exists(), Ok(false)))
}

pub(crate) fn data_folder(engine: &dyn ardia_engine::BrowserEngine) -> Option<std::path::PathBuf> {
    let info = engine.profile_info(engine.default_profile().ok()?).ok()?;
    std::path::Path::new(&info.path)
        .parent()
        .filter(|dir| dir.is_absolute())
        .map(std::path::Path::to_path_buf)
}

pub(crate) fn same_folder_in(data: Option<&std::path::Path>, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if single_folder_component(a)
        && single_folder_component(b)
        && let Some(data) = data
        && let Some(same) = dir_identity_match(&data.join(a), &data.join(b))
    {
        return same;
    }
    a.eq_ignore_ascii_case(b)
}

pub(crate) fn same_folder(
    a: &str,
    b: &str,
    engine: Option<&dyn ardia_engine::BrowserEngine>,
) -> bool {
    a == b || same_folder_in(engine.and_then(data_folder).as_deref(), a, b)
}

pub(crate) fn same_profile_folder(
    state: &BrowserState,
    other: &ProfileId,
    folder: &str,
    engine: Option<&dyn ardia_engine::BrowserEngine>,
) -> bool {
    let other_folder = crate::reconcile::canonical_profile_folder(state, other);
    same_folder(&other_folder, folder, engine)
}
