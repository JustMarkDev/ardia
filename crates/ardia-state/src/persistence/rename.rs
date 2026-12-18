use std::io;
use std::path::Path;

#[cfg(test)]
pub(super) const SUPPORTS_NO_REPLACE: bool = false;

pub(super) fn rename_no_replace(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace rename unsupported on this platform",
    ))
}
