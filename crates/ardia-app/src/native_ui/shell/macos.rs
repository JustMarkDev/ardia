use std::path::{Path, PathBuf};

use crate::native_ui::{Opening, Trashed};

#[cfg(test)]
#[path = "freedesktop.rs"]
pub(crate) mod freedesktop;
#[cfg(test)]
#[path = "links.rs"]
mod links;

pub(crate) fn move_to_trash(path: &Path) -> Trashed {
    match path.to_str() {
        Some(text) => crate::native_ui::platform::move_to_trash(text),
        None => Trashed::NotMoved,
    }
}

pub(crate) fn open_file(path: &Path) -> Opening {
    let opening = ardia_engine::macos::platform::open_path(path);
    Box::pin(async move {
        opening.await.unwrap_or_else(|problem| {
            log::warn!("couldn't open a file: {problem}");
            false
        })
    })
}

pub(crate) fn reveal(path: &Path) -> Opening {
    let shown = ardia_engine::macos::platform::reveal_in_finder(&[PathBuf::from(path)])
        .unwrap_or_else(|problem| {
            log::warn!("couldn't show a file in Finder: {problem}");
            false
        });
    Box::pin(std::future::ready(shown))
}
