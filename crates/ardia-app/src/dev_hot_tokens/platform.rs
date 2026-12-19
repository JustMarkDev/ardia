use std::path::Path;

pub(crate) fn watch_file(path: &Path) {
    log::info!(
        "hot tokens: watching {} needs macOS; use dev.tokens.set on the control socket",
        path.display()
    );
}
