use std::io;
use std::path::Path;

#[cfg(test)]
pub(super) const SUPPORTS_NO_REPLACE: bool = true;

pub(super) fn rename_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        from,
        rustix::fs::CWD,
        to,
        rustix::fs::RenameFlags::NOREPLACE,
    )
    .map_err(io::Error::from)
}
