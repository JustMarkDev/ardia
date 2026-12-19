use std::path::{Path, PathBuf};

use super::Trashed;

#[cfg(test)]
#[path = "freedesktop.rs"]
pub(crate) mod freedesktop;
#[cfg(test)]
#[path = "links.rs"]
mod links;

pub fn move_to_trash(path: &Path) -> Trashed {
    match path.to_str() {
        Some(text) => crate::native_ui::platform::move_to_trash(text),
        None => Trashed::NotMoved,
    }
}

pub fn open_file(path: &Path) -> super::Opening {
    let opening = ardia_engine::macos::platform::open_path(path);
    Box::pin(async move {
        opening.await.unwrap_or_else(|problem| {
            log::warn!("couldn't open a file: {problem}");
            false
        })
    })
}

pub fn reveal(path: &Path) -> bool {
    ardia_engine::macos::platform::reveal_in_finder(&[PathBuf::from(path)]).unwrap_or_else(
        |problem| {
            log::warn!("couldn't show a file in Finder: {problem}");
            false
        },
    )
}
